//! Пул прокси и назначения по сервисам.

#![allow(unused_imports)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::apps::{self, AppProfile, AppProfileStatus, ShortcutTarget};
use crate::env_proxy::{self, GlobalProxyEnv};
use crate::firewall::{self, KillswitchStatus};
use crate::proxy::{self, ProxyCheckResult, ProxyConfig};
use crate::settings::{self, Settings};
use crate::shim::{self, ShimStatus, ShimTestResult};

use super::*;

// ─── Прокси-пул (до 5 upstream'ов + назначения по сервисам) ──────

/// Состояние одного прокси из пула: TCP-пинг (мс) и настоящий запрос через
/// него. Открытый порт ещё не значит «работает»: мёртвый у провайдера прокси
/// часто принимает соединение и молчит - пинг у него красивый.
#[derive(Debug, Serialize)]
pub struct ProxyPing {
    pub url: String,
    pub host: String,
    pub port: u16,
    /// TCP-connect, мс. None - порт не ответил.
    pub ms: Option<u64>,
    /// Запрос через прокси прошёл. None - не проверяли (порт не ответил /
    /// URL не разобрать), тогда судить по `ms`.
    pub alive: Option<bool>,
    /// Почему не работает - человеческой строкой.
    pub error: Option<String>,
    /// Резерв какого прокси пула (индекс); None - сам прокси пула.
    pub backup_of: Option<usize>,
    /// Соединение через прокси замирает на первых килобайтах (нашла проверка
    /// по просьбе человека). Мост такой прокси считает живым: его подключения
    /// открываются, - поэтому окно здесь верит проверке, а не мосту.
    pub stalled: bool,
    /// Прокси отвечает только через VPN: мимо VPN не ответил, через VPN - да
    /// (проверка программы или путь, который выбрал мост). Окно предлагает
    /// запасной путь, а не «выключите VPN».
    pub via_vpn: bool,
    /// Каким путём шла проверка (для отчёта поддержки, в UI не уходит).
    #[serde(skip)]
    pub path: crate::diagnostics::CheckPath,
}

/// Прокси ответил только через VPN (по пути проверки).
pub(crate) fn answers_only_via_vpn(path: crate::diagnostics::CheckPath, ok: bool) -> bool {
    use crate::diagnostics::CheckPath;
    path == CheckPath::BypassRefused || (path == CheckPath::BridgeVpn && ok)
}

/// То же для итога проверки: ещё и когда проверка шла сразу обычным путём,
/// потому что недавно мимо VPN не пустило (те же 10 минут, что у моста 1.0).
pub(crate) fn ping_via_vpn(path: crate::diagnostics::CheckPath, ok: bool) -> bool {
    answers_only_via_vpn(path, ok)
        || (ok && path == crate::diagnostics::CheckPath::Plain && crate::net_bypass::prefer_plain_left().is_some())
}

/// Прокси ответил 403 вместо сайта: не оплачен или пускает только с
/// разрешённых адресов (логин у прокси есть всегда: без него адрес не сохранить).
pub(crate) const REFUSED: &str = "Прокси отказал в доступе";
/// Через прокси проходят первые килобайты, потом данные встают.
pub(crate) const STALL_TEXT: &str = "Соединение с сервером замирает: сеть этого хостинга ограничена";

/// SOCKS5: имя сайта пусть разрешает сам прокси (socks5h), как мост. Иначе
/// проверка зависела бы от DNS страны пользователя - в части стран он
/// подменяет или режет ответы, и рабочий прокси выглядел «мёртвым».
fn remote_dns(url: &str) -> String {
    match url.strip_prefix("socks5://") {
        Some(rest) => format!("socks5h://{rest}"),
        None => url.to_string(),
    }
}

/// Настоящий запрос через прокси: маленький ответ 204 без TLS (быстро и
/// дёшево по трафику). Работает - если ответил сам сайт (2xx).
#[cfg(test)]
async fn probe_through(url: &str) -> Result<(), String> {
    probe_through_path(url).await.0
}

/// То же и каким путём шла проверка (для отчёта поддержки).
pub(crate) async fn probe_through_path(url: &str) -> (Result<(), String>, crate::diagnostics::CheckPath) {
    use crate::diagnostics::CheckPath;
    let url = remote_dns(url);
    let (host, port) = proxy_host_port(&url);
    // Как идти: решено вне async-потока (на Mac route() - netstat, с запасным
    // путём - ещё /healthz моста).
    let plan = crate::net_bypass::plan(&host, port).await;
    let builder = || -> Result<reqwest::ClientBuilder, String> {
        let proxy = reqwest::Proxy::all(&url).map_err(|e| format!("Неверный адрес прокси: {e}"))?;
        Ok(reqwest::Client::builder()
            .proxy(proxy)
            // Перенаправление - не ответ сайта: так прокси уводит на свою
            // страницу входа или оплаты.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(8)))
    };
    let client = |b: reqwest::ClientBuilder| b.build().map_err(|e| format!("Внутренняя ошибка: {e}"));
    let first = match builder() {
        Ok(b) => b,
        Err(e) => return (Err(e), CheckPath::Plain),
    };
    let text = |r: Result<(), ProbeErr>| r.map_err(|e| e.text);
    // VPN включён - проверяем мимо него, как ходит мост. Мимо не пустил -
    // ещё раз обычным путём.
    let (b, bound) = crate::net_bypass::apply(first, &plan);
    let r = match client(b) {
        Ok(c) => probe_with(c).await,
        Err(e) => Err(ProbeErr::other(e)),
    };
    // Мост идёт к прокси через VPN - проверка шла так же.
    if plan.via_vpn {
        return (text(r), CheckPath::BridgeVpn);
    }
    // Мост решил идти напрямую, и прокси ответил сам (логин, отказ): дело не
    // в VPN, обычным путём ответ будет тот же.
    if bound && plan.decides && r.as_ref().is_err_and(|e| e.answered()) {
        return (text(r), CheckPath::Bypass);
    }
    if bound && r.is_err() {
        let plain = match builder().and_then(client) {
            Ok(c) => probe_with(c).await,
            Err(e) => Err(ProbeErr::other(e)),
        };
        if plain.is_ok() {
            crate::net_bypass::note_blocked();
            return (Ok(()), CheckPath::BypassRefused);
        }
        // Не прошло ни так, ни так: дело не в VPN.
        return (text(plain), CheckPath::BothFailed);
    }
    (text(r), if bound { CheckPath::Bypass } else { CheckPath::Plain })
}

/// Хост и порт прокси из адреса.
fn proxy_host_port(url: &str) -> (String, Option<u16>) {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    let hostport = rest.split('/').next().unwrap_or(rest);
    let port = hostport.rsplit_once(':').and_then(|(_, p)| p.parse().ok());
    (proxy_host(url), port)
}

/// Почему проверка не прошла: вид (решения) и текст (человеку).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProbeErr {
    pub kind: ProbeKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbeKind {
    /// Порт открыт, данных нет.
    Silent,
    /// Не подключились или соединение закрылось.
    Closed,
    /// Прокси отказал сам (403 и другие коды вместо ответа сайта).
    Refused,
    /// Прокси не принял логин или пароль.
    Auth,
    /// Прокси не открыл соединение с сайтом (CONNECT) или ответил ошибкой 5xx.
    Tunnel,
    Other,
}

impl ProbeErr {
    fn new(kind: ProbeKind, text: impl Into<String>) -> Self {
        ProbeErr { kind, text: text.into() }
    }

    fn other(text: impl Into<String>) -> Self {
        ProbeErr::new(ProbeKind::Other, text)
    }

    /// Ответил сам прокси: значит, до него дошли.
    fn answered(&self) -> bool {
        matches!(self.kind, ProbeKind::Refused | ProbeKind::Auth | ProbeKind::Tunnel)
    }
}

/// Хост прокси из адреса (для решения, обходить ли VPN).
fn proxy_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    let hostport = rest.split('/').next().unwrap_or(rest);
    match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => h.to_string(),
        _ => hostport.to_string(),
    }
}

/// Цели быстрой проверки: все отвечают 204. Несколько - прокси (или сеть)
/// иногда режет конкретный хост или обычный http; последняя - https (CONNECT).
const PROBE_TARGETS: &[&str] = &[
    "http://cp.cloudflare.com/generate_204",
    "http://www.gstatic.com/generate_204",
    "https://www.google.com/generate_204",
];

