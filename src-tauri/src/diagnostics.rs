//! «Отчёт для поддержки»: всё, что нужно, чтобы понять проблему человека
//! удалённо, - одним текстом, который он пересылает разработчику.
//!
//! Без секретов: адреса прокси - только host:port (логин и пароль никогда не
//! попадают в отчёт), чужие прокси-переменные - тоже без учётных данных.

use std::fmt::Write as _;
use std::time::Duration;

/// «http://user:pass@1.2.3.4:8000» → «1.2.3.4:8000».
fn host_port(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    rest.trim_end_matches('/').to_string()
}

/// Значение прокси-переменной без учётных данных.
fn mask_proxy_value(v: &str) -> String {
    match v.split_once("://") {
        Some((scheme, _)) => format!("{scheme}://{}", host_port(v)),
        None => host_port(v),
    }
}

/// Логин и пароль прокси из текста ошибки: «scheme://user:pass@» и сами
/// значения, если они попались отдельно (только целым словом: логин «proxy»
/// не должен портить слово «proxyserver»).
fn scrub_secrets(msg: &str, url: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"://[^\s/@]+@").expect("regex"));
    let mut m = re.replace_all(msg, "://").into_owned();
    if let Ok(u) = url::Url::parse(url) {
        let mut secrets: Vec<String> = Vec::new();
        for raw in [u.password().unwrap_or(""), u.username()] {
            secrets.push(raw.to_string());
            if let Ok(dec) = urlencoding_decode(raw) {
                secrets.push(dec);
            }
        }
        // Короткие значения не трогаем: «ab» встречается в любом тексте.
        secrets.retain(|v| v.chars().count() >= 4);
        secrets.sort_by_key(|v| std::cmp::Reverse(v.len()));
        for v in secrets {
            m = replace_word(&m, &v, "<скрыто>");
        }
    }
    m
}

/// Заменить `what`, если по краям не буквы и не цифры.
fn replace_word(text: &str, what: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(what) {
        let before = rest[..i].chars().next_back().or_else(|| out.chars().next_back());
        let after = rest[i + what.len()..].chars().next();
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        out.push_str(&rest[..i]);
        out.push_str(if word(before) || word(after) { what } else { with });
        rest = &rest[i + what.len()..];
    }
    out.push_str(rest);
    out
}

/// %XX в байты (пароль в адресе бывает закодирован).
fn urlencoding_decode(s: &str) -> Result<String, ()> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).map_err(|_| ())?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| ())?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

// ── Последняя проверка прокси самой программой ──

/// Каким путём шла проверка.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CheckPath {
    /// Обычным путём (если VPN включён - через него).
    Plain,
    /// Мимо VPN, как ходит мост.
    Bypass,
    /// Мимо VPN не пустил - повторили обычным путём, так прошло.
    BypassRefused,
    /// Не прошло ни мимо VPN, ни обычным путём.
    BothFailed,
    /// Мост идёт к прокси через VPN (запасной путь) - проверка шла так же.
    BridgeVpn,
}

#[derive(Debug, Clone)]
pub struct CheckRecord {
    pub at: std::time::SystemTime,
    /// Адрес проверенного прокси (host:port) - только у ручной проверки.
    pub proxy: Option<String>,
    /// Итог и ошибки - уже без логина и пароля.
    pub summary: String,
    pub ok: bool,
    pub path: CheckPath,
    /// Был ли туннель VPN во время проверки.
    pub tunnel: bool,
}

/// Последняя ручная проверка и последний пинг пула. Только в памяти процесса.
static LAST_CHECK: std::sync::Mutex<(Option<CheckRecord>, Option<CheckRecord>)> = std::sync::Mutex::new((None, None));

fn path_text(path: CheckPath, tunnel: bool) -> &'static str {
    match (path, tunnel) {
        (CheckPath::Bypass, _) => "мимо VPN",
        (CheckPath::BypassRefused, _) => "мимо VPN не пустил, повтор обычным путём",
        (CheckPath::BothFailed, _) => "не прошло ни мимо VPN, ни обычным путём",
        (CheckPath::BridgeVpn, _) => "через VPN, как мост (запасной путь)",
        (CheckPath::Plain, true) => "через VPN",
        (CheckPath::Plain, false) => "обычным путём, VPN не было",
    }
}

