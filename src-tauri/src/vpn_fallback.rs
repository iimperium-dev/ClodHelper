//! Запасной путь к прокси через VPN: сторона программы.
//!
//! Прокси не отвечает напрямую - мост (bridge/src/vpn_route.rs, мост 1.20+)
//! подключается к тому же прокси через VPN человека в режиме TUN. Приложения
//! по-прежнему выходят в интернет через прокси, через VPN идёт только участок
//! «компьютер - прокси». Решает мост; программа включает настройку, пишет её
//! в правила моста (tasks::rules_json, на лету через bridge_rules::refresh),
//! следит за VPN и показывает, что происходит.
//!
//! Выключено (по умолчанию) - ровно как 1.0: в правилах моста этих полей нет,
//! проверки мост не спрашивают, монитор ничего не опрашивает сверх прежнего.
//!
//! Где не работает: Linux (у моста нет ни таблицы маршрутов, ни привязки к
//! интерфейсу). Системы включаются одной функцией `supported()`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::settings::{self, Settings};
use crate::vpn::VpnStatus;

/// На каких системах есть запасной путь. Одна точка: выключить его на Mac -
/// поменять здесь одну строку.
pub const fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// Говорить ли уведомлением в углу экрана, что мост пошёл к прокси через VPN
/// (одно на переход, не чаще раза в NOTIFY_DEDUP на прокси). Журнал связи
/// пишется всегда.
pub const NOTIFY_ON_SWITCH: bool = true;
/// Заголовок уведомления. `{vpn}` - имя VPN («Happ»); не узнали - «VPN».
pub const SWITCH_TOAST: &str = "До прокси через {vpn}";
/// Строка под заголовком.
pub const SWITCH_TOAST_LINE: &str = "Приложения по-прежнему выходят через прокси.";
/// Тот же прокси ушёл на VPN снова (в том числе после перезапуска моста) -
/// не чаще раза в столько.
pub const NOTIFY_DEDUP: Duration = Duration::from_secs(10 * 60);
/// id уведомления (окно toast).
pub const TOAST_ID: &str = "vpn-route";

/// Почему настройка включена, а мост её сейчас не применяет.
pub mod paused {
    /// Включён рабочий VPN: через него к своему прокси не ходим.
    pub const WORK_VPN: &str = "work_vpn";
}

/// Есть ли интернет вообще (когда прокси не отвечает ни напрямую, ни через VPN).
pub mod internet {
    pub const OK: &str = "ok";
    /// Сеть есть, но её перехватывает страница входа (гостиница, поезд).
    pub const CAPTIVE: &str = "captive";
    pub const OFFLINE: &str = "offline";
}

// ─── Включено ли (без чтения настроек на каждый запрос) ──────────

/// 0 - не знаем, 1 - выключено, 2 - включено.
static ON: AtomicU8 = AtomicU8::new(0);

