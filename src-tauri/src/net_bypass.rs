//! Проверки прокси мимо VPN - как ходит мост (bridge/src/bypass.rs).
//!
//! Включённый VPN забирает весь трафик, и пинг, «Проверить» и замер до
//! прокси шли бы через сервер VPN: прокси выглядел бы мёртвым, хотя мост
//! (он ходит мимо VPN) через него работает. Здесь тот же поиск физического
//! интерфейса, что у моста, и привязка к нему сокетов и запросов.
//!
//! Строгий VPN мимо себя не пускает - тогда проверка уходит обычным путём,
//! и какое-то время сразу им, без лишнего ожидания.
//!
//! Включён запасной путь к прокси (vpn_fallback.rs) - путь к каждому прокси
//! решает мост, а проверки спрашивают его (/healthz) и идут так же. Выключен -
//! всё как в 1.0: мост не спрашиваем, лишней работы нет.

#[path = "../../bridge/src/bypass_route.rs"]
mod bypass_route;

use std::io;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub use bypass_route::Bypass;

const ROUTE_TTL: Duration = Duration::from_secs(5);
/// Сколько ждём соединение мимо VPN, прежде чем идти обычным путём.
const BYPASS_TRY: Duration = Duration::from_millis(1500);
/// Мимо не пускают - столько ходим сразу обычным путём.
const PREFER_PLAIN_FOR: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
struct Memo {
    route: Option<Bypass>,
    checked: Option<Instant>,
    prefer_plain_until: Option<Instant>,
}

static MEMO: Mutex<Option<Memo>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Memo) -> R) -> R {
    let mut g = MEMO.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Memo::default))
}

#[cfg(test)]
thread_local! {
    /// Тесты не читают настоящую таблицу маршрутов (на машине может быть
    /// настоящий VPN): туннель задаёт сам тест, по умолчанию его нет.
    static TEST_ROUTE: std::cell::RefCell<Option<Bypass>> = const { std::cell::RefCell::new(None) };
}

/// Тесты: туннель в этом потоке.
#[cfg(test)]
pub fn test_set_route(b: Option<Bypass>) {
    TEST_ROUTE.with(|r| *r.borrow_mut() = b);
}

/// Выход мимо VPN сейчас (с кэшем на 5 с). Блокирующий: на Mac - netstat.
pub fn route() -> Option<Bypass> {
    #[cfg(test)]
    {
        TEST_ROUTE.with(|r| r.borrow().clone())
    }
    #[cfg(not(test))]
    route_live()
}

/// То же, но без кэша: таблицу маршрутов смотрим сейчас (VPN только что
/// сменился - одобрить мосту туннель надо по свежему взгляду). Блокирующий.
pub fn route_fresh() -> Option<Bypass> {
    #[cfg(test)]
    {
        route()
    }
    #[cfg(not(test))]
    {
        with(|m| m.checked = None);
        route_live()
    }
}

#[cfg_attr(test, allow(dead_code))]
fn route_live() -> Option<Bypass> {
    if let Some(r) = with(|m| m.checked.is_some_and(|t| t.elapsed() < ROUTE_TTL).then(|| m.route.clone())) {
        return r;
    }
    let route = bypass_route::detect();
    with(|m| {
        if m.route.as_ref().map(|b| &b.tunnel) != route.as_ref().map(|b| &b.tunnel) {
            m.prefer_plain_until = None;
        }
        m.route = route.clone();
        m.checked = Some(Instant::now());
    });
    route
}

/// Адрес в интернете (локальные и свои сети - всегда напрямую). Как в 1.0.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !(v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()),
        IpAddr::V6(_) => false,
    }
}

/// Адрес, до которого прямой путь бывает: не подменный адрес DNS внутри VPN
/// (fake-ip, 198.18.0.0/15) и не общий адрес провайдера (CGNAT, 100.64.0.0/10).
/// Только с запасным путём: выключенный ведёт себя как 1.0.
fn direct_capable(ip: IpAddr) -> bool {
    let IpAddr::V4(v4) = ip else { return false };
    let [a, b, ..] = v4.octets();
    let fake_ip = a == 198 && (b & 0xfe) == 18;
    let cgnat = a == 100 && (b & 0xc0) == 64;
    is_public(ip) && !fake_ip && !cgnat
}

