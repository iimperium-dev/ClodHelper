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

/// Туннель, через который программа разрешила мосту запасной путь: это не
/// рабочий VPN. Имя, номер интерфейса и поколение - как их видит мост
/// (/healthz vpn_route: tunnel, tunnel_index, tunnel_gen). На Mac другой VPN
/// часто получает тот же utunN с тем же номером; поколение у моста растёт,
/// когда туннель пропадал, и с каждым его запуском. Одобрение старого
/// поколения мост не примет: программа одобряет заново после проверки VPN.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedTunnel {
    pub name: String,
    pub index: u32,
    pub gen: u64,
}

/// Туннель из /healthz моста (vpn_route): имя, номер и поколение.
fn bridge_tunnel(vr: &Value) -> Option<ApprovedTunnel> {
    Some(ApprovedTunnel {
        name: vr["tunnel"].as_str().filter(|n| !n.trim().is_empty())?.to_string(),
        index: u32::try_from(vr["tunnel_index"].as_u64()?).ok()?,
        gen: vr["tunnel_gen"].as_u64()?,
    })
}

/// Что из живого VPN нужно правилам моста.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulesCtx {
    /// Весь трафик забирает Happ: хосты из правила Happ «напрямую» мосту
    /// через него не пробовать.
    pub happ: bool,
    /// Весь трафик забирает рабочий VPN: запасной путь на паузе.
    pub work: bool,
    /// Туннель, который программа одобрила (None - нет туннеля или он рабочий).
    pub tunnel: Option<ApprovedTunnel>,
}

impl RulesCtx {
    /// `route` - туннель по таблице маршрутов (net_bypass::route), тот же,
    /// что выбирает мост; `bridge` - vpn_route из /healthz моста (Null - мост
    /// не ответил). Одобряется, только если программа видит VPN и он не
    /// рабочий (под рабочим VPN и когда не узнали, какой VPN, - никогда), а
    /// мост видит тот же туннель (имя и номер): его поколение и уходит в
    /// одобрение.
    pub fn from_status(v: &VpnStatus, route: Option<&crate::net_bypass::Bypass>, bridge: &Value) -> Self {
        let work = v.active && v.work;
        let tunnel = route
            .filter(|b| v.active && !work && !b.tunnel.trim().is_empty())
            .and_then(|b| bridge_tunnel(bridge).filter(|t| t.name == b.tunnel && t.index == b.tunnel_index));
        RulesCtx { happ: is_happ(v), work, tunnel }
    }

    /// Сейчас (блокирующий: /healthz моста, vpn::status и таблица маршрутов).
    /// Сначала - что видит мост, потом - какой это VPN: VPN, сменившийся
    /// после взгляда моста, мост увидит уже другим поколением.
    pub fn now() -> Self {
        let health = crate::monitor::fetch_healthz_port(crate::shim::LISTEN_PORT, Duration::from_millis(500));
        let v = crate::vpn::status();
        let vr = health.as_ref().map_or(&Value::Null, |h| &h["vpn_route"]);
        RulesCtx::from_status(&v, crate::net_bypass::route().as_ref(), vr)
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
    (supported() && settings::vpn_fallback_on(s)).then(RulesCtx::now)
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
/// `vpn_tunnel` - туннель, который программа одобрила: через другой мост
/// к прокси не пойдёт. `vpn_reset` - сколько раз нажали «Убрал» (сменился -
/// мост забывает прошлые неудачи через VPN).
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
    if let Some(t) = &ctx.tunnel {
        out.push(("vpn_tunnel", serde_json::json!({ "name": t.name, "index": t.index, "gen": t.gen })));
    }
    if s.vpn_reset > 0 {
        out.push(("vpn_reset", serde_json::json!(s.vpn_reset)));
    }
    out
}

/// Монитору: следить ли за VPN (правила писались с включённым запасным путём).
pub fn watching() -> bool {
    LAST_CTX.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// VPN включили, выключили или сменили: правила моста зависят от него (Happ,
/// рабочий VPN, одобренный туннель) - переписать, если контекст другой.
/// Таблицу маршрутов смотрим заново, без кэша. Блокирующий.
pub fn refresh_if_vpn_changed() {
    let s = settings::load();
    if !supported() || !settings::vpn_fallback_on(&s) {
        // Выключили, а правила писались ещё включёнными: перепишет следующая запись.
        return;
    }
    let _ = crate::net_bypass::route_fresh();
    let now = RulesCtx::now();
    let last = LAST_CTX.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if last.as_ref() == Some(&now) {
        return;
    }
    tracing::info!("запасной путь к прокси: VPN сменился - правила моста заново");
    if let Err(e) = crate::bridge_rules::refresh() {
        tracing::warn!("запасной путь к прокси: правила моста: {e}");
    }
}

/// Что монитор сверяет в /healthz, чтобы заметить смену VPN: есть ли
/// туннель, его имя, номер интерфейса и поколение у моста (туннель пропадал,
/// мост перезапустился), сколько туннелей.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TunnelSig {
    name: Option<String>,
    index: Option<u64>,
    gen: Option<u64>,
    tunnels: u64,
}

impl TunnelSig {
    pub fn of(raw: &Value) -> Self {
        let v = &raw["vpn_route"];
        TunnelSig {
            name: v["tunnel"].as_str().map(str::to_string),
            index: v["tunnel_index"].as_u64(),
            gen: v["tunnel_gen"].as_u64(),
            tunnels: v["tunnels"].as_u64().unwrap_or(0),
        }
    }
}

/// Перепроверка VPN: одна за раз, а смена VPN во время идущей не теряется -
/// следующая начнётся сразу после неё.
#[derive(Debug, Default)]
pub struct Recheck {
    running: bool,
    pending: bool,
}

impl Recheck {
    /// Нужна перепроверка. true - начать сейчас; false - она уже идёт и
    /// повторится сама.
    pub fn request(&mut self) -> bool {
        if self.running {
            self.pending = true;
            false
        } else {
            self.running = true;
            true
        }
    }