#[cfg(test)]
thread_local! {
    static TEST_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Тесты: включить запасной путь в этом потоке (настройки и мост не читаются).
#[cfg(test)]
pub fn test_set_enabled(on: bool) {
    TEST_ON.with(|c| c.set(on));
}

/// Запасной путь включён (настройка) и на этой системе он есть. Настройки
/// читаются один раз, дальше - из памяти (меняет их только vpn_fallback_set).
pub fn enabled() -> bool {
    if !supported() {
        return false;
    }
    #[cfg(test)]
    {
        TEST_ON.with(|c| c.get())
    }
    #[cfg(not(test))]
    {
        match ON.load(Ordering::Relaxed) {
            1 => false,
            2 => true,
            _ => {
                let on = settings::vpn_fallback_on(&settings::load());
                remember_enabled(on);
                on
            }
        }
    }
}

/// Настройку сменили - запомнить.
pub fn remember_enabled(on: bool) {
    ON.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

// ─── Правила моста ───────────────────────────────────────────────

/// Что из живого VPN нужно правилам моста.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulesCtx {
    /// Весь трафик забирает Happ: хосты из правила Happ «напрямую» мосту
    /// через него не пробовать.
    pub happ: bool,
    /// Весь трафик забирает рабочий VPN: запасной путь на паузе.
    pub work: bool,
}

impl RulesCtx {
    pub fn from_status(v: &VpnStatus) -> Self {
        RulesCtx { happ: is_happ(v), work: v.active && v.work }
    }
}

/// Весь трафик сейчас забирает Happ (по имени программы, а не адаптера).
pub fn is_happ(v: &VpnStatus) -> bool {
    v.active && v.name.as_deref() == Some("Happ")
}

/// По какому VPN писались правила в последний раз. None - запасной путь
/// выключен: за VPN не следим.
static LAST_CTX: Mutex<Option<RulesCtx>> = Mutex::new(None);

/// Контекст для правил: только если запасной путь включён (иначе VPN не
/// смотрим вовсе). Блокирующий: vpn::status. После записи файла правил -
/// remember_ctx: по нему монитор видит, что VPN сменился и правила пора
/// переписать.
pub fn rules_ctx(s: &Settings) -> Option<RulesCtx> {
    (supported() && settings::vpn_fallback_on(s)).then(|| RulesCtx::from_status(&crate::vpn::status()))
}

/// Файл правил записан с этим контекстом. Запись не удалась - не вызывать:
/// монитор увидит разницу и попробует снова.
pub fn remember_ctx(ctx: Option<RulesCtx>) {
    *LAST_CTX.lock().unwrap_or_else(|e| e.into_inner()) = ctx;
}

/// Хост для списка Happ: без схемы, логина и порта, в нижнем регистре.
/// IPv6 без скобок («2001:db8::1:2») - весь адрес: порт у IPv6 бывает
/// только после скобок.
pub fn host_key(raw: &str) -> String {
    let rest = raw.trim().split_once("://").map_or(raw.trim(), |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    let hostport = rest.split('/').next().unwrap_or(rest);
    let host = if let Some(inner) = hostport.strip_prefix('[') {
        inner.split_once(']').map_or(inner, |(h, _)| h)
    } else if hostport.matches(':').count() == 1 {
        match hostport.split_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => h,
            _ => hostport,
        }
    } else {
        hostport
    };
    host.trim_end_matches('.').to_lowercase()
}

/// Поля запасного пути в файле правил моста. Пусто - выключено (так же, как
/// у 1.0: текст правил не меняется), система без поддержки или пауза под
/// рабочим VPN. Список Happ - только пока весь трафик забирает Happ.
pub fn rules_fields(s: &Settings, ctx: Option<&RulesCtx>) -> Vec<(&'static str, Value)> {
    let Some(ctx) = ctx.filter(|_| supported() && settings::vpn_fallback_on(s)) else {
        return Vec::new();
    };
    if ctx.work {
        return Vec::new();
    }
    let mut out = vec![("vpn_fallback", Value::Bool(true))];
    if ctx.happ {
        let mut hosts: Vec<String> = s.happ_direct_hosts.iter().map(|h| host_key(h)).filter(|h| !h.is_empty()).collect();
        hosts.sort();
        hosts.dedup();
        if !hosts.is_empty() {
            out.push(("vpn_direct_hosts", serde_json::json!(hosts)));
        }
    }
    out
}

/// Монитору: следить ли за VPN (правила писались с включённым запасным путём).
pub fn watching() -> bool {
    LAST_CTX.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// VPN включили, выключили или сменили: правила моста зависят от него (Happ,
/// рабочий VPN) - переписать, если контекст другой. Блокирующий.
pub fn refresh_if_vpn_changed() {
    let s = settings::load();
    if !supported() || !settings::vpn_fallback_on(&s) {
        // Выключили, а правила писались ещё включёнными: перепишет следующая запись.
        return;
    }
    let now = RulesCtx::from_status(&crate::vpn::status());
    let last = LAST_CTX.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if last.as_ref() == Some(&now) {
        return;
    }
    tracing::info!("запасной путь к прокси: VPN сменился - правила моста заново");
    if let Err(e) = crate::bridge_rules::refresh() {
        tracing::warn!("запасной путь к прокси: правила моста: {e}");
    }
}

// ─── Состояние для окна ──────────────────────────────────────────

/// Ответ vpn_fallback_get / vpn_fallback_set и событие "vpn-fallback". Как мост
/// идёт к каждому прокси - в его /healthz (upstreams[].route, vpn_route).
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct VpnFallback {
    /// Настройка (выбор человека или VPN_FALLBACK_DEFAULT).
    pub enabled: bool,
    /// Человек выбирал сам (иначе - значение по умолчанию).
    pub chosen: bool,
    /// Показывать настройку: система поддерживается и мост умеет (в /healthz
    /// есть vpn_route). Мост старый или не отвечает - false.
    pub supported: bool,
    /// Система поддерживается (Windows, macOS).
    pub platform: bool,
    /// Мост отвечает и умеет запасной путь.
    pub bridge: bool,
    /// Мост применяет запасной путь сейчас (vpn_route.enabled).
    pub active: bool,
    /// Номер прокси Claude (в пуле и в мосте): о нём подсказки на «Обзоре».
    pub upstream: usize,
    /// Весь трафик забирает VPN (туннель с маршрутом по умолчанию).
    pub tunnel: bool,
    /// Его имя - программа, которую человек знает («Happ»); None - не узнали.
    pub vpn_name: Option<String>,
    /// Этот VPN - Happ.
    pub happ: bool,
    /// Прокси Claude - в подтверждённом правиле Happ «напрямую»: через Happ к
    /// нему не пройти.
    pub excluded_in_happ: bool,
    /// Сколько прокси в правиле Happ «напрямую» (сами адреса окну не нужны).
    pub happ_hosts: usize,
    /// Через Happ прокси тоже не отвечает, а правило Happ «напрямую» могло
    /// остаться с прежних версий (0.9.5-1.0.0 его не запоминали).
    pub happ_rule_maybe: bool,
    /// Туннеля нет, а VPN работает как системный прокси: нужен режим TUN.
    pub need_tun: bool,
    pub need_tun_app: Option<String>,
    /// Весь трафик забирает рабочий VPN.
    pub work_vpn: bool,
    /// Включено, но мост сейчас не применяет: paused::*.
    pub paused: Option<&'static str>,
    /// У прокси Claude нет шифрования (http, socks5): его логин увидит и
    /// владелец VPN.
    pub plain_auth: bool,
    /// Прокси не отвечает ни напрямую, ни через VPN - есть ли интернет вообще:
    /// internet::*. None - не проверяли (не нужно).
    pub internet: Option<&'static str>,
}

/// Номер прокси Claude.
pub fn primary(s: &Settings) -> usize {
    s.proxy_assignments.get("anthropic").copied().unwrap_or(0)
}

/// Хост в подтверждённом правиле Happ «напрямую».
pub fn in_happ_rule(s: &Settings, host: &str) -> bool {
    let host = host_key(host);
    !host.is_empty() && s.happ_direct_hosts.iter().any(|h| host_key(h) == host)
}

/// Маршрут прокси №i из /healthz моста (null - нет).
fn route_of(health: Option<&Value>, i: usize) -> Value {
    health.map(|h| h["upstreams"][i]["route"].clone()).unwrap_or_default()
}

/// Прокси не отвечает ни напрямую, ни через VPN.
pub fn both_failed(route: &Value) -> bool {
    route["via_failed"] == true && route["direct"]["ok"] == false
}

/// Собрать состояние: настройки, ответ моста (None - не отвечает) и VPN.
/// Чистая функция.
pub fn state(s: &Settings, health: Option<&Value>, vpn: &VpnStatus) -> VpnFallback {
    let enabled = settings::vpn_fallback_on(s);
    let i = primary(s);
    let url = settings::bridge_upstreams(s).get(i).cloned().unwrap_or_default();
    let info = health.map(|h| &h["vpn_route"]).filter(|v| v.is_object());
    let platform = supported();
    let route = route_of(health, i);
    let happ = is_happ(vpn);
    let excluded = happ && in_happ_rule(s, &url);
    let work = vpn.active && vpn.work;
    let scheme = url.split_once("://").map(|(sc, _)| sc.to_lowercase()).unwrap_or_default();
    let has_login = url.split_once("://").is_some_and(|(_, r)| r.contains('@'));
    VpnFallback {
        enabled,
        chosen: s.vpn_fallback.is_some(),
        supported: platform && info.is_some(),
        platform,
        bridge: info.is_some(),
        active: platform && info.is_some_and(|v| v["enabled"] == true),
        upstream: i,
        tunnel: vpn.active,
        vpn_name: vpn.name.clone().filter(|_| vpn.active),
        happ,
        excluded_in_happ: excluded,
        happ_hosts: s.happ_direct_hosts.len(),
        happ_rule_maybe: platform && enabled && happ && !excluded && route["via_failed"] == true,
        need_tun: platform && vpn.need_tun,
        need_tun_app: vpn.need_tun_app.clone().filter(|_| platform && vpn.need_tun),
        work_vpn: work,
        paused: (platform && enabled && work).then_some(paused::WORK_VPN),
        plain_auth: has_login && matches!(scheme.as_str(), "http" | "socks5" | "socks5h"),
        internet: None,
    }
}

/// Прочитать всё сейчас и ответ моста (None - не отвечает): второй раз его
/// не спрашивать. Блокирующий (vpn::status, /healthz).
fn read_with_health() -> (VpnFallback, Option<Value>) {
    let health = crate::monitor::fetch_healthz_port(crate::shim::LISTEN_PORT, Duration::from_millis(800));
    let s = settings::load();
    let vpn = if supported() { crate::vpn::status() } else { VpnStatus::default() };
    (state(&s, health.as_ref(), &vpn), health)
}

/// Прочитать и, если прокси Claude не отвечает ни напрямую, ни через VPN,
/// проверить, есть ли интернет вообще.
pub async fn read() -> VpnFallback {
    let (mut st, health) = tokio::task::spawn_blocking(read_with_health).await.unwrap_or_default();
    if st.supported && st.enabled && both_failed(&route_of(health.as_ref(), st.upstream)) {
        st.internet = Some(internet_state().await);
    }
    st
}

// ─── Есть ли интернет вообще ─────────────────────────────────────

/// Адрес проверки: отвечает 204, страница входа (гостиница, поезд) отвечает
/// иначе.
const NET_PROBE: &str = "http://connectivitycheck.gstatic.com/generate_204";
const NET_PROBE_TIMEOUT: Duration = Duration::from_secs(4);
/// Ответ проверки помним столько (окно спрашивает часто).
const NET_STATE_TTL: Duration = Duration::from_secs(30);

/// Итог одного запроса проверки: Some(код) - ответ был, None - ответа нет.
pub fn net_verdict(first: Option<u16>, second: Option<u16>) -> &'static str {
    match first.or(second) {
        Some(204) => internet::OK,
        Some(_) => internet::CAPTIVE,
        None => internet::OFFLINE,
    }
}

/// Есть ли интернет: сначала мимо VPN (как прямой путь моста), не вышло -
/// обычным путём. Одна лёгкая проверка, ответ помним 30 с.
pub async fn internet_state() -> &'static str {
    static LAST: Mutex<Option<(Instant, &'static str)>> = Mutex::new(None);
    if let Some((at, v)) = *LAST.lock().unwrap_or_else(|e| e.into_inner()) {
        if at.elapsed() < NET_STATE_TTL {
            return v;
        }
    }
    let base = || reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(NET_PROBE_TIMEOUT);
    let code = |c: Option<reqwest::Client>| async move {
        let c = c?;
        c.get(NET_PROBE).send().await.ok().map(|r| r.status().as_u16())
    };
    // Мимо VPN: тот же план, что у проверок прокси (без запасного пути - как 1.0).
    let plan = crate::net_bypass::plan("1.1.1.1", None).await;
    let (bound, is_bound) = crate::net_bypass::apply(base(), &plan);
    let first = code(bound.build().ok()).await;
    let second = if first.is_none() && is_bound { code(base().build().ok()).await } else { None };
    let v = net_verdict(first, second);
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v));
    v
}