/// Обходить ли VPN для этого адреса: туннель есть, мимо него недавно не
/// отказывали, адрес в интернете (локальные и свои сети - всегда напрямую).
fn usable_for(ip: IpAddr) -> Option<Bypass> {
    if !is_public(ip) {
        return None;
    }
    if with(|m| m.prefer_plain_until.is_some_and(|t| Instant::now() < t)) {
        return None;
    }
    route()
}

// ─── Путь, который выбрал мост (запасной путь включён) ───────────

/// Сколько помнить ответ моста о путях к прокси.
const PATHS_TTL: Duration = Duration::from_secs(3);

/// Прокси моста и идёт ли он к нему через VPN.
#[derive(Debug, Clone, PartialEq)]
struct BridgePath {
    host: String,
    port: u16,
    /// Отпечаток прокси с тем же номером в настройках (bridge_rules::proxy_ident):
    /// у одного адреса с разными логинами пути бывают разные.
    ident: Option<String>,
    /// Адреса, если прокси задан именем (только у тех, что через VPN).
    ips: Vec<IpAddr>,
    via_vpn: bool,
}

/// None - запасной путь выключен, мост его не умеет или VPN для него не
/// годится (нет туннеля, который одобрила программа): мост идёт как в 1.0.
type Paths = Option<Vec<BridgePath>>;
static PATHS: Mutex<Option<(Instant, Paths)>> = Mutex::new(None);

/// Настройка сменилась - спросить мост заново.
pub fn forget_bridge_paths() {
    *PATHS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Пути из /healthz моста. `idents` - отпечатки прокси из настроек по
/// номерам моста. Мост держит запасной путь выключенным (или он старый),
/// или одобренного туннеля нет (`usable`), - None: соединения у моста идут
/// как в 1.0, решение «через VPN» он сейчас не применяет.
fn parse_paths(health: &serde_json::Value, idents: &[String]) -> Paths {
    let info = &health["vpn_route"];
    if info["enabled"] != true || info["usable"] != true {
        return None;
    }
    let ups = health["upstreams"].as_array()?;
    Some(
        ups.iter()
            .enumerate()
            .filter_map(|(i, u)| {
                // Мост отдаёт адрес без логина: «http://host:port».
                let rest = u["url"].as_str()?.split_once("://")?.1;
                let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h).trim_end_matches('/');
                let (host, port) = rest.rsplit_once(':')?;
                Some(BridgePath {
                    host: host.trim_matches(['[', ']']).to_lowercase(),
                    port: port.parse().ok()?,
                    ident: idents.get(i).cloned(),
                    ips: Vec::new(),
                    via_vpn: u["route"]["path"] == "vpn",
                })
            })
            .collect(),
    )
}

/// Пути моста (с кэшем). Блокирующий: /healthz и DNS - только вне async-потока.
/// Запасной путь выключен - мост не спрашиваем, как в 1.0.
fn bridge_paths() -> Paths {
    if !crate::vpn_fallback::enabled() {
        return None;
    }
    let cached = || {
        let c = PATHS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        c.filter(|(t, _)| t.elapsed() < PATHS_TTL).map(|(_, p)| p)
    };
    if let Some(p) = cached() {
        return p;
    }
    // Мост спрашивает один вызов за раз: пинг пула проверяет прокси разом,
    // и каждый иначе спросил бы мост сам.
    static FETCH: Mutex<()> = Mutex::new(());
    let _one = FETCH.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = cached() {
        return p;
    }
    let idents: Vec<String> = crate::settings::bridge_upstreams(&crate::settings::load())
        .iter()
        .map(|u| crate::bridge_rules::proxy_ident(u))
        .collect();
    let mut paths = crate::monitor::fetch_healthz_port(crate::shim::LISTEN_PORT, Duration::from_millis(300))
        .as_ref()
        .and_then(|h| parse_paths(h, &idents));
    // Прокси именем: пинг знает только адрес. Нужно лишь для тех, что через VPN.
    for p in paths.iter_mut().flatten().filter(|p| p.via_vpn && p.host.parse::<IpAddr>().is_err()) {
        use std::net::ToSocketAddrs;
        p.ips = (p.host.as_str(), p.port).to_socket_addrs().map(|a| a.map(|a| a.ip()).collect()).unwrap_or_default();
    }
    *PATHS.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), paths.clone()));
    paths
}

