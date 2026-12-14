//! «Отключить Clod Helper и вернуть как было» (раздел «Настройки»).
//!
//! Снимает всё, что программа поставила в систему, - каждую часть её
//! обычной функцией выключения:
//!   - с правами администратора, одним окном (Windows - UAC, macOS - пароль):
//!     политика Claude Desktop, защита от утечек, политика браузеров и
//!     прежний killswitch;
//!   - без прав: системная автонастройка прокси («Сайты во всех браузерах»),
//!     переменные прокси, открытие программы при входе, мост и задача его
//!     автозапуска.
//!
//! Порядок важен. Сначала - то, что требует прав. Если человек отказал в
//! окне или часть не снялась, остальное не трогаем: политика Claude и
//! браузеров ведёт в мост, защита закрывает прямой выход, и без моста эти
//! программы остались бы совсем без сети.
//!
//! Отметка «отключено» (файл `switched-off.json` рядом с настройками) держит
//! мост остановленным и после перезапуска программы: watchdog его не
//! поднимает (как после «Остановить»), автообновлению моста без задачи
//! делать нечего, а сама задача снята. Отметку снимает любой запуск моста
//! человеком - мастер, «Запустить», смена прокси (`bridge_started` в
//! `shim::start`): значит, программу включили снова.
//!
//! Правило проверки - как у каждой части: выводу не верим, после действий
//! состояние перечитывается.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

/// Что программа ставит в систему. Имена - те же в окне и в итоге
/// elevated-процесса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    ClaudePolicy,
    LeakGuard,
    Browsers,
    Killswitch,
    SystemPac,
    Env,
    Autostart,
    Bridge,
    Task,
}

impl Part {
    /// С правами администратора, одним окном.
    const ADMIN: [Part; 4] = [Part::ClaudePolicy, Part::LeakGuard, Part::Browsers, Part::Killswitch];
    /// Без прав, по порядку: мост останавливается до снятия задачи (тогда
    /// задача уже не поднимет его снова).
    const USER: [Part; 5] = [Part::SystemPac, Part::Env, Part::Autostart, Part::Bridge, Part::Task];

    fn name(self) -> &'static str {
        match self {
            Part::ClaudePolicy => "claude_policy",
            Part::LeakGuard => "leak_guard",
            Part::Browsers => "browsers",
            Part::Killswitch => "killswitch",
            Part::SystemPac => "system_pac",
            Part::Env => "env",
            Part::Autostart => "autostart",
            Part::Bridge => "bridge",
            Part::Task => "task",
        }
    }

    fn from_name(name: &str) -> Option<Part> {
        Part::ADMIN.into_iter().chain(Part::USER).find(|p| p.name() == name)
    }
}

/// Итог одной части.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// Было включено - выключено (проверено перечитыванием).
    Done,
    /// Было включено и осталось.
    Failed,
    /// Не трогали: сначала должно сняться то, что требует прав.
    Kept,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub part: Part,
    pub state: StepState,
    /// Почему не вышло (текст функции выключения), если известно.
    pub error: Option<String>,
}

/// Ответ `restore_run`. В списке - только то, что было включено.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Report {
    pub steps: Vec<Step>,
    /// Человек отказал в окне разрешения: ничего не изменено.
    pub cancelled: bool,
    /// Отключено: мост остановлен и сам больше не поднимается.
    pub off: bool,
    /// Claude Desktop открыт: прежнюю настройку он держит до перезапуска.
    pub claude_running: bool,
    /// В самом Telegram мог остаться прокси моста - подсказать выключить.
    pub telegram: bool,
    /// Не сохранилась отметка «отключено» (после перезапуска программы
    /// мост может подняться снова).
    pub error: Option<String>,
}

/// Что сейчас включено.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Found {
    pub on: Vec<Part>,
    /// Браузеры с политикой Clod Helper (домены управляемых настроек).
    pub browsers: Vec<String>,
    /// Состояние не прочиталось: часть считается включённой, текст - в отчёт.
    pub errors: Vec<(Part, String)>,
    pub claude_running: bool,
    pub telegram: bool,
}

impl Found {
    fn has(&self, part: Part) -> bool {
        self.on.contains(&part)
    }

    fn error(&self, part: Part) -> Option<String> {
        self.errors.iter().find(|(p, _)| *p == part).map(|(_, e)| e.clone())
    }

