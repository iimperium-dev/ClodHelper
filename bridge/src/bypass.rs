//! Соединение с прокси мимо VPN (см. bypass_route): сначала через
//! физический интерфейс, а если за BYPASS_HEAD_START он не ответил -
//! параллельно обычным путём (через VPN). Берём первое удачное.
//!
//! Итог запоминается и уходит в /healthz («vpn_bypass»): программа по нему
//! говорит человеку, что VPN обойдён или что он не пускает мимо себя.
//! Если мимо не пускает, а через VPN прокси отвечает, следующие соединения
//! какое-то время идут сразу через VPN, без лишней задержки.
//!
//! Это поведение 1.0, и при выключенном запасном пути оно не меняется. С
//! включённым запасным путём (vpn_route) мост берёт здесь оба пути до прокси
//! по отдельности (paths) и выбирает сам.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use tokio::net::TcpStream;

use crate::bypass_route::Bypass;

/// Сколько ждём соединение мимо VPN, прежде чем параллельно пробовать
/// обычный путь. Физический путь обычно быстрее туннеля.
const BYPASS_HEAD_START: Duration = Duration::from_millis(1500);
/// Как часто заново смотрим таблицу маршрутов.
const ROUTE_TTL: Duration = Duration::from_secs(5);
/// Мимо VPN не пускает, а через VPN прокси отвечает - столько идём сразу
/// через VPN, потом пробуем обход снова (VPN могли переключить).
const PREFER_PLAIN_FOR: Duration = Duration::from_secs(10 * 60);
/// Привязанный к Wi-Fi сокет отказал быстрее этого - отказала система, а не
/// сеть: так режет VPN с kill switch («весь трафик только через меня»).
const LOCAL_REFUSAL: Duration = Duration::from_millis(300);

struct Memo {
    route: Option<Bypass>,
    checked: Option<Instant>,
    /// Последний итог соединения мимо VPN для этого туннеля.
    ok: Option<bool>,
    /// Когда обход последний раз удался.
    ok_at: Option<Instant>,
    prefer_plain_until: Option<Instant>,
    /// Поколение туннеля: растёт всякий раз, когда мост видит, что туннель
    /// пропал или сменился (имя, номер интерфейса). Одобрение программы
    /// (vpn_tunnel) - на одно поколение: на Mac следующий VPN часто получает
    /// тот же utunN с тем же номером, и только перерыв выдаёт, что это уже
    /// другой VPN. Начало - случайное: одобрение прошлого запуска моста к
    /// новому не подходит.
    gen: u64,
}

impl Default for Memo {
    fn default() -> Self {
        Memo { route: None, checked: None, ok: None, ok_at: None, prefer_plain_until: None, gen: first_gen() }
    }
}

/// Случайное начало поколений (меньше 2^52: число точно доходит до окна).
fn first_gen() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    (h.finish() >> 12) | 1
}

#[cfg(not(test))]
static MEMO: std::sync::Mutex<Option<Memo>> = std::sync::Mutex::new(None);

#[cfg(not(test))]
fn with<R>(f: impl FnOnce(&mut Memo) -> R) -> R {
    let mut g = MEMO.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Memo::default))
}

// Тесты идут параллельно в одном процессе: память обхода у каждого потока
// своя, иначе prefer_plain одного теста утекал бы в другой.
#[cfg(test)]
thread_local!(static MEMO: std::cell::RefCell<Memo> = std::cell::RefCell::new(Memo::default()));

#[cfg(test)]
fn with<R>(f: impl FnOnce(&mut Memo) -> R) -> R {
    MEMO.with(|m| f(&mut m.borrow_mut()))
}

/// Выход мимо VPN сейчас (с кэшем). Туннель сменился - прежний итог забыт.
#[cfg(not(test))]
async fn current() -> Option<Bypass> {
    current_seen(ROUTE_TTL).await.map(|(b, _)| b)
}

