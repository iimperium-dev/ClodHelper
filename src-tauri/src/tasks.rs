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

/// Записать bridge-sites.json из settings (только включённые сайты - их
/// отбирает site_rule, по нему же отвечает «Куда пойдёт адрес»).
/// Атомарно: мост может перечитать файл в любой момент.
pub fn write_sites_file() -> Result<PathBuf, String> {
    let s = crate::settings::load();
    let sites: Vec<serde_json::Value> = crate::site_rule::bridge_sites(&s)
        .iter()
        .map(|x| serde_json::json!({ "domains": x.site.domains, "proxy": x.proxy }))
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
    (
        "google",
        &[
            "generativelanguage.googleapis.com",
            "ai.google.dev",
            // Сам Gemini (сайт и приложение для Windows) и AI Studio. Без них
            // Gemini открывался напрямую и отвечал, что недоступен в регионе.
            "gemini.google.com",
            "gemini.google",
            "aistudio.google.com",
        ],
    ),
    (
        // Среда разработки Antigravity (десктоп, IDE и CLI) от Google. Клиент
        // шлёт запросы к модели на cloudcode-pa и соседние адреса; Google
        // смотрит на IP и из части стран отвечает «регион не поддерживается».
        // Пускаем через прокси только эти три адреса - остальное (обновления,
        // расширения) идёт напрямую. Отдельная группа, чтобы прокси Antigravity
        // можно было назначить независимо от Gemini.
        "antigravity",
        &[
            "cloudcode-pa.googleapis.com",
            "daily-cloudcode-pa.googleapis.com",
            "aicode.googleapis.com",
        ],
    ),
    (
        "other_ai",
        &[
            "x.ai",
            "mistral.ai",
            "openrouter.ai",
            "perplexity.ai",
            "githubcopilot.com",
            // Cursor (с 30.11.2026 - Grok Build): API, агент и вход - на
            // *.cursor.sh, кабинет и загрузки - cursor.com. Новые адреса входа
            // переезжают на x.ai (выше), grok.com и accounts.spacexsi.com.
            // Магазин расширений и CDN (cursorapi.com, cursor-cdn.com) -
            // напрямую, как обновления у остальных редакторов.
            "cursor.sh",
            "cursor.com",
            "grok.com",
            "accounts.spacexsi.com",
            // Windsurf (с 02.06.2026 - Devin Desktop): сервер и модели -
            // codeium.com, codeiumdata.com и windsurf.com, вход и агент - devin.ai.
            // Из списка адресов в документации Devin Desktop (FAQ, раздел о сети).
            // В отличие от Cursor, обновления (update.windsurf.com) и скачивания
            // (windsurf-stable.codeiumdata.com) на тех же доменах и тоже идут
            // через прокси: узкие адреса не помогут, .codeiumdata.com - и сервер.
            "windsurf.com",
            "codeium.com",
            "codeiumdata.com",
            "devin.ai",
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
    write_rules().map(|w| w.path)
}

/// Итог записи rules-файла: прежний текст (None - файла не было) и новый.
/// По ним bridge_rules решает, хватит ли мосту перечитать файл.
pub struct RulesWrite {
    pub path: PathBuf,
    pub old: Option<String>,
    pub new: String,
}

impl RulesWrite {
    pub fn changed(&self) -> bool {
        self.old.as_deref() != Some(self.new.as_str())
    }
}

/// Одна запись rules-файла за раз. Пишут его из разных потоков (добавление
/// программы из магазина - в своём потоке): без замка две записи читали бы
/// один и тот же прежний текст, и решение «хватит ли мосту перечитать файл»
/// строилось бы не от того текста.
static RULES_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// То же, что write_rules_file, но с прежним и новым текстом. Тот же текст
/// не переписывается.
pub fn write_rules() -> Result<RulesWrite, String> {
    let _one = RULES_WRITE.lock().unwrap_or_else(|p| p.into_inner());
    let s = crate::settings::load();
    // Запасной путь к прокси зависит от живого VPN (Happ, рабочий VPN). Выключен -
    // VPN не смотрим вовсе.
    let ctx = crate::vpn_fallback::rules_ctx(&s);
    let json = rules_json_with(&s, ctx.as_ref());
    // Контекст запоминаем, только когда файл правда такой (записан или уже был).
    let remember = |ctx| crate::vpn_fallback::remember_ctx(ctx);
    let path = shim::install_dir()
        .map(|d| d.join(RULES_FILE))
        .ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(&json).map_err(|e| format!("serialize rules: {e}"))?;
    let old = std::fs::read_to_string(&path).ok();
    if old.as_deref() == Some(text.as_str()) {
        remember(ctx);
        return Ok(RulesWrite { path, old, new: text });
    }
    replace_file(&path, &text)?;
    remember(ctx);
    Ok(RulesWrite { path, old, new: text })
}

/// Атомарно (свой временный файл + rename): мост перечитывает файл на ходу, а
/// супервизор может перезапустить его в любой момент - полузаписанный JSON
/// при старте означает отказ запуска (fail-fast), для старых - потерю правил.
/// Имя временного файла своё у каждой записи; замену повторяем несколько раз:
/// мост читает файл раз в секунду, антивирус тоже может его держать.
fn replace_file(path: &std::path::Path, text: &str) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}-{n}.tmp", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    let mut tries = 0;
    loop {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(_) if tries < 4 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("replace {}: {e}", path.display()));
            }
        }
    }
}