    /// Записать часть по результату чтения её состояния.
    fn note(&mut self, part: Part, state: Result<bool, String>) {
        match state {
            Ok(false) => {}
            Ok(true) => self.on.push(part),
            Err(e) => {
                self.on.push(part);
                self.errors.push((part, e));
            }
        }
    }
}

/// Что снять с правами администратора.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AdminPlan {
    pub parts: Vec<Part>,
    pub browsers: Vec<String>,
}

/// Итог операции с правами администратора.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Admin {
    /// Выполнена; по частям - текст ошибки, если была.
    Ran(Vec<(Part, String)>),
    /// Человек отказал в окне.
    Cancelled,
    /// Не запустилась или не вернула итог.
    Failed(String),
}

/// Система, с которой работает отключение. Настоящая - `System`; в тестах -
/// подмена, без единого системного вызова.
pub(crate) trait Host {
    fn scan(&self) -> Found;
    fn admin(&self, plan: &AdminPlan) -> Admin;
    fn turn_off(&self, part: Part) -> Result<(), String>;
    fn mark_off(&self) -> Result<(), String>;
}

/// Часть включена, а после выключения всё ещё на месте - без текста ошибки.
const STILL_ON: &str = "Не получилось подтвердить: настройка осталась";

/// Отключение целиком (блокирующее).
pub(crate) fn run(host: &dyn Host) -> Report {
    let before = host.scan();
    let mut report = Report {
        claude_running: before.claude_running,
        telegram: before.telegram,
        ..Default::default()
    };

    let admin: Vec<Part> = Part::ADMIN.into_iter().filter(|p| before.has(*p)).collect();
    if !admin.is_empty() {
        let outcome = host.admin(&AdminPlan { parts: admin.clone(), browsers: before.browsers.clone() });
        report.cancelled = outcome == Admin::Cancelled;
        // Отказ в окне - ничего не менялось, перечитывать нечего.
        let after = (!report.cancelled).then(|| host.scan());
        for part in admin {
            let left = after.as_ref().map_or(true, |a| a.has(part));
            let error = match (&outcome, &after) {
                _ if !left => None,
                (Admin::Cancelled, _) => None,
                (Admin::Ran(errors), Some(a)) => errors
                    .iter()
                    .find(|(p, _)| *p == part)
                    .map(|(_, e)| e.clone())
                    .or_else(|| a.error(part))
                    .or_else(|| Some(STILL_ON.into())),
                (Admin::Failed(e), Some(a)) => a.error(part).or_else(|| Some(e.clone())),
                (_, None) => None,
            };
            let state = if left { StepState::Failed } else { StepState::Done };
            report.steps.push(Step { part, state, error });
        }
        if report.steps.iter().any(|s| s.state == StepState::Failed) {
            for part in Part::USER.into_iter().filter(|p| before.has(*p)) {
                report.steps.push(Step { part, state: StepState::Kept, error: None });
            }
            return report;
        }
    }

    // Отметка - до первого шага: watchdog не должен поднять мост (и заново
    // поставить задачу) посреди отключения. Не сохранилась - отключение всё
    // равно идёт (в этом запуске программы отметка есть), окно скажет.
    report.off = true;
    if let Err(e) = host.mark_off() {
        report.error = Some(e);
    }
    let mut errors = Vec::new();
    for part in Part::USER.into_iter().filter(|p| before.has(*p)) {
        if let Err(e) = host.turn_off(part) {
            errors.push((part, e));
        }
    }
    let after = host.scan();
    for part in Part::USER.into_iter().filter(|p| before.has(*p)) {
        let (state, error) = if after.has(part) {
            let error = errors
                .iter()
                .find(|(p, _)| *p == part)
                .map(|(_, e)| e.clone())
                .or_else(|| after.error(part))
                .unwrap_or_else(|| STILL_ON.into());
            (StepState::Failed, Some(error))
        } else {
            (StepState::Done, None)
        };
        report.steps.push(Step { part, state, error });
    }
    report
}

// ─── Отметка «отключено» ─────────────────────────────────────────

/// Файл отметки рядом с настройками.
const MARK_FILE: &str = "switched-off.json";

/// Ответ `restore_state` и событие `restore:changed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RestoreState {
    pub off: bool,
    /// Когда отключили (мс эпохи).
    pub since: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    since: i64,
}

