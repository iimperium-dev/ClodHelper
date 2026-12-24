//! Управление шимом `local-proxy.py` - статус, старт/стоп/рестарт, ping-тест.
//!
//! Шим - это Python-процесс который слушает 127.0.0.1:8889 и форвардит трафик в
//! купленный HTTP-прокси с автоматической авторизацией. Устанавливается через
//! `claude-desktop-setup.ps1`, автозапускается через .vbs в Startup-папке.
//!
//! Этот модуль читает рантайм-состояние:
//! - какой PID Python-процесса слушает 8889
//! - какой upstream-прокси и listen-порт прокидываются в argv
//! - uptime процесса
//! - живой ли HTTP-ответ через сам шим
//!
//! Старт/стоп используют тот же .vbs-механизм что и инсталлятор - это
//! сохраняет инвариант "после ребута шим запустится так же как сейчас".

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Пользователь явно остановил мост (кнопка «Остановить»/меню трея). Пока флаг
/// взведён, watchdog НЕ поднимает мост - иначе ручная остановка жила бы 5 сек
/// и кнопка была бы бесполезной. Любой явный start() снимает флаг; при старте
/// приложения флаг чист → авто-подъём работает как обычно.
static MANUALLY_STOPPED: AtomicBool = AtomicBool::new(false);

/// Мост остановлен пользователем намеренно? (для трей-монитора: не пугать
/// уведомлением «мост упал», когда человек сам нажал «Остановить».)
pub(crate) fn manually_stopped() -> bool {
    MANUALLY_STOPPED.load(Ordering::Relaxed)
}

/// Мост на паузе с прошлого запуска программы: держать остановленным, как
/// после «Остановить» (watchdog его не поднимает).
pub(crate) fn hold_stopped() {
    MANUALLY_STOPPED.store(true, Ordering::Relaxed);
}

pub const LISTEN_PORT: u16 = 8889;
/// Легаси python-мост (для миграции/детекта старых установок).
const SHIM_FILENAME: &str = "local-proxy.py";
/// Новый мост - самостоятельный exe (НЕ python.exe). Критично: killswitch
/// блокирует python.exe, а мост на python.exe душил сам себя. exe-мост под
/// своим именем не попадает под блок → killswitch не рубит собственный мост.
#[cfg(target_os = "windows")]
pub const BRIDGE_EXE: &str = "clod-bridge.exe";
#[cfg(not(target_os = "windows"))]
pub const BRIDGE_EXE: &str = "clod-bridge";
const INSTALL_DIR_REL: &str = "ClaudeDesktopProxy";
#[cfg(target_os = "windows")]
const STARTUP_VBS_NAME: &str = "ClaudeDesktopProxy.vbs";

/// Статус шима: жив или нет, и метаданные о процессе если жив.
#[derive(Debug, Clone, Serialize)]
pub struct ShimStatus {
    pub running: bool,
    pub pid: Option<u32>,
    pub uptime_sec: Option<u64>,
    pub listen: Option<String>,
    /// Upstream URL с замаскированным паролем (`http://login:****@host:port`).
    pub upstream_masked: Option<String>,
    pub upstream_host: Option<String>,
    pub upstream_port: Option<u16>,
}

impl ShimStatus {
    fn down() -> Self {
        Self {
            running: false,
            pid: None,
            uptime_sec: None,
            listen: None,
            upstream_masked: None,
            upstream_host: None,
            upstream_port: None,
        }
    }
}

/// Результат "Тест" - HTTP-запрос через шим до публичного echo-сервиса.
#[derive(Debug, Clone, Serialize)]
pub struct ShimTestResult {
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
    /// IP-адрес что виден интернету (после прохождения через шим+upstream).
    /// Помогает увидеть страну выходного прокси.
    pub external_ip: Option<String>,
}

// ─── Status ──────────────────────────────────────────────────────