/// Содержимое rules-файла моста по настройкам (без живого VPN: запасной путь
/// к прокси - только если он включён, как при VPN без особенностей).
#[cfg(test)]
fn rules_json(s: &crate::settings::Settings) -> serde_json::Value {
    let ctx = crate::vpn_fallback::RulesCtx::default();
    rules_json_with(s, Some(&ctx))
}

/// Содержимое rules-файла моста по настройкам и живому VPN (`ctx`, None -
/// запасной путь выключен). Выключен - полей запасного пути нет, текст
/// правил тот же, что у 1.0.
fn rules_json_with(s: &crate::settings::Settings, ctx: Option<&crate::vpn_fallback::RulesCtx>) -> serde_json::Value {
    let mode = crate::settings::route_mode(s);
    // Назначения: группа → индекс прокси; разворачиваем в домен → индекс.
    let assignments = crate::site_rule::assignment_domains(s);

    // Все домены сервисов - через прокси и в умном режиме: у моста свой
    // встроенный список AI-доменов, а сюда попадают и новые (телеметрия).
    // Плюс домены программ из магазина в списке (WhatsApp): их окно
    // ходит в общий вход моста.
    let mut proxy_domains = crate::site_rule::ai_domains();
    proxy_domains.extend(crate::site_rule::store_domains(s));
    let fallbacks = crate::settings::bridge_fallbacks(s);
    // Мост ≥1.13 перечитывает block_domains на лету; старый поле игнорирует.
    // Мост ≥1.14 ещё и ведёт их в себя через PAC «Сайтов».
    let block = block_domains(s);
    // Для какого списка прокси составлены индексы: мост ≥1.19 на ходу не
    // применит правила для другого списка (его применит перезапуск).
    let pool = crate::bridge_rules::pool_digest(&crate::settings::bridge_upstreams(s));
    let mut rules = serde_json::json!({
        "mode": mode,
        "proxy_domains": proxy_domains,
        "assignments": assignments,
        "fallbacks": fallbacks,
        "block_domains": block,
        "pool": pool,
    });
    // Мост ≥1.20: запасной путь к прокси через VPN, на лету (старый поля игнорирует).
    for (k, v) in crate::vpn_fallback::rules_fields(s, ctx) {
        rules[k] = v;
    }
    rules
}

/// Зарегистрирована ли задача (быстрая проверка для ветвления start/stop).
/// Только ключ реестра, без скана процессов: состояние тут не нужно.
#[cfg(target_os = "windows")]
pub fn is_registered() -> bool {
    registered_in_cache().unwrap_or_else(|| status_via_scheduler().registered)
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
        None => status_via_scheduler(),
    }
}

/// Задача выключена в Планировщике: `<Enabled>false</Enabled>` в её XML
/// (файл задачи пользователя читается без прав администратора).
#[cfg(target_os = "windows")]
fn task_disabled() -> bool {
    task_xml().is_some_and(|xml| {
        xml.split("<Settings>")
            .nth(1)
            .is_some_and(|settings| settings.contains("<Enabled>false</Enabled>"))
    })
}

#[cfg(target_os = "windows")]
fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
}

/// XML задачи из `%SystemRoot%\System32\Tasks` (UTF-16 LE).
#[cfg(target_os = "windows")]
fn task_xml() -> Option<String> {
    let path = system_root().join("System32").join("Tasks").join(TASK_NAME);
    let bytes = std::fs::read(path).ok()?;
    let words: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&words).trim_start_matches('\u{feff}').to_string())
}