/// Прокси отказал сам (код вместо ответа сайта) - причина по-русски. Код
/// человеку ничего не говорит: он в журнале.
fn refusal_text(code: u16) -> String {
    match code {
        407 => "Прокси не принял логин или пароль".into(),
        403 => format!("{REFUSED} (403)"),
        _ => {
            tracing::warn!("проверка прокси: прокси ответил кодом {code} вместо ответа сайта");
            "Прокси не пустил к сайту проверки".into()
        }
    }
}

/// Прокси ответил на CONNECT кодом, но не 200 и не 407 (код reqwest не отдаёт).
fn is_tunnel_refused(e: &reqwest::Error) -> bool {
    format!("{e:?}").to_lowercase().contains("tunnelunsuccessful")
}

async fn probe_with(client: reqwest::Client) -> Result<(), ProbeErr> {
    let mut last = ProbeErr::other("");
    // Отказ самого прокси (403 и т.п.): важнее, чем «не подключился» к другой цели.
    let mut refused: Option<u16> = None;
    for target in PROBE_TARGETS {
        match client.get(*target).send().await {
            // Цели отвечают 204: работает, только если ответил сам сайт.
            Ok(r) if r.status().is_success() => return Ok(()),
            Ok(r) if r.status().as_u16() == 407 => return Err(ProbeErr::new(ProbeKind::Auth, refusal_text(407))),
            Ok(r) if r.status().is_server_error() => {
                last = ProbeErr::new(ProbeKind::Tunnel, format!("Прокси ответил ошибкой {}", r.status().as_u16()))
            }
            Ok(r) => {
                refused.get_or_insert(r.status().as_u16());
            }
            Err(e) if is_bad_auth(&e) => return Err(ProbeErr::new(ProbeKind::Auth, refusal_text(407))),
            // Молчит - другие цели не помогут, а ожидание умножится. Так бывает,
            // если сервер завис, или провайдер не пропускает к нему данные.
            Err(e) if e.is_timeout() => {
                return Err(ProbeErr::new(
                    ProbeKind::Silent,
                    "Порт открыт, но прокси молчит: сервер завис или ваш провайдер не пропускает к нему данные",
                ))
            }
            Err(e) if is_tunnel_refused(&e) => {
                if last.text.is_empty() {
                    last = ProbeErr::new(ProbeKind::Tunnel, "Прокси не открыл соединение с сайтом");
                }
            }
            // Ответ самого прокси (ошибка 5xx) говорит больше, чем «не подключился».
            Err(e) if e.is_connect() => {
                if last.kind != ProbeKind::Tunnel {
                    last = ProbeErr::new(ProbeKind::Closed, "Не удалось подключиться к прокси");
                }
            }
            Err(e) => last = ProbeErr::other(format!("Ошибка: {e}")),
        }
    }
    match refused {
        Some(407) => Err(ProbeErr::new(ProbeKind::Auth, refusal_text(407))),
        Some(code) => Err(ProbeErr::new(ProbeKind::Refused, refusal_text(code))),
        None => Err(last),
    }
}

// ─── Соединение замирает ─────────────────────────────────────────

/// Сколько скачать, чтобы заметить замирание. Сети хостингов бывают
/// ограничены так: соединение открывается, первые 14-40 КБ проходят, потом
/// данные пропадают, и оно висит до тайм-аута. Ответ 204 такая сеть
/// пропускает, поэтому нужен ответ побольше.
const STALL_BYTES: u64 = 128 * 1024;
/// Столько без новых данных - соединение встало.
const STALL_IDLE: std::time::Duration = std::time::Duration::from_secs(5);
/// Потолок одной загрузки: медленный, но живой прокси не замирает.
const STALL_MAX: std::time::Duration = std::time::Duration::from_secs(12);
/// Ответ сервера ждём не дольше.
const STALL_ANSWER: std::time::Duration = std::time::Duration::from_secs(8);
/// Серверы замера скорости (SPEED_TARGETS), но ровно STALL_BYTES: у Cloudflare -
/// параметром, у OVH - заголовком Range. Обе загрузки разом: дошла хоть одна -
/// соединение не замирает.
const STALL_TARGETS: &[&str] = &["https://speed.cloudflare.com/__down?bytes=131072", "https://proof.ovh.net/files/100Mb.dat"];

/// Чем кончилась загрузка проверки на замирание.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// Дошла до конца или шла медленно, но без остановок.
    Ok,
    /// Данные шли и встали или оборвались: столько байт пришло.
    Stalled(u64),
    /// Не понять: отказал сервер или прокси, ответа не было вовсе.
    Unknown,
}

/// Скачать через прокси STALL_BYTES и заметить, встали ли данные.
async fn stall_fetch(client: reqwest::Client, target: &str, idle: std::time::Duration) -> Flow {
    use std::time::Instant;
    let req = client.get(target).header(reqwest::header::RANGE, format!("bytes=0-{}", STALL_BYTES - 1));
    let mut resp = match tokio::time::timeout(STALL_ANSWER, req.send()).await {
        Ok(Ok(r)) if r.status().is_success() => r,
        // Отказ или нет ответа вовсе: замирание этим не доказать.
        _ => return Flow::Unknown,
    };
    let start = Instant::now();
    let mut bytes = 0u64;
    while bytes < STALL_BYTES {
        let left = STALL_MAX.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Flow::Ok;
        }
        let wait = idle.min(left);
        match tokio::time::timeout(wait, resp.chunk()).await {
            Ok(Ok(Some(c))) => bytes += c.len() as u64,
            Ok(Ok(None)) => return Flow::Ok,
            Ok(Err(_)) => return Flow::Stalled(bytes),
            // Кончился потолок, а не терпение: данные шли.
            Err(_) if wait < idle => return Flow::Ok,
            Err(_) => return Flow::Stalled(bytes),
        }
    }
    Flow::Ok
}

/// Итог: Some(true) - замирает, Some(false) - нет, None - не понять. Хватит
/// одной загрузки до конца, чтобы сказать «нет»; «замирает» - если ни одна
/// не дошла, а хотя бы одна встала.
fn stall_verdict(flows: &[Flow]) -> Option<bool> {
    if flows.contains(&Flow::Ok) {
        Some(false)
    } else if flows.iter().any(|f| matches!(f, Flow::Stalled(_))) {
        Some(true)
    } else {
        None
    }
}

/// План пути для загрузок через прокси (тем же путём, что мост).
async fn plan_for(url: &str) -> crate::net_bypass::PathPlan {
    let (host, port) = proxy_host_port(url);
    crate::net_bypass::plan(&host, port).await
}