/// То же с кэшем на `ttl` и с поколением туннеля (снятым с той же проверки
/// таблицы). Таблицу смотрит один вызов за раз: пачка соединений после конца
/// кэша не запускает пачку проверок (на Mac каждая - запуск netstat).
#[cfg(not(test))]
async fn current_seen(ttl: Duration) -> Option<(Bypass, u64)> {
    static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let fresh = || with(|m| m.checked.is_some_and(|t| t.elapsed() < ttl).then(|| m.route.clone().map(|b| (b, m.gen))));
    if let Some(r) = fresh() {
        return r;
    }
    let _one = REFRESH.lock().await;
    // Пока ждали, таблицу могли уже посмотреть.
    if let Some(r) = fresh() {
        return r;
    }
    let route = tokio::task::spawn_blocking(crate::bypass_route::detect).await.ok().flatten();
    let gen = remember(route.clone());
    route.map(|b| (b, gen))
}

/// В тестах настоящую таблицу маршрутов не смотрим никогда: на машине
/// разработчика может быть включён свой VPN. Сеть задаёт fake.
#[cfg(test)]
async fn current() -> Option<Bypass> {
    current_seen(ROUTE_TTL).await.map(|(b, _)| b)
}

#[cfg(test)]
async fn current_seen(_ttl: Duration) -> Option<(Bypass, u64)> {
    let route = fake::get().map(|n| n.bypass());
    let gen = remember(route.clone());
    route.map(|b| (b, gen))
}

/// Тесты: мост посмотрел подставную сеть сейчас. Поколение её туннеля - его
/// программа пишет в одобрение (vpn_tunnel.gen).
#[cfg(test)]
pub fn observe() -> u64 {
    remember(fake::get().map(|n| n.bypass()))
}

/// Тесты: мост перезапустился - память обхода с нуля, поколения с нового
/// случайного начала.
#[cfg(test)]
pub fn restart() {
    with(|m| *m = Memo::default());
}

/// Запомнить свежий взгляд на таблицу. Вернёт поколение туннеля.
fn remember(mut route: Option<Bypass>) -> u64 {
    with(|m| {
        // Туннель пропал, появился или стал другим - новое поколение: прежнее
        // одобрение программы к нему не подходит, пока она не одобрит заново.
        let id = |r: Option<&Bypass>| r.map(|b| (b.tunnel.clone(), b.tunnel_index));
        if id(m.route.as_ref()) != id(route.as_ref()) {
            m.gen += 1;
        }
        if m.route.as_ref().map(|b| &b.tunnel) != route.as_ref().map(|b| &b.tunnel) {
            m.ok = None;
            m.ok_at = None;
            m.prefer_plain_until = None;
        }
        // Аппаратный адрес шлюза на миг не узнали (запись соседа обновляется) -
        // тот же выход и тот же шлюз: сеть прежняя, метка не прыгает.
        if let (Some(new), Some(old)) = (route.as_mut(), m.route.as_ref()) {
            if new.gateway_id.is_empty() && new.index == old.index && new.gateway == old.gateway {
                new.gateway_id = old.gateway_id.clone();
            }
        }
        m.route = route;
        m.checked = Some(Instant::now());
        m.gen
    })
}

/// Посмотреть таблицу маршрутов заново при следующем соединении (номер
/// интерфейса мог устареть, пока менялась сеть).
fn forget_route() {
    with(|m| m.checked = None);
}

/// Для /healthz: туннель, через какой интерфейс идём мимо и получилось ли.
/// None - VPN не забирает весь трафик, обходить нечего.
pub fn status_json() -> serde_json::Value {
    with(|m| match &m.route {
        Some(b) => serde_json::json!({
            "tunnel": b.tunnel,
            "via": b.iface,
            "ok": m.ok,
            "ok_age_sec": m.ok_at.map(|t| t.elapsed().as_secs()),
        }),
        None => serde_json::Value::Null,
    })
}

/// Туннель по последней проверке (без новой): какой и сколько их. Для /healthz.
pub fn tunnel() -> Option<(TunnelId, usize)> {
    #[cfg(test)]
    fake::get()?;
    with(|m| m.route.as_ref().map(|b| (TunnelId::of(b, m.gen), b.tunnels)))
}

/// Какой именно туннель: имя, номер интерфейса и поколение (см. Memo::gen).
/// Запасной путь идёт только через туннель, который одобрила программа
/// (правила, `vpn_tunnel`): другой VPN, даже с тем же именем и номером, для
/// него как «туннеля нет».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelId {
    pub name: String,
    pub index: u32,
    pub gen: u64,
}

