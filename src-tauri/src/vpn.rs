//! VPN рядом с мостом: включён ли туннель, который забирает весь трафик.
//!
//! Первый совет в FAQ - «выключите VPN»: мост ходит к прокси через него, и
//! прокси «не отвечает» или тормозит. Здесь только распознавание, без обхода.
//!
//! Правило без ложных тревог: VPN - это поднятый адаптер-туннель, через
//! который идёт маршрут по умолчанию (0.0.0.0/0 или пара 0/1 + 128/1, как у
//! WireGuard). Туннель без такого маршрута (корпоративный split-tunnel) не
//! мешает и не считается. Виртуальные карты Hyper-V, WSL, VirtualBox, VMware,
//! Docker и системные туннели Windows (Teredo, IP-HTTPS) - не VPN.
//!
//! Имя VPN - программа, которую человек знает (Happ, v2rayN), а не её ядро
//! (sing-box, Xray) и не служба, которая запущена всегда (WireGuard,
//! OpenVPN). Запасной путь к прокси (vpn_fallback.rs) по этим данным узнаёт
//! Happ и рабочие VPN, через которые к своему прокси ходить нельзя.
//!
//! Отдельно - SOTA VPN: его служба временами стирает чужие HTTP(S)_PROXY,
//! и терминал с Claude Code молча идут мимо моста.

use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct VpnStatus {
    /// Включён туннель с маршрутом по умолчанию.
    pub active: bool,
    /// Как называется VPN («WireGuard»); None - не узнали. Только у
    /// включённого туннеля.
    pub name: Option<String>,
    /// Запущен SOTA VPN (служба sota-daemon).
    pub sota: bool,
    /// Туннель - рабочий VPN (Cisco, FortiClient, GlobalProtect, встроенный
    /// VPN Windows и подобные): запасной путь к своему прокси через него не идёт.
    pub work: bool,
    /// Туннеля нет, а VPN-программа с режимом TUN работает как системный
    /// прокси (системный прокси ведёт в её порт на этом компьютере).
    pub need_tun: bool,
    /// Какая программа (при need_tun).
    pub need_tun_app: Option<String>,
}

/// Чем программа приходится человеку: по этому выбирается имя.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tier {
    /// Программа, которую человек запускает и знает по имени.
    App,
    /// Рабочий VPN: через него к своему прокси не ходим.
    Work,
    /// Ядро внутри программы (sing-box, Xray): имя человеку ничего не говорит.
    Engine,
    /// Служба, которая запущена всегда, даже если VPN выключен.
    Service,
}

struct Brand {
    /// Подстрока в имени адаптера или его описании (нижний регистр); у
    /// процесса - начало имени файла без .exe.
    key: &'static str,
    name: &'static str,
    tier: Tier,
}

const fn b(key: &'static str, name: &'static str, tier: Tier) -> Brand {
    Brand { key, name, tier }
}

/// Известные VPN-программы. Порядок важен: точные ключи раньше общих
/// («v2raytun» раньше «v2ray», «flclash» раньше «clash», «foxray» раньше
/// «xray»), программы раньше ядер и служб.
const BRANDS: &[Brand] = &[
    b("happ", "Happ", Tier::App),
    b("hiddify", "Hiddify", Tier::App),
    b("throne", "Throne", Tier::App),
    b("nekoray", "NekoRay", Tier::App),
    b("nekobox", "NekoBox", Tier::App),
    b("v2raytun", "v2RayTun", Tier::App),
    b("v2rayu", "V2rayU", Tier::App),
    b("v2rayx", "V2RayX", Tier::App),
    b("v2raya", "v2rayA", Tier::App),
    b("v2rayn", "v2rayN", Tier::App),
    b("clash-verge", "Clash Verge", Tier::App),
    b("clash verge", "Clash Verge", Tier::App),
    b("verge-mihomo", "Clash Verge", Tier::App),
    b("flclash", "FlClash", Tier::App),
    b("karing", "Karing", Tier::App),
    b("amnezia", "AmneziaVPN", Tier::App),
    b("outline", "Outline", Tier::App),
    b("foxray", "FoXray", Tier::App),
    b("v2box", "V2Box", Tier::App),
    b("streisand", "Streisand", Tier::App),
    b("shadowrocket", "Shadowrocket", Tier::App),
    b("nordlynx", "NordVPN", Tier::App),
    b("nordvpn", "NordVPN", Tier::App),
    b("protonvpn", "Proton VPN", Tier::App),
    b("proton vpn", "Proton VPN", Tier::App),
    b("expressvpn", "ExpressVPN", Tier::App),
    b("surfshark", "Surfshark", Tier::App),
    b("windscribe", "Windscribe", Tier::App),
    b("mullvad", "Mullvad", Tier::App),
    b("kaspersky", "Kaspersky VPN", Tier::App),
    b("psiphon", "Psiphon", Tier::App),
    b("tunnelbear", "TunnelBear", Tier::App),
    b("hotspot shield", "Hotspot Shield", Tier::App),
    b("cloudflare warp", "Cloudflare WARP", Tier::App),
    b("cloudflarewarp", "Cloudflare WARP", Tier::App),
    // Рабочие VPN.
    b("anyconnect", "Cisco AnyConnect", Tier::Work),
    b("cisco secure client", "Cisco Secure Client", Tier::Work),
    b("csc_ui", "Cisco Secure Client", Tier::Work),
    b("forticlient", "FortiClient", Tier::Work),
    b("fortinet", "FortiClient", Tier::Work),
    b("fortitray", "FortiClient", Tier::Work),
    b("globalprotect", "GlobalProtect", Tier::Work),
    b("pangp", "GlobalProtect", Tier::Work),
    b("zscaler", "Zscaler", Tier::Work),
    b("zsatray", "Zscaler", Tier::Work),
    b("pulse secure", "Pulse Secure", Tier::Work),
    b("pulsesecure", "Pulse Secure", Tier::Work),
    b("ivanti", "Ivanti Secure Access", Tier::Work),
    b("juniper networks virtual", "Pulse Secure", Tier::Work),
    b("check point", "Check Point", Tier::Work),
    b("checkpoint", "Check Point", Tier::Work),
    b("vipnet", "ViPNet", Tier::Work),
    b("континент", "Континент", Tier::Work),
    b("continent", "Континент", Tier::Work),
    // Ядра.
    b("sing-box", "sing-box", Tier::Engine),
    b("singbox", "sing-box", Tier::Engine),
    b("xray", "Xray", Tier::Engine),
    b("mihomo", "Clash", Tier::Engine),
    b("clash", "Clash", Tier::Engine),
    b("tun2proxy", "tun2proxy", Tier::Engine),
    b("tun2socks", "tun2socks", Tier::Engine),
    b("v2ray", "V2Ray", Tier::Engine),
    // Службы, запущенные всегда.
    b("wireguard", "WireGuard", Tier::Service),
    b("openvpn", "OpenVPN", Tier::Service),
    b("warp-svc", "Cloudflare WARP", Tier::Service),
    b("sota", "SOTA VPN", Tier::Service),
    // Драйвер TAP ставят и другие программы (Outline) - их имя выше.
    b("tap-windows", "OpenVPN", Tier::Service),
];

