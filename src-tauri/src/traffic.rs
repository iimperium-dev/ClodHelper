//! Через мост ли на самом деле идёт приложение - по живым TCP-соединениям.
//!
//! Настройка «записана» ещё не значит «работает»: приложение могли открыть
//! мимо ярлыка, политику мог стереть macOS. Поэтому статус в «Приложениях»
//! считается по факту: один снимок `lsof` на все процессы, соединения
//! раскладываются по приложениям по имени процесса.
//!   - к 127.0.0.1:8889/8890/8891 - через мост;
//!   - наружу (не loopback) - мимо моста.

use serde::Serialize;

use crate::apps::AppProfile;

/// Входы моста: сайты 8887, общий HTTP 8889, строгий Claude 8890, SOCKS
/// 8891 и закреплённые за прокси пула 8892-8896 (8888 мост не слушает).
const BRIDGE_PORTS: std::ops::RangeInclusive<u16> = 8887..=8896;

#[derive(Debug, Serialize, Default, Clone, PartialEq)]
pub struct AppTraffic {
    pub id: String,
    pub running: bool,
    /// Соединений через мост прямо сейчас.
    pub via_bridge: u32,
    /// Соединений наружу мимо моста.
    pub direct: u32,
    /// Известные прямые соединения, которые статус строки не портят:
    /// WhatsApp сам (не окно чата) раз в час качает с сетей Meta фото
    /// профилей для панелей Windows («Поделиться», список на панели задач).
    /// Звонки идут по UDP, таблица TCP их не видит.
    pub known_direct: u32,
    /// Браузер: включённое расширение, перехватившее прокси (FoxyProxy…).
    pub proxy_extension: Option<crate::browser_ext::ProxyExtension>,
    /// Telegram: адрес чужого локального прокси, через который он ходит
    /// («127.0.0.1:1442» - tg-ws-proxy и т.п.); такой трафик идёт мимо моста.
    pub other_proxy: Option<String>,
}

/// Имена процессов, по которым узнаём приложение (префикс: «Claude» ловит и
/// «Claude Helper (Renderer)»). Общие рантаймы (node, git) не берём - они
/// принадлежат кому угодно.
fn traffic_names(p: &AppProfile) -> Vec<String> {
    match p.id.as_str() {
        // Linux: бинарник claude-desktop.
        "claude-desktop" => vec!["Claude".into(), "claude-desktop".into()],
        "vscode" => vec!["Code".into(), "Electron".into()],
        // На Mac Codex живёт внутри ChatGPT.app.
        "codex" => vec!["ChatGPT".into(), "Codex".into()],
        "telegram" => vec!["Telegram".into(), "telegram-desktop".into()],
        "cursor" => vec!["Cursor".into()],
        // Windsurf после переименования - Devin (Devin.exe, Devin.app).
        "windsurf" => vec!["Devin".into(), "Windsurf".into()],
        _ => {
            // Своё приложение: имя бандла («WebStorm.app» → «WebStorm»).
            // Своё приложение: имя бандла/файла («WebStorm.app» → «WebStorm»,
            // «C:\\…\\chrome.exe» → «chrome») - разбор без учёта ОС.
            let from_path = p.exe_path.as_deref().and_then(|e| {
                let leaf = e.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()?;
                let stem = leaf.strip_suffix(".app").or_else(|| leaf.strip_suffix(".exe")).unwrap_or(leaf);
                (!stem.is_empty()).then(|| stem.to_string())
            });
            match from_path {
                Some(stem) => vec![stem],
                // Программа из магазина: имя главного процесса из манифеста
                // («WhatsApp.Root.exe» → «WhatsApp.Root»).
                None => p
                    .process_names
                    .iter()
                    .map(|n| n.strip_suffix(".exe").unwrap_or(n).to_string())
                    .filter(|n| !n.is_empty())
                    .collect(),
            }
        }
    }
}

/// Пометка процесса движка Edge, переименованного в хозяина:
/// «WhatsApp.Root (WebView2)». Под `matches` такое имя - тот же хозяин
/// (префикс и пробел), а `is_engine` отличает окно чата от самой программы.
const ENGINE_SUFFIX: &str = " (WebView2)";

fn is_engine(command: &str) -> bool {
    command.ends_with(ENGINE_SUFFIX)
}

/// Имя движка для хозяина: из «WhatsApp.Root.exe» - «WhatsApp.Root (WebView2)».
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn engine_label(host: &str) -> String {
    if is_engine(host) {
        return host.to_string();
    }
    let stem = match host.len().checked_sub(4) {
        Some(i) if host.is_char_boundary(i) && host[i..].eq_ignore_ascii_case(".exe") => &host[..i],
        _ => host,
    };
    format!("{stem}{ENGINE_SUFFIX}")
}