// ─── Переходы пути: журнал, уведомление, статистика ──────────────

/// Что монитор заметил в ответе моста.
#[derive(Debug, Clone, PartialEq)]
pub enum RouteNote {
    /// Мост пошёл к прокси через VPN.
    ToVpn { url: String, stage: Option<String> },
    /// Снова напрямую.
    ToDirect { url: String, stage: Option<String> },
    /// Через VPN прокси отказал сам (похоже, пускает только с домашнего адреса).
    Refused { url: String },
    /// VPN выключили, а напрямую прокси не отвечает.
    VpnGoneDown { url: String },
}

/// Что монитор видел у прокси в прошлый раз.
#[derive(Debug, Clone, Copy)]
struct Seen {
    vpn: bool,
    switch_id: u64,
    refused: bool,
}

/// После «VPN выключили» столько ждём, не перестанет ли прокси отвечать.
const GONE_WATCH: Duration = Duration::from_secs(3 * 60);

/// Переходы путей по ответам моста. Первый взгляд на прокси (запуск
/// программы) - только запоминает: переход, случившийся до запуска, не
/// повод для уведомления.
#[derive(Default)]
pub struct Tracker {
    seen: HashMap<String, Seen>,
    gone: HashMap<String, Instant>,
    toasted: HashMap<String, Instant>,
}

