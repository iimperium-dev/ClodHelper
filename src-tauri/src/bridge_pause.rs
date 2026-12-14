//! Пауза моста на время: «15 минут», «час», «пока не включу».
//!
//! Пауза - это остановка моста (как «Остановить»: задача автозапуска
//! остановлена, watchdog не поднимает мост) плюс таймер возобновления в
//! программе. Таймер сверяет настенные часы раз в полминуты, а не спит одним
//! куском: сон компьютера не сдвигает время включения.
//!
//! Любой запуск моста (кнопка, трей, перезапуск при смене настроек) снимает
//! паузу - это делает `shim::start`. Событие `bridge-pause` уходит в окна при
//! каждом изменении: `{resume_at}` или `null`.
//!
//! Пауза переживает перезапуск программы (файл `bridge-pause.json` рядом с
//! настройками), но не перезагрузку компьютера: в файле записано время
//! загрузки системы, и если оно другое - паузы больше нет, мост стартует как
//! обычно. Быстрый запуск Windows время загрузки не меняет, но при входе в
//! систему мост поднимает задача автозапуска - watchdog видит живой мост на
//! паузе и снимает её (см. `started_elsewhere`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

/// Ответ команд и событие `bridge-pause`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseInfo {
    /// Когда мост включится сам (мс эпохи); None - без таймера.
    pub resume_at: Option<i64>,
}

/// Файл паузы рядом с настройками.
const PAUSE_FILE: &str = "bridge-pause.json";
/// Время загрузки системы «то же», если разница меньше этого (секунды):
/// на Windows оно считается как «сейчас минус аптайм» и слегка плавает.
const BOOT_TOLERANCE_SEC: u64 = 120;
/// Мост, живой дольше этого после начала паузы, запустил кто-то другой.
const EXTERNAL_START_GRACE_MS: i64 = 15_000;
/// Таймер сверяет часы не реже этого.
const TICK: Duration = Duration::from_secs(30);

/// Что лежит в файле паузы.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    resume_at: Option<i64>,
    /// Время загрузки системы (секунды эпохи), при которой поставлена пауза.
    boot: u64,
    /// Когда поставлена (мс эпохи).
    since: i64,
}

/// Текущая пауза в памяти.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Active {
    resume_at: Option<i64>,
    since: i64,
    /// Номер паузы: таймер старой паузы видит, что его отменили.
    gen: u64,
}

static STATE: Mutex<Option<Active>> = Mutex::new(None);
static GEN: AtomicU64 = AtomicU64::new(0);
static APP: OnceLock<AppHandle> = OnceLock::new();

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn boot_time() -> u64 {
    sysinfo::System::boot_time()
}

/// Срок паузы: через `minutes` от `now` (мс эпохи); None - без таймера.
pub(crate) fn resume_at_for(now: i64, minutes: Option<u32>) -> Option<i64> {
    minutes.map(|m| now.saturating_add(i64::from(m.max(1)) * 60_000))
}

/// Что делать с паузой из файла при запуске программы.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restore {
    /// Пауза ещё идёт: держать мост остановленным (таймер - на остаток).
    Keep { resume_at: Option<i64>, since: i64 },
    /// Срок вышел, пока программа не работала: запустить мост.
    Expired,
    /// Компьютер перезагружали: паузы больше нет, мост стартует как обычно.
    Rebooted,
}

fn restore_decision(saved: &Saved, now: i64, boot_now: u64) -> Restore {
    if saved.boot.abs_diff(boot_now) > BOOT_TOLERANCE_SEC {
        return Restore::Rebooted;
    }
    match saved.resume_at {
        Some(at) if at <= now => Restore::Expired,
        resume_at => Restore::Keep { resume_at, since: saved.since },
    }
}

/// Мост жив, а пауза поставлена давно - его запустил не Clod Helper
/// (задача при входе в систему, ручной запуск). Пауза больше не правда.
fn external_start(active: &Active, port_up: bool, now: i64) -> bool {
    port_up && now - active.since > EXTERNAL_START_GRACE_MS
}

fn file_path() -> Option<PathBuf> {
    crate::settings::data_dir().map(|d| d.join(PAUSE_FILE))
}

fn save_file(saved: &Saved) {
    let Some(path) = file_path() else { return };
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(saved).unwrap_or_default())?;
        std::fs::rename(&tmp, &path)
    };
    if let Err(e) = write() {
        tracing::warn!("пауза моста: не записал {}: {e}", path.display());
    }
}

