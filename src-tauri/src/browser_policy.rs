//! «Всегда через мост» для Chromium-браузеров: политика ProxySettings +
//! WebRtcIPHandling. Firefox - своя политика Preferences: закреплённые
//! настройки прокси и WebRTC одной строкой JSON (см. `firefox_prefs`). Главнее параметров запуска и расширений - браузер идёт
//! через мост, даже открытый из Dock или меню «Пуск».
//!   - macOS: управляемые настройки (resources/browser-proxy-policy.sh),
//!     одна системная просьба пароля, как у Claude;
//!   - Windows: HKLM\SOFTWARE\Policies\<браузер>, одно окно UAC: запись
//!     делает сама программа с правами администратора (elevate.rs).

use serde::{Deserialize, Serialize};

use crate::regval::{RegStore, RegValue};

#[cfg(target_os = "macos")]
const SCRIPT: &str = include_str!("../resources/browser-proxy-policy.sh");

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrowserPolicyStatus {
    pub configured: bool,
    pub managed: bool,
    pub conflict: Option<String>,
    #[serde(default)]
    pub auto_restore: bool,
    #[serde(default)]
    pub server: String,
    pub notice: Option<String>,
}

#[derive(Deserialize)]
#[cfg_attr(target_os = "linux", allow(dead_code))]
struct ScriptResult {
    ok: bool,
    status: Option<BrowserPolicyStatus>,
    error: Option<String>,
}

/// Браузер по пути к нему: домен управляемых настроек macOS (по имени
/// бандла) - он же ключ браузера на Windows (по имени exe). None - браузер
/// без политик. Разбор пути без учёта ОС: тесты гоняются и на macOS.
pub fn policy_domain(app_path: &str) -> Option<&'static str> {
    // Linux: политик браузеров пока нет (нужен root и /etc/opt/chrome) -
    // переключатель «Всегда через мост» не показывается.
    if cfg!(target_os = "linux") {
        return None;
    }
    let leaf = app_path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()?;
    let lower = leaf.to_ascii_lowercase();
    let stem = lower
        .strip_suffix(".app")
        .or_else(|| lower.strip_suffix(".exe"))
        .unwrap_or(&lower);
    Some(match stem {
        "google chrome" => "com.google.Chrome",
        // Windows: chrome.exe - и у Google Chrome, и у сборок Chromium.
        "chrome" if app_path.to_ascii_lowercase().contains("\\chromium\\") => "org.chromium.Chromium",
        "chrome" => "com.google.Chrome",
        "brave browser" | "brave" => "com.brave.Browser",
        "microsoft edge" | "msedge" => "com.microsoft.Edge",
        "chromium" => "org.chromium.Chromium",
        "firefox" => FIREFOX,
        _ => return None,
    })
}

/// Домен политики Firefox (у него политики свои, не как у Chromium).
pub const FIREFOX: &str = "org.mozilla.firefox";

/// Настройки Firefox для политики Preferences - одна строка JSON. Все
/// закреплены (Status locked): настройки Firefox и user.js их не перебивают.
/// Прокси задан и для HTTPS: Firefox сам переводит сайты на HTTPS, и без
/// этого они шли бы мимо моста. WebRTC - только через прокси.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn firefox_prefs(server: &str) -> String {
    let lock = |v: serde_json::Value| serde_json::json!({"Status": "locked", "Value": v});
    let mut m = std::collections::BTreeMap::new();
    if let Some(url) = server.strip_prefix("pac:") {
        m.insert("network.proxy.autoconfig_url", lock(url.into()));
        m.insert("network.proxy.type", lock(2.into()));
    } else {
        let (host, port) = server.rsplit_once(':').unwrap_or((server, "0"));
        let port: u16 = port.parse().unwrap_or(0);
        m.insert("media.peerconnection.ice.proxy_only_if_behind_proxy", lock(true.into()));
        m.insert("network.proxy.http", lock(host.into()));
        m.insert("network.proxy.http_port", lock(port.into()));
        m.insert("network.proxy.no_proxies_on", lock("".into()));
        m.insert("network.proxy.share_proxy_settings", lock(true.into()));
        m.insert("network.proxy.ssl", lock(host.into()));
        m.insert("network.proxy.ssl_port", lock(port.into()));
        m.insert("network.proxy.type", lock(1.into()));
    }
    serde_json::to_string(&m).unwrap_or_default()
}

/// PAC моста для режима «Сайты только в выбранных браузерах».
pub const PAC_SERVER: &str = "pac:http://127.0.0.1:8887/proxy.pac";

/// Вход моста для политики - только локальный 127.0.0.1:порт или PAC моста.
fn valid_server(srv: &str) -> Result<(), String> {
    if srv == PAC_SERVER {
        return Ok(());
    }
    let port = srv.strip_prefix("127.0.0.1:").unwrap_or_default();
    if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) || port.parse::<u16>().map_or(true, |p| p == 0) {
        return Err("Ожидался вход моста 127.0.0.1:порт".into());
    }
    Ok(())
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn parse(payload: &str) -> Result<BrowserPolicyStatus, String> {
    let r: ScriptResult = serde_json::from_str(payload.trim())
        .map_err(|e| format!("Некорректный ответ политики браузера: {e}"))?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "Политика браузера: ошибка".into()));
    }
    r.status.ok_or_else(|| "Политика браузера: нет состояния".into())
}

#[cfg(target_os = "linux")]
pub fn status(_domain: &str) -> Result<BrowserPolicyStatus, String> {
    Ok(BrowserPolicyStatus::default())
}

#[cfg(target_os = "linux")]
pub fn set(_domain: &str, _server: Option<&str>) -> Result<BrowserPolicyStatus, String> {
    Err("Политики браузеров на Linux пока недоступны".into())
}

#[cfg(target_os = "linux")]
pub fn apply_pac(enable: &[&str], _disable: &[&str]) -> Result<(), String> {
    if enable.is_empty() {
        return Ok(());
    }
    Err("Политики браузеров на Linux пока недоступны".into())
}

#[cfg(target_os = "macos")]
pub fn status(domain: &str) -> Result<BrowserPolicyStatus, String> {
    use std::io::Write;
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-s", "--", "Status", domain])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Политика браузера: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(SCRIPT.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| format!("Политика браузера: {e}"))?;
    parse(&String::from_utf8_lossy(&out.stdout))
}