/// Процессы движка Edge (msedgewebview2.exe) общие для всех программ:
/// соединение принадлежит той, чей процесс - их предок (WhatsApp.Root.exe →
/// msedgewebview2.exe → сетевой процесс). Таким процессам - имя хозяина из
/// `hosts` с пометкой движка (`engine_label`), если он найден не дальше 4
/// предков. Чужие окна движка остаются как были.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn relabel_webview(
    names: &mut std::collections::HashMap<u32, String>,
    parents: &std::collections::HashMap<u32, u32>,
    hosts: &[String],
) {
    if hosts.is_empty() {
        return;
    }
    let webview: Vec<u32> = names
        .iter()
        .filter(|(_, n)| n.eq_ignore_ascii_case("msedgewebview2.exe"))
        .map(|(pid, _)| *pid)
        .collect();
    for pid in webview {
        let mut cur = pid;
        for _ in 0..4 {
            let Some(&parent) = parents.get(&cur) else { break };
            if parent == cur || parent == pid {
                break;
            }
            let Some(name) = names.get(&parent) else { break };
            if matches(name, hosts) {
                let label = engine_label(name);
                names.insert(pid, label);
                break;
            }
            cur = parent;
        }
    }
}

/// Имя процесса совпадает с именем приложения или начинается с него и
/// пробела/скобки («Claude Helper (Renderer)»). Без учёта регистра: на
/// Windows процессы - «claude.exe», «chrome.exe».
fn matches(command: &str, names: &[String]) -> bool {
    let c = command.to_ascii_lowercase();
    let c = c.strip_suffix(".exe").unwrap_or(&c);
    names.iter().any(|n| {
        let n = n.to_ascii_lowercase();
        c == n || c.strip_prefix(n.as_str()).is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('('))
    })
}

/// macOS: Devin CLI (~/.local/bin/devin) - процесс «devin», а Devin Desktop -
/// «Devin» и «Devin Helper (…)». Сравнение по имени без учёта регистра
/// приписало бы CLI строке Windsurf, поэтому его отсеиваем заранее, с учётом
/// регистра. На Windows - по пути (apps::is_devin_cli).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_devin_cli_command(command: &str) -> bool {
    command == "devin"
}

/// Разобрать `lsof -Fcn`: «c<команда>» задаёт процесс, «n<лок>-><удал>» -
/// его соединения. Возвращает (команда, удалённый адрес).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_lsof(out: &str) -> Vec<(String, String)> {
    let mut cmd = String::new();
    let mut conns = Vec::new();
    for line in out.lines() {
        if let Some(c) = line.strip_prefix('c') {
            cmd = c.to_string();
        } else if let Some(n) = line.strip_prefix('n') {
            if let Some((_, remote)) = n.split_once("->") {
                conns.push((cmd.clone(), remote.to_string()));
            }
        }
    }
    conns
}

fn is_bridge(remote: &str) -> bool {
    let port = |host: &str| {
        remote
            .strip_prefix(host)
            .and_then(|p| p.parse::<u16>().ok())
            .is_some_and(|p| BRIDGE_PORTS.contains(&p))
    };
    port("127.0.0.1:") || port("[::1]:")
}

/// Дата-центры Telegram (официальные диапазоны MTProto). Для Telegram
/// «мимо моста» считаем ТОЛЬКО их: сам клиент напрямую проверяет
/// доступность сохранённых в нём прокси и ходит к служебным адресам -
/// это не переписка, и тревога «мимо моста» из-за них была ложной.
fn is_telegram_dc(remote: &str) -> bool {
    if let Some(v6) = remote.strip_prefix('[') {
        return ["2001:b28:f23d:", "2001:b28:f23f:", "2001:67c:4e8:", "2a0a:f280:"]
            .iter()
            .any(|p| v6.starts_with(p));
    }
    let Some(ip) = remote
        .rsplit_once(':')
        .and_then(|(h, _)| h.parse::<std::net::Ipv4Addr>().ok())
    else {
        return false;
    };
    let ip = u32::from(ip);
    let in_net = |net: [u8; 4], bits: u32| {
        let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
        ip & mask == u32::from(std::net::Ipv4Addr::from(net)) & mask
    };
    in_net([149, 154, 160, 0], 20)
        || in_net([91, 108, 0, 0], 16)
        || in_net([91, 105, 192, 0], 23)
        || in_net([95, 161, 64, 0], 20)
        || in_net([185, 76, 151, 0], 24)
}

/// Сети Meta (AS32934): сводные анонсы по RIPEstat на 12.2026 и выданные
/// Facebook блоки ARIN (129.134.0.0/16, 157.240.0.0/16). 31.13.0.0/16 целиком
/// не берём: у Meta в нём только 31.13.24.0/21 и 31.13.64.0/18. Анонсы /24 в
/// 57.141.0.0-57.141.24.255 не взяты: по всей видимости, оттуда ходят роботы
/// Meta, серверов для программ там нет, на счёт они не влияют. Для WhatsApp
/// «мимо моста» - только они: напрямую к службам Microsoft (substrate.office.com,
/// xboxservices, Azure) ходят и сам WhatsApp, и движок Edge, это не переписка.
const META_NETS: &[(std::net::IpAddr, u8)] = &[
    v4(31, 13, 24, 0, 21),
    v4(31, 13, 64, 0, 18),
    v4(45, 64, 40, 0, 22),
    v4(57, 144, 0, 0, 14),
    v4(66, 220, 144, 0, 20),
    v4(69, 63, 176, 0, 20),
    v4(69, 171, 224, 0, 19),
    v4(74, 119, 76, 0, 22),
    v4(102, 132, 96, 0, 20),
    v4(103, 4, 96, 0, 22),
    v4(129, 134, 0, 0, 16),
    v4(157, 240, 0, 0, 16),
    v4(163, 70, 128, 0, 17),
    v4(163, 77, 132, 0, 23),
    v4(163, 77, 136, 0, 23),
    v4(163, 77, 160, 0, 20),
    v4(173, 252, 64, 0, 18),
    v4(179, 60, 192, 0, 22),
    v4(185, 60, 216, 0, 22),
    v4(185, 89, 216, 0, 22),
    v4(204, 15, 20, 0, 22),
    v6([0x2a03, 0x2880, 0, 0, 0, 0, 0, 0], 32),
    v6([0x2620, 0, 0x1c00, 0, 0, 0, 0, 0], 40),
];