impl TunnelId {
    fn of(b: &Bypass, gen: u64) -> Self {
        TunnelId { name: b.tunnel.clone(), index: b.tunnel_index, gen }
    }
}

/// TCP к прокси: мимо VPN, если он есть, с подстраховкой обычным путём.
pub async fn connect(host: &str, port: u16) -> std::io::Result<TcpStream> {
    #[cfg(test)]
    if let Some(n) = fake::get() {
        // Та же гонка, что в жизни: «мимо VPN» - адрес direct, «через VPN» - tunnel.
        remember(Some(n.bypass()));
        return race(n.dial_direct(), TcpStream::connect(n.tunnel)).await;
    }
    let Some(route) = current().await else {
        return TcpStream::connect((host, port)).await;
    };
    // Адрес - заранее: привязка к интерфейсу только для IPv4.
    let addr = tokio::net::lookup_host((host, port)).await?.find(SocketAddr::is_ipv4);
    let Some(addr) = addr else {
        return TcpStream::connect((host, port)).await;
    };
    race(bound(addr, route.index), TcpStream::connect(addr)).await
}

/// Гонка 1.0: сначала мимо VPN (`bypass`), через BYPASS_HEAD_START -
/// параллельно обычным путём (`plain`). Итог запоминается (prefer_plain).
async fn race(
    bypass: impl std::future::Future<Output = std::io::Result<TcpStream>>,
    plain: impl std::future::Future<Output = std::io::Result<TcpStream>>,
) -> std::io::Result<TcpStream> {
    if with(|m| m.prefer_plain_until.is_some_and(|t| Instant::now() < t)) {
        return plain.await;
    }

    tokio::pin!(bypass);
    // Обход успел сам - лучший случай.
    let early = tokio::time::timeout(BYPASS_HEAD_START, &mut bypass).await;
    let bypass_err = match early {
        Ok(Ok(s)) => {
            note(true, false);
            return Ok(s);
        }
        Ok(Err(e)) => Some(e),
        Err(_) => None,
    };
    // Обход отказал сразу или молчит - пробуем и обычный путь.
    tokio::pin!(plain);
    if let Some(e) = bypass_err {
        return finish_plain(plain.await, e);
    }
    tokio::select! {
        r = &mut bypass => match r {
            Ok(s) => {
                note(true, false);
                Ok(s)
            }
            Err(e) => finish_plain(plain.await, e),
        },
        r = &mut plain => match r {
            // Через VPN ответили раньше, а обход ещё молчит: он, скорее
            // всего, заблокирован. Дождаться его - ещё полтаймаута на
            // каждом соединении, поэтому считаем, что мимо не пускает.
            Ok(s) => {
                note(false, true);
                Ok(s)
            }
            Err(_) => match bypass.await {
                Ok(s) => {
                    note(true, false);
                    Ok(s)
                }
                Err(e) => {
                    note(false, false);
                    Err(e)
                }
            },
        },
    }
}

fn finish_plain(plain: std::io::Result<TcpStream>, bypass_err: std::io::Error) -> std::io::Result<TcpStream> {
    match plain {
        Ok(s) => {
            note(false, true);
            Ok(s)
        }
        Err(_) => {
            note(false, false);
            Err(bypass_err)
        }
    }
}

/// Запомнить итог: `ok` - обход удался; `plain_ok` - не удался, но через VPN
/// прокси ответил (тогда какое-то время ходим сразу через VPN).
fn note(ok: bool, plain_ok: bool) {
    with(|m| {
        m.ok = Some(ok);
        if ok {
            m.ok_at = Some(Instant::now());
            m.prefer_plain_until = None;
        } else if plain_ok {
            m.prefer_plain_until = Some(Instant::now() + PREFER_PLAIN_FOR);
        }
    });
}

// ─── Два пути до прокси (запасной путь, vpn_route) ───────────────

