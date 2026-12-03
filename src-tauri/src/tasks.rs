//! Автозапуск моста через Планировщик задач Windows (Scheduled Task).
//!
//! Зачем: .vbs в Startup-папке запускал мост ОДИН раз при логине; если процесс
//! падал - поднять его мог только watchdog внутри GUI хелпера. GUI закрыт →
//! мост лежит до ручного вмешательства.
//!
//! Механика: задача запускает wscript.exe с runner-vbs-СУПЕРВИЗОРОМ, который
//! в бесконечном цикле стартует clod-bridge.exe СКРЫТО (окна нет), ждёт его
//! завершения и через 5 секунд перезапускает. Падение моста лечится за ~5с
//! на уровне ОС, без нашего GUI. Прямой запуск console-exe из задачи показал
//! бы окно консоли при логине - поэтому wscript.
//!
//! Почему цикл в vbs, а не RestartOnFailure Планировщика: проверено вживую на
//! Win11 - у Interactive-задачи ненулевой код выхода НЕ триггерит рестарт
//! (задача умирает молча). RestartOnFailure оставлен в настройках задачи как
//! best-effort на случай гибели самого wscript, но рассчитывать на него нельзя.
//!
//! Остановка: Stop-ScheduledTask убивает супервизор (иначе цикл поднимет мост
//! через 5с после kill) - см. stop_ignore_errors и shim::stop.
//!
//! Регистрация НЕ требует админа: задача в пользовательской папке, LogonType
//! Interactive, RunLevel Limited (проверено вживую на Win11).
//!
//! macOS: вместо задачи - LaunchAgent `ru.iimperium.clodbridge` в
//! `~/Library/LaunchAgents` с KeepAlive (модуль `launchd` ниже). launchd сам
//! перезапускает упавший мост, поэтому `--supervise` там не используется.

use std::path::PathBuf;

use serde::Serialize;

use crate::shim;
#[cfg(target_os = "windows")]
use crate::shim::LISTEN_PORT;

#[cfg(target_os = "windows")]
pub const TASK_NAME: &str = "ClodBridge";
/// Runner-vbs в папке установки моста (%LOCALAPPDATA%\ClaudeDesktopProxy).
#[cfg(target_os = "windows")]
const RUNNER_VBS: &str = "clod-bridge-task.vbs";
/// Правила маршрутизации моста (mode smart/all) - читает clod-bridge при старте.
const RULES_FILE: &str = "bridge-rules.json";
/// Сайты пользователя - мост перечитывает этот файл на лету (≥1.9).
const SITES_FILE: &str = "bridge-sites.json";
/// Вход сайтов моста ≥1.9: браузер в режиме «только сайты» - через прокси
/// только AI и сайты пользователя, остальное напрямую. Порты моста: 8887
/// сайты, 8889 общий, 8890 строгий (Claude), 8891 SOCKS, 8892+N закреплённые.
pub const SITES_PORT: u16 = 8887;

/// Записать bridge-sites.json из settings (только включённые сайты).
/// Атомарно: мост может перечитать файл в любой момент.
pub fn write_sites_file() -> Result<PathBuf, String> {
    let s = crate::settings::load();
    let pool_len = crate::settings::effective_proxies(&s).len();
    let sites: Vec<serde_json::Value> = s
        .sites
        .iter()
        .filter(|x| x.enabled && !x.domains.is_empty())
        .map(|x| {
            serde_json::json!({
                "domains": x.domains,
                "proxy": x.proxy.filter(|i| *i < pool_len),
            })
        })
        .collect();
    // Программы, которые «Сайты» не трогают (мост ≥1.11 шлёт их напрямую).
    let bypass: Vec<&str> = s.sites_bypass.iter().map(|a| a.dir.as_str()).collect();
    let text = serde_json::to_string_pretty(&serde_json::json!({ "sites": sites, "bypass_apps": bypass }))
        .map_err(|e| format!("serialize sites: {e}"))?;
    let path = shim::install_dir()
        .map(|d| d.join(SITES_FILE))
        .ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return Ok(path);
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("replace {}: {e}", path.display()))?;
    Ok(path)
}

/// Мост ≥1.9 умеет сайты (`--sites`, `--sites-listen`).
pub fn bridge_supports_sites(exe: &std::path::Path) -> bool {
    exe_version(exe)
        .and_then(|v| parse_version(&v))
        .is_some_and(|v| v >= (1, 9, 0))
}

/// Вход сайтов реально слушается (лёгкий TCP-коннект). Версии exe мало:
/// мост 1.9 мог быть поставлен поверх с задачей, зарегистрированной со
/// старыми аргументами, - тогда браузер на 8887 остался бы без сети.
pub fn sites_listener_up() -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], SITES_PORT));
    std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(400)).is_ok()
}

/// Мост работает, умеет сайты, но запущен без входа сайтов (устаревшие
/// аргументы задачи) - нужна перерегистрация.
pub fn sites_args_stale() -> bool {
    let Some(exe) = shim::bridge_exe_path().filter(|p| p.exists()) else { return false };
    let main = std::net::SocketAddr::from(([127, 0, 0, 1], crate::shim::LISTEN_PORT));
    let bridge_up = std::net::TcpStream::connect_timeout(&main, std::time::Duration::from_millis(400)).is_ok();
    bridge_up && bridge_supports_sites(&exe) && !sites_listener_up()
}

/// Аргументы сайтов для моста ≥1.9 (без кавычек - вызывающий оборачивает путь).
fn sites_args(exe: &std::path::Path) -> Result<Option<(PathBuf, String)>, String> {
    if !bridge_supports_sites(exe) {
        return Ok(None);
    }
    Ok(Some((write_sites_file()?, format!("127.0.0.1:{SITES_PORT}"))))
}

/// Статус задачи автозапуска для UI.
#[derive(Debug, Clone, Serialize)]
pub struct BridgeTaskStatus {
    pub registered: bool,
    /// Ready / Running / Disabled - как отдаёт Планировщик.
    pub state: Option<String>,
}