/// Программы, у которых есть и режим TUN, и режим системного прокси. В
/// режиме прокси туннеля нет, и программа к прокси через них не пройдёт.
const TUN_SWITCH: &[&str] =
    &["Happ", "v2rayN", "Throne", "NekoRay", "NekoBox", "Hiddify", "Clash Verge", "FlClash", "Karing"];

/// Встроенный VPN Windows (IKEv2, L2TP, PPTP, SSTP) - почти всегда рабочий
/// (Always On VPN компании). PPPoE домашнего провайдера сюда не входит.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
const WORK_ADAPTERS: &[&str] = &["wan miniport (ikev2)", "wan miniport (l2tp)", "wan miniport (pptp)", "wan miniport (sstp)"];

/// Подстроки адаптеров, которые точно не VPN: виртуальные машины, WSL,
/// системные туннели Windows и наш собственный мост.
/// Разбор адаптеров нужен только на Windows (на Mac - таблица маршрутов).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
const NOT_VPN: &[&str] = &[
    "hyper-v",
    "vethernet",
    "wsl",
    "virtualbox",
    "vmware",
    "docker",
    "loopback",
    "bluetooth",
    "wi-fi direct",
    "teredo",
    "isatap",
    "6to4",
    "ip-https",
    "npcap",
    "kernel debug",
    "clod",
];

/// Подстроки, по которым адаптер похож на туннель, даже без известного имени.
// Встроенный VPN Windows: «WAN Miniport (IKEv2/L2TP/PPTP/SSTP)». PPPoE -
// это домашний интернет у многих провайдеров, его не трогаем.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
const TUNNEL_HINTS: &[&str] = &["vpn", "tunnel", "wintun", "tap-", "tun", "ikev2", "l2tp", "pptp", "sstp"];

/// Типы интерфейсов Windows (IANA ifType), которые бывают у VPN. PPP (23) не
/// берём: так выглядит и PPPoE домашнего провайдера.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
const IF_TYPE_PROP_VIRTUAL: u32 = 53;
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
const IF_TYPE_TUNNEL: u32 = 131;

/// Марка по тексту (имя адаптера, описание, id приложения, имя службы):
/// подстрока. Нужна и отчёту поддержки: на сервер уходит только марка.
pub(crate) fn brand_of(text: &str) -> Option<&'static str> {
    brand_in(text).map(|b| b.name)
}

fn brand_in(text: &str) -> Option<&'static Brand> {
    let t = text.to_lowercase();
    BRANDS.iter().find(|b| t.contains(b.key))
}

fn tier_of(name: &str) -> Option<Tier> {
    BRANDS.iter().find(|b| b.name == name).map(|b| b.tier)
}

/// Имя процесса - этой марки: начало имени файла (без .exe), а не любая
/// подстрока («outline» не должен узнаваться в «nooutline»).
fn process_is(stem: &str, key: &str) -> bool {
    !key.contains(' ') && stem.starts_with(key)
}

fn stems(names: &[String]) -> Vec<String> {
    names.iter().map(|n| n.trim().to_lowercase().trim_end_matches(".exe").to_string()).collect()
}

/// Первая марка (по порядку BRANDS), у которой есть запущенный процесс:
/// результат не зависит от порядка процессов в снимке.
fn brand_running(names: &[String], keep: impl Fn(&Brand) -> bool) -> Option<&'static Brand> {
    let stems = stems(names);
    BRANDS.iter().filter(|b| keep(b)).find(|b| stems.iter().any(|s| process_is(s, b.key)))
}