/// Запасной путь, когда реестр не ответил: сам Планировщик через COM
/// (раньше - Get-ScheduledTask в PowerShell). Состояние - те же слова.
#[cfg(target_os = "windows")]
fn status_via_scheduler() -> BridgeTaskStatus {
    match crate::wincom::task_state(TASK_NAME) {
        Ok(Some(state)) => BridgeTaskStatus { registered: true, state: Some(state) },
        _ => BridgeTaskStatus { registered: false, state: None },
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

/// Аргументы моста-супервизора (мост 1.3.0+) - те же, что у задачи.
#[cfg(target_os = "windows")]
fn supervise_args(exe: &std::path::Path, pool: &[String]) -> Result<Vec<String>, String> {
    let rules_path = write_rules_file()?;
    let mut parts: Vec<String> = vec![
        "--supervise".into(),
        "--listen".into(),
        format!("127.0.0.1:{LISTEN_PORT}"),
    ];
    if bridge_supports_upstream_file(exe) {
        // Пароль прокси - в файле, а не в аргументах задачи (их видно в
        // Планировщике и в списке процессов).
        let file = write_upstream_file(pool)?;
        parts.push("--upstream-file".into());
        parts.push(format!("\"{}\"", file.to_string_lossy()));
    } else {
        for u in pool {
            parts.push("--upstream".into());
            parts.push(format!("\"{}\"", u.replace('"', "")));
        }
    }
    parts.push("--rules".into());
    parts.push(format!("\"{}\"", rules_path.to_string_lossy()));
    parts.push("--quiet".into());
    if bridge_supports_pin_listen(exe) {
        for i in 0..pin_count(&pool) {
            parts.push("--pin-listen".into());
            parts.push(format!("127.0.0.1:{}={i}", PIN_PORT_BASE + i as u16));
        }
    }
    if let Some((file, listen)) = sites_args(exe)? {
        parts.push("--sites".into());
        parts.push(format!("\"{}\"", file.to_string_lossy()));
        parts.push("--sites-listen".into());
        parts.push(listen);
    }
    Ok(parts)
}

/// Запустить мост напрямую, без Планировщика. Нужен, когда Windows не даёт
/// запустить или пересоздать задачу (отказано в доступе: задачу создал другой
/// пользователь или администратор). Мост сам себя перезапускает
/// (--supervise); после перезагрузки его снова поднимет программа.
#[cfg(target_os = "windows")]
pub fn start_direct(proxy_url: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let exe = shim::bridge_exe_path()
        .filter(|p| p.exists())
        .ok_or_else(|| "не найден файл моста".to_string())?;
    if !(bridge_supports_rules(&exe) && bridge_supports_supervise(&exe)) {
        return Err("мост слишком старый для запуска без Планировщика".into());
    }
    let args = supervise_args(&exe, &upstream_pool(proxy_url))?.join(" ");
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    std::process::Command::new(&exe)
        .raw_arg(args)
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("мост не запустился напрямую: {e}"))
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
        let parts = supervise_args(&exe, &pool)?;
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

/// Регистрация задачи: XML через schtasks (доли секунды), при отказе - тот
/// же XML через COM Планировщика: он же даёт понятный текст ошибки.
#[cfg(target_os = "windows")]
#[path = "tasks_xml.rs"]
mod xml;
#[cfg(target_os = "windows")]
pub(crate) use xml::{register_denied, register_task};

/// Запустить задачу (мост поднимется скрыто). schtasks - десятки
/// миллисекунд; при отказе - COM Планировщика ради понятного текста ошибки.
#[cfg(target_os = "windows")]
pub fn start() -> Result<(), String> {
    if schtasks(&["/Run", "/TN", TASK_NAME]) {
        return Ok(());
    }
    crate::wincom::run_task(TASK_NAME).map_err(|e| format!("Не удалось запустить задачу: {e}"))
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

#[cfg(target_os = "macos")]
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
#[cfg(target_os = "macos")]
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

#[cfg(target_os = "linux")]
pub use systemd::{exit_hint, is_registered, migrate_from_startup_vbs, register, start, status, stop_ignore_errors, unregister};

/// Автозапуск моста на Linux: служба `systemd --user` с Restart=always.
/// Включена в default.target - поднимается при входе пользователя в систему,
/// упавший мост systemd перезапускает сам через 5 секунд.
#[cfg(target_os = "linux")]
mod systemd {
    use std::path::PathBuf;

    use super::{
        bridge_supports_pin_listen, bridge_supports_rules, bridge_supports_upstream_file, pin_count, sites_args,
        upstream_pool, write_rules_file, write_upstream_file, BridgeTaskStatus, PIN_PORT_BASE,
    };
    use crate::linux;
    use crate::shim::{self, LISTEN_PORT};

    pub const UNIT: &str = "clod-bridge.service";

    fn unit_path() -> Option<PathBuf> {
        linux::user_units_dir().map(|d| d.join(UNIT))
    }

    /// Есть файл службы (без systemctl: состояние тут не нужно).
    pub fn is_registered() -> bool {
        unit_path().is_some_and(|p| p.exists())
    }

    /// Состояние для интерфейса - в словах Планировщика: Running - мост
    /// работает, Ready - служба есть, процесса нет.
    pub fn status() -> BridgeTaskStatus {
        let registered = is_registered();
        BridgeTaskStatus {
            registered,
            state: registered.then(|| match linux::unit_state(UNIT).as_deref() {
                Some("active") | Some("reloading") => "Running".into(),
                Some(_) => "Ready".into(),
                None => "NotLoaded".into(),
            }),
        }
    }

    /// Записать службу с актуальным пулом и правилами. Работающую службу
    /// останавливаем: вызывающие сразу делают shim::start/restart (как с
    /// задачей на Windows), и мост поднимается уже с новыми аргументами.
    pub fn register(proxy_url: &str) -> Result<(), String> {
        // Файл моста пропал - вернуть до регистрации: службе нужен файл.
        crate::bridge_file::ensure(false)?;
        let exe = shim::bridge_exe_path().ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;
        if !exe.exists() {
            return Err(format!("Не найден {}. Запустите установщик заново.", exe.display()));
        }
        if !bridge_supports_rules(&exe) {
            return Err(format!("Мост {} не запускается. Переустановите Clod Helper.", exe.display()));
        }
        let rules_path = write_rules_file()?;
        let mut args: Vec<String> =
            vec![exe.to_string_lossy().to_string(), "--listen".into(), format!("127.0.0.1:{LISTEN_PORT}")];
        let pool = upstream_pool(proxy_url);
        let pins = pin_count(&pool);
        let modern = bridge_supports_upstream_file(&exe);
        if modern {
            // Пул - файлом 0600: командную строку процесса видит любой
            // пользователь компьютера, а в адресе прокси лежит пароль.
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
        // Ошибки моста - в свой файл (мост сам ротирует его по 1 МБ), а не
        // в общий журнал systemd: так их видит диагностика программы.
        if let (true, Some(log)) = (modern, shim::install_dir().map(|d| d.join("bridge.log"))) {
            args.push("--log".into());
            args.push(log.to_string_lossy().to_string());
        }

        let path = unit_path().ok_or_else(|| "Не нашёл домашнюю папку".to_string())?;
        let text = linux::service_text(&linux::Service {
            description: "Clod Helper: локальный мост прокси",
            exec: &args,
            restart: true,
        });
        // 0600: в старом формате (без файла пула) адреса прокси с паролем
        // лежат прямо в аргументах.
        linux::write_private(&path, &text, 0o600)?;
        let (ok, out) = linux::systemctl_user(&["daemon-reload"]);
        if !ok {
            return Err(no_systemd(&out));
        }
        let (ok, out) = linux::systemctl_user(&["enable", UNIT]);
        if !ok {
            return Err(format!("systemctl --user enable: {}", out.trim()));
        }
        let _ = linux::systemctl_user(&["stop", UNIT]);
        Ok(())
    }

    /// Понятная причина, если systemd --user недоступен.
    fn no_systemd(out: &str) -> String {
        format!(
            "Не удалось настроить автозапуск моста: службы пользователя (systemd --user) недоступны ({})",
            out.trim().lines().next().unwrap_or("нет ответа")
        )
    }

    pub fn start() -> Result<(), String> {
        if !is_registered() {
            return Err("Автозапуск моста не настроен".into());
        }
        // Служба могла упасть много раз подряд - сбросить счётчик, иначе
        // systemd откажется её запускать.
        let _ = linux::systemctl_user(&["reset-failed", UNIT]);
        let (ok, out) = linux::systemctl_user(&["start", UNIT]);
        if ok {
            Ok(())
        } else {
            Err(format!("systemctl --user start: {}", out.trim()))
        }
    }

    /// Почему мост не поднялся: код выхода из `systemctl show`.
    pub fn exit_hint() -> Option<String> {
        linux::unit_exit_status(UNIT)
    }

    /// Остановить службу - иначе Restart=always поднял бы убитый мост через 5 секунд.
    pub fn stop_ignore_errors() {
        let _ = linux::systemctl_user(&["stop", UNIT]);
    }

    /// Прокси не осталось: выключить службу, убрать её файл и затереть файл пула.
    pub fn unregister() {
        let _ = linux::systemctl_user(&["disable", "--now", UNIT]);
        if let Some(p) = unit_path() {
            let _ = std::fs::remove_file(p);
        }
        let _ = linux::systemctl_user(&["daemon-reload"]);
        let _ = write_upstream_file(&[]);
    }

    /// На Linux легаси-автозапуска (.vbs) не было - мигрировать нечего.
    pub fn migrate_from_startup_vbs() {}
}

/// Подсказка из вывода `launchctl print`: «last exit code = 78: …» - с чем
/// вышел процесс моста (без неё отчёт «процесс моста не появился» ничего не
/// говорит о причине). 0 и «(never exited)» - не причина.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn launchd_exit_hint(print: &str) -> Option<String> {
    let line = print.lines().map(str::trim).find(|l| l.starts_with("last exit code"))?;
    let value = line.split_once('=')?.1.trim();
    if value.is_empty() || value == "0" || value.starts_with("(never") {
        return None;
    }
    Some(format!("launchd: код выхода {}", value.chars().take(80).collect::<String>()))
}

/// Windows: почему задача запустилась, а процесса моста нет. Итог последнего
/// запуска из Планировщика, на месте ли файл из действия задачи и запускается
/// ли exe моста вообще. Без путей и лишних чисел: текст уходит в отчёт о сбое.
#[cfg(target_os = "windows")]
pub fn exit_hint() -> Option<String> {
    let mut parts = Vec::new();
    let result = schtasks_last_result();
    if let Some(code) = result {
        parts.push(task_result_hint(code));
    }
    let action = task_xml().as_deref().and_then(task_action);
    if let Some((command, arguments)) = action.as_ref() {
        let exe = shim::bridge_exe_path();
        let vbscript = system_root().join("System32").join("vbscript.dll");
        if let Some(h) = action_hint(command, arguments, exe.as_deref(), &vbscript, |p| p.exists()) {
            parts.push(h.to_string());
        }
        // Задача на exe вышла с кодом 0 сразу: так мост уходит, когда файл
        // блокировки супервизора держит кто-то другой. Открываем его только
        // здесь, после неудачи: открытый файл помешал бы запуску супервизора.
        if result == Some(0) && action_is_exe(command) && supervisor_lock_busy() {
            parts.push("файл блокировки супервизора занят".into());
        }
    }
    if let Some(h) = exe_launch_hint() {
        parts.push(h);
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// «Last Result» задачи из `schtasks /Query /V /FO CSV /NH`. Порядок колонок
/// не зависит от языка Windows, числа тоже; подписи - зависят, их не читаем.
#[cfg(target_os = "windows")]
fn schtasks_last_result() -> Option<u32> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("schtasks")
        .args(["/Query", "/TN", TASK_NAME, "/V", "/FO", "CSV", "/NH"])
        .creation_flags(0x0800_0000)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    parse_last_result(&String::from_utf8_lossy(&out.stdout))
}

/// Кто-то держит `clod-bridge.supervisor.lock` (мост открывает его без
/// совместного доступа).
#[cfg(target_os = "windows")]
fn supervisor_lock_busy() -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    let Some(lock) = shim::bridge_exe_path().map(|e| e.with_extension("supervisor.lock")) else {
        return false;
    };
    match std::fs::OpenOptions::new().read(true).share_mode(7).open(&lock) {
        Ok(_) => false,
        // ERROR_SHARING_VIOLATION
        Err(e) => e.raw_os_error() == Some(32),
    }
}

/// Запускается ли exe моста сам по себе (`--version`). Антивирус или
/// политика запуска программ ломают его ещё до первой строки кода моста.
#[cfg(target_os = "windows")]
fn exe_launch_hint() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let exe = shim::bridge_exe_path()?;
    if !exe.exists() {
        return Some("файла моста нет".into());
    }
    match std::process::Command::new(&exe)
        .arg("--version")
        .creation_flags(0x0800_0000)
        .output()
    {
        Ok(o) if o.status.success() => None,
        Ok(o) => Some(match o.status.code() {
            Some(c) => format!("мост не отвечает на --version: {}", task_result_hint(c as u32)),
            None => "мост не отвечает на --version".into(),
        }),
        Err(e) => Some(match e.raw_os_error() {
            Some(c) => format!("мост не запускается: {}", task_result_hint(win32_to_hresult(c as u32))),
            None => "мост не запускается".into(),
        }),
    }
}

/// Код ошибки Win32 в виде HRESULT, как его пишет Планировщик (0x8007xxxx).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn win32_to_hresult(code: u32) -> u32 {
    if code == 0 || code > 0xFFFF {
        code
    } else {
        0x8007_0000 | code
    }
}

/// Седьмая колонка первой строки CSV - «Last Result» (десятичное, бывает и
/// со знаком: -2147024894).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_last_result(csv: &str) -> Option<u32> {
    let line = csv.lines().map(str::trim).find(|l| l.starts_with('"'))?;
    let field = line.trim_start_matches('"').split("\",\"").nth(6)?.trim();
    let n: i64 = field.parse().ok()?;
    if (i32::MIN as i64..=u32::MAX as i64).contains(&n) {
        Some(n as u32)
    } else {
        None
    }
}