#[cfg(target_os = "windows")]
fn runner_vbs_path() -> Option<PathBuf> {
    shim::install_dir().map(|d| d.join(RUNNER_VBS))
}

/// Группы AI-сервисов для назначения «сервис → конкретный прокси из пула».
/// Ключи хранятся в settings.proxy_assignments; домены разворачиваются в
/// rules-файл (мост матчит по суффиксу). Синхронизировано с UI (Настройки).
pub const SERVICE_GROUPS: &[(&str, &[&str])] = &[
    (
        "anthropic",
        &[
            "anthropic.com",
            "claude.ai",
            "claude.com",
            // Телеметрия Claude Code на сторонних сервисах (найдено в бинарнике
            // 2.1.x): отчёты об ошибках (Sentry, организация Anthropic), логи
            // (Datadog), флаги экспериментов (GrowthBook). Без них эти запросы
            // уходили с настоящего IP в обход прокси Claude.
            "o1158394.ingest.us.sentry.io",
            "http-intake.logs.us5.datadoghq.com",
            "cdn.growthbook.io",
            // Из таблицы адресов Claude Code (code.claude.com, network-config):
            // отчёты об ошибках CLI (Datadog; пока включена блокировка телеметрии,
            // мост его не выпускает) и мост Claude в Chrome / файлы артефактов.
            // Остальные адреса покрыты anthropic.com, claude.ai и claude.com (api, downloads, platform, sso, mcp-proxy).
            "browser-intake-us5-datadoghq.com",
            "claudeusercontent.com",
            // Антифрод Sift на claude.ai и в Claude Desktop. Сейчас он ходит
            // через s-cdn.anthropic.com (это имя ведёт на сервер Sift
            // hexagon-cdn.com) и уже покрыт anthropic.com. Свои домены Sift -
            // на случай, если скрипт обратится к ним напрямую: иначе отпечаток
            // устройства ушёл бы с настоящего IP, а не с IP Claude.
            "sift.com",
            "siftscience.com",
            "hexagon-cdn.com",
            "hexagon-analytics.com",
        ],
    ),
    (
        "openai",
        &["openai.com", "chatgpt.com", "oaistatic.com", "oaiusercontent.com"],
    ),
    ("google", &["generativelanguage.googleapis.com", "ai.google.dev"]),
    (
        "other_ai",
        &[
            "x.ai",
            "mistral.ai",
            "openrouter.ai",
            "perplexity.ai",
            "githubcopilot.com",
            "cursor.sh",
            "cursor.com",
        ],
    ),
    // Telegram ходит по IP дата-центров через SOCKS-вход моста: тот берёт
    // прокси, назначенный «telegram.org» (bridge socks_upstream). Остальные
    // домены - веб-версия и ссылки в браузере через общий вход.
    (
        "telegram",
        &["telegram.org", "t.me", "telegram.me", "telesco.pe", "tdesktop.com", "telegra.ph"],
    ),
];

/// Телеметрия Claude, которую мост не выпускает (тумблер в настройках
/// Claude Desktop). Список - из таблицы адресов самого Claude Desktop
/// (Sentry - организация Anthropic; Datadog - логи Claude Code и сборщики
/// замеров интерфейса). Флаги экспериментов (GrowthBook) не трогаем: без
/// них Claude может работать не так. Замеры и события, которые идут через
/// сам claude.ai (/api/v2/rum, /api/event_logging), по адресу не отличить -
/// их мост не видит, не вскрывая шифрование.
pub const CLAUDE_TELEMETRY_DOMAINS: &[&str] = &[
    "o1158394.ingest.us.sentry.io",
    "http-intake.logs.us5.datadoghq.com",
    "browser-intake-datadoghq.com",
    "browser-intake-us3-datadoghq.com",
    "browser-intake-us5-datadoghq.com",
    "browser-intake-ap1-datadoghq.com",
    "browser-intake-ap2-datadoghq.com",
    "browser-intake-datadoghq.eu",
    "browser-intake-ddog-gov.com",
];

/// Реклама и счётчики Google - из открытого списка v2fly/domain-list-community
/// (`geosite:google@ads`, им же блокируют рекламу Happ, Hiddify и Xray).
/// Без сайтов, куда ходят сами люди (adsense.com, analytics.google.com,
/// marketingplatform.google.com): их блокировка ломала бы кабинеты.
/// Рекламу внутри роликов YouTube это не убирает: она идёт с тех же
/// серверов, что и видео, а мост не вскрывает шифрование.
pub const GOOGLE_ADS_DOMAINS: &[&str] = &[
    "2mdn.net",
    "admob.com",
    "ads.youtube.com",
    "adservice.google.com",
    "adtrafficquality.google",
    "app-measurement.com",
    "doubleclick.com",
    "doubleclick.net",
    "fcmatch.google.com",
    "google-analytics.com",
    "googleadapis.com",
    "googleads.com",
    "googleadservices.com",
    "googlesyndication.com",
    "googletagmanager.com",
    "googletagservices.com",
    "googletraveladservices.com",
    "mobileads.google.com",
    "pagead.l.google.com",
    "partnerad.l.google.com",
];

/// Что мост не выпускает никуда: телеметрия Claude и реклама Google - по тумблерам.
fn block_domains(s: &crate::settings::Settings) -> Vec<&'static str> {
    let mut v: Vec<&str> = Vec::new();
    if crate::settings::claude_telemetry_blocked(s) {
        v.extend_from_slice(CLAUDE_TELEMETRY_DOMAINS);
    }
    if crate::settings::google_ads_blocked(s) {
        v.extend_from_slice(GOOGLE_ADS_DOMAINS);
    }
    v
}

/// Записать rules-файл моста из settings (route_mode + proxy_assignments).
/// Вызывается при регистрации задачи и при изменениях в UI. Возвращает путь
/// для аргумента --rules.
pub fn write_rules_file() -> Result<PathBuf, String> {
    write_rules_file_if_changed().map(|(p, _)| p)
}