/// Метка сети для vpn_route: какой VPN и какой выход мимо него. Сменилась -
/// прошлый опыт не в счёт. Номер в имени туннеля (utun4 - utun5 после
/// переподключения на Mac) в метку не входит, шлюз выхода входит, и его
/// аппаратный адрес тоже: другой Wi-Fi с тем же адресом шлюза (192.168.1.1
/// почти у всех) - другой роутер, другая сеть. Вместе с меткой - сам туннель:
/// одобрен ли он, решает вызывающий.
///
/// `on_vpn` - какой-то прокси сейчас идёт через VPN: тогда таблицу смотрим
/// так же часто, как соединения. Перерыв между двумя VPN (Happ выключили,
/// рабочий VPN взял тот же utun) должен попасть между двумя взглядами, чтобы
/// поколение туннеля выросло.
pub async fn key(on_vpn: bool) -> Option<(String, TunnelId)> {
    // Фоновый круг: на Mac каждая проверка таблицы - запуск netstat, круг
    // сам по себе смотрит её реже. Соединения смотрят её по-прежнему.
    let ttl = if on_vpn { ROUTE_TTL } else { KEY_TTL };
    current_seen(ttl).await.map(|(b, gen)| (route_key(&b), TunnelId::of(&b, gen)))
}

/// Как давно смотренная таблица годится фоновому кругу (ROUTE_TICK 10 с).
const KEY_TTL: Duration = if cfg!(target_os = "macos") { Duration::from_secs(20) } else { ROUTE_TTL };

fn route_key(b: &Bypass) -> String {
    let kind = b.tunnel.trim_end_matches(|c: char| c.is_ascii_digit());
    format!("{kind}|{}|{}|{}", b.index, b.gateway, b.gateway_id)
}

/// Два пути до одного и того же прокси.
pub struct Paths {
    direct: SocketAddr,
    tunnel: SocketAddr,
    /// Интерфейс для прямого пути; None - без привязки (только в тестах).
    index: Option<u32>,
    pub key: String,
    /// Через какой туннель идёт путь «через VPN».
    pub tunnel_id: TunnelId,
    /// Прямой путь невозможен по адресу (fake_ip, cgnat): идём только через VPN.
    pub direct_unknown: Option<&'static str>,
    #[cfg(test)]
    fail: Option<fake::Fail>,
}

