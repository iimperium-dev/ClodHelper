//! Журнал связи: что монитор заметил (сбой и возвращение прокси, остановка
//! моста, медленный ответ, VPN). Колокольчик показывает его во вкладке
//! «Связь» (команда `connection_events`).
//!
//! Файл JSON Lines в папке данных программы: одна строка - одно событие.
//! Хранится не больше 7 дней и не больше 500 записей (обрезка при записи).
//! Запись никогда не падает и не ждёт долго: файл маленький, пишется целиком
//! во временный и подменяется. Битые строки при чтении пропускаются.
//!
//! В журнал НЕ попадает адрес прокси с логином и паролем: только метка,
//! заданная человеком, или host:port.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

/// Сколько хранить события.
pub const KEEP_SECS: u64 = 7 * 86_400;
/// Сколько записей хранить самое большее.
pub const MAX_EVENTS: usize = 500;
/// Сколько суток читать журнал при старте (весь, что хранится).
pub const KEEP_SECS_DAYS: u32 = 7;
const FILE: &str = "connection-events.jsonl";
/// Метка прокси в журнале - не длиннее.
const NAME_MAX: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    NetDown,
    NetUp,
    ProxyDown,
    ProxyUp,
    ProxySlow,
    BridgeDown,
    BridgeUp,
    BridgeRestart,
    VpnOn,
    VpnOff,
    /// Запасной путь: мост пошёл к прокси через VPN.
    RouteVpn,
    /// Запасной путь: снова напрямую.
    RouteDirect,
    /// Запасной путь: через VPN прокси отказал сам (пускает только с
    /// домашнего адреса).
    RouteRefused,
    /// VPN выключили, а напрямую прокси не отвечает.
    VpnGoneProxyDown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectionEvent {
    /// Unix-секунды.
    pub t: u64,
    pub kind: Kind,
    /// Метка прокси или host:port (без логина и пароля).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    /// Ответ прокси в мс (у proxy_slow).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<u32>,
    /// Имя VPN (у route_*): «Happ».
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn: Option<String>,
    /// Код причины от моста (у route_*): silent, tls, vpn_gone и другие.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
}

/// Логин из адреса (без пароля): «http://user:pass@h:1» -> «user».
fn login(url: &str) -> Option<&str> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let (cred, _) = rest.rsplit_once('@')?;
    let user = cred.split(':').next().unwrap_or("");
    Some(user).filter(|u| !u.is_empty())
}

/// «http://user:pass@1.2.3.4:8000/» -> «1.2.3.4:8000».
fn host_port(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    rest.trim_end_matches('/').to_string()
}

/// Имя прокси для журнала: без учётных данных и не длиннее NAME_MAX.
/// Адрес со схемой или `@` приводится к host:port; метка человека остаётся.
pub fn clean_proxy(raw: &str) -> String {
    let raw = raw.trim();
    let s = if raw.contains("://") || raw.contains('@') { host_port(raw) } else { raw.to_string() };
    s.chars().take(NAME_MAX).collect()
}

/// Как назвать прокси из ответа моста (адрес уже без пароля, но на всякий
/// случай чистим): метка человека, иначе host:port. Метки лежат по полным
/// адресам - сопоставляем по host:port.
pub fn display_name(labels: &HashMap<String, String>, url: &str) -> String {
    let key = host_port(url);
    let mut same: Vec<(&String, &String)> = labels
        .iter()
        .filter(|(u, l)| !l.trim().is_empty() && host_port(u) == key)
        .collect();
    // Один шлюз с несколькими логинами: сперва по логину (мост свой адрес
    // маскирует - тогда логина нет), иначе имя неоднозначно.
    if same.len() > 1 {
        if let Some(me) = login(url) {
            same.retain(|(u, _)| login(u) == Some(me));
        }
    }
    let label = if same.len() == 1 { Some(same[0].1.as_str()) } else { None };
    clean_proxy(label.unwrap_or(&key))
}

/// Строки файла -> события; всё, что не разобралось, пропускаем.
pub fn parse_lines(text: &str) -> Vec<ConnectionEvent> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<ConnectionEvent>(l.trim()).ok())
        .collect()
}