/// Клиент через прокси мимо VPN, если пинг не выяснил, что VPN туда не
/// пускает (или мост идёт напрямую). На каждую загрузку свой: общий свёл
/// бы их в одно соединение.
fn bypass_client(url: &str, plan: &crate::net_bypass::PathPlan) -> Result<reqwest::Client, String> {
    let proxy = reqwest::Proxy::all(url).map_err(|e| format!("Неверный адрес прокси: {e}"))?;
    let b = reqwest::Client::builder().proxy(proxy).connect_timeout(std::time::Duration::from_secs(6));
    let (b, _) = crate::net_bypass::apply(b, plan);
    b.build().map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Замирает ли соединение через прокси: загрузки с разных серверов разом.
async fn stall_through(url: &str, targets: &[&str], idle: std::time::Duration) -> Option<bool> {
    let url = remote_dns(url);
    let plan = plan_for(&url).await;
    let mut set = tokio::task::JoinSet::new();
    for target in targets {
        let client = bypass_client(&url, &plan).ok()?;
        let target = target.to_string();
        set.spawn(async move { stall_fetch(client, &target, idle).await });
    }
    let mut flows = Vec::new();
    while let Some(r) = set.join_next().await {
        let flow = r.unwrap_or(Flow::Unknown);
        // Одна дошла до конца - вторую не ждём.
        if flow == Flow::Ok {
            set.abort_all();
            return Some(false);
        }
        flows.push(flow);
    }
    stall_verdict(&flows)
}

/// Пометка «замирает»: какой прокси и когда его проверяли последний раз.
#[derive(Debug, Clone)]
struct StallMark {
    url: String,
    checked: std::time::Instant,
}

/// Пометки «замирает» и флаг тихой перепроверки.
struct StallMarks {
    list: Mutex<Vec<StallMark>>,
    /// Идёт тихая перепроверка: вторая разом не начинается.
    busy: std::sync::atomic::AtomicBool,
}

impl StallMarks {
    const fn new() -> Self {
        Self { list: Mutex::new(Vec::new()), busy: std::sync::atomic::AtomicBool::new(false) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<StallMark>> {
        self.list.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn has(&self, url: &str) -> bool {
        self.lock().iter().any(|m| m.url == url)
    }

    fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Итог полной проверки: замирает - пометка с этим временем, нет - снять.
    fn set(&self, url: &str, stalled: bool, now: std::time::Instant) {
        let mut list = self.lock();
        list.retain(|m| m.url != url);
        if stalled {
            list.push(StallMark { url: url.to_string(), checked: now });
        }
    }

    /// Какие пометки пора тихо перепроверить: с прошлой проверки прошло
    /// STALL_RECHECK_EVERY. Пометки прокси, которых больше нет в списке
    /// моста (убрали или заменили), - лишние: снимаем без проверки.
    fn due(&self, upstreams: &[String], now: std::time::Instant) -> Vec<String> {
        let mut list = self.lock();
        // Пустой список - скорее не прочитались настройки: пометки не трогаем.
        if upstreams.is_empty() {
            return Vec::new();
        }
        list.retain(|m| upstreams.contains(&m.url));
        list.iter().filter(|m| recheck_due(m.checked, now)).map(|m| m.url.clone()).collect()
    }

    /// Взять пометку на перепроверку, если она ещё есть и всё ещё пора:
    /// пока шла перепроверка другого прокси, человек мог проверить этот сам.
    /// Время - сразу, чтобы её не взял и следующий круг.
    fn claim(&self, url: &str, now: std::time::Instant) -> bool {
        match self.lock().iter_mut().find(|m| m.url == url) {
            Some(m) if recheck_due(m.checked, now) => {
                m.checked = now;
                true
            }
            _ => false,
        }
    }

    /// Итог тихой перепроверки. Она пометку только снимает или продлевает:
    /// сняли, пока шла (человек проверил сам), - не возвращаем. Не понять
    /// (серверы замера не ответили) - помним замирание, как полная проверка.
    /// true - пометка снялась.
    fn apply(&self, url: &str, verdict: Option<bool>, now: std::time::Instant) -> bool {
        let mut list = self.lock();
        let Some(i) = list.iter().position(|m| m.url == url) else { return false };
        if stall_after(true, verdict) {
            list[i].checked = now;
            false
        } else {
            list.remove(i);
            true
        }
    }
}

/// Прокси, у которых полная проверка заметила замирание. Обычная проверка
/// пула (в фоне) дорогую проверку не повторяет, а берёт итог отсюда - иначе
/// прокси через 5 минут снова стал бы «рабочим». Пометку снимает следующая
/// полная проверка: по действию человека или тихая раз в 15 минут.
static STALLED: StallMarks = StallMarks::new();

fn stall_marked(url: &str) -> bool {
    STALLED.has(url)
}

fn set_stall_mark(url: &str, stalled: bool) {
    STALLED.set(url, stalled, std::time::Instant::now());
}

/// Замирает ли после полной проверки: её итог, а понять не вышло (серверы
/// замера не ответили) - что было.
fn stall_after(marked: bool, verdict: Option<bool>) -> bool {
    verdict.unwrap_or(marked)
}

/// Замирает ли соединение через прокси. Проверка пула качает только по
/// просьбе человека (`deep`): это трафик. Иначе - что помним (помеченные
/// тихо перепроверяет `spawn_stall_recheck`).
async fn stall_status(url: &str, deep: bool) -> bool {
    let marked = stall_marked(url);
    if !deep {
        return marked;
    }
    let stalled = stall_after(marked, stall_through(url, STALL_TARGETS, STALL_IDLE).await);
    set_stall_mark(url, stalled);
    stalled
}

// ─── Тихая перепроверка замирающих ───────────────────────────────

/// Как часто тихо перепроверять прокси с пометкой «замирает»: сеть хостинга
/// могут починить, а прокси висел бы «замирающим» до кнопки «Проверить».
/// Это две загрузки по 128 КБ через прокси, и только у помеченных.
const STALL_RECHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// Как часто смотреть, не пора ли (сама проверка - раз в 15 минут).
const STALL_RECHECK_TICK: std::time::Duration = std::time::Duration::from_secs(60);
/// Окну: пометка снялась - освежить проверку пула (без уведомлений). То же
/// имя слушает StatusProvider (src/lib/status.tsx).
const STALL_EVENT: &str = "proxies:stall";

/// Пора ли перепроверить пометку, поставленную или продлённую в `checked`.
fn recheck_due(checked: std::time::Instant, now: std::time::Instant) -> bool {
    now.saturating_duration_since(checked) >= STALL_RECHECK_EVERY
}

/// Один круг тихой перепроверки: та же проверка, что у «Проверить», по
/// одному прокси за раз и только у помеченных. Не идёт, пока программа
/// отключена (`off`), пометок нет или уже идёт другой круг. true - какая-то
/// пометка снялась.
async fn stall_recheck_round<Fut>(
    marks: &StallMarks,
    off: impl Fn() -> bool,
    upstreams: impl FnOnce() -> Vec<String>,
    now: impl Fn() -> std::time::Instant,
    mut check: impl FnMut(String) -> Fut,
) -> bool
where
    Fut: std::future::Future<Output = Option<bool>>,
{
    use std::sync::atomic::Ordering;
    if off() || marks.is_empty() || marks.busy.swap(true, Ordering::AcqRel) {
        return false;
    }
    /// Флаг круга снимается и при отмене задачи.
    struct Free<'a>(&'a std::sync::atomic::AtomicBool);
    impl Drop for Free<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    let _free = Free(&marks.busy);
    let mut cleared = false;
    for url in marks.due(&upstreams(), now()) {
        // Программу отключили посреди круга - дальше не качаем.
        if off() {
            break;
        }
        if !marks.claim(&url, now()) {
            continue;
        }
        let verdict = check(url.clone()).await;
        cleared |= marks.apply(&url, verdict, now());
    }
    cleared
}

/// Тихо перепроверять замирающие прокси раз в 15 минут: пометка снимается
/// сама, когда прокси снова отдаёт данные, и продлевается, если он всё ещё
/// замирает. Без уведомлений: окно только освежает состояние прокси.
pub(crate) fn spawn_stall_recheck(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(STALL_RECHECK_TICK).await;
            let cleared = stall_recheck_round(
                &STALLED,
                crate::restore::is_off,
                || settings::bridge_upstreams(&settings::load()),
                std::time::Instant::now,
                |url| async move { stall_through(&url, STALL_TARGETS, STALL_IDLE).await },
            )
            .await;
            if cleared {
                let _ = app.emit(STALL_EVENT, ());
            }
        }
    });
}

/// Замер скорости скачивания через прокси.
#[derive(Debug, Serialize)]
pub struct ProxySpeed {
    /// Мегабит в секунду, все соединения вместе.
    pub mbps: f64,
    /// Сколько скачали за замер, байт.
    pub bytes: u64,
    /// Сколько длился замер, с (от первого ответа до конца).
    pub secs: f64,
    /// Сколько соединений сравнили.
    pub conns: usize,
    /// Из них намного медленнее остальных.
    pub slow: usize,
    /// Из них не открылись или оборвались.
    pub dropped: usize,
}

/// Потолок замера: не больше стольких байт и секунд - прокси бывают с
/// оплатой за трафик, а для оценки скорости этого хватает.
const SPEED_MAX_BYTES: u64 = 25_000_000;
const SPEED_MAX_SECS: f64 = 8.0;
/// Сколько загрузок разом. Бывает, что часть соединений через прокси быстрая,
/// а часть почти стоит: одна загрузка показала бы то одно, то другое.
const SPEED_CONNS: usize = 4;

/// Откуда качать при замере: большие файлы на быстрых серверах; второй -
/// если первый недоступен через этот прокси.
const SPEED_TARGETS: &[&str] = &[
    "https://speed.cloudflare.com/__down?bytes=6250000",
    "https://proof.ovh.net/files/100Mb.dat",
];