fn remove_file() {
    if let Some(path) = file_path() {
        let _ = std::fs::remove_file(path);
    }
}

fn load_file() -> Option<Saved> {
    let text = std::fs::read_to_string(file_path()?).ok()?;
    serde_json::from_str(&text).ok()
}

fn emit(info: Option<PauseInfo>) {
    if let Some(app) = APP.get() {
        let _ = app.emit("bridge-pause", info);
    }
}

/// Пауза в памяти; новый номер отменяет таймер прежней.
fn put_state(resume_at: Option<i64>, since: i64) -> u64 {
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut g) = STATE.lock() {
        *g = Some(Active { resume_at, since, gen });
    }
    gen
}

/// Снять паузу в памяти. true - она была (её таймер отменён).
fn take_state() -> bool {
    let had = STATE.lock().ok().and_then(|mut g| g.take()).is_some();
    if had {
        GEN.fetch_add(1, Ordering::SeqCst);
    }
    had
}

/// Поставить паузу в памяти и на диске; номер паузы - для таймера.
fn set_state(resume_at: Option<i64>, since: i64) -> u64 {
    let gen = put_state(resume_at, since);
    save_file(&Saved { resume_at, boot: boot_time(), since });
    gen
}

/// Пауза сейчас (None - паузы нет).
pub fn get() -> Option<PauseInfo> {
    STATE.lock().ok()?.map(|a| PauseInfo { resume_at: a.resume_at })
}

/// Идёт ли пауза (автозапуск и обновление моста её не нарушают).
pub fn active() -> bool {
    get().is_some()
}

/// Остановить мост на время. Повторный вызов переставляет таймер.
/// Блокирующая: вызывать из spawn_blocking.
pub fn pause(minutes: Option<u32>) -> Result<PauseInfo, String> {
    // Как «Остановить»: watchdog и задача не поднимают мост, переменные
    // прокси снимаются (их вернёт запуск моста). Уже стоит - не ошибка.
    crate::shim::stop()?;
    crate::env_proxy::pause_for_stop();
    let now = now_ms();
    let resume_at = resume_at_for(now, minutes);
    let gen = set_state(resume_at, now);
    if let Some(at) = resume_at {
        arm_timer(gen, at);
    }
    let info = PauseInfo { resume_at };
    emit(Some(info));
    Ok(info)
}

/// Мост запускается (shim::start): пауза снимается. Без паузы - ничего.
pub fn clear() {
    if take_state() {
        remove_file();
        emit(None);
    }
}

/// Для watchdog: мост на паузе, но живой - его запустили в обход программы.
/// true - пауза снята, watchdog снова сторожит мост.
pub fn started_elsewhere(port_up: impl FnOnce() -> bool) -> bool {
    let Some(a) = STATE.lock().ok().and_then(|g| *g) else { return false };
    if !external_start(&a, port_up(), now_ms()) {
        return false;
    }
    tracing::info!("пауза моста снята: мост запущен в обход программы");
    clear();
    true
}

/// Таймер возобновления: по сроку - запуск моста, если пауза та же.
fn arm_timer(gen: u64, resume_at: i64) {
    tauri::async_runtime::spawn(async move {
        loop {
            if GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            let left = resume_at - now_ms();
            if left <= 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(left as u64).min(TICK)).await;
        }
        if GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        let r = tokio::task::spawn_blocking(resume_now).await;
        if let Ok(Err(e)) = r {
            tracing::warn!("пауза моста: не смог запустить мост по таймеру: {e}");
        }
    });
}

/// Время вышло: запуск моста как кнопкой «Запустить» (снимает паузу).
fn resume_now() -> Result<(), String> {
    let r = crate::shim::start();
    // Пауза снимается и при неудачном запуске: watchdog повторит сам.
    clear();
    r?;
    crate::env_proxy::resume_after_start();
    Ok(())
}