/// Сетевой адаптер - то, что нужно для решения «VPN или нет».
#[derive(Debug, Clone, Default)]
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub struct Adapter {
    pub name: String,
    pub description: String,
    pub if_type: u32,
    pub up: bool,
    /// Через адаптер идёт маршрут по умолчанию (/0 или /1).
    pub default_route: bool,
    /// Подключение встроенного VPN Windows (RAS, тип устройства «vpn»). Имя
    /// и описание у такого адаптера - имя подключения, которое задал
    /// человек: по ним его не узнать, а PPPoE провайдера выглядит так же.
    pub ras_vpn: bool,
}

/// Найденный туннель: марка (по адаптеру или службе) и рабочий ли он.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tunnel {
    pub brand: Option<String>,
    pub work: bool,
}

/// Найти включённый VPN среди адаптеров. Some(имя или пусто) - есть.
#[cfg(test)]
pub fn classify(adapters: &[Adapter]) -> Option<Option<String>> {
    classify_tunnel(adapters, || None).map(|t| t.brand)
}

/// То же, с рабочим VPN. Туннелей несколько (два VPN сразу) - берём тот, что
/// мост выбрал по таблице маршрутов (`prefer` - имя адаптера; спрашивается,
/// только когда туннелей правда несколько), иначе первый.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn classify_tunnel(adapters: &[Adapter], prefer: impl FnOnce() -> Option<String>) -> Option<Tunnel> {
    let found: Vec<(&Adapter, Tunnel)> = adapters
        .iter()
        .filter_map(|a| {
            if !a.up || !a.default_route {
                return None;
            }
            let text = format!("{} {}", a.name, a.description).to_lowercase();
            if NOT_VPN.iter().any(|k| text.contains(k)) {
                return None;
            }
            let brand = brand_in(&text);
            let tunnel_type = matches!(a.if_type, IF_TYPE_PROP_VIRTUAL | IF_TYPE_TUNNEL) || a.ras_vpn;
            let looks_tunnel = TUNNEL_HINTS.iter().any(|k| text.contains(k));
            let work = brand.is_some_and(|b| b.tier == Tier::Work)
                || a.ras_vpn
                || WORK_ADAPTERS.iter().any(|k| text.contains(k));
            // Драйвер TAP ставят разные программы (Outline, OpenVPN): по нему
            // имя не решаем, его скажет запущенная программа.
            let named = brand.filter(|b| b.key != "tap-windows").map(|b| b.name.to_string());
            (brand.is_some() || tunnel_type || looks_tunnel).then(|| (a, Tunnel { brand: named, work }))
        })
        .collect();
    let preferred = if found.len() > 1 { prefer().and_then(|p| found.iter().position(|(a, _)| a.name == p)) } else { None };
    found.into_iter().nth(preferred.unwrap_or(0)).map(|(_, t)| t)
}

/// Имя VPN по запущенным процессам (когда адаптер безымянный, например
/// Wintun) и запущен ли SOTA VPN. Рабочие VPN по процессу не называем: их
/// агенты (FortiTray, ZSATray) запущены всегда, подключены или нет, и
/// назвали бы чужой туннель рабочим.
fn from_processes(names: &[String]) -> (Option<String>, bool) {
    let sota = stems(names).iter().any(|n| n.starts_with("sota"));
    let brand = brand_running(names, |b| b.tier != Tier::Work).map(|b| b.name.to_string());
    (brand, sota)
}

/// Как назвать включённый VPN: марка адаптера честнее процесса (процесс может
/// быть запущен, но не подключён). Но адаптер без имени, с именем ядра (у
/// v2rayN адаптер «singbox_tun») или общего драйвера (WireGuard, OpenVPN -
/// их ставят и программы: Happ с профилем WireGuard) уступает программе,
/// которую человек знает. `process` - первая запущенная марка по порядку
/// BRANDS (программы раньше ядер и служб).
fn pick_name(adapter: Option<String>, process: Option<String>) -> Option<String> {
    match adapter {
        None => process,
        Some(a) if shared_driver(&a) => process.filter(|p| tier_of(p) == Some(Tier::App)).or(Some(a)),
        Some(a) => Some(a),
    }
}

/// Имя адаптера - ядро или драйвер, который ставят разные программы.
fn shared_driver(name: &str) -> bool {
    tier_of(name) == Some(Tier::Engine) || matches!(name, "WireGuard" | "OpenVPN")
}

/// Запущенная программа, у которой есть режим TUN.
fn tun_app(names: &[String]) -> Option<&'static str> {
    brand_running(names, |b| b.tier == Tier::App && TUN_SWITCH.contains(&b.name)).map(|b| b.name)
}

/// Имена запущенных процессов - из общего снимка (его же берут трафик
/// программ и Telegram): статус VPN спрашивают оба окна и каждый refresh.
fn process_names() -> Vec<String> {
    crate::apps::running_processes()
        .iter()
        .map(|p| p.name.trim_end_matches(".exe").to_string())
        .collect()
}

/// Ссылка, которая добавляет в Happ правило маршрутизации «к этим прокси -
/// напрямую» и включает его. Happ заменяет им текущие правила (их видно и
/// можно вернуть в его настройках). Адреса - IP в DirectIp, имена - в DirectSites.
pub fn happ_routing_link(hosts: &[String]) -> String {
    use base64::Engine;
    let (ips, names): (Vec<&String>, Vec<&String>) =
        hosts.iter().filter(|h| !h.trim().is_empty()).partition(|h| h.parse::<std::net::IpAddr>().is_ok());
    let profile = serde_json::json!({
        "Name": "Clod Helper",
        "GlobalProxy": "true",
        "DirectSites": names,
        "DirectIp": ips,
        "ProxySites": [],
        "ProxyIp": [],
        "BlockSites": [],
        "BlockIp": [],
        "DomainStrategy": "IPIfNonMatch",
        "FakeDNS": "false",
    });
    let b64 = base64::engine::general_purpose::STANDARD.encode(profile.to_string());
    format!("happ://routing/onadd/{b64}")
}