/// Чем кончилась одна загрузка замера.
enum Download {
    /// Сколько байт, за сколько секунд, оборвалась ли.
    Done { bytes: u64, secs: f64, cut: bool },
    /// Соединение через прокси не открылось.
    Failed(String),
    /// Прокси не принял логин или пароль.
    BadAuth,
    /// Отказал сервер замера: прокси ни при чём.
    Server(u16),
}

/// Общий счётчик загрузок: скорость считаем, пока работают все.
#[derive(Default)]
struct SpeedMeter {
    bytes: u64,
    start: Option<std::time::Instant>,
    /// Первая загрузка кончилась: байты и секунды на этот миг.
    mark: Option<(u64, f64)>,
}

impl SpeedMeter {
    fn mark(&mut self) {
        if let (None, Some(start)) = (self.mark, self.start) {
            self.mark = Some((self.bytes, start.elapsed().as_secs_f64()));
        }
    }
}

/// Прокси потребовал другой логин на CONNECT: кода ответа тут нет, только текст.
fn is_bad_auth(e: &reqwest::Error) -> bool {
    let t = format!("{e:?}").to_lowercase();
    t.contains("authorization required") || t.contains("proxyauthrequired")
}

async fn download(client: reqwest::Client, target: String, meter: Arc<Mutex<SpeedMeter>>) -> Download {
    use std::time::{Duration, Instant};
    let mut resp = match tokio::time::timeout(Duration::from_secs(10), client.get(target).send()).await {
        Err(_) => return Download::Failed("Прокси не отвечает на запрос".into()),
        // Отказ на CONNECT reqwest тоже считает ошибкой подключения.
        Ok(Err(e)) if is_bad_auth(&e) => return Download::BadAuth,
        Ok(Err(e)) if e.is_connect() => return Download::Failed("Не удалось подключиться к прокси".into()),
        Ok(Err(e)) => return Download::Failed(format!("Ошибка: {e}")),
        Ok(Ok(r)) => r,
    };
    match resp.status() {
        s if s.as_u16() == 407 => return Download::BadAuth,
        s if !s.is_success() => return Download::Server(s.as_u16()),
        _ => {}
    }
    let start = Instant::now();
    meter.lock().unwrap().start.get_or_insert(start);
    let cap = SPEED_MAX_BYTES / SPEED_CONNS as u64;
    let (mut bytes, mut cut) = (0u64, false);
    while bytes < cap {
        let left = SPEED_MAX_SECS - start.elapsed().as_secs_f64();
        if left <= 0.0 {
            break;
        }
        match tokio::time::timeout(Duration::from_secs_f64(left), resp.chunk()).await {
            Ok(Ok(Some(c))) => {
                bytes += c.len() as u64;
                meter.lock().unwrap().bytes += c.len() as u64;
            }
            // Файл кончился или вышло время.
            Ok(Ok(None)) | Err(_) => break,
            Ok(Err(_)) => {
                cut = true;
                break;
            }
        }
    }
    // Обрыв скорости не меряет: остальные ещё качают.
    if !cut {
        meter.lock().unwrap().mark();
    }
    Download::Done { bytes, secs: start.elapsed().as_secs_f64(), cut }
}

/// Сколько соединений намного медленнее лучшего. Короче секунды не судим:
/// соединение ещё не разогналось.
fn slow_count(conns: &[(u64, f64)]) -> usize {
    let rate = |&(b, s): &(u64, f64)| b as f64 * 8.0 / s.max(0.001) / 1_000_000.0;
    let best = conns.iter().map(rate).fold(0.0, f64::max);
    conns.iter().filter(|c| c.1 >= 1.0 && rate(c) < 2.0 && rate(c) * 6.0 < best).count()
}

/// Скачать через прокси до потолка несколькими соединениями и посчитать
/// скорость. Время считаем от ответа сервера: подключение - это пинг.
async fn speed_through(url: &str, targets: &[&str]) -> Result<ProxySpeed, String> {
    let url = remote_dns(url);
    let plan = plan_for(&url).await;
    let mut last = "Не удалось начать замер".to_string();
    for target in targets {
        let meter = Arc::new(Mutex::new(SpeedMeter::default()));
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..SPEED_CONNS {
            set.spawn(download(bypass_client(&url, &plan)?, target.to_string(), meter.clone()));
        }
        let (mut done, mut dropped, mut bytes) = (Vec::new(), 0, 0);
        while let Some(r) = set.join_next().await {
            match r.map_err(|e| format!("Внутренняя ошибка: {e}"))? {
                Download::Done { bytes: b, secs, cut } => {
                    bytes += b;
                    if cut {
                        dropped += 1;
                    } else {
                        done.push((b, secs));
                    }
                }
                Download::Failed(e) => {
                    dropped += 1;
                    last = e;
                }
                Download::BadAuth => return Err("Прокси не принял логин или пароль".into()),
                Download::Server(code) => last = format!("Сервер замера ответил ошибкой {code}"),
            }
        }
        if bytes == 0 {
            if !done.is_empty() {
                last = "Через прокси не пришло ни одного байта".into();
            }
            continue;
        }
        let Some((total, secs)) = meter.lock().unwrap().mark else {
            last = "Связь через прокси обрывается".into();
            continue;
        };
        return Ok(ProxySpeed {
            mbps: total as f64 * 8.0 / secs.max(0.001) / 1_000_000.0,
            bytes,
            secs,
            conns: done.len() + dropped,
            slow: slow_count(&done),
            dropped,
        });
    }
    Err(last)
}