static OFF: AtomicBool = AtomicBool::new(false);
static SINCE: AtomicI64 = AtomicI64::new(0);
static APP: OnceLock<AppHandle> = OnceLock::new();

fn mark_path() -> Option<PathBuf> {
    crate::settings::data_dir().map(|d| d.join(MARK_FILE))
}

fn read_mark(path: &Path) -> Option<Mark> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write_mark(path: &Path, mark: &Mark) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(mark).unwrap_or_default())?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        format!("Не удалось сохранить отметку «отключено» ({e}). После перезапуска программы мост может запуститься снова")
    })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Отключено ли сейчас (в памяти: монитор спрашивает каждые 5 с).
pub fn is_off() -> bool {
    OFF.load(Ordering::SeqCst)
}

fn state() -> RestoreState {
    let off = is_off();
    RestoreState { off, since: off.then(|| SINCE.load(Ordering::SeqCst)) }
}

fn emit() {
    if let Some(app) = APP.get() {
        let _ = app.emit("restore:changed", state());
    }
}

/// Поставить отметку: мост держится остановленным (как после «Остановить»).
fn set_off() -> Result<(), String> {
    let since = now_ms();
    SINCE.store(since, Ordering::SeqCst);
    OFF.store(true, Ordering::SeqCst);
    crate::shim::hold_stopped();
    let saved = match mark_path() {
        Some(path) => write_mark(&path, &Mark { since }),
        None => Err("Не найдена папка настроек".into()),
    };
    emit();
    saved
}

/// Мост запускает человек (`shim::start`): программа снова включена.
/// Без отметки - ничего (дёшево: одна атомарная переменная).
pub fn bridge_started() {
    if !OFF.swap(false, Ordering::SeqCst) {
        return;
    }
    if let Some(path) = mark_path() {
        let _ = std::fs::remove_file(path);
    }
    tracing::info!("отметка «отключено» снята: мост запущен");
    emit();
}

/// При старте программы - до watchdog'а: отключённую не включать обратно.
pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let Some(mark) = mark_path().and_then(|p| read_mark(&p)) else { return };
    SINCE.store(mark.since, Ordering::SeqCst);
    OFF.store(true, Ordering::SeqCst);
    crate::shim::hold_stopped();
    tracing::info!("Clod Helper отключён кнопкой «Вернуть как было»: мост не поднимаем");
}

// ─── Настоящая система ───────────────────────────────────────────

/// Браузеры, которым программа ставит политику (домены управляемых настроек
/// macOS, они же ключи браузеров на Windows).
const BROWSERS: [&str; 4] = ["com.google.Chrome", "com.brave.Browser", "com.microsoft.Edge", "org.chromium.Chromium"];

fn env_on_bridge() -> bool {
    let needle = format!("127.0.0.1:{}", crate::shim::LISTEN_PORT);
    crate::env_proxy::read().values.iter().any(|(_, v)| v.contains(&needle))
}

/// Прежний автозапуск моста (.vbs в папке «Автозагрузка»).
#[cfg(target_os = "windows")]
fn legacy_autostart() -> Option<PathBuf> {
    crate::shim::startup_vbs_path().filter(|p| p.exists())
}

#[cfg(not(target_os = "windows"))]
fn legacy_autostart() -> Option<PathBuf> {
    None
}

struct System {
    app: AppHandle,
}

impl Host for System {
    fn scan(&self) -> Found {
        let mut f = Found::default();
        f.note(Part::ClaudePolicy, crate::claude_policy::status().map(|s| s.managed));
        let guard = crate::leak_guard::status();
        let guard_telegram = guard
            .as_ref()
            .is_ok_and(|g| g.enabled && g.services.split(',').any(|s| s == "telegram"));
        f.note(Part::LeakGuard, guard.map(|g| g.enabled));
        let mut browser_error = None;
        for domain in BROWSERS {
            match crate::browser_policy::status(domain) {
                Ok(st) if !st.managed => {}
                other => {
                    f.browsers.push(domain.to_string());
                    if let Err(e) = other {
                        browser_error = Some(e);
                    }
                }
            }
        }
        if !f.browsers.is_empty() {
            f.note(Part::Browsers, browser_error.map_or(Ok(true), Err));
        }
        f.note(Part::Killswitch, Ok(crate::firewall::status().active));
        let pac = crate::system_pac::status();
        f.note(Part::SystemPac, Ok(pac.supported && (pac.enabled || pac.active)));
        let settings = crate::settings::load();
        f.note(Part::Env, Ok(env_on_bridge() || settings.env_paused));
        f.note(Part::Autostart, crate::autostart::get(&self.app).map(|s| s.enabled));
        f.note(Part::Bridge, Ok(crate::bridge_pause::active() || crate::shim::port_alive() || crate::shim::status().running));
        f.note(Part::Task, Ok(crate::tasks::is_registered() || legacy_autostart().is_some()));
        f.claude_running = crate::claude_desktop::running();
        f.telegram = guard_telegram || settings.telegram_prompted;
        f
    }