impl Tracker {
    /// Мост перезапустился: номера переходов у него с нуля, путь - с начала
    /// (или из его записи). Первый взгляд после этого - как после запуска
    /// программы: только запомнить. Когда говорили уведомлением, помним.
    pub fn bridge_restarted(&mut self) {
        self.seen.clear();
        self.gone.clear();
    }

    /// Посмотреть на ответ моста. `raw` - /healthz.
    pub fn observe(&mut self, raw: &Value, now: Instant) -> Vec<RouteNote> {
        let mut out = Vec::new();
        let Some(ups) = raw["upstreams"].as_array() else { return out };
        let events = raw["vpn_route"]["events"].as_array();
        for (i, u) in ups.iter().enumerate() {
            let r = &u["route"];
            let Some(url) = u["url"].as_str().filter(|_| r.is_object()) else { continue };
            let url = url.to_string();
            let cur = Seen {
                vpn: r["path"] == "vpn",
                switch_id: r["switch_id"].as_u64().unwrap_or(0),
                refused: r["via_refused"] == true,
            };
            // Стадия последнего перехода этого прокси в нужную сторону.
            let stage = |to: &str| {
                events.and_then(|e| {
                    e.iter()
                        .rev()
                        .find(|ev| ev["upstream"].as_u64() == Some(i as u64) && ev["to"] == to)
                        .and_then(|ev| ev["stage"].as_str())
                        .map(str::to_string)
                })
            };
            if let Some(prev) = self.seen.get(&url).copied() {
                // Мост перезапустился - счётчик переходов с нуля: сравниваем только путь.
                let grew = cur.switch_id > prev.switch_id;
                if cur.vpn && (!prev.vpn || grew) {
                    out.push(RouteNote::ToVpn { url: url.clone(), stage: stage("vpn") });
                } else if !cur.vpn && prev.vpn {
                    let st = stage("direct");
                    if st.as_deref() == Some("vpn_gone") {
                        self.gone.insert(url.clone(), now);
                    }
                    out.push(RouteNote::ToDirect { url: url.clone(), stage: st });
                }
                if cur.refused && !prev.refused {
                    out.push(RouteNote::Refused { url: url.clone() });
                }
            }
            if let Some(at) = self.gone.get(&url).copied() {
                if now.saturating_duration_since(at) > GONE_WATCH || cur.vpn {
                    self.gone.remove(&url);
                } else if u["healthy"] == false {
                    self.gone.remove(&url);
                    out.push(RouteNote::VpnGoneDown { url: url.clone() });
                }
            }
            self.seen.insert(url, cur);
        }
        out
    }

    /// Пора ли уведомление о переходе на VPN для этого прокси: не чаще раза
    /// в NOTIFY_DEDUP (в том числе после перезапуска моста).
    pub fn toast_due(&mut self, url: &str, now: Instant) -> bool {
        if !NOTIFY_ON_SWITCH {
            return false;
        }
        let due = self.toasted.get(url).is_none_or(|t| now.saturating_duration_since(*t) >= NOTIFY_DEDUP);
        if due {
            self.toasted.insert(url.to_string(), now);
        }
        due
    }
}

/// Статистика (анонимная, флаги vu и vs): переходы на VPN - сразу, «шёл
/// через VPN» - не чаще раза в сутки. Запись только при событии.
pub fn note_usage(via_vpn: bool, switches: u32) {
    static DAY: Mutex<u64> = Mutex::new(u64::MAX);
    let today = crate::auto_update::now_secs() / 86_400;
    let mark_used = via_vpn && {
        let mut d = DAY.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = *d != today;
        *d = today;
        fresh
    };
    if switches == 0 && !mark_used {
        return;
    }
    let r = settings::update_telemetry(|t| {
        t.vpn_used = true;
        t.vpn_switches = t.vpn_switches.saturating_add(switches);
    });
    if let Err(e) = r {
        tracing::info!("запасной путь к прокси: статистика: {e}");
    }
}