/// Итог проверки прокси с IP и страной («Проверить», мастер, резервы).
pub fn note_manual_check(url: &str, ok: bool, error: Option<&str>, tunnel: bool) {
    let summary = match error {
        _ if ok => "прошла".to_string(),
        Some(e) => format!("не прошла - {}", scrub_secrets(e, url)),
        None => "не прошла".to_string(),
    };
    let rec = CheckRecord {
        at: std::time::SystemTime::now(),
        proxy: Some(host_port(url)),
        summary,
        ok,
        path: CheckPath::Plain,
        tunnel,
    };
    LAST_CHECK.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(rec);
}

/// Один прокси в итоге пинга.
pub struct PingItem {
    pub url: String,
    /// Номер в списке моста (пул, затем резервы) - как в /healthz.
    pub index: usize,
    /// Резерв какого прокси пула; None - сам прокси пула.
    pub backup_of: Option<usize>,
    pub ok: bool,
    pub error: Option<String>,
    pub path: CheckPath,
}

/// Итог пинга пула.
pub fn note_pool_ping(items: &[PingItem], tunnel: bool) {
    let alive = items.iter().filter(|i| i.ok).count();
    let backups = items.iter().filter(|i| i.backup_of.is_some()).count();
    let mut summary = format!("работают {alive} из {}", items.len());
    if backups > 0 {
        let _ = write!(summary, " (из них резервов: {backups})");
    }
    for it in items.iter().filter(|i| !i.ok) {
        let label = match it.backup_of {
            Some(j) => format!("резерв для #{j}"),
            None => format!("#{}", it.index),
        };
        let e = it.error.as_deref().map(|e| scrub_secrets(e, &it.url)).unwrap_or_else(|| "не работает".into());
        let _ = write!(summary, "; {label} {}: {e} (путь: {})", host_port(&it.url), path_text(it.path, tunnel));
    }
    // Общий путь - самый говорящий из всех.
    let path = items
        .iter()
        .map(|i| i.path)
        .max_by_key(|p| match p {
            CheckPath::Plain => 0,
            CheckPath::Bypass => 1,
            CheckPath::BothFailed => 2,
            CheckPath::BridgeVpn => 3,
            CheckPath::BypassRefused => 4,
        })
        .unwrap_or(CheckPath::Plain);
    let rec = CheckRecord {
        at: std::time::SystemTime::now(),
        proxy: None,
        summary,
        ok: !items.is_empty() && alive == items.len(),
        path,
        tunnel,
    };
    LAST_CHECK.lock().unwrap_or_else(|e| e.into_inner()).1 = Some(rec);
}

fn ago(at: std::time::SystemTime, now: std::time::SystemTime) -> String {
    let d = now.duration_since(at).map(|d| d.as_secs()).unwrap_or(0);
    match d {
        0..=59 => format!("{d} с назад"),
        60..=3599 => format!("{} мин назад", d / 60),
        _ => format!("{} ч {} мин назад", d / 3600, d % 3600 / 60),
    }
}

/// `pool` - адреса пула (host:port) для серверной версии: адрес проверки вне
/// пула (недонабранный в мастере, чужой) туда не уходит. None - показать всё.
fn check_line(name: &str, rec: &Option<CheckRecord>, now: std::time::SystemTime, pool: Option<&[String]>) -> String {
    match rec {
        None => format!("{name}: с запуска программы не было"),
        Some(r) => {
            let proxy = match (&r.proxy, pool) {
                (Some(p), Some(pool)) if !pool.contains(p) => "прокси <не из пула>: ".to_string(),
                (Some(p), _) => format!("прокси {p}: "),
                (None, _) => String::new(),
            };
            format!(
                "{name}: {}, {}; {proxy}{}; путь: {}",
                ago(r.at, now),
                if r.ok { "успех" } else { "ОШИБКА" },
                r.summary,
                path_text(r.path, r.tunnel)
            )
        }
    }
}

/// Имя интерфейса для сервера: системные имена как есть, данные человеком - нет.
fn mask_iface(name: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^(?i:(utun|ipsec|tun|tap|wg|en|eth|ppp|bridge)\d*|ethernet( \d+)?|wi-fi( \d+)?|wlan( \d+)?)$")
            .expect("regex")
    });
    if re.is_match(name) {
        name.to_string()
    } else {
        "<iface>".to_string()
    }
}