/// Код итога задачи - коротко и по-русски. Малые числа - код выхода самого
/// процесса задачи (моста или wscript).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn task_result_hint(code: u32) -> String {
    let meaning = match code {
        0x0004_1300 => Some("задача готова, но не выполнялась"),
        0x0004_1301 => Some("задача числится запущенной"),
        0x0004_1303 => Some("задача ещё ни разу не запускалась"),
        0x0004_1306 => Some("задача остановлена"),
        0x0004_1325 => Some("запуск задачи в очереди"),
        0x8004_130F => Some("у задачи нет учётных данных"),
        0x8004_131F => Some("уже идёт другой экземпляр задачи"),
        0x8004_1326 => Some("задача отключена"),
        0x8007_0002 => Some("файл не найден"),
        0x8007_0003 => Some("путь не найден"),
        0x8007_0005 => Some("нет доступа"),
        0x8007_0020 => Some("файл занят другим процессом"),
        0x8007_00C1 => Some("файл повреждён или не программа"),
        0x8007_00E1 => Some("файл заблокирован антивирусом"),
        0x8007_010B => Some("неверная папка запуска"),
        0x8007_04C7 => Some("запуск отменён"),
        0x8007_04DD => Some("пользователь не вошёл в систему"),
        0x8007_04EC => Some("запуск запрещён политикой"),
        0x8007_10E0 => Some("запуск отклонён системой (условия задачи или политика)"),
        0x8007_11C6 | 0x8007_11C7 => Some(
            "Windows не пускает мост: его заблокировал Smart App Control или политика организации",
        ),
        0xC000_0005 => Some("процесс упал"),
        0xC000_0135 => Some("не найдена системная библиотека"),
        0xC000_0142 => Some("процесс не смог запуститься"),
        0xC000_013A => Some("процесс прерван"),
        0xC000_0409 => Some("процесс упал"),
        _ => None,
    };
    match meaning {
        Some(m) => format!("итог задачи 0x{code:08X} - {m}"),
        None if code < 0x1_0000 => format!("процесс задачи вышел с кодом {code}"),
        None => format!("итог задачи 0x{code:08X}"),
    }
}