/// Проверить сейчас (блокирующий вызов: на Mac запускает netstat).
pub fn status() -> VpnStatus {
    let procs = process_names();
    let (proc_brand, sota) = from_processes(&procs);
    match backend::tunnel() {
        Some(t) => {
            // Рабочий - только по самому туннелю (адаптер, служба VPN), не по процессу.
            let name = pick_name(t.brand, proc_brand);
            VpnStatus { active: true, name, sota, work: t.work, need_tun: false, need_tun_app: None }
        }
        None => {
            let app = need_tun(&procs);
            VpnStatus { active: false, name: None, sota, work: false, need_tun: app.is_some(), need_tun_app: app }
        }
    }
}

/// Нужен ли режим TUN: туннеля нет, работает программа с режимом TUN, и
/// системный прокси ведёт в программу на этом компьютере (VPN включён как
/// системный прокси). Просто запущенная, но не подключённая программа - не
/// повод. Только с включённым запасным путём (выключен - статус VPN как в
/// 1.0, без лишних проверок) и где он есть.
fn need_tun(procs: &[String]) -> Option<String> {
    if !crate::vpn_fallback::enabled() {
        return None;
    }
    let app = tun_app(procs)?;
    // Программа из App Store на Mac работает только туннелем (Network
    // Extension), переключателя TUN у неё нет.
    if backend::ne_apps().iter().any(|a| a == app) {
        return None;
    }
    system_proxy_is_local().then(|| app.to_string())
}

/// Системный прокси сейчас ведёт в программу на этом компьютере. Стоит наш
/// PAC - смотрим, что стояло до него (system_pac_saved): VPN, включённый
/// позже, наш PAC заменил бы.
fn system_proxy_is_local() -> bool {
    let Ok(now) = crate::system_pac::read() else { return false };
    if now.is_ours() {
        // Запись старая: программа с тех пор могла отключиться (а окно её
        // осталось в трее). Верим, только если её порт и сейчас слушает.
        let saved = crate::settings::load().system_pac_saved;
        return saved.as_ref().and_then(crate::system_pac::local_app_port).is_some_and(port_listens);
    }
    crate::system_pac::points_to_local_app(&now)
}

/// Порт на этом компьютере принимает соединения.
fn port_listens(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    port != 0 && std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(100)).is_ok()
}