/// То же, но сообщает, изменился ли файл: при старте приложения правила
/// новой версии (новые домены сервисов) применяются перезапуском моста.
pub fn write_rules_file_if_changed() -> Result<(PathBuf, bool), String> {
    let s = crate::settings::load();
    let json = rules_json(&s);
    let path = shim::install_dir()
        .map(|d| d.join(RULES_FILE))
        .ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(&json).map_err(|e| format!("serialize rules: {e}"))?;
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return Ok((path, false));
    }
    // Атомарно (tmp + rename): мост читает этот файл при старте, а супервизор
    // может перезапустить его в любой момент - полузаписанный JSON для моста
    // 1.2.0 означает отказ запуска (fail-fast), для старых - потерю правил.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("replace {}: {e}", path.display()))?;
    Ok((path, true))
}

/// Содержимое rules-файла моста по настройкам.
fn rules_json(s: &crate::settings::Settings) -> serde_json::Value {
    let mode = crate::settings::route_mode(s);
    let pool_len = crate::settings::effective_proxies(s).len();

    // Назначения: группа → индекс прокси; разворачиваем в домен → индекс.
    let mut assignments = serde_json::Map::new();
    for (group, idx) in &s.proxy_assignments {
        if *idx >= pool_len {
            continue;
        }
        if let Some((_, domains)) = SERVICE_GROUPS.iter().find(|(g, _)| g == group) {
            for d in *domains {
                assignments.insert((*d).to_string(), serde_json::json!(idx));
            }
        }
    }

    // Все домены сервисов - через прокси и в умном режиме: у моста свой
    // встроенный список AI-доменов, а сюда попадают и новые (телеметрия).
    let mut proxy_domains: Vec<&str> = SERVICE_GROUPS.iter().flat_map(|(_, d)| d.iter().copied()).collect();
    proxy_domains.sort_unstable();
    proxy_domains.dedup();
    let fallbacks = crate::settings::bridge_fallbacks(s);
    // Мост ≥1.13 перечитывает block_domains на лету; старый поле игнорирует.
    // Мост ≥1.14 ещё и ведёт их в себя через PAC «Сайтов».
    let block = block_domains(s);
    serde_json::json!({
        "mode": mode,
        "proxy_domains": proxy_domains,
        "assignments": assignments,
        "fallbacks": fallbacks,
        "block_domains": block,
    })
}

/// Зарегистрирована ли задача (быстрая проверка для ветвления start/stop).
/// Только ключ реестра, без скана процессов: состояние тут не нужно.
#[cfg(target_os = "windows")]
pub fn is_registered() -> bool {
    registered_in_cache().unwrap_or_else(|| status_via_powershell().registered)
}

/// Все прокси пула → повторяемые `--upstream`. ПОРЯДОК СВЯЩЕНЕН: индексы
/// assignments в rules-файле считаются по этому же списку - перестановка
/// без пересчёта rules увела бы закреплённый сервис на другой прокси
/// (другой выходной IP). Поэтому пул берём как есть из настроек;
/// proxy_url - только fallback для пустого пула (легаси-установка).
fn upstream_pool(proxy_url: &str) -> Vec<String> {
    let s = crate::settings::load();
    // Пул, затем резервы (в конце - индексы пула не сдвигаются).
    let list = crate::settings::bridge_upstreams(&s);
    if list.is_empty() {
        vec![proxy_url.to_string()]
    } else {
        list
    }
}

/// Сколько закреплённых входов (8892+N) нужно: по одному на прокси пула.
/// Резервам своих входов не положено - они в списке моста после пула.
fn pin_count(upstreams: &[String]) -> usize {
    let parents = crate::settings::effective_proxies(&crate::settings::load()).len().max(1);
    parents.min(upstreams.len())
}