    /// Перепроверка кончилась. true - пока она шла, просили ещё: начать снова.
    pub fn finished(&mut self) -> bool {
        if self.pending {
            self.pending = false;
            true
        } else {
            self.running = false;
            false
        }
    }
}

static RECHECK: Mutex<Recheck> = Mutex::new(Recheck { running: false, pending: false });

/// Перепроверить VPN и правила моста в своём потоке (монитор не ждёт).
pub fn recheck_vpn() {
    let lock = || RECHECK.lock().unwrap_or_else(|e| e.into_inner());
    if !lock().request() {
        return;
    }
    std::thread::spawn(move || loop {
        let _ = std::panic::catch_unwind(refresh_if_vpn_changed);
        if !lock().finished() {
            break;
        }
    });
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
    /// Установленный мост умеет запасной путь (1.20.0 и новее), даже если
    /// сейчас он стоит. Мост старый (на паузе программа его не обновляет) -
    /// раздел в «Настройках» не показывается.
    pub bridge_installed: bool,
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

/// Прямой путь к прокси невозможен, путь через VPN - единственный (адрес из
/// подменной сети VPN, общий адрес провайдера, VPN режет всё мимо себя).
pub fn only_via_vpn(route: &Value) -> bool {
    matches!(route["direct_unknown"].as_str(), Some("fake_ip" | "cgnat" | "vpn_blocks_direct"))
}

/// Прокси не отвечает ни напрямую, ни через VPN. Путь через VPN единственный -
/// его неудачи достаточно: другого пути нет.
pub fn both_failed(route: &Value) -> bool {
    route["via_failed"] == true && (route["direct"]["ok"] == false || only_via_vpn(route))
}

/// Мост, который умеет запасной путь.
pub const BRIDGE_MIN: (u32, u32, u32) = (1, 20, 0);

/// Установленный мост умеет запасной путь (по версии exe; ответ кэшируется
/// по времени файла). Блокирующий.
fn installed_bridge_knows() -> bool {
    crate::shim::bridge_exe_path()
        .filter(|p| p.exists())
        .and_then(|p| crate::tasks::exe_version(&p))
        .and_then(|v| crate::tasks::parse_version(&v))
        .is_some_and(|v| v >= BRIDGE_MIN)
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
        // Мост ответил с vpn_route - он умеет; иначе узнаёт read() по версии exe.
        bridge_installed: platform && info.is_some(),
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
    let mut st = state(&s, health.as_ref(), &vpn);
    if st.platform && !st.bridge_installed {
        st.bridge_installed = installed_bridge_knows();
    }
    (st, health)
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
    let plan = crate::net_bypass::plan("1.1.1.1", None, None).await;
    let (bound, is_bound) = crate::net_bypass::apply(base(), &plan);
    let first = code(bound.build().ok()).await;
    let second = if first.is_none() && is_bound { code(base().build().ok()).await } else { None };
    let v = net_verdict(first, second);
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v));
    v
}

// ─── Переходы пути: журнал, уведомление, статистика ──────────────

/// Что монитор заметил в ответе моста. `index` - номер прокси в мосте,
/// `url` - его адрес из /healthz (без логина и пароля).
#[derive(Debug, Clone, PartialEq)]
pub enum RouteNote {
    /// Мост пошёл к прокси через VPN.
    ToVpn { index: usize, url: String, stage: Option<String> },
    /// Снова напрямую.
    ToDirect { index: usize, url: String, stage: Option<String> },
    /// Через VPN прокси отказал сам (похоже, пускает только с домашнего адреса).
    Refused { index: usize, url: String },
    /// VPN выключили, а напрямую прокси не отвечает.
    VpnGoneDown { index: usize, url: String },
}

/// Стадии возврата к прямому пути, которые не говорят, что прямой путь
/// снова работает: компьютер проснулся, сменились VPN или сеть, настройку
/// выключили. Мост просто начинает с начала - в журнал это не пишем.
pub const QUIET_RETURNS: &[&str] = &["resume", "network", "off"];

/// Писать ли переход в журнал связи. На VPN - всегда; обратно - только
/// настоящий возврат (проверка прямого пути прошла, VPN выключили, через VPN
/// перестал отвечать), не «начал с начала».
pub fn journal_worthy(note: &RouteNote) -> bool {
    match note {
        RouteNote::ToDirect { stage, .. } => !stage.as_deref().is_some_and(|s| QUIET_RETURNS.contains(&s)),
        _ => true,
    }
}

/// Что монитор видел у прокси в прошлый раз.
#[derive(Debug, Clone, Copy)]
struct Seen {
    vpn: bool,
    switch_id: u64,
    refused: bool,
    at: Instant,
}

/// После перехода с VPN на прямой путь столько ждём, не перестанет ли
/// прокси отвечать (если VPN выключили).
const GONE_WATCH: Duration = Duration::from_secs(3 * 60);
/// Событие моста свежее, если случилось после прошлого взгляда (с запасом
/// на время самого запроса /healthz).
const FRESH_SLACK: Duration = Duration::from_secs(3);

/// Ключ прокси: номер в мосте и отпечаток (схема, логин, адрес, порт - без
/// пароля, хэш: bridge_rules::proxy_ident). Адрес из /healthz ключом быть не
/// может: у одного адреса с разными логинами он один и тот же.
fn key_of(i: usize, ident: Option<&String>, url: &str) -> String {
    match ident {
        Some(id) => format!("{i}:{id}"),
        None => format!("{i}:{}", crate::bridge_rules::digest(url)),
    }
}

/// Переходы путей по ответам моста. Переход - только когда мост правда
/// сменил путь: растёт switch_id (вместе с ним появляется событие в
/// vpn_route.events). Первый взгляд (запуск программы, перезапуск моста,
/// включение настройки) и решение, восстановленное мостом после перезапуска
/// (restored, switch_id не растёт), - только запоминаются. Короткий пропуск
/// VPN мост переживает с тем же решением - переходов нет.
#[derive(Default)]
pub struct Tracker {
    seen: HashMap<String, Seen>,
    /// Настоящий уход с VPN на прямой путь: когда (ищем ещё событие vpn_gone).
    left: HashMap<String, Instant>,
    /// VPN выключили: ждём, не перестанет ли прокси отвечать напрямую.
    gone: HashMap<String, Instant>,
    toasted: HashMap<String, Instant>,
}

impl Tracker {
    /// Мост перезапустился: номера переходов у него с нуля, путь - с начала
    /// (или из его записи). Первый взгляд после этого - как после запуска
    /// программы: только запомнить. Когда говорили уведомлением, помним.
    pub fn bridge_restarted(&mut self) {
        self.forget_paths();
    }

    /// Мост не применяет запасной путь (выключили, пауза под рабочим VPN):
    /// пути забыть, следующий взгляд - первый. Когда говорили уведомлением,
    /// помним: пауза и снова включение не повод повторить его раньше, чем
    /// через NOTIFY_DEDUP.
    pub fn forget_paths(&mut self) {
        self.seen.clear();
        self.left.clear();
        self.gone.clear();
    }