/// Раздел «VPN»: что видит программа и как мост обходит туннель. Для сервера
/// имя VPN - только известная марка: службу человек мог назвать как угодно.
fn vpn_section(r: &mut String, vpn: &crate::vpn::VpnStatus, bypass: Option<&serde_json::Value>, redact: bool) {
    let _ = writeln!(r, "\n--- VPN ---");
    let name = match vpn.name.as_deref() {
        None => "имя не узнали".to_string(),
        Some(n) if redact => crate::vpn::brand_of(n).unwrap_or("<vpn>").to_string(),
        Some(n) => n.to_string(),
    };
    let _ = writeln!(r, "VPN: {}", if vpn.active { format!("включён ({name})") } else { "не найден".to_string() });
    if vpn.sota {
        let _ = writeln!(r, "SOTA VPN: запущен");
    }
    match bypass.filter(|b| !b.is_null()) {
        None => {
            let _ = writeln!(r, "Обход VPN мостом: туннеля нет или мост не сообщает");
        }
        Some(b) => {
            let ok = match b["ok"].as_bool() {
                Some(true) => "да".to_string(),
                Some(false) => "нет, VPN не пускает мимо себя".to_string(),
                None => "ещё не пробовал".to_string(),
            };
            let age = b["ok_age_sec"].as_u64().map(|s| format!(" ({s} с назад)")).unwrap_or_default();
            let iface = |v: &serde_json::Value| {
                let s = v.as_str().unwrap_or("?");
                if redact {
                    mask_iface(s)
                } else {
                    s.to_string()
                }
            };
            let _ = writeln!(
                r,
                "Обход VPN мостом: туннель «{}», через «{}», удаётся: {ok}{age}",
                iface(&b["tunnel"]),
                iface(&b["via"]),
            );
        }
    }
}

/// Версия для отправки разработчику: без списка сайтов, меток прокси,
/// корпоративных прокси и чужих доменов из ошибок моста. Видимый в программе
/// отчёт не меняется.
pub fn report_for_server() -> String {
    build(true)
}

/// Домен из встроенного списка сервисов (не личный, полезен для разбора).
pub(crate) fn is_service_domain(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_lowercase();
    crate::tasks::SERVICE_GROUPS
        .iter()
        .flat_map(|(_, d)| d.iter())
        .any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

/// Ошибка моста для сервера: домены вне списка сервисов - <host>.
fn redact_bridge_error(msg: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"(назначение для |прямое соединение с )([^\s:]+)").expect("regex")
    });
    re.replace_all(msg, |c: &regex::Captures| {
        let host = &c[2];
        format!("{}{}", &c[1], if is_service_domain(host) { host } else { "<host>" })
    })
    .into_owned()
}

/// Чужой (корпоративный) прокси: адрес не отправляем. Свой мост виден как есть.
fn mask_corp(v: &str) -> String {
    let hp = host_port(v).to_lowercase();
    if hp.starts_with("127.0.0.1") || hp.starts_with("localhost") || hp.starts_with("[::1]") {
        mask_proxy_value(v)
    } else {
        "<proxy>".to_string()
    }
}