/// Какой путь к прокси.
#[derive(Debug, PartialEq)]
enum Choice {
    /// Запасного пути нет - решаем сами, как в 1.0.
    Own,
    /// Мост идёт напрямую (мимо VPN): прошлые отказы не в счёт.
    Direct,
    /// Мост идёт через VPN.
    Vpn,
}

/// Путь к прокси `host:port`. `ident` - отпечаток прокси (bridge_rules::proxy_ident):
/// у моста бывают два прокси на одном адресе с разными логинами и разными
/// путями, тогда решает тот, что с тем же отпечатком (тот же номер в списке).
/// Отпечаток не дан или такого прокси у моста нет - как у любого на этом адресе.
fn choose(paths: &Paths, host: &str, port: Option<u16>, ident: Option<&str>) -> Choice {
    let Some(list) = paths else { return Choice::Own };
    let host = host.trim_matches(['[', ']']).to_lowercase();
    let ip = host.parse::<IpAddr>().ok();
    let same: Vec<&BridgePath> = list
        .iter()
        .filter(|p| port.is_none_or(|n| n == p.port) && (p.host == host || ip.is_some_and(|ip| p.ips.contains(&ip))))
        .collect();
    let mine: Vec<&&BridgePath> = same.iter().filter(|p| ident.is_some() && p.ident.as_deref() == ident).collect();
    let via = if mine.is_empty() { same.iter().any(|p| p.via_vpn) } else { mine.iter().any(|p| p.via_vpn) };
    if via {
        Choice::Vpn
    } else {
        Choice::Direct
    }
}

/// Идти ли к этому прокси мимо VPN: с запасным путём - как мост, иначе как в 1.0.
fn bypass_for(ip: IpAddr, host: &str, port: Option<u16>, ident: Option<&str>) -> Option<Bypass> {
    if !is_public(ip) {
        return None;
    }
    match choose(&bridge_paths(), host, port, ident) {
        Choice::Vpn => None,
        Choice::Direct => direct_capable(ip).then(route).flatten(),
        Choice::Own => usable_for(ip),
    }
}

/// Как идти к прокси: решено заранее, вне async-потока (на Mac route() -
/// netstat, с запасным путём - ещё /healthz моста и DNS).
#[derive(Debug, Clone, Default)]
pub struct PathPlan {
    bypass: Option<Bypass>,
    /// Путь выбрал мост (запасной путь включён и мост его держит).
    pub decides: bool,
    /// Мост идёт к этому прокси через VPN: проверка идёт так же.
    pub via_vpn: bool,
}

/// План для прокси `host` (`port` - если известен, `ident` - отпечаток
/// прокси, если проверяем прокси из списка). Блокирующий.
pub fn plan_now(host: &str, port: Option<u16>, ident: Option<&str>) -> PathPlan {
    let ip = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => ip,
        // Имя: локальным не бывает, проверяем только туннель.
        Err(_) if host.eq_ignore_ascii_case("localhost") => return PathPlan::default(),
        Err(_) => IpAddr::V4(std::net::Ipv4Addr::new(1, 1, 1, 1)),
    };
    if !is_public(ip) {
        return PathPlan::default();
    }
    match choose(&bridge_paths(), host, port, ident) {
        Choice::Own => PathPlan { bypass: usable_for(ip), decides: false, via_vpn: false },
        Choice::Vpn => PathPlan { bypass: None, decides: true, via_vpn: true },
        Choice::Direct => PathPlan { bypass: direct_capable(ip).then(route).flatten(), decides: true, via_vpn: false },
    }
}