/// Что нашлось для прокси.
pub enum Found {
    /// Выбирать не из чего: VPN нет, адрес свой (домашняя сеть) или только
    /// IPv6. Идём как без запасного пути. Внутри - почему, если VPN есть, а
    /// второго пути у прокси нет (NOTE_IPV6, NOTE_LOCAL).
    None(Option<&'static str>),
    Paths(Paths),
}

/// Почему у прокси нет второго пути (route.direct_unknown в /healthz): только IPv6.
pub const NOTE_IPV6: &str = "ipv6";
/// Адрес прокси - свой компьютер или домашняя сеть: VPN тут ни при чём.
pub const NOTE_LOCAL: &str = "local";
/// Адрес прокси не определился.
pub const NOTE_DNS: &str = "dns";

/// Пути до прокси сейчас.
pub async fn paths(host: &str, port: u16) -> std::io::Result<Found> {
    #[cfg(test)]
    {
        fake::PATHS_CALLS.with(|c| c.set(c.get() + 1));
        if let Some(n) = fake::get() {
            let gen = remember(Some(n.bypass()));
            return Ok(match n.class {
                Some("local") => Found::None(Some(NOTE_LOCAL)),
                Some("ipv6") => Found::None(Some(NOTE_IPV6)),
                Some("dns") => return Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
                class => Found::Paths(Paths {
                    direct: n.direct,
                    tunnel: n.tunnel,
                    index: None,
                    key: route_key(&n.bypass()),
                    tunnel_id: TunnelId::of(&n.bypass(), gen),
                    direct_unknown: class,
                    fail: n.fail,
                }),
            });
        }
    }
    let Some((b, gen)) = current_seen(ROUTE_TTL).await else { return Ok(Found::None(None)) };
    let all: Vec<SocketAddr> = tokio::net::lookup_host((host, port)).await?.collect();
    let Some(addr) = all.iter().copied().find(SocketAddr::is_ipv4) else {
        return Ok(Found::None(all.first().map(|_| NOTE_IPV6)));
    };
    let class = match addr_class(addr.ip()) {
        AddrClass::Local => return Ok(Found::None(Some(NOTE_LOCAL))),
        AddrClass::Public => None,
        AddrClass::FakeIp => Some("fake_ip"),
        AddrClass::Cgnat => Some("cgnat"),
    };
    let key = route_key(&b);
    Ok(Found::Paths(Paths {
        direct: addr,
        tunnel: addr,
        index: Some(b.index),
        key,
        tunnel_id: TunnelId::of(&b, gen),
        direct_unknown: class,
        #[cfg(test)]
        fail: None,
    }))
}

#[derive(Debug, PartialEq)]
enum AddrClass {
    Public,
    /// Свой компьютер, домашняя сеть: VPN тут ни при чём.
    Local,
    /// 198.18.0.0/15: адрес выдал DNS самого VPN (fake-ip), настоящего
    /// адреса мост не знает, мимо VPN по нему не дойти.
    FakeIp,
    /// 100.64.0.0/10: адрес внутри другой сети (Tailscale, провайдер),
    /// мимо VPN через Wi-Fi до него тоже не дойти.
    Cgnat,
}

fn addr_class(ip: IpAddr) -> AddrClass {
    let IpAddr::V4(v4) = ip else { return AddrClass::Local };
    let [a, b, ..] = v4.octets();
    if v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified() {
        AddrClass::Local
    } else if a == 198 && (b & 0xfe) == 18 {
        AddrClass::FakeIp
    } else if a == 100 && (b & 0xc0) == 64 {
        AddrClass::Cgnat
    } else {
        AddrClass::Public
    }
}

/// Почему не открылся прямой путь.
pub enum DirectErr {
    /// Отказала сама система сразу: прямой путь закрыл VPN (kill switch).
    Vpn(std::io::Error),
    Net(std::io::Error),
}

impl Paths {
    /// TCP до прокси строго мимо VPN.
    pub async fn dial_direct(&self) -> Result<TcpStream, DirectErr> {
        #[cfg(test)]
        if let Some(f) = self.fail {
            return Err(f.error());
        }
        let t0 = Instant::now();
        let res = match self.index {
            Some(i) => match bound_socket(i) {
                Ok(sock) => sock.connect(self.direct).await,
                // Привязаться к Wi-Fi не дала сама система («нельзя») - прямой
                // путь закрыт. Другая ошибка - скорее устаревший номер
                // интерфейса (сеть менялась): таблицу посмотрим заново.
                Err(e) if denied(&e) => return Err(DirectErr::Vpn(e)),
                Err(e) => {
                    forget_route();
                    return Err(DirectErr::Net(e));
                }
            },
            None => TcpStream::connect(self.direct).await,
        };
        res.map_err(|e| {
            if vpn_refused(&e, t0.elapsed()) {
                DirectErr::Vpn(e)
            } else {
                DirectErr::Net(e)
            }
        })
    }

    /// TCP до того же прокси обычным путём, то есть через VPN.
    pub async fn dial_tunnel(&self) -> std::io::Result<TcpStream> {
        TcpStream::connect(self.tunnel).await
    }
}

/// Привязанный сокет отказал сразу и с ошибкой «нельзя», а не «нет ответа»:
/// так отвечает система, когда VPN закрыл всё мимо себя. «Сеть или узел
/// недоступны» на Mac бывает и от роутера по дороге - это сеть, не VPN.
fn vpn_refused(e: &std::io::Error, took: Duration) -> bool {
    took <= LOCAL_REFUSAL && denied(e)
}

/// Ошибка «нельзя» от самой системы: Windows - WSAEACCES и WSAEHOSTUNREACH
/// (так режет фильтр VPN с kill switch), Unix - EACCES и EPERM.
fn denied(e: &std::io::Error) -> bool {
    let Some(code) = e.raw_os_error() else { return false };
    #[cfg(windows)]
    {
        matches!(code, 10013 | 10065)
    }
    #[cfg(unix)]
    {
        matches!(code, libc::EACCES | libc::EPERM)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = code;
        false
    }
}

/// Итог для «vpn_bypass»: Some(true) - прокси ответил мимо VPN, Some(false) -
/// не открылось соединение ни мимо, ни через него, None - идём через VPN,
/// любой итог про путь мимо VPN был бы неправдой.
pub fn note_routed(ok: Option<bool>) {
    match ok {
        Some(ok) => note(ok, false),
        None => with(|m| m.ok = None),
    }
}

/// TCP-коннект с сокетом, привязанным к интерфейсу `index`.
async fn bound(addr: SocketAddr, index: u32) -> std::io::Result<TcpStream> {
    bound_socket(index)?.connect(addr).await
}

/// Сокет IPv4, привязанный к интерфейсу `index`, ещё без соединения.
fn bound_socket(index: u32) -> std::io::Result<tokio::net::TcpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    bind_to_interface(&sock, index)?;
    sock.set_nonblocking(true)?;
    let std: std::net::TcpStream = sock.into();
    Ok(tokio::net::TcpSocket::from_std_stream(std))
}