/// Замер скорости одного прокси (по кнопке - качает до 25 МБ).
#[tauri::command]
pub async fn proxy_speedtest(url: String) -> Result<ProxySpeed, String> {
    proxy::parse(&url)?;
    speed_through(&url, SPEED_TARGETS).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HTTP-прокси, отдающий на любой запрос 2 МБ, - скорость посчитана,
    /// байты сходятся.
    #[tokio::test]
    async fn speedtest_counts_bytes() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        const N: usize = 2_000_000;
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {N}\r\n\r\n").as_bytes());
                let _ = s.write_all(&vec![0u8; N]);
            }
        });
        let r = speed_through(&format!("http://127.0.0.1:{port}"), &["http://example.test/file"]).await.unwrap();
        assert_eq!(r.bytes, (N * SPEED_CONNS) as u64);
        assert_eq!((r.conns, r.slow, r.dropped), (SPEED_CONNS, 0, 0));
        assert!(r.mbps > 0.0);
    }

    /// Два соединения из четырёх: одно еле идёт, другое рвётся. Замер видит
    /// оба, и скорость считает по рабочим.
    #[tokio::test]
    async fn speedtest_sees_slow_and_dropped() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for (i, s) in l.incoming().flatten().enumerate() {
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf);
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6000000\r\n\r\n");
                    match i {
                        // Обрыв посреди файла.
                        0 => drop(s.write_all(&[0u8; 1000])),
                        // 1 КБ в секунду.
                        1 => {
                            for _ in 0..12 {
                                let _ = s.write_all(&[0u8; 1000]);
                                std::thread::sleep(std::time::Duration::from_millis(1000));
                            }
                        }
                        _ => drop(s.write_all(&vec![0u8; 6_000_000])),
                    }
                });
            }
        });
        let r = speed_through(&format!("http://127.0.0.1:{port}"), &["http://example.test/file"]).await.unwrap();
        assert_eq!((r.conns, r.slow, r.dropped), (4, 1, 1), "{r:?}");
        assert!(r.mbps > 20.0, "{r:?}");
    }

    /// Живой замер: адрес прокси - в CLOD_SPEED_URL.
    #[tokio::test]
    #[ignore]
    async fn live_speedtest() {
        let url = std::env::var("CLOD_SPEED_URL").expect("CLOD_SPEED_URL");
        println!("{:?}", speed_through(&url, SPEED_TARGETS).await);
    }

    /// Ровные и просто разные соединения медленными не считаем.
    #[test]
    fn slow_needs_a_big_gap() {
        assert_eq!(slow_count(&[(6_000_000, 2.0), (80_000, 1.0), (6_000_000, 2.0)]), 1);
        assert_eq!(slow_count(&[(6_000_000, 2.0), (2_000_000, 2.0)]), 0);
        assert_eq!(slow_count(&[(700_000, 8.0), (800_000, 8.0)]), 0, "медленно всё - это скорость прокси");
        assert_eq!(slow_count(&[(6_000_000, 0.2), (1_000, 0.2)]), 0, "не разогналось");
    }

    /// Прокси с неверным паролем - понятная ошибка, а не «0 Мбит/с».
    #[tokio::test]
    async fn speedtest_reports_bad_auth() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
            }
        });
        let err = speed_through(&format!("http://127.0.0.1:{port}"), &["http://example.test/file"]).await.unwrap_err();
        assert!(err.contains("логин"), "{err}");
        // То же на CONNECT: настоящий замер идёт по https.
        let err = speed_through(&format!("http://127.0.0.1:{port}"), &["https://example.test/file"]).await.unwrap_err();
        assert!(err.contains("логин"), "{err}");
    }

    /// Прокси, который принимает соединение и молчит (так выглядит мёртвый
    /// у провайдера сервер), - «не работает», хотя TCP-пинг у него есть.
    #[tokio::test]
    async fn silent_proxy_is_not_alive() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for s in l.incoming().flatten() {
                held.push(s); // держим открытым и ничего не отвечаем
            }
        });
        let t = std::time::Instant::now();
        let err = probe_through(&format!("http://127.0.0.1:{port}")).await.unwrap_err();
        assert!(err.contains("молчит"), "{err}");
        assert!(t.elapsed() < std::time::Duration::from_secs(12), "одна цель - не ждём дважды");
    }

    /// Прокси, который на всё (и на CONNECT) отвечает одним и тем же.
    fn proxy_answering(reply: &'static [u8]) -> u16 {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let _ = s.write_all(reply);
            }
        });
        port
    }

    /// Прокси, отвечающий на запросы, - работает.
    #[tokio::test]
    async fn answering_proxy_is_alive() {
        let port = proxy_answering(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n");
        probe_through(&format!("http://127.0.0.1:{port}")).await.unwrap();
        let port = proxy_answering(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        probe_through(&format!("http://127.0.0.1:{port}")).await.unwrap();
    }

    /// 403 от самого прокси - не «работает», а отказ: по нему окно узнаёт
    /// причину и советует проверить оплату и список разрешённых IP.
    #[tokio::test]
    async fn forbidden_proxy_is_not_alive() {
        let port = proxy_answering(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        let err = probe_through(&format!("http://u:p@127.0.0.1:{port}")).await.unwrap_err();
        assert_eq!(err, "Прокси отказал в доступе (403)");
        assert!(err.starts_with(REFUSED));
    }

    /// Вид ошибки - для решений (без разбора текста): ответил ли сам прокси.
    #[tokio::test]
    async fn probe_errors_have_kinds() {
        let client = |port: u16| {
            reqwest::Client::builder()
                .proxy(reqwest::Proxy::all(format!("http://u:p@127.0.0.1:{port}")).unwrap())
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(3))
                .build()
                .unwrap()
        };
        let port = proxy_answering(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        let e = probe_with(client(port)).await.unwrap_err();
        assert_eq!(e.kind, ProbeKind::Refused);
        assert!(e.answered());
        let port = proxy_answering(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(probe_with(client(port)).await.unwrap_err().kind, ProbeKind::Auth);
        // Порт закрыт: до прокси не дошли.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let e = probe_with(client(free)).await.unwrap_err();
        assert_eq!(e.kind, ProbeKind::Closed, "{e:?}");
        assert!(!e.answered());
    }

    /// Только через VPN: мимо не пустил, а обычным путём ответил - или мост
    /// идёт через VPN и проверка прошла.
    #[test]
    fn via_vpn_needs_proof() {
        use crate::diagnostics::CheckPath;
        assert!(answers_only_via_vpn(CheckPath::BypassRefused, true));
        assert!(answers_only_via_vpn(CheckPath::BridgeVpn, true));
        assert!(!answers_only_via_vpn(CheckPath::BridgeVpn, false));
        for p in [CheckPath::Plain, CheckPath::Bypass, CheckPath::BothFailed] {
            assert!(!answers_only_via_vpn(p, true) && !answers_only_via_vpn(p, false));
        }
        assert_eq!(proxy_host_port("http://u:p@h.example:8080"), ("h.example".to_string(), Some(8080)));
        assert_eq!(proxy_host_port("socks5h://[::1]:1080").1, Some(1080));
    }

    /// 407 - неверный логин или пароль.
    #[tokio::test]
    async fn auth_required_is_bad_password() {
        let port = proxy_answering(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
        let err = probe_through(&format!("http://u:p@127.0.0.1:{port}")).await.unwrap_err();
        assert!(err.contains("логин или пароль"), "{err}");
    }

    /// Перенаправление на свою страницу (вход, оплата) - не ответ сайта.
    #[tokio::test]
    async fn redirect_is_not_alive() {
        let port = proxy_answering(b"HTTP/1.1 302 Found\r\nLocation: http://login.example/\r\nContent-Length: 0\r\n\r\n");
        let err = probe_through(&format!("http://u:p@127.0.0.1:{port}")).await.unwrap_err();
        assert_eq!(err, "Прокси не пустил к сайту проверки");
    }

    /// Отказ на CONNECT reqwest отдаёт без кода - узнаём его по виду ошибки.
    /// Проверка на настоящих ошибках: строка зависит от версии reqwest.
    #[tokio::test]
    async fn tunnel_errors_are_recognized() {
        let client = |port: u16| {
            reqwest::Client::builder().proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).unwrap()).build().unwrap()
        };
        let port = proxy_answering(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        let e = client(port).get("https://example.test/").send().await.unwrap_err();
        assert!(is_tunnel_refused(&e) && !is_bad_auth(&e), "{e:?}");
        let port = proxy_answering(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
        let e = client(port).get("https://example.test/").send().await.unwrap_err();
        assert!(is_bad_auth(&e), "{e:?}");
    }

    #[test]
    fn refusal_texts() {
        assert!(refusal_text(407).contains("логин или пароль"));
        let denied = refusal_text(403);
        assert!(denied.starts_with(REFUSED), "{denied}");
        assert!(!denied.contains("логин") && !denied.contains("407"), "окно не должно принять это за неверный пароль");
        let other = refusal_text(302);
        assert_eq!(other, "Прокси не пустил к сайту проверки");
        assert!(!other.chars().any(|c| c.is_ascii_digit()), "без сырого кода: {other}");
    }

    /// Как ведёт себя сервер за прокси в проверке на замирание.
    #[derive(Clone, Copy)]
    enum Serve {
        /// Отдать всё.
        Full,
        /// Отдать столько байт и замолчать, не закрывая соединение.
        Freeze(usize),
        /// Отдать столько байт и оборвать.
        Cut(usize),
        /// Отказать кодом.
        Refuse,
    }

    /// Прокси для проверки на замирание: поведение по хосту запроса (a.test, b.test).
    fn stall_proxy(a: Serve, b: Serve) -> u16 {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let how = if head.contains("a.test") { a } else { b };
                    let total = STALL_BYTES as usize;
                    if let Serve::Refuse = how {
                        let _ = s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
                        return;
                    }
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\n\r\n").as_bytes());
                    match how {
                        Serve::Full => drop(s.write_all(&vec![0u8; total])),
                        Serve::Freeze(n) => {
                            let _ = s.write_all(&vec![0u8; n]);
                            std::thread::sleep(std::time::Duration::from_secs(4));
                        }
                        Serve::Cut(n) => drop(s.write_all(&vec![0u8; n])),
                        Serve::Refuse => {}
                    }
                });
            }
        });
        port
    }

    async fn stall_of(a: Serve, b: Serve) -> Option<bool> {
        let port = stall_proxy(a, b);
        let idle = std::time::Duration::from_millis(400);
        stall_through(&format!("http://127.0.0.1:{port}"), &["http://a.test/file", "http://b.test/file"], idle).await
    }

    /// Первые 16 КБ проходят, дальше тишина - замирает. Маленький запрос
    /// при этом проходит, поэтому одной быстрой проверки мало.
    #[tokio::test]
    async fn stall_is_seen() {
        let t = std::time::Instant::now();
        assert_eq!(stall_of(Serve::Freeze(16_000), Serve::Freeze(30_000)).await, Some(true));
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "ждём паузу, а не потолок");
        assert_eq!(stall_of(Serve::Freeze(0), Serve::Cut(20_000)).await, Some(true), "оборвалось - тоже");
        assert_eq!(stall_of(Serve::Freeze(16_000), Serve::Refuse).await, Some(true), "второй сервер отказал - хватает первого");
    }

    #[tokio::test]
    async fn full_download_is_not_stall() {
        assert_eq!(stall_of(Serve::Full, Serve::Full).await, Some(false));
        assert_eq!(stall_of(Serve::Freeze(16_000), Serve::Full).await, Some(false), "дошла одна - сеть не замирает");
    }

    /// Серверы проверки отказали - замирание не доказано.
    #[tokio::test]
    async fn refused_targets_prove_nothing() {
        assert_eq!(stall_of(Serve::Refuse, Serve::Refuse).await, None);
    }

    #[test]
    fn stall_verdicts() {
        assert_eq!(stall_verdict(&[Flow::Stalled(16_000), Flow::Unknown]), Some(true));
        assert_eq!(stall_verdict(&[Flow::Stalled(16_000), Flow::Ok]), Some(false));
        assert_eq!(stall_verdict(&[Flow::Unknown, Flow::Unknown]), None);
        assert_eq!(stall_verdict(&[]), None);
    }

    /// Цель Cloudflare качает ровно столько, сколько ждёт проверка.
    #[test]
    fn stall_target_size_matches() {
        assert!(STALL_TARGETS[0].ends_with(&format!("bytes={STALL_BYTES}")));
        assert!(STALL_TARGETS.iter().all(|t| t.starts_with("https://")), "как ходит мост - через CONNECT");
    }

    /// Замеченное замирание помним: обычная проверка пула его не стирает.
    #[test]
    fn stall_mark_is_remembered() {
        let url = "http://u:p@203.0.113.9:8000";
        assert!(!stall_marked(url));
        set_stall_mark(url, true);
        assert!(stall_marked(url));
        set_stall_mark(url, true);
        assert_eq!(STALLED.lock().iter().filter(|m| m.url == url).count(), 1);
        set_stall_mark(url, false);
        assert!(!stall_marked(url));
    }

    /// Обычная проверка пула не качает и отдаёт, что помним (это не сеть:
    /// пометок у адреса нет - ответ сразу, без загрузки).
    #[tokio::test]
    async fn background_check_does_not_download() {
        let url = "http://u:p@203.0.113.10:8000";
        let t = std::time::Instant::now();
        assert!(!stall_status(url, false).await);
        set_stall_mark(url, true);
        assert!(stall_status(url, false).await, "помним замирание");
        assert!(t.elapsed() < std::time::Duration::from_millis(500), "без загрузки");
        set_stall_mark(url, false);
    }

    /// Итог полной проверки: ответ серверов замера главнее пометки, а не
    /// понять - пометка остаётся как была.
    #[test]
    fn stall_after_full_check() {
        assert!(stall_after(false, Some(true)));
        assert!(!stall_after(true, Some(false)), "заработал - пометку снимаем");
        assert!(stall_after(true, None), "не понять - помним замирание");
        assert!(!stall_after(false, None), "не понять - и не было - не замирает");
    }

    // ─── Тихая перепроверка замирающих ───

    const RA: &str = "http://u:p@198.51.100.1:8000";
    const RB: &str = "http://u:p@198.51.100.2:8000";
    const LATER: std::time::Duration = std::time::Duration::from_secs(16 * 60);

    fn pool() -> Vec<String> {
        vec![RA.to_string(), RB.to_string()]
    }

    /// Круг с подменной проверкой: ответ `verdict`, список проверенных - в `seen`.
    async fn round(
        marks: &StallMarks,
        off: bool,
        at: std::time::Instant,
        verdict: Option<bool>,
        seen: &Mutex<Vec<String>>,
    ) -> bool {
        stall_recheck_round(marks, || off, pool, || at, |url| {
            seen.lock().unwrap().push(url);
            async move { verdict }
        })
        .await
    }

    /// Раз в 15 минут, не раньше: пометка свежая - круг ничего не качает.
    #[tokio::test]
    async fn recheck_waits_15_minutes() {
        let marks = StallMarks::new();
        let t0 = std::time::Instant::now();
        marks.set(RA, true, t0);
        let seen = Mutex::new(Vec::new());
        assert!(!round(&marks, false, t0 + std::time::Duration::from_secs(14 * 60), Some(false), &seen).await);
        assert!(seen.lock().unwrap().is_empty(), "через 14 минут ещё рано");
        assert!(marks.has(RA));
        assert!(round(&marks, false, t0 + LATER, Some(false), &seen).await);
        assert_eq!(*seen.lock().unwrap(), vec![RA.to_string()]);
    }

    /// Прокси снова отдаёт данные - пометка снимается сама.
    #[tokio::test]
    async fn recheck_clears_mark_when_data_flows() {
        let marks = StallMarks::new();
        let t0 = std::time::Instant::now();
        marks.set(RA, true, t0);
        let seen = Mutex::new(Vec::new());
        assert!(round(&marks, false, t0 + LATER, Some(false), &seen).await, "окну - освежить пул");
        assert!(!marks.has(RA));
        assert!(marks.is_empty());
    }

    /// Всё ещё замирает - пометка остаётся, следующая проверка через 15 минут
    /// от этой. Не понять (серверы замера молчат) - тоже остаётся.
    #[tokio::test]
    async fn recheck_keeps_mark_while_stalled() {
        let t0 = std::time::Instant::now();
        for verdict in [Some(true), None] {
            let marks = StallMarks::new();
            marks.set(RA, true, t0);
            let seen = Mutex::new(Vec::new());
            assert!(!round(&marks, false, t0 + LATER, verdict, &seen).await, "{verdict:?}");
            assert!(marks.has(RA), "{verdict:?}");
            // Тот же миг - уже не пора: время пометки продлено.
            assert!(!round(&marks, false, t0 + LATER, Some(false), &seen).await);
            assert_eq!(seen.lock().unwrap().len(), 1, "{verdict:?}");
            assert!(round(&marks, false, t0 + LATER * 2, Some(false), &seen).await);
        }
    }

    /// Только помеченные; программа отключена или пометок нет - не качаем.
    #[tokio::test]
    async fn recheck_only_marked_and_not_when_off() {
        let t0 = std::time::Instant::now();
        let seen = Mutex::new(Vec::new());
        let empty = StallMarks::new();
        assert!(!round(&empty, false, t0 + LATER, Some(false), &seen).await);
        let marks = StallMarks::new();
        marks.set(RB, true, t0);
        assert!(!round(&marks, true, t0 + LATER, Some(false), &seen).await);
        assert!(seen.lock().unwrap().is_empty(), "отключена или пусто - без загрузок");
        assert!(marks.has(RB), "отключена - пометку не трогаем");
        assert!(round(&marks, false, t0 + LATER, Some(false), &seen).await);
        assert_eq!(*seen.lock().unwrap(), vec![RB.to_string()], "RA без пометки - не трогаем");
    }

    /// Прокси убрали из пула - его пометка лишняя: снимаем без загрузки.
    #[tokio::test]
    async fn recheck_drops_marks_of_removed_proxies() {
        let t0 = std::time::Instant::now();
        let marks = StallMarks::new();
        marks.set("http://u:p@203.0.113.77:8000", true, t0);
        let seen = Mutex::new(Vec::new());
        assert!(!round(&marks, false, t0 + LATER, Some(false), &seen).await);
        assert!(seen.lock().unwrap().is_empty());
        assert!(marks.is_empty());
        // Список моста не прочитался (пустой) - пометки не трогаем.
        marks.set(RA, true, t0);
        assert!(marks.due(&[], t0 + LATER).is_empty());
        assert!(marks.has(RA));
    }

    /// Пока шла перепроверка, человек проверил прокси сам и пометка снялась -
    /// тихая перепроверка её не возвращает.
    #[test]
    fn recheck_does_not_bring_back_cleared_mark() {
        let t0 = std::time::Instant::now();
        let marks = StallMarks::new();
        marks.set(RA, true, t0);
        assert!(marks.claim(RA, t0 + LATER));
        assert!(!marks.claim(RA, t0 + LATER), "взятую второй раз не берём");
        marks.set(RA, false, t0 + LATER);
        assert!(!marks.apply(RA, Some(true), t0 + LATER));
        assert!(!marks.has(RA));
    }

    /// Не больше одной перепроверки разом: и внутри круга (по одному
    /// прокси), и между кругами (второй не начинается, пока идёт первый).
    #[tokio::test]
    async fn recheck_runs_one_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let t0 = std::time::Instant::now();
        let marks = StallMarks::new();
        marks.set(RA, true, t0);
        marks.set(RB, true, t0);
        let (running, peak, calls) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let (running, peak, calls) = (&running, &peak, &calls);
        let check = move |_url: String| async move {
            calls.fetch_add(1, Ordering::SeqCst);
            let n = running.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(n, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            running.fetch_sub(1, Ordering::SeqCst);
            Some(true)
        };
        let at = || t0 + LATER;
        let (a, b) = tokio::join!(
            stall_recheck_round(&marks, || false, pool, at, check),
            stall_recheck_round(&marks, || false, pool, at, check),
        );
        assert!(!a && !b);
        assert_eq!(peak.load(Ordering::SeqCst), 1, "загрузки не шли разом");
        assert_eq!(calls.load(Ordering::SeqCst), 2, "каждый прокси - один раз");
        assert!(!marks.busy.load(Ordering::SeqCst), "флаг круга снят");
    }

    /// Перепроверка запускается при старте программы, а окно слушает её событие.
    #[test]
    fn stall_recheck_is_wired() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
        assert!(lib.contains("commands::spawn_stall_recheck(app.handle().clone())"), "lib.rs не запускает перепроверку");
        let status = std::fs::read_to_string(root.join("../src/lib/status.tsx")).unwrap();
        assert!(status.contains(&format!("listen(\"{STALL_EVENT}\"")), "окно не слушает {STALL_EVENT}");
    }

    /// Живая проверка на замирание: адрес прокси - в CLOD_SPEED_URL.
    #[tokio::test]
    #[ignore]
    async fn live_stall() {
        let url = std::env::var("CLOD_SPEED_URL").expect("CLOD_SPEED_URL");
        println!("{:?}", stall_through(&url, STALL_TARGETS, STALL_IDLE).await);
    }
}