const fn v4(a: u8, b: u8, c: u8, d: u8, bits: u8) -> (std::net::IpAddr, u8) {
    (std::net::IpAddr::V4(std::net::Ipv4Addr::new(a, b, c, d)), bits)
}

const fn v6(s: [u16; 8], bits: u8) -> (std::net::IpAddr, u8) {
    let ip = std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]);
    (std::net::IpAddr::V6(ip), bits)
}

/// Адрес из «1.2.3.4:443» или «[2a03::1]:443» (зона «%24» отбрасывается).
fn remote_ip(remote: &str) -> Option<std::net::IpAddr> {
    let host = match remote.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => remote.rsplit_once(':').map(|(h, _)| h).unwrap_or(remote),
    };
    host.split('%').next().unwrap_or(host).parse().ok()
}

fn in_net(ip: std::net::IpAddr, (net, bits): (std::net::IpAddr, u8)) -> bool {
    use std::net::IpAddr::{V4, V6};
    let shift = |width: u32| width.saturating_sub(u32::from(bits));
    match (ip, net) {
        (V4(ip), V4(net)) => {
            let mask = u32::MAX.checked_shl(shift(32)).unwrap_or(0);
            u32::from(ip) & mask == u32::from(net) & mask
        }
        (V6(ip), V6(net)) => {
            let mask = u128::MAX.checked_shl(shift(128)).unwrap_or(0);
            u128::from(ip) & mask == u128::from(net) & mask
        }
        // «::ffff:157.240.1.1» - тот же IPv4.
        (V6(ip), V4(_)) => ip.to_ipv4_mapped().is_some_and(|v4| in_net(V4(v4), (net, bits))),
        (V4(_), V6(_)) => false,
    }
}

fn is_meta(remote: &str) -> bool {
    remote_ip(remote).is_some_and(|ip| META_NETS.iter().any(|&net| in_net(ip, net)))
}

/// Публичные DNS-резолверы (DNS-over-HTTPS / DNS-over-TLS). Движок Chromium
/// в Electron-приложениях (ChatGPT, VS Code…) ходит к ним напрямую, мимо
/// --proxy-server, - это поиск адресов, а не трафик к сервису: ни запросы,
/// ни IP пользователя до OpenAI/Anthropic так не доходят. Считать их «мимо
/// моста» значило бы вечное ложное «Частично мимо».
fn is_dns_resolver(remote: &str) -> bool {
    const RESOLVERS: &[&str] = &[
        // Cloudflare (chrome./mozilla.cloudflare-dns.com, 1.1.1.1)
        "172.64.41.3", "172.64.41.4", "162.159.61.3", "162.159.61.4",
        "104.16.248.249", "104.16.249.249", "1.1.1.1", "1.0.0.1",
        // Google (dns.google), Quad9, AdGuard, Яндекс DNS
        "8.8.8.8", "8.8.4.4", "9.9.9.9", "149.112.112.112",
        "94.140.14.14", "94.140.15.15", "77.88.8.8", "77.88.8.1",
    ];
    let Some((host, port)) = remote.rsplit_once(':') else {
        return false;
    };
    matches!(port, "443" | "853") && RESOLVERS.contains(&host)
}

fn is_loopback(remote: &str) -> bool {
    remote.starts_with("127.") || remote.starts_with("[::1]")
}

/// Адрес в домашней или рабочей сети (192.168.x, 10.x, fe80:: и т. п.).
/// Такие соединения не выходят в интернет: например, Claude Desktop
/// подключается по SSH к соседнему компьютеру. Считать их «мимо моста»
/// было ложной тревогой.
fn is_lan(remote: &str) -> bool {
    match remote_ip(remote) {
        Some(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        Some(std::net::IpAddr::V6(ip)) => {
            let first = ip.segments()[0];
            ip.is_loopback()
                || (first & 0xffc0) == 0xfe80 // fe80::/10 - адрес в пределах сети
                || (first & 0xfe00) == 0xfc00 // fc00::/7 - частная сеть
                || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_private() || v4.is_link_local())
        }
        None => false,
    }
}