fn build(redact: bool) -> String {
    let mut r = String::new();
    let s = crate::settings::load_with_presets();
    let _ = writeln!(r, "=== Clod Helper - отчёт для поддержки ===");
    let _ = writeln!(r, "Версия: {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(
        r,
        "ОС: {} ({})",
        sysinfo::System::long_os_version().unwrap_or_default(),
        std::env::consts::ARCH
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = writeln!(r, "Время (unix): {now}");
    let _ = writeln!(r, "Автообновление: {}", if s.auto_update == Some(true) { "включено" } else { "выключено" });
    if let Some(w) = crate::auto_update::last_wait_line() {
        let _ = writeln!(r, "Тихая установка: {w}");
    }
    let _ = writeln!(r, "Через прокси сейчас идёт: {}", crate::usage::collect().describe());

    // ── Мост ──
    let _ = writeln!(r, "\n--- Мост ---");
    let exe = crate::shim::bridge_exe_path().filter(|p| p.exists());
    let _ = writeln!(
        r,
        "Установлен: {}",
        exe.as_deref().and_then(crate::tasks::exe_version).unwrap_or_else(|| "нет / не запускается".into())
    );
    let st = crate::shim::status();
    let _ = writeln!(r, "Процесс: {}", if st.running { "работает" } else { "НЕ работает" });
    let task = crate::tasks::status();
    let _ = writeln!(r, "Автозапуск: {}", if task.registered { task.state.unwrap_or_default() } else { "не настроен".into() });
    let ports = [
        (crate::shim::LISTEN_PORT, "общий"),
        (crate::claude_desktop::PROXY_PORT, "Claude"),
        (crate::tasks::SITES_PORT, "сайты"),
    ];
    let mut errors_shown = false;
    let mut bypass: Option<serde_json::Value> = None;
    let mut general: Option<serde_json::Value> = None;
    for (port, name) in ports {
        match crate::monitor::fetch_healthz_port(port, Duration::from_millis(500)) {
            Some(h) => {
                if port == crate::shim::LISTEN_PORT {
                    bypass = h.get("vpn_bypass").cloned();
                    general = Some(h.clone());
                }
                let _ = writeln!(
                    r,
                    "Вход {port} ({name}): v{} режим={} uptime={}с всего={} через прокси={} напрямую={} ошибок={} активных={}",
                    h["version"].as_str().unwrap_or("?"),
                    h["mode"].as_str().unwrap_or("?"),
                    h["uptime_sec"],
                    h["total"],
                    h["via_upstream"],
                    h["via_direct"],
                    h["errors"],
                    h["active"],
                );
                if port == crate::shim::LISTEN_PORT {
                    for u in h["upstreams"].as_array().into_iter().flatten() {
                        let _ = writeln!(
                            r,
                            "  прокси {}: здоров={} ok={} fail={} подряд={} задержка={}мс",
                            host_port(u["url"].as_str().unwrap_or("")),
                            u["healthy"],
                            u["ok"],
                            u["fail"],
                            u["fail_streak"],
                            u["latency_ms"],
                        );
                    }
                }
                if let Some(errs) = h["last_errors"].as_array().filter(|e| !e.is_empty()) {
                    errors_shown = true;
                    let _ = writeln!(r, "  последние ошибки входа {port}:");
                    for e in errs.iter().rev().take(8).collect::<Vec<_>>().into_iter().rev() {
                        let msg = e["msg"].as_str().unwrap_or("");
                        let msg = if redact { redact_bridge_error(msg) } else { msg.to_string() };
                        let _ = writeln!(r, "    [{}с] {}", e["t"], msg);
                    }
                }
            }
            None => {
                let _ = writeln!(r, "Вход {port} ({name}): НЕ отвечает");
            }
        }
    }
    if !errors_shown {
        let _ = writeln!(r, "Ошибок в журнале моста нет");
    }

    let vpn_now = crate::vpn::status();
    vpn_section(&mut r, &vpn_now, bypass.as_ref(), redact);
    r.push_str(&crate::vpn_fallback::report_block(&s, general.as_ref(), &vpn_now, redact));
    if crate::vpn_fallback::supported() {
        let _ = writeln!(
            r,
            "Проверки программы: {}",
            match (crate::vpn_fallback::enabled(), crate::net_bypass::prefer_plain_left()) {
                (true, _) => "идут тем же путём, что мост".to_string(),
                (false, Some(left)) => format!("как в 1.0; мимо VPN не пустил, ещё {left} с идут обычным путём"),
                (false, None) => "как в 1.0 (мимо VPN, если он есть)".to_string(),
            }
        );
    }

    // ── Прокси и маршрутизация ──
    let _ = writeln!(r, "\n--- Прокси ---");
    let pool = crate::settings::effective_proxies(&s);
    for (i, u) in pool.iter().enumerate() {
        let label = if redact {
            String::new()
        } else {
            s.proxy_labels.get(u).map(|l| format!(" «{l}»")).unwrap_or_default()
        };
        let _ = writeln!(r, "#{i}{label}: {}", host_port(u));
    }
    if pool.is_empty() {
        let _ = writeln!(r, "пул пуст");
    }
    {
        let last = LAST_CHECK.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let now = std::time::SystemTime::now();
        let hosts: Vec<String> = crate::settings::bridge_upstreams(&s).iter().map(|u| host_port(u)).collect();
        let pool_hosts = redact.then_some(hosts.as_slice());
        let _ = writeln!(r, "{}", check_line("Последняя проверка прокси", &last.0, now, pool_hosts));
        let _ = writeln!(r, "{}", check_line("Пинг пула", &last.1, now, pool_hosts));
    }
    // Что действует на деле - «режим=» у входа 8889 в разделе «Мост».
    let _ = writeln!(r, "Режим общего входа в настройках: {}", crate::settings::route_mode(&s));
    if !s.proxy_assignments.is_empty() {
        let mut a: Vec<_> = s.proxy_assignments.iter().collect();
        a.sort();
        let _ = writeln!(r, "Закрепления: {a:?}");
    }
    let env = crate::env_proxy::read();
    let _ = writeln!(
        r,
        "Переменные прокси: {}",
        if !env.present {
            "нет".to_string()
        } else if env.points_to_bridge {
            // Без NODE_USE_ENV_PROXY Node-программы (fetch) переменные не читают.
            if crate::env_proxy::node_flag_set() { "на мост" } else { "на мост, без NODE_USE_ENV_PROXY" }.to_string()
        } else {
            env.values
                .iter()
                .map(|(k, v)| format!("{k}={}", if redact { mask_corp(v) } else { mask_proxy_value(v) }))
                .collect::<Vec<_>>()
                .join(", ")
        }
    );

    // ── Сайты ──
    let _ = writeln!(r, "\n--- Сайты ---");
    let pac = crate::system_pac::status();
    let _ = writeln!(
        r,
        "«Во всех браузерах»: поддержка={} включено={} стоит в системе={}{}",
        pac.supported,
        pac.enabled,
        pac.active,
        pac.foreign
            .map(|f| format!(" чужая настройка: {}", if redact { mask_corp(&f) } else { mask_proxy_value(&f) }))
            .unwrap_or_default()
    );
    if let Ok(c) = crate::system_pac::read() {
        let _ = writeln!(
            r,
            "Системный прокси {}: флаги={} PAC={} прокси={}",
            crate::OS_NAME,
            c.flags,
            c.pac_url
                .as_deref()
                .map(|u| if redact { "<pac>".to_string() } else { u.split('?').next().unwrap_or(u).to_string() })
                .unwrap_or_else(|| "-".into()),
            c.server
                .as_deref()
                .map(|v| if redact { mask_corp(v) } else { mask_proxy_value(v) })
                .unwrap_or_else(|| "-".into()),
        );
    }
    // На сервер список сайтов не уходит: имена и домены личные. Только число.
    for site in s.sites.iter().filter(|_| !redact) {
        let _ = writeln!(
            r,
            "{} {}: {} (прокси: {})",
            if site.enabled { "✓" } else { "✗" },
            site.name,
            site.domains.join(", "),
            site.proxy.map(|i| format!("#{i}")).unwrap_or_else(|| "авто".into())
        );
    }
    if redact && !s.sites.is_empty() {
        let _ = writeln!(r, "Сайтов: {}", s.sites.len());
    }
    if s.sites.is_empty() {
        let _ = writeln!(r, "сайтов нет");
    }

    // ── Браузеры и приложения ──
    let _ = writeln!(r, "\n--- Приложения ---");
    for p in s.app_profiles.iter().filter(|p| !p.hidden) {
        let browser = crate::apps::is_chromium_browser(p);
        let mode = if browser { format!(" браузер: {}", crate::apps::browser_mode(p)) } else { String::new() };
        // Политика есть и у Firefox (без режима «Сайты» - он только у Chromium).
        let policy = if browser || p.exe_path.as_deref().and_then(crate::browser_policy::policy_domain).is_some() {
            p.exe_path
                .as_deref()
                .and_then(crate::browser_policy::policy_domain)
                .and_then(|d| crate::browser_policy::status(d).ok())
                .map(|st| {
                    format!(
                        " политика={}{}",
                        if st.configured {
                            if redact { mask_corp(&st.server) } else { st.server.clone() }
                        } else {
                            "нет".into()
                        },
                        st.conflict
                            .map(|c| format!(" (конфликт: {})", if redact { "<proxy>".to_string() } else { c }))
                            .unwrap_or_default()
                    )
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let _ = writeln!(
            r,
            "{} [{}]{}{}{}",
            p.name,
            p.id,
            if p.enabled { "" } else { " выкл" },
            mode,
            policy
        );
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_report_redacts_bridge_domains() {
        assert_eq!(
            redact_bridge_error("назначение для mybank.ru указывает на прокси вне пула"),
            "назначение для <host> указывает на прокси вне пула"
        );
        assert_eq!(redact_bridge_error("прямое соединение с shop.example.org:443 не удалось"), "прямое соединение с <host>:443 не удалось");
        assert_eq!(
            redact_bridge_error("прямое соединение с api.anthropic.com:443 не удалось"),
            "прямое соединение с api.anthropic.com:443 не удалось",
            "домены сервисов полезны для разбора"
        );
        assert_eq!(redact_bridge_error("назначение для claude.ai указывает"), "назначение для claude.ai указывает");
        assert_eq!(redact_bridge_error("прямое соединение с notclaude.ai:443"), "прямое соединение с <host>:443");
        assert_eq!(redact_bridge_error("другая ошибка"), "другая ошибка");
    }

    #[test]
    fn corporate_proxy_is_masked_for_server() {
        assert_eq!(mask_corp("http://corp.local:3128"), "<proxy>");
        assert_eq!(mask_corp("proxy.company.com:8080"), "<proxy>");
        assert_eq!(mask_corp("http://127.0.0.1:8889"), "http://127.0.0.1:8889");
    }

    #[test]
    fn secrets_never_leak() {
        assert_eq!(host_port("http://user:secret@1.2.3.4:8000"), "1.2.3.4:8000");
        assert_eq!(host_port("socks5://a:b@h.example:1080/"), "h.example:1080");
        assert_eq!(mask_proxy_value("http://u:p@corp:3128"), "http://corp:3128");
        assert_eq!(mask_proxy_value("127.0.0.1:8889"), "127.0.0.1:8889");
    }

    #[test]
    fn check_errors_lose_login_and_password() {
        let url = "http://alice42:S3cr%40tPass@5.6.7.8:3128";
        assert_eq!(
            scrub_secrets("error sending request via http://alice42:S3cr%40tPass@5.6.7.8:3128/", url),
            "error sending request via http://5.6.7.8:3128/"
        );
        // Отдельно попавшиеся значения - и закодированное, и раскодированное.
        let m = scrub_secrets("логин alice42, пароль S3cr@tPass и S3cr%40tPass", url);
        assert!(!m.contains("alice42") && !m.contains("S3cr"), "{m}");
        assert_eq!(scrub_secrets("Прокси не принял логин или пароль", url), "Прокси не принял логин или пароль");
    }

    #[test]
    fn scrub_keeps_words_that_only_contain_login() {
        let url = "http://proxy:longpass1@5.6.7.8:3128";
        assert_eq!(scrub_secrets("proxyserver ответил: логин proxy", url), "proxyserver ответил: логин <скрыто>");
        assert_eq!(scrub_secrets("x longpass1.", url), "x <скрыто>.");
    }

    fn ping(url: &str, index: usize, backup_of: Option<usize>, ok: bool, error: Option<String>, path: CheckPath) -> PingItem {
        PingItem { url: url.into(), index, backup_of, ok, error, path }
    }

    #[test]
    fn last_checks_are_formatted_without_secrets() {
        let now = std::time::SystemTime::now();
        assert_eq!(check_line("Пинг пула", &None, now, None), "Пинг пула: с запуска программы не было");

        let good = "socks5://bob:hunter2pass@1.2.3.4:1080";
        let bad = "http://carol:topsecret9@5.6.7.8:3128";
        let backup = "http://dave:backup999@9.9.9.9:8000";
        note_pool_ping(
            &[
                ping(good, 0, None, true, None, CheckPath::Bypass),
                ping(bad, 1, None, false, Some(format!("Ошибка: {bad} carol topsecret9")), CheckPath::BypassRefused),
                ping(backup, 2, Some(0), false, None, CheckPath::BothFailed),
            ],
            true,
        );
        note_manual_check(bad, false, Some("Прокси не принял логин или пароль"), true);
        let last = LAST_CHECK.lock().unwrap().clone();
        let ping_line = check_line("Пинг пула", &last.1, now, None);
        let manual = check_line("Последняя проверка прокси", &last.0, now, None);
        assert_eq!(
            ping_line,
            "Пинг пула: 0 с назад, ОШИБКА; работают 1 из 3 (из них резервов: 1); \
             #1 5.6.7.8:3128: Ошибка: http://5.6.7.8:3128 <скрыто> <скрыто> (путь: мимо VPN не пустил, повтор обычным путём); \
             резерв для #0 9.9.9.9:8000: не работает (путь: не прошло ни мимо VPN, ни обычным путём); \
             путь: мимо VPN не пустил, повтор обычным путём"
        );
        assert_eq!(
            manual,
            "Последняя проверка прокси: 0 с назад, ОШИБКА; прокси 5.6.7.8:3128: не прошла - Прокси не принял логин или пароль; путь: через VPN"
        );
        for secret in ["bob", "hunter2pass", "carol", "topsecret9", "dave", "backup999"] {
            assert!(!ping_line.contains(secret) && !manual.contains(secret), "{secret}");
        }
        // Серверная версия: адрес вне пула (недонабранный в мастере) не уходит.
        let pool = vec!["1.2.3.4:1080".to_string()];
        assert!(check_line("Последняя проверка прокси", &last.0, now, Some(&pool)).contains("прокси <не из пула>: не прошла"));

        note_manual_check(good, true, None, false);
        let last = LAST_CHECK.lock().unwrap().clone();
        assert_eq!(
            check_line("Последняя проверка прокси", &last.0, now, Some(&pool)),
            "Последняя проверка прокси: 0 с назад, успех; прокси 1.2.3.4:1080: прошла; путь: обычным путём, VPN не было"
        );
        let hour = now - std::time::Duration::from_secs(3725);
        assert_eq!(ago(hour, now), "1 ч 2 мин назад");
        assert_eq!(ago(now - std::time::Duration::from_secs(125), now), "2 мин назад");
    }

    #[test]
    fn vpn_section_format() {
        let mut r = String::new();
        let vpn = crate::vpn::VpnStatus { active: true, name: Some("WireGuard".into()), ..Default::default() };
        let b = serde_json::json!({"tunnel": "wg0", "via": "Ethernet", "ok": true, "ok_age_sec": 42});
        vpn_section(&mut r, &vpn, Some(&b), false);
        assert_eq!(
            r,
            "\n--- VPN ---\nVPN: включён (WireGuard)\nОбход VPN мостом: туннель «wg0», через «Ethernet», удаётся: да (42 с назад)\n"
        );

        let mut r = String::new();
        let b = serde_json::json!({"tunnel": "utun4", "via": "en0", "ok": false, "ok_age_sec": null});
        vpn_section(&mut r, &crate::vpn::VpnStatus { active: true, name: None, sota: true, ..Default::default() }, Some(&b), false);
        assert!(r.contains("VPN: включён (имя не узнали)\nSOTA VPN: запущен\n"), "{r}");
        assert!(r.contains("удаётся: нет, VPN не пускает мимо себя\n"), "{r}");

        let mut r = String::new();
        vpn_section(&mut r, &crate::vpn::VpnStatus::default(), Some(&serde_json::Value::Null), false);
        assert_eq!(r, "\n--- VPN ---\nVPN: не найден\nОбход VPN мостом: туннеля нет или мост не сообщает\n");
    }

    #[test]
    fn vpn_names_given_by_person_stay_home() {
        // Имя службы и адаптера человек задаёт сам - на сервер только марка.
        let vpn = |n: &str| crate::vpn::VpnStatus { active: true, name: Some(n.into()), ..Default::default() };
        let b = serde_json::json!({"tunnel": "Офис Иванова", "via": "Wi-Fi", "ok": true, "ok_age_sec": 5});
        let mut r = String::new();
        vpn_section(&mut r, &vpn("WireGuard: Офис Иванова"), Some(&b), true);
        assert!(r.contains("VPN: включён (WireGuard)\n"), "{r}");
        assert!(r.contains("туннель «<iface>», через «Wi-Fi»"), "{r}");
        assert!(!r.contains("Иванова"), "{r}");
        let mut r = String::new();
        vpn_section(&mut r, &vpn("Рабочий"), None, true);
        assert!(r.contains("VPN: включён (<vpn>)\n"), "{r}");
        // В программе человек видит всё как есть.
        let mut r = String::new();
        vpn_section(&mut r, &vpn("Рабочий"), Some(&b), false);
        assert!(r.contains("VPN: включён (Рабочий)") && r.contains("туннель «Офис Иванова»"), "{r}");
        for ok in ["utun4", "wg0", "en0", "Ethernet 2", "Wi-Fi", "tun0"] {
            assert_eq!(mask_iface(ok), ok);
        }
    }

    /// Живой отчёт (только чтение): cargo test live_report -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_report() {
        println!("{}", build(false));
    }
}