#[tauri::command(async)]
pub fn proxies_get() -> Vec<String> {
    let s = settings::load();
    settings::effective_proxies(&s)
}

/// Заменить пул (1..=5; [0] - основной): валидация, сохранение, перерегистрация
/// задачи (vbs получает все --upstream) и перезапуск моста.
#[tauri::command]
pub async fn proxies_set(urls: Vec<String>) -> Result<Vec<String>, String> {
    for u in &urls {
        proxy::parse(u)?;
    }
    let empty = urls.is_empty();
    let saved = settings::set_proxies(urls)?;
    let primary = saved.proxy_url.clone().unwrap_or_default();
    if empty {
        // Без прокси мост не работает: останавливаем и снимаем с автозапуска.
        // Приложения через мост остаются без сети - напрямую не выпускаем.
        tokio::task::spawn_blocking(|| {
            let _ = shim::stop();
            crate::tasks::unregister();
            let _ = crate::tasks::write_rules_file();
        })
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
        return Ok(Vec::new());
    }
    restart_with_pool(primary).await?;
    Ok(settings::effective_proxies(&settings::load()))
}

/// Пул поменялся: перерегистрация задачи (vbs получает все --upstream) и
/// перезапуск моста.
pub(crate) async fn restart_with_pool(primary: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        // Не фатально: без задачи мост перезапустится с одним upstream (легаси).
        if let Err(e) = crate::tasks::register(&primary) {
            tracing::warn!("proxies_set: перерегистрация задачи: {e}");
        }
        shim::restart()
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}