    /// Посмотреть на ответ моста. `raw` - /healthz, `idents` - отпечатки
    /// прокси из настроек по номерам моста (bridge_rules::proxy_ident).
    pub fn observe(&mut self, raw: &Value, idents: &[String], now: Instant) -> Vec<RouteNote> {
        let mut out = Vec::new();
        let Some(ups) = raw["upstreams"].as_array() else { return out };
        let events = raw["vpn_route"]["events"].as_array();
        // Через VPN сейчас идти можно: туннель есть, и программа его одобрила.
        let usable = raw["vpn_route"]["usable"] == true && !raw["vpn_route"]["tunnel"].is_null();
        for (i, u) in ups.iter().enumerate() {
            let r = &u["route"];
            if !r.is_object() {
                continue;
            }
            let url = u["url"].as_str().unwrap_or("").to_string();
            let key = key_of(i, idents.get(i), &url);
            let cur = Seen {
                vpn: r["path"] == "vpn",
                switch_id: r["switch_id"].as_u64().unwrap_or(0),
                refused: r["via_refused"] == true,
                at: now,
            };
            let prev = self.seen.get(&key).copied();
            // События этого прокси после прошлого взгляда; старые записи
            // кольца (16 последних) не в счёт.
            let since = prev.map_or(Duration::ZERO, |p| now.saturating_duration_since(p.at)) + FRESH_SLACK;
            let fresh = |to: &str| {
                events.and_then(|e| {
                    e.iter()
                        .filter(|ev| ev["upstream"].as_u64() == Some(i as u64) && ev["to"] == to)
                        .filter(|ev| ev["age_sec"].as_u64().is_some_and(|a| Duration::from_secs(a) <= since))
                        .min_by_key(|ev| ev["age_sec"].as_u64().unwrap_or(u64::MAX))
                        .and_then(|ev| ev["stage"].as_str())
                        .map(str::to_string)
                })
            };
            // switch_id меньше прежнего - мост перезапустился, а мы не
            // заметили: как первый взгляд.
            if let Some(prev) = prev.filter(|p| cur.switch_id >= p.switch_id) {
                let grew = cur.switch_id > prev.switch_id;
                if grew && cur.vpn {
                    out.push(RouteNote::ToVpn { index: i, url: url.clone(), stage: fresh("vpn") });
                } else if grew && prev.vpn {
                    let st = fresh("direct");
                    self.left.insert(key.clone(), now);
                    // VPN выключили: так говорит стадия, или туннеля, через
                    // который можно идти, уже нет (а мост не сказал, что прямой
                    // путь снова работает или что он просто начал с начала).
                    let why = st.as_deref();
                    let restart = why.is_some_and(|w| w == "probe" || QUIET_RETURNS.contains(&w));
                    if why == Some("vpn_gone") || (!usable && !restart) {
                        self.gone.insert(key.clone(), now);
                    }
                    out.push(RouteNote::ToDirect { index: i, url: url.clone(), stage: st });
                } else if grew && cur.switch_id - prev.switch_id >= 2 {
                    // Туда и обратно между двумя взглядами: и на VPN мост ходил.
                    out.push(RouteNote::ToVpn { index: i, url: url.clone(), stage: fresh("vpn") });
                    out.push(RouteNote::ToDirect { index: i, url: url.clone(), stage: fresh("direct") });
                }
                if cur.refused && !prev.refused {
                    out.push(RouteNote::Refused { index: i, url: url.clone() });
                }
            }
            // После ухода с VPN: событие «VPN выключили» может прийти и позже.
            if let Some(at) = self.left.get(&key).copied() {
                if cur.vpn || now.saturating_duration_since(at) > GONE_WATCH {
                    self.left.remove(&key);
                } else if !self.gone.contains_key(&key) && fresh("direct").as_deref() == Some("vpn_gone") {
                    self.gone.insert(key.clone(), now);
                }
            }
            if let Some(at) = self.gone.get(&key).copied() {
                if now.saturating_duration_since(at) > GONE_WATCH || cur.vpn {
                    self.gone.remove(&key);
                } else if u["healthy"] == false {
                    self.gone.remove(&key);
                    self.left.remove(&key);
                    out.push(RouteNote::VpnGoneDown { index: i, url: url.clone() });
                }
            }
            self.seen.insert(key, cur);
        }
        out
    }

    /// Пора ли уведомление о переходе на VPN для прокси №`index`: не чаще раза
    /// в NOTIFY_DEDUP (в том числе после перезапуска моста, паузы и
    /// повторного включения).
    pub fn toast_due(&mut self, index: usize, ident: Option<&String>, url: &str, now: Instant) -> bool {
        if !NOTIFY_ON_SWITCH {
            return false;
        }
        let key = key_of(index, ident, url);
        let due = self.toasted.get(&key).is_none_or(|t| now.saturating_duration_since(*t) >= NOTIFY_DEDUP);
        if due {
            self.toasted.insert(key, now);
        }
        due
    }
}

/// Статистика (анонимная, флаг vu): мост шёл к прокси через VPN с прошлой
/// принятой отметки. Отметка в настройках ставится, как только путь через
/// VPN замечен, и снова - после каждой принятой отметки (её снимает
/// telemetry), а не раз в сутки: путь через VPN, который держится и после
/// отправки, и через полночь, и после перезапуска программы, попадёт в
/// следующую отметку.
#[derive(Debug, Default)]
pub struct UsageMark {
    /// В настройках vpn_used уже стоит (знаем это в этом процессе).
    marked: bool,
}

impl UsageMark {
    /// Нужно ли записать vpn_used сейчас.
    pub fn due(&self, via_vpn: bool) -> bool {
        via_vpn && !self.marked
    }

    /// Записали.
    pub fn done(&mut self) {
        self.marked = true;
    }

    /// Отметка ушла и принята, vpn_used снят: следующий путь через VPN -
    /// снова отметить.
    pub fn sent(&mut self) {
        self.marked = false;
    }
}

static USAGE: Mutex<UsageMark> = Mutex::new(UsageMark { marked: false });

/// Статистика (флаги vu и vs): переходы на VPN - сразу; «шёл через VPN» -
/// как только замечен после прошлой принятой отметки. Запись в настройки
/// только при событии.
pub fn note_usage(via_vpn: bool, switches: u32) {
    let mut mark = USAGE.lock().unwrap_or_else(|e| e.into_inner());
    // Переход на VPN - тоже путь через VPN (даже если к тику мост уже вернулся).
    if switches == 0 && !mark.due(via_vpn) {
        return;
    }
    let r = settings::update_telemetry(|t| {
        t.vpn_used = true;
        t.vpn_switches = t.vpn_switches.saturating_add(switches);
    });
    match r {
        Ok(_) => mark.done(),
        Err(e) => tracing::info!("запасной путь к прокси: статистика: {e}"),
    }
}

/// Отметка статистики принята и vpn_used снят (telemetry): путь через VPN,
/// если он ещё держится, отметить заново на следующем тике монитора.
pub fn usage_sent() {
    USAGE.lock().unwrap_or_else(|e| e.into_inner()).sent();
}

/// Тесты: память монитора «vpn_used уже записан».
#[cfg(test)]
pub fn usage_marked_for_test(marked: bool) {
    USAGE.lock().unwrap_or_else(|e| e.into_inner()).marked = marked;
}

/// Тесты: записал бы монитор vpn_used сейчас.
#[cfg(test)]
pub fn usage_due_for_test(via_vpn: bool) -> bool {
    USAGE.lock().unwrap_or_else(|e| e.into_inner()).due(via_vpn)
}