/// При старте программы: вернуть паузу из файла (до watchdog'а и
/// автообновления моста - они проверяют `active()`).
pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
    // Программа отключена («Вернуть как было», restore::init - раньше):
    // пауза не нужна, а её таймер запустил бы мост и включил программу.
    if crate::restore::is_off() {
        remove_file();
        return;
    }
    let Some(saved) = load_file() else { return };
    match restore_decision(&saved, now_ms(), boot_time()) {
        Restore::Keep { resume_at, since } => {
            crate::shim::hold_stopped();
            let gen = set_state(resume_at, since);
            if let Some(at) = resume_at {
                arm_timer(gen, at);
            }
            tracing::info!("пауза моста продолжается: до {resume_at:?}");
        }
        Restore::Expired => {
            remove_file();
            tracing::info!("пауза моста закончилась, пока программа была закрыта - запускаю мост");
            std::thread::spawn(|| {
                if let Err(e) = resume_now() {
                    tracing::warn!("пауза моста: запуск после паузы: {e}");
                }
            });
        }
        Restore::Rebooted => {
            remove_file();
            tracing::info!("пауза моста снята перезагрузкой компьютера");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_time_is_minutes_from_now() {
        assert_eq!(resume_at_for(1_000, Some(15)), Some(1_000 + 15 * 60_000));
        assert_eq!(resume_at_for(1_000, Some(60)), Some(1_000 + 3_600_000));
        assert_eq!(resume_at_for(1_000, None), None);
        // Ноль минут - не «сразу снова»: минимум минута.
        assert_eq!(resume_at_for(0, Some(0)), Some(60_000));
    }

    #[test]
    fn repeated_pause_moves_timer_and_cancels_old_one() {
        let _g = STATE_TEST_LOCK.lock().unwrap();
        let first = put_state(Some(10_000), 0);
        let second = put_state(Some(20_000), 5);
        assert_ne!(first, second);
        // Таймер первой паузы видит чужой номер - не запускает мост.
        assert_ne!(GEN.load(Ordering::SeqCst), first);
        assert_eq!(GEN.load(Ordering::SeqCst), second);
        assert_eq!(get(), Some(PauseInfo { resume_at: Some(20_000) }));
        reset_mem();
    }

    #[test]
    fn start_clears_pause() {
        let _g = STATE_TEST_LOCK.lock().unwrap();
        let gen = put_state(None, 0);
        assert!(active());
        assert!(take_state());
        assert!(!active());
        assert_ne!(GEN.load(Ordering::SeqCst), gen, "таймер старой паузы отменён");
        // Без паузы снимать нечего.
        let before = GEN.load(Ordering::SeqCst);
        assert!(!take_state());
        assert_eq!(GEN.load(Ordering::SeqCst), before);
    }

    #[test]
    fn restore_keeps_pause_with_time_left() {
        let saved = Saved { resume_at: Some(100_000), boot: 5_000, since: 10 };
        assert_eq!(
            restore_decision(&saved, 50_000, 5_030),
            Restore::Keep { resume_at: Some(100_000), since: 10 }
        );
        // «Пока не включу» живёт до перезагрузки.
        let forever = Saved { resume_at: None, boot: 5_000, since: 10 };
        assert_eq!(restore_decision(&forever, i64::MAX, 5_000), Restore::Keep { resume_at: None, since: 10 });
    }

    #[test]
    fn restore_starts_bridge_when_time_is_up() {
        let saved = Saved { resume_at: Some(100_000), boot: 5_000, since: 10 };
        assert_eq!(restore_decision(&saved, 100_000, 5_000), Restore::Expired);
        assert_eq!(restore_decision(&saved, 200_000, 4_990), Restore::Expired);
    }

    #[test]
    fn reboot_drops_pause() {
        let saved = Saved { resume_at: Some(i64::MAX), boot: 5_000, since: 10 };
        assert_eq!(restore_decision(&saved, 1, 9_000), Restore::Rebooted);
        let forever = Saved { resume_at: None, boot: 5_000, since: 10 };
        assert_eq!(restore_decision(&forever, 1, 1_000), Restore::Rebooted);
    }

    #[test]
    fn saved_file_round_trip() {
        let saved = Saved { resume_at: Some(123), boot: 7, since: 3 };
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<Saved>(&text).unwrap(), saved);
        let none = serde_json::to_string(&PauseInfo { resume_at: None }).unwrap();
        assert_eq!(none, r#"{"resume_at":null}"#);
    }

    #[test]
    fn live_bridge_during_old_pause_means_external_start() {
        let a = Active { resume_at: None, since: 1_000, gen: 1 };
        assert!(!external_start(&a, true, 1_000 + 5_000), "только что поставили - порт мог не закрыться");
        assert!(external_start(&a, true, 1_000 + 60_000));
        assert!(!external_start(&a, false, 1_000 + 60_000));
    }

    // Общий STATE: тесты паузы в памяти - по очереди.
    static STATE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn reset_mem() {
        *STATE.lock().unwrap() = None;
    }
}