/// Заменить прокси на новый (обычно - тот же сервер с новым логином или
/// паролем). Имя, резервы, назначения и сайты остаются за ним. Мост
/// перезапускается с новым списком.
#[tauri::command]
pub async fn proxy_replace(old: String, new: String) -> Result<Vec<String>, String> {
    proxy::parse(&new)?;
    let saved = settings::replace_proxy(&old, new)?;
    let primary = saved.proxy_url.clone().unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        crate::tasks::write_rules_file()?;
        if let Err(e) = crate::tasks::register(&primary) {
            tracing::warn!("proxy_replace: перерегистрация задачи: {e}");
        }
        shim::restart()
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))??;
    Ok(settings::effective_proxies(&settings::load()))
}

/// «Проверка по шагам»: есть ли интернет напрямую, мимо моста и прокси.
#[tauri::command]
pub async fn internet_check() -> crate::reach::ReachResult {
    crate::reach::internet_check().await
}

/// «Проверка по шагам»: открывается ли сайт Claude через мост.
#[tauri::command]
pub async fn claude_reach() -> crate::reach::ReachResult {
    crate::reach::claude_reach().await
}

/// Включён ли VPN рядом с мостом (и запущен ли SOTA VPN).
#[tauri::command]
pub async fn vpn_status() -> crate::vpn::VpnStatus {
    tokio::task::spawn_blocking(crate::vpn::status).await.unwrap_or_default()
}

/// Хосты из правила Happ, которые через Happ всё же проходят: забыть (только
/// пока весь трафик забирает Happ) и переписать правила моста.
fn forget_stale_happ_hosts(stale: &[String]) {
    if !crate::vpn_fallback::is_happ(&crate::vpn::status()) {
        return;
    }
    let keys: Vec<String> = stale.iter().map(|h| crate::vpn_fallback::host_key(h)).collect();
    let left: Vec<String> = settings::load()
        .happ_direct_hosts
        .into_iter()
        .filter(|h| !keys.contains(&crate::vpn_fallback::host_key(h)))
        .collect();
    tracing::info!("правило Happ «напрямую»: прокси идут через Happ - забываю {}", keys.len());
    if settings::set_happ_direct_hosts(left).is_ok() {
        if let Err(e) = crate::bridge_rules::refresh() {
            tracing::warn!("правила моста: {e}");
        }
    }
}

/// «Добавить исключения в Happ»: открыть Happ ссылкой с правилом «к прокси -
/// напрямую». Из Rust, а не из окна: окну разрешены только веб-ссылки.
/// Хосты запоминаются только после подтверждения человека (vpn_happ_added).
#[tauri::command(async)]
pub fn vpn_happ_add(app: AppHandle, hosts: Vec<String>) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if hosts.iter().all(|h| h.trim().is_empty()) {
        return Err("Нет адресов прокси".into());
    }
    app.opener()
        .open_url(crate::vpn::happ_routing_link(&hosts), None::<&str>)
        .map_err(|_| "Не получилось открыть Happ. Он установлен?".to_string())
}

/// Резервы прокси пула: URL прокси → его резервы по порядку.
#[tauri::command(async)]
pub fn proxy_backups_get() -> std::collections::HashMap<String, Vec<String>> {
    settings::load().proxy_backups
}

/// Задать резервы прокси (пустой список - убрать все). Список прокси моста
/// меняется - перерегистрация задачи (файл прокси) и перезапуск моста.
#[tauri::command]
pub async fn proxy_backups_set(
    parent: String,
    backups: Vec<String>,
) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    for u in &backups {
        proxy::parse(u)?;
    }
    let saved = settings::set_proxy_backups(parent, backups)?;
    let primary = saved.proxy_url.clone().unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        crate::tasks::write_rules_file()?;
        if let Err(e) = crate::tasks::register(&primary) {
            tracing::warn!("proxy_backups_set: перерегистрация задачи: {e}");
        }
        shim::restart()
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))??;
    Ok(settings::load().proxy_backups)
}

#[tauri::command(async)]
pub fn proxy_assignments_get() -> std::collections::HashMap<String, usize> {
    settings::load().proxy_assignments
}

/// Блокируется ли телеметрия Claude (тумблер в настройках Claude Desktop).
#[tauri::command(async)]
pub fn claude_telemetry_get() -> bool {
    settings::claude_telemetry_blocked(&settings::load())
}

/// Включить/выключить блокировку: мост перечитывает правила сам, без
/// перезапуска (ответы Claude не обрываются).
#[tauri::command]
pub async fn claude_telemetry_set(on: bool) -> Result<bool, String> {
    settings::set_claude_telemetry_blocked(on)?;
    tokio::task::spawn_blocking(crate::tasks::write_rules_file)
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))??;
    Ok(on)
}

/// Блокируется ли реклама Google (тумблер на экране «Сайты»).
#[tauri::command(async)]
pub fn google_ads_get() -> bool {
    settings::google_ads_blocked(&settings::load())
}