/// Свести снимок процессов и соединений к статусу каждого профиля.
fn summarize(
    profiles: &[AppProfile],
    running_cmds: &[String],
    conns: &[(String, String)],
) -> Vec<AppTraffic> {
    profiles
        .iter()
        .map(|p| {
            let names = traffic_names(p);
            let mut t = AppTraffic {
                id: p.id.clone(),
                running: !names.is_empty() && running_cmds.iter().any(|c| matches(c, &names)),
                ..Default::default()
            };
            let telegram = p.id == "telegram";
            let whatsapp = p.app_id.as_deref().and_then(crate::store_apps::group_for) == Some("whatsapp");
            for (cmd, remote) in conns {
                if !matches(cmd, &names) {
                    continue;
                }
                if is_bridge(remote) {
                    t.via_bridge += 1;
                } else if telegram && is_loopback(remote) {
                    // К localhost Telegram ходит только к прокси: чужой
                    // локальный прокси - «открыт, без соединений» было неправдой.
                    t.other_proxy.get_or_insert_with(|| remote.clone());
                } else if is_loopback(remote) || is_lan(remote) || is_dns_resolver(remote) {
                    // Свой компьютер, домашняя сеть, поиск адресов - не утечка.
                } else if telegram {
                    if is_telegram_dc(remote) {
                        t.direct += 1;
                    }
                } else if whatsapp {
                    // Окно чата (движок Edge) идёт в мост по настройке Windows:
                    // его прямое соединение к Meta - утечка. Сам WhatsApp к
                    // Meta напрямую - фото профилей для панелей Windows: их
                    // качает WinINet, а он не читает HTTPS_PROXY. Это ожидаемо.
                    //
                    // Ограничение: если в окружении WhatsApp нет переменных
                    // прокси (выключены, их стёр VPN, WhatsApp запущен раньше),
                    // его встроенная загрузка (.NET: превью ссылок, журналы)
                    // тоже идёт напрямую. Её соединения к Meta попадут сюда,
                    // к чужим сайтам - не в счёт. Различать по переменным -
                    // решение владельца: строка тогда предупреждала бы раз в
                    // час из-за фото профилей, а «Перезапустить» это не лечит.
                    if is_meta(remote) {
                        if is_engine(cmd) {
                            t.direct += 1;
                        } else {
                            t.known_direct += 1;
                        }
                    }
                } else {
                    t.direct += 1;
                }
            }
            t
        })
        .collect()
}

/// Включена ли у браузера политика «всегда через мост» (кэш 30 с: статус -
/// это запуск скрипта).
fn browser_policy_on(app_path: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<HashMap<String, (Instant, bool)>>> = Mutex::new(None);
    let Some(domain) = crate::browser_policy::policy_domain(app_path) else {
        return false;
    };
    if let Ok(mut c) = CACHE.lock() {
        let map = c.get_or_insert_with(HashMap::new);
        if let Some((t, v)) = map.get(domain) {
            if t.elapsed() < Duration::from_secs(30) {
                return *v;
            }
        }
        let on = crate::browser_policy::status(domain).is_ok_and(|s| s.configured);
        map.insert(domain.to_string(), (Instant::now(), on));
        return on;
    }
    false
}

/// Снимок не чаще раза в 3 с: страница «Приложения» и окно настроек могут
/// спросить почти одновременно, а lsof по всем процессам - не бесплатный.
#[cfg(not(target_os = "windows"))]
pub fn snapshot(profiles: &[AppProfile]) -> Vec<AppTraffic> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Vec<String>, Vec<AppTraffic>)>> = Mutex::new(None);
    let ids: Vec<String> = profiles.iter().map(|p| p.id.clone()).collect();
    if let Ok(c) = CACHE.lock() {
        if let Some((t, k, v)) = c.as_ref() {
            if t.elapsed() < Duration::from_secs(3) && *k == ids {
                return v.clone();
            }
        }
    }
    let fresh = snapshot_uncached(profiles);
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), ids, fresh.clone()));
    }
    fresh
}