/// Задача - по её ключу в кэше Планировщика (HKLM): сам ключ закрыт для
/// чтения, но «нет доступа» ≠ «нет ключа», а этого достаточно. Без
/// PowerShell: Get-ScheduledTask стоил ~2 с, а проверка нужна при каждом
/// запуске моста. None - реестр не ответил ни так, ни так.
#[cfg(target_os = "windows")]
fn registered_in_cache() -> Option<bool> {
    let tree = format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\{TASK_NAME}");
    match crate::win::hklm().open_subkey(&tree) {
        Ok(_) => Some(true),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Some(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Состояние задачи - по её файлу и живому процессу моста.
#[cfg(target_os = "windows")]
pub fn status() -> BridgeTaskStatus {
    match registered_in_cache() {
        Some(false) => BridgeTaskStatus { registered: false, state: None },
        Some(true) => BridgeTaskStatus {
            registered: true,
            state: Some(
                if task_disabled() {
                    "Disabled"
                } else if shim::status().running {
                    "Running"
                } else {
                    "Ready"
                }
                .into(),
            ),
        },
        None => status_via_powershell(),
    }
}

/// Задача выключена в Планировщике: `<Enabled>false</Enabled>` в её XML
/// (файл задачи пользователя читается без прав администратора).
#[cfg(target_os = "windows")]
fn task_disabled() -> bool {
    let path = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
        .join("System32")
        .join("Tasks")
        .join(TASK_NAME);
    let Ok(bytes) = std::fs::read(path) else { return false };
    let words: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&words)
        .split("<Settings>")
        .nth(1)
        .is_some_and(|settings| settings.contains("<Enabled>false</Enabled>"))
}

#[cfg(target_os = "windows")]
fn status_via_powershell() -> BridgeTaskStatus {
    let script = format!(
        "$t = Get-ScheduledTask -TaskName '{TASK_NAME}' -ErrorAction SilentlyContinue; \
         if ($t) {{ Write-Output ('TASK_STATE:' + $t.State) }} else {{ Write-Output 'TASK_MISSING' }}"
    );
    let out = run_ps(&script).unwrap_or_default();
    if let Some(state) = out.lines().find_map(|l| l.trim().strip_prefix("TASK_STATE:")) {
        BridgeTaskStatus {
            registered: true,
            state: Some(state.trim().to_string()),
        }
    } else {
        BridgeTaskStatus {
            registered: false,
            state: None,
        }
    }
}

/// Ответ exe моста на пробы. Общий кэш для всех проверок: раньше каждое
/// открытие окна и трей-попапа запускало установленный и встроенный мост
/// с `--version`, а регистрация задачи - ещё 4-5 раз.
#[derive(Clone, Default)]
struct ExeProbe {
    /// `--version` отработал с кодом 0 (Rust-мост).
    rust: bool,
    /// "1.5.0" из "clod-bridge 1.5.0".
    version: Option<String>,
    /// Проба `--supervise --version`; None - ещё не делали. Только Windows.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    supervise: Option<bool>,
}

/// Ключ - путь, mtime и размер: после «Обновить мост» или восстановления
/// файла хотя бы одно меняется, и проба повторяется сама.
type ExeKey = (std::time::SystemTime, u64);

static EXE_PROBES: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (ExeKey, ExeProbe)>>> =
    std::sync::Mutex::new(None);

fn exe_key(exe: &std::path::Path) -> Option<ExeKey> {
    let m = std::fs::metadata(exe).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Запустить exe моста без окна. None - не удалось даже запустить (файл
/// занят антивирусом и т.п.): такой ответ не кэшируем.
fn run_exe(exe: &std::path::Path, args: &[&str]) -> Option<std::process::Output> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output().ok()
}

fn cached_probe(exe: &std::path::Path, key: ExeKey) -> Option<ExeProbe> {
    let guard = EXE_PROBES.lock().ok()?;
    guard
        .as_ref()?
        .get(exe)
        .filter(|(k, _)| *k == key)
        .map(|(_, p)| p.clone())
}

fn store_probe(exe: &std::path::Path, key: ExeKey, probe: &ExeProbe) {
    if let Ok(mut guard) = EXE_PROBES.lock() {
        guard
            .get_or_insert_with(Default::default)
            .insert(exe.to_path_buf(), (key, probe.clone()));
    }
}

/// Проба `--version` с кэшем. Лок на время запуска не держим: процесс
/// мог бы зависнуть и встали бы все проверки сразу.
fn probe(exe: &std::path::Path) -> ExeProbe {
    let key = exe_key(exe);
    if let Some(p) = key.and_then(|k| cached_probe(exe, k)) {
        return p;
    }
    let Some(out) = run_exe(exe, &["--version"]) else { return ExeProbe::default() };
    let rust = out.status.success();
    let version = rust
        .then(|| String::from_utf8_lossy(&out.stdout).split_whitespace().nth(1).map(String::from))
        .flatten();
    let p = ExeProbe { rust, version, supervise: None };
    if let Some(k) = key {
        store_probe(exe, k, &p);
    }
    p
}

/// Понимает ли установленный мост новые флаги (--rules)?
///
/// КРИТИЧНО: старый PyInstaller-мост на неизвестный аргумент падает (argparse
/// exit 2) - супервизор вечно рестартил бы мёртвый мост, и прокси лежал бы
/// НАМЕРТВО. Проба: `--version` есть только у Rust-моста (exit 0); старый
/// на него падает → пишем легаси-набор аргументов без --rules.
fn bridge_supports_rules(exe: &std::path::Path) -> bool {
    probe(exe).rust
}

/// Версия моста по `--version` ("clod-bridge 1.5.0" → "1.5.0"). None -
/// легаси-python или exe не запускается.
pub fn exe_version(exe: &std::path::Path) -> Option<String> {
    probe(exe).version
}

/// "1.5.0" → (1, 5, 0) для сравнения версий.
pub fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.trim().split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(0)))
}

/// `bridge-upstreams.txt` (атомарно; на macOS - 0600, на Windows профиль
/// пользователя и так закрыт от других учёток): по URL в строке, порядок
/// пула сохраняется - индексы assignments считаются по нему.
pub fn write_upstream_file(pool: &[String]) -> Result<PathBuf, String> {
    let path = shim::install_dir()
        .map(|d| d.join("bridge-upstreams.txt"))
        .ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    let mut text = String::from("# Пул прокси Clod Helper (порядок важен). Файл перезаписывается.\n");
    for u in pool {
        text.push_str(u);
        text.push('\n');
    }
    let tmp = path.with_extension("txt.tmp");
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        f.write_all(text.as_bytes()).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("replace {}: {e}", path.display()))?;
    Ok(path)
}

/// Закреплённые входы моста ≥1.7: 8892 + индекс прокси в пуле. Приложение,
/// которому выбран конкретный прокси, запускается с этим портом.
pub const PIN_PORT_BASE: u16 = 8892;

/// Мост ≥1.7 умеет закреплённые входы (`--pin-listen`).
pub fn bridge_supports_pin_listen(exe: &std::path::Path) -> bool {
    exe_version(exe)
        .and_then(|v| parse_version(&v))
        .is_some_and(|v| v >= (1, 7, 0))
}

/// Мост ≥1.5 принимает пул прокси файлом (`--upstream-file`).
fn bridge_supports_upstream_file(exe: &std::path::Path) -> bool {
    exe_version(exe)
        .and_then(|v| parse_version(&v))
        .is_some_and(|v| v >= (1, 5, 0))
}