/// То же из async-кода: блокирующее - в spawn_blocking.
pub async fn plan(host: &str, port: Option<u16>, ident: Option<String>) -> PathPlan {
    let host = host.to_string();
    tokio::task::spawn_blocking(move || plan_now(&host, port, ident.as_deref())).await.unwrap_or_default()
}

/// Сколько ещё секунд проверки идут обычным путём (мимо VPN не пустил,
/// прежний обход 1.0). None - не так.
pub fn prefer_plain_left() -> Option<u64> {
    with(|m| m.prefer_plain_until.and_then(|t| t.checked_duration_since(Instant::now())).map(|d| d.as_secs()))
}

/// Мимо VPN не вышло, а обычным путём - да: какое-то время не пробуем.
pub fn note_blocked() {
    with(|m| m.prefer_plain_until = Some(Instant::now() + PREFER_PLAIN_FOR));
}

/// TCP-коннект с таймаутом: мимо VPN, если он есть, иначе (или если мимо
/// не пускают) - обычным путём.
pub fn connect_timeout(addr: &SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
    connect_timeout_for(addr, None, timeout)
}

/// То же для прокси из списка: `ident` - его отпечаток (bridge_rules::proxy_ident),
/// чтобы путь взять у того самого прокси моста.
pub fn connect_timeout_for(addr: &SocketAddr, ident: Option<&str>, timeout: Duration) -> io::Result<TcpStream> {
    if let Some(r) = bypass_for(addr.ip(), &addr.ip().to_string(), Some(addr.port()), ident) {
        if let Ok(s) = bound_connect(addr, r.index, timeout.min(BYPASS_TRY)) {
            return Ok(s);
        }
        let plain = TcpStream::connect_timeout(addr, timeout);
        if plain.is_ok() {
            note_blocked();
        }
        return plain;
    }
    TcpStream::connect_timeout(addr, timeout)
}

fn bound_connect(addr: &SocketAddr, index: u32, timeout: Duration) -> io::Result<TcpStream> {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    bind_to_interface(&sock, index)?;
    sock.connect_timeout(&(*addr).into(), timeout)?;
    Ok(sock.into())
}

/// Запросы через прокси по плану (`plan`): мимо VPN, если так идёт мост или
/// (без запасного пути) если VPN есть. Возвращает, привязан ли клиент (чтобы
/// при отказе повторить обычным путём).
pub fn apply(b: reqwest::ClientBuilder, plan: &PathPlan) -> (reqwest::ClientBuilder, bool) {
    match &plan.bypass {
        Some(r) => bind_client(b, r),
        None => (b, false),
    }
}

#[cfg(target_os = "macos")]
fn bind_client(b: reqwest::ClientBuilder, r: &Bypass) -> (reqwest::ClientBuilder, bool) {
    (b.interface(&r.iface), true)
}