/// Найти python-процесс который запущен с `local-proxy.py` и собрать статус.
pub fn status() -> ShimStatus {
    let Ok(mut sys) = process_table().lock() else {
        return ShimStatus::down();
    };
    refresh_process_table(&mut sys);

    for (pid, proc) in sys.processes() {
        let name = proc.name().to_string_lossy().to_lowercase();
        // Новый мост: clod-bridge.exe. Легаси: python*.exe с local-proxy.py.
        let is_bridge_exe = name == BRIDGE_EXE;
        let is_legacy_python = name.starts_with("python") || name.starts_with("py.exe");
        if !is_bridge_exe && !is_legacy_python {
            continue;
        }
        let cmdline_parts: Vec<String> = proc
            .cmd()
            .iter()
            .map(|s| s.to_string_lossy().to_string())
            .collect();
        let cmdline = cmdline_parts.join(" ");
        // exe-мост опознаём по имени; python-мост - по наличию local-proxy.py в argv.
        if is_legacy_python && !cmdline.contains(SHIM_FILENAME) {
            continue;
        }

        // Парсим --upstream и --listen из argv.
        let (upstream_raw, listen) = parse_argv(&cmdline_parts);
        let (upstream_masked, upstream_host, upstream_port) =
            split_upstream(upstream_raw.as_deref());

        // start_time() - секунды с EPOCH; сравнивать надо с текущим epoch-
        // временем. (System::uptime() - секунды с БУТА: разница уходила в
        // минус → saturating 0 → UI вечно показывал «-».)
        let now_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let uptime = now_epoch.saturating_sub(proc.start_time());

        return ShimStatus {
            running: true,
            pid: Some(pid.as_u32()),
            uptime_sec: Some(uptime),
            listen: Some(listen.unwrap_or_else(|| format!("127.0.0.1:{LISTEN_PORT}"))),
            upstream_masked,
            upstream_host,
            upstream_port,
        };
    }

    ShimStatus::down()
}

/// Одна таблица процессов на всё приложение. Раньше каждый вызов status()
/// (UI каждые 5с + watchdog каждые 5с) собирал с нуля ВСЁ о каждом процессе
/// системы - CPU, память, диск, окружение, cwd: ~6% CPU в простое на Mac.
fn process_table() -> &'static std::sync::Mutex<System> {
    static TABLE: std::sync::OnceLock<std::sync::Mutex<System>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| std::sync::Mutex::new(System::new()))
}

/// Обновить только список процессов + argv (argv читается один раз на PID).
fn refresh_process_table(sys: &mut System) {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_cmd(UpdateKind::OnlyIfNotSet),
    );
}

/// Мост слушает свой порт? Дешёвый TCP-connect вместо скана процессов -
/// основной сигнал для watchdog'а.
pub(crate) fn port_alive() -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], LISTEN_PORT));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok()
}

fn parse_argv(argv: &[String]) -> (Option<String>, Option<String>) {
    let mut upstream = None;
    let mut listen = None;
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--upstream" if i + 1 < argv.len() => {
                if upstream.is_none() {
                    upstream = Some(argv[i + 1].clone());
                }
                i += 2;
            }
            // Мост ≥1.5 получает пул файлом (пароль не светится в ps).
            "--upstream-file" if i + 1 < argv.len() => {
                if upstream.is_none() {
                    upstream = std::fs::read_to_string(&argv[i + 1]).ok().and_then(|t| {
                        t.lines()
                            .map(str::trim)
                            .find(|l| !l.is_empty() && !l.starts_with('#'))
                            .map(String::from)
                    });
                }
                i += 2;
            }
            "--listen" if i + 1 < argv.len() => {
                listen = Some(argv[i + 1].clone());
                i += 2;
            }
            _ => i += 1,
        }
    }
    (upstream, listen)
}

fn split_upstream(
    url: Option<&str>,
) -> (Option<String>, Option<String>, Option<u16>) {
    let url = match url {
        Some(s) => s,
        None => return (None, None, None),
    };
    match url::Url::parse(url) {
        Ok(u) => {
            let host = u.host_str().unwrap_or("").to_string();
            let port = u.port();
            let user = u.username();
            let masked = if user.is_empty() {
                format!("{}://{}:{}", u.scheme(), host, port.unwrap_or(0))
            } else {
                format!(
                    "{}://{}:****@{}:{}",
                    u.scheme(),
                    user,
                    host,
                    port.unwrap_or(0)
                )
            };
            (Some(masked), Some(host), port)
        }
        Err(_) => (None, None, None),
    }
}

// ─── Stop ────────────────────────────────────────────────────────