/// Команда и аргументы из `<Exec>` XML задачи (с раскрытыми сущностями).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn task_action(xml: &str) -> Option<(String, String)> {
    fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
        let open = format!("<{name}>");
        let start = xml.find(&open)? + open.len();
        let end = xml[start..].find(&format!("</{name}>"))?;
        Some(&xml[start..start + end])
    }
    fn unescape(s: &str) -> String {
        s.replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
            .trim()
            .to_string()
    }
    let exec = tag(xml, "Exec")?;
    let command = unescape(tag(exec, "Command")?).trim_matches('"').to_string();
    let arguments = tag(exec, "Arguments").map(unescape).unwrap_or_default();
    (!command.is_empty()).then_some((command, arguments))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn action_is_exe(command: &str) -> bool {
    !command.to_ascii_lowercase().ends_with("wscript.exe")
}

/// Что не так с действием задачи: нет файла, на который она ссылается, или
/// она смотрит не на установленный мост. None - всё на месте.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn action_hint(
    command: &str,
    arguments: &str,
    bridge_exe: Option<&std::path::Path>,
    vbscript_dll: &std::path::Path,
    exists: impl Fn(&std::path::Path) -> bool,
) -> Option<&'static str> {
    if !action_is_exe(command) {
        // Легаси: wscript + runner-vbs. В Windows 11 VBScript можно удалить.
        if !exists(vbscript_dll) {
            return Some("VBScript в Windows отключён");
        }
        let vbs = arguments.trim().trim_matches('"');
        if !vbs.is_empty() && !exists(std::path::Path::new(vbs)) {
            return Some("runner-vbs из задачи не найден");
        }
        return None;
    }
    let path = std::path::Path::new(command);
    if !exists(path) {
        return Some("файла из задачи нет");
    }
    let same = bridge_exe.is_some_and(|b| {
        b.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase()
    });
    if bridge_exe.is_some() && !same {
        return Some("задача указывает не на установленный мост");
    }
    None
}

