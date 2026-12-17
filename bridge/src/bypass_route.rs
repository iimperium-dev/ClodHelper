//! Выход мимо VPN: какой интерфейс у компьютера «настоящий» (Wi-Fi, кабель),
//! когда маршрут по умолчанию забрал VPN-туннель.
//!
//! Мост ходит к прокси обычными TCP-соединениями. Включённый VPN в режиме
//! туннеля забирает весь трафик, и соединение к прокси идёт через сервер
//! VPN: прокси видит чужой IP и часто не отвечает. Если привязать сокет к
//! физическому интерфейсу (macOS - IP_BOUND_IF, Windows - IP_UNICAST_IF),
//! система отправит его по маршруту этого интерфейса, в обход туннеля.
//! Строгие VPN (kill switch, «весь трафик только через меня») такое
//! соединение режут - это видно по результату, а не угадывается заранее.
//!
//! Модуль только находит интерфейс; привязку сокета делает вызывающий.
//! Общий для моста и программы (программа подключает его через #[path]):
//! только std и windows-sys, без других зависимостей.

/// Куда ходить мимо VPN.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bypass {
    /// Номер физического интерфейса (if_index).
    pub index: u32,
    /// Его имя («en0», «Wi-Fi») - для подписи в программе.
    pub iface: String,
    /// Имя туннеля VPN («utun4», «happ-tun»).
    pub tunnel: String,
    /// Номер интерфейса туннеля (if_index). Вместе с именем - какой именно
    /// это туннель: другой VPN с тем же именем utun получает другой номер.
    pub tunnel_index: u32,
    /// Шлюз физического выхода: другая сеть (другой Wi-Fi) - другой шлюз.
    /// Только для сравнения «сеть та же», наружу не показывается.
    pub gateway: String,
    /// Аппаратный адрес шлюза (пусто - не узнали). Адрес шлюза у многих
    /// сетей один (192.168.1.1), а сам роутер в каждой сети свой.
    pub gateway_id: String,
    /// Сколько туннелей забирают маршрут по умолчанию (2 - включены два VPN).
    pub tunnels: usize,
}

/// Маршрут по умолчанию (0.0.0.0/0 или половинка 0/1, 128/1).
#[derive(Debug, Clone)]
pub struct DefaultRoute {
    pub iface: String,
    pub index: u32,
    /// Интерфейс - туннель VPN.
    pub tunnel: bool,
    /// Маршрут на весь интернет (/0), а не половинка.
    pub whole: bool,
    /// Через шлюз (у физического выхода в интернет он есть).
    pub gateway: bool,
    /// Метрика маршрута: чем меньше, тем главнее.
    pub metric: u32,
    /// Метрика интерфейса (Windows). Система сравнивает сумму: маршрут
    /// плюс интерфейс. На Mac 0.
    pub if_metric: u32,
    /// Адрес шлюза (пусто - без шлюза): по нему видно, что сеть сменилась.
    pub next_hop: String,
    /// Аппаратный адрес шлюза (пусто - не узнали).
    pub hop_id: String,
}

/// Есть туннель с маршрутом по умолчанию и рядом физический выход - вернуть
/// физический. Нет туннеля - обходить нечего (None).
///
/// Туннелей несколько (два VPN сразу) - берём тот, через который система
/// на деле ведёт трафик: половинки 0/1 и 128/1 точнее /0 и всегда главнее
/// его, а среди равных главнее меньшая метрика (маршрут плюс интерфейс, как
/// считает Windows: у VPN метрика маршрута часто 0 у обоих). Первый в
/// таблице мог бы оказаться не тем VPN.
///
/// Физический выход выбирается как в 1.0 (по метрике маршрута): с
/// выключенным запасным путём обход ведёт себя как раньше.
pub fn pick(routes: &[DefaultRoute]) -> Option<Bypass> {
    let tunnel = routes
        .iter()
        .filter(|r| r.tunnel)
        .min_by_key(|r| (r.whole, r.metric.saturating_add(r.if_metric)))?;
    let phys = routes
        .iter()
        .filter(|r| !r.tunnel && r.whole && r.gateway && r.index != 0)
        .min_by_key(|r| r.metric)?;
    let mut names: Vec<&str> = routes.iter().filter(|r| r.tunnel).map(|r| r.iface.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    Some(Bypass {
        index: phys.index,
        iface: phys.iface.clone(),
        tunnel: tunnel.iface.clone(),
        tunnel_index: tunnel.index,
        gateway: phys.next_hop.clone(),
        gateway_id: phys.hop_id.clone(),
        tunnels: names.len(),
    })
}

/// Аппаратный адрес из колонки netstat («a0:b1:c2:3:4:5»), нижний регистр.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn link_addr(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.split(':').collect();
    let ok = parts.len() == 6 && parts.iter().all(|p| (1..=2).contains(&p.len()) && p.chars().all(|c| c.is_ascii_hexdigit()));
    ok.then(|| s.to_ascii_lowercase())
}