/// На Windows у reqwest нет привязки к интерфейсу - привязываем к адресу:
/// система отправит такое соединение через интерфейс, которому он принадлежит.
#[cfg(target_os = "windows")]
fn bind_client(b: reqwest::ClientBuilder, r: &Bypass) -> (reqwest::ClientBuilder, bool) {
    match source_ip(r.index) {
        Some(ip) => (b.local_address(ip), true),
        None => (b, false),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn bind_client(b: reqwest::ClientBuilder, _: &Bypass) -> (reqwest::ClientBuilder, bool) {
    (b, false)
}

/// Свой IPv4 интерфейса: UDP-«соединение» через него ничего не отправляет,
/// но система выбирает адрес отправителя.
#[cfg(target_os = "windows")]
fn source_ip(index: u32) -> Option<IpAddr> {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    bind_to_interface(&sock, index).ok()?;
    let to: SocketAddr = "1.1.1.1:53".parse().ok()?;
    sock.connect(&to.into()).ok()?;
    let ip = sock.local_addr().ok()?.as_socket()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

#[cfg(target_os = "macos")]
fn bind_to_interface(sock: &socket2::Socket, index: u32) -> io::Result<()> {
    sock.bind_device_by_index_v4(std::num::NonZeroU32::new(index))
}

#[cfg(target_os = "windows")]
fn bind_to_interface(sock: &socket2::Socket, index: u32) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IP, IP_UNICAST_IF};
    // IP_UNICAST_IF для IPv4 ждёт номер интерфейса в сетевом порядке байт.
    let v: u32 = index.to_be();
    // SAFETY: живой сокет, указатель на u32 и его размер.
    let rc = unsafe {
        setsockopt(
            sock.as_raw_socket() as usize,
            IPPROTO_IP,
            IP_UNICAST_IF,
            &v as *const u32 as *const u8,
            std::mem::size_of::<u32>() as i32,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn bind_to_interface(_: &socket2::Socket, _: u32) -> io::Result<()> {
    Err(io::Error::other("обход VPN не поддерживается"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses_never_bypass() {
        for ip in ["127.0.0.1", "192.168.1.10", "10.0.0.5", "169.254.1.1", "::1"] {
            assert!(usable_for(ip.parse().unwrap()).is_none(), "{ip}");
        }
    }

    #[test]
    fn follows_the_path_the_bridge_chose() {
        let h = serde_json::json!({
            "vpn_route": { "enabled": true, "tunnel": "wg0", "usable": true },
            "upstreams": [
                { "url": "http://5.6.7.8:8080", "route": { "path": "vpn" } },
                { "url": "https://proxy.test:443", "route": { "path": "vpn" } },
                { "url": "http://5.6.7.9:8080", "route": { "path": "direct" } },
            ],
        });
        let mut p = parse_paths(&h, &[]);
        p.as_mut().unwrap()[1].ips = vec!["9.9.9.9".parse().unwrap()];
        assert_eq!(choose(&p, "5.6.7.8", Some(8080), None), Choice::Vpn);
        assert_eq!(choose(&p, "5.6.7.8", Some(9000), None), Choice::Direct, "другой прокси на том же сервере");
        assert_eq!(choose(&p, "Proxy.Test", Some(443), None), Choice::Vpn);
        assert_eq!(choose(&p, "9.9.9.9", Some(443), None), Choice::Vpn, "пинг знает только адрес");
        assert_eq!(choose(&p, "5.6.7.9", Some(8080), None), Choice::Direct);
        // Выключено или мост старый - как в 1.0.
        for off in [serde_json::json!({}), serde_json::json!({ "vpn_route": { "enabled": false } }), serde_json::json!({ "vpn_route": null })] {
            assert_eq!(choose(&parse_paths(&off, &[]), "5.6.7.8", Some(8080), None), Choice::Own);
        }
        // Туннель не одобрен (рабочий VPN, программа ещё не одобрила) или его
        // нет: мост идёт как в 1.0, решение «через VPN» сейчас не в деле.
        for usable in [serde_json::json!(false), serde_json::Value::Null] {
            let mut h = h.clone();
            h["vpn_route"]["usable"] = usable;
            assert_eq!(choose(&parse_paths(&h, &[]), "5.6.7.8", Some(8080), None), Choice::Own);
        }
    }

    /// Один адрес и порт с разными логинами - разные прокси моста, пути у
    /// них свои: проверка идёт путём того прокси, чей отпечаток.
    #[test]
    fn same_address_with_another_login_has_its_own_path() {
        let a = "http://userA:p@gw.example:8000";
        let b = "http://userB:p@gw.example:8000";
        let idents = [crate::bridge_rules::proxy_ident(a), crate::bridge_rules::proxy_ident(b)];
        for (first, second) in [("vpn", "direct"), ("direct", "vpn")] {
            let h = serde_json::json!({
                "vpn_route": { "enabled": true, "tunnel": "wg0", "usable": true },
                "upstreams": [
                    { "url": "http://gw.example:8000", "route": { "path": first } },
                    { "url": "http://gw.example:8000", "route": { "path": second } },
                ],
            });
            let p = parse_paths(&h, &idents);
            let want = |path: &str| if path == "vpn" { Choice::Vpn } else { Choice::Direct };
            assert_eq!(choose(&p, "gw.example", Some(8000), Some(&idents[0])), want(first), "№1 {first}");
            assert_eq!(choose(&p, "gw.example", Some(8000), Some(&idents[1])), want(second), "№2 {second}");
            // Отпечаток не дан или прокси не из списка - как раньше: хоть один через VPN.
            assert_eq!(choose(&p, "gw.example", Some(8000), None), Choice::Vpn);
            let other = crate::bridge_rules::proxy_ident("http://userC:p@gw.example:8000");
            assert_eq!(choose(&p, "gw.example", Some(8000), Some(&other)), Choice::Vpn);
        }
    }

    fn fake_tunnel() -> Bypass {
        Bypass {
            index: 7,
            iface: "Wi-Fi".into(),
            tunnel: "wg0".into(),
            tunnel_index: 20,
            gateway: "192.168.1.1".into(),
            gateway_id: String::new(),
            tunnels: 1,
        }
    }

    /// Мост идёт к прокси через VPN - проверка тоже (не привязываемся мимо);
    /// мост идёт напрямую - мимо VPN, но подменный адрес fake-ip - нет.
    #[test]
    fn plan_follows_the_bridge_and_fake_tunnel() {
        crate::vpn_fallback::test_set_enabled(false);
        test_set_route(Some(fake_tunnel()));
        let p = plan_now("5.6.7.8", Some(8080), None);
        assert!(p.bypass.is_some() && !p.decides, "выключено - как 1.0: мимо VPN");
        let paths: Paths = Some(vec![
            BridgePath { host: "5.6.7.8".into(), port: 8080, ident: None, ips: vec![], via_vpn: true },
            BridgePath { host: "198.18.0.9".into(), port: 1080, ident: None, ips: vec![], via_vpn: false },
        ]);
        assert_eq!(choose(&paths, "5.6.7.8", Some(8080), None), Choice::Vpn);
        assert_eq!(choose(&paths, "198.18.0.9", Some(1080), None), Choice::Direct);
        assert!(!direct_capable("198.18.0.9".parse().unwrap()));
        test_set_route(None);
        assert!(plan_now("5.6.7.8", Some(8080), None).bypass.is_none(), "туннеля нет");
    }

    /// Подменные адреса DNS внутри VPN и общий адрес провайдера - не прямой путь.
    #[test]
    fn fake_ip_and_cgnat_are_not_direct() {
        for ip in ["198.18.0.5", "198.19.255.1", "100.64.0.1", "100.127.255.254", "10.0.0.1", "127.0.0.1"] {
            assert!(!direct_capable(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["198.20.0.1", "100.128.0.1", "5.6.7.8", "100.63.255.255"] {
            assert!(direct_capable(ip.parse().unwrap()), "{ip}");
        }
        // Без запасного пути - как в 1.0: такие адреса считаются интернетом.
        assert!(is_public("198.18.0.5".parse().unwrap()) && is_public("100.64.0.1".parse().unwrap()));
    }

    /// Выключенный запасной путь мост не спрашивает: план как в 1.0.
    #[test]
    fn disabled_fallback_never_asks_the_bridge() {
        crate::vpn_fallback::test_set_enabled(false);
        forget_bridge_paths();
        assert_eq!(bridge_paths(), None);
        assert!(PATHS.lock().unwrap().is_none(), "ответ моста не запрашивался");
        let p = plan_now("127.0.0.1", Some(8080), None);
        assert!(!p.decides && !p.via_vpn && p.bypass.is_none());
    }

    /// Живая проверка на этой машине: cargo test --lib live_net_bypass -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_net_bypass() {
        println!("маршрут: {:?}", route_live().map(|b| b.iface));
        let phys = bypass_route::live_physical().expect("нет физического выхода");
        let addr: SocketAddr = "1.1.1.1:443".parse().unwrap();
        let s = bound_connect(&addr, phys.0, Duration::from_secs(3)).expect("привязанный коннект");
        println!("через {} - {:?}", phys.1, s.local_addr());
        #[cfg(target_os = "windows")]
        println!("адрес интерфейса: {:?}", source_ip(phys.0));
    }
}