#[cfg(test)]
mod windows_hint_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn last_result_from_schtasks_csv() {
        let csv = "\r\n\"PC\",\"\\ClodBridge\",\"N/A\",\"Готово\",\"Только интерактивный\",\"02.12.2026 20:03:45\",\"267009\",\"Н/Д\",\"C:\\a b\\clod-bridge.exe --rules \"C:\\x\",\"Н/Д\"\r\n";
        assert_eq!(parse_last_result(csv), Some(0x41301));
        let neg = "\"PC\",\"\\ClodBridge\",\"N/A\",\"s\",\"m\",\"t\",\"-2147024894\",\"a\"";
        assert_eq!(parse_last_result(neg), Some(0x8007_0002));
        let unsigned = "\"PC\",\"\\ClodBridge\",\"N/A\",\"s\",\"m\",\"t\",\"2147942402\",\"a\"";
        assert_eq!(parse_last_result(unsigned), Some(0x8007_0002));
        assert_eq!(parse_last_result("\"PC\",\"\\ClodBridge\",\"N/A\""), None);
        assert_eq!(parse_last_result("ОШИБКА: задача не найдена"), None);
        assert_eq!(parse_last_result(""), None);
    }

    #[test]
    fn result_codes_become_short_hints() {
        assert_eq!(task_result_hint(0x8007_0002), "итог задачи 0x80070002 - файл не найден");
        assert_eq!(task_result_hint(0x8007_010B), "итог задачи 0x8007010B - неверная папка запуска");
        assert_eq!(
            task_result_hint(0x8007_10E0),
            "итог задачи 0x800710E0 - запуск отклонён системой (условия задачи или политика)"
        );
        assert_eq!(
            task_result_hint(win32_to_hresult(4551)),
            "итог задачи 0x800711C7 - Windows не пускает мост: его заблокировал Smart App Control или политика организации"
        );
        assert_eq!(task_result_hint(0x41303), "итог задачи 0x00041303 - задача ещё ни разу не запускалась");
        assert_eq!(task_result_hint(1), "процесс задачи вышел с кодом 1");
        assert_eq!(task_result_hint(0), "процесс задачи вышел с кодом 0");
        assert_eq!(task_result_hint(0x8000_FFFF), "итог задачи 0x8000FFFF");
        // Ошибки запуска процесса (Win32) - в том же виде, что у Планировщика.
        assert_eq!(task_result_hint(win32_to_hresult(1260)), "итог задачи 0x800704EC - запуск запрещён политикой");
        assert_eq!(task_result_hint(win32_to_hresult(225)), "итог задачи 0x800700E1 - файл заблокирован антивирусом");
        for code in [0u32, 1, 2, 0x41301, 0x8007_0002, 0x8007_10E0, 0xC000_0142] {
            let h = task_result_hint(code);
            assert!(!h.contains('—') && !h.contains('–'), "{h}");
        }
    }

    #[test]
    fn hints_do_not_split_crash_groups_by_number() {
        // Сервер группирует по нормализованному тексту: неизвестные коды и
        // коды выхода сливаются в одну группу, подписи кодов - различаются.
        let a = format!("Не удалось запустить мост: x; {}", task_result_hint(0x8000_1234));
        let b = format!("Не удалось запустить мост: x; {}", task_result_hint(0x8000_5678));
        assert_eq!(crate::telemetry_scrub::normalize_msg(&a), crate::telemetry_scrub::normalize_msg(&b));
        let c = crate::telemetry_scrub::normalize_msg(&task_result_hint(3));
        let d = crate::telemetry_scrub::normalize_msg(&task_result_hint(42));
        assert_eq!(c, d);
    }

    #[test]
    fn action_is_read_from_task_xml() {
        let xml = "<Task><Actions Context=\"Author\"><Exec>\r\n<Command>C:\\Users\\Мария &amp; Co\\clod-bridge.exe</Command>\r\n<Arguments>--rules &quot;C:\\a.json&quot;</Arguments>\r\n</Exec></Actions></Task>";
        let (cmd, args) = task_action(xml).unwrap();
        assert_eq!(cmd, "C:\\Users\\Мария & Co\\clod-bridge.exe");
        assert_eq!(args, "--rules \"C:\\a.json\"");
        let vbs = "<Exec><Command>wscript.exe</Command><Arguments>\"C:\\p\\clod-bridge-runner.vbs\"</Arguments></Exec>";
        assert_eq!(task_action(vbs).unwrap().0, "wscript.exe");
        assert_eq!(task_action("<Task></Task>"), None);
    }

    #[test]
    fn action_hint_checks_files() {
        let exe = Path::new("C:\\p\\clod-bridge.exe");
        let dll = Path::new("C:\\W\\System32\\vbscript.dll");
        let all = |_: &Path| true;
        let none = |_: &Path| false;
        assert_eq!(action_hint("C:\\p\\clod-bridge.exe", "", Some(exe), dll, all), None);
        assert_eq!(action_hint("c:\\P\\Clod-Bridge.exe", "", Some(exe), dll, all), None);
        assert_eq!(action_hint("C:\\p\\clod-bridge.exe", "", Some(exe), dll, none), Some("файла из задачи нет"));
        assert_eq!(
            action_hint("C:\\old\\clod-bridge.exe", "", Some(exe), dll, all),
            Some("задача указывает не на установленный мост")
        );
        let vbs_args = "\"C:\\p\\runner.vbs\"";
        assert_eq!(action_hint("wscript.exe", vbs_args, Some(exe), dll, all), None);
        assert_eq!(
            action_hint("wscript.exe", vbs_args, Some(exe), dll, |p: &Path| p != dll),
            Some("VBScript в Windows отключён")
        );
        assert_eq!(
            action_hint("wscript.exe", vbs_args, Some(exe), dll, |p: &Path| p == dll),
            Some("runner-vbs из задачи не найден")
        );
    }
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

    #[test]
    fn ai_editors_go_with_other_ai() {
        let (_, other) = SERVICE_GROUPS.iter().find(|(g, _)| *g == "other_ai").unwrap();
        for d in ["cursor.sh", "cursor.com", "windsurf.com", "codeium.com", "codeiumdata.com", "devin.ai"] {
            assert!(other.contains(&d), "{d}");
        }
        // Каждый адрес - ровно в одной группе: иначе назначение прокси двоится.
        let all: Vec<&str> = SERVICE_GROUPS.iter().flat_map(|(_, d)| d.iter().copied()).collect();
        for d in other.iter() {
            assert_eq!(all.iter().filter(|x| *x == d).count(), 1, "{d}");
        }
    }
}