/// Найти выход мимо VPN сейчас. Блокирующий вызов: на Mac запускает netstat.
pub fn detect() -> Option<Bypass> {
    pick(&backend::default_routes())
}

/// Физический выход по умолчанию (номер, имя) - для живых тестов.
#[cfg(test)]
pub fn live_physical() -> Option<(u32, String)> {
    backend::default_routes().into_iter().find(|r| !r.tunnel && r.whole).map(|r| (r.index, r.iface))
}

/// Разбор `netstat -rn -f inet` (macOS). Колонки: Destination Gateway Flags Netif.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn parse_netstat(text: &str, index_of: impl Fn(&str) -> u32) -> Vec<DefaultRoute> {
    // ppp не туннель: так выглядит и PPPoE домашнего провайдера.
    const TUN: &[&str] = &["utun", "ipsec", "tun", "tap"];
    // Строки соседей (ARP): «192.168.1.1  a0:b1:c2:d3:e4:f5  UHLWIir  en0» -
    // аппаратный адрес шлюза из того же вывода, без второго запуска.
    let link = |ip: &str, iface: &str| {
        text.lines().find_map(|line| {
            let cols: Vec<&str> = line.split_whitespace().collect();
            (cols.first() == Some(&ip) && cols.get(3) == Some(&iface)).then(|| cols.get(1).and_then(|g| link_addr(g))).flatten()
        })
    };
    text.lines()
        .enumerate()
        .filter_map(|(n, line)| {
            let cols: Vec<&str> = line.split_whitespace().collect();
            let dest = *cols.first()?;
            let whole = dest == "default" || dest == "0.0.0.0/0";
            if !whole && !matches!(dest, "0/1" | "128.0/1" | "0.0.0.0/1" | "128.0.0.0/1") {
                return None;
            }
            let gateway = cols.get(2).is_some_and(|f| f.contains('G'));
            let next_hop = cols.get(1).map(|g| g.to_string()).unwrap_or_default();
            let iface = (*cols.get(3)?).to_string();
            let tunnel = TUN.iter().any(|t| iface.starts_with(t));
            let hop_id = if gateway && !tunnel { link(&next_hop, &iface).unwrap_or_default() } else { String::new() };
            Some(DefaultRoute {
                index: index_of(&iface),
                tunnel,
                whole,
                gateway,
                metric: n as u32,
                if_metric: 0,
                next_hop,
                hop_id,
                iface,
            })
        })
        .collect()
}

/// Строка таблицы маршрутов Windows (только /0 и /1).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
struct WinRow {
    index: u32,
    prefix: u8,
    /// Шлюз; None - без шлюза.
    hop: Option<std::net::Ipv4Addr>,
    metric: u32,
}

/// Поднятый адаптер Windows для разбора маршрутов.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
struct WinAdapter {
    index: u32,
    name: String,
    tunnel: bool,
    /// Метрика интерфейса IPv4.
    metric: u32,
}