/// Включить/снять с правами администратора (одно системное окно пароля).
/// Enable кладёт копию скрипта в root-папку - её запускает служба
/// автовосстановления; пользовательский процесс подменить её не может.
#[cfg(target_os = "macos")]
pub fn set(domain: &str, server: Option<&str>) -> Result<BrowserPolicyStatus, String> {
    use base64::Engine;
    if policy_domain_known(domain).is_none() {
        return Err("Неизвестный браузер".into());
    }
    let enc = base64::engine::general_purpose::STANDARD.encode(SCRIPT);
    let shell = match server {
        Some(srv) => {
            valid_server(srv)?;
            format!(
                "/bin/mkdir -p '{dir}' && /usr/sbin/chown root:wheel '{dir}' && /bin/chmod 755 '{dir}' && \
                 /bin/echo {enc} | /usr/bin/base64 -D > '{dir}/browser-proxy-policy.sh'; \
                 /bin/echo {enc} | /usr/bin/base64 -D | /bin/sh -s -- Enable {domain} {srv}; exit 0",
                dir = "/Library/Application Support/ClodHelper",
            )
        }
        None => format!("/bin/echo {enc} | /usr/bin/base64 -D | /bin/sh -s -- Disable {domain}; exit 0"),
    };
    let apple = format!(
        "do shell script \"{shell}\" with prompt \"Clod Helper закрепляет прокси в браузере.\" with administrator privileges"
    );
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &apple])
        .output()
        .map_err(|e| format!("Не удалось запросить права администратора: {e}"))?;
    if String::from_utf8_lossy(&out.stderr).contains("-128") {
        return Err("Запрос пароля отменён".into());
    }
    let r = parse(&String::from_utf8_lossy(&out.stdout))?;
    // Не верим выводу root-процесса на слово - перечитываем фактическое состояние.
    let real = status(domain)?;
    if server.is_some() && !real.configured {
        return Err("Не удалось подтвердить политику браузера".into());
    }
    Ok(BrowserPolicyStatus { notice: r.notice, ..real })
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn policy_domain_known(domain: &str) -> Option<()> {
    matches!(
        domain,
        "com.google.Chrome" | "com.brave.Browser" | "com.microsoft.Edge" | "org.chromium.Chromium" | FIREFOX
    )
    .then_some(())
}

/// Windows: ключ политик браузера в HKLM (те же, что у прежнего скрипта
/// browser-proxy-policy.ps1).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn policy_key(domain: &str) -> Option<&'static str> {
    Some(match domain {
        "com.google.Chrome" => r"SOFTWARE\Policies\Google\Chrome",
        "com.brave.Browser" => r"SOFTWARE\Policies\BraveSoftware\Brave",
        "com.microsoft.Edge" => r"SOFTWARE\Policies\Microsoft\Edge",
        "org.chromium.Chromium" => r"SOFTWARE\Policies\Chromium",
        FIREFOX => FF_KEY,
        _ => return None,
    })
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const OWNER_KEY: &str = r"SOFTWARE\ClodHelper\BrowserProxyPolicy";
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const WEBRTC: &str = "disable_non_proxied_udp";
/// Отдельные политики прокси прежних версий: ProxySettings их перекрывает,
/// поэтому любая из них - признак чужой настройки.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const LEGACY_PROXY: [&str; 5] = ["ProxyMode", "ProxyServerMode", "ProxyServer", "ProxyPacUrl", "ProxyBypassList"];
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const FOREIGN: &str = "У браузера уже есть чужая политика прокси - Clod Helper её не меняет.";

/// Значение ProxySettings, которое пишет Helper (байт в байт как прежний скрипт).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn proxy_settings(server: &str) -> String {
    if let Some(url) = server.strip_prefix("pac:") {
        return format!(r#"{{"ProxyMode":"pac_script","ProxyPacUrl":"{url}"}}"#);
    }
    format!(r#"{{"ProxyMode":"fixed_servers","ProxyServer":"{server}","ProxyBypassList":"<local>"}}"#)
}

/// Исходное значение, которое Helper вправе заменить и потом вернуть:
/// ProxySettings - нет или пустая строка, WebRtcIPHandling - нет или уже наш.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn original_ok(v: &RegValue, proxy_settings: bool) -> bool {
    match v {
        RegValue::Absent => true,
        RegValue::Str(s) => s == if proxy_settings { "" } else { WEBRTC },
        RegValue::Other(_) => false,
    }
}

/// Запись владения: (вход моста, исходный ProxySettings, исходный
/// WebRtcIPHandling); None - записи нет.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn owned(owner: &RegValue) -> Result<Option<(String, RegValue, RegValue)>, String> {
    let damaged = || "Запись владения политикой браузера повреждена; политика не изменена.".to_string();
    match owner {
        RegValue::Absent => Ok(None),
        RegValue::Other(_) => Err(damaged()),
        RegValue::Str(json) => {
            let v: serde_json::Value = serde_json::from_str(json).map_err(|_| damaged())?;
            let server = v["server"].as_str().unwrap_or_default().to_string();
            let orig_proxy = RegValue::from_backup(&v["original"]["ProxySettings"]).ok_or_else(damaged)?;
            let orig_webrtc = RegValue::from_backup(&v["original"]["WebRtcIPHandling"]).ok_or_else(damaged)?;
            // Из повреждённой записи никогда не восстанавливаем произвольное.
            if v["owner"] != "ClodHelper"
                || v["version"].as_i64() != Some(1)
                || valid_server(&server).is_err()
                || !original_ok(&orig_proxy, true)
                || !original_ok(&orig_webrtc, false)
            {
                return Err(damaged());
            }
            Ok(Some((server, orig_proxy, orig_webrtc)))
        }
    }
}

/// Состояние по значениям реестра - те же правила, что Get-BrowserPolicyStatus
/// прежнего browser-proxy-policy.ps1.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn status_from(proxy: &RegValue, webrtc: &RegValue, legacy: bool, owner: &RegValue) -> Result<BrowserPolicyStatus, String> {
    let state = owned(owner)?;
    // PAC («Сайты» в этом браузере) WebRTC не трогает - наше там значение
    // исходное; «весь трафик» - запрет UDP мимо прокси (как в скрипте).
    let ours = state.as_ref().is_some_and(|(server, _, ow)| {
        proxy.is_str(&proxy_settings(server)) && if server == PAC_SERVER { webrtc == ow } else { webrtc.is_str(WEBRTC) }
    });
    let conflict = if legacy {
        Some(FOREIGN.to_string())
    } else {
        match &state {
            None if !original_ok(proxy, true) || !original_ok(webrtc, false) => Some(FOREIGN.to_string()),
            Some((_, op, ow)) if !ours && !(proxy == op && webrtc == ow) => {
                Some("Политика прокси браузера изменена вне Clod Helper. Она сохранена без изменений.".to_string())
            }
            _ => None,
        }
    };
    Ok(BrowserPolicyStatus {
        configured: ours && !legacy,
        managed: state.is_some(),
        conflict,
        auto_restore: false,
        server: state.map(|(server, _, _)| server).unwrap_or_default(),
        notice: None,
    })
}