#[cfg(test)]
mod route_mode_tests {
    use super::*;

    /// Запасной путь к прокси выключен (по умолчанию) - полей в правилах нет
    /// вовсе: текст тот же, что у 1.0. Включён - поле есть; список Happ - только
    /// пока весь трафик забирает Happ; одобренный туннель - только не рабочий
    /// VPN; под рабочим VPN - пауза (полей нет).
    #[test]
    fn vpn_fallback_fields_only_when_on() {
        use crate::vpn_fallback::{ApprovedTunnel, RulesCtx};
        let mut s = crate::settings::Settings::default();
        let plain = rules_json_with(&s, None);
        assert!(plain.get("vpn_fallback").is_none() && plain.get("vpn_direct_hosts").is_none());
        assert_eq!(rules_json(&s), plain, "выключен - как без VPN");
        let plain_text = serde_json::to_string(&plain).unwrap();
        s.vpn_fallback = Some(false);
        s.happ_direct_hosts = vec!["5.6.7.8".into()];
        s.vpn_reset = 4;
        let tunnel = Some(ApprovedTunnel { name: "utun4".into(), index: 20, gen: 7 });
        let happ = RulesCtx { happ: true, work: false, tunnel: tunnel.clone() };
        assert_eq!(rules_json_with(&s, Some(&happ)), plain, "выключен - ни списка Happ, ни туннеля, ни vpn_reset");
        assert_eq!(serde_json::to_string(&rules_json_with(&s, Some(&happ))).unwrap(), plain_text, "байт в байт");
        s.vpn_fallback = Some(true);
        let on = rules_json_with(&s, Some(&happ));
        if crate::vpn_fallback::supported() {
            assert_eq!(on["vpn_fallback"], true);
            assert_eq!(on["vpn_direct_hosts"], serde_json::json!(["5.6.7.8"]));
            assert_eq!(on["vpn_tunnel"], serde_json::json!({ "name": "utun4", "index": 20, "gen": 7 }));
            assert_eq!(on["vpn_reset"], 4);
            let bare = rules_json_with(&s, Some(&RulesCtx::default()));
            assert!(bare.get("vpn_direct_hosts").is_none() && bare.get("vpn_tunnel").is_none());
            // Рабочий VPN (даже с тем же именем туннеля): пауза, полей нет.
            assert_eq!(rules_json_with(&s, Some(&RulesCtx { happ: true, work: true, tunnel: None })), plain);
        } else {
            assert_eq!(on, plain, "на системе без поддержки полей нет");
        }
    }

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