#[cfg(target_os = "windows")]
mod backend {
    use super::{classify_tunnel, Adapter, Tunnel};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetAdaptersAddresses, GetIpForwardTable2, GAA_FLAG_SKIP_ANYCAST,
        GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
        MIB_IPFORWARD_TABLE2,
    };
    use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;

    fn wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: строки из GetAdaptersAddresses оканчиваются нулём.
        unsafe {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        }
    }

    /// Номера интерфейсов, через которые идёт маршрут по умолчанию.
    fn default_route_ifaces() -> Vec<u32> {
        let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        // SAFETY: таблицу выделяет и освобождает iphlpapi.
        unsafe {
            if GetIpForwardTable2(AF_UNSPEC, &mut table) != 0 || table.is_null() {
                return Vec::new();
            }
            let n = (*table).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), n);
            let out = rows
                .iter()
                .filter(|r| r.DestinationPrefix.PrefixLength <= 1)
                .map(|r| r.InterfaceIndex)
                .collect();
            FreeMibTable(table as *const _);
            out
        }
    }

    fn adapters() -> Vec<Adapter> {
        let routes = default_route_ifaces();
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size: u32 = 16 * 1024;
        for _ in 0..3 {
            // u64 - выравнивание структуры адаптера.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let head = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            // SAFETY: буфер нужного размера, список живёт, пока жив buf.
            let rc = unsafe { GetAdaptersAddresses(AF_UNSPEC as u32, flags, std::ptr::null(), head, &mut size) };
            if rc == 111 {
                // ERROR_BUFFER_OVERFLOW - size уже исправлен, пробуем снова.
                continue;
            }
            if rc != 0 {
                return Vec::new();
            }
            let mut out = Vec::new();
            let mut p = head as *const IP_ADAPTER_ADDRESSES_LH;
            while !p.is_null() {
                // SAFETY: элемент списка внутри buf.
                let a = unsafe { &*p };
                let idx4 = unsafe { a.Anonymous1.Anonymous.IfIndex };
                out.push(Adapter {
                    name: wide(a.FriendlyName),
                    description: wide(a.Description),
                    if_type: a.IfType,
                    // IfOperStatusUp = 1.
                    up: a.OperStatus == 1,
                    default_route: routes.iter().any(|&r| r != 0 && (r == idx4 || r == a.Ipv6IfIndex)),
                    ras_vpn: false,
                });
                p = a.Next;
            }
            // Подключение RAS (PPP, ifType 23) с маршрутом по умолчанию: VPN
            // это или PPPoE провайдера, скажет только RAS. Нет таких - не спрашиваем.
            if out.iter().any(|a| a.up && a.default_route && a.if_type == 23) {
                let vpn = ras_vpn_entries();
                for a in out.iter_mut().filter(|a| a.if_type == 23) {
                    a.ras_vpn = vpn.iter().any(|e| e.eq_ignore_ascii_case(&a.name));
                }
            }
            return out;
        }
        Vec::new()
    }

    /// Имена подключённых соединений RAS с типом устройства «vpn» (встроенный
    /// VPN Windows: IKEv2, L2TP, PPTP, SSTP).
    fn ras_vpn_entries() -> Vec<String> {
        use windows_sys::Win32::NetworkManagement::Rras::{RasEnumConnectionsW, RASCONNW};
        let one = std::mem::size_of::<RASCONNW>() as u32;
        let mut n = 4usize;
        for _ in 0..3 {
            let mut buf = vec![RASCONNW::default(); n];
            for c in buf.iter_mut() {
                c.dwSize = one;
            }
            let (mut cb, mut count) = (one * n as u32, 0u32);
            // SAFETY: буфер на n записей с заполненным dwSize, cb - его размер.
            let rc = unsafe { RasEnumConnectionsW(buf.as_mut_ptr(), &mut cb, &mut count) };
            if rc == 603 {
                // ERROR_BUFFER_TOO_SMALL: cb - нужный размер.
                n = (cb / one) as usize + 1;
                continue;
            }
            if rc != 0 {
                return Vec::new();
            }
            let text = |w: &[u16]| String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]);
            return buf
                .iter()
                .take(count as usize)
                .filter_map(|c| {
                    // Поля упакованной структуры - копией, не ссылкой.
                    let (kind, entry) = (c.szDeviceType, c.szEntryName);
                    text(&kind).eq_ignore_ascii_case("vpn").then(|| text(&entry))
                })
                .collect();
        }
        Vec::new()
    }

    pub fn tunnel() -> Option<Tunnel> {
        // Два VPN сразу: туннель тот, через который система ведёт трафик (его
        // же выбирает мост по таблице маршрутов), а не первый в списке.
        // Таблицу маршрутов смотрим, только когда туннелей правда два.
        classify_tunnel(&adapters(), || crate::net_bypass::route().map(|b| b.tunnel))
    }

    /// Программы VPN, которые бывают только туннелем: на Windows таких не различаем.
    pub fn ne_apps() -> Vec<String> {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
mod backend {
    use super::Tunnel;

    fn scutil_nc() -> String {
        std::process::Command::new("/usr/sbin/scutil")
            .args(["--nc", "list"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }

    /// Туннель из таблицы маршрутов: интерфейс utun/ipsec/tun/tap, через
    /// который идёт default или 0/1, 128.0/1.
    /// Имя - у подключённой службы VPN из `scutil --nc list`: запущенный
    /// процесс ещё не значит, что его VPN включён (Happ открыт, а подключён
    /// Outline).
    pub fn tunnel() -> Option<Tunnel> {
        let out = std::process::Command::new("/usr/sbin/netstat").args(["-rn", "-f", "inet"]).output().ok()?;
        super::mac_tunnel(&String::from_utf8_lossy(&out.stdout))?;
        let nc = scutil_nc();
        Some(Tunnel { brand: super::mac_connected_vpn(&nc), work: super::mac_connected_work(&nc) })
    }

    /// Программы VPN из App Store (Network Extension): у них есть служба в
    /// `scutil --nc list`, и работают они только туннелем.
    pub fn ne_apps() -> Vec<String> {
        super::mac_services(&scutil_nc())
    }
}

/// Разбор `scutil --nc list` на Mac: имя подключённого VPN. Сначала по id
/// приложения ([VPN:org.outline.macos.client] - Outline), потом по имени
/// службы, иначе само имя службы.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn mac_connected_vpn(scutil: &str) -> Option<String> {
    scutil.lines().filter(|l| l.contains("(Connected)")).find_map(|line| {
        let (bundle, service) = mac_service_parts(line);
        brand_of(bundle)
            .or_else(|| brand_of(service))
            .map(str::to_string)
            .or_else(|| (!service.is_empty()).then(|| service.to_string()))
    })
}

/// id приложения и имя службы из строки `scutil --nc list`.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn mac_service_parts(line: &str) -> (&str, &str) {
    let bundle = line
        .split_once("[VPN:")
        .and_then(|(_, r)| r.split_once(']'))
        .map(|(b, _)| b)
        .or_else(|| line.split_once("VPN (").and_then(|(_, r)| r.split_once(')')).map(|(b, _)| b))
        .unwrap_or("");
    let service = line.split('"').nth(1).unwrap_or("").trim();
    (bundle, service)
}

/// Подключённая служба - рабочий VPN: рабочая программа (Cisco,
/// FortiClient, GlobalProtect) или встроенный VPN macOS (IKEv2, IPSec,
/// L2TP, PPTP), если это не служба известной программы: потребительские VPN
/// в режиме IKEv2 выглядят как встроенный, но в имени у них марка.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn mac_connected_work(scutil: &str) -> bool {
    scutil.lines().filter(|l| l.contains("(Connected)")).any(|line| {
        let builtin = ["[IPSec", "[IKEv2", "[L2TP", "[PPTP"].iter().any(|k| line.contains(k));
        let (bundle, service) = mac_service_parts(line);
        let tier = |t: &str| brand_in(t).map(|b| b.tier);
        let app = tier(bundle) == Some(Tier::App) || tier(service) == Some(Tier::App);
        (builtin && !app) || tier(bundle) == Some(Tier::Work) || tier(service) == Some(Tier::Work)
    })
}