/// Убить все процессы шима (по argv-match). Возвращает кол-во убитых.
pub fn stop() -> Result<usize, String> {
    // Ручная остановка: watchdog не должен воскрешать мост через 5с.
    MANUALLY_STOPPED.store(true, Ordering::Relaxed);
    // Сначала останавливаем задачу Планировщика (если есть): её runner-
    // супервизор иначе перезапустит убитый мост через 5 секунд.
    crate::tasks::stop_ignore_errors();

    let mut sys = process_table()
        .lock()
        .map_err(|_| "Внутренняя ошибка: таблица процессов".to_string())?;
    refresh_process_table(&mut sys);

    let mut killed = 0usize;
    for (_pid, proc) in sys.processes() {
        let name = proc.name().to_string_lossy().to_lowercase();
        let is_bridge_exe = name == BRIDGE_EXE;
        let is_legacy_python = name.starts_with("python") || name.starts_with("py.exe");
        if !is_bridge_exe && !is_legacy_python {
            continue;
        }
        // exe-мост - по имени; python-мост - по local-proxy.py в argv.
        let kill_it = if is_bridge_exe {
            true
        } else {
            let cmdline: String = proc
                .cmd()
                .iter()
                .map(|s| s.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(" ");
            cmdline.contains(SHIM_FILENAME)
        };
        if kill_it && proc.kill() {
            killed += 1;
        }
    }
    // Дать ОС секунду на освобождение порта.
    std::thread::sleep(Duration::from_millis(500));
    Ok(killed)
}

// ─── Start ───────────────────────────────────────────────────────

/// Запустить мост. Если задача Планировщика устарела (например, ссылается на
/// удалённый runner-vbs), пересоздать её из текущих настроек и попробовать ещё
/// раз. Легаси .vbs из Startup остаётся последним fallback для старых установок.
pub fn start() -> Result<(), String> {
    // Явный запуск снимает ручную остановку - watchdog снова сторожит.
    MANUALLY_STOPPED.store(false, Ordering::Relaxed);
    // И паузу на время (кнопка, трей, перезапуск при смене настроек, таймер).
    crate::bridge_pause::clear();
    // И отметку «Отключить и вернуть как было»: программу включили снова.
    crate::restore::bridge_started();
    // Человек сам запустил мост (или сменил настройки): у watchdog'а
    // сбрасывается пауза, а самовосстановление задачи снова разрешено.
    WATCHDOG_KICK.store(true, Ordering::Relaxed);
    SELF_HEAL_REGISTERED.store(false, Ordering::Relaxed);
    start_inner()
}

/// Самовосстановление задачи из start() уже было в этом запуске программы.
/// Без этого флага watchdog на каждом круге пересоздавал задачу заново.
static SELF_HEAL_REGISTERED: AtomicBool = AtomicBool::new(false);

/// Текст «процесс моста не появился» с причиной от системы, если она есть
/// (macOS: код выхода моста из launchd; Windows: итог задачи в Планировщике,
/// на месте ли её файл и запускается ли exe моста).
fn with_exit_hint(text: &str) -> String {
    match crate::tasks::exit_hint() {
        Some(h) => format!("{text}; {h}"),
        None => text.to_string(),
    }
}

/// Мост не запускается, потому что не добавлено ни одного прокси.
pub const NO_PROXY_TEXT: &str = "Прокси не добавлен. Добавьте прокси в разделе «Прокси», и мост запустится";

fn start_inner() -> Result<(), String> {
    // Уже запущенный вручную мост тоже считается успехом. Настройку задачи
    // отдельно выполняет кнопка «Исправить» и фоновая миграция.
    if status().running {
        return Ok(());
    }
    // Без прокси мост не запускается. Раньше дальше шли попытки задачи и
    // старого .vbs, и человек видел непонятное «Не найден ...vbs».
    if crate::settings::bridge_upstreams(&crate::settings::load()).is_empty() {
        return Err(NO_PROXY_TEXT.to_string());
    }
    // Файл моста пропал (антивирус) - вернуть из копии в программе.
    crate::bridge_file::ensure(false)?;

    let mut task_error = None;
    if crate::tasks::is_registered() {
        match crate::tasks::start() {
            Ok(()) if wait_for_bridge_process() => return Ok(()),
            Ok(()) => {
                task_error = Some(
                    with_exit_hint("задача запущена, но процесс моста не появился (возможно, задача ссылается на удалённый файл)"),
                );
            }
            Err(e) => task_error = Some(e),
        }
        // Остановить зависший wscript/старую задачу перед заменой действия.
        crate::tasks::stop_ignore_errors();
    }

    // Самовосстановление: если старый .vbs удалён или задача устарела,
    // регистрируем актуальное действие из установленного exe и settings.
    // Один раз за запуск программы (или за действие человека): если и
    // свежая задача не помогла, пересоздавать её по кругу бесполезно.
    if bridge_exe_path().is_some_and(|exe| exe.exists())
        && !SELF_HEAL_REGISTERED.swap(true, Ordering::Relaxed)
    {
        if let Some(proxy_url) = crate::settings::load().proxy_url {
            match crate::tasks::register(&proxy_url) {
                Ok(()) => match crate::tasks::start() {
                    Ok(()) if wait_for_bridge_process() => return Ok(()),
                    Ok(()) => {
                        task_error = Some(
                            with_exit_hint("новая задача запущена, но процесс моста не появился"),
                        );
                    }
                    Err(e) => task_error = Some(e),
                },
                Err(e) => task_error = Some(e),
            }
            crate::tasks::stop_ignore_errors();
        }
    }

    // Планировщик отказал в доступе (задачу создал другой пользователь или
    // администратор, пересоздать её нельзя) - поднять мост напрямую.
    #[cfg(target_os = "windows")]
    if task_error.as_deref().is_some_and(crate::tasks::register_denied) {
        if let Some(proxy_url) = crate::settings::load().proxy_url {
            match crate::tasks::start_direct(&proxy_url) {
                Ok(()) if wait_for_bridge_process() => return Ok(()),
                Ok(()) => {}
                Err(e) => task_error = task_error.map(|t| format!("{t}; {e}")),
            }
        }
    }

    // Не маскировать отсутствие самого бинарника под поломанный Startup .vbs.
    // Defender может убрать exe в карантин, и повторный запуск тогда не поможет.
    if let Some(exe) = bridge_exe_path().filter(|path| !path.exists()) {
        if !shim_script_path().is_some_and(|path| path.exists()) {
            #[cfg(target_os = "windows")]
            return Err(format!(
                "Не найден {}. Проверьте журнал защиты Windows: файл мог быть помещён в карантин.",
                exe.display()
            ));
            #[cfg(not(target_os = "windows"))]
            return Err(format!(
                "Не найден {}. Пройдите мастер установки Clod Helper заново.",
                exe.display()
            ));
        }
    }

    start_legacy(task_error)
}

/// Совместимость с совсем старыми установками, у которых ещё нет exe или
/// сохранённого proxy_url для регистрации задачи: Startup .vbs.
#[cfg(target_os = "windows")]
fn start_legacy(task_error: Option<String>) -> Result<(), String> {
    let legacy_vbs = startup_vbs_path();
    if let Some(error) = task_error.as_ref() {
        if legacy_vbs.as_ref().map(|path| path.exists()) != Some(true) {
            return Err(format!("Не удалось запустить мост: {error}"));
        }
    }
    let vbs = legacy_vbs.ok_or_else(|| "Не нашёл папку Startup".to_string())?;
    if !vbs.exists() {
        return Err(format!(
            "Не найден {}. Перенастройте автозапуск в Clod Helper.",
            vbs.display()
        ));
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new("wscript.exe");
    cmd.arg(&vbs);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn()
        .map_err(|e| format!("Не смог запустить {}: {e}", vbs.display()))?;
    // Дать процессу время поднять listener.
    std::thread::sleep(Duration::from_millis(700));
    Ok(())
}

/// На macOS легаси-автозапуска через .vbs не бывает: задача (LaunchAgent) -
/// единственный путь запуска.
#[cfg(not(target_os = "windows"))]
fn start_legacy(task_error: Option<String>) -> Result<(), String> {
    Err(match task_error {
        Some(e) => format!("Не удалось запустить мост: {e}"),
        None => "Автозапуск моста не настроен - пройдите мастер установки".into(),
    })
}

/// Дождаться появления процесса после запуска через Планировщик. Его команда
/// может вернуть успех даже когда вложенный wscript не нашёл runner-vbs.
/// Порт проверяется часто (дёшево), полный скан процессов - раз в секунду:
/// мост мог подняться, но ещё не открыть порт. Ждём не больше 5 секунд
/// (на Windows отказ в подключении к закрытому порту сам длится до 0,5 с).
fn wait_for_bridge_process() -> bool {
    let started = std::time::Instant::now();
    let mut scanned = started;
    while started.elapsed() < Duration::from_secs(5) {
        if port_alive() {
            return true;
        }
        if scanned.elapsed() >= Duration::from_secs(1) {
            if status().running {
                return true;
            }
            scanned = std::time::Instant::now();
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    status().running
}

/// Идёт перезапуск (stop + start): watchdog не вмешивается и ничего не шлёт.
static RESTARTING: AtomicBool = AtomicBool::new(false);
/// Мост хоть раз был жив в этом запуске программы.
static SEEN_ALIVE: AtomicBool = AtomicBool::new(false);

pub fn restart() -> Result<(), String> {
    RESTARTING.store(true, Ordering::Relaxed);
    let r = stop().and_then(|_| start());
    RESTARTING.store(false, Ordering::Relaxed);
    r
}

/// Сообщать ли серверу о падении моста: только если в этом запуске мост уже
/// был жив, прокси настроен и это не перезапуск. Иначе уйдут ложные
/// start_failed до мастера и revived при перезапуске.
fn should_report_bridge(seen_alive: bool, proxy_set: bool, restarting: bool) -> bool {
    seen_alive && proxy_set && !restarting
}

// ─── Watchdog (авто-подъём упавшего шима) ────────────────────────

/// Интервал опроса живости шима. 5с - баланс: быстро поднять после падения,
/// но не дёргать sysinfo слишком часто.
const WATCHDOG_INTERVAL_SEC: u64 = 5;
/// Потолок паузы между неудачными попытками поднять мост.
/// Не больше минуты: пока моста нет, переменные прокси ведут в никуда, и
/// вернувшийся файл моста (например, из карантина) должен подняться быстро.
const WATCHDOG_MAX_BACKOFF_SEC: u64 = 60;

/// Человек сам запустил мост или сменил настройки (любой вызов start()):
/// watchdog забывает накопленную паузу и пробует сразу.
static WATCHDOG_KICK: AtomicBool = AtomicBool::new(false);

/// Пауза после `failures` неудачных попыток подряд: 5, 10, 20, 40, 60 с.
/// Без неё мост, который не поднимается (нет файла, битая задача), каждые
/// 5 с стоил два скана процессов, перерегистрацию задачи и запись в журнал.
fn watchdog_backoff(failures: u32) -> Duration {
    let secs = WATCHDOG_INTERVAL_SEC
        .saturating_mul(1u64 << failures.saturating_sub(1).min(16))
        .min(WATCHDOG_MAX_BACKOFF_SEC);
    Duration::from_secs(secs)
}

/// Неудачные попытки watchdog'а подряд.
#[derive(Default)]
struct Retry {
    failures: u32,
    /// Раньше этого времени не пробовать снова.
    next_at: Option<std::time::Instant>,
    /// Последняя ошибка: одну и ту же не пишем в журнал на каждом круге.
    last_error: Option<String>,
}

impl Retry {
    fn due(&self, now: std::time::Instant) -> bool {
        self.next_at.map_or(true, |t| now >= t)
    }

    /// Попытка не удалась. true - ошибка новая, о ней стоит написать.
    fn failed(&mut self, error: &str, now: std::time::Instant) -> bool {
        self.failures = self.failures.saturating_add(1);
        self.next_at = Some(now + watchdog_backoff(self.failures));
        let fresh = self.last_error.as_deref() != Some(error);
        self.last_error = Some(error.to_string());
        fresh
    }
}

/// Фоновый супервайзер: раз в WATCHDOG_INTERVAL_SEC проверяет, жив ли шим, и
/// если упал - поднимает через start(). Это закрывает корневую боль: при пике
/// деплоя (ssh/scp/docker через тот же upstream-прокси) python-процесс мог
/// падать, и связь Claude Code пропадала НАМЕРТВО до ручного «Перезапустить».
/// Теперь упавший шим поднимается сам за ~5с, деплой/стрим не «гаснут».
///
/// Запускается в отдельном OS-потоке (не async) - sysinfo синхронный, а нам
/// нужен надёжный бесконечный цикл, переживающий любые ошибки start().
/// Анти-флаппинг: после успешного подъёма ждём дольше, чтобы не штормить
/// рестартами, если шим падает сразу (например, занят порт / битый upstream).
/// Не поднимается совсем - пауза растёт до 5 минут (watchdog_backoff) и
/// сбрасывается, как только мост жив или человек сам нажал «Запустить».
/// Прокси не настроен (до мастера) - поднимать нечего, start() не зовём.
pub fn spawn_watchdog() {
    std::thread::spawn(|| {
        // дать инсталлятору/автозапуску время на первый старт, чтобы watchdog
        // не пытался поднять параллельно поднимающийся при логине шим.
        std::thread::sleep(Duration::from_secs(WATCHDOG_INTERVAL_SEC));
        let mut consecutive_revivals: u32 = 0;
        let mut retry = Retry::default();
        // Переменные прокси, снятые «Остановить мост», возвращаем, как только
        // мост снова жив (автозапуск, перезагрузка) - один раз на подъём.
        let mut env_checked = false;
        loop {
            if WATCHDOG_KICK.swap(false, Ordering::Relaxed) {
                retry = Retry::default();
            }
            // Уважаем ручную остановку: «Остановить» значит остановить,
            // а не «поживи 5 секунд».
            // Мост на паузе ожил сам (задача при входе в систему после
            // быстрого запуска Windows) - пауза снята, сторожим как обычно.
            if MANUALLY_STOPPED.load(Ordering::Relaxed) && crate::bridge_pause::started_elsewhere(port_alive) {
                MANUALLY_STOPPED.store(false, Ordering::Relaxed);
            }
            if MANUALLY_STOPPED.load(Ordering::Relaxed) {
                env_checked = false;
                retry = Retry::default();
                std::thread::sleep(Duration::from_secs(WATCHDOG_INTERVAL_SEC));
                continue;
            }
            // Идёт перезапуск: не мешаем и не считаем это падением.
            if RESTARTING.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(WATCHDOG_INTERVAL_SEC));
                continue;
            }
            let now = std::time::Instant::now();
            // Порт отвечает - мост жив, скан процессов не нужен.
            let port_up = port_alive();
            let proxy_set = !port_up
                && !crate::settings::effective_proxies(&crate::settings::load()).is_empty();
            // Пора ли что-то делать с мёртвым мостом. Скан процессов - только
            // тогда: в паузе и без прокси он ничего не решает.
            let act = proxy_set && retry.due(now);
            if port_up || (act && status().running) {
                SEEN_ALIVE.store(true, Ordering::Relaxed);
                consecutive_revivals = 0;
                if retry.last_error.is_some() {
                    tracing::info!("watchdog: мост снова работает");
                }
                retry = Retry::default();
                if !env_checked {
                    env_checked = true;
                    crate::env_proxy::resume_after_start();
                }
            } else if act {
                let report = should_report_bridge(
                    SEEN_ALIVE.load(Ordering::Relaxed),
                    proxy_set,
                    RESTARTING.load(Ordering::Relaxed),
                );
                // шим мёртв - пытаемся поднять. start() идемпотентен.
                match start_inner() {
                    Ok(()) => {
                        consecutive_revivals += 1;
                        tracing::warn!(
                            "watchdog: шим был мёртв - поднял (попытка #{})",
                            consecutive_revivals
                        );
                        if report {
                            crate::telemetry::report_bridge("Мост не отвечал, поднят заново", "watchdog:revived");
                        }
                        retry = Retry::default();
                        // анти-флаппинг: шим поднимается и сразу падает (битый
                        // конфиг/порт) - тормозим, чтобы не штормить запусками.
                        if consecutive_revivals >= 3 {
                            retry.next_at = Some(now + Duration::from_secs(30));
                        }
                    }
                    Err(e) => {
                        let pause = watchdog_backoff(retry.failures.saturating_add(1)).as_secs();
                        if retry.failed(&e, std::time::Instant::now()) {
                            tracing::error!(
                                "watchdog: не смог поднять шим: {e} (следующая попытка через {pause} с)"
                            );
                            if report {
                                crate::telemetry::report_bridge(
                                    &format!("Мост не отвечал, поднять не вышло: {e}"),
                                    "watchdog:start_failed",
                                );
                            }
                        } else {
                            tracing::debug!("watchdog: та же ошибка, следующая попытка через {pause} с");
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(WATCHDOG_INTERVAL_SEC));
        }
    });
}

/// Путь легаси-автозапуска (.vbs в Startup). Оставлен для миграции: задача
/// Планировщика (tasks.rs) при регистрации удаляет его.
#[cfg(target_os = "windows")]
pub(crate) fn startup_vbs_path() -> Option<PathBuf> {
    let appdata = dirs::config_dir()?; // %APPDATA% on Windows
    Some(
        appdata
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join(STARTUP_VBS_NAME),
    )
}

pub(crate) fn install_dir() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join(INSTALL_DIR_REL))
}

/// Путь к местному clod-bridge.exe (установленная копия).
pub fn bridge_exe_path() -> Option<PathBuf> {
    install_dir().map(|d| d.join(BRIDGE_EXE))
}

/// Путь к local-proxy.py в установленной копии (легаси - для миграции/детекта).
pub fn shim_script_path() -> Option<PathBuf> {
    install_dir().map(|d| d.join(SHIM_FILENAME))
}

/// Скопировать мост из ресурсов в папку установки (мост уже остановлен).
///
/// macOS: перезапись подписанного бинарника НА МЕСТЕ ломает кэш подписи ядра
/// (тот же inode) - следующий запуск убивается SIGKILL. Поэтому копируем во
/// временный файл рядом, ставим +x, снимаем карантин (унаследован от
/// скачанного .app) и атомарно подменяем rename'ом: новый inode, а при сбое
/// копирования старый мост остаётся на месте.
#[cfg(not(target_os = "windows"))]
pub fn install_bridge_binary(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    let mut tmp = dst.as_os_str().to_owned();
    tmp.push(".new");
    let tmp = std::path::PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    if let Err(e) = std::fs::copy(src, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    crate::macos::set_mode(&tmp, 0o755);
    #[cfg(target_os = "macos")]
    crate::macos::strip_quarantine(&tmp);
    std::fs::rename(&tmp, dst)
}

#[cfg(target_os = "windows")]
pub fn install_bridge_binary(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::copy(src, dst).map(|_| ())
}

// Примечание: write_startup_vbs (легаси-автозапуск через Startup) удалён -
// автозапуск теперь регистрирует tasks::register (Планировщик + RestartOnFailure).

// ─── Test (ping) ─────────────────────────────────────────────────

/// Проверить что шим реально проксирует трафик: запрос на echo-сервис через
/// строгий вход моста → если получили IP - всё работает.
pub async fn test() -> ShimTestResult {
    // Программа отключена («Вернуть как было») и мост стоит: проверять нечего,
    // а совет «перезапустите мост» из test_via включил бы её снова.
    if crate::restore::is_off() && !tokio::task::spawn_blocking(port_alive).await.unwrap_or(false) {
        return test_fail(None, TEST_SWITCHED_OFF.into());
    }
    // Через строгий вход 8890 (только upstream): в умном режиме общий вход
    // пустил бы ipify напрямую, и тест показывал бы IP пользователя, а не
    // прокси. Проверяем ровно то, что видят AI-сервисы.
    // api.ipify.org возвращает чистый IP, малый, без auth, без CORS-капризов.
    test_via(crate::claude_policy::PROXY_URL, "https://api.ipify.org", test_timeout()).await
}

/// Сколько ждём ответа на проверке.
const TEST_TIMEOUT: Duration = Duration::from_secs(15);
/// С запасным путём к прокси: мост пробует напрямую, потом через VPN (в
/// худшем случае около 28 с, второй попытки после этого нет) - с запасом,
/// чтобы человек увидел причину моста, а не «нет ответа».
const TEST_TIMEOUT_FALLBACK: Duration = Duration::from_secs(35);

fn test_timeout() -> Duration {
    if crate::vpn_fallback::enabled() {
        TEST_TIMEOUT_FALLBACK
    } else {
        TEST_TIMEOUT
    }
}

/// Проверка, пока программа отключена.
const TEST_SWITCHED_OFF: &str = "Clod Helper отключён, мост не запущен. Включить снова можно в окне программы";

fn test_fail(latency_ms: Option<u64>, error: String) -> ShimTestResult {
    ShimTestResult { ok: false, latency_ms, error: Some(error), external_ip: None }
}

/// Запрос `target` через вход моста `bridge`. Текст ошибки - для человека:
/// его показывают мастер и кнопка «Проверить» на «Обзоре». Сырой текст
/// ошибки уходит в журнал.
async fn test_via(bridge: &str, target: &str, timeout: Duration) -> ShimTestResult {
    let started = std::time::Instant::now();
    let client = reqwest::Proxy::http(bridge)
        .and_then(|http| Ok((http, reqwest::Proxy::https(bridge)?)))
        .and_then(|(http, https)| reqwest::Client::builder().proxy(http).proxy(https).timeout(timeout).build());
    let client = match client {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("проверка через мост: {e:?}");
            return test_fail(None, "Проверку не удалось запустить. Перезапустите Clod Helper".into());
        }
    };
    match client.get(target).send().await {
        Ok(resp) => {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let latency = started.elapsed().as_millis() as u64;
            if status.is_success() && !body.trim().is_empty() {
                ShimTestResult {
                    ok: true,
                    latency_ms: Some(latency),
                    error: None,
                    external_ip: Some(body.trim().to_string()),
                }
            } else if status.as_u16() == 407 {
                test_fail(Some(latency), "Прокси не принял логин или пароль".into())
            } else {
                // Код - в журнал, человеку - что это значит.
                tracing::warn!("проверка через мост: сайт проверки ответил кодом {}", status.as_u16());
                test_fail(
                    Some(latency),
                    "Прокси на связи, но сайт проверки не ответил. Обычно это проходит за несколько минут".into(),
                )
            }
        }
        Err(e) => {
            tracing::warn!("проверка через мост не прошла: {e:?}");
            test_fail(None, test_error_text(&format!("{e:?}"), e.is_timeout(), timeout))
        }
    }
}

/// Ошибка запроса через мост - по-человечески. `chain` - отладочный вывод
/// ошибки reqwest со всеми причинами: отказ на CONNECT reqwest отдаёт только
/// текстом, без кода ответа.
fn test_error_text(chain: &str, timeout: bool, limit: Duration) -> String {
    let t = chain.to_lowercase();
    if timeout {
        return format!(
            "Прокси не ответил за {} секунд. Он перегружен, или ваш провайдер блокирует этот сервер",
            limit.as_secs()
        );
    }
    // Мост передаёт ответ прокси «нужен пароль» как есть.
    if t.contains("authorization required") || t.contains("proxyauthrequired") {
        return "Прокси не принял логин или пароль".into();
    }
    // Отказ на CONNECT без кода (reqwest его не отдаёт): 502 моста, когда ни
    // один прокси не открыл соединение, или ответ 5xx самого прокси, который
    // жив, но не пускает к сайту проверки. Поэтому без «прокси не отвечает».
    if t.contains("tunnel error: unsuccessful") || t.contains("tunnelunsuccessful") {
        return "Мост не смог открыть соединение через прокси".into();
    }
    // Сам мост не слушает: не запущен или его закрыл антивирус.
    if t.contains("refused") || t.contains("10061") || t.contains("os error 111") || t.contains("os error 61") {
        return "Мост не отвечает. Обычно помогает перезапуск моста".into();
    }
    if t.contains("certificate") || t.contains("tls") || t.contains("handshake") {
        return "Защищённое соединение через прокси не получилось. Так бывает, если прокси вмешивается в трафик".into();
    }
    if t.contains("unexpected end of file") || t.contains("unexpectedeof") || t.contains("reset") || t.contains("10054") {
        return "Соединение через прокси оборвалось. Проверьте адрес и порт прокси".into();
    }
    "Запрос через мост не прошёл".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_reports_only_after_it_was_alive() {
        assert!(!should_report_bridge(false, true, false), "мост ещё не был жив: старт до мастера");
        assert!(!should_report_bridge(true, false, false), "прокси не настроен");
        assert!(!should_report_bridge(true, true, true), "идёт перезапуск");
        assert!(should_report_bridge(true, true, false));
    }

    #[test]
    fn watchdog_pause_doubles_up_to_a_minute() {
        let got: Vec<u64> = (1..=9).map(|n| watchdog_backoff(n).as_secs()).collect();
        assert_eq!(got, [5, 10, 20, 40, 60, 60, 60, 60, 60]);
        assert_eq!(watchdog_backoff(0).as_secs(), 5, "до первой ошибки - обычный темп");
        assert_eq!(watchdog_backoff(u32::MAX).as_secs(), 60, "без переполнения");
    }

    #[test]
    fn watchdog_waits_after_failure_and_logs_each_error_once() {
        let t0 = std::time::Instant::now();
        let mut r = Retry::default();
        assert!(r.due(t0), "первая попытка - сразу");
        assert!(r.failed("нет файла", t0), "новая ошибка - в журнал");
        assert!(!r.due(t0 + Duration::from_secs(4)));
        assert!(r.due(t0 + Duration::from_secs(5)));
        assert!(!r.failed("нет файла", t0), "та же ошибка - молча");
        assert!(!r.due(t0 + Duration::from_secs(9)), "вторая пауза - 10 с");
        assert!(r.due(t0 + Duration::from_secs(10)));
        assert!(r.failed("порт занят", t0), "другая ошибка - снова в журнал");
        assert!(Retry::default().due(t0), "мост жив или «Запустить» - пауза сброшена");
    }

    /// Подставной мост: на каждое соединение читает запрос и отвечает `reply`
    /// (None - держит соединение и молчит).
    fn fake_bridge(reply: Option<&'static [u8]>) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                match reply {
                    Some(r) => drop(s.write_all(r)),
                    None => held.push(s),
                }
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    /// Проверка через мост: человек видит причину по-русски, а не текст reqwest.
    #[tokio::test]
    async fn test_errors_are_human() {
        let t = Duration::from_secs(5);
        let ok = test_via(&fake_bridge(Some(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\n1.2.3.4")), "http://ip.test/", t).await;
        assert!(ok.ok && ok.external_ip.as_deref() == Some("1.2.3.4"), "{ok:?}");

        // Прокси не принял пароль: мост передаёт 407 - на CONNECT и на обычном запросе.
        let auth = fake_bridge(Some(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n"));
        for target in ["https://ip.test/", "http://ip.test/"] {
            let r = test_via(&auth, target, t).await;
            assert_eq!(r.error.as_deref(), Some("Прокси не принял логин или пароль"), "{target}");
        }

        // Ни один прокси не открыл соединение - мост отвечает 502.
        let bad = fake_bridge(Some(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n"));
        let r = test_via(&bad, "https://ip.test/", t).await;
        assert_eq!(r.error.as_deref(), Some("Мост не смог открыть соединение через прокси"), "{r:?}");
        let r = test_via(&bad, "http://ip.test/", t).await;
        let text = r.error.as_deref().unwrap();
        assert!(text.starts_with("Прокси на связи, но сайт проверки не ответил"), "{r:?}");
        assert!(!text.contains("502"), "код - в журнал, не человеку: {r:?}");

        // Мост не слушает порт.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let r = test_via(&format!("http://127.0.0.1:{port}"), "https://ip.test/", t).await;
        assert!(r.error.as_deref().unwrap().starts_with("Мост не отвечает"), "{r:?}");

        // Молчит дольше срока.
        let r = test_via(&fake_bridge(None), "https://ip.test/", Duration::from_secs(1)).await;
        assert!(r.error.as_deref().unwrap().starts_with("Прокси не ответил за"), "{r:?}");
    }

    #[test]
    fn unknown_test_error_is_generic() {
        let t = Duration::from_secs(15);
        assert_eq!(test_error_text("something odd", false, t), "Запрос через мост не прошёл");
        assert!(test_error_text("x", true, t).starts_with("Прокси не ответил за 15 секунд"));
        assert!(test_error_text("InvalidCertificate(UnknownIssuer)", false, t).starts_with("Защищённое соединение"));
    }
}
