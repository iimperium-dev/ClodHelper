//! «Сайты во всех браузерах»: системная автонастройка прокси (PAC) -
//! Windows (WinInet) и macOS (networksetup, настройки каждой сети).
//!
//! Вместо того чтобы подключать каждый браузер к мосту, Windows получает
//! адрес PAC-файла, который отдаёт сам мост (`/proxy.pac` на входе сайтов).
//! Chrome, Edge, Brave, Яндекс, Opera и Firefox («системные настройки
//! прокси») сами спрашивают его, куда вести каждый сайт: сайты из списка и
//! AI-сервисы - через мост, остальное - напрямую, мимо него. Ни прав
//! администратора, ни перезапуска браузеров: они следят за этими настройками.
//!
//! Пишем официальным API WinINet (per-connection options) - так же, как
//! «Параметры → Прокси»: значение AutoConfigURL в реестре без флагов в
//! DefaultConnectionSettings браузеры не читают. Прежние настройки (чужой
//! прокси, корпоративный PAC, автоопределение) сохраняются и возвращаются
//! при выключении.

use serde::{Deserialize, Serialize};

/// Адрес PAC на входе сайтов моста (tasks::SITES_PORT).
pub const PAC_BASE: &str = "http://127.0.0.1:8887/proxy.pac";

/// Системные настройки прокси (соединение по умолчанию, LAN).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProxyConf {
    /// PROXY_TYPE_*: 1 - напрямую, 2 - прокси, 4 - PAC, 8 - автоопределение.
    pub flags: u32,
    pub server: Option<String>,
    pub bypass: Option<String>,
    pub pac_url: Option<String>,
}

const DIRECT: u32 = 1;
const MANUAL: u32 = 2;
const AUTO_URL: u32 = 4;
const AUTO_DETECT: u32 = 8;

impl ProxyConf {
    /// Сейчас стоит наш PAC.
    pub fn is_ours(&self) -> bool {
        self.flags & AUTO_URL != 0 && self.pac_url.as_deref().is_some_and(|u| u.starts_with(PAC_BASE))
    }

    /// Чужая настройка, которую включение заменит, - человеку стоит знать.
    /// Автоопределение (оно стоит в Windows по умолчанию) - не в счёт.
    pub fn foreign(&self) -> Option<String> {
        if self.is_ours() {
            return None;
        }
        if self.flags & AUTO_URL != 0 {
            if let Some(u) = self.pac_url.as_deref().filter(|u| !u.is_empty()) {
                return Some(format!("сценарий настройки {u}"));
            }
        }
        if self.flags & MANUAL != 0 {
            if let Some(s) = self.server.as_deref().filter(|s| !s.is_empty()) {
                let mut addrs: Vec<String> = Vec::new();
                for (_, h, p) in manual_entries(s) {
                    let a = format!("{h}:{p}");
                    if !addrs.contains(&a) {
                        addrs.push(a);
                    }
                }
                let shown = if addrs.is_empty() { s.to_string() } else { addrs.join(", ") };
                return Some(format!("прокси {shown}"));
            }
        }
        None
    }

    /// Наш вариант: только PAC. Автоопределение (WPAD) выключаем - Windows и
    /// Chrome пробуют его раньше PAC, и каждый запуск ждали бы его тайм-аут.
    pub fn ours(url: &str) -> Self {
        Self { flags: DIRECT | AUTO_URL, server: None, bypass: None, pac_url: Some(url.to_string()) }
    }
}

/// Адрес PAC с меткой свежести: браузеры кэшируют сценарий, а новый адрес
/// заставляет перечитать его сразу (после правки сайтов, для «Подсмотреть»).
/// `fb` - запасной путь для сайтов не из списка (см. fallback_param).
pub fn pac_url_with(peek: bool, fb: Option<&str>) -> String {
    let v = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let fb = fb.filter(|f| !f.is_empty()).map(|f| format!("&fb={f}")).unwrap_or_default();
    if peek {
        format!("{PAC_BASE}?all=1&v={v}{fb}")
    } else {
        format!("{PAC_BASE}?v={v}{fb}")
    }
}

/// Адрес PAC с запасным путём из настроек, которые стояли до нас.
pub fn pac_url(peek: bool) -> String {
    let saved = crate::settings::load().system_pac_saved;
    pac_url_with(peek, saved.as_ref().and_then(fallback_param).as_deref())
}