    fn admin(&self, plan: &AdminPlan) -> Admin {
        let outcome = admin_os(plan);
        if plan.parts.contains(&Part::Killswitch) && !crate::firewall::status().active {
            // Намерение в настройках - вслед за фактом.
            let _ = crate::settings::set_killswitch(false);
        }
        outcome
    }

    fn turn_off(&self, part: Part) -> Result<(), String> {
        match part {
            Part::SystemPac => crate::system_pac::disable().map(|_| ()),
            Part::Env => {
                if env_on_bridge() {
                    crate::env_proxy::clear()?;
                }
                // Прокси в настройках VS Code от старых версий - молча, как
                // при обычном выключении переменных.
                let _ = crate::vscode_config::disable();
                // Сняты «Остановить мост» - не возвращать их при запуске.
                if crate::settings::load().env_paused {
                    crate::settings::set_env_paused(false)?;
                }
                Ok(())
            }
            Part::Autostart => crate::autostart::set(&self.app, false).map(|_| ()),
            Part::Bridge => {
                // Таймер паузы иначе запустил бы мост сам.
                crate::bridge_pause::clear();
                crate::shim::stop().map(|_| ())
            }
            Part::Task => {
                crate::tasks::unregister();
                if let Some(vbs) = legacy_autostart() {
                    std::fs::remove_file(&vbs).map_err(|e| format!("Не удалось удалить {}: {e}", vbs.display()))?;
                }
                Ok(())
            }
            Part::ClaudePolicy | Part::LeakGuard | Part::Browsers | Part::Killswitch => Ok(()),
        }
    }

    fn mark_off(&self) -> Result<(), String> {
        set_off()
    }
}

/// Windows: одно окно UAC - программа запускает сама себя (elevate.rs), и
/// там каждая часть снимается своей обычной операцией выключения.
#[cfg(target_os = "windows")]
fn admin_os(plan: &AdminPlan) -> Admin {
    let has = |p: Part| plan.parts.contains(&p);
    let request = crate::elevate::Request::Restore {
        claude_policy: has(Part::ClaudePolicy),
        leak_guard: has(Part::LeakGuard),
        browsers: if has(Part::Browsers) { plan.browsers.clone() } else { Vec::new() },
        killswitch: has(Part::Killswitch),
    };
    match crate::elevate::run("restore", &request) {
        Err(e) => Admin::Failed(e),
        Ok(o) if o.cancelled => Admin::Cancelled,
        Ok(o) => match o.result.as_deref().map(parse_elevated) {
            Some(Ok(errors)) => Admin::Ran(errors),
            Some(Err(e)) => Admin::Failed(e),
            None => Admin::Failed(format!("Не удалось выполнить с правами администратора ({})", o.detail)),
        },
    }
}

/// Итог elevated-процесса: `{"ok":true,"status":{"claude_policy":null,…}}`,
/// у части - null или текст ошибки.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_elevated(payload: &str) -> Result<Vec<(Part, String)>, String> {
    let v: serde_json::Value =
        serde_json::from_str(payload.trim()).map_err(|e| format!("Некорректный ответ операции: {e}"))?;
    if v["ok"] != true {
        return Err(v["error"].as_str().unwrap_or("Не удалось выполнить с правами администратора").to_string());
    }
    let mut out = Vec::new();
    if let Some(map) = v["status"].as_object() {
        for (name, error) in map {
            if let (Some(part), Some(e)) = (Part::from_name(name), error.as_str()) {
                out.push((part, e.to_string()));
            }
        }
    }
    Ok(out)
}