#[cfg(target_os = "macos")]
fn snapshot_uncached(profiles: &[AppProfile]) -> Vec<AppTraffic> {
    use std::process::Command;
    // -c: только имя процесса (без пути), как его показывает lsof.
    let running: Vec<String> = Command::new("/bin/ps")
        .args(["-axc", "-o", "comm="])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|c| !is_devin_cli_command(c))
                .collect()
        })
        .unwrap_or_default();
    // +c 0: полное имя команды (по умолчанию lsof режет до 9 символов).
    let out = Command::new("/usr/sbin/lsof")
        .args(["+c", "0", "-nP", "-iTCP", "-sTCP:ESTABLISHED", "-Fcn"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let conns: Vec<(String, String)> =
        parse_lsof(&out).into_iter().filter(|(c, _)| !is_devin_cli_command(c)).collect();
    let mut t = summarize(profiles, &running, &conns);
    mark_proxy_extensions(&mut t, profiles);
    t
}

/// Linux: соединения с PID - из `ss` (iproute2 есть в любой Ubuntu, lsof -
/// не всегда), имя процесса - по файлу программы (/proc/PID/exe): имя
/// процесса в ядре обрезано до 15 знаков («telegram-deskto»).
#[cfg(target_os = "linux")]
fn snapshot_uncached(profiles: &[AppProfile]) -> Vec<AppTraffic> {
    let procs = crate::apps::running_processes();
    let names: std::collections::HashMap<u32, String> = procs
        .iter()
        .map(|p| {
            let name = p
                .exe
                .as_deref()
                .and_then(|e| e.file_name())
                .map(|n| n.to_string_lossy().trim_end_matches(" (deleted)").to_string())
                .unwrap_or_else(|| p.name.clone());
            (p.pid, name)
        })
        .collect();
    let running: Vec<String> = names.values().cloned().collect();
    let out = std::process::Command::new("ss")
        .args(["-tnpH", "state", "established"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let conns: Vec<(String, String)> = parse_ss(&out)
        .into_iter()
        .filter_map(|(pid, remote)| names.get(&pid).map(|n| (n.clone(), remote)))
        .collect();
    let mut t = summarize(profiles, &running, &conns);
    mark_proxy_extensions(&mut t, profiles);
    t
}

/// Разобрать `ss -tnpH state established`: «0 0 лок удал users:(("имя",pid=N,fd=M),…)».
/// Возвращает (PID, удалённый адрес) - адрес в виде «1.2.3.4:443» или
/// «[::1]:8889» (IPv4 внутри IPv6 «[::ffff:1.2.3.4]» - как обычный IPv4).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_ss(out: &str) -> Vec<(u32, String)> {
    let mut conns = Vec::new();
    for line in out.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 {
            continue;
        }
        let remote = cols[3];
        let remote = match remote.strip_prefix("[::ffff:").and_then(|r| r.split_once("]:")) {
            Some((ip, port)) if ip.parse::<std::net::Ipv4Addr>().is_ok() => format!("{ip}:{port}"),
            _ => remote.to_string(),
        };
        let users = cols[4..].join(" ");
        let mut seen = Vec::new();
        for part in users.split("pid=").skip(1) {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(pid) = digits.parse::<u32>() {
                if !seen.contains(&pid) {
                    seen.push(pid);
                    conns.push((pid, remote.clone()));
                }
            }
        }
    }
    conns
}

/// Браузеры: включённое расширение, перехватившее прокси (FoxyProxy…).
fn mark_proxy_extensions(t: &mut [AppTraffic], profiles: &[AppProfile]) {
    for (traffic, p) in t.iter_mut().zip(profiles) {
        let Some(path) = p.exe_path.as_deref() else { continue };
        let Some(ext) = crate::browser_ext::proxy_extensions(path).into_iter().next() else {
            continue;
        };
        // Политика «всегда через мост» главнее расширений - тогда FoxyProxy
        // и т.п. уже ничего не перехватывают (проверяем, только если есть кого).
        if !browser_policy_on(path) {
            traffic.proxy_extension = Some(ext);
        }
    }
}

/// Windows: те же правила; соединения с PID - из таблицы TCP системы
/// (GetExtendedTcpTable), имена процессов - sysinfo. Без tasklist/netstat:
/// те стоили секунды на каждый опрос. Кэш 3 с, как на macOS.
#[cfg(target_os = "windows")]
pub fn snapshot(profiles: &[AppProfile]) -> Vec<AppTraffic> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Vec<String>, Vec<AppTraffic>)>> = Mutex::new(None);
    let ids: Vec<String> = profiles.iter().map(|p| p.id.clone()).collect();
    if let Ok(c) = CACHE.lock() {
        if let Some((t, k, v)) = c.as_ref() {
            if t.elapsed() < Duration::from_secs(3) && *k == ids {
                return v.clone();
            }
        }
    }
    let mut names = process_names();
    // Окна движка Edge программ из магазина (WhatsApp) - на их строку.
    let hosts: Vec<String> = profiles
        .iter()
        .filter(|p| crate::store_apps::is_store_row(p))
        .flat_map(traffic_names)
        .collect();
    if !hosts.is_empty() {
        let parents: std::collections::HashMap<u32, u32> = crate::apps::running_processes()
            .iter()
            .filter_map(|p| Some((p.pid, p.parent?)))
            .collect();
        relabel_webview(&mut names, &parents, &hosts);
    }
    let running: Vec<String> = names.values().cloned().collect();
    let conns: Vec<(String, String)> = crate::win::established_tcp()
        .into_iter()
        .filter_map(|(pid, remote)| names.get(&pid).map(|n| (n.clone(), remote)))
        .collect();
    let mut fresh = summarize(profiles, &running, &conns);
    mark_proxy_extensions(&mut fresh, profiles);
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), ids, fresh.clone()));
    }
    fresh
}