#[cfg(target_os = "macos")]
fn bind_to_interface(sock: &socket2::Socket, index: u32) -> std::io::Result<()> {
    sock.bind_device_by_index_v4(std::num::NonZeroU32::new(index))
}

#[cfg(target_os = "windows")]
fn bind_to_interface(sock: &socket2::Socket, index: u32) -> std::io::Result<()> {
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
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn bind_to_interface(_: &socket2::Socket, _: u32) -> std::io::Result<()> {
    Err(std::io::Error::other("обход VPN не поддерживается"))
}

/// Подставная сеть для тестов: у прямого пути и пути через VPN свои адреса.
/// На поток, чтобы параллельные тесты не мешали друг другу. Не задана -
/// VPN нет.
#[cfg(test)]
// Где запасного пути нет (vpn_route::supported), его тесты не собираются:
// подделка там не нужна.
#[cfg_attr(not(vpn_fallback), allow(dead_code))]
pub mod fake {
    use std::cell::Cell;
    use std::net::SocketAddr;

    /// Прямой путь не открывается.
    #[derive(Clone, Copy, Debug)]
    pub enum Fail {
        /// Обычный отказ сети.
        Refused,
        /// Систему не пускает VPN (kill switch).
        Vpn,
    }

    impl Fail {
        pub fn error(self) -> super::DirectErr {
            match self {
                Fail::Refused => {
                    super::DirectErr::Net(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
                }
                Fail::Vpn => super::DirectErr::Vpn(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            }
        }
    }

    #[derive(Clone, Copy)]
    pub struct Net {
        pub direct: SocketAddr,
        pub tunnel: SocketAddr,
        /// Имя туннеля.
        pub name: &'static str,
        /// Номер интерфейса туннеля.
        pub index: u32,
        /// Шлюз физического выхода (метка сети).
        pub gateway: &'static str,
        /// Его аппаратный адрес (метка сети).
        pub gateway_id: &'static str,
        /// Что за адрес у прокси: None - обычный, «fake_ip», «cgnat»,
        /// «local», «ipv6», «dns» (адрес не определился).
        pub class: Option<&'static str>,
        pub fail: Option<Fail>,
    }

    impl Net {
        pub fn new(direct: SocketAddr, tunnel: SocketAddr, name: &'static str) -> Net {
            Net { direct, tunnel, name, index: 20, gateway: "gw-home", gateway_id: "mac-home", class: None, fail: None }
        }

        pub fn bypass(&self) -> crate::bypass_route::Bypass {
            crate::bypass_route::Bypass {
                index: 7,
                iface: "Wi-Fi".into(),
                tunnel: self.name.into(),
                tunnel_index: self.index,
                gateway: self.gateway.into(),
                gateway_id: self.gateway_id.into(),
                tunnels: 1,
            }
        }

        /// Прямой путь для гонки 1.0.
        pub async fn dial_direct(self) -> std::io::Result<tokio::net::TcpStream> {
            match self.fail {
                Some(f) => Err(match f.error() {
                    super::DirectErr::Vpn(e) | super::DirectErr::Net(e) => e,
                }),
                None => tokio::net::TcpStream::connect(self.direct).await,
            }
        }
    }

    thread_local! {
        static NET: Cell<Option<Net>> = const { Cell::new(None) };
        /// Сколько раз мост искал два пути: с выключенной настройкой - ни разу.
        pub static PATHS_CALLS: Cell<u64> = const { Cell::new(0) };
    }

    /// None - «VPN выключен».
    pub fn set(n: Option<Net>) {
        NET.with(|c| c.set(n));
    }

    pub fn get() -> Option<Net> {
        NET.with(|c| c.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_classes() {
        for (a, want) in [
            ("8.8.8.8", AddrClass::Public),
            ("127.0.0.1", AddrClass::Local),
            ("192.168.1.5", AddrClass::Local),
            ("10.0.0.1", AddrClass::Local),
            ("169.254.1.1", AddrClass::Local),
            ("198.18.0.5", AddrClass::FakeIp),
            ("198.19.255.1", AddrClass::FakeIp),
            ("198.20.0.1", AddrClass::Public),
            ("100.100.1.1", AddrClass::Cgnat),
            ("100.63.0.1", AddrClass::Public),
            ("100.128.0.1", AddrClass::Public),
            ("::1", AddrClass::Local),
        ] {
            assert_eq!(addr_class(a.parse().unwrap()), want, "{a}");
        }
    }

    #[test]
    fn route_key_ignores_tunnel_number_but_not_network() {
        let b = |tunnel: &str, gw: &str| Bypass {
            index: 6,
            iface: "en0".into(),
            tunnel: tunnel.into(),
            tunnel_index: 20,
            gateway: gw.into(),
            gateway_id: "a0:b1:c2:d3:e4:f5".into(),
            tunnels: 1,
        };
        assert_eq!(route_key(&b("utun4", "192.168.1.1")), route_key(&b("utun5", "192.168.1.1")));
        assert_ne!(route_key(&b("utun4", "192.168.1.1")), route_key(&b("utun4", "10.0.0.1")));
        assert_ne!(route_key(&b("utun4", "192.168.1.1")), route_key(&b("wg", "192.168.1.1")));
        // Тот же адрес шлюза, другой роутер - другая сеть.
        let other = Bypass { gateway_id: "00:11:22:33:44:55".into(), ..b("utun4", "192.168.1.1") };
        assert_ne!(route_key(&b("utun4", "192.168.1.1")), route_key(&other));
    }

    /// Адрес роутера на миг не узнали - метка та же; пропал выход - забыли.
    #[test]
    fn gateway_id_is_kept_while_the_same_gateway_is_seen() {
        let with_id = Bypass {
            index: 6,
            iface: "en0".into(),
            tunnel: "utun4".into(),
            tunnel_index: 20,
            gateway: "192.168.1.1".into(),
            gateway_id: "a0:b1:c2:d3:e4:f5".into(),
            tunnels: 1,
        };
        let blank = Bypass { gateway_id: String::new(), ..with_id.clone() };
        remember(Some(with_id.clone()));
        remember(Some(blank.clone()));
        assert_eq!(with(|m| m.route.clone()), Some(with_id.clone()));
        remember(None);
        remember(Some(blank.clone()));
        assert_eq!(with(|m| m.route.clone()), Some(blank));
    }

    #[test]
    fn instant_permission_errors_mean_the_vpn_blocks_direct() {
        #[cfg(windows)]
        let (deny, unreach) = (10013, 10065);
        #[cfg(unix)]
        let (deny, unreach) = (libc::EACCES, libc::EPERM);
        let fast = Duration::from_millis(5);
        assert!(vpn_refused(&std::io::Error::from_raw_os_error(deny), fast));
        assert!(vpn_refused(&std::io::Error::from_raw_os_error(unreach), fast));
        // «Сеть или узел недоступны» быстро бывает и от роутера по дороге: это сеть.
        #[cfg(windows)]
        let net = [10051, 10060, 10061];
        #[cfg(unix)]
        let net = [libc::ENETUNREACH, libc::EHOSTUNREACH, libc::ECONNREFUSED];
        for code in net {
            assert!(!vpn_refused(&std::io::Error::from_raw_os_error(code), fast), "{code}");
        }
        assert!(!vpn_refused(&std::io::Error::from_raw_os_error(deny), Duration::from_secs(2)), "долго - это сеть");
        let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
        assert!(!vpn_refused(&refused, fast), "отказ прокси - не VPN");
    }

    /// Живая привязка к интерфейсу этой машины: cargo test live_bound -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_bound_connect() {
        let phys = crate::bypass_route::live_physical().expect("нет физического выхода");
        let addr: std::net::SocketAddr = "1.1.1.1:443".parse().unwrap();
        let s = super::bound(addr, phys.0).await.expect("привязанный коннект");
        println!("через {} (#{}) - {:?}", phys.1, phys.0, s.local_addr());
        // Несуществующий интерфейс - ошибка, а не тихий обычный путь.
        assert!(super::bound(addr, 999_999).await.is_err());
    }
}