    /// Правила помечены списком прокси моста (пул, затем резервы): мост на
    /// ходу не применит их к другому списку. Пароль на отметку не влияет.
    #[test]
    fn rules_carry_proxy_list_digest() {
        let mut s = crate::settings::Settings::default();
        s.proxies = vec!["http://user:secret@10.0.0.1:8000".into(), "socks5://10.0.0.2:1080".into()];
        assert_eq!(rules_json(&s)["pool"], "6a2799f19196b2c4");
        s.proxies[0] = "http://user:changed@10.0.0.1:8000".into();
        assert_eq!(rules_json(&s)["pool"], "6a2799f19196b2c4");
        s.proxies.swap(0, 1);
        assert_ne!(rules_json(&s)["pool"], "6a2799f19196b2c4");
    }

    /// Записи из разных потоков не делят временный файл: каждая заменяет
    /// файл целиком, без ошибок и без остатков рядом.
    #[test]
    fn parallel_rules_writes_do_not_share_temp_file() {
        let dir = std::env::temp_dir().join(format!("clod-rules-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bridge-rules.json");
        let texts: Vec<String> = (0..8).map(|i| format!("{{\"mode\":\"smart\",\"n\":{i}}}")).collect();
        std::thread::scope(|s| {
            for t in &texts {
                let path = &path;
                s.spawn(move || {
                    for _ in 0..20 {
                        replace_file(path, t).unwrap();
                    }
                });
            }
        });
        assert!(texts.contains(&std::fs::read_to_string(&path).unwrap()));
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("bridge-rules.json")], "временные файлы убраны");
        let _ = std::fs::remove_dir_all(&dir);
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