/// Windows: политика HKLM читается без прав администратора - прямо из
/// реестра (PowerShell стоил бы секунды на каждое открытие окна).
#[cfg(target_os = "windows")]
pub fn status(domain: &str) -> Result<BrowserPolicyStatus, String> {
    status_in(&crate::win::HiveStore::machine(), domain)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn status_in(store: &dyn RegStore, domain: &str) -> Result<BrowserPolicyStatus, String> {
    if domain == FIREFOX {
        return ff_status_in(store);
    }
    let key = policy_key(domain).ok_or_else(|| "Неизвестный браузер".to_string())?;
    let legacy = LEGACY_PROXY.iter().any(|name| store.read(key, name).exists());
    status_from(
        &store.read(key, "ProxySettings"),
        &store.read(key, "WebRtcIPHandling"),
        legacy,
        &store.read(OWNER_KEY, domain),
    )
}

/// Запись политики (в elevated-процессе) - перенос прежнего
/// browser-proxy-policy.ps1 шаг в шаг, с теми же текстами: сначала снять с
/// `disable`, потом поставить `enable`. Итог - состояние последнего браузера;
/// вызывающий перечитывает каждый сам.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn apply(
    store: &dyn RegStore,
    enable: &[String],
    disable: &[String],
    server: &str,
) -> Result<BrowserPolicyStatus, String> {
    let mut last = BrowserPolicyStatus::default();
    for domain in disable {
        last = disable_one(store, domain)?;
    }
    for domain in enable {
        last = enable_one(store, domain, server)?;
    }
    Ok(last)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn enable_one(store: &dyn RegStore, domain: &str, server: &str) -> Result<BrowserPolicyStatus, String> {
    if valid_server(server).is_err() {
        return Err("Ожидался вход моста 127.0.0.1:порт или PAC моста.".into());
    }
    if domain == FIREFOX {
        return ff_enable(store, server);
    }
    if let Some(conflict) = status_in(store, domain)?.conflict {
        return Err(conflict);
    }
    let key = policy_key(domain).ok_or_else(|| "Неизвестный браузер".to_string())?;
    let proxy = store.read(key, "ProxySettings");
    let webrtc = store.read(key, "WebRtcIPHandling");
    let state = owned(&store.read(OWNER_KEY, domain))?;
    let original_webrtc = match state {
        Some((ref saved, _, ref ow)) if saved == server => ow.clone(),
        _ => {
            // Новый вход моста у той же записи - исходные значения прежние.
            let (op, ow) = match state {
                Some((_, op, ow)) => (op, ow),
                None => (proxy.clone(), webrtc.clone()),
            };
            let record = serde_json::json!({
                "owner": "ClodHelper",
                "version": 1,
                "server": server,
                "original": {"ProxySettings": op.backup_json(), "WebRtcIPHandling": ow.backup_json()},
            })
            .to_string();
            // Сначала запись владения, потом политика - сбой записи восстановим.
            store.write_str(OWNER_KEY, domain, &record)?;
            if store.read(OWNER_KEY, domain) != RegValue::Str(record) {
                return Err("Не удалось сохранить запись владения. Политика браузера не изменена.".into());
            }
            ow
        }
    };
    // Кто-то изменил политику между проверкой и записью - не перетираем.
    if store.read(key, "ProxySettings") != proxy || store.read(key, "WebRtcIPHandling") != webrtc {
        return Err("Политика браузера изменилась во время настройки. Проверьте её перед повторной попыткой.".into());
    }
    store.write_str(key, "ProxySettings", &proxy_settings(server))?;
    let pac = server == PAC_SERVER;
    if pac {
        // PAC: WebRTC - как было до Clod Helper (переход с «весь трафик» тоже).
        store.restore(key, "WebRtcIPHandling", &original_webrtc)?;
    } else {
        store.write_str(key, "WebRtcIPHandling", WEBRTC)?;
    }
    let mut status = status_in(store, domain)?;
    if !status.configured {
        return Err("Не удалось подтвердить политику браузера. Запись владения сохранена.".into());
    }
    status.notice = Some(if pac {
        "Готово. Перезапустите браузер - сайты из списка пойдут через прокси.".into()
    } else {
        "Готово. Перезапустите браузер - дальше он всегда идёт через мост.".into()
    });
    Ok(status)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn disable_one(store: &dyn RegStore, domain: &str) -> Result<BrowserPolicyStatus, String> {
    if domain == FIREFOX {
        return ff_disable(store);
    }
    let key = policy_key(domain).ok_or_else(|| "Неизвестный браузер".to_string())?;
    let Some((server, orig_proxy, orig_webrtc)) = owned(&store.read(OWNER_KEY, domain))? else {
        return status_in(store, domain);
    };
    let mut changed_externally = false;
    for (name, ours, original) in [
        ("ProxySettings", proxy_settings(&server), orig_proxy),
        ("WebRtcIPHandling", WEBRTC.to_string(), orig_webrtc),
    ] {
        let current = store.read(key, name);
        if current.is_str(&ours) {
            store.restore(key, name, &original)?;
            if store.read(key, name) != original {
                return Err("Не удалось восстановить политику браузера. Запись владения сохранена.".into());
            }
        } else if current != original {
            // Значение изменено вне Helper и принадлежит тому, кто его записал.
            changed_externally = true;
        }
    }
    store.remove_key_if_empty(key)?;
    store.remove(OWNER_KEY, domain)?;
    if owned(&store.read(OWNER_KEY, domain))?.is_some() {
        return Err("Не удалось удалить запись владения политикой браузера.".into());
    }
    let mut status = status_in(store, domain)?;
    status.notice = Some(if changed_externally {
        "Политика изменена вне Clod Helper и сохранена без изменений. Перезапустите браузер.".into()
    } else {
        "Политика снята. Перезапустите браузер.".into()
    });
    Ok(status)
}

// ── Firefox на Windows: HKLM\SOFTWARE\Policies\Mozilla\Firefox, значение
// Preferences (REG_SZ, JSON). Запись владения - та же, что у Chromium
// (OWNER_KEY, имя = домен), с исходным значением Preferences.

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const FF_KEY: &str = r"SOFTWARE\Policies\Mozilla\Firefox";
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const FF_VALUE: &str = "Preferences";
/// Политика Proxy (своя у Firefox): если её кто-то задал - это чужая настройка.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const FF_PROXY_KEY: &str = r"SOFTWARE\Policies\Mozilla\Firefox\Proxy";
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const FF_PROXY_NAMES: [&str; 6] = ["Mode", "Locked", "HTTPProxy", "SSLProxy", "AutoConfigURL", "UseHTTPProxyForAllProtocols"];

/// Запись владения Firefox: (вход моста, исходный Preferences).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn ff_owned(owner: &RegValue) -> Result<Option<(String, RegValue)>, String> {
    let damaged = || "Запись владения политикой браузера повреждена; политика не изменена.".to_string();
    match owner {
        RegValue::Absent => Ok(None),
        RegValue::Other(_) => Err(damaged()),
        RegValue::Str(json) => {
            let v: serde_json::Value = serde_json::from_str(json).map_err(|_| damaged())?;
            let server = v["server"].as_str().unwrap_or_default().to_string();
            let original = RegValue::from_backup(&v["original"][FF_VALUE]).ok_or_else(damaged)?;
            if v["owner"] != "ClodHelper" || v["version"].as_i64() != Some(1) || valid_server(&server).is_err() || !original_ok(&original, true) {
                return Err(damaged());
            }
            Ok(Some((server, original)))
        }
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn ff_status_in(store: &dyn RegStore) -> Result<BrowserPolicyStatus, String> {
    let legacy = FF_PROXY_NAMES.iter().any(|name| store.read(FF_PROXY_KEY, name).exists());
    let prefs = store.read(FF_KEY, FF_VALUE);
    let state = ff_owned(&store.read(OWNER_KEY, FIREFOX))?;
    let ours = state.as_ref().is_some_and(|(server, _)| prefs.is_str(&firefox_prefs(server)));
    let conflict = if legacy {
        Some(FOREIGN.to_string())
    } else {
        match &state {
            None if !original_ok(&prefs, true) => Some(FOREIGN.to_string()),
            Some((_, original)) if !ours && prefs != *original => {
                Some("Политика прокси браузера изменена вне Clod Helper. Она сохранена без изменений.".to_string())
            }
            _ => None,
        }
    };
    Ok(BrowserPolicyStatus {
        configured: ours && !legacy,
        managed: state.is_some(),
        conflict,
        auto_restore: false,
        server: state.map(|(server, _)| server).unwrap_or_default(),
        notice: None,
    })
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn ff_enable(store: &dyn RegStore, server: &str) -> Result<BrowserPolicyStatus, String> {
    if let Some(conflict) = ff_status_in(store)?.conflict {
        return Err(conflict);
    }
    let prefs = store.read(FF_KEY, FF_VALUE);
    let state = ff_owned(&store.read(OWNER_KEY, FIREFOX))?;
    if state.as_ref().map(|(saved, _)| saved.as_str()) != Some(server) {
        // Новый вход моста у той же записи - исходное значение прежнее.
        let original = state.map(|(_, o)| o).unwrap_or_else(|| prefs.clone());
        let record = serde_json::json!({
            "owner": "ClodHelper",
            "version": 1,
            "server": server,
            "original": {FF_VALUE: original.backup_json()},
        })
        .to_string();
        // Сначала запись владения, потом политика - сбой записи восстановим.
        store.write_str(OWNER_KEY, FIREFOX, &record)?;
        if store.read(OWNER_KEY, FIREFOX) != RegValue::Str(record) {
            return Err("Не удалось сохранить запись владения. Политика браузера не изменена.".into());
        }
    }
    if store.read(FF_KEY, FF_VALUE) != prefs {
        return Err("Политика браузера изменилась во время настройки. Проверьте её перед повторной попыткой.".into());
    }
    store.write_str(FF_KEY, FF_VALUE, &firefox_prefs(server))?;
    let mut status = ff_status_in(store)?;
    if !status.configured {
        return Err("Не удалось подтвердить политику браузера. Запись владения сохранена.".into());
    }
    status.notice = Some(if server == PAC_SERVER {
        "Готово. Перезапустите Firefox - сайты из списка пойдут через прокси.".into()
    } else {
        "Готово. Перезапустите Firefox - дальше он всегда идёт через мост.".into()
    });
    Ok(status)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn ff_disable(store: &dyn RegStore) -> Result<BrowserPolicyStatus, String> {
    let Some((server, original)) = ff_owned(&store.read(OWNER_KEY, FIREFOX))? else {
        return ff_status_in(store);
    };
    let current = store.read(FF_KEY, FF_VALUE);
    let mut changed_externally = false;
    if current.is_str(&firefox_prefs(&server)) {
        store.restore(FF_KEY, FF_VALUE, &original)?;
        if store.read(FF_KEY, FF_VALUE) != original {
            return Err("Не удалось восстановить политику браузера. Запись владения сохранена.".into());
        }
    } else if current != original {
        changed_externally = true;
    }
    store.remove_key_if_empty(FF_KEY)?;
    store.remove_key_if_empty(r"SOFTWARE\Policies\Mozilla")?;
    store.remove(OWNER_KEY, FIREFOX)?;
    if ff_owned(&store.read(OWNER_KEY, FIREFOX))?.is_some() {
        return Err("Не удалось удалить запись владения политикой браузера.".into());
    }
    let mut status = ff_status_in(store)?;
    status.notice = Some(if changed_externally {
        "Политика изменена вне Clod Helper и сохранена без изменений. Перезапустите Firefox.".into()
    } else {
        "Политика снята. Перезапустите Firefox.".into()
    });
    Ok(status)
}

/// Windows: «Сайты» (PAC моста) - включить одним браузерам и снять с других
/// за ОДНО окно UAC. Проверяет фактический результат по реестру.
#[cfg(target_os = "windows")]
pub fn apply_pac(enable: &[&str], disable: &[&str]) -> Result<(), String> {
    if enable.is_empty() && disable.is_empty() {
        return Ok(());
    }
    if enable.iter().chain(disable).any(|d| policy_domain_known(d).is_none()) {
        return Err("Неизвестный браузер".into());
    }
    let request = crate::elevate::Request::BrowserPolicy {
        enable: enable.iter().map(|d| d.to_string()).collect(),
        disable: disable.iter().map(|d| d.to_string()).collect(),
        server: PAC_SERVER.to_string(),
    };
    let outcome = crate::elevate::run("browser-policy", &request)?;
    if outcome.cancelled {
        return Err("Запрос прав администратора отменён".into());
    }
    let payload = outcome
        .result
        .ok_or_else(|| "Не удалось изменить политику браузера с правами администратора".to_string())?;
    // Ошибку скрипта показываем как есть, но верим только реестру.
    let script_err = parse(&payload).err();
    for d in enable {
        let st = status(d)?;
        if !(st.configured && st.server == PAC_SERVER) {
            return Err(script_err.unwrap_or_else(|| "Не удалось подтвердить политику браузера".into()));
        }
    }
    for d in disable {
        if status(d)?.managed {
            return Err(script_err.unwrap_or_else(|| "Не удалось снять политику браузера".into()));
        }
    }
    Ok(())
}

/// macOS: «Сайты только в выбранных браузерах» - PAC моста политикой
/// одним браузерам и снятие с других за ОДНО окно пароля. Результат
/// проверяется по фактическим Managed Preferences, а не по выводу root.
#[cfg(target_os = "macos")]
pub fn apply_pac(enable: &[&str], disable: &[&str]) -> Result<(), String> {
    use base64::Engine;
    if enable.is_empty() && disable.is_empty() {
        return Ok(());
    }
    if enable.iter().chain(disable).any(|d| policy_domain_known(d).is_none()) {
        return Err("Неизвестный браузер".into());
    }
    let enc = base64::engine::general_purpose::STANDARD.encode(SCRIPT);
    // Домены - из белого списка, сервер - константа: в shell ничего чужого.
    let mut shell = String::new();
    if !enable.is_empty() {
        shell.push_str(&format!(
            "/bin/mkdir -p '{dir}' && /usr/sbin/chown root:wheel '{dir}' && /bin/chmod 755 '{dir}' && \
             /bin/echo {enc} | /usr/bin/base64 -D > '{dir}/browser-proxy-policy.sh'; ",
            dir = "/Library/Application Support/ClodHelper",
        ));
    }
    for d in enable {
        shell.push_str(&format!("/bin/echo {enc} | /usr/bin/base64 -D | /bin/sh -s -- Enable {d} {PAC_SERVER} >/dev/null; "));
    }
    for d in disable {
        shell.push_str(&format!("/bin/echo {enc} | /usr/bin/base64 -D | /bin/sh -s -- Disable {d} >/dev/null; "));
    }
    shell.push_str("exit 0");
    let apple = format!(
        "do shell script \"{shell}\" with prompt \"Clod Helper настраивает сайты в выбранных браузерах.\" with administrator privileges"
    );
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &apple])
        .output()
        .map_err(|e| format!("Не удалось запросить права администратора: {e}"))?;
    if String::from_utf8_lossy(&out.stderr).contains("-128") {
        return Err("Запрос пароля отменён".into());
    }
    for d in enable {
        let st = status(d)?;
        if !(st.configured && st.server == PAC_SERVER) {
            return Err(st.conflict.unwrap_or_else(|| "Не удалось подтвердить политику браузера".into()));
        }
    }
    for d in disable {
        if status(d)?.managed {
            return Err("Не удалось снять политику браузера".into());
        }
    }
    Ok(())
}

/// Windows: включить/снять одним окном UAC. Прежние значения политики
/// хранятся в записи владения (HKLM) и возвращаются при снятии.
#[cfg(target_os = "windows")]
pub fn set(domain: &str, server: Option<&str>) -> Result<BrowserPolicyStatus, String> {
    if policy_domain_known(domain).is_none() {
        return Err("Неизвестный браузер".into());
    }
    let request = match server {
        Some(srv) => {
            valid_server(srv)?;
            crate::elevate::Request::BrowserPolicy {
                enable: vec![domain.to_string()],
                disable: Vec::new(),
                server: srv.to_string(),
            }
        }
        None => crate::elevate::Request::BrowserPolicy {
            enable: Vec::new(),
            disable: vec![domain.to_string()],
            server: String::new(),
        },
    };
    let outcome = crate::elevate::run("browser-policy", &request)?;
    if outcome.cancelled {
        return Err("Запрос прав администратора отменён".into());
    }
    let payload = outcome
        .result
        .ok_or_else(|| "Не удалось изменить политику браузера с правами администратора".to_string())?;
    let r = parse(&payload)?;
    // Не верим выводу elevated-процесса - перечитываем фактическое состояние.
    let real = status(domain)?;
    if server.is_some() && !real.configured {
        return Err("Не удалось подтвердить политику браузера".into());
    }
    if server.is_none() && real.managed {
        return Err("Не удалось снять политику браузера".into());
    }
    Ok(BrowserPolicyStatus { notice: r.notice, ..real })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Linux: политик браузеров нет - домена нет ни у кого.
    fn want(domain: &'static str) -> Option<&'static str> {
        (!cfg!(target_os = "linux")).then_some(domain)
    }

    #[test]
    fn domains_and_parse() {
        assert_eq!(policy_domain("/Applications/Google Chrome.app"), want("com.google.Chrome"));
        assert_eq!(policy_domain("/Applications/Telegram.app"), None);
        let ok = r#"{"ok":true,"status":{"configured":true,"managed":true,"conflict":null,"auto_restore":true,"server":"127.0.0.1:8890","notice":null},"error":null}"#;
        assert!(parse(ok).unwrap().configured);
        assert!(parse(r#"{"ok":false,"status":null,"error":"x"}"#).is_err());
    }

    #[test]
    fn windows_browsers_by_exe() {
        let d = policy_domain;
        assert_eq!(d("C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"), want("com.google.Chrome"));
        assert_eq!(d("C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe"), want("com.microsoft.Edge"));
        assert_eq!(
            d("C:\\Program Files\\BraveSoftware\\Brave-Browser\\Application\\brave.exe"),
            want("com.brave.Browser")
        );
        assert_eq!(d("C:\\Users\\u\\AppData\\Local\\Chromium\\Application\\CHROME.EXE"), want("org.chromium.Chromium"));
        assert_eq!(d("C:\\Program Files\\Mozilla Firefox\\firefox.exe"), want(FIREFOX));
        assert_eq!(d("/Applications/Firefox.app"), want(FIREFOX));
        assert_eq!(d("D:\\Telegram Desktop\\Telegram.exe"), None);
    }

    /// Firefox: строка политики Preferences - и прокси для HTTPS, и WebRTC,
    /// всё закреплено. Тот же текст собирает скрипт macOS (ff_json).
    #[test]
    fn firefox_prefs_lock_http_https_and_webrtc() {
        let v: serde_json::Value = serde_json::from_str(&firefox_prefs("127.0.0.1:8889")).unwrap();
        let o = v.as_object().unwrap();
        assert!(o.values().all(|x| x["Status"] == "locked"));
        assert_eq!(v["network.proxy.type"]["Value"], 1);
        assert_eq!(v["network.proxy.ssl"]["Value"], "127.0.0.1");
        assert_eq!(v["network.proxy.ssl_port"]["Value"], 8889);
        assert_eq!(v["network.proxy.http_port"]["Value"], 8889);
        assert_eq!(v["media.peerconnection.ice.proxy_only_if_behind_proxy"]["Value"], true);
        let pac: serde_json::Value = serde_json::from_str(&firefox_prefs(PAC_SERVER)).unwrap();
        assert_eq!(pac["network.proxy.type"]["Value"], 2);
        assert_eq!(pac["network.proxy.autoconfig_url"]["Value"], "http://127.0.0.1:8887/proxy.pac");
        // Скрипт macOS собирает ту же строку байт в байт.
        let script = include_str!("../resources/browser-proxy-policy.sh");
        let expected = firefox_prefs("127.0.0.1:8889").replace("8889", "%s");
        assert!(script.contains(&expected), "ff_json в скрипте разошёлся с firefox_prefs");
    }

    #[test]
    fn firefox_enable_disable_in_registry() {
        use crate::regval::mem::MemReg;
        let reg = MemReg::default();
        let st = ff_status_in(&reg).unwrap();
        assert!(!st.configured && !st.managed && st.conflict.is_none());

        let st = apply(&reg, &[FIREFOX.into()], &[], "127.0.0.1:8889").unwrap();
        assert!(st.configured && st.managed);
        assert_eq!(st.server, "127.0.0.1:8889");
        assert!(reg.read(FF_KEY, FF_VALUE).is_str(&firefox_prefs("127.0.0.1:8889")));
        assert!(status_in(&reg, FIREFOX).unwrap().configured);

        // Другой вход моста - та же запись, исходное значение прежнее.
        assert!(apply(&reg, &[FIREFOX.into()], &[], "127.0.0.1:8890").unwrap().configured);

        let st = apply(&reg, &[], &[FIREFOX.into()], "").unwrap();
        assert!(!st.configured && !st.managed);
        assert_eq!(reg.read(FF_KEY, FF_VALUE), RegValue::Absent);
        assert_eq!(reg.read(OWNER_KEY, FIREFOX), RegValue::Absent);
    }

    #[test]
    fn firefox_foreign_policy_is_left_alone() {
        use crate::regval::mem::MemReg;
        // Чужие Preferences - не трогаем.
        let reg = MemReg::default();
        reg.set(FF_KEY, FF_VALUE, RegValue::Str(r#"{"browser.startup.homepage":"x"}"#.into()));
        assert_eq!(ff_status_in(&reg).unwrap().conflict.as_deref(), Some(FOREIGN));
        assert_eq!(apply(&reg, &[FIREFOX.into()], &[], "127.0.0.1:8889").unwrap_err(), FOREIGN);
        assert!(reg.read(FF_KEY, FF_VALUE).is_str(r#"{"browser.startup.homepage":"x"}"#));
        // Своя политика Proxy у Firefox - тоже чужая настройка.
        let reg = MemReg::default();
        reg.set(FF_PROXY_KEY, "Mode", RegValue::Str("system".into()));
        assert_eq!(apply(&reg, &[FIREFOX.into()], &[], "127.0.0.1:8889").unwrap_err(), FOREIGN);
        // Нашу строку поменяли вне программы - снятие её не трогает.
        let reg = MemReg::default();
        apply(&reg, &[FIREFOX.into()], &[], "127.0.0.1:8889").unwrap();
        reg.set(FF_KEY, FF_VALUE, RegValue::Str("{}".into()));
        let st = apply(&reg, &[], &[FIREFOX.into()], "").unwrap();
        assert!(st.notice.unwrap().contains("вне Clod Helper"));
        assert!(reg.read(FF_KEY, FF_VALUE).is_str("{}"));
    }

    /// Статус из реестра - те же случаи, что были в tests/browser-proxy-policy.Tests.ps1.
    #[test]
    fn registry_status_matches_policy_script_rules() {
        use RegValue::{Absent, Other, Str};
        let s = |v: &str| Str(v.to_string());
        let ours = proxy_settings("127.0.0.1:8890");
        let owner = |proxy: &str, webrtc: &str| {
            s(&format!(
                r#"{{"owner":"ClodHelper","version":1,"server":"127.0.0.1:8890","original":{{"ProxySettings":{proxy},"WebRtcIPHandling":{webrtc}}}}}"#
            ))
        };
        let absent = r#"{"exists":false,"kind":null,"data":null}"#;
        let empty = r#"{"exists":true,"kind":"String","data":""}"#;
        let ours_webrtc = r#"{"exists":true,"kind":"String","data":"disable_non_proxied_udp"}"#;

        let st = status_from(&Absent, &Absent, false, &Absent).unwrap();
        assert!(!st.configured && !st.managed && st.conflict.is_none() && st.server.is_empty());

        let st = status_from(&s(&ours), &s(WEBRTC), false, &owner(absent, absent)).unwrap();
        assert!(st.configured && st.managed && st.conflict.is_none());
        assert_eq!(st.server, "127.0.0.1:8890");
        assert_eq!(ours, r#"{"ProxyMode":"fixed_servers","ProxyServer":"127.0.0.1:8890","ProxyBypassList":"<local>"}"#);

        // Чужое - конфликт: прокси, старые политики, WebRTC с другим значением.
        assert_eq!(status_from(&s(r#"{"ProxyMode":"direct"}"#), &Absent, false, &Absent).unwrap().conflict.as_deref(), Some(FOREIGN));
        assert_eq!(status_from(&Absent, &Absent, true, &Absent).unwrap().conflict.as_deref(), Some(FOREIGN));
        assert_eq!(status_from(&Absent, &s("default"), false, &Absent).unwrap().conflict.as_deref(), Some(FOREIGN));
        assert!(status_from(&Other("DWord".into()), &Absent, false, &Absent).unwrap().conflict.is_some());
        // Заменимые исходные значения - не конфликт.
        assert!(status_from(&s(""), &s(WEBRTC), false, &Absent).unwrap().conflict.is_none());
        // Старая политика рядом с нашей - не «настроено».
        let st = status_from(&s(&ours), &s(WEBRTC), true, &owner(absent, absent)).unwrap();
        assert!(!st.configured && st.conflict.is_some());

        // Изменено вне Helper - конфликт; вернулось к исходному - нет.
        let changed = status_from(&s(r#"{"ProxyMode":"direct"}"#), &s(WEBRTC), false, &owner(absent, absent)).unwrap();
        assert!(changed.conflict.unwrap().contains("изменена вне"));
        assert!(status_from(&s(""), &s(WEBRTC), false, &owner(empty, ours_webrtc)).unwrap().conflict.is_none());

        // Повреждённая запись владения никогда не принимается.
        for bad in [
            s("{"),
            s(r#"{"owner":"ClodHelper","version":1,"server":"10.0.0.1:8890","original":{"ProxySettings":{"exists":false},"WebRtcIPHandling":{"exists":false}}}"#),
            owner(r#"{"exists":true,"kind":"String","data":"{\"ProxyMode\":\"direct\"}"}"#, absent),
            owner(absent, r#"{"exists":true,"kind":"String","data":"default"}"#),
            Other("DWord".into()),
        ] {
            assert!(status_from(&Absent, &Absent, false, &bad).unwrap_err().contains("повреждена"));
        }
    }

    #[test]
    fn server_must_be_local_bridge() {
        assert!(valid_server("127.0.0.1:8890").is_ok());
        assert!(valid_server("127.0.0.1:8892").is_ok());
        for bad in ["127.0.0.1:", "127.0.0.1:0", "127.0.0.1:99999", "10.0.0.1:8890", "127.0.0.1:8890 -Action Disable"] {
            assert!(valid_server(bad).is_err(), "{bad}");
        }
        assert!(valid_server(PAC_SERVER).is_ok());
        for bad in ["pac:http://evil.example/proxy.pac", "pac:http://127.0.0.1:8887/proxy.pac -Action Disable"] {
            assert!(valid_server(bad).is_err(), "{bad}");
        }
    }

    /// PAC-режим: та же логика, что в скрипте - WebRTC остаётся исходным.
    #[test]
    fn pac_policy_status() {
        use RegValue::{Absent, Str};
        let pac = proxy_settings(PAC_SERVER);
        assert_eq!(pac, r#"{"ProxyMode":"pac_script","ProxyPacUrl":"http://127.0.0.1:8887/proxy.pac"}"#);
        let owner = Str(format!(
            r#"{{"owner":"ClodHelper","version":1,"server":"{PAC_SERVER}","original":{{"ProxySettings":{{"exists":false,"kind":null,"data":null}},"WebRtcIPHandling":{{"exists":false,"kind":null,"data":null}}}}}}"#
        ));
        let st = status_from(&Str(pac.clone()), &Absent, false, &owner).unwrap();
        assert!(st.configured && st.conflict.is_none());
        assert_eq!(st.server, PAC_SERVER);
        // Наш WebRTC-запрет при PAC - не «настроено» (так не должно остаться).
        assert!(!status_from(&Str(pac), &Str(WEBRTC.into()), false, &owner).unwrap().configured);
    }

    /// Живой статус: cargo test live_browser_policy -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_browser_policy() {
        println!("chrome policy → {:?}", status("com.google.Chrome"));
    }

    /// Запись политики - те же случаи, что были в tests/browser-proxy-policy.Tests.ps1.
    mod apply_rules {
        use super::super::*;
        use crate::regval::mem::MemReg;

        const CHROME: &str = "com.google.Chrome";
        const KEY: &str = r"SOFTWARE\Policies\Google\Chrome";
        const EDGE_KEY: &str = r"SOFTWARE\Policies\Microsoft\Edge";

        fn s(v: &str) -> RegValue {
            RegValue::Str(v.into())
        }
        fn on(r: &MemReg, domain: &str, server: &str) -> Result<BrowserPolicyStatus, String> {
            apply(r, &[domain.to_string()], &[], server)
        }
        fn off(r: &MemReg, domain: &str) -> Result<BrowserPolicyStatus, String> {
            apply(r, &[], &[domain.to_string()], "")
        }

        #[test]
        fn enable_and_disable_restore_the_original() {
            let r = MemReg::default();
            let st = status_in(&r, CHROME).unwrap();
            assert!(!st.configured && st.conflict.is_none());
            let st = on(&r, CHROME, "127.0.0.1:8890").unwrap();
            assert!(st.configured && st.server == "127.0.0.1:8890");
            assert!(st.notice.unwrap().contains("Перезапустите браузер"));
            assert_eq!(r.read(KEY, "ProxySettings"), s(&proxy_settings("127.0.0.1:8890")));
            assert_eq!(r.read(KEY, "WebRtcIPHandling"), s(WEBRTC), "WebRTC cannot bypass the proxy");
            assert_eq!(r.writes.borrow()[0], format!("{OWNER_KEY}|{CHROME}"), "Ownership backup first");
            let st = off(&r, CHROME).unwrap();
            assert!(!st.configured && !st.managed);
            assert!(r.values.borrow().is_empty(), "Absent values are restored as absent");
            assert!(r.writes.borrow().contains(&format!("prune:{KEY}")), "An empty policy key is pruned");

            let r = MemReg::default();
            r.set(KEY, "ProxySettings", s(""));
            r.set(KEY, "WebRtcIPHandling", s(WEBRTC));
            r.set(KEY, "HomepageLocation", s("https://example.com"));
            on(&r, CHROME, "127.0.0.1:8890").unwrap();
            off(&r, CHROME).unwrap();
            assert_eq!(r.read(KEY, "ProxySettings"), s(""), "An empty original ProxySettings is restored");
            assert_eq!(r.read(KEY, "WebRtcIPHandling"), s(WEBRTC), "An existing WebRTC value is kept");
            assert_eq!(r.read(KEY, "HomepageLocation"), s("https://example.com"), "Unrelated policies are untouched");
        }

        #[test]
        fn foreign_policies_are_conflicts() {
            let r = MemReg::default();
            r.set(KEY, "ProxySettings", s(r#"{"ProxyMode":"pac_script","ProxyPacUrl":"https://corp/proxy.pac"}"#));
            assert!(status_in(&r, CHROME).unwrap().conflict.unwrap().contains("чужая политика"));
            assert!(on(&r, CHROME, "127.0.0.1:8890").unwrap_err().contains("чужая политика"));
            assert!(r.writes.borrow().is_empty(), "A conflict writes nothing");
            for (name, value) in [("ProxyServer", "10.0.0.1:3128"), ("WebRtcIPHandling", "default")] {
                let r = MemReg::default();
                r.set(KEY, name, s(value));
                assert!(status_in(&r, CHROME).unwrap().conflict.unwrap().contains("чужая политика"), "{name}");
            }
        }

        #[test]
        fn external_edits_and_listener_switch() {
            let r = MemReg::default();
            on(&r, CHROME, "127.0.0.1:8890").unwrap();
            r.set(KEY, "ProxySettings", s(r#"{"ProxyMode":"direct"}"#));
            assert!(status_in(&r, CHROME).unwrap().conflict.unwrap().contains("изменена вне"));
            let st = off(&r, CHROME).unwrap();
            assert_eq!(r.read(KEY, "ProxySettings"), s(r#"{"ProxyMode":"direct"}"#), "External edit is preserved");
            assert_eq!(r.read(KEY, "WebRtcIPHandling"), RegValue::Absent, "Our WebRTC value is still removed");
            assert!(st.notice.unwrap().contains("изменена вне"));
            assert!(!st.managed);

            let r = MemReg::default();
            on(&r, CHROME, "127.0.0.1:8890").unwrap();
            let st = on(&r, CHROME, "127.0.0.1:8892").unwrap();
            assert_eq!(st.server, "127.0.0.1:8892", "Re-enable switches the bridge listener");
            assert_eq!(r.read(KEY, "ProxySettings"), s(&proxy_settings("127.0.0.1:8892")));
            off(&r, CHROME).unwrap();
            assert!(r.values.borrow().is_empty(), "Originals survive a listener switch");
        }

        /// Политику меняют между проверкой и записью.
        #[test]
        fn intervening_writer_stops_enable() {
            struct Racing<'a>(&'a MemReg, std::cell::Cell<u32>);
            impl RegStore for Racing<'_> {
                fn read(&self, key: &str, name: &str) -> RegValue {
                    let v = self.0.read(key, name);
                    if key == OWNER_KEY && self.1.replace(self.1.get() + 1) == 1 {
                        self.0.set(KEY, "ProxySettings", RegValue::Str(r#"{"ProxyMode":"system"}"#.into()));
                    }
                    v
                }
                fn write_str(&self, k: &str, n: &str, d: &str) -> Result<(), String> {
                    self.0.write_str(k, n, d)
                }
                fn remove(&self, k: &str, n: &str) -> Result<(), String> {
                    self.0.remove(k, n)
                }
                fn remove_key_if_empty(&self, k: &str) -> Result<(), String> {
                    self.0.remove_key_if_empty(k)
                }
            }
            let r = MemReg::default();
            // Первое чтение записи владения - в проверке статуса, второе - после
            // чтения значений политики: подмена - в этот момент.
            let racing = Racing(&r, std::cell::Cell::new(0));
            let err = enable_one(&racing, CHROME, "127.0.0.1:8890").unwrap_err();
            assert!(err.contains("изменилась во время настройки"), "{err}");
            assert_eq!(r.read(KEY, "ProxySettings"), s(r#"{"ProxyMode":"system"}"#), "The intervening value is kept");
        }

        #[test]
        fn bad_servers_domains_and_records_are_refused() {
            let r = MemReg::default();
            for bad in ["10.0.0.1:8890", "127.0.0.1:0", "pac:http://evil.example/proxy.pac", "pac:http://127.0.0.1:8887/x.pac"] {
                assert!(on(&r, CHROME, bad).unwrap_err().contains("127.0.0.1:порт или PAC моста"), "{bad}");
            }
            assert!(status_in(&r, "com.example.Unknown").unwrap_err().contains("Неизвестный браузер"));
            assert!(on(&r, "com.evil.Browser", PAC_SERVER).unwrap_err().contains("Неизвестный браузер"));
            r.set(OWNER_KEY, CHROME, s(r#"{"owner":"Someone","version":1}"#));
            assert!(status_in(&r, CHROME).unwrap_err().contains("повреждена"));
            r.set(OWNER_KEY, CHROME, s(r#"{"owner":"ClodHelper","version":1,"server":"127.0.0.1:8890","original":{"ProxySettings":{"exists":true,"kind":"String","data":"{\"ProxyMode\":\"direct\"}"},"WebRtcIPHandling":{"exists":false,"kind":null,"data":null}}}"#));
            assert!(off(&r, CHROME).unwrap_err().contains("повреждена"), "A backup cannot restore an arbitrary policy");
        }

        #[test]
        fn browsers_are_independent_and_pac_keeps_webrtc() {
            let r = MemReg::default();
            on(&r, "com.microsoft.Edge", "127.0.0.1:8890").unwrap();
            assert_eq!(r.read(EDGE_KEY, "ProxySettings"), s(&proxy_settings("127.0.0.1:8890")));
            on(&r, "com.brave.Browser", "127.0.0.1:8890").unwrap();
            assert!(r.read(r"SOFTWARE\Policies\BraveSoftware\Brave", "ProxySettings").exists());
            assert!(!status_in(&r, CHROME).unwrap().configured, "Browsers are independent");

            let pac = proxy_settings(PAC_SERVER);
            let r = MemReg::default();
            let st = on(&r, CHROME, PAC_SERVER).unwrap();
            assert!(st.configured && st.server == PAC_SERVER);
            assert!(st.notice.unwrap().contains("сайты из списка"));
            assert_eq!(r.read(KEY, "ProxySettings"), s(&pac));
            assert_eq!(r.read(KEY, "WebRtcIPHandling"), RegValue::Absent, "PAC mode leaves WebRTC alone");
            off(&r, CHROME).unwrap();
            assert_eq!(r.read(KEY, "ProxySettings"), RegValue::Absent);

            let r = MemReg::default();
            r.set(KEY, "WebRtcIPHandling", s(WEBRTC));
            on(&r, CHROME, "127.0.0.1:8890").unwrap();
            on(&r, CHROME, PAC_SERVER).unwrap();
            assert_eq!(r.read(KEY, "ProxySettings"), s(&pac));
            assert_eq!(r.read(KEY, "WebRtcIPHandling"), s(WEBRTC), "Original WebRTC value is kept");
            assert!(status_in(&r, CHROME).unwrap().configured);

            let r = MemReg::default();
            on(&r, CHROME, "127.0.0.1:8890").unwrap();
            on(&r, CHROME, PAC_SERVER).unwrap();
            assert_eq!(r.read(KEY, "WebRtcIPHandling"), RegValue::Absent, "Our WebRTC restriction is removed");
            off(&r, CHROME).unwrap();
            assert_eq!(r.read(KEY, "ProxySettings"), RegValue::Absent);

            let r = MemReg::default();
            let both = ["com.google.Chrome".to_string(), "com.microsoft.Edge".to_string()];
            apply(&r, &both, &[], PAC_SERVER).unwrap();
            assert_eq!(r.read(EDGE_KEY, "ProxySettings"), s(&pac), "Apply enables Edge in the same run");
            apply(&r, &[], &["com.microsoft.Edge".to_string()], PAC_SERVER).unwrap();
            assert_eq!(r.read(EDGE_KEY, "ProxySettings"), RegValue::Absent, "Apply disables Edge");
            assert!(status_in(&r, CHROME).unwrap().configured, "Chrome keeps its policy");
        }

        /// Настоящий реестр: временная ветка HKCU, ключ браузера удаляется
        /// пустым, как в HKLM.
        #[test]
        #[cfg(target_os = "windows")]
        fn real_registry_roundtrip() {
            let prefix = format!("Software\\ClodHelperTest-{}-browser", std::process::id());
            let store = crate::win::HiveStore::under(crate::win::hkcu(), &prefix);
            let run = || {
                let st = apply(&store, &[CHROME.to_string()], &[], "127.0.0.1:8890")?;
                assert!(st.configured && st.managed);
                assert_eq!(store.read(KEY, "WebRtcIPHandling"), RegValue::Str(WEBRTC.into()));
                let st = apply(&store, &[], &[CHROME.to_string()], "")?;
                assert!(!st.managed);
                let key = crate::win::hkcu().open_subkey(format!("{prefix}\\{KEY}"));
                assert!(key.is_err(), "пустой ключ политик браузера удалён");
                Ok::<(), String>(())
            };
            let result = run();
            let _ = crate::win::hkcu().delete_subkey_all(&prefix);
            result.unwrap();
        }
    }
}