/// macOS: одно окно пароля. Каждая часть - тот же вызов скрипта, что делает
/// её обычное выключение (`… | /bin/sh -s -- Disable`); строки итога
/// помечены именем части.
#[cfg(not(target_os = "windows"))]
fn admin_os(plan: &AdminPlan) -> Admin {
    let apple = format!(
        "do shell script \"{}\" with prompt \"Clod Helper снимает свои настройки и возвращает всё как было.\" with administrator privileges",
        mac::shell(plan)
    );
    let out = match std::process::Command::new("/usr/bin/osascript").args(["-e", &apple]).output() {
        Ok(out) => out,
        Err(e) => return Admin::Failed(format!("Не удалось запросить права администратора: {e}")),
    };
    if String::from_utf8_lossy(&out.stderr).contains("-128") {
        return Admin::Cancelled;
    }
    if !out.status.success() {
        return Admin::Failed(format!(
            "Не удалось выполнить с правами администратора: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Admin::Ran(mac::parse(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(any(not(target_os = "windows"), test))]
mod mac {
    use super::{AdminPlan, Part, BROWSERS};
    use base64::Engine;

    const POLICY: &str = include_str!("../resources/claude-proxy-policy.sh");
    const GUARD: &str = include_str!("../resources/leak-guard.sh");
    const BROWSER: &str = include_str!("../resources/browser-proxy-policy.sh");

    /// Команда для root. Внутри строки AppleScript - без двойных кавычек;
    /// домены - только из своего списка. Всегда `exit 0`: osascript теряет
    /// вывод команды, завершившейся с ошибкой.
    pub(super) fn shell(plan: &AdminPlan) -> String {
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        let disable = |tag: &str, script: &str, arg: &str| {
            format!("/usr/bin/printf '{tag} '; /bin/echo {} | /usr/bin/base64 -D | /bin/sh -s -- Disable{arg}; /bin/echo; ", b64(script))
        };
        let mut shell = String::new();
        if plan.parts.contains(&Part::ClaudePolicy) {
            shell.push_str(&disable(Part::ClaudePolicy.name(), POLICY, ""));
        }
        if plan.parts.contains(&Part::LeakGuard) {
            shell.push_str(&disable(Part::LeakGuard.name(), GUARD, ""));
        }
        if plan.parts.contains(&Part::Browsers) {
            for domain in plan.browsers.iter().filter(|d| BROWSERS.contains(&d.as_str())) {
                shell.push_str(&disable(Part::Browsers.name(), BROWSER, &format!(" {domain}")));
            }
        }
        shell.push_str("exit 0");
        shell
    }

    /// Строки «<часть> {json}»; do shell script меняет переводы строк на \r.
    /// Строка без метки относится к последней метке (скрипт мог что-то
    /// напечатать до своего итога).
    pub(super) fn parse(stdout: &str) -> Vec<(Part, String)> {
        let mut out: Vec<(Part, String)> = Vec::new();
        let mut current = None;
        for line in stdout.split(['\r', '\n']) {
            let line = line.trim();
            let tagged = line.split_once(' ').and_then(|(tag, rest)| Some((Part::from_name(tag)?, rest)));
            let (part, json) = match tagged {
                Some((part, rest)) => {
                    current = Some(part);
                    (part, rest)
                }
                None => match current {
                    Some(part) => (part, line),
                    None => continue,
                },
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(json.trim()) else { continue };
            if v["ok"] == true {
                continue;
            }
            let error = v["error"].as_str().unwrap_or("ошибка").to_string();
            match out.iter_mut().find(|(p, _)| *p == part) {
                Some((_, e)) if !e.contains(&error) => e.push_str(&format!("; {error}")),
                Some(_) => {}
                None => out.push((part, error)),
            }
        }
        out
    }
}

// ─── Команды ─────────────────────────────────────────────────────

/// Отключено ли (для полосы в окне и раздела «Настройки»).
#[tauri::command]
pub fn restore_state() -> RestoreState {
    state()
}

/// «Отключить и вернуть как было». Окно UAC (macOS - пароль), если
/// включено то, что требует прав.
#[tauri::command]
pub async fn restore_run(app: AppHandle) -> Result<Report, String> {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("Отключение уже идёт".into());
    }
    let running = Running;
    // Пока идёт отключение, тихая установка обновления ждёт.
    let busy = crate::auto_update::busy_guard();
    let report = tokio::task::spawn_blocking(move || {
        let _busy = busy;
        run(&System { app })
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    drop(running);
    tracing::info!(
        "вернуть как было: off={} cancelled={} шаги={:?}",
        report.off,
        report.cancelled,
        report.steps.iter().map(|s| (s.part.name(), s.state)).collect::<Vec<_>>()
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Подменная система: что включено, что делают выключения и окно прав.
    #[derive(Default)]
    struct Fake {
        on: RefCell<Vec<Part>>,
        browsers: Vec<String>,
        /// Ошибки чтения состояния (часть считается включённой).
        read_errors: Vec<(Part, String)>,
        /// Что ответит окно прав.
        admin: Option<Admin>,
        /// Части, которые окно прав не сняло.
        admin_keeps: Vec<Part>,
        /// Ошибки выключения без прав.
        off_errors: Vec<(Part, String)>,
        /// Выключение «прошло», а часть осталась.
        sticky: Vec<Part>,
        mark_error: Option<String>,
        log: RefCell<Vec<String>>,
        plans: RefCell<Vec<AdminPlan>>,
    }

    impl Fake {
        fn with(on: &[Part]) -> Self {
            Fake { on: RefCell::new(on.to_vec()), ..Default::default() }
        }
        fn log(&self) -> Vec<String> {
            self.log.borrow().clone()
        }
    }

    impl Host for Fake {
        fn scan(&self) -> Found {
            self.log.borrow_mut().push("scan".into());
            let mut f = Found { browsers: self.browsers.clone(), claude_running: true, ..Default::default() };
            for p in self.on.borrow().iter() {
                f.note(*p, Ok(true));
            }
            for (p, e) in &self.read_errors {
                if self.on.borrow().contains(p) {
                    f.errors.push((*p, e.clone()));
                }
            }
            f
        }
        fn admin(&self, plan: &AdminPlan) -> Admin {
            self.log.borrow_mut().push("admin".into());
            self.plans.borrow_mut().push(plan.clone());
            let outcome = self.admin.clone().unwrap_or(Admin::Ran(Vec::new()));
            if matches!(outcome, Admin::Ran(_)) {
                self.on.borrow_mut().retain(|p| !plan.parts.contains(p) || self.admin_keeps.contains(p));
            }
            outcome
        }
        fn turn_off(&self, part: Part) -> Result<(), String> {
            self.log.borrow_mut().push(format!("off:{}", part.name()));
            if let Some((_, e)) = self.off_errors.iter().find(|(p, _)| *p == part) {
                return Err(e.clone());
            }
            if !self.sticky.contains(&part) {
                self.on.borrow_mut().retain(|p| *p != part);
            }
            Ok(())
        }
        fn mark_off(&self) -> Result<(), String> {
            self.log.borrow_mut().push("mark".into());
            self.mark_error.clone().map_or(Ok(()), Err)
        }
    }

    const ALL: [Part; 9] = [
        Part::ClaudePolicy,
        Part::LeakGuard,
        Part::Browsers,
        Part::Killswitch,
        Part::SystemPac,
        Part::Env,
        Part::Autostart,
        Part::Bridge,
        Part::Task,
    ];

    fn states(r: &Report) -> Vec<(Part, StepState)> {
        r.steps.iter().map(|s| (s.part, s.state)).collect()
    }

    #[test]
    fn everything_off_admin_first_one_window_then_the_rest_in_order() {
        let mut fake = Fake::with(&ALL);
        fake.browsers = vec!["com.google.Chrome".into()];
        let r = run(&fake);
        assert!(r.off && !r.cancelled && r.error.is_none());
        assert!(r.steps.iter().all(|s| s.state == StepState::Done && s.error.is_none()), "{r:?}");
        assert_eq!(r.steps.iter().map(|s| s.part).collect::<Vec<_>>(), ALL);
        assert_eq!(
            fake.log(),
            [
                "scan", "admin", "scan", "mark", "off:system_pac", "off:env", "off:autostart", "off:bridge",
                "off:task", "scan"
            ],
            "одно окно прав, отметка до первого шага, мост - до задачи"
        );
        let plans = fake.plans.borrow();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].parts, Part::ADMIN);
        assert_eq!(plans[0].browsers, ["com.google.Chrome"]);
        assert!(r.claude_running);
    }

    #[test]
    fn refused_window_changes_nothing_and_keeps_the_bridge() {
        let mut fake = Fake::with(&[Part::ClaudePolicy, Part::LeakGuard, Part::Env, Part::Bridge, Part::Task]);
        fake.admin = Some(Admin::Cancelled);
        let r = run(&fake);
        assert!(r.cancelled && !r.off);
        assert_eq!(
            states(&r),
            [
                (Part::ClaudePolicy, StepState::Failed),
                (Part::LeakGuard, StepState::Failed),
                (Part::Env, StepState::Kept),
                (Part::Bridge, StepState::Kept),
                (Part::Task, StepState::Kept),
            ]
        );
        assert!(r.steps.iter().all(|s| s.error.is_none()));
        assert_eq!(fake.log(), ["scan", "admin"], "без отметки и без единого выключения");
    }

    #[test]
    fn part_left_after_the_window_blocks_the_rest_with_its_reason() {
        let mut fake = Fake::with(&[Part::ClaudePolicy, Part::LeakGuard, Part::Bridge]);
        fake.admin = Some(Admin::Ran(vec![(Part::LeakGuard, "Не удалось снять правила брандмауэра.".into())]));
        fake.admin_keeps = vec![Part::LeakGuard];
        let r = run(&fake);
        assert!(!r.cancelled && !r.off);
        assert_eq!(
            states(&r),
            [
                (Part::ClaudePolicy, StepState::Done),
                (Part::LeakGuard, StepState::Failed),
                (Part::Bridge, StepState::Kept),
            ]
        );
        assert_eq!(r.steps[1].error.as_deref(), Some("Не удалось снять правила брандмауэра."));
        assert!(!fake.log().contains(&"mark".to_string()));
    }

    #[test]
    fn window_that_did_not_start_reports_its_error_or_the_read_error() {
        let mut fake = Fake::with(&[Part::ClaudePolicy, Part::LeakGuard]);
        fake.admin = Some(Admin::Failed("Не удалось запросить права администратора: нет файла".into()));
        fake.read_errors = vec![(Part::ClaudePolicy, "Запись владения политикой Claude повреждена".into())];
        let r = run(&fake);
        assert!(!r.off && !r.cancelled);
        assert_eq!(r.steps[0].error.as_deref(), Some("Запись владения политикой Claude повреждена"));
        assert_eq!(r.steps[1].error.as_deref(), Some("Не удалось запросить права администратора: нет файла"));

        // Окно отработало без ошибки, а часть осталась - общий текст.
        let mut fake = Fake::with(&[Part::LeakGuard]);
        fake.admin_keeps = vec![Part::LeakGuard];
        let r = run(&fake);
        assert_eq!(r.steps[0].error.as_deref(), Some(STILL_ON));
    }

    #[test]
    fn without_admin_parts_there_is_no_window() {
        let fake = Fake::with(&[Part::Env, Part::Bridge, Part::Task]);
        let r = run(&fake);
        assert!(r.off);
        assert_eq!(fake.log(), ["scan", "mark", "off:env", "off:bridge", "off:task", "scan"]);
        assert!(fake.plans.borrow().is_empty());
    }

    #[test]
    fn user_parts_fail_one_by_one_without_stopping_the_rest() {
        let mut fake = Fake::with(&[Part::SystemPac, Part::Env, Part::Bridge, Part::Task]);
        fake.off_errors = vec![(Part::Env, "Нет доступа к переменным среды".into())];
        fake.sticky = vec![Part::Task];
        let r = run(&fake);
        assert!(r.off, "отключено: мост остановлен, осталось - в списке");
        assert_eq!(
            states(&r),
            [
                (Part::SystemPac, StepState::Done),
                (Part::Env, StepState::Failed),
                (Part::Bridge, StepState::Done),
                (Part::Task, StepState::Failed),
            ]
        );
        assert_eq!(r.steps[1].error.as_deref(), Some("Нет доступа к переменным среды"));
        assert_eq!(r.steps[3].error.as_deref(), Some(STILL_ON), "выключение «прошло», а задача на месте");
    }

    #[test]
    fn nothing_on_just_marks_off() {
        let fake = Fake::with(&[]);
        let r = run(&fake);
        assert!(r.off && r.steps.is_empty());
        assert_eq!(fake.log(), ["scan", "mark", "scan"]);

        let mut fake = Fake::with(&[Part::Bridge]);
        fake.mark_error = Some("Не удалось сохранить отметку «отключено» (диск)".into());
        let r = run(&fake);
        assert!(r.off, "в этом запуске отключено");
        assert!(r.error.as_deref().unwrap().contains("отметку"));
        assert_eq!(states(&r), [(Part::Bridge, StepState::Done)], "мост всё равно остановлен");
    }

    #[test]
    fn report_uses_the_names_the_window_knows() {
        let r = Report {
            steps: vec![Step { part: Part::ClaudePolicy, state: StepState::Kept, error: None }],
            ..Default::default()
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["steps"][0]["part"], "claude_policy");
        assert_eq!(v["steps"][0]["state"], "kept");
        for p in ALL {
            assert_eq!(serde_json::to_value(p).unwrap(), p.name());
            assert_eq!(Part::from_name(p.name()), Some(p));
        }
        assert_eq!(Part::from_name("evil"), None);
    }

    #[test]
    fn mark_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("clod-helper-restore-test-{}", std::process::id()));
        let path = dir.join(MARK_FILE);
        assert_eq!(read_mark(&path), None);
        write_mark(&path, &Mark { since: 42 }).unwrap();
        assert_eq!(read_mark(&path), Some(Mark { since: 42 }));
        std::fs::write(&path, "{broken").unwrap();
        assert_eq!(read_mark(&path), None, "битый файл - не отметка");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn elevated_result_per_part() {
        let ok = r#"{"ok":true,"status":{"claude_policy":null,"leak_guard":"Не удалось снять правила брандмауэра.","unknown":"x"},"error":null}"#;
        assert_eq!(parse_elevated(ok).unwrap(), [(Part::LeakGuard, "Не удалось снять правила брандмауэра.".to_string())]);
        assert!(parse_elevated(r#"{"ok":true,"status":{},"error":null}"#).unwrap().is_empty());
        assert_eq!(
            parse_elevated(r#"{"ok":false,"status":null,"error":"Нужны права администратора."}"#).unwrap_err(),
            "Нужны права администратора."
        );
        assert!(parse_elevated("not json").is_err());
    }

    #[test]
    fn mac_shell_disables_each_part_in_one_command() {
        let plan = AdminPlan {
            parts: vec![Part::ClaudePolicy, Part::LeakGuard, Part::Browsers],
            browsers: vec!["com.google.Chrome".into(), "evil; rm -rf /".into(), "com.brave.Browser".into()],
        };
        let shell = mac::shell(&plan);
        assert!(!shell.contains('"'), "команда живёт внутри строки AppleScript");
        assert!(shell.ends_with("exit 0"));
        assert_eq!(shell.matches("/bin/sh -s -- Disable").count(), 4, "{shell}");
        assert!(shell.contains("Disable com.google.Chrome;") && shell.contains("Disable com.brave.Browser;"));
        assert!(!shell.contains("evil"), "чужой домен не попадает в команду");
        for tag in ["'claude_policy '", "'leak_guard '", "'browsers '"] {
            assert!(shell.contains(tag), "{tag}");
        }
        let only_guard = mac::shell(&AdminPlan { parts: vec![Part::LeakGuard], browsers: Vec::new() });
        assert_eq!(only_guard.matches("Disable").count(), 1);
    }

    #[test]
    fn mac_output_lines_give_errors_per_part() {
        let out = "junk {\"ok\":false,\"error\":\"x\"}\rclaude_policy {\"ok\":true,\"status\":{},\"error\":null}\r\rleak_guard launchctl: not loaded\r{\"ok\":false,\"status\":null,\"error\":\"Нужны права администратора.\"}\rbrowsers {\"ok\":false,\"error\":\"A\"}\nbrowsers {\"ok\":false,\"error\":\"B\"}\rbrowsers {\"ok\":false,\"error\":\"A\"}\rjunk";
        assert_eq!(
            mac::parse(out),
            [(Part::LeakGuard, "Нужны права администратора.".to_string()), (Part::Browsers, "A; B".to_string())]
        );
    }

    #[test]
    fn browsers_are_the_ones_policies_know() {
        for app in ["Google Chrome.app", "brave.exe", "msedge.exe", "Chromium.app"] {
            let domain = crate::browser_policy::policy_domain(app).unwrap();
            assert!(BROWSERS.contains(&domain), "{domain}");
        }
    }
}