/// Ручной прокси по видам: `host:port` (один для всего) или в форме WinINet
/// `http=h:p;https=h:p;socks=h:p`. Вид - "http", "https" или "socks".
pub fn manual_entries(server: &str) -> Vec<(&'static str, String, u16)> {
    let mut out = Vec::new();
    let split_hp = |s: &str| -> Option<(String, u16)> {
        let s = s.trim();
        let s = s.split_once("://").map_or(s, |(_, rest)| rest).trim_end_matches('/');
        let (h, p) = s.rsplit_once(':')?;
        let port = p.parse::<u16>().ok().filter(|p| *p > 0)?;
        let h = h.trim();
        (!h.is_empty()).then(|| (h.to_string(), port))
    };
    if !server.contains('=') {
        if let Some((h, p)) = split_hp(server) {
            out.push(("http", h.clone(), p));
            out.push(("https", h, p));
        }
        return out;
    }
    for part in server.split(';') {
        let Some((kind, hp)) = part.split_once('=') else { continue };
        let kind = match kind.trim().to_ascii_lowercase().as_str() {
            "http" => "http",
            "https" => "https",
            "socks" | "socks5" => "socks",
            _ => continue,
        };
        if let Some((h, p)) = split_hp(hp) {
            out.push((kind, h, p));
        }
    }
    out
}

/// Наш же мост на этом компьютере (входы 8880-8899) - не запасной путь.
fn is_own_bridge(host: &str, port: u16) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]") && (8880..=8899).contains(&port)
}

/// Системный прокси ведёт в программу на этом компьютере (так VPN работает
/// в режиме системного прокси), а не в наш мост и не в наш PAC. Только
/// чтение: по этому признаку программа говорит «нужен режим TUN».
pub fn points_to_local_app(conf: &ProxyConf) -> bool {
    local_app_port(conf).is_some()
}