/// Маршруты по умолчанию Windows: строки таблицы с их адаптерами.
/// `hop_id(номер, шлюз)` - аппаратный адрес шлюза (спрашивается только у
/// физического выхода).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn windows_routes(rows: &[WinRow], ads: &[WinAdapter], hop_id: impl Fn(u32, std::net::Ipv4Addr) -> String) -> Vec<DefaultRoute> {
    rows.iter()
        .filter(|r| r.prefix <= 1)
        .filter_map(|r| {
            // Маршрут через поднятый адаптер - остальные не в счёт.
            let a = ads.iter().find(|a| a.index == r.index)?;
            let whole = r.prefix == 0;
            Some(DefaultRoute {
                iface: a.name.clone(),
                index: r.index,
                tunnel: a.tunnel,
                whole,
                gateway: r.hop.is_some(),
                metric: r.metric,
                if_metric: a.metric,
                next_hop: r.hop.map(|h| h.to_string()).unwrap_or_default(),
                hop_id: match r.hop {
                    Some(h) if whole && !a.tunnel => hop_id(r.index, h),
                    _ => String::new(),
                },
            })
        })
        .collect()
}

/// Подстроки адаптеров Windows, которые точно не VPN: виртуальные машины,
/// WSL, системные туннели Windows и наш собственный мост.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
const NOT_VPN: &[&str] = &[
    "hyper-v", "vethernet", "wsl", "virtualbox", "vmware", "docker", "loopback", "bluetooth", "wi-fi direct",
    "teredo", "isatap", "6to4", "ip-https", "npcap", "kernel debug", "clod",
];

/// Подстроки, по которым адаптер Windows - туннель VPN. PPPoE домашнего
/// провайдера сюда не попадает.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
const TUNNEL_HINTS: &[&str] = &[
    "vpn", "tunnel", "wintun", "tap-", "tun", "ikev2", "l2tp", "pptp", "sstp", "wireguard", "amnezia", "outline",
    "openvpn", "sing-box", "singbox", "hiddify", "nekobox", "v2ray", "xray", "clash", "mihomo", "happ", "nordlynx",
    "warp",
];

/// Адаптер Windows - туннель VPN? ifType 53 (виртуальный) и 131 (туннель)
/// бывают у VPN; виртуальные машины и системные туннели исключаем.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn windows_is_tunnel(name: &str, description: &str, if_type: u32) -> bool {
    let text = format!("{name} {description}").to_lowercase();
    if NOT_VPN.iter().any(|k| text.contains(k)) {
        return false;
    }
    matches!(if_type, 53 | 131) || TUNNEL_HINTS.iter().any(|k| text.contains(k))
}

#[cfg(target_os = "macos")]
mod backend {
    use super::DefaultRoute;

    extern "C" {
        fn if_nametoindex(name: *const std::os::raw::c_char) -> std::os::raw::c_uint;
    }

    fn index_of(name: &str) -> u32 {
        let Ok(c) = std::ffi::CString::new(name) else { return 0 };
        // SAFETY: строка с нулём на конце живёт до конца вызова.
        unsafe { if_nametoindex(c.as_ptr()) }
    }

    pub fn default_routes() -> Vec<DefaultRoute> {
        let Ok(out) = std::process::Command::new("/usr/sbin/netstat").args(["-rn", "-f", "inet"]).output() else {
            return Vec::new();
        };
        super::parse_netstat(&String::from_utf8_lossy(&out.stdout), index_of)
    }
}

#[cfg(target_os = "windows")]
mod backend {
    use super::{DefaultRoute, WinAdapter, WinRow};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetAdaptersAddresses, GetIpForwardTable2, GetIpInterfaceEntry, GetIpNetTable2,
        InitializeIpInterfaceEntry, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        IP_ADAPTER_ADDRESSES_LH, MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW, MIB_IPNET_TABLE2,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    /// Метрика интерфейса IPv4 (0 - не узнали).
    fn if_metric(index: u32) -> u32 {
        // SAFETY: строка на стеке, функции только заполняют её.
        unsafe {
            let mut row: MIB_IPINTERFACE_ROW = std::mem::zeroed();
            InitializeIpInterfaceEntry(&mut row);
            row.Family = AF_INET;
            row.InterfaceIndex = index;
            if GetIpInterfaceEntry(&mut row) == 0 {
                row.Metric
            } else {
                0
            }
        }
    }