/// Марки всех служб VPN из `scutil --nc list` (подключённых и нет).
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn mac_services(scutil: &str) -> Vec<String> {
    scutil
        .lines()
        .filter(|l| l.contains("[VPN:"))
        .filter_map(|line| brand_of(mac_service_parts(line).0).map(str::to_string))
        .collect()
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod backend {
    pub fn tunnel() -> Option<super::Tunnel> {
        None
    }

    pub fn ne_apps() -> Vec<String> {
        Vec::new()
    }
}

/// Разбор `netstat -rn -f inet` на Mac: имя туннеля с маршрутом по умолчанию.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn mac_tunnel(netstat: &str) -> Option<String> {
    // ppp не берём: это может быть PPPoE провайдера.
    const TUN: &[&str] = &["utun", "ipsec", "tun", "tap"];
    netstat.lines().find_map(|line| {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let dest = *cols.first()?;
        if !matches!(dest, "default" | "0/1" | "128.0/1" | "0.0.0.0/1" | "128.0.0.0/1") {
            return None;
        }
        // Интерфейс - четвёртая колонка (Destination Gateway Flags Netif).
        let iface = *cols.get(3)?;
        TUN.iter().any(|t| iface.starts_with(t)).then(|| iface.to_string())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn happ_link_puts_ips_and_names_apart() {
        use base64::Engine;
        let link = super::happ_routing_link(&["203.0.113.7".into(), "proxy.example.com".into(), " ".into()]);
        let b64 = link.strip_prefix("happ://routing/onadd/").unwrap();
        let raw = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(v["Name"], "Clod Helper");
        assert_eq!(v["DirectIp"], serde_json::json!(["203.0.113.7"]));
        assert_eq!(v["DirectSites"], serde_json::json!(["proxy.example.com"]));
    }

    use super::*;

    fn ad(name: &str, desc: &str, if_type: u32, route: bool) -> Adapter {
        Adapter { name: name.into(), description: desc.into(), if_type, up: true, default_route: route, ras_vpn: false }
    }

    #[test]
    fn wireguard_with_default_route_is_vpn() {
        let list = [ad("Wi-Fi", "Intel(R) Wi-Fi 6 AX201", 71, true), ad("wg0", "WireGuard Tunnel", 53, true)];
        assert_eq!(classify(&list), Some(Some("WireGuard".into())));
    }

    #[test]
    fn plain_wifi_and_ethernet_are_not_vpn() {
        let list = [ad("Wi-Fi", "Intel(R) Wi-Fi 6 AX201", 71, true), ad("Ethernet", "Realtek PCIe GbE", 6, true)];
        assert_eq!(classify(&list), None);
    }

    #[test]
    fn hyper_v_and_wsl_are_not_vpn() {
        let list = [
            ad("vEthernet (Default Switch)", "Hyper-V Virtual Ethernet Adapter", 6, true),
            ad("vEthernet (WSL (Hyper-V firewall))", "Hyper-V Virtual Ethernet Adapter #2", 6, true),
            ad("Teredo Tunneling Pseudo-Interface", "Teredo Tunneling Pseudo-Interface", 131, true),
            ad("VirtualBox Host-Only Network", "VirtualBox Host-Only Ethernet Adapter", 6, true),
        ];
        assert_eq!(classify(&list), None);
    }

    #[test]
    fn tunnel_without_default_route_is_not_vpn() {
        // Корпоративный split-tunnel: адаптер есть, весь трафик не забирает.
        let list = [ad("OpenVPN TAP-Windows6", "TAP-Windows Adapter V9", 6, false)];
        assert_eq!(classify(&list), None);
    }

    #[test]
    fn down_adapter_is_not_vpn() {
        let mut a = ad("Outline-TAP", "TAP-Windows Adapter V9 for Outline", 6, true);
        a.up = false;
        assert_eq!(classify(&[a]), None);
    }

    #[test]
    fn nameless_wintun_is_vpn_without_name() {
        let list = [ad("tun0", "Wintun Userspace Tunnel", 53, true)];
        assert_eq!(classify(&list), Some(None));
    }

    #[test]
    fn sing_box_and_outline_get_names() {
        assert_eq!(classify(&[ad("sing-box", "sing-box Tunnel", 53, true)]), Some(Some("sing-box".into())));
        assert_eq!(classify(&[ad("Outline-TAP", "TAP-Windows Adapter V9 for Outline", 6, true)]), Some(Some("Outline".into())));
    }

    #[test]
    fn pppoe_internet_is_not_vpn_but_builtin_vpn_is() {
        assert_eq!(classify(&[ad("Ростелеком", "WAN Miniport (PPPOE)", 23, true)]), None);
        assert_eq!(classify(&[ad("Работа", "WAN Miniport (IKEv2)", 23, true)]), Some(None));
    }

    #[test]
    fn own_bridge_adapter_is_not_vpn() {
        assert_eq!(classify(&[ad("Clod Helper", "Clod Bridge Tunnel", 53, true)]), None);
    }

    #[test]
    fn processes_name_vpn_and_find_sota() {
        let (brand, sota) = from_processes(&["explorer".into(), "sota-daemon".into()]);
        assert_eq!(brand.as_deref(), Some("SOTA VPN"));
        assert!(sota);
        let (brand, sota) = from_processes(&["chrome".into(), "AmneziaVPN".into()]);
        assert_eq!(brand.as_deref(), Some("AmneziaVPN"));
        assert!(!sota);
        assert_eq!(from_processes(&["chrome".into()]), (None, false));
    }

    #[test]
    fn mac_utun_default_route_is_vpn() {
        let full = "Routing tables\n\nInternet:\nDestination        Gateway            Flags               Netif Expire\n0/1                10.2.0.1           UGScg               utun4\ndefault            192.168.1.1        UGScg                 en0\n128.0/1            10.2.0.1           UGSc                utun4\n";
        assert_eq!(mac_tunnel(full).as_deref(), Some("utun4"));
        let default_utun = "Destination  Gateway  Flags  Netif\ndefault      link#22  UCSg   utun3\n";
        assert_eq!(mac_tunnel(default_utun).as_deref(), Some("utun3"));
    }

    /// Живая проверка на этом компьютере: `cargo test --lib vpn::tests::real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_machine() {
        println!("{:?}", status());
    }

    #[test]
    fn mac_system_utun_without_default_route_is_not_vpn() {
        // utun0-3 есть у macOS всегда (iCloud, Handoff), но без маршрута по умолчанию.
        let normal = "Destination  Gateway  Flags  Netif\ndefault      192.168.1.1  UGScg  en0\n169.254      link#6   UCS    en0\nfe80::%utun0 fe80::1  UcI    utun0\n";
        assert_eq!(mac_tunnel(normal), None);
    }

    #[test]
    fn mac_name_from_connected_service_not_running_app() {
        // Happ открыт, но не подключён; подключён Outline (имя службы - id сервера).
        let list = "Available network connection services in the current set (*=enabled):\n\
* (Disconnected)   A1B2C3D4-0000-0000-0000-000000000001 VPN (su.ffg.happ)              \"Happ\"        [VPN:su.ffg.happ]\n\
* (Connected)      A1B2C3D4-0000-0000-0000-000000000002 VPN (org.outline.macos.client) \"a942b845dd\"  [VPN:org.outline.macos.client]\n";
        assert_eq!(mac_connected_vpn(list).as_deref(), Some("Outline"));
        // Неизвестное приложение - имя службы.
        let other = "* (Connected)      X VPN (com.example.tunnel) \"Офисный VPN\"  [VPN:com.example.tunnel]\n";
        assert_eq!(mac_connected_vpn(other).as_deref(), Some("Офисный VPN"));
        // Ничего не подключено.
        let none = "* (Disconnected)   X VPN (su.ffg.happ) \"Happ\"  [VPN:su.ffg.happ]\n";
        assert_eq!(mac_connected_vpn(none), None);
    }

    /// Имя - программа, которую человек знает, а не ядро и не служба.
    #[test]
    fn name_is_the_app_people_know() {
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // v2rayN: адаптер «singbox_tun» называется по ядру.
        let adapter = classify(&[ad("singbox_tun", "sing-box Tunnel", 53, true)]).flatten();
        assert_eq!(adapter.as_deref(), Some("sing-box"));
        let procs = names(&["sing-box.exe", "explorer", "v2rayN.exe"]);
        assert_eq!(pick_name(adapter, from_processes(&procs).0).as_deref(), Some("v2rayN"));
        // Happ на Windows: рядом ядро xray и служба WireGuard, адаптер безымянный.
        let procs = names(&["wireguard", "xray", "Happ"]);
        assert_eq!(pick_name(None, from_processes(&procs).0).as_deref(), Some("Happ"));
        // Порядок процессов в снимке ничего не меняет.
        let procs = names(&["Happ", "xray", "wireguard"]);
        assert_eq!(pick_name(None, from_processes(&procs).0).as_deref(), Some("Happ"));
        // Адаптер с именем программы честнее процесса.
        assert_eq!(pick_name(Some("Outline".into()), Some("Happ".into())).as_deref(), Some("Outline"));
        // Драйвер TAP - не имя: скажет программа.
        let tap = classify(&[ad("Ethernet 2", "TAP-Windows Adapter V9", 6, true)]).unwrap();
        assert_eq!(tap, None);
        assert_eq!(pick_name(tap, from_processes(&names(&["Outline", "openvpn"])).0).as_deref(), Some("Outline"));
        // Ядро без программы - всё же лучше, чем ничего.
        assert_eq!(pick_name(Some("Xray".into()), Some("WireGuard".into())).as_deref(), Some("Xray"));
    }

    #[test]
    fn specific_v2ray_clients_are_not_v2rayn() {
        assert_eq!(brand_of("v2RayTun"), Some("v2RayTun"));
        assert_eq!(brand_of("V2rayU"), Some("V2rayU"));
        assert_eq!(brand_of("v2rayN"), Some("v2rayN"));
        assert_eq!(brand_of("v2ray-core"), Some("V2Ray"));
        assert_eq!(brand_of("FoXray"), Some("FoXray"));
        assert_eq!(brand_of("FlClash"), Some("FlClash"));
        assert_eq!(brand_of("clash-verge"), Some("Clash Verge"));
        let line = "* (Connected)      X VPN (com.v2raytun.mac) \"v2RayTun\"  [VPN:com.v2raytun.mac]\n";
        assert_eq!(mac_connected_vpn(line).as_deref(), Some("v2RayTun"));
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(from_processes(&names(&["v2RayTun"])).0.as_deref(), Some("v2RayTun"));
        assert_eq!(from_processes(&names(&["clash-verge", "verge-mihomo"])).0.as_deref(), Some("Clash Verge"));
    }

    /// Процесс узнаётся по началу имени, а не по любой подстроке.
    #[test]
    fn process_names_match_by_start_only() {
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(from_processes(&names(&["nooutline", "myhappapp"])).0, None);
        assert_eq!(from_processes(&names(&["HiddifyCli.exe"])).0.as_deref(), Some("Hiddify"));
        assert_eq!(from_processes(&names(&["Throne"])).0.as_deref(), Some("Throne"));
    }

    #[test]
    fn tun_capable_apps() {
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(tun_app(&names(&["explorer", "Happ", "xray"])), Some("Happ"));
        assert_eq!(tun_app(&names(&["v2rayN"])), Some("v2rayN"));
        assert_eq!(tun_app(&names(&["clash-verge"])), Some("Clash Verge"));
        // Служба WireGuard запущена всегда, и туннель у неё уже такой.
        assert_eq!(tun_app(&names(&["wireguard", "chrome"])), None);
        // Программа только с туннелем.
        assert_eq!(tun_app(&names(&["AmneziaVPN"])), None);
    }

    #[test]
    fn work_vpns_are_recognized() {
        let cisco = ad(
            "Cisco AnyConnect",
            "Cisco AnyConnect Secure Mobility Client Virtual Miniport Adapter for Windows x64",
            6,
            true,
        );
        let t = classify_tunnel(&[cisco], || None).unwrap();
        assert!(t.work);
        assert_eq!(t.brand.as_deref(), Some("Cisco AnyConnect"));
        let gp = classify_tunnel(&[ad("Ethernet 3", "PANGP Virtual Ethernet Adapter Secure", 6, true)], || None).unwrap();
        assert!(gp.work && gp.brand.as_deref() == Some("GlobalProtect"));
        // Встроенный VPN Windows - рабочий, имя человек задал сам.
        let ras = classify_tunnel(&[ad("Работа", "WAN Miniport (IKEv2)", 23, true)], || None).unwrap();
        assert_eq!(ras, Tunnel { brand: None, work: true });
        // На деле у подключения RAS описание - имя подключения: узнаём по RAS.
        let named = Adapter { ras_vpn: true, ..ad("Работа", "Работа", 23, true) };
        assert_eq!(classify_tunnel(&[named], || None), Some(Tunnel { brand: None, work: true }));
        // То же имя без RAS-«vpn» - PPPoE провайдера, не VPN.
        assert_eq!(classify_tunnel(&[ad("Дом", "Дом", 23, true)], || None), None);
        // Свой VPN - не рабочий.
        let wg = classify_tunnel(&[ad("wg0", "WireGuard Tunnel", 53, true)], || None).unwrap();
        assert!(!wg.work);
        // PPPoE провайдера - не VPN вовсе.
        assert_eq!(classify_tunnel(&[ad("Ростелеком", "WAN Miniport (PPPOE)", 23, true)], || None), None);
    }

    /// Два VPN сразу: туннель - тот, что выбрал мост по таблице маршрутов.
    #[test]
    fn two_tunnels_take_the_one_with_the_route() {
        let list = [ad("Работа", "WAN Miniport (IKEv2)", 23, true), ad("happ-tun", "Wintun Userspace Tunnel", 53, true)];
        assert!(classify_tunnel(&list, || None).unwrap().work, "без подсказки - первый");
        let t = classify_tunnel(&list, || Some("happ-tun".into())).unwrap();
        assert!(!t.work);
        assert_eq!(t.brand.as_deref(), Some("Happ"));
        assert!(classify_tunnel(&list, || Some("нет-такого".into())).unwrap().work);
        // Туннель один - таблицу маршрутов не спрашиваем.
        let one = [ad("happ-tun", "Wintun Userspace Tunnel", 53, true)];
        assert!(classify_tunnel(&one, || panic!("лишний запрос маршрутов")).is_some());
    }

    #[test]
    fn mac_work_and_app_store_services() {
        let list = "* (Connected)      A1 IPSec \"Офис\"  [IPSec]\n\
* (Disconnected)   A2 VPN (su.ffg.happ) \"Happ\"  [VPN:su.ffg.happ]\n";
        assert!(mac_connected_work(list));
        assert_eq!(mac_services(list), vec!["Happ".to_string()]);
        let outline = "* (Connected)      A3 VPN (org.outline.macos.client) \"a942\"  [VPN:org.outline.macos.client]\n";
        assert!(!mac_connected_work(outline));
        let cisco = "* (Connected)      A4 VPN (com.cisco.anyconnect.macos) \"Cisco\"  [VPN:com.cisco.anyconnect.macos]\n";
        assert!(mac_connected_work(cisco));
        // Потребительский VPN в режиме IKEv2 - не рабочий.
        let nord = "* (Connected)      A5 IKEv2 \"NordVPN IKEv2\"  [IKEv2]\n";
        assert!(!mac_connected_work(nord));
    }

    /// Рабочий VPN - только по туннелю: агент FortiClient запущен всегда и
    /// чужой безымянный туннель своим не называет.
    #[test]
    fn idle_work_agent_does_not_name_the_tunnel() {
        let names = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (brand, _) = from_processes(&names(&["FortiTray", "explorer"]));
        assert_eq!(brand, None);
        let (brand, _) = from_processes(&names(&["FortiTray", "Happ"]));
        assert_eq!(brand.as_deref(), Some("Happ"));
        // Happ с профилем WireGuard: адаптер «WireGuard Tunnel», имя - Happ.
        let wg = classify(&[ad("Happ", "WireGuard Tunnel", 53, true)]).flatten();
        assert_eq!(wg.as_deref(), Some("Happ"), "имя адаптера Happ - его и берём");
        let wg = classify(&[ad("wg0", "WireGuard Tunnel", 53, true)]).flatten();
        assert_eq!(pick_name(wg.clone(), Some("Happ".into())).as_deref(), Some("Happ"));
        assert_eq!(pick_name(wg, None).as_deref(), Some("WireGuard"));
    }
}