/// Хоть один прокси сейчас идёт через VPN: решение моста «через VPN» и
/// туннель, через который можно идти (usable). VPN на миг пропал или туннель
/// ещё не одобрен - мост ходит как в 1.0.
pub fn any_via_vpn(raw: &Value) -> bool {
    raw["vpn_route"]["usable"] == true
        && raw["upstreams"].as_array().is_some_and(|ups| ups.iter().any(|u| u["route"]["path"] == "vpn"))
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

// ─── Отчёт поддержки ─────────────────────────────────────────────

/// Есть ли в имени прокси адрес: IP, «host:port», адрес со схемой или
/// логином, имя сервера («proxy.example.com»), сам хост этого прокси - целиком
/// или словом среди других («VPS 5.6.7.8»). Такое имя в журнал и отчёт не
/// пишем (как в журнале связи: у прокси без подписи имя - его адрес).
fn looks_like_address(label: &str, url: &str) -> bool {
    let own = host_key(url);
    let address = |word: &str| {
        let w = word.trim_matches(['[', ']', '(', ')', '«', '»', '"', '\'']);
        let bare = w.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let port = w.rsplit_once(':').is_some_and(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
        !w.is_empty()
            && (w.parse::<std::net::IpAddr>().is_ok()
                || bare.parse::<std::net::IpAddr>().is_ok()
                || port
                || w.contains("://")
                || w.contains('@')
                || domain_like(bare)
                || (!own.is_empty() && host_key(bare) == own))
    };
    let l = label.trim();
    address(l) || l.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '«' | '»' | '"' | '/' | '|')).any(address)
}

/// Слово похоже на имя сервера: латиница, цифры и дефисы через точки,
/// в конце - буквенная зона («proxy.example.com», «vps-1.de»).
fn domain_like(w: &str) -> bool {
    let parts: Vec<&str> = w.split('.').collect();
    parts.len() >= 2
        && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && parts.last().is_some_and(|z| z.len() >= 2 && z.chars().all(|c| c.is_ascii_alphabetic()))
}

/// Подпись человека у прокси с адресом `url` (как в настройках), если она не
/// адрес. Для журнала связи и отчёта: адресов прокси там нет.
pub fn label_of(s: &Settings, url: &str) -> Option<String> {
    s.proxy_labels
        .get(url)
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !looks_like_address(l, url))
        .map(|l| l.chars().take(40).collect())
}

/// Как назвать прокси №i в блоке отчёта: «прокси №N» и подпись человека, если
/// она не адрес. Подписи - только в отчёте для себя (`redact` - без них, как
/// в разделе «Прокси»). Ни адреса, ни логина.
fn report_name(s: &Settings, i: usize, redact: bool) -> String {
    let n = format!("прокси №{}", i + 1);
    if redact {
        return n;
    }
    let url = settings::bridge_upstreams(s).get(i).cloned().unwrap_or_default();
    match label_of(s, &url) {
        Some(l) => format!("{n} «{l}»"),
        None => n,
    }
}

