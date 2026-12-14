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
    /// Ваш IP напрямую - для совета вписать его у продавца. Только когда
    /// прокси отказал в доступе (REFUSED): у продавца бывает доступ по IP.
    pub home_ip: Option<String>,
    /// Каким путём шла проверка (для отчёта поддержки, в UI не уходит).
    #[serde(skip)]
    pub path: crate::diagnostics::CheckPath,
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
async fn probe_through_path(url: &str) -> (Result<(), String>, crate::diagnostics::CheckPath) {
    use crate::diagnostics::CheckPath;
    let url = remote_dns(url);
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
    // VPN включён - проверяем мимо него, как ходит мост. Мимо не пустил -
    // ещё раз обычным путём.
    let (b, bound) = crate::net_bypass::apply(first, &proxy_host(&url));
    let r = match client(b) {
        Ok(c) => probe_with(c).await,
        Err(e) => Err(e),
    };
    if bound && r.is_err() {
        let plain = match builder().and_then(client) {
            Ok(c) => probe_with(c).await,
            Err(e) => Err(e),
        };
        if plain.is_ok() {
            crate::net_bypass::note_blocked();
            return (plain, CheckPath::BypassRefused);
        }
        // Не прошло ни так, ни так: дело не в VPN.
        return (plain, CheckPath::BothFailed);
    }
    (r, if bound { CheckPath::Bypass } else { CheckPath::Plain })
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

async fn probe_with(client: reqwest::Client) -> Result<(), String> {
    let mut last = String::new();
    // Отказ самого прокси (403 и т.п.): важнее, чем «не подключился» к другой цели.
    let mut refused: Option<u16> = None;
    for target in PROBE_TARGETS {
        match client.get(*target).send().await {
            // Цели отвечают 204: работает, только если ответил сам сайт.
            Ok(r) if r.status().is_success() => return Ok(()),
            Ok(r) if r.status().as_u16() == 407 => return Err(refusal_text(407)),
            Ok(r) if r.status().is_server_error() => last = format!("Прокси ответил ошибкой {}", r.status().as_u16()),
            Ok(r) => {
                refused.get_or_insert(r.status().as_u16());
            }
            Err(e) if is_bad_auth(&e) => return Err(refusal_text(407)),
            // Молчит - другие цели не помогут, а ожидание умножится. Так бывает,
            // если сервер завис, или провайдер не пропускает к нему данные.
            Err(e) if e.is_timeout() => return Err("Порт открыт, но прокси молчит: сервер завис или ваш провайдер не пропускает к нему данные".into()),
            Err(e) if is_tunnel_refused(&e) => {
                if last.is_empty() {
                    last = "Прокси не открыл соединение с сайтом".into();
                }
            }
            // Ответ самого прокси (ошибка 5xx) говорит больше, чем «не подключился».
            Err(e) if e.is_connect() => {
                if !last.starts_with("Прокси") {
                    last = "Не удалось подключиться к прокси".into();
                }
            }
            Err(e) => last = format!("Ошибка: {e}"),
        }
    }
    match refused {
        Some(code) => Err(refusal_text(code)),
        None => Err(last),
    }
}

/// Ваш IP напрямую, мимо моста и прокси, - его вписывают в кабинете
/// продавца, когда доступ к прокси по IP. Путь - как у моста к прокси: мимо
/// VPN, если мост ходит так, и той же версии IP (прокси с адресом IPv4 видит
/// ваш IPv4, совет с IPv6 не помог бы). Узнаём только по действию человека
/// (`fetch`): это запрос на сторонний сайт. Фоновая проверка берёт
/// запомненный адрес, пока он свежий: сеть могла смениться.
async fn home_ip(proxy_host: &str, fetch: bool) -> Option<String> {
    use std::net::{IpAddr, Ipv4Addr};
    static CACHE: Mutex<Option<(bool, String, std::time::Instant)>> = Mutex::new(None);
    const KEEP: std::time::Duration = std::time::Duration::from_secs(10 * 60);
    let v6 = wants_v6(proxy_host);
    let cached = CACHE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some((was_v6, ip, at)) = cached {
        if was_v6 == v6 && at.elapsed() < KEEP {
            return Some(ip);
        }
    }
    if !fetch {
        return None;
    }
    #[derive(Deserialize)]
    struct Echo {
        ip: String,
    }
    let mut b = reqwest::Client::builder().no_proxy().timeout(std::time::Duration::from_secs(5));
    if !v6 {
        // Только IPv4: на сети с IPv6 запрос иначе ушёл бы по нему.
        b = b.local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    }
    let (b, _) = crate::net_bypass::apply(b, proxy_host);
    let echo: Echo = b.build().ok()?.get("https://ipleak.net/json/").send().await.ok()?.json().await.ok()?;
    let ip = echo.ip.trim().parse::<IpAddr>().ok().filter(|ip| ip.is_ipv6() == v6)?.to_string();
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((v6, ip.clone(), std::time::Instant::now()));
    Some(ip)
}

/// Прокси с адресом IPv6 видит ваш IPv6, с IPv4 или именем - IPv4 (у прокси
/// почти всегда IPv4).
fn wants_v6(proxy_host: &str) -> bool {
    proxy_host.trim_matches(['[', ']']).parse::<std::net::Ipv6Addr>().is_ok()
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

/// Клиент через прокси мимо VPN, если пинг не выяснил, что VPN туда не
/// пускает. На каждую загрузку свой: общий свёл бы их в одно соединение.
fn bypass_client(url: &str) -> Result<reqwest::Client, String> {
    let proxy = reqwest::Proxy::all(url).map_err(|e| format!("Неверный адрес прокси: {e}"))?;
    let b = reqwest::Client::builder().proxy(proxy).connect_timeout(std::time::Duration::from_secs(6));
    let (b, _) = crate::net_bypass::apply(b, &proxy_host(url));
    b.build().map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Замирает ли соединение через прокси: загрузки с разных серверов разом.
async fn stall_through(url: &str, targets: &[&str], idle: std::time::Duration) -> Option<bool> {
    let url = remote_dns(url);
    let mut set = tokio::task::JoinSet::new();
    for target in targets {
        let client = bypass_client(&url).ok()?;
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

/// Прокси, у которых полная проверка заметила замирание. Обычная проверка
/// пула (в фоне) дорогую проверку не повторяет, а берёт итог отсюда - иначе
/// прокси через 5 минут снова стал бы «рабочим». Снимает пометку только
/// следующая полная проверка: она идёт по действию человека.
static STALLED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn stall_marked(url: &str) -> bool {
    STALLED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|u| u == url)
}

fn set_stall_mark(url: &str, stalled: bool) {
    let mut list = STALLED.lock().unwrap_or_else(|e| e.into_inner());
    list.retain(|u| u != url);
    if stalled {
        list.push(url.to_string());
    }
}

/// Замирает ли после полной проверки: её итог, а понять не вышло (серверы
/// замера не ответили) - что было.
fn stall_after(marked: bool, verdict: Option<bool>) -> bool {
    verdict.unwrap_or(marked)
}

/// Замирает ли соединение через прокси. Качаем только по просьбе человека
/// (`deep`): это трафик. Иначе - что помним.
async fn stall_status(url: &str, deep: bool) -> bool {
    let marked = stall_marked(url);
    if !deep {
        return marked;
    }
    let stalled = stall_after(marked, stall_through(url, STALL_TARGETS, STALL_IDLE).await);
    set_stall_mark(url, stalled);
    stalled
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
    let mut last = "Не удалось начать замер".to_string();
    for target in targets {
        let meter = Arc::new(Mutex::new(SpeedMeter::default()));
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..SPEED_CONNS {
            set.spawn(download(bypass_client(&url)?, target.to_string(), meter.clone()));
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
    /// причину и подсказывает ваш IP.
    #[tokio::test]
    async fn forbidden_proxy_is_not_alive() {
        let port = proxy_answering(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        let err = probe_through(&format!("http://u:p@127.0.0.1:{port}")).await.unwrap_err();
        assert_eq!(err, "Прокси отказал в доступе (403)");
        assert!(err.starts_with(REFUSED));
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
        assert_eq!(STALLED.lock().unwrap().iter().filter(|u| *u == url).count(), 1);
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

    /// Ваш IP - той же версии, что адрес прокси: у прокси с IPv4 совет с
    /// IPv6 не помог бы.
    #[test]
    fn home_ip_family_follows_proxy() {
        assert!(!wants_v6("203.0.113.9"));
        assert!(!wants_v6("proxy.example.com"));
        assert!(wants_v6("[2001:db8::1]"));
        assert!(wants_v6("2001:db8::1"));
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

/// «Добавить исключения в Happ»: открыть Happ ссылкой с правилом «к прокси -
/// напрямую». Из Rust, а не из окна: окну разрешены только веб-ссылки.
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

/// Назначения «сервис → прокси из пула»: сохранить, переписать rules,
/// перезапустить мост (rules читаются при старте).
#[tauri::command]
pub async fn proxy_assignments_set(
    assignments: std::collections::HashMap<String, usize>,
) -> Result<(), String> {
    settings::set_proxy_assignments(assignments)?;
    tokio::task::spawn_blocking(|| -> Result<(), String> {
        crate::tasks::write_rules_file()?;
        shim::restart()
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))??;
    Ok(())
}

/// Проверка всего пула параллельно: TCP-пинг и маленький запрос через
/// каждый прокси. `deep` - ещё и не замирает ли соединение (качает 128 КБ
/// через каждый рабочий прокси) и ваш IP для прокси, отказавшего в доступе:
/// только по действию человека, в фоне - трафик и запрос на сторонний сайт.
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
                            home_ip: None,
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
                // Отказал в доступе: если у продавца доступ по IP, нужен ваш.
                let home_ip = match &error {
                    Some(e) if e.starts_with(REFUSED) => home_ip(&host, deep).await,
                    _ => None,
                };
                ProxyPing { url, host, port, ms, alive, error, backup_of, stalled, home_ip, path }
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