/// Порт программы на этом компьютере, куда ведёт системный прокси (см.
/// points_to_local_app). Some(0) - порт не узнали.
pub fn local_app_port(conf: &ProxyConf) -> Option<u16> {
    let local = |h: &str| matches!(h.trim_matches(['[', ']']).to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1");
    if conf.flags & MANUAL != 0 {
        if let Some(s) = conf.server.as_deref() {
            if let Some((_, _, p)) = manual_entries(s).iter().find(|(_, h, p)| local(h) && !is_own_bridge(h, *p)) {
                return Some(*p);
            }
        }
    }
    if conf.flags & AUTO_URL != 0 && !conf.is_ours() {
        if let Some(u) = conf.pac_url.as_deref().and_then(|u| url::Url::parse(u).ok()) {
            let own = u.port().is_some_and(|p| (8880..=8899).contains(&p));
            if u.host_str().is_some_and(local) && !own {
                return Some(u.port_or_known_default().unwrap_or(0));
            }
        }
    }
    None
}

/// Запасной путь для PAC: прокси, который стоял в системе до нас (например,
/// локальный прокси Zapret). Без него сайты не из списка шли бы напрямую,
/// мимо этой программы. Формат для моста: `http:h:p,socks:h:p` (HTTPS-прокси
/// в браузере - тоже PROXY). Чужой PAC-сценарий сюда не переносится.
pub fn fallback_param(saved: &ProxyConf) -> Option<String> {
    if saved.flags & MANUAL == 0 {
        return None;
    }
    let entries = manual_entries(saved.server.as_deref()?);
    let ok_host = |h: &str| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    let mut items: Vec<String> = Vec::new();
    // Сначала HTTPS-прокси (большая часть сайтов), потом HTTP, потом SOCKS.
    for want in ["https", "http", "socks"] {
        for (kind, h, p) in entries.iter().filter(|(k, _, _)| *k == want) {
            if !ok_host(h) || is_own_bridge(h, *p) {
                continue;
            }
            let item = format!("{}:{h}:{p}", if *kind == "socks" { "socks" } else { "http" });
            if !items.contains(&item) {
                items.push(item);
            }
        }
    }
    (!items.is_empty()).then(|| items.join(","))
}

#[cfg(target_os = "windows")]
mod win {
    use super::ProxyConf;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::Networking::WinInet::{
        InternetQueryOptionW, InternetSetOptionW, INTERNET_OPTION_PER_CONNECTION_OPTION, INTERNET_OPTION_REFRESH,
        INTERNET_OPTION_SETTINGS_CHANGED, INTERNET_PER_CONN_AUTOCONFIG_URL, INTERNET_PER_CONN_FLAGS,
        INTERNET_PER_CONN_OPTIONW, INTERNET_PER_CONN_OPTION_LISTW, INTERNET_PER_CONN_PROXY_BYPASS,
        INTERNET_PER_CONN_PROXY_SERVER,
    };

    fn option(id: u32) -> INTERNET_PER_CONN_OPTIONW {
        // SAFETY: POD-структура WinInet; нули - валидное «пустое» значение.
        let mut o: INTERNET_PER_CONN_OPTIONW = unsafe { std::mem::zeroed() };
        o.dwOption = id;
        o
    }

    fn list(options: &mut [INTERNET_PER_CONN_OPTIONW]) -> INTERNET_PER_CONN_OPTION_LISTW {
        INTERNET_PER_CONN_OPTION_LISTW {
            dwSize: std::mem::size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
            // NULL - соединение по умолчанию (LAN), как в «Параметрах».
            pszConnection: std::ptr::null_mut(),
            dwOptionCount: options.len() as u32,
            dwOptionError: 0,
            pOptions: options.as_mut_ptr(),
        }
    }

    /// Строка, выделенная WinInet: прочитать и освободить (GlobalFree).
    unsafe fn take(p: *mut u16) -> Option<String> {
        if p.is_null() {
            return None;
        }
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
        GlobalFree(p as _);
        Some(s)
    }

    pub fn read() -> Result<ProxyConf, String> {
        let mut opts = [
            option(INTERNET_PER_CONN_FLAGS),
            option(INTERNET_PER_CONN_PROXY_SERVER),
            option(INTERNET_PER_CONN_PROXY_BYPASS),
            option(INTERNET_PER_CONN_AUTOCONFIG_URL),
        ];
        let mut l = list(&mut opts);
        let mut size = l.dwSize;
        // SAFETY: l и opts живы на время вызова; WinInet пишет в opts.
        let ok = unsafe {
            InternetQueryOptionW(std::ptr::null(), INTERNET_OPTION_PER_CONNECTION_OPTION, &mut l as *mut _ as _, &mut size)
        };
        if ok == 0 {
            return Err(format!("Не прочитать настройки прокси Windows: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: для FLAGS заполнен dwValue, для остальных - pszValue.
        unsafe {
            Ok(ProxyConf {
                flags: opts[0].Value.dwValue,
                server: take(opts[1].Value.pszValue),
                bypass: take(opts[2].Value.pszValue),
                pac_url: take(opts[3].Value.pszValue),
            })
        }
    }

    pub fn write(conf: &ProxyConf) -> Result<(), String> {
        let wide = |s: &Option<String>| -> Vec<u16> {
            s.as_deref().unwrap_or("").encode_utf16().chain(std::iter::once(0)).collect()
        };
        let (mut server, mut bypass, mut url) = (wide(&conf.server), wide(&conf.bypass), wide(&conf.pac_url));
        let mut opts = [
            option(INTERNET_PER_CONN_FLAGS),
            option(INTERNET_PER_CONN_PROXY_SERVER),
            option(INTERNET_PER_CONN_PROXY_BYPASS),
            option(INTERNET_PER_CONN_AUTOCONFIG_URL),
        ];
        opts[0].Value.dwValue = conf.flags;
        opts[1].Value.pszValue = server.as_mut_ptr();
        opts[2].Value.pszValue = bypass.as_mut_ptr();
        opts[3].Value.pszValue = url.as_mut_ptr();
        let l = list(&mut opts);
        // SAFETY: строки и opts живут до конца вызовов; WinInet копирует значения.
        unsafe {
            if InternetSetOptionW(std::ptr::null(), INTERNET_OPTION_PER_CONNECTION_OPTION, &l as *const _ as _, l.dwSize) == 0 {
                return Err(format!("Не записать настройки прокси Windows: {}", std::io::Error::last_os_error()));
            }
            // Сообщить программам, что настройки изменились (браузеры перечитают).
            InternetSetOptionW(std::ptr::null(), INTERNET_OPTION_SETTINGS_CHANGED, std::ptr::null(), 0);
            InternetSetOptionW(std::ptr::null(), INTERNET_OPTION_REFRESH, std::ptr::null(), 0);
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub use win::{read, write};

/// macOS: системные настройки прокси каждой сети («Настройки → Сеть →
/// Подробнее → Прокси»), через networksetup - без пароля администратора.
/// Chrome, Edge, Brave, Safari и большинство программ берут прокси отсюда.
/// Читаем действующие (scutil --proxy - то, что видят программы), пишем во
/// все включённые сети: при переходе Wi-Fi ⇄ VPN настройка не теряется.
#[cfg(target_os = "macos")]
mod mac {
    use super::{ProxyConf, AUTO_DETECT, AUTO_URL, DIRECT, MANUAL};
    use std::process::Command;

    fn networksetup(args: &[&str]) -> Result<String, String> {
        let out = Command::new("/usr/sbin/networksetup")
            .args(args)
            .output()
            .map_err(|e| format!("networksetup: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        // networksetup пишет ошибки в stdout и всё равно выходит с 0.
        if !out.status.success() || text.contains("** Error") {
            return Err(format!("Не записать настройки прокси macOS: {}", text.trim()));
        }
        Ok(text)
    }

    /// Включённые сетевые службы (строки со «*» - выключены).
    pub fn services() -> Result<Vec<String>, String> {
        let text = networksetup(&["-listallnetworkservices"])?;
        Ok(text
            .lines()
            .skip(1)
            .filter(|l| !l.trim().is_empty() && !l.starts_with('*'))
            .map(str::to_string)
            .collect())
    }

    /// Разбор `scutil --proxy` (словарь «Ключ : значение», списки - по строкам).
    /// Прокси одного вида из `scutil --proxy`: включён, адрес, порт.
    #[derive(Default)]
    struct Kind {
        on: bool,
        host: Option<String>,
        port: Option<String>,
    }

    impl Kind {
        fn addr(&self) -> Option<String> {
            let h = self.host.as_deref().filter(|h| !h.is_empty())?;
            if !self.on {
                return None;
            }
            Some(match self.port.as_deref().filter(|p| !p.is_empty()) {
                Some(p) => format!("{h}:{p}"),
                None => h.to_string(),
            })
        }
    }

    /// Разбор `scutil --proxy` (словарь «Ключ : значение», списки - по строкам).
    /// Ручной прокси - в форме WinINet: один `h:p`, если HTTP и HTTPS
    /// совпадают, иначе `http=h:p;https=h:p;socks=h:p` (только включённые).
    pub fn parse_scutil(text: &str) -> ProxyConf {
        let mut flags = DIRECT;
        let (mut http, mut https, mut socks) = (Kind::default(), Kind::default(), Kind::default());
        let (mut pac, mut exceptions) = (None, Vec::new());
        let (mut pac_on, mut in_exceptions) = (false, false);
        for line in text.lines().map(str::trim) {
            if in_exceptions {
                if line.starts_with('}') {
                    in_exceptions = false;
                } else if let Some((_, v)) = line.split_once(" : ") {
                    exceptions.push(v.trim().to_string());
                }
                continue;
            }
            let Some((k, v)) = line.split_once(" : ") else { continue };
            let v = v.trim();
            match k.trim() {
                "HTTPEnable" => http.on = v == "1",
                "HTTPProxy" => http.host = Some(v.to_string()),
                "HTTPPort" => http.port = Some(v.to_string()),
                "HTTPSEnable" => https.on = v == "1",
                "HTTPSProxy" => https.host = Some(v.to_string()),
                "HTTPSPort" => https.port = Some(v.to_string()),
                "SOCKSEnable" => socks.on = v == "1",
                "SOCKSProxy" => socks.host = Some(v.to_string()),
                "SOCKSPort" => socks.port = Some(v.to_string()),
                "ProxyAutoConfigEnable" => pac_on = v == "1",
                "ProxyAutoConfigURLString" => pac = Some(v.to_string()),
                "ProxyAutoDiscoveryEnable" if v == "1" => flags |= AUTO_DETECT,
                "ExceptionsList" => in_exceptions = true,
                _ => {}
            }
        }
        let (h, s, k) = (http.addr(), https.addr(), socks.addr());
        let server = if h.is_some() && h == s && k.is_none() {
            h
        } else {
            let parts: Vec<String> = [("http", h), ("https", s), ("socks", k)]
                .into_iter()
                .filter_map(|(kind, a)| a.map(|a| format!("{kind}={a}")))
                .collect();
            (!parts.is_empty()).then(|| parts.join(";"))
        };
        if server.is_some() {
            flags |= MANUAL;
        }
        if pac_on && pac.as_deref().is_some_and(|u| !u.is_empty()) {
            flags |= AUTO_URL;
        }
        ProxyConf {
            flags,
            server,
            bypass: (!exceptions.is_empty()).then(|| exceptions.join(";")),
            pac_url: pac.filter(|u| !u.is_empty()),
        }
    }

    pub fn read() -> Result<ProxyConf, String> {
        let out = Command::new("/usr/sbin/scutil")
            .arg("--proxy")
            .output()
            .map_err(|e| format!("Не прочитать настройки прокси macOS: {e}"))?;
        Ok(parse_scutil(&String::from_utf8_lossy(&out.stdout)))
    }

    pub fn write(conf: &ProxyConf) -> Result<(), String> {
        let list = services()?;
        if list.is_empty() {
            return Err("Нет включённых сетевых служб".into());
        }
        let on = |b: bool| if b { "on" } else { "off" };
        for svc in &list {
            let s = svc.as_str();
            match conf.pac_url.as_deref().filter(|u| conf.flags & AUTO_URL != 0 && !u.is_empty()) {
                Some(url) => {
                    networksetup(&["-setautoproxyurl", s, url])?;
                }
                None => {
                    networksetup(&["-setautoproxystate", s, "off"])?;
                }
            }
            let entries = conf
                .server
                .as_deref()
                .filter(|_| conf.flags & MANUAL != 0)
                .map(super::manual_entries)
                .unwrap_or_default();
            // SOCKS не трогаем: включение его не выключает (PAC главнее), и
            // при выключении возвращать нечего - так прокси Zapret и подобных
            // программ остаётся на месте.
            for (kind, set, state) in [
                ("http", "-setwebproxy", "-setwebproxystate"),
                ("https", "-setsecurewebproxy", "-setsecurewebproxystate"),
            ] {
                match entries.iter().find(|(k, _, _)| *k == kind) {
                    Some((_, host, port)) => {
                        networksetup(&[set, s, host, &port.to_string()])?;
                    }
                    None => {
                        networksetup(&[state, s, "off"])?;
                    }
                }
            }
            networksetup(&["-setproxyautodiscovery", s, on(conf.flags & AUTO_DETECT != 0)])?;
            if let Some(b) = conf.bypass.as_deref().filter(|b| !b.is_empty()) {
                let mut args = vec!["-setproxybypassdomains", s];
                args.extend(b.split(';').map(str::trim).filter(|d| !d.is_empty()));
                networksetup(&args)?;
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub use mac::{read, write};

/// Linux: системный прокси GNOME («Настройки», раздел «Сеть», «Прокси»,
/// org.gnome.system.proxy) - через gsettings, без пароля. Chrome, Chromium,
/// Firefox («системные настройки прокси»), программы на Electron и сам GNOME
/// берут прокси отсюда и сами следят за изменениями. Без GNOME (KDE и
/// другие, сервер без рабочего стола) - не поддерживается.
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod gnome {
    use super::{ProxyConf, AUTO_DETECT, AUTO_URL, DIRECT, MANUAL};
    use std::process::Command;

    const SCHEMA: &str = "org.gnome.system.proxy";

    fn gsettings(args: &[&str]) -> Result<String, String> {
        let out = Command::new("gsettings")
            .args(args)
            .output()
            .map_err(|e| format!("Нет настроек прокси GNOME (gsettings): {e}"))?;
        let err = String::from_utf8_lossy(&out.stderr);
        // Без сеанса D-Bus gsettings пишет «в память» и молча всё теряет.
        if !out.status.success() || err.contains("memory") {
            return Err(format!("Не прочитать настройки прокси GNOME: {}", err.trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn get(schema: &str, key: &str) -> Result<String, String> {
        gsettings(&["get", schema, key]).map(|v| unquote(&v))
    }

    fn set(schema: &str, key: &str, value: &str) -> Result<(), String> {
        gsettings(&["set", schema, key, value]).map(|_| ())
    }

    /// `'текст'` из GVariant - просто текст.
    pub fn unquote(v: &str) -> String {
        let v = v.trim();
        v.strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .map(|s| s.replace("\\'", "'"))
            .unwrap_or_else(|| v.to_string())
    }

    /// Строка в GVariant: `'…'` с экранированием.
    pub fn quote(v: &str) -> String {
        format!("'{}'", v.replace('\\', "\\\\").replace('\'', "\\'"))
    }

    /// `['localhost', '127.0.0.0/8']` - это «localhost;127.0.0.0/8».
    pub fn parse_list(v: &str) -> Vec<String> {
        let v = v.trim().trim_start_matches("@as").trim();
        let inner = v.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or("");
        inner.split(',').map(unquote).filter(|s| !s.is_empty()).collect()
    }

    /// Из значений gsettings - в форму, общую с Windows и macOS.
    pub fn conf_from(
        mode: &str,
        pac: &str,
        http: (&str, &str),
        https: (&str, &str),
        socks: (&str, &str),
        ignore: &[String],
    ) -> ProxyConf {
        let addr = |(h, p): (&str, &str)| {
            let port = p.parse::<u16>().unwrap_or(0);
            (!h.is_empty() && port > 0).then(|| format!("{h}:{port}"))
        };
        let mut conf = ProxyConf { flags: DIRECT, ..Default::default() };
        match mode {
            "auto" if !pac.is_empty() => {
                conf.flags |= AUTO_URL;
                conf.pac_url = Some(pac.to_string());
            }
            "auto" => conf.flags |= AUTO_DETECT,
            "manual" => {
                let (h, s, k) = (addr(http), addr(https), addr(socks));
                conf.server = if h.is_some() && h == s && k.is_none() {
                    h
                } else {
                    let parts: Vec<String> = [("http", h), ("https", s), ("socks", k)]
                        .into_iter()
                        .filter_map(|(kind, a)| a.map(|a| format!("{kind}={a}")))
                        .collect();
                    (!parts.is_empty()).then(|| parts.join(";"))
                };
                if conf.server.is_some() {
                    conf.flags |= MANUAL;
                }
                conf.bypass = (!ignore.is_empty()).then(|| ignore.join(";"));
            }
            _ => {}
        }
        conf
    }

    pub fn read() -> Result<ProxyConf, String> {
        let mode = get(SCHEMA, "mode")?;
        let pac = get(SCHEMA, "autoconfig-url")?;
        let hp = |kind: &str| -> Result<(String, String), String> {
            let schema = format!("{SCHEMA}.{kind}");
            Ok((get(&schema, "host")?, get(&schema, "port")?))
        };
        let (http, https, socks) = (hp("http")?, hp("https")?, hp("socks")?);
        let ignore = parse_list(&gsettings(&["get", SCHEMA, "ignore-hosts"])?);
        Ok(conf_from(
            &mode,
            &pac,
            (&http.0, &http.1),
            (&https.0, &https.1),
            (&socks.0, &socks.1),
            &ignore,
        ))
    }

    pub fn write(conf: &ProxyConf) -> Result<(), String> {
        if let Some(url) = conf.pac_url.as_deref().filter(|u| conf.flags & AUTO_URL != 0 && !u.is_empty()) {
            set(SCHEMA, "autoconfig-url", &quote(url))?;
            return set(SCHEMA, "mode", "'auto'");
        }
        let entries = conf
            .server
            .as_deref()
            .filter(|_| conf.flags & MANUAL != 0)
            .map(super::manual_entries)
            .unwrap_or_default();
        if !entries.is_empty() {
            for kind in ["http", "https", "socks"] {
                let schema = format!("{SCHEMA}.{kind}");
                match entries.iter().find(|(k, _, _)| *k == kind) {
                    Some((_, host, port)) => {
                        set(&schema, "host", &quote(host))?;
                        set(&schema, "port", &port.to_string())?;
                    }
                    None => set(&schema, "host", "''")?,
                }
            }
            if let Some(b) = conf.bypass.as_deref().filter(|b| !b.is_empty()) {
                let list: Vec<String> =
                    b.split(';').map(str::trim).filter(|d| !d.is_empty()).map(quote).collect();
                set(SCHEMA, "ignore-hosts", &format!("[{}]", list.join(", ")))?;
            }
            return set(SCHEMA, "mode", "'manual'");
        }
        set(SCHEMA, "autoconfig-url", "''")?;
        set(SCHEMA, "mode", if conf.flags & AUTO_DETECT != 0 { "'auto'" } else { "'none'" })
    }
}

#[cfg(target_os = "linux")]
pub use gnome::{read, write};

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn read() -> Result<ProxyConf, String> {
    Err("Не поддерживается на этой системе".into())
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn write(_: &ProxyConf) -> Result<(), String> {
    Err("Не поддерживается на этой системе".into())
}

/// Для UI: включено ли (намерение), стоит ли сейчас наш PAC, что чужое.
#[derive(Debug, Clone, Serialize)]
pub struct SystemPacStatus {
    pub supported: bool,
    pub enabled: bool,
    /// В Windows сейчас стоит наш PAC. enabled && !active - настройку
    /// сбросила другая программа (VPN, «Параметры»).
    pub active: bool,
    /// Чужая настройка прокси в системе (её заменит включение / она стоит
    /// вместо нашей).
    pub foreign: Option<String>,
}

pub fn status() -> SystemPacStatus {
    let enabled = crate::settings::load().system_pac;
    match read() {
        Ok(c) => SystemPacStatus { supported: true, enabled, active: c.is_ours(), foreign: c.foreign() },
        Err(_) => SystemPacStatus { supported: false, enabled, active: false, foreign: None },
    }
}

/// Включить: запомнить прежние настройки (если стоит не наш PAC) и поставить свой.
pub fn enable() -> Result<SystemPacStatus, String> {
    let cur = read()?;
    if !cur.is_ours() {
        crate::settings::set_system_pac_saved(Some(cur))?;
    }
    write(&ProxyConf::ours(&pac_url(false)))?;
    crate::settings::set_system_pac(true)?;
    Ok(status())
}

/// Выключить: вернуть то, что было до нас. Если наш PAC уже кто-то заменил -
/// его настройку не трогаем.
pub fn disable() -> Result<SystemPacStatus, String> {
    let saved = crate::settings::load().system_pac_saved;
    if read()?.is_ours() {
        // Без сохранённого - системное по умолчанию: на Windows «Автоматически
        // определять параметры» включено, на macOS - нет.
        let default_flags = if cfg!(target_os = "windows") { DIRECT | AUTO_DETECT } else { DIRECT };
        let restore = saved.unwrap_or(ProxyConf { flags: default_flags, ..Default::default() });
        write(&restore)?;
    }
    crate::settings::set_system_pac(false)?;
    crate::settings::set_system_pac_saved(None)?;
    Ok(status())
}

/// Идёт запись «Подсмотреть»: PAC ведёт через мост весь трафик браузеров.
static PEEK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Перечитать PAC браузерами (сайты изменились). Только если наш PAC стоит -
/// чужой не перезаписываем. Режим записи «Подсмотреть» сохраняется.
pub fn refresh() -> Result<(), String> {
    if !crate::settings::load().system_pac || !read()?.is_ours() {
        return Ok(());
    }
    write(&ProxyConf::ours(&pac_url(PEEK.load(std::sync::atomic::Ordering::Relaxed))))
}

/// Сколько длится запись «Подсмотреть». В режиме записи весь трафик браузеров
/// идёт через мост, а Chrome держит к одному прокси не больше 32 соединений -
/// всё браузерное тянется через эти 32 и тормозит. Поэтому запись кончается
/// сама: окно «Подсмотреть» могли не закрыть (спрятали программу в трей),
/// и режим оставался включённым часами - «остальные сайты плохо работают».
pub const PEEK_LIMIT: std::time::Duration = std::time::Duration::from_secs(180);

/// Номер записи: таймер выключает только ту запись, которую он завёл.
static PEEK_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Начать/закончить запись «Подсмотреть».
pub fn set_peek(on: bool) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    PEEK.store(on, Ordering::Relaxed);
    let generation = PEEK_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    if on {
        std::thread::spawn(move || {
            std::thread::sleep(PEEK_LIMIT);
            if PEEK_GEN.load(Ordering::Relaxed) == generation && PEEK.load(Ordering::Relaxed) {
                if let Err(e) = set_peek(false) {
                    tracing::warn!("автостоп «Подсмотреть»: {e}");
                }
            }
        });
    }
    refresh()
}

/// При запуске приложения: если наш PAC стоит, вернуть обычный режим (запись
/// «Подсмотреть» могла остаться от закрытого окна) и обновить метку свежести.
pub fn on_startup() {
    if let Err(e) = set_peek(false) {
        tracing::warn!("системный PAC при запуске: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ours_and_foreign() {
        let ours = ProxyConf::ours(&pac_url(false));
        assert!(ours.is_ours());
        assert_eq!(ours.foreign(), None);
        assert!(pac_url(true).contains("all=1"));
        let wpad_only = ProxyConf { flags: DIRECT | AUTO_DETECT, ..Default::default() };
        assert!(!wpad_only.is_ours());
        assert_eq!(wpad_only.foreign(), None, "автоопределение Windows по умолчанию - не чужой прокси");
        let manual = ProxyConf { flags: DIRECT | MANUAL, server: Some("127.0.0.1:2080".into()), ..Default::default() };
        assert_eq!(manual.foreign().as_deref(), Some("прокси 127.0.0.1:2080"));
        let corp = ProxyConf { flags: DIRECT | AUTO_URL, pac_url: Some("http://corp/wpad.dat".into()), ..Default::default() };
        assert!(corp.foreign().unwrap().contains("corp"));
        // Флаг ручного прокси без адреса - не чужая настройка.
        assert_eq!(ProxyConf { flags: DIRECT | MANUAL, ..Default::default() }.foreign(), None);
    }

    #[test]
    fn previous_proxy_becomes_pac_fallback() {
        let manual = |s: &str| ProxyConf { flags: DIRECT | MANUAL, server: Some(s.into()), ..Default::default() };
        // Один прокси на всё (Windows «Использовать прокси-сервер»).
        assert_eq!(fallback_param(&manual("127.0.0.1:1080")).as_deref(), Some("http:127.0.0.1:1080"));
        // Zapret и подобные: SOCKS (macOS, форма WinINet).
        assert_eq!(fallback_param(&manual("socks=127.0.0.1:988")).as_deref(), Some("socks:127.0.0.1:988"));
        assert_eq!(
            fallback_param(&manual("http=10.0.0.1:3128;https=10.0.0.2:3129;socks=127.0.0.1:988")).as_deref(),
            Some("http:10.0.0.2:3129,http:10.0.0.1:3128,socks:127.0.0.1:988")
        );
        // Наш мост и чужой PAC - не запасной путь; выключенный ручной - тоже.
        assert_eq!(fallback_param(&manual("127.0.0.1:8890")), None);
        assert_eq!(fallback_param(&ProxyConf { flags: DIRECT, server: Some("1.2.3.4:80".into()), ..Default::default() }), None);
        let corp = ProxyConf { flags: DIRECT | AUTO_URL, pac_url: Some("http://corp/wpad.dat".into()), ..Default::default() };
        assert_eq!(fallback_param(&corp), None);
        // Мусор в адресе не попадает в сценарий.
        assert_eq!(fallback_param(&manual("a\"b:80")), None);
        // Адрес PAC несёт запасной путь, «Подсмотреть» - тоже.
        assert!(pac_url_with(false, Some("socks:127.0.0.1:988")).ends_with("&fb=socks:127.0.0.1:988"));
        assert!(pac_url_with(true, None).contains("all=1") && !pac_url_with(true, None).contains("fb="));
        assert!(ProxyConf::ours(&pac_url_with(false, Some("http:1.1.1.1:80"))).is_ours());
        assert_eq!(manual("socks=127.0.0.1:988").foreign().as_deref(), Some("прокси 127.0.0.1:988"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_scutil_socks_and_https() {
        let text = "<dictionary> {\n  HTTPEnable : 0\n  HTTPSEnable : 1\n  HTTPSPort : 3129\n  HTTPSProxy : 10.0.0.2\n  SOCKSEnable : 1\n  SOCKSPort : 988\n  SOCKSProxy : 127.0.0.1\n}\n";
        let c = mac::parse_scutil(text);
        assert_eq!(c.server.as_deref(), Some("https=10.0.0.2:3129;socks=127.0.0.1:988"));
        assert_ne!(c.flags & MANUAL, 0);
        assert_eq!(fallback_param(&c).as_deref(), Some("http:10.0.0.2:3129,socks:127.0.0.1:988"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_scutil_parse() {
        let text = "<dictionary> {\n  ExceptionsList : <array> {\n    0 : *.local\n    1 : 169.254/16\n  }\n  HTTPEnable : 1\n  HTTPPort : 2080\n  HTTPProxy : 127.0.0.1\n  ProxyAutoConfigEnable : 1\n  ProxyAutoConfigURLString : http://127.0.0.1:8887/proxy.pac?v=5\n}\n";
        let c = mac::parse_scutil(text);
        assert!(c.is_ours());
        // Только HTTP включён - только он и вернётся при выключении.
        assert_eq!(c.server.as_deref(), Some("http=127.0.0.1:2080"));
        assert_eq!(c.bypass.as_deref(), Some("*.local;169.254/16"));
        assert_eq!(c.flags & AUTO_DETECT, 0);
        let off = mac::parse_scutil("<dictionary> {\n  HTTPEnable : 0\n  ProxyAutoConfigEnable : 0\n}\n");
        assert_eq!(off.flags, DIRECT);
        assert_eq!(off.foreign(), None);
    }

    /// Живое чтение (ничего не меняет): cargo test live_system_proxy -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_system_proxy() {
        println!("{:?}", read());
    }
}

#[cfg(test)]
mod gnome_tests {
    use super::gnome::{conf_from, parse_list, quote, unquote};
    use super::{ProxyConf, PAC_BASE};

    #[test]
    fn gvariant_strings_and_lists() {
        assert_eq!(unquote("'http://127.0.0.1:8887/proxy.pac'"), "http://127.0.0.1:8887/proxy.pac");
        assert_eq!(unquote("''"), "");
        assert_eq!(quote("a'b"), "'a\\'b'");
        assert_eq!(parse_list("['localhost', '127.0.0.0/8', '::1']"), ["localhost", "127.0.0.0/8", "::1"]);
        assert!(parse_list("@as []").is_empty());
    }

    #[test]
    fn modes_map_to_common_conf() {
        let none = ("", "0");
        let pac = format!("{PAC_BASE}?v=1");
        let ours = conf_from("auto", &pac, none, none, none, &[]);
        assert!(ours.is_ours());
        assert_eq!(conf_from("none", "", none, none, none, &[]), ProxyConf { flags: 1, ..Default::default() });
        assert_eq!(conf_from("auto", "", none, none, none, &[]).flags, 1 | 8);
        let corp = conf_from("manual", "", ("corp", "3128"), ("corp", "3128"), none, &["localhost".into()]);
        assert_eq!(corp.server.as_deref(), Some("corp:3128"));
        assert_eq!(corp.bypass.as_deref(), Some("localhost"));
        assert_eq!(corp.foreign().as_deref(), Some("прокси corp:3128"));
        let split = conf_from("manual", "", ("h", "1"), ("s", "2"), ("k", "3"), &[]);
        assert_eq!(split.server.as_deref(), Some("http=h:1;https=s:2;socks=k:3"));
    }
}