/// Блок «Запасной путь к прокси» в отчёте. `health` - /healthz общего входа.
/// Прокси - по номеру (и подписи человека), без адресов прокси, VPN и
/// интерфейсов; имя VPN для сервера - только известная марка.
pub fn report_block(s: &Settings, health: Option<&Value>, vpn: &VpnStatus, redact: bool) -> String {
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
            let label = report_name(s, i, redact);
            let step = |v: &Value| match v["ok"].as_bool() {
                Some(true) => format!("да ({} с назад)", v["age_sec"].as_u64().unwrap_or(0)),
                Some(false) => format!("нет: {} ({} с назад)", v["stage"].as_str().unwrap_or("?"), v["age_sec"].as_u64().unwrap_or(0)),
                None => "не пробовал".to_string(),
            };
            let _ = writeln!(
                r,
                "  {label}: путь {}, переходов {}, восстановлен {}, через VPN не вышло {}, отказ через VPN {}, Happ напрямую {}, напрямую {}; через VPN {}{}",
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
                    "  {} с назад: прокси №{} {} -> {} ({})",
                    e["age_sec"].as_u64().unwrap_or(0),
                    e["upstream"].as_u64().unwrap_or(0) + 1,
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

    /// /healthz, как его отдаёт мост 1.20: туннель есть и одобрен программой.
    fn health(route: Value) -> Value {
        json!({
            "vpn_route": { "enabled": true, "tunnel": "wg0", "tunnel_index": 20, "tunnel_gen": 5, "tunnels": 1, "usable": true, "events": [], "stats": {} },
            "upstreams": [{ "url": "http://5.6.7.8:8080", "healthy": true, "route": route }],
        })
    }

    fn route(path: &str, switch_id: u64) -> Value {
        json!({ "path": path, "switched": path == "vpn", "switch_id": switch_id, "restored": false, "via_failed": false,
                "via_refused": false, "direct_unknown": null, "direct": null, "vpn": null, "excluded_in_happ": false })
    }

    /// Событие моста: прокси №0 сменил путь `age` секунд назад.
    fn event(age: u64, to: &str, stage: &str) -> Value {
        let from = if to == "vpn" { "direct" } else { "vpn" };
        json!({ "age_sec": age, "upstream": 0, "from": from, "to": to, "stage": stage })
    }

    /// Туннель, каким его видит мост (bypass_route).
    fn tunnel(name: &str, index: u32) -> crate::net_bypass::Bypass {
        crate::net_bypass::Bypass {
            index: 7,
            iface: "Wi-Fi".into(),
            tunnel: name.into(),
            tunnel_index: index,
            gateway: "192.168.1.1".into(),
            gateway_id: String::new(),
            tunnels: 1,
        }
    }

    const URL: &str = "http://5.6.7.8:8080";

    fn ids() -> Vec<String> {
        vec![crate::bridge_rules::proxy_ident("http://u:p@5.6.7.8:8080")]
    }

    fn to_vpn(stage: Option<&str>) -> RouteNote {
        RouteNote::ToVpn { index: 0, url: URL.into(), stage: stage.map(str::to_string) }
    }

    fn to_direct(stage: Option<&str>) -> RouteNote {
        RouteNote::ToDirect { index: 0, url: URL.into(), stage: stage.map(str::to_string) }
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
        let none = state(&conf(Some(true)), None, &VpnStatus::default());
        assert!(!none.supported && !none.bridge_installed, "мост не ответил: про установленный узнаёт read() по версии");
        let old = json!({ "upstreams": [{ "url": "x" }] });
        assert!(!state(&conf(Some(true)), Some(&old), &VpnStatus::default()).supported);
        // Мост на системе без поддержки отдаёт null.
        let linux = json!({ "vpn_route": null, "upstreams": [] });
        assert!(!state(&conf(Some(true)), Some(&linux), &VpnStatus::default()).supported);
        let st = state(&conf(Some(true)), Some(&health(route("direct", 0))), &VpnStatus::default());
        assert_eq!(st.supported, supported());
        assert_eq!(st.active, supported());
        assert_eq!(st.bridge_installed, supported(), "ответил с vpn_route - умеет");
        assert!(BRIDGE_MIN >= (1, 20, 0));
    }

    /// Правила моста: выключено - полей нет вовсе (текст как у 1.0).
    #[test]
    fn rules_fields_only_when_on() {
        let ctx = RulesCtx::default();
        let mut reset = conf(None);
        reset.vpn_reset = 3;
        let with_tunnel = RulesCtx { tunnel: Some(ApprovedTunnel { name: "wg0".into(), index: 20, gen: 5 }), ..Default::default() };
        assert!(rules_fields(&conf(None), Some(&ctx)).is_empty());
        assert!(rules_fields(&conf(Some(false)), Some(&with_tunnel)).is_empty());
        assert!(rules_fields(&reset, Some(&with_tunnel)).is_empty(), "выключено - ни туннеля, ни vpn_reset");
        assert!(rules_fields(&conf(Some(true)), None).is_empty());
        let on = rules_fields(&conf(Some(true)), Some(&ctx));
        if supported() {
            assert_eq!(on, vec![("vpn_fallback", Value::Bool(true))], "туннеля нет - не одобряем ничего");
        } else {
            assert!(on.is_empty());
        }
    }

    /// Мосту одобряется ровно тот туннель, что сейчас забирает трафик, и
    /// только если это не рабочий VPN. «Убрал» растит vpn_reset.
    #[test]
    fn approved_tunnel_and_reset_in_rules() {
        if !supported() {
            return;
        }
        let seen = |name: &str, index: u32, gen: u64| json!({ "tunnel": name, "tunnel_index": index, "tunnel_gen": gen });
        let happ = RulesCtx::from_status(&vpn("Happ"), Some(&tunnel("utun4", 20)), &seen("utun4", 20, 7));
        assert_eq!(happ.tunnel, Some(ApprovedTunnel { name: "utun4".into(), index: 20, gen: 7 }));
        let mut s = conf(Some(true));
        let f = rules_fields(&s, Some(&happ));
        assert_eq!(f.last(), Some(&("vpn_tunnel", json!({ "name": "utun4", "index": 20, "gen": 7 }))));
        // Happ сменился рабочим VPN с тем же utun4 (в пределах 30 с у моста):
        // программа туннель не одобряет, полей нет вовсе - пауза.
        let work = RulesCtx::from_status(&VpnStatus { work: true, ..vpn("FortiClient") }, Some(&tunnel("utun4", 20)), &seen("utun4", 20, 9));
        assert!(work.work && work.tunnel.is_none());
        assert!(rules_fields(&s, Some(&work)).is_empty());
        // Тот же VPN переподключился с другим номером - другой контекст: правила заново.
        let again = RulesCtx::from_status(&vpn("Happ"), Some(&tunnel("utun4", 21)), &seen("utun4", 21, 8));
        assert_ne!(again, happ);
        // Mac: тот же utun4 и номер после перерыва - у моста новое поколение,
        // одобрение новое (старое мост не примет).
        let after_gap = RulesCtx::from_status(&vpn("Happ"), Some(&tunnel("utun4", 20)), &seen("utun4", 20, 9));
        assert_ne!(after_gap, happ, "новое поколение - правила заново");
        assert_eq!(after_gap.tunnel.map(|t| t.gen), Some(9));
        // Мост видит другой туннель (или ещё не видит, или не ответил) - не одобряем.
        assert_eq!(RulesCtx::from_status(&vpn("Happ"), Some(&tunnel("utun4", 20)), &seen("utun5", 20, 7)).tunnel, None);
        assert_eq!(RulesCtx::from_status(&vpn("Happ"), Some(&tunnel("utun4", 20)), &seen("utun4", 21, 7)).tunnel, None);
        assert_eq!(RulesCtx::from_status(&vpn("Happ"), Some(&tunnel("utun4", 20)), &Value::Null).tunnel, None);
        assert_eq!(RulesCtx::from_status(&vpn("Happ"), Some(&tunnel("utun4", 20)), &json!({ "tunnel": "utun4", "tunnel_index": 20 })).tunnel, None, "мост без поколений");
        // Туннеля нет - одобрять нечего. Программа VPN не видит - тоже.
        assert_eq!(RulesCtx::from_status(&vpn("Happ"), None, &seen("utun4", 20, 7)).tunnel, None);
        assert_eq!(RulesCtx::from_status(&VpnStatus::default(), Some(&tunnel("utun4", 20)), &seen("utun4", 20, 7)).tunnel, None);
        s.vpn_reset = 2;
        let f = rules_fields(&s, Some(&happ));
        assert_eq!(f.last(), Some(&("vpn_reset", json!(2))));
    }

    /// Список Happ - только пока весь трафик забирает Happ; под рабочим VPN - пауза.
    #[test]
    fn happ_hosts_and_work_pause() {
        if !supported() {
            return;
        }
        let mut s = conf(Some(true));
        s.happ_direct_hosts = vec!["5.6.7.8".into(), " Proxy.Example.com. ".into(), "5.6.7.8".into()];
        let happ = RulesCtx { happ: true, ..Default::default() };
        let f = rules_fields(&s, Some(&happ));
        assert_eq!(f[1], ("vpn_direct_hosts", json!(["5.6.7.8", "proxy.example.com"])));
        assert_eq!(rules_fields(&s, Some(&RulesCtx::default())).len(), 1, "не Happ - без списка");
        assert!(rules_fields(&s, Some(&RulesCtx { work: true, ..Default::default() })).is_empty(), "рабочий VPN");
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
        assert_eq!(RulesCtx::from_status(&vpn("Happ"), None, &Value::Null), RulesCtx { happ: true, work: false, tunnel: None });
    }

    /// Правило Happ из 0.9.5-1.0.0 не запомнено: через Happ тоже не отвечает.
    /// После «Убрал» мост забывает неудачи (via_failed снят) - догадки нет.
    #[test]
    fn old_happ_rule_is_suspected() {
        let mut r = route("direct", 0);
        r["via_failed"] = json!(true);
        let st = state(&conf(Some(true)), Some(&health(r.clone())), &vpn("Happ"));
        assert_eq!(st.happ_rule_maybe, supported());
        assert!(!state(&conf(Some(true)), Some(&health(r.clone())), &vpn("Outline")).happ_rule_maybe);
        r["via_failed"] = json!(false);
        assert!(!state(&conf(Some(true)), Some(&health(r)), &vpn("Happ")).happ_rule_maybe);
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

    /// Переходы - только настоящие: растёт switch_id (и есть событие моста).
    #[test]
    fn switches_are_noticed_once() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let at = |s: u64| now + Duration::from_secs(s);
        // Первый взгляд (запуск программы) - без событий, даже если уже через VPN.
        assert!(t.observe(&health(route("vpn", 3)), &ids(), at(0)).is_empty());
        assert!(t.observe(&health(route("vpn", 3)), &ids(), at(5)).is_empty());
        let mut h = health(route("direct", 4));
        h["vpn_route"]["events"] = json!([event(1, "direct", "probe")]);
        assert_eq!(t.observe(&h, &ids(), at(10)), vec![to_direct(Some("probe"))]);
        assert!(t.observe(&h, &ids(), at(15)).is_empty(), "тот же ответ - один раз");
        let mut h = health(route("vpn", 5));
        h["vpn_route"]["events"] = json!([event(9, "direct", "probe"), event(1, "vpn", "silent")]);
        assert_eq!(t.observe(&h, &ids(), at(20)), vec![to_vpn(Some("silent"))]);
        // Туда и обратно между двумя взглядами - всё равно переход на VPN.
        assert_eq!(t.observe(&health(route("vpn", 7)), &ids(), at(25)), vec![to_vpn(None)]);
        // Путь сменился, а switch_id тот же (такого мост не отдаёт) - не переход.
        assert!(t.observe(&health(route("direct", 7)), &ids(), at(30)).is_empty());
        assert!(t.observe(&health(route("vpn", 7)), &ids(), at(35)).is_empty());
    }

    /// Мост перезапустился и сразу восстановил решение «через VPN» (restored,
    /// switch_id 0, событий нет): ни журнала, ни уведомления, ни счёта.
    #[test]
    fn bridge_restart_with_a_restored_decision_is_quiet() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let at = |s: u64| now + Duration::from_secs(s);
        t.observe(&health(route("vpn", 4)), &ids(), at(0));
        t.bridge_restarted();
        let mut restored = route("vpn", 0);
        restored["restored"] = json!(true);
        assert!(t.observe(&health(restored.clone()), &ids(), at(5)).is_empty());
        assert!(t.observe(&health(restored.clone()), &ids(), at(10)).is_empty());
        // VPN ещё не поднялся к старту моста: сначала напрямую, потом фоновый
        // круг моста восстановил решение - тоже без перехода.
        t.bridge_restarted();
        assert!(t.observe(&health(route("direct", 0)), &ids(), at(15)).is_empty());
        assert!(t.observe(&health(restored), &ids(), at(20)).is_empty());
        // Перезапуск, которого монитор не заметил: номер стал меньше - первый взгляд.
        t.observe(&health(route("vpn", 6)), &ids(), at(25));
        assert!(t.observe(&health(route("vpn", 1)), &ids(), at(30)).is_empty());
        // Настоящий переход после перезапуска замечен.
        let mut h = health(route("direct", 2));
        h["vpn_route"]["events"] = json!([event(2, "direct", "probe")]);
        assert_eq!(t.observe(&h, &ids(), at(35)), vec![to_direct(Some("probe"))]);
    }

    /// Короткое переподключение VPN (в пределах 30 с у моста): решение то же,
    /// путь «vpn», switch_id тот же, туннеля нет - ничего не происходит.
    #[test]
    fn vpn_reconnect_within_grace_is_quiet() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let at = |s: u64| now + Duration::from_secs(s);
        t.observe(&health(route("vpn", 2)), &ids(), at(0));
        let mut gap = health(route("vpn", 2));
        gap["vpn_route"]["tunnel"] = Value::Null;
        gap["vpn_route"]["tunnel_index"] = Value::Null;
        gap["vpn_route"]["tunnels"] = json!(0);
        gap["vpn_route"]["usable"] = json!(false);
        assert!(t.observe(&gap, &ids(), at(5)).is_empty());
        assert!(t.observe(&gap, &ids(), at(10)).is_empty());
        assert!(t.observe(&health(route("vpn", 2)), &ids(), at(15)).is_empty());
    }

    /// Компьютер проснулся (мост начинает с начала) - переход есть, но в журнал
    /// он не идёт: прямой путь никто не проверял. Как и смена сети и выключение.
    #[test]
    fn resume_is_not_a_return_for_the_journal() {
        let now = Instant::now();
        // Как после сна: мост начал с начала, а VPN ещё переподключается -
        // туннеля нет. Прокси потом не отвечает напрямую.
        let back = |stage: Option<&str>| {
            let mut t = Tracker::default();
            t.observe(&health(route("vpn", 2)), &ids(), now);
            let mut h = health(route("direct", 3));
            h["vpn_route"]["events"] = json!(stage.map(|s| vec![event(1, "direct", s)]).unwrap_or_default());
            h["vpn_route"]["tunnel"] = Value::Null;
            h["vpn_route"]["usable"] = json!(false);
            let notes = t.observe(&h, &ids(), now + Duration::from_secs(5));
            h["upstreams"][0]["healthy"] = json!(false);
            (notes, t.observe(&h, &ids(), now + Duration::from_secs(10)))
        };
        let (notes, later) = back(Some("resume"));
        assert_eq!(notes, vec![to_direct(Some("resume"))]);
        assert!(!journal_worthy(&notes[0]));
        assert!(later.is_empty(), "проснулся - это не «VPN выключили»");
        for st in ["network", "off", "probe"] {
            let (notes, later) = back(Some(st));
            assert_eq!(notes, vec![to_direct(Some(st))]);
            assert!(later.is_empty(), "{st}: это не «VPN выключили»");
        }
        // Та же картина без стадии - это «VPN выключили»: исключения выше не пустые.
        let (notes, later) = back(None);
        assert_eq!(notes, vec![to_direct(None)]);
        assert_eq!(later, vec![RouteNote::VpnGoneDown { index: 0, url: URL.into() }]);
        for st in ["network", "off"] {
            assert!(!journal_worthy(&to_direct(Some(st))), "{st}");
        }
        for st in [Some("probe"), Some("vpn_gone"), Some("silent"), None] {
            assert!(journal_worthy(&to_direct(st)), "{st:?}");
        }
        assert!(journal_worthy(&to_vpn(Some("silent"))));
    }

    #[test]
    fn refusal_and_vpn_gone_are_noticed() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let at = |s: u64| now + Duration::from_secs(s);
        t.observe(&health(route("vpn", 1)), &ids(), at(0));
        let mut r = route("vpn", 1);
        r["via_refused"] = json!(true);
        assert_eq!(t.observe(&health(r), &ids(), at(5)), vec![RouteNote::Refused { index: 0, url: URL.into() }]);
        // Как отдаёт мост: VPN пропал больше 30 с назад - переход и событие vpn_gone
        // в одном ответе, туннеля нет.
        let mut h = health(route("direct", 2));
        h["vpn_route"]["tunnel"] = Value::Null;
        h["vpn_route"]["usable"] = json!(false);
        h["vpn_route"]["events"] = json!([event(1, "direct", "vpn_gone")]);
        assert_eq!(t.observe(&h, &ids(), at(10)), vec![to_direct(Some("vpn_gone"))]);
        h["upstreams"][0]["healthy"] = json!(false);
        assert_eq!(t.observe(&h, &ids(), at(40)), vec![RouteNote::VpnGoneDown { index: 0, url: URL.into() }]);
        assert!(t.observe(&h, &ids(), at(45)).is_empty(), "один раз");
    }

    /// «VPN выключили» узнаём и по туннелю (его нет), и по событию vpn_gone,
    /// пришедшему позже перехода. Старое событие из кольца - не повод.
    #[test]
    fn vpn_gone_from_the_tunnel_or_a_later_event_only() {
        let now = Instant::now();
        let at = |s: u64| now + Duration::from_secs(s);
        // Туннеля, через который можно идти, нет; стадия неизвестна.
        let mut t = Tracker::default();
        t.observe(&health(route("vpn", 1)), &ids(), at(0));
        let mut h = health(route("direct", 2));
        h["vpn_route"]["usable"] = json!(false);
        h["upstreams"][0]["healthy"] = json!(false);
        assert_eq!(
            t.observe(&h, &ids(), at(5)),
            vec![to_direct(None), RouteNote::VpnGoneDown { index: 0, url: URL.into() }]
        );
        // Туннель есть, стадия ещё неизвестна; событие vpn_gone - следующим ответом.
        let mut t = Tracker::default();
        t.observe(&health(route("vpn", 1)), &ids(), at(0));
        assert_eq!(t.observe(&health(route("direct", 2)), &ids(), at(5)), vec![to_direct(None)]);
        let mut h = health(route("direct", 2));
        h["vpn_route"]["events"] = json!([event(2, "direct", "vpn_gone")]);
        assert!(t.observe(&h, &ids(), at(10)).is_empty());
        h["upstreams"][0]["healthy"] = json!(false);
        assert_eq!(t.observe(&h, &ids(), at(15)), vec![RouteNote::VpnGoneDown { index: 0, url: URL.into() }]);
        // В кольце лежит vpn_gone от прошлого раза (давно): прокси вернулся
        // напрямую по проверке, туннель на месте - не «VPN выключили».
        let mut t = Tracker::default();
        t.observe(&health(route("vpn", 3)), &ids(), at(0));
        let mut h = health(route("direct", 4));
        h["vpn_route"]["events"] = json!([event(900, "direct", "vpn_gone"), event(1, "direct", "probe")]);
        assert_eq!(t.observe(&h, &ids(), at(5)), vec![to_direct(Some("probe"))]);
        h["upstreams"][0]["healthy"] = json!(false);
        assert!(t.observe(&h, &ids(), at(10)).is_empty());
        let mut old = health(route("direct", 4));
        old["vpn_route"]["events"] = json!([event(600, "direct", "vpn_gone")]);
        old["upstreams"][0]["healthy"] = json!(false);
        assert!(t.observe(&old, &ids(), at(15)).is_empty());
    }

    /// Два прокси на одном адресе с разными логинами: у моста это разные
    /// прокси с разными путями. Ключ - номер и отпечаток, а не адрес из /healthz.
    #[test]
    fn same_address_with_another_login_is_another_proxy() {
        let ids = vec![
            crate::bridge_rules::proxy_ident("http://userA:p@gw.example:8000"),
            crate::bridge_rules::proxy_ident("http://userB:p@gw.example:8000"),
        ];
        assert_ne!(ids[0], ids[1]);
        let pair = |a: &str, b: &str, sa: u64, sb: u64| {
            json!({
                "vpn_route": { "enabled": true, "tunnel": "wg0", "tunnel_index": 20, "tunnels": 1, "usable": true, "events": [], "stats": {} },
                "upstreams": [
                    { "url": "http://gw.example:8000", "healthy": true, "route": route(a, sa) },
                    { "url": "http://gw.example:8000", "healthy": true, "route": route(b, sb) },
                ],
            })
        };
        let mut t = Tracker::default();
        let now = Instant::now();
        assert!(t.observe(&pair("vpn", "direct", 1, 0), &ids, now).is_empty());
        for s in 1..20 {
            assert!(t.observe(&pair("vpn", "direct", 1, 0), &ids, now + Duration::from_secs(5 * s)).is_empty(), "тик {s}");
        }
        // Второй перешёл на VPN - замечен только он.
        let notes = t.observe(&pair("vpn", "vpn", 1, 1), &ids, now + Duration::from_secs(200));
        assert_eq!(notes, vec![RouteNote::ToVpn { index: 1, url: "http://gw.example:8000".into(), stage: None }]);
        // Уведомление у каждого своё.
        let then = now + Duration::from_secs(200);
        assert!(t.toast_due(0, ids.first(), "http://gw.example:8000", then) == NOTIFY_ON_SWITCH);
        assert!(t.toast_due(1, ids.get(1), "http://gw.example:8000", then) == NOTIFY_ON_SWITCH);
    }

    /// Одно уведомление на прокси за 10 минут, в том числе после перезапуска
    /// моста, паузы под рабочим VPN и выключения-включения настройки.
    #[test]
    fn toast_is_deduplicated() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let a = ids();
        assert_eq!(t.toast_due(0, a.first(), URL, now), NOTIFY_ON_SWITCH);
        assert!(!t.toast_due(0, a.first(), URL, now + Duration::from_secs(60)));
        assert_eq!(t.toast_due(1, None, "http://9.9.9.9:80", now), NOTIFY_ON_SWITCH);
        t.bridge_restarted();
        assert!(!t.toast_due(0, a.first(), URL, now + Duration::from_secs(120)));
        t.forget_paths();
        assert!(!t.toast_due(0, a.first(), URL, now + Duration::from_secs(180)), "пауза не сбрасывает память");
        assert_eq!(t.toast_due(0, a.first(), URL, now + NOTIFY_DEDUP), NOTIFY_ON_SWITCH);
    }

    /// Мост перезапустился: прежний путь и номера переходов не в счёт -
    /// ни ложного «снова напрямую», ни пропущенного перехода на VPN.
    #[test]
    fn bridge_restart_is_a_fresh_look() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let at = |s: u64| now + Duration::from_secs(s);
        t.observe(&health(route("vpn", 4)), &ids(), at(0));
        t.bridge_restarted();
        assert!(t.observe(&health(route("direct", 0)), &ids(), at(5)).is_empty(), "не «снова напрямую»");
        assert_eq!(t.observe(&health(route("vpn", 1)), &ids(), at(10)).len(), 1, "новый переход замечен");
        // Пауза или выключение (мост не применяет) - тоже первый взгляд потом.
        t.forget_paths();
        assert!(t.observe(&health(route("direct", 2)), &ids(), at(15)).is_empty());
    }

    /// vu: путь через VPN отмечается снова после каждой принятой отметки -
    /// и в тот же день, и через полночь, и после перезапуска программы.
    #[test]
    fn vpn_usage_is_marked_after_every_sent_ping() {
        let mut m = UsageMark::default();
        assert!(!m.due(false));
        assert!(m.due(true));
        m.done();
        assert!(!m.due(true), "уже стоит - второй раз не пишем");
        m.sent(); // отметка ушла, vpn_used снят - в тот же день
        assert!(m.due(true), "мост всё ещё через VPN - отметить снова");
        m.done();
        // Перезапуск программы: память с нуля, запись одна.
        let fresh = UsageMark::default();
        assert!(fresh.due(true));
    }

    /// «Шёл через VPN» (vu) - только когда мост правда идёт через VPN.
    #[test]
    fn via_vpn_needs_a_usable_tunnel() {
        assert!(any_via_vpn(&health(route("vpn", 1))));
        assert!(!any_via_vpn(&health(route("direct", 1))));
        let mut gap = health(route("vpn", 1));
        gap["vpn_route"]["usable"] = json!(false);
        assert!(!any_via_vpn(&gap), "VPN на миг пропал - решение ждёт, а идём как в 1.0");
    }

    /// Перепроверка VPN одна за раз, но просьба во время идущей не теряется.
    #[test]
    fn vpn_recheck_is_never_lost() {
        let mut r = Recheck::default();
        assert!(r.request(), "начать сразу");
        assert!(!r.request(), "уже идёт");
        assert!(!r.request());
        assert!(r.finished(), "просили ещё - снова");
        assert!(!r.finished(), "больше не просили - конец");
        assert!(r.request());
        assert!(!r.finished());
    }

    /// Смену VPN монитор замечает по имени, номеру туннеля и их числу.
    #[test]
    fn tunnel_signature_sees_every_change() {
        let h = health(route("direct", 0));
        let base = TunnelSig::of(&h);
        let changed = |f: &dyn Fn(&mut Value)| {
            let mut x = h.clone();
            f(&mut x);
            TunnelSig::of(&x) != base
        };
        assert!(!changed(&|_| {}));
        assert!(changed(&|x| x["vpn_route"]["tunnel"] = Value::Null), "пропал");
        assert!(changed(&|x| x["vpn_route"]["tunnel"] = json!("utun5")), "другое имя");
        assert!(changed(&|x| x["vpn_route"]["tunnel_index"] = json!(21)), "тот же utun, другой номер");
        assert!(changed(&|x| x["vpn_route"]["tunnel_gen"] = json!(6)), "тот же utun и номер после перерыва");
        assert!(changed(&|x| x["vpn_route"]["tunnels"] = json!(2)), "второй VPN");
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
        // Путь через VPN единственный (fake-ip, CGNAT, VPN режет прямой путь):
        // его неудачи достаточно - прямой путь не пробуется вовсе.
        for class in ["fake_ip", "cgnat", "vpn_blocks_direct"] {
            let mut only = route("vpn", 1);
            only["via_failed"] = json!(true);
            only["direct_unknown"] = json!(class);
            assert!(both_failed(&only), "{class}");
            only["via_failed"] = json!(false);
            assert!(!both_failed(&only), "{class}: через VPN работает");
        }
        // Второго пути нет вовсе (IPv6, свой адрес, имя не нашлось) - мост через VPN не ходит.
        let mut v6 = route("direct", 0);
        v6["direct_unknown"] = json!("ipv6");
        assert!(!both_failed(&v6));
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

    /// Отчёт: коды и счётчики; прокси - по номеру и подписи, без адресов
    /// прокси, VPN и интерфейсов.
    #[test]
    fn report_has_codes_without_addresses() {
        let mut h = health(route("vpn", 2));
        h["upstreams"][0]["route"]["direct"] = json!({ "ok": false, "age_sec": 5, "stage": "silent" });
        h["upstreams"][0]["route"]["vpn"] = json!({ "ok": true, "age_sec": 1, "stage": "ok" });
        h["vpn_route"]["stats"] = json!({ "switches": 2, "to_vpn": 1, "to_direct": 1, "via_failed": 0, "tunnel_ok": 9, "tunnel_fail": 0 });
        h["vpn_route"]["events"] = json!([{ "age_sec": 60, "upstream": 0, "from": "direct", "to": "vpn", "stage": "silent" }]);
        h["vpn_bypass"] = json!({ "tunnel": "Офис Иванова", "via": "Wi-Fi", "ok": false });
        let mut s = conf(Some(true));
        let r = report_block(&s, Some(&h), &vpn("Рабочий"), true);
        if !supported() {
            assert!(r.contains("На этой системе нет"));
            return;
        }
        assert!(r.contains("Настройка: включён"), "{r}");
        assert!(r.contains("VPN на весь трафик: да (<vpn>)"), "{r}");
        assert!(r.contains("  прокси №1: путь через VPN, переходов 2"), "{r}");
        assert!(r.contains("60 с назад: прокси №1 напрямую -> VPN (silent)"), "{r}");
        assert!(r.contains("Переходов: 2 (на VPN 1, обратно 1)"), "{r}");
        assert!(r.contains("Обход VPN 1.0: удаётся: нет"), "{r}");
        assert!(!r.contains("Иванова") && !r.contains("wg0"), "{r}");
        assert!(!r.contains("5.6.7.8") && !r.contains("8080"), "адреса прокси нет: {r}");
        // Подпись человека - только в отчёте для себя и только если она не адрес.
        let url = "http://u:p@5.6.7.8:8080".to_string();
        s.proxy_labels.insert(url.clone(), "Финляндия".into());
        assert!(report_block(&s, Some(&h), &vpn("Happ"), false).contains("  прокси №1 «Финляндия»: путь"));
        assert!(!report_block(&s, Some(&h), &vpn("Happ"), true).contains("Финляндия"), "для сервера - без подписей");
        for addr in ["5.6.7.8", "5.6.7.8:8080", "http://5.6.7.8:8080", "[2001:db8::1]", "gw.example:3128"] {
            s.proxy_labels.insert(url.clone(), addr.into());
            let r = report_block(&s, Some(&h), &vpn("Happ"), false);
            assert!(r.contains("  прокси №1: путь"), "{addr}: {r}");
            assert!(!r.contains(addr), "{addr}: {r}");
        }
        // Адрес словом среди других - тоже адрес: подписи нет ни в отчёте, ни в журнале.
        for label in [
            "VPS 5.6.7.8",
            "Германия 45.12.3.4:3128 запасной",
            "запасной (proxy.example.com)",
            "5.6.7.8, Германия",
            "Офис [2001:db8::1]",
            "сервер vps-1.de",
            "user@host запасной",
        ] {
            s.proxy_labels.insert(url.clone(), label.into());
            let r = report_block(&s, Some(&h), &vpn("Happ"), false);
            assert!(r.contains("  прокси №1: путь"), "{label}: {r}");
            assert_eq!(label_of(&s, &url), None, "{label}");
        }
        for label in ["Финляндия v1.2", "Офис - Москва", "Германия, запасной", "№2 (быстрый)"] {
            s.proxy_labels.insert(url.clone(), label.into());
            assert_eq!(label_of(&s, &url).as_deref(), Some(label), "обычная подпись остаётся");
        }
    }
}