/// PID → имя образа («chrome.exe»): общий снимок процессов приложения.
#[cfg(target_os = "windows")]
fn process_names() -> std::collections::HashMap<u32, String> {
    crate::apps::running_processes()
        .iter()
        // Devin CLI (devin.exe) - не Devin Desktop, хоть имя то же.
        .filter(|p| !p.exe.as_deref().is_some_and(crate::apps::is_devin_cli))
        .map(|p| (p.pid, p.name.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::LaunchKind;

    fn profile(id: &str, exe: Option<&str>) -> AppProfile {
        AppProfile {
            id: id.into(),
            name: id.into(),
            kind: LaunchKind::ExeFlag,
            exe_path: exe.map(String::from),
            app_id: None,
            process_names: Vec::new(),
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        }
    }

    #[test]
    fn dns_over_https_is_not_a_leak() {
        let profiles = vec![profile("codex", None)];
        let lsof = "p1\ncCodex (Service)\nf1\nn127.0.0.1:5000->127.0.0.1:8889\n\
                    f2\nn192.168.0.5:5001->172.64.41.3:443\n\
                    f3\nn192.168.0.5:5002->162.159.61.3:443\n";
        let t = summarize(&profiles, &["Codex (Service)".to_string()], &parse_lsof(lsof));
        assert_eq!((t[0].via_bridge, t[0].direct), (1, 0));
        assert!(!is_dns_resolver("172.64.41.3:80"));
        assert!(!is_dns_resolver("104.18.32.47:443"));
    }

    /// Соединения внутри домашней сети (SSH к соседнему Маку) - не утечка.
    #[test]
    fn lan_is_not_a_leak() {
        assert!(is_lan("[fe80::10c2:e72b:1c52:e318%24]:22"));
        assert!(is_lan("192.168.1.20:22"));
        assert!(is_lan("10.0.0.5:443"));
        assert!(is_lan("[fd00::1]:22"));
        assert!(!is_lan("72.56.129.22:8000"));
        assert!(!is_lan("[2a00:1450::1]:443"));
        assert!(!is_lan("100.64.0.1:443"));
    }

    /// Windows: имена образов «Claude.exe», адреса из таблицы TCP - в том
    /// числе IPv6 «[…]:порт».
    #[test]
    fn windows_processes_and_tcp_table() {
        let conns: Vec<(String, String)> = [
            ("Claude.exe", "127.0.0.1:8890"),
            ("Claude.exe", "[::1]:8890"),
            ("chrome.exe", "142.250.1.1:443"),
            ("chrome.exe", "[2a00:1450:4010::64]:443"),
            ("Telegram.exe", "127.0.0.1:8891"),
            ("Telegram.exe", "[2001:b28:f23d:f001::a]:443"),
        ]
        .iter()
        .map(|(n, r)| (n.to_string(), r.to_string()))
        .collect();
        let profiles = vec![
            profile("claude-desktop", None),
            profile("custom-1", Some("C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe")),
            profile("telegram", None),
        ];
        let running = vec!["Claude.exe".to_string(), "chrome.exe".to_string(), "Telegram.exe".to_string()];
        let t = summarize(&profiles, &running, &conns);
        assert_eq!((t[0].running, t[0].via_bridge, t[0].direct), (true, 2, 0));
        assert_eq!((t[1].running, t[1].via_bridge, t[1].direct), (true, 0, 2));
        assert_eq!((t[2].running, t[2].via_bridge, t[2].direct), (true, 1, 1));
    }

    #[test]
    fn telegram_dc_ranges() {
        assert!(is_telegram_dc("149.154.167.51:443"));
        assert!(is_telegram_dc("91.108.56.130:443"));
        assert!(is_telegram_dc("[2001:b28:f23d:f001::a]:443"));
        assert!(!is_telegram_dc("194.221.250.50:443"));
        assert!(!is_telegram_dc("17.57.146.20:5223"));
    }

    #[test]
    fn splits_bridge_and_direct_per_app() {
        let lsof = "p1\ncClaude Helper\nf20\nn127.0.0.1:5000->127.0.0.1:8890\n\
                    f21\nn192.168.1.5:5001->160.79.104.10:443\n\
                    p2\ncTelegram\nf9\nn127.0.0.1:5002->127.0.0.1:8891\n\
                    f10\nn198.18.0.1:5006->194.221.250.50:443\n\
                    p3\ncClaudeBar\nf3\nn10.0.0.2:5003->1.1.1.1:443\n\
                    p4\ncCode Helper (Plugin)\nf4\nn127.0.0.1:5004->127.0.0.1:8889\n\
                    f5\nn127.0.0.1:5005->127.0.0.1:3000\n";
        let profiles = vec![
            profile("claude-desktop", None),
            profile("telegram", None),
            profile("vscode", None),
            profile("custom-1", Some("/Applications/WebStorm.app")),
        ];
        let running: Vec<String> = ["Claude", "Telegram", "Code Helper (Plugin)", "ClaudeBar"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let t = summarize(&profiles, &running, &parse_lsof(lsof));
        // ClaudeBar - другое приложение: префикс без пробела не считается.
        assert_eq!((t[0].running, t[0].via_bridge, t[0].direct), (true, 1, 1));
        assert_eq!((t[1].via_bridge, t[1].direct), (1, 0));
        // Локальный dev-сервер (127.0.0.1:3000) - не «мимо моста».
        assert_eq!((t[2].running, t[2].via_bridge, t[2].direct), (true, 1, 0));
        assert_eq!((t[3].running, t[3].via_bridge, t[3].direct), (false, 0, 0));
        // Чужой локальный прокси отмечается только у Telegram.
        assert_eq!(t[1].other_proxy, None);
        assert_eq!(t[2].other_proxy, None);
    }

    #[test]
    fn windsurf_is_recognized_after_rename_to_devin() {
        // В профиле остался прежний путь, а запущен уже Devin.exe.
        let profiles = vec![
            profile("windsurf", Some(r"C:\Users\u\AppData\Local\Programs\Windsurf\Windsurf.exe")),
            profile("cursor", Some(r"C:\Users\u\AppData\Local\Programs\cursor\Cursor.exe")),
        ];
        let conns = vec![
            ("Devin.exe".to_string(), "127.0.0.1:8889".to_string()),
            ("Cursor.exe".to_string(), "104.18.19.125:443".to_string()),
        ];
        let running = vec!["Devin.exe".to_string(), "Cursor.exe".to_string()];
        let t = summarize(&profiles, &running, &conns);
        assert_eq!((t[0].running, t[0].via_bridge, t[0].direct), (true, 1, 0));
        assert_eq!((t[1].running, t[1].via_bridge, t[1].direct), (true, 0, 1));
    }

    #[test]
    fn devin_cli_is_not_devin_desktop() {
        use std::path::Path;
        // Windows: CLI - devin.exe в %LOCALAPPDATA%\devin\bin, отсеивается по пути.
        assert!(crate::apps::is_devin_cli(Path::new(r"C:\Users\u\AppData\Local\devin\bin\devin.exe")));
        assert!(crate::apps::is_devin_cli(Path::new(r"C:\Users\u\AppData\Local\Devin\BIN\Devin.EXE")));
        assert!(!crate::apps::is_devin_cli(Path::new(r"C:\Users\u\AppData\Local\Programs\Devin\Devin.exe")));
        assert!(!crate::apps::is_devin_cli(Path::new(r"C:\Users\u\AppData\Local\Programs\Windsurf\Devin.exe")));
        // macOS: CLI - «devin», Devin Desktop - «Devin» и его помощники.
        assert!(is_devin_cli_command("devin"));
        for app in ["Devin", "Devin Helper (Renderer)", "Windsurf"] {
            assert!(!is_devin_cli_command(app), "{app}");
        }
    }

    #[test]
    fn telegram_through_another_local_proxy() {
        // Оба аккаунта Telegram ходят через tg-ws-proxy на 127.0.0.1:1442.
        let lsof = "p1\ncTelegram\nf9\nn127.0.0.1:5002->127.0.0.1:1442\n\
                    f10\nn127.0.0.1:5003->127.0.0.1:1442\n";
        let profiles = vec![profile("telegram", None)];
        let t = summarize(&profiles, &["Telegram".to_string()], &parse_lsof(lsof));
        assert_eq!((t[0].running, t[0].via_bridge, t[0].direct), (true, 0, 0));
        assert_eq!(t[0].other_proxy.as_deref(), Some("127.0.0.1:1442"));
    }

    /// WhatsApp из магазина: свой процесс - имя exe из манифеста; сетевой
    /// процесс движка Edge - его внук, соединения идут на строку WhatsApp.
    /// Окна движка других программ (виджеты, Teams) - не его.
    #[test]
    fn store_webview_connections_follow_the_parent_chain() {
        use std::collections::HashMap;
        let mut wa = profile("custom-2", None);
        wa.kind = LaunchKind::Msix;
        wa.builtin = false;
        wa.app_id = Some("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into());
        wa.process_names = vec!["WhatsApp.Root.exe".into()];
        assert_eq!(traffic_names(&wa), ["WhatsApp.Root"]);

        let mut names: HashMap<u32, String> = HashMap::from([
            (10, "WhatsApp.Root.exe".to_string()),
            (11, "msedgewebview2.exe".to_string()), // браузерный процесс движка
            (12, "msedgewebview2.exe".to_string()), // сетевой
            (20, "Widgets.exe".to_string()),
            (21, "msedgewebview2.exe".to_string()),
            (30, "msedgewebview2.exe".to_string()), // без родителя
        ]);
        let parents: HashMap<u32, u32> = HashMap::from([(11, 10), (12, 11), (21, 20), (10, 1), (30, 30)]);
        relabel_webview(&mut names, &parents, &traffic_names(&wa));
        assert_eq!(names[&10], "WhatsApp.Root.exe");
        assert_eq!(names[&11], "WhatsApp.Root (WebView2)");
        assert_eq!(names[&12], "WhatsApp.Root (WebView2)");
        assert_eq!(names[&21], "msedgewebview2.exe", "окно чужой программы");
        assert_eq!(names[&30], "msedgewebview2.exe");

        let conns = vec![
            (names[&12].clone(), "127.0.0.1:8889".to_string()),
            (names[&12].clone(), "127.0.0.1:8889".to_string()),
            (names[&21].clone(), "20.1.2.3:443".to_string()),
        ];
        let running: Vec<String> = names.values().cloned().collect();
        let t = summarize(&[wa], &running, &conns);
        assert_eq!((t[0].running, t[0].via_bridge, t[0].direct), (true, 2, 0));

        // Нет строк из магазина - ничего не меняется.
        let mut same = HashMap::from([(11, "msedgewebview2.exe".to_string())]);
        relabel_webview(&mut same, &HashMap::from([(11, 10)]), &[]);
        assert_eq!(same[&11], "msedgewebview2.exe");
    }

    fn whatsapp() -> AppProfile {
        let mut wa = profile("custom-2", None);
        wa.kind = LaunchKind::Msix;
        wa.builtin = false;
        wa.app_id = Some("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into());
        wa.process_names = vec!["WhatsApp.Root.exe".into()];
        wa
    }

    #[test]
    fn meta_networks() {
        // CDN WhatsApp (media-fra3-1), прямые попытки за фото профилей.
        assert!(is_meta("57.144.249.32:443"));
        assert!(is_meta("157.240.0.60:443"));
        assert!(is_meta("31.13.72.52:443"));
        assert!(is_meta("31.13.24.1:5222"));
        assert!(is_meta("163.70.128.60:443"));
        assert!(is_meta("[2a03:2880:f20c:e3:face:b00c:0:167]:443"));
        assert!(is_meta("[2620:0:1c00::1]:443"));
        assert!(is_meta("[::ffff:157.240.1.1]:443"));
        // 31.13.0.0/16 у Meta не весь; службы Microsoft - не Meta.
        assert!(!is_meta("31.13.1.1:443"));
        assert!(!is_meta("31.13.128.1:443"));
        assert!(!is_meta("52.96.88.2:443"), "substrate.office.com");
        assert!(!is_meta("20.190.160.1:443"), "Azure");
        assert!(!is_meta("[2603:1026::1]:443"));
        assert!(!is_meta("[2a03:2881::1]:443"));
        assert!(!is_meta("not-an-ip:443"));
        assert_eq!(engine_label("WhatsApp.Root.EXE"), "WhatsApp.Root (WebView2)");
        assert_eq!(engine_label("WhatsApp.Root (WebView2)"), "WhatsApp.Root (WebView2)");
        assert_eq!(engine_label("WhatsApp"), "WhatsApp (WebView2)");
    }

    /// WhatsApp: «мимо моста» - только окно чата (движок Edge) напрямую к
    /// Meta. Сам WhatsApp к Meta напрямую - звонки и фото профилей, они в
    /// known_direct. Службы Microsoft - вовсе не в счёт.
    #[test]
    fn whatsapp_counts_only_meta_from_the_engine() {
        use std::collections::HashMap;
        let wa = whatsapp();
        let mut names: HashMap<u32, String> = HashMap::from([
            (10, "WhatsApp.Root.exe".to_string()),
            (11, "msedgewebview2.exe".to_string()),
            (12, "msedgewebview2.exe".to_string()),
        ]);
        relabel_webview(&mut names, &HashMap::from([(11, 10), (12, 11)]), &traffic_names(&wa));
        let conn = |pid: u32, remote: &str| (names[&pid].clone(), remote.to_string());
        let running: Vec<String> = names.values().cloned().collect();

        // Окно чата в мосту, сам WhatsApp за фото профилей - напрямую.
        let conns = vec![
            conn(12, "127.0.0.1:8889"),
            conn(12, "127.0.0.1:8889"),
            conn(10, "57.144.249.32:443"),
            conn(10, "157.240.0.60:443"),
            // Службы Microsoft от обоих - не в счёт.
            conn(10, "52.96.88.2:443"),
            conn(11, "20.190.160.1:443"),
            conn(12, "[2603:1026::1]:443"),
        ];
        let t = summarize(std::slice::from_ref(&wa), &running, &conns);
        assert_eq!((t[0].running, t[0].via_bridge, t[0].direct, t[0].known_direct), (true, 2, 0, 2));

        // Окно чата напрямую к Meta - утечка, и по IPv6 тоже.
        let conns = vec![
            conn(12, "127.0.0.1:8889"),
            conn(12, "157.240.0.60:443"),
            conn(11, "[2a03:2880:f20c:e3:face:b00c:0:167]:443"),
            conn(10, "[2a03:2880:f20c:e3:face:b00c:0:167]:443"),
        ];
        let t = summarize(std::slice::from_ref(&wa), &running, &conns);
        assert_eq!((t[0].via_bridge, t[0].direct, t[0].known_direct), (1, 2, 1));

        // Другие программы считают по-прежнему: прямое к Microsoft - мимо моста.
        let other = profile("custom-1", Some(r"C:\Apps\Other.exe"));
        let t = summarize(&[other], &["Other.exe".to_string()], &[("Other.exe".into(), "52.96.88.2:443".into())]);
        assert_eq!((t[0].direct, t[0].known_direct), (1, 0));
    }
}

#[cfg(test)]
mod ss_tests {
    #[test]
    fn parses_ss_output() {
        let out = "0 0 127.0.0.1:41234 127.0.0.1:8889 users:((\"node\",pid=1234,fd=23))\n\
                   0 0 10.0.0.5:50000 [::ffff:142.250.1.1]:443 users:((\"code\",pid=77,fd=40),(\"code\",pid=78,fd=41),(\"code\",pid=77,fd=42))\n\
                   0 0 [::1]:5000 [::1]:8889\n\
                   0 0 [::1]:5001 [::1]:8890 users:((\"claude\",pid=9,fd=3))\n";
        assert_eq!(
            super::parse_ss(out),
            vec![
                (1234, "127.0.0.1:8889".to_string()),
                (77, "142.250.1.1:443".to_string()),
                (78, "142.250.1.1:443".to_string()),
                (9, "[::1]:8890".to_string()),
            ]
        );
    }
}