/// Включить/выключить блокировку рекламы Google. Мост перечитывает правила
/// сам; системный PAC обновляем, чтобы браузеры взяли новый список доменов.
#[tauri::command]
pub async fn google_ads_set(on: bool) -> Result<bool, String> {
    settings::set_google_ads_blocked(on)?;
    tokio::task::spawn_blocking(crate::tasks::write_rules_file)
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))??;
    std::thread::spawn(|| {
        // Мост перечитывает правила раз в 2 с - PAC после этого.
        std::thread::sleep(std::time::Duration::from_millis(2500));
        if let Err(e) = crate::system_pac::refresh() {
            tracing::warn!("обновление системного PAC: {e}");
        }
    });
    Ok(on)
}

/// Имена (тэги) прокси: URL → имя.
#[tauri::command(async)]
pub fn proxy_labels_get() -> std::collections::HashMap<String, String> {
    settings::load().proxy_labels
}

/// Задать/убрать имя прокси (пустое = убрать). Чисто косметика - мост не трогаем.
#[tauri::command(async)]
pub fn proxy_label_set(
    url: String,
    label: String,
) -> Result<std::collections::HashMap<String, String>, String> {
    Ok(settings::set_proxy_label(url, label)?.proxy_labels)
}

/// Прокси (URL пула и резервов), о поломке которых не предупреждаем.
#[tauri::command(async)]
pub fn proxy_alerts_muted_get() -> Vec<String> {
    settings::muted_alert_urls(&settings::load())
}

/// Скрыть или вернуть предупреждение «не отвечает» о прокси. Мост и
/// проверки не трогаем: прокси остаётся в пуле и проверяется как раньше.
#[tauri::command(async)]
pub fn proxy_alert_mute(url: String, mute: bool) -> Result<Vec<String>, String> {
    let s = settings::with_settings(|s| settings::set_alert_muted(s, &url, mute))?;
    Ok(settings::muted_alert_urls(&s))
}

/// Назначения «сервис - прокси из пула»: сохранить и применить правила.
/// Прокси программы из магазина (WhatsApp) мост берёт на ходу, открытые
/// соединения не рвутся; прокси Claude, ChatGPT и Telegram - перезапуском
/// (их IP не должен двоиться). На паузе мост не запускаем. Ответ - как
/// применили: окно пишет «мост перезапущен» только при перезапуске.
#[tauri::command]
pub async fn proxy_assignments_set(
    assignments: std::collections::HashMap<String, usize>,
) -> Result<crate::bridge_rules::Apply, String> {
    settings::set_proxy_assignments(assignments)?;
    tokio::task::spawn_blocking(crate::bridge_rules::refresh)
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}

/// Проверка всего пула параллельно: TCP-пинг и маленький запрос через
/// каждый прокси. `deep` - ещё и не замирает ли соединение (качает 128 КБ
/// через каждый рабочий прокси): только по действию человека, это трафик.
#[tauri::command]
pub async fn proxies_ping(deep: Option<bool>) -> Vec<ProxyPing> {
    let deep = deep.unwrap_or(false);
    // Пул и резервы - в порядке моста: индексы совпадают с /healthz.
    let s = settings::load();
    let pool = settings::effective_proxies(&s);
    let parent_of = |url: &str| {
        pool.iter()
            .position(|p| s.proxy_backups.get(p).is_some_and(|l| l.iter().any(|b| b == url)))
    };
    let all: Vec<(String, Option<usize>)> = settings::bridge_upstreams(&s)
        .into_iter()
        .map(|u| {
            let of = if pool.contains(&u) { None } else { parent_of(&u) };
            (u, of)
        })
        .collect();
    let handles: Vec<_> = all
        .into_iter()
        .map(|(url, backup_of)| {
            tokio::spawn(async move {
                let (host, port) = match proxy::parse(&url) {
                    Ok(c) => (c.host, c.port),
                    Err(e) => {
                        return ProxyPing {
                            url,
                            host: String::new(),
                            port: 0,
                            ms: None,
                            alive: None,
                            error: Some(e),
                            backup_of,
                            stalled: false,
                            via_vpn: false,
                            path: crate::diagnostics::CheckPath::Plain,
                        }
                    }
                };
                let (h, p) = (host.clone(), port);
                // Три попытки, лучшая из удачных: один замер врёт - прокси,
                // на секунды переставший принимать новые соединения (бывает у
                // провайдеров), иначе висел бы красным «нет связи», хотя
                // мост через него работает. None - не ответил ни разу.
                let probe = tokio::task::spawn_blocking(move || {
                    use std::net::ToSocketAddrs;
                    let addr = format!("{h}:{p}").to_socket_addrs().ok()?.next()?;
                    (0..3)
                        .filter_map(|_| {
                            let t = std::time::Instant::now();
                            crate::net_bypass::connect_timeout(&addr, std::time::Duration::from_millis(2500))
                                .ok()
                                .map(|_| t.elapsed().as_millis() as u64)
                        })
                        .min()
                });
                // DNS-резолв внутри блокирующей задачи своего таймаута не имеет -
                // ограничиваем всё целиком, иначе зависший резолвер держит
                // «пинг» в UI десятки секунд.
                let ms = match tokio::time::timeout(std::time::Duration::from_secs(9), probe).await {
                    Ok(Ok(ms)) => ms,
                    _ => None,
                };
                // Порт не ответил - дальше проверять нечего. Выключенный сервер
                // и бан его IP у провайдера отсюда не различить - называем оба.
                let (alive, error, path, stalled) = if ms.is_none() {
                    let why = "Прокси не отвечает - порт закрыт, сервер выключен или провайдер не пускает к нему";
                    (None, Some(why.to_string()), crate::diagnostics::CheckPath::Plain, false)
                } else {
                    match probe_through_path(&url).await {
                        // Маленький запрос прошёл - а большой не встаёт ли?
                        (Ok(()), p) if stall_status(&url, deep).await => (Some(false), Some(STALL_TEXT.to_string()), p, true),
                        (Ok(()), p) => (Some(true), None, p, false),
                        (Err(e), p) => (Some(false), Some(e), p, false),
                    }
                };
                let via_vpn = ping_via_vpn(path, alive == Some(true));
                ProxyPing { url, host, port, ms, alive, error, backup_of, stalled, via_vpn, path }
            })
        })
        .collect();
    let mut out = Vec::new();
    // Номер в списке моста запоминаем до await: упавшая задача не сдвинет
    // номера остальных в отчёте.
    let mut indexed = Vec::new();
    for (index, h) in handles.into_iter().enumerate() {
        if let Ok(p) = h.await {
            indexed.push(index);
            out.push(p);
        }
    }
    // Итог - в память для отчёта поддержки (без файлов).
    let items: Vec<_> = out
        .iter()
        .zip(indexed)
        .map(|(p, index)| crate::diagnostics::PingItem {
            url: p.url.clone(),
            index,
            backup_of: p.backup_of,
            ok: p.alive == Some(true),
            error: p.error.clone(),
            path: p.path,
        })
        .collect();
    let tunnel = tokio::task::spawn_blocking(|| crate::net_bypass::route().is_some()).await.unwrap_or(false);
    crate::diagnostics::note_pool_ping(&items, tunnel);
    // Правило Happ «напрямую» больше не действует: мимо VPN прокси не ответил,
    // а обычным путём (через Happ) ответил - Happ ведёт его через себя.
    let stale: Vec<String> = out
        .iter()
        .filter(|p| p.path == crate::diagnostics::CheckPath::BypassRefused)
        .filter(|p| crate::vpn_fallback::in_happ_rule(&s, &p.host))
        .map(|p| p.host.clone())
        .collect();
    if !stale.is_empty() {
        tokio::task::spawn_blocking(move || forget_stale_happ_hosts(&stale));
    }
    // Скрытое предупреждение о прокси, который снова заработал, снимаем:
    // сломается ещё раз - человек увидит это как новую поломку.
    let alive: Vec<String> = out.iter().filter(|p| p.alive == Some(true)).map(|p| p.url.clone()).collect();
    if !alive.is_empty() && !s.muted_proxy_alerts.is_empty() {
        let _ = settings::with_settings(|s| {
            settings::unmute_alive(s, &alive);
            Ok(())
        });
    }
    out
}

/// Что сейчас идёт через прокси (для «Обзора»: всё выключено - подсказать).
#[tauri::command]
pub async fn proxy_usage() -> crate::usage::ProxyUsage {
    tokio::task::spawn_blocking(crate::usage::collect).await.unwrap_or_default()
}