/// Хоть один прокси сейчас идёт через VPN.
pub fn any_via_vpn(raw: &Value) -> bool {
    raw["upstreams"].as_array().is_some_and(|ups| ups.iter().any(|u| u["route"]["path"] == "vpn"))
}

/// Заголовок и строка уведомления о переходе на VPN.
pub fn toast_text(vpn: Option<&str>) -> (String, String) {
    let title = SWITCH_TOAST.replace("{vpn}", vpn.filter(|v| !v.trim().is_empty()).unwrap_or("VPN"));
    (title, SWITCH_TOAST_LINE.to_string())
}

/// Мост включил запасной путь (по /healthz).
pub fn bridge_enabled(raw: &Value) -> bool {
    raw["vpn_route"]["enabled"] == true
}

/// Имя туннеля в /healthz (чтобы заметить, что VPN сменился).
pub fn bridge_tunnel(raw: &Value) -> Option<String> {
    raw["vpn_route"]["tunnel"].as_str().map(str::to_string)
}

// ─── Отчёт поддержки ─────────────────────────────────────────────

/// Блок «Запасной путь к прокси» в отчёте. `health` - /healthz общего входа,
/// `name` - как назвать прокси №i (host:port, без логина). Без адресов VPN и
/// интерфейсов; имя VPN для сервера - только известная марка.
pub fn report_block(
    s: &Settings,
    health: Option<&Value>,
    vpn: &VpnStatus,
    redact: bool,
    name: impl Fn(usize, &str) -> String,
) -> String {
    use std::fmt::Write as _;
    let mut r = String::new();
    let _ = writeln!(r, "\n--- Запасной путь к прокси ---");
    if !supported() {
        let _ = writeln!(r, "На этой системе нет");
        return r;
    }
    let st = state(s, health, vpn);
    let setting = match (st.enabled, st.chosen) {
        (true, _) => "включён",
        (false, true) => "выключен",
        (false, false) => "выключен (не выбирали)",
    };
    let _ = writeln!(r, "Настройка: {setting}");
    let bridge = match (st.bridge, st.active) {
        (false, _) => "не умеет или не отвечает",
        (true, true) => "применяет",
        (true, false) => "не применяет",
    };
    let _ = writeln!(r, "Мост: {bridge}");
    let vpn_name = match vpn.name.as_deref() {
        None => "имя не узнали".to_string(),
        Some(n) if redact => crate::vpn::brand_of(n).unwrap_or("<vpn>").to_string(),
        Some(n) => n.to_string(),
    };
    let _ = writeln!(
        r,
        "VPN на весь трафик: {}{}",
        if vpn.active { format!("да ({vpn_name})") } else { "нет".to_string() },
        if vpn.active && vpn.work { ", рабочий: запасной путь на паузе" } else { "" }
    );
    if let Some(app) = vpn.need_tun_app.as_deref().filter(|_| vpn.need_tun) {
        let app = if redact { crate::vpn::brand_of(app).unwrap_or("<vpn>") } else { app };
        let _ = writeln!(r, "{app} работает как системный прокси, без режима TUN");
    }
    let _ = writeln!(r, "Правило Happ «напрямую»: прокси в нём: {}", st.happ_hosts);
    if let Some(h) = health {
        let info = &h["vpn_route"];
        if info.is_object() {
            let _ = writeln!(
                r,
                "Туннель по мосту: {}, туннелей: {}",
                if info["tunnel"].is_string() { "есть" } else { "нет" },
                info["tunnels"].as_u64().unwrap_or(0)
            );
            let stats = &info["stats"];
            let n = |k: &str| stats[k].as_u64().unwrap_or(0);
            let _ = writeln!(
                r,
                "Переходов: {} (на VPN {}, обратно {}), через VPN не вышло: {}, через VPN удач/сбоев: {}/{}",
                n("switches"),
                n("to_vpn"),
                n("to_direct"),
                n("via_failed"),
                n("tunnel_ok"),
                n("tunnel_fail")
            );
        }
        for (i, u) in h["upstreams"].as_array().into_iter().flatten().enumerate() {
            let route = &u["route"];
            if !route.is_object() {
                continue;
            }
            let label = name(i, u["url"].as_str().unwrap_or(""));
            let step = |v: &Value| match v["ok"].as_bool() {
                Some(true) => format!("да ({} с назад)", v["age_sec"].as_u64().unwrap_or(0)),
                Some(false) => format!("нет: {} ({} с назад)", v["stage"].as_str().unwrap_or("?"), v["age_sec"].as_u64().unwrap_or(0)),
                None => "не пробовал".to_string(),
            };
            let _ = writeln!(
                r,
                "  #{i} {label}: путь {}, переходов {}, восстановлен {}, через VPN не вышло {}, отказ через VPN {}, Happ напрямую {}, напрямую {}; через VPN {}{}",
                if route["path"] == "vpn" { "через VPN" } else { "напрямую" },
                route["switch_id"].as_u64().unwrap_or(0),
                yes(route["restored"] == true),
                yes(route["via_failed"] == true),
                yes(route["via_refused"] == true),
                yes(route["excluded_in_happ"] == true),
                step(&route["direct"]),
                step(&route["vpn"]),
                route["direct_unknown"].as_str().map(|c| format!("; прямой путь невозможен: {c}")).unwrap_or_default(),
            );
        }
        if let Some(events) = info_events(h) {
            let _ = writeln!(r, "Последние переходы (старые сначала):");
            for e in events.iter().rev().take(16).collect::<Vec<_>>().into_iter().rev() {
                let _ = writeln!(
                    r,
                    "  {} с назад: #{} {} -> {} ({})",
                    e["age_sec"].as_u64().unwrap_or(0),
                    e["upstream"].as_u64().unwrap_or(0),
                    word(&e["from"]),
                    word(&e["to"]),
                    e["stage"].as_str().unwrap_or("?")
                );
            }
        }
        // Прежний обход VPN (1.0): мимо не пустил - мост 10 минут идёт обычным путём.
        let b = &h["vpn_bypass"];
        if b.is_object() {
            let _ = writeln!(
                r,
                "Обход VPN 1.0: удаётся: {}",
                match b["ok"].as_bool() {
                    Some(true) => "да",
                    Some(false) => "нет, 10 минут идёт обычным путём",
                    None => "ещё не пробовал",
                }
            );
        }
    }
    r
}