/// Понимает ли мост режим `--supervise` (1.3.0+)? Если да - задача
/// Планировщика вешается ПРЯМО на exe (без VBS/wscript: малварь-паттерн для
/// антивирусов, WSH отключаем политиками, VBScript депрекейтнут в Win11 24H2+).
/// Флаг появился в 1.3.0, так что обычно хватает версии. Если её не
/// разобрать - проба `--supervise --version`: новый мост ставит флаг и
/// выходит 0 на --version, старый падает на неизвестном аргументе.
#[cfg(target_os = "windows")]
fn bridge_supports_supervise(exe: &std::path::Path) -> bool {
    let p = probe(exe);
    if !p.rust {
        return false;
    }
    if let Some(v) = p.version.as_deref().and_then(parse_version) {
        return v >= (1, 3, 0);
    }
    if let Some(s) = p.supervise {
        return s;
    }
    let Some(out) = run_exe(exe, &["--supervise", "--version"]) else { return false };
    let s = out.status.success();
    if let Some(k) = exe_key(exe) {
        store_probe(exe, k, &ExeProbe { supervise: Some(s), ..p });
    }
    s
}

/// Установленный мост - легаси (старый PyInstaller-python, без /healthz и
/// --rules)? По этому флагу UI показывает «Обновить мост» вместо вечного
/// спиннера. false, если exe не найден вовсе. Проба PyInstaller-exe стоит
/// секунды (распаковка onefile), её ответ берётся из общего кэша.
pub fn bridge_exe_is_legacy() -> bool {
    let Some(exe) = shim::bridge_exe_path().filter(|p| p.exists()) else {
        return false;
    };
    !bridge_supports_rules(&exe)
}

/// Зарегистрировать (или перерегистрировать) задачу автозапуска моста.
///
/// Пишет runner-vbs с актуальным upstream-URL, регистрирует задачу и - только
/// ПОСЛЕ успешной регистрации - удаляет легаси .vbs из Startup (порядок важен:
/// если регистрация упала, старый автозапуск остаётся рабочим fallback'ом).
#[cfg(target_os = "windows")]
pub fn register(proxy_url: &str) -> Result<(), String> {
    // Файл моста пропал (антивирус) - вернуть до регистрации: задаче нужен exe.
    crate::bridge_file::ensure(false)?;
    let exe = shim::bridge_exe_path()
        .ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;
    if !exe.exists() {
        return Err(format!(
            "Не найден {}. Запустите установщик заново.",
            exe.display()
        ));
    }
    let vbs_path = runner_vbs_path()
        .ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;

    let pool = upstream_pool(proxy_url);

    let supports_rules = bridge_supports_rules(&exe);
    let supports_supervise = supports_rules && bridge_supports_supervise(&exe);

    // Действие задачи: мост 1.3.0+ супервизорит себя сам - задача вешается
    // ПРЯМО на exe, VBS/wscript исчезают (антивирусный малварь-паттерн
    // «exe пишет VBS + задача на wscript» + депрекация VBScript).
    // Старые мосты - прежний VBS-путь, до первого «Обновить мост».
    let (execute_e, argument_e) = if supports_supervise {
        let rules_path = write_rules_file()?;
        let mut parts: Vec<String> = vec![
            "--supervise".into(),
            "--listen".into(),
            format!("127.0.0.1:{LISTEN_PORT}"),
        ];
        if bridge_supports_upstream_file(&exe) {
            // Пароль прокси - в файле, а не в аргументах задачи (их видно в
            // Планировщике и в списке процессов).
            let file = write_upstream_file(&pool)?;
            parts.push("--upstream-file".into());
            parts.push(format!("\"{}\"", file.to_string_lossy()));
        } else {
            for u in &pool {
                parts.push("--upstream".into());
                parts.push(format!("\"{}\"", u.replace('"', "")));
            }
        }
        parts.push("--rules".into());
        parts.push(format!("\"{}\"", rules_path.to_string_lossy()));
        parts.push("--quiet".into());
        if bridge_supports_pin_listen(&exe) {
            for i in 0..pin_count(&pool) {
                parts.push("--pin-listen".into());
                parts.push(format!("127.0.0.1:{}={i}", PIN_PORT_BASE + i as u16));
            }
        }
        if let Some((file, listen)) = sites_args(&exe)? {
            parts.push("--sites".into());
            parts.push(format!("\"{}\"", file.to_string_lossy()));
            parts.push("--sites-listen".into());
            parts.push(listen);
        }
        // Старый runner-vbs больше не нужен - подчищаем, чтобы не смущал AV.
        if vbs_path.exists() {
            let _ = std::fs::remove_file(&vbs_path);
        }
        (exe.to_string_lossy().to_string(), parts.join(" "))
    } else {
        // Легаси: runner-СУПЕРВИЗОР на VBS - скрытый запуск, перезапуск через
        // 5с. --rules только для Rust-моста (см. bridge_supports_rules).
        let args_expr = if supports_rules {
            let rules_path = write_rules_file()?;
            format!(
                "\" --listen 127.0.0.1:{port} --rules \" & Chr(34) & \"{rules}\" & Chr(34) & \" --quiet\"",
                port = LISTEN_PORT,
                rules = rules_path.to_string_lossy(),
            )
        } else {
            format!("\" --listen 127.0.0.1:{port} --quiet\"", port = LISTEN_PORT)
        };
        let upstreams_expr: String = pool
            .iter()
            .map(|u| {
                format!(
                    " & \" --upstream \" & Chr(34) & \"{}\" & Chr(34)",
                    u.replace('"', "")
                )
            })
            .collect();
        let vbs = format!(
            "' Clod bridge supervisor: держит мост запущенным; упавший процесс\r\n\
             ' перезапускается через 5 секунд. Остановка - Stop-ScheduledTask.\r\n\
             Set sh = CreateObject(\"WScript.Shell\")\r\n\
             Do\r\n\
             code = sh.Run(Chr(34) & \"{exe}\" & Chr(34){upstreams} & {args}, 0, True)\r\n\
             WScript.Sleep 5000\r\n\
             Loop\r\n",
            exe = exe.to_string_lossy(),
            upstreams = upstreams_expr,
            args = args_expr,
        );
        // UTF-16LE с BOM: wscript без BOM читает .vbs в ANSI-кодировке системы,
        // и кириллический путь профиля превращается в кракозябры - мост не
        // стартовал бы ни при одном логине.
        let vbs_utf16: Vec<u8> = [0xFF_u8, 0xFE]
            .into_iter()
            .chain(vbs.encode_utf16().flat_map(|u| u.to_le_bytes()))
            .collect();
        std::fs::write(&vbs_path, vbs_utf16)
            .map_err(|e| format!("write {}: {e}", vbs_path.display()))?;
        ("wscript.exe".to_string(), format!("\"{}\"", vbs_path.to_string_lossy()))
    };

    register_task(TASK_NAME, &execute_e, &argument_e)?;

    // Миграция: легаси-автозапуск из Startup больше не нужен.
    if let Some(legacy) = shim::startup_vbs_path() {
        if legacy.exists() {
            let _ = std::fs::remove_file(&legacy);
        }
    }
    Ok(())
}