/// Убрать старше KEEP_SECS и оставить не больше MAX_EVENTS последних.
pub fn trim(mut events: Vec<ConnectionEvent>, now: u64) -> Vec<ConnectionEvent> {
    events.retain(|e| now.saturating_sub(e.t) <= KEEP_SECS);
    if events.len() > MAX_EVENTS {
        events.drain(..events.len() - MAX_EVENTS);
    }
    events
}

fn render(events: &[ConnectionEvent]) -> String {
    let mut out = String::new();
    for e in events {
        if let Ok(line) = serde_json::to_string(e) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

/// События за последние `days` суток (1..=30), по возрастанию времени.
pub fn select(events: Vec<ConnectionEvent>, now: u64, days: u32) -> Vec<ConnectionEvent> {
    let span = u64::from(days.clamp(1, 30)) * 86_400;
    let mut v: Vec<ConnectionEvent> = events.into_iter().filter(|e| now.saturating_sub(e.t) <= span).collect();
    v.sort_by_key(|e| e.t);
    v
}

/// Записать событие в файл `path` (чистая часть: без часов и без папки данных).
pub fn record_at(path: &Path, ev: ConnectionEvent, now: u64) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut events = parse_lines(&text);
    events.push(ev);
    let body = render(&trim(events, now));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

pub fn read_at(path: &Path, now: u64, days: u32) -> Vec<ConnectionEvent> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    select(parse_lines(&text), now, days)
}

fn log_path() -> Option<PathBuf> {
    Some(crate::settings::data_dir()?.join(FILE))
}

/// Одна запись за раз: монитор пишет из своего потока, но мало ли.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Окно для события «connection:changed» (его задаёт монитор при старте).
static APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

pub fn set_app(app: AppHandle) {
    let _ = APP.set(app);
}

/// Что в журнале осталось «открытым» к концу: сбой без парного возвращения
/// и последнее состояние VPN. Нужно монитору после перезапуска программы.
#[derive(Debug, Default, PartialEq)]
pub struct OpenState {
    pub net_down: bool,
    pub bridge_down: bool,
    /// Имена прокси (как в журнале) с незакрытым proxy_down.
    pub proxies_down: std::collections::HashSet<String>,
    pub vpn_on: bool,
}

/// Свернуть события (по возрастанию времени) в OpenState.
pub fn open_state(events: &[ConnectionEvent]) -> OpenState {
    let mut st = OpenState::default();
    for e in events {
        let name = e.proxy.clone().unwrap_or_default();
        match e.kind {
            Kind::NetDown => st.net_down = true,
            Kind::NetUp => st.net_down = false,
            Kind::BridgeDown => st.bridge_down = true,
            Kind::BridgeUp => st.bridge_down = false,
            Kind::ProxyDown => {
                st.proxies_down.insert(name);
            }
            Kind::ProxyUp => {
                st.proxies_down.remove(&name);
            }
            Kind::VpnOn => st.vpn_on = true,
            Kind::VpnOff => st.vpn_on = false,
            Kind::ProxySlow
            | Kind::BridgeRestart
            | Kind::RouteVpn
            | Kind::RouteDirect
            | Kind::RouteRefused
            | Kind::VpnGoneProxyDown => {}
        }
    }
    st
}

/// Записать событие. Не падает: нет папки или диск полон - событие теряется.
pub fn record(kind: Kind, proxy: Option<&str>, ms: Option<u32>) {
    record_full(kind, proxy, ms, None, None);
}

/// Переход запасного пути: имя VPN и код причины от моста.
pub fn record_route(kind: Kind, proxy: Option<&str>, vpn: Option<&str>, stage: Option<&str>) {
    record_full(kind, proxy, None, vpn, stage);
}

fn record_full(kind: Kind, proxy: Option<&str>, ms: Option<u32>, vpn: Option<&str>, stage: Option<&str>) {
    let Some(path) = log_path() else { return };
    let now = crate::auto_update::now_secs();
    let short = |v: Option<&str>| v.map(|v| v.chars().take(NAME_MAX).collect::<String>()).filter(|v| !v.is_empty());
    let ev = ConnectionEvent {
        t: now,
        kind,
        proxy: proxy.map(clean_proxy).filter(|p| !p.is_empty()),
        ms,
        vpn: short(vpn),
        stage: short(stage),
    };
    let _g = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match record_at(&path, ev, now) {
        // Колокольчик перечитывает журнал.
        Ok(()) => {
            if let Some(app) = APP.get() {
                let _ = app.emit("connection:changed", ());
            }
        }
        Err(e) => tracing::info!("журнал связи: {e}"),
    }
}

/// События за последние `days` суток (команда `connection_events`).
pub fn read(days: u32) -> Vec<ConnectionEvent> {
    let Some(path) = log_path() else { return Vec::new() };
    let _g = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read_at(&path, crate::auto_update::now_secs(), days)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 10_000_000;

    fn ev(t: u64, kind: Kind) -> ConnectionEvent {
        ConnectionEvent { t, kind, proxy: None, ms: None, vpn: None, stage: None }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("clod-connlog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join(FILE)
    }

    #[test]
    fn broken_lines_are_skipped() {
        let text = "{\"t\":5,\"kind\":\"net_down\"}\nмусор\n\n{\"t\":6,\"kind\":\"нет-такого\"}\n{\"t\":7,\"kind\":\"vpn_on\",\"proxy\":\"x\"}\n{\"t\":";
        let v = parse_lines(text);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].kind, Kind::NetDown);
        assert_eq!(v[1].proxy.as_deref(), Some("x"));
    }

    #[test]
    fn trim_drops_week_old_and_caps_count() {
        let old = ev(NOW - KEEP_SECS - 1, Kind::NetDown);
        let edge = ev(NOW - KEEP_SECS, Kind::NetUp);
        let v = trim(vec![old, edge.clone()], NOW);
        assert_eq!(v, vec![edge]);
        let many: Vec<_> = (0..(MAX_EVENTS as u64 + 40)).map(|i| ev(NOW - 1000 + i, Kind::ProxySlow)).collect();
        let v = trim(many, NOW);
        assert_eq!(v.len(), MAX_EVENTS);
        assert_eq!(v.last().unwrap().t, NOW - 1000 + MAX_EVENTS as u64 + 39, "остаются самые новые");
        assert_eq!(v[0].t, NOW - 1000 + 40);
    }

    #[test]
    fn select_filters_by_days_and_sorts() {
        let day = 86_400;
        let v = select(
            vec![ev(NOW - 2 * day - 5, Kind::NetDown), ev(NOW - 10, Kind::NetUp), ev(NOW - day + 5, Kind::BridgeDown)],
            NOW,
            1,
        );
        assert_eq!(v.iter().map(|e| e.kind).collect::<Vec<_>>(), vec![Kind::BridgeDown, Kind::NetUp]);
        // 0 дней - как 1; больше 30 - как 30.
        assert_eq!(select(vec![ev(NOW - 10, Kind::NetUp)], NOW, 0).len(), 1);
        let far = ev(NOW - 31 * day, Kind::NetUp);
        assert!(select(vec![far], NOW, 999).is_empty());
        assert_eq!(select(vec![ev(NOW - 29 * day, Kind::NetUp)], NOW, 999).len(), 1);
    }

    #[test]
    fn file_roundtrip_with_trim() {
        let path = temp("roundtrip");
        record_at(&path, ev(NOW - KEEP_SECS - 100, Kind::NetDown), NOW - KEEP_SECS - 100).unwrap();
        record_at(
            &path,
            ConnectionEvent { t: NOW - 50, kind: Kind::ProxySlow, proxy: Some("Немецкий".into()), ms: Some(2300), vpn: None, stage: None },
            NOW - 50,
        )
        .unwrap();
        // Битая строка посреди файла не ломает ни чтение, ни следующую запись.
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("{oops\n");
        std::fs::write(&path, text).unwrap();
        record_at(&path, ev(NOW, Kind::NetUp), NOW).unwrap();
        let v = read_at(&path, NOW, 7);
        assert_eq!(v.len(), 2, "недельная запись обрезана при записи: {v:?}");
        assert_eq!(v[0].ms, Some(2300));
        assert_eq!(v[1].kind, Kind::NetUp);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("oops"));
        // Формат для интерфейса: kind строкой, пустые поля не пишутся.
        let line = std::fs::read_to_string(&path).unwrap().lines().last().unwrap().to_string();
        assert_eq!(line, format!("{{\"t\":{NOW},\"kind\":\"net_up\"}}"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn route_events_round_trip() {
        let e = ConnectionEvent {
            t: NOW,
            kind: Kind::RouteVpn,
            proxy: Some("Немецкий".into()),
            ms: None,
            vpn: Some("Happ".into()),
            stage: Some("silent".into()),
        };
        let line = serde_json::to_string(&e).unwrap();
        assert!(line.contains("\"kind\":\"route_vpn\"") && line.contains("\"stage\":\"silent\""), "{line}");
        assert_eq!(serde_json::from_str::<ConnectionEvent>(&line).unwrap(), e);
        // Старые строки без новых полей читаются.
        let old: ConnectionEvent = serde_json::from_str("{\"t\":1,\"kind\":\"vpn_on\"}").unwrap();
        assert_eq!(old.vpn, None);
        let k: Kind = serde_json::from_str("\"vpn_gone_proxy_down\"").unwrap();
        assert_eq!(k, Kind::VpnGoneProxyDown);
    }

    #[test]
    fn open_state_finds_unclosed_failures() {
        let p = |t, kind, name: &str| ConnectionEvent { t, kind, proxy: Some(name.into()), ms: None, vpn: None, stage: None };
        let evs = vec![
            ev(1, Kind::NetDown),
            ev(2, Kind::NetUp),
            ev(3, Kind::NetDown),
            ev(4, Kind::BridgeDown),
            ev(5, Kind::BridgeUp),
            p(6, Kind::ProxyDown, "A"),
            p(7, Kind::ProxyDown, "B"),
            p(8, Kind::ProxyUp, "A"),
            ev(9, Kind::VpnOn),
            ev(10, Kind::ProxySlow),
        ];
        let st = open_state(&evs);
        assert!(st.net_down && !st.bridge_down && st.vpn_on);
        assert_eq!(st.proxies_down, ["B".to_string()].into_iter().collect());
        assert_eq!(open_state(&[]), OpenState::default());
        assert!(!open_state(&[ev(1, Kind::VpnOn), ev(2, Kind::VpnOff)]).vpn_on);
    }

    #[test]
    fn same_gateway_different_logins() {
        let mut labels = HashMap::new();
        labels.insert("http://a:1@gw.example:80".to_string(), "Первый".to_string());
        labels.insert("http://b:2@gw.example:80".to_string(), "Второй".to_string());
        assert_eq!(display_name(&labels, "http://b@gw.example:80"), "Второй");
        assert_eq!(display_name(&labels, "http://a:***@gw.example:80"), "Первый");
        // Логина в адресе нет (мост его маскирует) - неоднозначно, берём host:port.
        assert_eq!(display_name(&labels, "http://***@gw.example:80"), "gw.example:80");
        assert_eq!(display_name(&labels, "http://c@gw.example:80"), "gw.example:80");
    }

    #[test]
    fn missing_file_is_empty() {
        assert!(read_at(&temp("none"), NOW, 7).is_empty());
    }

    #[test]
    fn proxy_name_never_carries_password() {
        let mut labels = HashMap::new();
        labels.insert("http://user:secret@1.2.3.4:8000".to_string(), "Немецкий".to_string());
        // Метка по адресу из ответа моста.
        assert_eq!(display_name(&labels, "http://***@1.2.3.4:8000"), "Немецкий");
        // Нет метки - host:port, без логина и пароля.
        let n = display_name(&HashMap::new(), "http://user:secret@5.6.7.8:9000/");
        assert_eq!(n, "5.6.7.8:9000");
        assert!(!n.contains("secret") && !n.contains("user"));
        // Прямой вызов с полным адресом тоже чистится.
        assert_eq!(clean_proxy("socks5://u:p@h.example:1080"), "h.example:1080");
        assert_eq!(clean_proxy("user:p@h:1"), "h:1");
        // И то, что реально попало в файл.
        let path = temp("nopass");
        let ev = ConnectionEvent { t: NOW, kind: Kind::ProxyDown, proxy: Some(clean_proxy("http://u:secret@9.9.9.9:80")), ms: None, vpn: None, stage: None };
        record_at(&path, ev, NOW).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("secret"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        // Слишком длинная метка обрезается.
        assert_eq!(clean_proxy(&"я".repeat(200)).chars().count(), NAME_MAX);
    }
}