    /// Соседи IPv4 с аппаратным адресом: (номер интерфейса, адрес, MAC).
    fn neighbours() -> Vec<(u32, std::net::Ipv4Addr, String)> {
        let mut table: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
        // SAFETY: таблицу выделяет и освобождает iphlpapi.
        unsafe {
            if GetIpNetTable2(AF_INET, &mut table) != 0 || table.is_null() {
                return Vec::new();
            }
            let n = (*table).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), n);
            let out = rows
                .iter()
                .filter_map(|r| {
                    let len = (r.PhysicalAddressLength as usize).min(r.PhysicalAddress.len());
                    let mac = &r.PhysicalAddress[..len];
                    if len != 6 || mac.iter().all(|b| *b == 0) {
                        return None;
                    }
                    let ip = std::net::Ipv4Addr::from(u32::from_be(r.Address.Ipv4.sin_addr.S_un.S_addr));
                    let text = mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":");
                    Some((r.InterfaceIndex, ip, text))
                })
                .collect();
            FreeMibTable(table as *const _);
            out
        }
    }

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

    /// Поднятые адаптеры IPv4: номер, имя, туннель ли.
    fn adapters() -> Vec<(u32, String, bool)> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size: u32 = 16 * 1024;
        for _ in 0..3 {
            // u64 - выравнивание структуры адаптера.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let head = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            // SAFETY: буфер нужного размера, список живёт, пока жив buf.
            let rc = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, std::ptr::null(), head, &mut size) };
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
                // IfOperStatusUp = 1.
                if a.OperStatus == 1 {
                    let idx = unsafe { a.Anonymous1.Anonymous.IfIndex };
                    let name = wide(a.FriendlyName);
                    let tunnel = super::windows_is_tunnel(&name, &wide(a.Description), a.IfType);
                    out.push((idx, name, tunnel));
                }
                p = a.Next;
            }
            return out;
        }
        Vec::new()
    }

    pub fn default_routes() -> Vec<DefaultRoute> {
        let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        // SAFETY: таблицу выделяет и освобождает iphlpapi.
        let rows: Vec<WinRow> = unsafe {
            if GetIpForwardTable2(AF_INET, &mut table) != 0 || table.is_null() {
                return Vec::new();
            }
            let n = (*table).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), n);
            let out = rows
                .iter()
                .filter(|r| r.DestinationPrefix.PrefixLength <= 1)
                .map(|r| {
                    // S_addr - в сетевом порядке байт.
                    let hop = r.NextHop.Ipv4.sin_addr.S_un.S_addr;
                    WinRow {
                        index: r.InterfaceIndex,
                        prefix: r.DestinationPrefix.PrefixLength,
                        hop: (hop != 0).then(|| std::net::Ipv4Addr::from(u32::from_be(hop))),
                        metric: r.Metric,
                    }
                })
                .collect();
            FreeMibTable(table as *const _);
            out
        };
        if rows.is_empty() {
            return Vec::new();
        }
        let ads: Vec<WinAdapter> = adapters()
            .into_iter()
            .filter(|(i, _, _)| rows.iter().any(|r| r.index == *i))
            .map(|(index, name, tunnel)| WinAdapter { index, name, tunnel, metric: if_metric(index) })
            .collect();
        // Соседей спрашиваем, только если есть туннель: без него обходить нечего.
        let near = if ads.iter().any(|a| a.tunnel) { neighbours() } else { Vec::new() };
        super::windows_routes(&rows, &ads, |index, hop| {
            near.iter().find(|(i, ip, _)| *i == index && *ip == hop).map(|(_, _, mac)| mac.clone()).unwrap_or_default()
        })
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod backend {
    pub fn default_routes() -> Vec<super::DefaultRoute> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(name: &str) -> u32 {
        match name {
            "en0" => 6,
            "en1" => 7,
            _ => 20,
        }
    }

    #[test]
    fn happ_on_mac_keeps_wifi_as_bypass() {
        // Туннель забирает весь интернет половинками, Wi-Fi остаётся маршрутом по умолчанию.
        let t = "Routing tables\n\nInternet:\nDestination        Gateway            Flags               Netif Expire\n\
                 0/1                198.18.0.1         UGScg               utun4\n\
                 default            192.168.1.1        UGScg                 en0\n\
                 127                127.0.0.1          UCS                   lo0\n\
                 128.0/1            198.18.0.1         UGSc                utun4\n";
        let b = pick(&parse_netstat(t, idx)).unwrap();
        let want = Bypass {
            index: 6,
            iface: "en0".into(),
            tunnel: "utun4".into(),
            tunnel_index: 20,
            gateway: "192.168.1.1".into(),
            gateway_id: String::new(),
            tunnels: 1,
        };
        assert_eq!(b, want);
    }

    #[test]
    fn vpn_replacing_default_still_finds_scoped_wifi() {
        // Туннель стал главным default, у Wi-Fi остался привязанный к нему (флаг I).
        let t = "default            link#22            UCSg                utun3\n\
                 default            192.168.0.1        UGScIg                en0\n";
        assert_eq!(pick(&parse_netstat(t, idx)).unwrap().iface, "en0");
    }

    #[test]
    fn no_tunnel_means_nothing_to_bypass() {
        let t = "default            192.168.1.1        UGScg                 en0\n\
                 default            10.0.0.1           UGScIg                en1\n";
        assert_eq!(pick(&parse_netstat(t, idx)), None);
    }

    #[test]
    fn tunnel_without_physical_exit_gives_nothing() {
        // Только туннель: мимо него идти некуда.
        let t = "default            link#22            UCSg                utun3\n";
        assert_eq!(pick(&parse_netstat(t, idx)), None);
    }

    #[test]
    fn windows_routes_pick_lowest_metric_physical() {
        let routes = [
            route("happ-tun", 40, true, false, false, 0),
            route("happ-tun", 40, true, false, false, 0),
            route("Ethernet", 12, false, true, true, 25),
            route("Wi-Fi", 9, false, true, true, 35),
        ];
        let want = Bypass {
            index: 12,
            iface: "Ethernet".into(),
            tunnel: "happ-tun".into(),
            tunnel_index: 40,
            gateway: "gw-Ethernet".into(),
            gateway_id: "mac-Ethernet".into(),
            tunnels: 1,
        };
        assert_eq!(pick(&routes), Some(want));
    }

    fn route(iface: &str, index: u32, tunnel: bool, whole: bool, gateway: bool, metric: u32) -> DefaultRoute {
        let next_hop = if gateway { format!("gw-{iface}") } else { String::new() };
        let hop_id = if gateway { format!("mac-{iface}") } else { String::new() };
        DefaultRoute { iface: iface.into(), index, tunnel, whole, gateway, metric, if_metric: 0, next_hop, hop_id }
    }

    fn ad(index: u32, name: &str, tunnel: bool, metric: u32) -> WinAdapter {
        WinAdapter { index, name: name.into(), tunnel, metric }
    }

    fn row(index: u32, prefix: u8, hop: Option<&str>, metric: u32) -> WinRow {
        WinRow { index, prefix, hop: hop.map(|h| h.parse().unwrap()), metric }
    }

    /// Два VPN на /0 с метрикой маршрута 0 у обоих: главный тот, у кого
    /// меньше метрика интерфейса (так считает Windows), а не первый в таблице.
    #[test]
    fn windows_two_tunnels_tie_on_route_metric_and_interface_metric_decides() {
        let rows = [row(30, 0, None, 0), row(40, 0, None, 0), row(9, 0, Some("192.168.1.1"), 0)];
        let ads = [ad(30, "WARP", true, 25), ad(40, "happ-tun", true, 5), ad(9, "Wi-Fi", false, 35)];
        let routes = windows_routes(&rows, &ads, |i, ip| format!("{i}-{ip}"));
        let b = pick(&routes).unwrap();
        assert_eq!((b.tunnel.as_str(), b.tunnels, b.iface.as_str()), ("happ-tun", 2, "Wi-Fi"));
        assert_eq!(b.tunnel_index, 40, "номер того туннеля, что выбран");
        assert_eq!((b.gateway.as_str(), b.gateway_id.as_str()), ("192.168.1.1", "9-192.168.1.1"));
        // Порядок строк таблицы на выбор не влияет.
        let rows = [row(40, 0, None, 0), row(30, 0, None, 0), row(9, 0, Some("192.168.1.1"), 0)];
        assert_eq!(pick(&windows_routes(&rows, &ads, |_, _| String::new())).unwrap().tunnel, "happ-tun");
        // Маршрут через лежащий адаптер не в счёт; у туннеля MAC не спрашиваем.
        let routes = windows_routes(&[row(77, 0, None, 0), row(30, 1, Some("10.0.0.1"), 0)], &ads, |_, _| "x".into());
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].hop_id, "");
    }

    /// Mac: аппаратный адрес шлюза - из строки соседа в том же выводе netstat.
    #[test]
    fn mac_gateway_link_address_from_netstat() {
        let t = "0/1                198.18.0.1         UGScg               utun4\n\
                 default            192.168.1.1        UGScg                 en0\n\
                 192.168.1.1/32     link#6             UCS                   en0      !\n\
                 192.168.1.1        a0:b1:c2:3:4:5     UHLWIir               en0   1187\n";
        let b = pick(&parse_netstat(t, idx)).unwrap();
        assert_eq!((b.gateway.as_str(), b.gateway_id.as_str()), ("192.168.1.1", "a0:b1:c2:3:4:5"));
        assert_eq!(link_addr("link#6"), None);
        assert_eq!(link_addr("192.168.1.1"), None);
    }

    /// Два VPN сразу: туннель - тот, через который система на деле ведёт
    /// трафик, а не первый в таблице.
    #[test]
    fn two_tunnels_pick_the_one_that_owns_the_default_route() {
        let wifi = route("Wi-Fi", 9, false, true, true, 35);
        // Оба на /0: меньшая метрика главнее.
        let routes = [route("WARP", 30, true, true, false, 50), route("happ-tun", 40, true, true, false, 5), wifi.clone()];
        let b = pick(&routes).unwrap();
        assert_eq!((b.tunnel.as_str(), b.tunnels), ("happ-tun", 2));
        // Половинки точнее /0 с любой метрикой.
        let routes = [route("WARP", 30, true, true, false, 1), route("happ-tun", 40, true, false, false, 90), wifi];
        assert_eq!(pick(&routes).unwrap().tunnel, "happ-tun");
    }

    /// Другой Wi-Fi на том же адаптере - другой шлюз: сеть другая.
    #[test]
    fn gateway_tells_networks_apart() {
        let home = "0/1                198.18.0.1         UGScg               utun4\n\
                    default            192.168.1.1        UGScg                 en0\n";
        let cafe = "0/1                198.18.0.1         UGScg               utun4\n\
                    default            10.20.0.1          UGScg                 en0\n";
        let (a, b) = (pick(&parse_netstat(home, idx)).unwrap(), pick(&parse_netstat(cafe, idx)).unwrap());
        assert_eq!((a.index, &a.tunnel), (b.index, &b.tunnel));
        assert_ne!(a.gateway, b.gateway);
    }

    #[test]
    fn windows_tunnel_classification() {
        assert!(windows_is_tunnel("happ-tun", "Happ Tunnel", 53));
        assert!(windows_is_tunnel("singbox_tun", "Wintun Userspace Tunnel", 53));
        assert!(windows_is_tunnel("wg0", "WireGuard Tunnel", 53));
        assert!(!windows_is_tunnel("Ethernet", "Realtek PCIe GbE Family Controller", 6));
        assert!(!windows_is_tunnel("Wi-Fi", "Intel(R) Wi-Fi 6 AX201 160MHz", 71));
        assert!(!windows_is_tunnel("vEthernet (WSL)", "Hyper-V Virtual Ethernet Adapter", 6));
        assert!(!windows_is_tunnel("Teredo Tunneling Pseudo-Interface", "Teredo", 131));
    }

    /// Живая таблица этой машины: cargo test live_routes -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_routes() {
        for r in backend::default_routes() {
            println!("{r:?}");
        }
        println!("bypass: {:?}", detect());
    }
}