/// Регистрация задачи: XML через schtasks (доли секунды), при отказе - как
/// раньше через PowerShell (~2 с): он же даёт понятный текст ошибки.
#[cfg(target_os = "windows")]
#[path = "tasks_xml.rs"]
mod xml;
#[cfg(target_os = "windows")]
pub(crate) use xml::register_task;

/// Запустить задачу (мост поднимется скрыто). schtasks - десятки
/// миллисекунд против ~2 с у Start-ScheduledTask; при отказе - PowerShell
/// ради понятного текста ошибки.
#[cfg(target_os = "windows")]
pub fn start() -> Result<(), String> {
    if schtasks(&["/Run", "/TN", TASK_NAME]) {
        return Ok(());
    }
    let script = format!(
        "Start-ScheduledTask -TaskName '{TASK_NAME}'; Write-Output 'TASK_STARTED'"
    );
    let out = run_ps_full(&script)
        .ok_or_else(|| "powershell.exe не выполнил запуск задачи".to_string())?;
    if out.stdout.contains("TASK_STARTED") {
        Ok(())
    } else {
        Err(format!("Не удалось запустить задачу: {}", xml::ps_reason(&out)))
    }
}

/// schtasks.exe без окна; true - код выхода 0.
#[cfg(target_os = "windows")]
fn schtasks(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks")
        .args(args)
        .creation_flags(0x0800_0000)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Остановить задачу. ОБЯЗАТЕЛЬНО вызывать ПЕРЕД kill процессов моста:
/// runner-супервизор перезапустил бы убитый мост через 5с, и «Остановить»
/// в UI не работало бы. Stop-ScheduledTask убивает супервизор (wscript) -
/// после этого мост можно гасить спокойно. Ошибки глотаем (задачи может
/// не быть на легаси-установке).
#[cfg(target_os = "windows")]
pub fn stop_ignore_errors() {
    // Не запущена / нет задачи - ненулевой код, это нормально.
    let _ = schtasks(&["/End", "/TN", TASK_NAME]);
}

/// Миграция старой установки: есть легаси .vbs в Startup, задачи ещё нет,
/// upstream известен из settings → регистрируем задачу (она удалит .vbs).
/// Вызывается фоново при старте приложения; все ошибки - в лог, не наружу.
#[cfg(target_os = "windows")]
pub fn migrate_from_startup_vbs() {
    let legacy_exists = shim::startup_vbs_path().map(|p| p.exists()).unwrap_or(false);
    if !legacy_exists || is_registered() {
        return;
    }
    let Some(url) = crate::settings::load().proxy_url else {
        return;
    };
    match register(&url) {
        Ok(()) => tracing::info!("миграция автозапуска: Startup .vbs → задача {TASK_NAME}"),
        Err(e) => tracing::warn!("миграция автозапуска не удалась: {e}"),
    }
}

#[cfg(target_os = "windows")]
fn run_ps(script: &str) -> Option<String> {
    run_ps_full(script).map(|o| o.stdout)
}

/// Итог PowerShell: успех, stdout и stderr (там текст ошибки командлета).
#[cfg(target_os = "windows")]
pub(crate) struct PsOutput {
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[cfg(target_os = "windows")]
pub(crate) fn run_ps_full(script: &str) -> Option<PsOutput> {
    use std::process::Command;
    // UTF-8-прелюдия обязательна: PowerShell 5.1 пишет в пайп OEM-кодировкой
    // (cp866 на русской Windows), и from_utf8_lossy превращает кириллицу
    // (пути профиля, тексты ошибок) в кашу U+FFFD.
    let script = format!(
        "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
         $OutputEncoding=[System.Text.Encoding]::UTF8; {script}"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script.as_str(),
    ]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    Some(PsOutput {
        ok: out.status.success(),
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    })
}

#[cfg(not(target_os = "windows"))]
pub use launchd::{exit_hint, is_registered, migrate_from_startup_vbs, register, start, status, stop_ignore_errors, unregister};

/// Прокси не осталось: мост без них не запускается, и автозапуск крутил бы
/// его по кругу. Снимаем задачу и затираем файл пула (там были логины и
/// пароли удалённых прокси). Добавление прокси снова зарегистрирует задачу.
#[cfg(target_os = "windows")]
pub fn unregister() {
    let _ = schtasks(&["/End", "/TN", TASK_NAME]);
    let _ = schtasks(&["/Delete", "/TN", TASK_NAME, "/F"]);
    let _ = write_upstream_file(&[]);
}

/// Автозапуск моста на macOS: LaunchAgent с KeepAlive.
#[cfg(not(target_os = "windows"))]
mod launchd {
    use std::path::PathBuf;

    use super::{
        bridge_supports_pin_listen, bridge_supports_rules, bridge_supports_upstream_file, sites_args,
        pin_count, upstream_pool, write_rules_file, write_upstream_file, BridgeTaskStatus, PIN_PORT_BASE,
    };
    use crate::macos;
    use crate::shim::{self, LISTEN_PORT};

    pub const LABEL: &str = "ru.iimperium.clodbridge";

    fn plist_path() -> Option<PathBuf> {
        macos::launch_agents_dir().map(|d| d.join(format!("{LABEL}.plist")))
    }

    /// Есть plist агента (без launchctl: состояние тут не нужно).
    pub fn is_registered() -> bool {
        plist_path().is_some_and(|p| p.exists())
    }

    pub fn status() -> BridgeTaskStatus {
        let registered = is_registered();
        BridgeTaskStatus {
            registered,
            state: registered
                .then(|| macos::agent_state(LABEL).unwrap_or_else(|| "NotLoaded".into())),
        }
    }

    /// Записать plist агента с актуальным пулом и правилами. launchd читает
    /// plist только при bootstrap, поэтому загруженный агент выгружаем -
    /// вызывающие сразу делают shim::start/restart (как с задачей на Windows).
    pub fn register(proxy_url: &str) -> Result<(), String> {
    // Файл моста пропал (антивирус) - вернуть до регистрации: задаче нужен exe.
    crate::bridge_file::ensure(false)?;
        let exe = shim::bridge_exe_path()
            .ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;
        if !exe.exists() {
            return Err(format!(
                "Не найден {}. Запустите установщик заново.",
                exe.display()
            ));
        }
        if !bridge_supports_rules(&exe) {
            return Err(format!(
                "Мост {} не запускается. Переустановите Clod Helper.",
                exe.display()
            ));
        }
        let rules_path = write_rules_file()?;
        let mut args: Vec<String> = vec![
            exe.to_string_lossy().to_string(),
            "--listen".into(),
            format!("127.0.0.1:{LISTEN_PORT}"),
        ];
        let pool = upstream_pool(proxy_url);
        let pins = pin_count(&pool);
        let modern = bridge_supports_upstream_file(&exe);
        if modern {
            // Пул - файлом 0600: argv процесса видит любой пользователь Mac
            // через ps, а в URL лежит пароль прокси.
            let file = write_upstream_file(&pool)?;
            args.push("--upstream-file".into());
            args.push(file.to_string_lossy().to_string());
        } else {
            for u in pool {
                args.push("--upstream".into());
                args.push(u);
            }
        }
        args.push("--rules".into());
        args.push(rules_path.to_string_lossy().to_string());
        args.push("--quiet".into());
        if bridge_supports_pin_listen(&exe) {
            for i in 0..pins {
                args.push("--pin-listen".into());
                args.push(format!("127.0.0.1:{}={i}", PIN_PORT_BASE + i as u16));
            }
        }
        if let Some((file, listen)) = sites_args(&exe)? {
            args.push("--sites".into());
            args.push(file.to_string_lossy().to_string());
            args.push("--sites-listen".into());
            args.push(listen);
        }

        let plist = plist_path().ok_or_else(|| "Не нашёл домашнюю папку".to_string())?;
        // stderr моста (в --quiet - только ошибки) - для диагностики. launchd
        // дописывает бесконечно: мост ≥1.5 сам ротирует файл (`--log`, 1 МБ →
        // .1); для старого моста обрезаем при каждой перерегистрации.
        let log = shim::install_dir().map(|d| d.join("bridge.log"));
        if let (true, Some(path)) = (modern, log.as_ref()) {
            args.push("--log".into());
            args.push(path.to_string_lossy().to_string());
        }
        if let Some(path) = log.as_ref() {
            if std::fs::metadata(path).is_ok_and(|m| m.len() > 1024 * 1024) {
                let _ = std::fs::remove_file(path);
            }
        }
        macos::write_agent_plist(
            &plist,
            &macos::Agent {
                label: LABEL,
                program_arguments: &args,
                keep_alive: true,
                stderr_log: log.as_deref(),
            },
        )?;
        macos::bootout(LABEL);
        Ok(())
    }

    pub fn start() -> Result<(), String> {
        let plist = plist_path().ok_or_else(|| "Не нашёл домашнюю папку".to_string())?;
        if !plist.exists() {
            return Err("Автозапуск моста не настроен".into());
        }
        if macos::agent_loaded(LABEL) {
            let target = format!("{}/{LABEL}", macos::gui_domain());
            let (ok, out) = macos::launchctl(&["kickstart", &target]);
            return if ok {
                Ok(())
            } else {
                Err(format!("launchctl kickstart: {}", out.trim()))
            };
        }
        macos::bootstrap(LABEL, &plist)
    }

    /// Почему мост не поднялся: код выхода из `launchctl print` агента.
    pub fn exit_hint() -> Option<String> {
        let (_, out) = macos::launchctl(&["print", &format!("{}/{LABEL}", macos::gui_domain())]);
        super::launchd_exit_hint(&out)
    }

    /// Выгрузить агент - иначе KeepAlive поднял бы убитый мост через 5 секунд.
    pub fn stop_ignore_errors() {
        macos::bootout(LABEL);
    }

    /// Прокси не осталось: выгрузить агент, убрать plist и затереть файл пула.
    pub fn unregister() {
        macos::bootout(LABEL);
        if let Some(p) = plist_path() {
            let _ = std::fs::remove_file(p);
        }
        let _ = write_upstream_file(&[]);
    }

    /// На macOS легаси-автозапуска (.vbs) не было - мигрировать нечего.
    pub fn migrate_from_startup_vbs() {}
}

/// Подсказка из вывода `launchctl print`: «last exit code = 78: …» - с чем
/// вышел процесс моста (без неё отчёт «процесс моста не появился» ничего не
/// говорит о причине). 0 и «(never exited)» - не причина.
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn launchd_exit_hint(print: &str) -> Option<String> {
    let line = print.lines().map(str::trim).find(|l| l.starts_with("last exit code"))?;
    let value = line.split_once('=')?.1.trim();
    if value.is_empty() || value == "0" || value.starts_with("(never") {
        return None;
    }
    Some(format!("launchd: код выхода {}", value.chars().take(80).collect::<String>()))
}

/// Windows: код последнего запуска задачи здесь не разбираем.
#[cfg(target_os = "windows")]
pub fn exit_hint() -> Option<String> {
    None
}

#[cfg(test)]
mod exit_hint_tests {
    use super::launchd_exit_hint;

    #[test]
    fn launchd_exit_code_becomes_hint() {
        let out = "gui/501/ru.iimperium.clodbridge = {\n\tstate = not running\n\tlast exit code = 78: EX_CONFIG\n}";
        assert_eq!(launchd_exit_hint(out).as_deref(), Some("launchd: код выхода 78: EX_CONFIG"));
        assert_eq!(launchd_exit_hint("\tlast exit code = (never exited)\n"), None);
        assert_eq!(launchd_exit_hint("\tlast exit code = 0\n"), None);
        assert_eq!(launchd_exit_hint("Could not find service"), None);
    }
}

#[cfg(test)]
mod version_tests {
    use super::parse_version;

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("1.5.0"), Some((1, 5, 0)));
        assert_eq!(parse_version("1.10"), Some((1, 10, 0)));
        assert!(parse_version("1.10.0") > parse_version("1.9.9"));
        assert_eq!(parse_version("abc"), None);
        assert_eq!(parse_version(""), None);
    }
}