fn info_events(h: &Value) -> Option<&Vec<Value>> {
    h["vpn_route"]["events"].as_array().filter(|e| !e.is_empty())
}

fn yes(b: bool) -> &'static str {
    if b {
        "да"
    } else {
        "нет"
    }
}

fn word(v: &Value) -> &'static str {
    if v == "vpn" {
        "VPN"
    } else {
        "напрямую"
    }
}

// ─── Мастер ──────────────────────────────────────────────────────

/// Мастеру: проверка моста не прошла, а прокси отвечает через VPN - можно
/// предложить запасной путь (сам он не включается).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WizardOffer {
    /// Имя VPN для текста («через Happ»); None - не узнали.
    pub vpn_name: Option<String>,
    /// Прокси без шифрования (http, socks5).
    pub plain_auth: bool,
}

/// Предлагать ли запасной путь мастеру. `via_vpn` - проверка самой программы:
/// мимо VPN прокси не ответил, через VPN ответил.
pub fn wizard_offer(st: &VpnFallback, via_vpn: bool) -> Option<WizardOffer> {
    (st.supported && !st.enabled && st.tunnel && !st.work_vpn && via_vpn)
        .then(|| WizardOffer { vpn_name: st.vpn_name.clone(), plain_auth: st.plain_auth })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn conf(on: Option<bool>) -> Settings {
        Settings { proxy_url: Some("http://u:p@5.6.7.8:8080".into()), vpn_fallback: on, ..Default::default() }
    }

    fn vpn(name: &str) -> VpnStatus {
        VpnStatus { active: true, name: Some(name.into()), ..Default::default() }
    }

    fn health(route: Value) -> Value {
        json!({
            "vpn_route": { "enabled": true, "tunnel": "wg0", "tunnels": 1, "events": [], "stats": {} },
            "upstreams": [{ "url": "http://5.6.7.8:8080", "healthy": true, "route": route }],
        })
    }

    fn route(path: &str, switch_id: u64) -> Value {
        json!({ "path": path, "switched": path == "vpn", "switch_id": switch_id, "via_failed": false, "via_refused": false,
                "direct": null, "vpn": null, "excluded_in_happ": false })
    }

    #[test]
    fn default_follows_the_single_constant() {
        assert_eq!(state(&conf(None), None, &VpnStatus::default()).enabled, settings::VPN_FALLBACK_DEFAULT);
        assert!(!state(&conf(None), None, &VpnStatus::default()).chosen);
        assert!(state(&conf(Some(true)), None, &VpnStatus::default()).enabled);
        let off = state(&conf(Some(false)), None, &VpnStatus::default());
        assert!(!off.enabled && off.chosen);
    }

    #[test]
    fn old_or_dead_bridge_hides_the_setting() {
        assert!(!state(&conf(Some(true)), None, &VpnStatus::default()).supported);
        let old = json!({ "upstreams": [{ "url": "x" }] });
        assert!(!state(&conf(Some(true)), Some(&old), &VpnStatus::default()).supported);
        // Мост на системе без поддержки отдаёт null.
        let linux = json!({ "vpn_route": null, "upstreams": [] });
        assert!(!state(&conf(Some(true)), Some(&linux), &VpnStatus::default()).supported);
        let st = state(&conf(Some(true)), Some(&health(route("direct", 0))), &VpnStatus::default());
        assert_eq!(st.supported, supported());
        assert_eq!(st.active, supported());
    }

    /// Правила моста: выключено - полей нет вовсе (текст как у 1.0).
    #[test]
    fn rules_fields_only_when_on() {
        let ctx = RulesCtx::default();
        assert!(rules_fields(&conf(None), Some(&ctx)).is_empty());
        assert!(rules_fields(&conf(Some(false)), Some(&ctx)).is_empty());
        assert!(rules_fields(&conf(Some(true)), None).is_empty());
        let on = rules_fields(&conf(Some(true)), Some(&ctx));
        if supported() {
            assert_eq!(on, vec![("vpn_fallback", Value::Bool(true))]);
        } else {
            assert!(on.is_empty());
        }
    }

    /// Список Happ - только пока весь трафик забирает Happ; под рабочим VPN - пауза.
    #[test]
    fn happ_hosts_and_work_pause() {
        if !supported() {
            return;
        }
        let mut s = conf(Some(true));
        s.happ_direct_hosts = vec!["5.6.7.8".into(), " Proxy.Example.com. ".into(), "5.6.7.8".into()];
        let happ = RulesCtx { happ: true, work: false };
        let f = rules_fields(&s, Some(&happ));
        assert_eq!(f[1], ("vpn_direct_hosts", json!(["5.6.7.8", "proxy.example.com"])));
        assert_eq!(rules_fields(&s, Some(&RulesCtx::default())).len(), 1, "не Happ - без списка");
        assert!(rules_fields(&s, Some(&RulesCtx { happ: false, work: true })).is_empty(), "рабочий VPN");
        let st = state(&s, None, &VpnStatus { work: true, ..vpn("FortiClient") });
        assert_eq!(st.paused, Some(paused::WORK_VPN));
        assert!(st.work_vpn);
    }

    /// Happ - по имени программы; на Mac utun любого VPN - не Happ.
    #[test]
    fn happ_exclusion_matters_only_with_happ() {
        let mut s = conf(Some(true));
        s.happ_direct_hosts = vec!["5.6.7.8".into()];
        assert!(state(&s, None, &vpn("Happ")).excluded_in_happ);
        assert!(!state(&s, None, &vpn("WireGuard")).excluded_in_happ);
        assert!(!state(&s, None, &VpnStatus { active: false, name: Some("Happ".into()), ..Default::default() }).excluded_in_happ);
        s.happ_direct_hosts.clear();
        assert!(!state(&s, None, &vpn("Happ")).excluded_in_happ);
        assert_eq!(RulesCtx::from_status(&vpn("Happ")), RulesCtx { happ: true, work: false });
    }

    /// Правило Happ из 0.9.5-1.0.0 не запомнено: через Happ тоже не отвечает.
    #[test]
    fn old_happ_rule_is_suspected() {
        let mut r = route("direct", 0);
        r["via_failed"] = json!(true);
        let st = state(&conf(Some(true)), Some(&health(r.clone())), &vpn("Happ"));
        assert_eq!(st.happ_rule_maybe, supported());
        assert!(!state(&conf(Some(true)), Some(&health(r)), &vpn("Outline")).happ_rule_maybe);
    }

    #[test]
    fn plain_auth_only_without_tls() {
        assert!(state(&conf(None), None, &VpnStatus::default()).plain_auth);
        let tls = Settings { proxy_url: Some("https://u:p@h.example:443".into()), ..Default::default() };
        assert!(!state(&tls, None, &VpnStatus::default()).plain_auth);
        let open = Settings { proxy_url: Some("socks5://h.example:1080".into()), ..Default::default() };
        assert!(!state(&open, None, &VpnStatus::default()).plain_auth, "без логина нечего видеть");
    }

    #[test]
    fn host_keys() {
        assert_eq!(host_key("http://u:p@Proxy.Example.com:8080/"), "proxy.example.com");
        assert_eq!(host_key("5.6.7.8"), "5.6.7.8");
        assert_eq!(host_key("5.6.7.8:3128"), "5.6.7.8");
        assert_eq!(host_key("[2001:db8::1]:8080"), "2001:db8::1");
        assert_eq!(host_key("2001:db8::1:2"), "2001:db8::1:2", "IPv6 без скобок - целиком");
        assert_eq!(host_key("socks5://u:p@[2001:db8::7]:1080"), "2001:db8::7");
        assert_eq!(host_key(" host.example. "), "host.example");
    }

    #[test]
    fn switches_are_noticed_once() {
        let mut t = Tracker::default();
        let now = Instant::now();
        // Первый взгляд (запуск программы) - без событий, даже если уже через VPN.
        assert!(t.observe(&health(route("vpn", 3)), now).is_empty());
        assert!(t.observe(&health(route("vpn", 3)), now).is_empty());
        let mut h = health(route("direct", 4));
        h["vpn_route"]["events"] = json!([{ "age_sec": 1, "upstream": 0, "from": "vpn", "to": "direct", "stage": "probe" }]);
        assert_eq!(
            t.observe(&h, now),
            vec![RouteNote::ToDirect { url: "http://5.6.7.8:8080".into(), stage: Some("probe".into()) }]
        );
        let mut h = health(route("vpn", 5));
        h["vpn_route"]["events"] = json!([{ "age_sec": 1, "upstream": 0, "from": "direct", "to": "vpn", "stage": "silent" }]);
        assert_eq!(t.observe(&h, now), vec![RouteNote::ToVpn { url: "http://5.6.7.8:8080".into(), stage: Some("silent".into()) }]);
        // Туда и обратно между двумя взглядами - всё равно переход.
        assert_eq!(t.observe(&health(route("vpn", 7)), now).len(), 1);
        // Мост перезапустился с тем же решением (счётчик с нуля) - не переход.
        let mut restored = route("vpn", 0);
        restored["restored"] = json!(true);
        assert!(t.observe(&health(restored), now).is_empty());
    }

    #[test]
    fn refusal_and_vpn_gone_are_noticed() {
        let mut t = Tracker::default();
        let now = Instant::now();
        t.observe(&health(route("vpn", 1)), now);
        let mut r = route("vpn", 1);
        r["via_refused"] = json!(true);
        assert_eq!(t.observe(&health(r), now), vec![RouteNote::Refused { url: "http://5.6.7.8:8080".into() }]);
        let mut h = health(route("direct", 2));
        h["vpn_route"]["events"] = json!([{ "age_sec": 1, "upstream": 0, "from": "vpn", "to": "direct", "stage": "vpn_gone" }]);
        assert_eq!(t.observe(&h, now).len(), 1);
        h["upstreams"][0]["healthy"] = json!(false);
        assert_eq!(
            t.observe(&h, now + Duration::from_secs(30)),
            vec![RouteNote::VpnGoneDown { url: "http://5.6.7.8:8080".into() }]
        );
        assert!(t.observe(&h, now + Duration::from_secs(40)).is_empty(), "один раз");
    }

    /// Одно уведомление на прокси за 10 минут, в том числе после перезапуска моста.
    #[test]
    fn toast_is_deduplicated() {
        let mut t = Tracker::default();
        let now = Instant::now();
        assert_eq!(t.toast_due("a", now), NOTIFY_ON_SWITCH);
        assert!(!t.toast_due("a", now + Duration::from_secs(60)));
        assert_eq!(t.toast_due("b", now), NOTIFY_ON_SWITCH);
        assert_eq!(t.toast_due("a", now + NOTIFY_DEDUP), NOTIFY_ON_SWITCH);
    }

    /// Мост перезапустился: прежний путь и номера переходов не в счёт -
    /// ни ложного «снова напрямую», ни пропущенного перехода на VPN.
    #[test]
    fn bridge_restart_is_a_fresh_look() {
        let mut t = Tracker::default();
        let now = Instant::now();
        t.observe(&health(route("vpn", 4)), now);
        t.bridge_restarted();
        assert!(t.observe(&health(route("direct", 0)), now).is_empty(), "не «снова напрямую»");
        assert_eq!(t.observe(&health(route("vpn", 1)), now).len(), 1, "новый переход замечен");
        // Перезапуск, когда уже шли через VPN: новый переход с меньшим номером.
        t.bridge_restarted();
        t.observe(&health(route("direct", 0)), now);
        assert_eq!(t.observe(&health(route("vpn", 1)), now).len(), 1);
    }

    #[test]
    fn toast_text_has_title_and_line() {
        let (title, sub) = toast_text(Some("Happ"));
        assert_eq!(title, "До прокси через Happ");
        assert_eq!(sub, "Приложения по-прежнему выходят через прокси.");
        assert_eq!(toast_text(None).0, "До прокси через VPN");
        assert_eq!(toast_text(Some("Corp. VPN")).0, "До прокси через Corp. VPN", "точка в имени не режет заголовок");
    }

    #[test]
    fn internet_verdicts() {
        assert_eq!(net_verdict(Some(204), None), internet::OK);
        assert_eq!(net_verdict(None, Some(204)), internet::OK);
        assert_eq!(net_verdict(Some(302), None), internet::CAPTIVE);
        assert_eq!(net_verdict(None, Some(200)), internet::CAPTIVE);
        assert_eq!(net_verdict(None, None), internet::OFFLINE);
    }

    #[test]
    fn both_failed_needs_both_paths() {
        let mut r = route("direct", 0);
        r["via_failed"] = json!(true);
        r["direct"] = json!({ "ok": false, "age_sec": 3, "stage": "silent" });
        assert!(both_failed(&r));
        r["direct"]["ok"] = json!(true);
        assert!(!both_failed(&r));
    }

    #[test]
    fn wizard_offers_only_with_proof() {
        let mut st = VpnFallback { supported: true, tunnel: true, vpn_name: Some("Happ".into()), ..Default::default() };
        assert_eq!(wizard_offer(&st, true).unwrap().vpn_name.as_deref(), Some("Happ"));
        assert!(wizard_offer(&st, false).is_none(), "без доказательства не предлагаем");
        st.work_vpn = true;
        assert!(wizard_offer(&st, true).is_none(), "через рабочий VPN - нет");
        st.work_vpn = false;
        st.enabled = true;
        assert!(wizard_offer(&st, true).is_none(), "уже включён");
    }

    /// Отчёт: коды и счётчики, без адресов VPN и интерфейсов.
    #[test]
    fn report_has_codes_without_addresses() {
        let mut h = health(route("vpn", 2));
        h["upstreams"][0]["route"]["direct"] = json!({ "ok": false, "age_sec": 5, "stage": "silent" });
        h["upstreams"][0]["route"]["vpn"] = json!({ "ok": true, "age_sec": 1, "stage": "ok" });
        h["vpn_route"]["stats"] = json!({ "switches": 2, "to_vpn": 1, "to_direct": 1, "via_failed": 0, "tunnel_ok": 9, "tunnel_fail": 0 });
        h["vpn_route"]["events"] = json!([{ "age_sec": 60, "upstream": 0, "from": "direct", "to": "vpn", "stage": "silent" }]);
        h["vpn_bypass"] = json!({ "tunnel": "Офис Иванова", "via": "Wi-Fi", "ok": false });
        let r = report_block(&conf(Some(true)), Some(&h), &vpn("Рабочий"), true, |_, u| u.to_string());
        if !supported() {
            assert!(r.contains("На этой системе нет"));
            return;
        }
        assert!(r.contains("Настройка: включён"), "{r}");
        assert!(r.contains("VPN на весь трафик: да (<vpn>)"), "{r}");
        assert!(r.contains("путь через VPN, переходов 2"), "{r}");
        assert!(r.contains("60 с назад: #0 напрямую -> VPN (silent)"), "{r}");
        assert!(r.contains("Переходов: 2 (на VPN 1, обратно 1)"), "{r}");
        assert!(r.contains("Обход VPN 1.0: удаётся: нет"), "{r}");
        assert!(!r.contains("Иванова") && !r.contains("wg0"), "{r}");
    }
}