#[cfg(test)]
mod block_tests {
    use super::*;

    #[test]
    fn block_list_follows_toggles() {
        let mut s = crate::settings::Settings::default();
        let all = block_domains(&s);
        assert!(all.contains(&"doubleclick.net") && all.contains(&"o1158394.ingest.us.sentry.io"), "по умолчанию оба");
        s.block_google_ads = Some(false);
        assert!(!block_domains(&s).contains(&"doubleclick.net"));
        s.block_claude_telemetry = Some(false);
        assert!(block_domains(&s).is_empty());
        s.block_google_ads = Some(true);
        assert_eq!(block_domains(&s), GOOGLE_ADS_DOMAINS);
        // Кабинеты, куда люди ходят сами, не трогаем; YouTube и Google - тоже.
        for d in ["adsense.com", "analytics.google.com", "youtube.com", "google.com", "googlevideo.com"] {
            assert!(!GOOGLE_ADS_DOMAINS.contains(&d), "{d}");
        }
    }

    #[test]
    fn sift_goes_with_claude_and_is_not_blocked() {
        let (_, claude) = SERVICE_GROUPS.iter().find(|(g, _)| *g == "anthropic").unwrap();
        let s = crate::settings::Settings::default();
        for d in ["sift.com", "siftscience.com", "hexagon-cdn.com", "hexagon-analytics.com"] {
            // Через прокси Claude, с его IP...
            assert!(claude.contains(&d), "{d}");
            // ...но не блокируем: без антифрода вход в Claude выглядит подозрительно.
            assert!(!block_domains(&s).contains(&d), "{d}");
        }
    }
}

#[cfg(test)]
mod route_mode_tests {
    use super::*;

    #[test]
    fn empty_mode_means_only_services() {
        let mut s = crate::settings::Settings::default();
        // Человек не выбирал: игры и прочие программы по переменным идут напрямую.
        assert_eq!(rules_json(&s)["mode"], "smart");
        s.route_mode = Some("smart".into());
        assert_eq!(rules_json(&s)["mode"], "smart");
        // Явный выбор «Через прокси всё» уважаем.
        s.route_mode = Some("all".into());
        assert_eq!(rules_json(&s)["mode"], "all");
        s.route_mode = Some("что-то странное".into());
        assert_eq!(rules_json(&s)["mode"], "smart");
    }
}

#[cfg(test)]
mod claude_code_hosts_tests {
    use super::*;

    /// Адреса Claude Code по его документации (network-config). В умном
    /// режиме общий вход пускает через прокси только домены из rules -
    /// все они должны там найтись, иначе часть Claude Code пойдёт напрямую.
    const CLAUDE_CODE_HOSTS: &[&str] = &[
        "api.anthropic.com",
        "mcp-proxy.anthropic.com",
        "claude.ai",
        "downloads.claude.ai",
        "claude.com",
        "platform.claude.com",
        "sso.claude.com",
        "code.claude.com",
        "http-intake.logs.us5.datadoghq.com",
        "browser-intake-us5-datadoghq.com",
        "bridge.claudeusercontent.com",
        "abc.frame.claudeusercontent.com",
        "o1158394.ingest.us.sentry.io",
        "cdn.growthbook.io",
    ];

    fn covered(domains: &[serde_json::Value], host: &str) -> bool {
        domains.iter().filter_map(|d| d.as_str()).any(|d| host == d || host.ends_with(&format!(".{d}")))
    }

    #[test]
    fn smart_mode_keeps_all_claude_code_hosts() {
        let s = crate::settings::Settings::default();
        let rules = rules_json(&s);
        assert_eq!(rules["mode"], "smart");
        let domains = rules["proxy_domains"].as_array().unwrap();
        for h in CLAUDE_CODE_HOSTS {
            assert!(covered(domains, h), "{h} не попадёт в прокси в умном режиме");
        }
        // Телеметрия Claude по умолчанию заблокирована целиком (тумблер в
        // настройках); через прокси она идёт, только когда блокировку сняли.
        let blocked = rules["block_domains"].as_array().unwrap();
        for h in ["http-intake.logs.us5.datadoghq.com", "browser-intake-us5-datadoghq.com", "o1158394.ingest.us.sentry.io"] {
            assert!(covered(blocked, h), "{h} должен блокироваться по умолчанию");
        }
        let mut open = crate::settings::Settings::default();
        open.block_claude_telemetry = Some(false);
        let rules = rules_json(&open);
        assert!(rules["block_domains"].as_array().unwrap().iter().all(|d| !covered(&[d.clone()], "browser-intake-us5-datadoghq.com")));
        assert!(covered(rules["proxy_domains"].as_array().unwrap(), "browser-intake-us5-datadoghq.com"));
        // Игры и прочее - напрямую.
        for h in ["epicgames.com", "fortnite.com", "unrealengine.com", "steampowered.com"] {
            assert!(!covered(domains, h), "{h}");
        }
    }
}
