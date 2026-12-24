//! clod-bridge - локальный HTTP-прокси-мост (Rust-реинкарнация local-proxy.py).
//!
//! Слушает 127.0.0.1:8889 без auth и решает, куда отправить каждое соединение:
//!   - AI-домены (Anthropic, OpenAI, …) → купленный upstream-прокси с auth
//!     (Proxy-Authorization впрыскивается автоматически);
//!   - всё остальное → напрямую (DIRECT), не тратя трафик upstream'а.
//!
//! Зачем Rust вместо PyInstaller-python: один статический exe ~1МБ без
//! антивирусных фолспозитивов и медленной распаковки onefile; и мост стал
//! достаточно умным для маршрутизации/failover - на python это уже боль.
//!
//! Возможности сверх старого моста:
//!   - domain-routing (режимы: all - всё через upstream, как раньше;
//!     smart - через upstream только AI-домены);
//!   - несколько --upstream с passive failover (упавший в отлёжке 30с);
//!   - GET /healthz на самом мосте - живые счётчики для Dashboard.
//!
//! CLI совместим со старым мостом: --upstream URL (повторяемый), --listen
//! HOST:PORT, --quiet. Новое: --rules FILE (JSON: mode/proxy_domains/
//! direct_domains). Без rules-файла ведёт себя ровно как старый мост (all).
//! Rules-файл перечитывается на лету (watch_rules): новые правила не
//! требуют перезапуска, открытые соединения не рвутся.
//! Дополнительно слушает 127.0.0.1:8890 (--strict-listen): этот вход всегда
//! отправляет запросы через upstream, независимо от rules, без DIRECT.
//!
//! Ещё один вход - SOCKS5 на 127.0.0.1:8891 (--socks-listen, "off" - выкл):
//! для приложений, которые умеют только SOCKS (Telegram для macOS). Всё,
//! что пришло туда, идёт ТОЛЬКО через upstream (как строгий вход), без DIRECT.
//!
//! --supervise: режим самосупервизии - процесс перезапускает сам себя как
//! воркер и поднимает упавшего через 5с (падает сразу после старта - пауза
//! растёт до 2 минут). Задача Планировщика вешается прямо
//! на exe: VBS/wscript-цикл (малварь-паттерн для антивирусов + депрекация
//! VBScript в Win11 24H2+) больше не нужен. windows_subsystem="windows" -
//! окна консоли нет ни у супервизора, ни у воркера.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod bypass;
mod bypass_route;
mod vpn_route;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::Deserialize;
use std::pin::Pin as IoPin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

/// Потолок одновременных соединений - защита от пика деплоя (см. историю
/// python-моста: без лимита too-many-threads ронял процесс и SSE-стрим).
const MAX_CONNECTIONS: usize = 256;
/// Максимум байтов заголовков первого запроса.
const HEAD_LIMIT: usize = 65536;
/// Таймаут установки прямого (DIRECT) TCP-соединения.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Таймаут TCP-коннекта к upstream'у. Короче DIRECT: живой прокси отвечает
/// за десятки миллисекунд, а зависший SYN раньше съедал 20с - дольше, чем
/// клиент готов ждать, и 502 приходил уже в закрытый сокет.
const UPSTREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
/// Сколько ждём ответа upstream'а на CONNECT. Прокси, принявший TCP, но
/// молчащий на CONNECT, - главный источник «зависших на 15с» запросов.
const UPSTREAM_REPLY_TIMEOUT: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(10)
};
/// Попыток на ОДИН и тот же upstream до отказа. Повтор безопасен: клиенту
/// ещё ничего не отвечено, а выходной IP тот же (прокси тот же).
const UPSTREAM_ATTEMPTS: usize = 2;
/// Подряд идущих отказов, после которых upstream считается нездоровым в
/// /healthz. Одиночный сбой - не повод красить дашборд в красный.
const UNHEALTHY_STREAK: u64 = 3;
/// Таймаут чтения заголовков от клиента.
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);
/// Отлёжка упавшего upstream'а перед повторной попыткой.
const UPSTREAM_COOLDOWN: Duration = Duration::from_secs(30);
/// Как часто писать в журнал отказ 429: при забитом лимите он идёт на
/// каждый запрос и вытеснял бы из «последних ошибок» всё остальное.
const BUSY_LOG_EVERY: Duration = Duration::from_secs(60);

/// AI-домены по умолчанию для режима smart (матч точный или по суффиксу
/// ".domain"). Лучше перебдеть: лишний домен через upstream - копейки, а
/// пропущенный - обрыв доступа из-за гео-блока.
const DEFAULT_PROXY_DOMAINS: &[&str] = &[
    // Anthropic / Claude
    "anthropic.com",
    "claude.ai",
    "claude.com",
    // OpenAI / ChatGPT / Codex
    "openai.com",
    "chatgpt.com",
    "oaistatic.com",
    "oaiusercontent.com",
    // Google AI (только AI-endpoint'ы, НЕ все googleapis.com)
    "generativelanguage.googleapis.com",
    "ai.google.dev",
    // Прочие частые AI-API
    "x.ai",
    "mistral.ai",
    "openrouter.ai",
    "perplexity.ai",
    "githubcopilot.com",
    // Cursor (Grok Build): API и вход - *.cursor.sh, новые адреса входа -
    // x.ai, grok.com, accounts.spacexsi.com.
    "cursor.sh",
    "cursor.com",
    "grok.com",
    "accounts.spacexsi.com",
    // Windsurf (Devin Desktop): сервер, модели и вход.
    "windsurf.com",
    "codeium.com",
    "codeiumdata.com",
    "devin.ai",
];

// ─── Конфигурация ────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Всё через upstream (поведение старого моста).
    All,
    /// Через upstream только AI-домены, остальное DIRECT.
    Smart,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::All => "all",
            Mode::Smart => "smart",
        }
    }
}

/// Свойство входного сокета, а не rules-файла: смена пользовательского режима
/// или списка исключений не может ослабить выделенный вход Claude.
#[derive(Clone, Copy, PartialEq)]
enum RoutingPolicy {
    Rules,
    UpstreamOnly,
    /// SOCKS5-вход (Telegram): только upstream; прокси - назначенный группе
    /// «telegram.org», иначе основной (№0).
    Socks,
    /// Закреплённый вход (--pin-listen ADDR=N): всё только через upstream №N.
    /// Так приложение (браузер и т.п.) получает «свой» прокси из пула.
    Fixed(usize),
    /// Вход сайтов (--sites-listen): правила как у общего входа, но режим
    /// всегда smart - через прокси только AI-домены и сайты пользователя,
    /// остальное напрямую, что бы ни стояло в глобальном режиме. Запоминает
    /// хосты для «Подсмотреть» (GET /hosts).
    Sites,
}

impl RoutingPolicy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Rules => "rules",
            Self::UpstreamOnly => "upstream_only",
            Self::Socks => "socks_upstream_only",
            Self::Fixed(_) => "fixed_upstream",
            Self::Sites => "sites",
        }
    }
    /// Вход решает по правилам (домены, сайты, DIRECT), а не «всё в upstream».
    fn uses_rules(self) -> bool {
        matches!(self, Self::Rules | Self::Sites)
    }
}

/// Сайты пользователя (`--sites FILE`, bridge-sites.json): домен → прокси
/// (None - «Авто»). Отдельно от rules-файла: таблица перечитывается на лету
/// (см. watch_sites), и добавление сайта не перезапускает мост - стримы
/// Claude Code не рвутся. Порядок - длина домена ↓: первый матч самый точный.
type SiteTable = Vec<(String, Option<usize>)>;

#[derive(Deserialize, Default)]
struct SitesFile {
    #[serde(default)]
    sites: Vec<SiteFileEntry>,
    /// Программы, которые Clod Helper не трогает: папки, в которых лежат их
    /// exe (антидетект-браузер с кучей профилей - одна папка на всех).
    /// Соединение от такой программы на входе сайтов идёт напрямую.
    #[serde(default)]
    bypass_apps: Vec<String>,
}

#[derive(Deserialize)]
struct SiteFileEntry {
    #[serde(default)]
    domains: Vec<String>,
    #[serde(default)]
    proxy: Option<usize>,
}

/// Таблица сайтов, общая для всех входов процесса.
#[derive(Default)]
struct Sites {
    table: std::sync::RwLock<Arc<SiteTable>>,
    /// Папки исключённых программ (нижний регистр, с завершающим «\»).
    bypass: std::sync::RwLock<Arc<Vec<String>>>,
}

impl Sites {
    fn get(&self) -> Arc<SiteTable> {
        self.table.read().map(|g| g.clone()).unwrap_or_default()
    }
    fn set(&self, t: SiteTable) {
        if let Ok(mut g) = self.table.write() {
            *g = Arc::new(t);
        }
    }
    fn bypass(&self) -> Arc<Vec<String>> {
        self.bypass.read().map(|g| g.clone()).unwrap_or_default()
    }
    fn set_bypass(&self, b: Vec<String>) {
        if let Ok(mut g) = self.bypass.write() {
            *g = Arc::new(b);
        }
    }
}

/// Папка программы для сравнения путей: нижний регистр, «\», завершающий «\».
fn norm_dir(p: &str) -> String {
    let mut s = p.trim().replace('/', "\\").to_lowercase();
    if !s.ends_with('\\') {
        s.push('\\');
    }
    s
}

/// Исключённые программы из bridge-sites.json.
fn parse_bypass(text: &str) -> Result<Vec<String>, String> {
    let f: SitesFile = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("не парсится: {e}"))?;
    Ok(f.bypass_apps.iter().map(|p| norm_dir(p)).filter(|p| p.len() > 3).collect())
}

/// Сколько живёт запись кэша «pid - путь к exe». PID переиспользуются, но не
/// за секунды: короткий срок защищает от чужой программы на старом номере.
#[cfg(any(windows, target_os = "macos"))]
const PID_PATH_TTL: std::time::Duration = std::time::Duration::from_secs(3);

/// Снимок «соединение - pid» годится для соединения, если снят не раньше,
/// чем начался поиск: к этому моменту соединение уже принято и есть в
/// таблице ОС. Более старый снимок нового соединения не знает - перечитать.
#[cfg(any(windows, test))]
fn snapshot_covers(taken: std::time::Instant, lookup_started: std::time::Instant) -> bool {
    taken >= lookup_started
}

/// Какой программе (путь к exe, нижний регистр) принадлежит соединение
/// клиента с портом `client_port` к нашему входу `our_port` на 127.0.0.1.
///
/// Таблица TCP читается целиком (поиска по одному порту в WinAPI нет), но
/// один раз на пачку соединений: кто ждал, пока другой поток читает,
/// берёт его свежий снимок. Вызывать из spawn_blocking.
#[cfg(windows)]
mod procmap {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{CloseHandle, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// pid - (путь, когда прочитан).
    static PATHS: Mutex<Option<HashMap<u32, (String, Instant)>>> = Mutex::new(None);

    /// Последний снимок таблицы: (порт клиента, наш порт) - pid.
    struct Snapshot {
        taken: Instant,
        rows: HashMap<(u16, u16), u32>,
    }
    static SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);

    fn owner_pid(client_port: u16, our_port: u16, started: Instant) -> Option<u32> {
        // Замок держим и на время чтения: параллельные поиски ждут один
        // снимок, а не читают таблицу каждый сам.
        let mut snap = SNAPSHOT.lock().ok()?;
        if let Some(s) = snap.as_ref().filter(|s| super::snapshot_covers(s.taken, started)) {
            return s.rows.get(&(client_port, our_port)).copied();
        }
        let taken = Instant::now();
        let rows = read_table()?;
        let pid = rows.get(&(client_port, our_port)).copied();
        *snap = Some(Snapshot { taken, rows });
        pid
    }

    /// Все TCP-соединения IPv4 с владельцами. Строки без владельца (pid 0,
    /// TIME_WAIT от закрытого соединения на том же порту) пропускаются.
    fn read_table() -> Option<HashMap<(u16, u16), u32>> {
        let mut size: u32 = 0;
        // SAFETY: первый вызов только узнаёт размер буфера.
        unsafe { GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_CONNECTIONS, 0) };
        for _ in 0..3 {
            let mut buf = vec![0u8; size as usize + 1024];
            let mut len = buf.len() as u32;
            // SAFETY: буфер нужного размера; WinAPI пишет MIB_TCPTABLE_OWNER_PID.
            let rc = unsafe {
                GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut len, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_CONNECTIONS, 0)
            };
            if rc != NO_ERROR {
                size = len;
                continue;
            }
            let count = u32::from_ne_bytes(buf[..4].try_into().ok()?) as usize;
            // Строки идут сразу за dwNumEntries (выравнивание - 4 байта).
            let rows = buf[4..].as_ptr().cast::<MIB_TCPROW_OWNER_PID>();
            let mut map = HashMap::with_capacity(count);
            for i in 0..count {
                // SAFETY: count строк в пределах буфера, который заполнил WinAPI.
                let r = unsafe { std::ptr::read_unaligned(rows.add(i)) };
                if r.dwOwningPid == 0 {
                    continue;
                }
                let local = u16::from_be(r.dwLocalPort as u16);
                let remote = u16::from_be(r.dwRemotePort as u16);
                map.entry((local, remote)).or_insert(r.dwOwningPid);
            }
            return Some(map);
        }
        None
    }

    fn exe_path(pid: u32) -> Option<String> {
        let cached = PATHS
            .lock()
            .ok()?
            .as_ref()
            .and_then(|c| c.get(&pid))
            .filter(|(_, at)| at.elapsed() < super::PID_PATH_TTL)
            .map(|(p, _)| p.clone());
        if cached.is_some() {
            return cached;
        }
        // SAFETY: открываем процесс только на чтение имени и сразу закрываем.
        let path = unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(h);
            if ok == 0 {
                return None;
            }
            String::from_utf16_lossy(&buf[..len as usize]).to_lowercase()
        };
        if let Ok(mut c) = PATHS.lock() {
            let c = c.get_or_insert_with(HashMap::new);
            if c.len() > 256 {
                c.retain(|_, (_, at)| at.elapsed() < super::PID_PATH_TTL);
            }
            c.insert(pid, (path.clone(), Instant::now()));
        }
        Some(path)
    }

    /// `started` - когда начался поиск (соединение уже принято).
    pub fn client_exe(client_port: u16, our_port: u16, started: Instant) -> Option<String> {
        exe_path(owner_pid(client_port, our_port, started)?)
    }
}

/// macOS: владелец соединения ищется через libproc - сначала по пути
/// отбираются процессы исключённых программ (дёшево), и только у них
/// перебираются TCP-сокеты: локальный порт = порт клиента, удалённый =
/// наш вход. Разметка struct socket_fdinfo (<sys/proc_info.h>) одинакова на
/// arm64 и x86_64 - смещения сверены компилятором.
#[cfg(target_os = "macos")]
mod procmap {
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;
    use std::sync::Mutex;
    use std::time::Instant;

    const PROC_PIDLISTFDS: i32 = 1;
    const PROX_FDTYPE_SOCKET: u32 = 2;
    const PROC_PIDFDSOCKETINFO: i32 = 3;
    const SOCKINFO_TCP: i32 = 2;
    const SOCKET_FDINFO_SIZE: usize = 792;
    const OFF_KIND: usize = 256;
    const OFF_FPORT: usize = 264;
    const OFF_LPORT: usize = 268;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct ProcFdInfo {
        fd: i32,
        fdtype: u32,
    }

    fn pids() -> Vec<i32> {
        // SAFETY: буфер на n pid; libproc пишет не больше переданного размера.
        unsafe {
            let n = libc::proc_listallpids(std::ptr::null_mut(), 0);
            if n <= 0 {
                return Vec::new();
            }
            let mut buf = vec![0i32; n as usize + 64];
            let got = libc::proc_listallpids(buf.as_mut_ptr() as *mut c_void, (buf.len() * 4) as i32);
            buf.truncate(got.max(0) as usize);
            buf
        }
    }

    /// Путь к исполняемому файлу процесса в виде norm_dir: «\», нижний регистр.
    fn path(pid: i32) -> Option<String> {
        let mut buf = vec![0u8; 4096];
        // SAFETY: буфер PROC_PIDPATHINFO_MAXSIZE (4×MAXPATHLEN).
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
        if n <= 0 {
            return None;
        }
        buf.truncate(n as usize);
        Some(String::from_utf8_lossy(&buf).replace('/', "\\").to_lowercase())
    }

    fn port(raw: &[u8], off: usize) -> u16 {
        // insi_lport/insi_fport - int, порт в сетевом порядке в младших 16 битах.
        let v = i32::from_ne_bytes(raw[off..off + 4].try_into().unwrap_or_default());
        u16::from_be(v as u16)
    }

    /// Есть ли у процесса TCP-сокет local=client_port → remote=our_port.
    fn owns(pid: i32, client_port: u16, our_port: u16) -> bool {
        // SAFETY: размеры буферов передаются libproc; читаем только записанное.
        unsafe {
            let bytes = libc::proc_pidinfo(pid, PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0);
            if bytes <= 0 {
                return false;
            }
            let mut fds = vec![ProcFdInfo::default(); bytes as usize / std::mem::size_of::<ProcFdInfo>() + 16];
            let size = (fds.len() * std::mem::size_of::<ProcFdInfo>()) as i32;
            let got = libc::proc_pidinfo(pid, PROC_PIDLISTFDS, 0, fds.as_mut_ptr() as *mut c_void, size);
            if got <= 0 {
                return false;
            }
            fds.truncate(got as usize / std::mem::size_of::<ProcFdInfo>());
            let mut info = vec![0u8; SOCKET_FDINFO_SIZE];
            for f in fds.iter().filter(|f| f.fdtype == PROX_FDTYPE_SOCKET) {
                let n = libc::proc_pidfdinfo(
                    pid,
                    f.fd,
                    PROC_PIDFDSOCKETINFO,
                    info.as_mut_ptr() as *mut c_void,
                    SOCKET_FDINFO_SIZE as i32,
                );
                if n as usize != SOCKET_FDINFO_SIZE {
                    continue;
                }
                let kind = i32::from_ne_bytes(info[OFF_KIND..OFF_KIND + 4].try_into().unwrap_or_default());
                if kind == SOCKINFO_TCP && port(&info, OFF_LPORT) == client_port && port(&info, OFF_FPORT) == our_port {
                    return true;
                }
            }
            false
        }
    }

    /// pid - (путь, когда прочитан) и pid, у которого нашлось прошлое
    /// соединение: у Chrome все сокеты держит один сетевой процесс.
    #[derive(Default)]
    struct Cache {
        paths: HashMap<i32, (String, Instant)>,
        last_hit: Option<i32>,
    }
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

    /// Соединение client_port → our_port открыла программа из папок `dirs`.
    ///
    /// Список pid читается на каждое соединение (один вызов), а путь - только
    /// у новых pid и у записей старше PID_PATH_TTL: только что запущенный
    /// браузер всегда попадает в проверку. Сокеты перебираются лишь у
    /// процессов из `dirs`. Вызывать из spawn_blocking.
    pub fn client_in(client_port: u16, our_port: u16, dirs: &[String]) -> bool {
        let me = std::process::id() as i32;
        let live = pids();
        let mut candidates: Vec<i32> = Vec::new();
        let last_hit = {
            let Ok(mut guard) = CACHE.lock() else { return false };
            let cache = guard.get_or_insert_with(Cache::default);
            let live_set: HashSet<i32> = live.iter().copied().collect();
            cache.paths.retain(|pid, _| live_set.contains(pid));
            for &pid in live.iter().filter(|&&p| p > 0 && p != me) {
                let fresh = cache.paths.get(&pid).filter(|(_, at)| at.elapsed() < super::PID_PATH_TTL);
                let exe = match fresh {
                    Some((exe, _)) => Some(exe.clone()),
                    None => {
                        // Путь не прочитался - не запоминаем, спросим снова.
                        let exe = path(pid);
                        if let Some(exe) = &exe {
                            cache.paths.insert(pid, (exe.clone(), Instant::now()));
                        }
                        exe
                    }
                };
                if exe.is_some_and(|exe| dirs.iter().any(|d| exe.starts_with(d.as_str()))) {
                    candidates.push(pid);
                }
            }
            cache.last_hit
        };
        // Сначала процесс, который владел прошлым соединением.
        if let Some(hit) = last_hit {
            if let Some(i) = candidates.iter().position(|&p| p == hit) {
                candidates.swap(0, i);
            }
        }
        let owner = candidates.into_iter().find(|&pid| owns(pid, client_port, our_port));
        if let (Some(pid), Ok(mut guard)) = (owner, CACHE.lock()) {
            guard.get_or_insert_with(Cache::default).last_hit = Some(pid);
        }
        owner.is_some()
    }

    #[cfg(test)]
    pub fn owner_path(client_port: u16, our_port: u16) -> Option<String> {
        pids().into_iter().find(|&pid| owns(pid, client_port, our_port)).and_then(path)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod procmap {
    pub fn client_in(_: u16, _: u16, _: &[String]) -> bool {
        false
    }
}

/// Соединение пришло от исключённой программы (только вход сайтов).
/// Поиск владельца - системные вызовы на миллисекунды: в отдельном потоке,
/// чтобы не держать воркер tokio с чужими соединениями.
async fn client_bypassed(state: &State, client: &TcpStream) -> bool {
    if state.routing_policy != RoutingPolicy::Sites {
        return false;
    }
    let bypass = state.sites.bypass();
    if bypass.is_empty() {
        return false;
    }
    let (Ok(peer), Ok(local)) = (client.peer_addr(), client.local_addr()) else { return false };
    let (client_port, our_port) = (peer.port(), local.port());
    #[cfg(windows)]
    let started = Instant::now();
    tokio::task::spawn_blocking(move || {
        #[cfg(windows)]
        return procmap::client_exe(client_port, our_port, started)
            .is_some_and(|exe| bypass.iter().any(|dir| exe.starts_with(dir.as_str())));
        #[cfg(not(windows))]
        procmap::client_in(client_port, our_port, &bypass)
    })
    .await
    .unwrap_or(false)
}

/// Хост, к которому ходили через вход сайтов («Подсмотреть»).
struct SeenHost {
    count: u64,
    /// Миллисекунды от старта моста.
    first_ms: u64,
    last_ms: u64,
    upstream: bool,
    /// Сайт пользователя, под который попал хост.
    site: Option<String>,
}

/// Сколько хостов помним для «Подсмотреть»: дольше - вытесняем самый давний.
const SEEN_CAP: usize = 1000;

/// JSON rules-файла (`bridge-rules.json`). Все поля опциональны - отсутствие
/// файла или поля означает дефолты (mode=all, встроенный список доменов).
#[derive(Deserialize, Default)]
struct RulesFile {
    mode: Option<String>,
    /// ДОПОЛНИТЕЛЬНЫЕ домены через upstream (расширяют встроенный список).
    proxy_domains: Option<Vec<String>>,
    /// Домены всегда напрямую (выигрывают у proxy_domains в любом режиме).
    direct_domains: Option<Vec<String>>,
    /// Домен → индекс upstream'а (порядок --upstream в argv): «Claude через
    /// прокси №0, ChatGPT через №1». Матч по суффиксу, самый длинный
    /// выигрывает. Индекс за пределами пула игнорируется.
    ///
    /// Назначение - СТРОГОЕ закрепление: используется ТОЛЬКО назначенный
    /// прокси, без failover на другие. Смена выходного IP опаснее короткого
    /// простоя: AI-сервисы (особенно Anthropic) флагают аккаунты за скачки
    /// IP. Failover работает только для доменов без назначения («Авто»).
    assignments: Option<std::collections::HashMap<String, usize>>,
    /// Резервы прокси: индекс прокси → индексы резервов по порядку.
    fallbacks: Option<std::collections::HashMap<String, Vec<usize>>>,
    /// Домены, которые мост не выпускает никуда (телеметрия Claude: отчёты
    /// об ошибках с именем компьютера и железом).
    block_domains: Option<Vec<String>>,
    /// Для какого списка прокси составлены индексы (pool_digest). На ходу
    /// правила для другого списка не применяются: «прокси №1» там - другой
    /// прокси, и закреплённый сервис ушёл бы на чужой IP. Их применит
    /// перезапуск с новым списком.
    pool: Option<String>,
    /// Запасной путь к прокси через VPN (см. vpn_route). Нет поля - выключен.
    vpn_fallback: Option<bool>,
    /// Прокси, которые в Happ прописаны «напрямую»: через Happ к ним не
    /// пройти. Программа пишет список, только пока включён Happ.
    vpn_direct_hosts: Option<Vec<String>>,
    /// Туннель, через который программа разрешила запасной путь (это не
    /// рабочий VPN): `{"name": "happ-tun", "index": 12, "gen": 7}`, как его
    /// показывает /healthz (vpn_route.tunnel, tunnel_index, tunnel_gen).
    /// Другой туннель, даже с тем же именем и номером, и тот же после
    /// перерыва (новое поколение) - для запасного пути «туннеля нет». Нет
    /// поля - через VPN мост не ходит.
    vpn_tunnel: Option<TunnelRule>,
    /// Счётчик «забыть неудачи через VPN» («Убрал» в окне про исключения
    /// Happ): сменился - мост забывает прошлые неудачи и паузы запасного пути
    /// и снова пробует через VPN. Без перезапуска, открытые соединения живут.
    vpn_reset: Option<u64>,
}

/// Одобренный туннель в rules-файле. `index` - номер интерфейса; нет его -
/// сверяем только имя. `gen` - поколение туннеля у этого запуска моста
/// (bypass::TunnelId::gen): без него одобрения нет. Туннель пропадал (или мост
/// перезапустился) - поколение новое, нужно новое одобрение: на Mac другой VPN
/// получает тот же utunN с тем же номером.
#[derive(Deserialize, Clone, Debug, PartialEq)]
struct TunnelRule {
    name: String,
    #[serde(default)]
    index: Option<u32>,
    #[serde(default)]
    gen: Option<u64>,
}

/// Запасной путь к прокси в снимке правил: меняется на лету, без перезапуска.
#[derive(Clone, Default, Debug, PartialEq)]
struct VpnRules {
    on: bool,
    /// Без пробелов, в нижнем регистре, по порядку, без повторов.
    direct_hosts: Vec<String>,
    /// Туннель, который одобрила программа (см. RulesFile::vpn_tunnel).
    tunnel: Option<TunnelRule>,
    /// См. RulesFile::vpn_reset.
    reset: u64,
    /// Поколение: растёт при каждом включении и выключении. Опыт прошлого
    /// включения новому не мешает.
    gen: u64,
}

impl VpnRules {
    fn of(on: Option<bool>, hosts: Option<Vec<String>>) -> Self {
        let mut direct_hosts: Vec<String> = hosts
            .unwrap_or_default()
            .iter()
            .map(|h| h.trim().trim_end_matches('.').to_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        direct_hosts.sort();
        direct_hosts.dedup();
        VpnRules { on: on.unwrap_or(false), direct_hosts, ..Default::default() }
    }

    /// Прокси в исключениях Happ: через Happ к нему не пройти.
    fn excludes(&self, host: &str) -> bool {
        !self.direct_hosts.is_empty() && self.direct_hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
    }

    /// Через этот туннель можно идти запасным путём: программа одобрила
    /// именно его (имя, номер интерфейса и поколение - без перерыва с тех
    /// пор, как она его проверила).
    fn approves(&self, t: &bypass::TunnelId) -> bool {
        self.tunnel
            .as_ref()
            .is_some_and(|a| a.name == t.name && a.index.is_none_or(|i| i == t.index) && a.gen == Some(t.gen))
    }
}

// ─── Правила (rules-файл) ────────────────────────────────────────

/// Резервы прокси пула: у какого прокси какие резервы по порядку (их задаёт
/// пользователь явно). Закреплённое за прокси (сервис, сайт, приложение)
/// уходит на резерв, пока прокси не работает, и возвращается, когда он
/// оживёт. Нет резервов - строгое закрепление, как раньше: IP не меняется.
#[derive(Clone, Default, Debug, PartialEq)]
struct Fallbacks {
    /// Индекс прокси - его резервы (индексы в пуле).
    backups: Vec<Vec<usize>>,
    /// Прокси сам резерв чьего-то: в «Авто» идёт после всех обычных.
    is_backup: Vec<bool>,
}

impl Fallbacks {
    /// Резервы под пул из `n` прокси. Чужие индексы, ссылки на себя и дубли
    /// отбрасываются; резерв не может иметь своих резервов (цепочка - один
    /// уровень: так предсказуемо, куда уйдёт трафик).
    fn new(n: usize, fallbacks: &[(usize, Vec<usize>)]) -> Self {
        let mut f = Fallbacks { backups: vec![Vec::new(); n], is_backup: vec![false; n] };
        let backup_set: std::collections::HashSet<usize> = fallbacks
            .iter()
            .flat_map(|(p, l)| l.iter().copied().filter(move |i| i != p))
            .filter(|&i| i < n)
            .collect();
        for (parent, list) in fallbacks {
            if *parent >= n || backup_set.contains(parent) {
                continue;
            }
            let mut chain: Vec<usize> = Vec::new();
            for &i in list {
                if i < n && i != *parent && !chain.contains(&i) {
                    chain.push(i);
                }
            }
            f.backups[*parent] = chain;
        }
        for i in backup_set {
            f.is_backup[i] = true;
        }
        f
    }

    fn backups(&self, i: usize) -> &[usize] {
        self.backups.get(i).map(Vec::as_slice).unwrap_or(&[])
    }

    fn is_backup(&self, i: usize) -> bool {
        self.is_backup.get(i).copied().unwrap_or(false)
    }
}

/// Правила rules-файла: режим, домены, назначения, резервы, блокировка.
/// Общие для всех входов и меняются на лету (watch_rules): программа,
/// добавленная в Clod Helper, не перезапускает мост, и открытые соединения
/// не рвутся. Что из них брать входу, решает его RoutingPolicy - свойство
/// сокета, не файла.
#[derive(Clone)]
struct Rules {
    mode: Mode,
    proxy_domains: Vec<String>,
    direct_domains: Vec<String>,
    /// (домен, индекс upstream'а) - привязка сервисов к конкретным прокси.
    assignments: Vec<(String, usize)>,
    fallbacks: Fallbacks,
    /// Домены, которые мост не выпускает никуда, ни через прокси, ни
    /// напрямую (телеметрия Claude, реклама Google - по тумблерам).
    blocked: Vec<String>,
    /// Запасной путь к прокси через VPN.
    vpn: VpnRules,
    /// Отпечаток применённого файла (rules_digest в /healthz); None - мост
    /// без rules-файла.
    digest: Option<String>,
}

impl Rules {
    /// Без rules-файла (или без его полей): как старый мост - режим all и
    /// встроенный список AI-доменов.
    fn builtin() -> Self {
        Rules {
            mode: Mode::All,
            proxy_domains: DEFAULT_PROXY_DOMAINS.iter().map(|s| s.to_string()).collect(),
            direct_domains: Vec::new(),
            assignments: Vec::new(),
            fallbacks: Fallbacks::default(),
            blocked: Vec::new(),
            vpn: VpnRules::default(),
            digest: None,
        }
    }

    fn blocks(&self, host: &str) -> bool {
        self.blocked.iter().any(|d| host_matches(host, d))
    }
}

/// Текущие правила процесса. Замена - целиком: соединение берёт один снимок
/// и решает по нему, половины старых и новых правил не бывает.
struct LiveRules(std::sync::RwLock<Arc<Rules>>);

impl LiveRules {
    fn new(r: Rules) -> Self {
        LiveRules(std::sync::RwLock::new(Arc::new(r)))
    }

    /// Отравленный замок (паника под ним) - всё равно прежние правила, а не
    /// дефолты: дефолты сняли бы закрепления.
    fn get(&self) -> Arc<Rules> {
        match self.0.read() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    fn set(&self, r: Rules) {
        match self.0.write() {
            Ok(mut g) => *g = Arc::new(r),
            Err(p) => *p.into_inner() = Arc::new(r),
        }
    }
}

/// Отпечаток текста rules-файла (FNV-1a, 64 бита, hex) - поле rules_digest
/// в /healthz. Clod Helper считает его по тексту, который записал, и так
/// видит, что мост перечитал именно эти правила. Формула общая с программой
/// (bridge_rules::digest) - менять только вместе.
fn rules_digest(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Список прокси моста: сколько их и отпечаток (pool_digest).
struct Pool {
    len: usize,
    digest: String,
}

impl Pool {
    fn of(upstreams: &[String]) -> Self {
        Pool { len: upstreams.len(), digest: pool_digest(upstreams) }
    }
}

/// Прокси без пароля: «схема://логин@адрес:порт». Индексы правил зависят
/// от порядка прокси и их логинов (один адрес с разными логинами - разные
/// выходные IP), а пароль в отпечаток не нужен.
fn pool_key(raw: &str) -> String {
    let raw = raw.trim();
    let Some((scheme, rest)) = raw.split_once("://") else {
        return raw.to_string();
    };
    match rest.rsplit_once('@') {
        Some((userinfo, host)) => {
            let user = userinfo.split_once(':').map_or(userinfo, |(u, _)| u);
            format!("{scheme}://{user}@{host}")
        }
        None => raw.to_string(),
    }
}

/// Отпечаток списка прокси - как его считает программа (bridge_rules::pool_digest).
fn pool_digest(upstreams: &[String]) -> String {
    rules_digest(&upstreams.iter().map(|u| pool_key(u)).collect::<Vec<_>>().join("\n"))
}

/// Разобрать текст rules-файла под пул из `pool` прокси.
fn parse_rules(text: &str, pool: usize) -> Result<Rules, String> {
    // BOM терпим: Блокнот/PowerShell пишут UTF-8 c BOM, serde_json его не ест.
    let r: RulesFile = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("не парсится: {e}"))?;
    let mut rules = Rules::builtin();
    if let Some(m) = r.mode.as_deref() {
        rules.mode = if m.eq_ignore_ascii_case("smart") { Mode::Smart } else { Mode::All };
    }
    rules.proxy_domains.extend(r.proxy_domains.unwrap_or_default());
    rules.direct_domains.extend(r.direct_domains.unwrap_or_default());
    for d in rules.proxy_domains.iter_mut().chain(rules.direct_domains.iter_mut()) {
        *d = normalize_host(d);
    }
    // Нормализация + детерминированный порядок (длина ↓, имя, индекс):
    // HashMap-порядок случаен, и при дублях-тезках победитель менялся
    // бы от рестарта к рестарту - а это скачок выходного IP.
    let mut v: Vec<(String, usize)> = r
        .assignments
        .unwrap_or_default()
        .into_iter()
        .map(|(k, i)| (k.trim_end_matches('.').to_ascii_lowercase(), i))
        .collect();
    v.sort_by(|a, b| {
        b.0.len()
            .cmp(&a.0.len())
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.1.cmp(&b.1))
    });
    v.dedup_by(|a, b| a.0 == b.0);
    rules.assignments = v;
    // Резервы: `"fallbacks": {"0": [2, 3]}` - у прокси №0 резервы №2 и №3.
    let mut fb: Vec<(usize, Vec<usize>)> = r
        .fallbacks
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, list)| Some((k.trim().parse().ok()?, list)))
        .collect();
    fb.sort_by_key(|(k, _)| *k);
    rules.fallbacks = Fallbacks::new(pool, &fb);
    rules.blocked = r.block_domains.unwrap_or_default().iter().map(|d| normalize_host(d)).collect();
    rules.blocked.retain(|d| !d.is_empty());
    rules.vpn = VpnRules {
        tunnel: r.vpn_tunnel.filter(|t| !t.name.trim().is_empty()),
        reset: r.vpn_reset.unwrap_or(0),
        ..VpnRules::of(r.vpn_fallback, r.vpn_direct_hosts)
    };
    rules.digest = Some(rules_digest(text));
    Ok(rules)
}

/// Почему мост не применил на ходу новый текст rules-файла. Прежние правила
/// остаются в обоих случаях.
#[derive(Debug, PartialEq)]
enum Reject {
    /// Ожидаемое состояние: правила применит перезапуск, программа делает
    /// его следом. В «последние ошибки» не попадает.
    Later(String),
    /// Битый файл.
    Broken(String),
}

/// Хосты, чей выходной IP не должен двоиться: строгий вход Claude (8890,
/// STRICT_HOSTS) и SOCKS-вход Telegram (8891) ведут их на один прокси.
const IDENTITY_HOSTS: [&str; 4] = ["claude.ai", "claude.com", "anthropic.com", "telegram.org"];

/// Правила меняют то, что должно смениться у всех соединений сразу: режим
/// или прокси Claude и Telegram. На ходу старые соединения остались бы на
/// прежнем прокси, а новые пошли бы через другой - сервис увидел бы два IP.
/// Такие правила применяет перезапуск (программа в этих случаях его и делает).
/// Запасной путь к прокси (vpn) - не из них: старые соединения живут на
/// своём пути, новые выбирают по новой настройке, прокси и IP те же.
fn needs_restart(now: &Rules, next: &Rules) -> Option<&'static str> {
    if now.mode != next.mode {
        return Some("меняет режим");
    }
    if IDENTITY_HOSTS.iter().any(|h| assigned(now, h) != assigned(next, h)) {
        return Some("меняет прокси Claude или Telegram");
    }
    None
}

/// Применить прочитанный на ходу текст rules-файла. Ok(true) - правила
/// заменены, Ok(false) - этот текст уже применён. Битый файл (Broken), правила
/// для другого списка прокси или со сменой режима и прокси Claude и Telegram
/// (Later) - Err, прежние правила остаются.
fn reload_rules(text: &str, pool: &Pool, live: &LiveRules) -> Result<bool, Reject> {
    let now = live.get();
    if now.digest.as_deref() == Some(rules_digest(text).as_str()) {
        return Ok(false);
    }
    let r: RulesFile = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| Reject::Broken(format!("не парсится: {e}")))?;
    if r.pool.as_deref().is_some_and(|p| p != pool.digest) {
        return Err(Reject::Later("составлен для другого списка прокси".into()));
    }
    let mut next = parse_rules(text, pool.len).map_err(Reject::Broken)?;
    if let Some(why) = needs_restart(&now, &next) {
        return Err(Reject::Later(why.into()));
    }
    // Поколение запасного пути - до замены снимка: подтверждённый отпечаток
    // (rules_digest) значит, что новая настройка уже действует.
    next.vpn.gen = now.vpn.gen + u64::from(now.vpn.on != next.vpn.on);
    live.set(next);
    Ok(true)
}

/// Как часто смотреть, не поменялся ли rules-файл.
const RULES_POLL: Duration = Duration::from_secs(1);

/// Что показал один взгляд на rules-файл.
#[derive(Debug, PartialEq)]
enum RulesCheck {
    /// Текст уже применён, или о нём уже сказано в журнале.
    Same,
    /// Правила заменены.
    Applied,
    /// Отказ на ходу: применит перезапуск.
    Later(String),
    /// Битый, пропавший или нечитаемый файл.
    Broken(String),
}

/// Один взгляд на rules-файл: прочитать целиком (несколько КБ) и сравнить
/// отпечаток с применённым. По времени записи и размеру смотреть нельзя: две
/// записи одного размера в один тик часов файла (на NTFS 1-15 мс, на HFS+ 1 с)
/// выглядят одинаково. `noted` - о чём уже сказано в журнале (отпечаток
/// отвергнутого текста или текст ошибки чтения): одно и то же не повторяем
/// каждую секунду, но файл всё равно читаем снова - временная ошибка чтения
/// (антивирус, блокировка) не оставляет старые правила до следующей записи.
fn check_rules(path: &str, pool: &Pool, live: &LiveRules, noted: &mut Option<String>) -> RulesCheck {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            let msg = if e.kind() == std::io::ErrorKind::NotFound {
                "пропал".to_string()
            } else {
                format!("не читается: {e}")
            };
            if noted.as_deref() == Some(msg.as_str()) {
                return RulesCheck::Same;
            }
            *noted = Some(msg.clone());
            return RulesCheck::Broken(msg);
        }
    };
    let digest = rules_digest(&text);
    if noted.as_deref() == Some(digest.as_str()) {
        return RulesCheck::Same;
    }
    match reload_rules(&text, pool, live) {
        Ok(applied) => {
            *noted = None;
            if applied {
                RulesCheck::Applied
            } else {
                RulesCheck::Same
            }
        }
        Err(r) => {
            *noted = Some(digest);
            match r {
                Reject::Later(why) => RulesCheck::Later(why),
                Reject::Broken(why) => RulesCheck::Broken(why),
            }
        }
    }
}

/// Перечитывать rules-файл (раз в секунду): режим, домены, назначения,
/// резервы и блок-лист меняются без перезапуска моста - открытые соединения
/// (стримы Claude Code, звонки) не рвутся. Битый или пропавший файл -
/// оставляем прежние правила: при старте мост на битом файле не запустился
/// бы, а на ходу падать нельзя. Первый круг сверяет файл сразу: его могли
/// переписать, пока мост стартовал.
async fn watch_rules(path: String, rules: Arc<LiveRules>, pool: Pool, log: Arc<State>) {
    let mut noted = None;
    loop {
        let before = rules.get();
        match check_rules(&path, &pool, &rules, &mut noted) {
            RulesCheck::Same => {}
            RulesCheck::Applied => {
                let r = rules.get();
                log.log(&format!(
                    "правила перечитаны: mode={}, доменов {}, назначений {}, блокировка {}",
                    r.mode.as_str(),
                    r.proxy_domains.len(),
                    r.assignments.len(),
                    r.blocked.len(),
                ));
                vpn_setting_changed(&log, &before, &r);
            }
            // Ожидаемое: программа пишет файл и следом перезапускает мост.
            // Не ошибка - в «Обзор» и диагностику не идёт.
            RulesCheck::Later(why) => {
                log.log(&format!("файл правил {path} {why} - применит перезапуск, пока прежние правила"));
            }
            RulesCheck::Broken(why) => log.log_err(&format!("файл правил {path} {why} - оставляю прежние правила")),
        }
        tokio::time::sleep(RULES_POLL).await;
    }
}

// ─── Запасной путь к прокси: фоновый круг ────────────────────────

/// Как часто смотрим, не выключили ли VPN, не сменилась ли сеть и не пора
/// ли проверить прямой путь.
const ROUTE_TICK: Duration = Duration::from_secs(10);
/// Файл решений запасного пути рядом с файлом правил: решение «через VPN»
/// переживает перезапуск моста (без адресов, только отпечатки).
const ROUTE_STORE: &str = "bridge-route.json";

/// Настройку запасного пути включили или выключили, или программа попросила
/// забыть неудачи через VPN (перечитаны правила).
fn vpn_setting_changed(state: &Arc<State>, before: &Rules, after: &Rules) {
    if !vpn_route::supported() {
        return;
    }
    if before.vpn.on && after.vpn.on && before.vpn.reset != after.vpn.reset {
        for u in state.upstreams.iter() {
            u.route.forget_failures();
        }
        state.log_event("запасной путь к прокси: прошлые неудачи через VPN забыты, пробую через VPN снова");
    }
    let waiting = || state.upstreams.iter().any(|u| u.route.seed_pending(Instant::now()));
    if before.vpn.on && after.vpn.on && before.vpn.tunnel != after.vpn.tunnel && after.vpn.tunnel.is_some() && waiting() {
        // Программа одобрила туннель (после запуска моста или перерыва VPN):
        // решение прошлого запуска, если оно ждёт, - сразу, без соединения.
        let st = state.clone();
        tokio::spawn(async move { restore_routes(&st).await });
    }
    if before.vpn.on == after.vpn.on {
        return;
    }
    let word = if after.vpn.on { "включён" } else { "выключен" };
    state.log_event(&format!("запасной путь к прокси: {word}"));
    if after.vpn.on {
        ensure_route_loop(state);
        return;
    }
    // Выключили: новые соединения идут как раньше, открытые живут на своём пути.
    for (i, u) in state.upstreams.iter().enumerate() {
        if let Some(ch) = u.route.reset(vpn_route::stage::OFF) {
            note_switch(state, i, ch);
        }
    }
    save_routes(state);
}

/// Фоновый круг живёт, только пока настройка включена: с выключенной у
/// моста нет ни таймеров, ни проверок сверх 1.19.
fn ensure_route_loop(state: &Arc<State>) {
    if !state.vpn.looping.swap(true, Ordering::SeqCst) {
        state.vpn.forget_tick();
        tokio::spawn(route_loop(state.clone()));
    }
}

async fn route_loop(state: Arc<State>) {
    loop {
        tokio::time::sleep(ROUTE_TICK).await;
        let rules = state.rules.get();
        if !rules.vpn.on {
            state.vpn.looping.store(false, Ordering::SeqCst);
            // Включили снова, пока круг решал выйти, - остаёмся.
            if state.rules.get().vpn.on && !state.vpn.looping.swap(true, Ordering::SeqCst) {
                continue;
            }
            return;
        }
        route_tick(&state, &rules, Instant::now(), std::time::SystemTime::now()).await;
    }
}

/// Один круг: компьютер проснулся - всё с начала; VPN пропал или сменилась
/// сеть - учесть; пора - проверить прямой путь. Решения на диск пишет
/// только круг: соединения файлы не трогают.
async fn route_tick(state: &Arc<State>, rules: &Rules, now: Instant, wall: std::time::SystemTime) {
    if !rules.vpn.on || !vpn_route::supported() {
        return;
    }
    route_tick_paths(state, rules, now, wall).await;
    let tunnel = state.upstreams.iter().any(|u| u.route.on_tunnel());
    if state.vpn.save_due(now, tunnel) {
        save_routes(state);
    }
}

async fn route_tick_paths(state: &Arc<State>, rules: &Rules, now: Instant, wall: std::time::SystemTime) {
    if state.vpn.note_tick(now, wall, ROUTE_TICK) {
        for (i, u) in state.upstreams.iter().enumerate() {
            if let Some(ch) = u.route.reset(vpn_route::stage::RESUME) {
                note_switch(state, i, ch);
            }
        }
    }
    // Помнить нечего и решение прошлого запуска не ждёт своей сети - таблицу
    // маршрутов не трогаем (на Mac это запуск netstat).
    let restoring = state.upstreams.iter().any(|u| u.route.seed_pending(now));
    if !restoring && !state.upstreams.iter().any(|u| u.route.active()) {
        return;
    }
    let on_vpn = state.upstreams.iter().any(|u| u.route.on_tunnel());
    let key = usable_key(rules, on_vpn).await;
    for (i, u) in state.upstreams.iter().enumerate() {
        if let Some(k) = key.as_deref() {
            u.route.restore(k, now);
        }
        if !u.route.active() {
            continue;
        }
        if let Some(ch) = u.route.sync(key.as_deref(), now) {
            note_switch(state, i, ch);
        }
        if let Some(epoch) = u.route.probe_due(now) {
            let st = state.clone();
            tokio::spawn(async move { probe_direct(&st, i, epoch).await });
        }
    }
}

/// Метка сети для запасного пути (как у plan): VPN есть, и программа одобрила
/// именно этот туннель. Другой туннель (рабочий VPN, даже с тем же именем) -
/// как «VPN нет»: решение ждёт GONE_GRACE, соединения идут как в 1.0.
/// `on_vpn` - кто-то идёт через VPN: таблицу смотреть без поблажек (bypass::key).
async fn usable_key(rules: &Rules, on_vpn: bool) -> Option<String> {
    let (key, tunnel) = bypass::key(on_vpn).await?;
    rules.vpn.approves(&tunnel).then(|| format!("{}|{key}", rules.vpn.gen))
}

/// Решения прошлого запуска - при старте, не дожидаясь первого соединения:
/// /healthz сразу показывает восстановленный путь (restored), а не «напрямую».
/// Сеть ещё не та или VPN ещё нет - попробует фоновый круг (seed_pending).
async fn restore_routes(state: &Arc<State>) {
    let rules = state.rules.get();
    if !rules.vpn.on || !vpn_route::supported() {
        return;
    }
    let Some(key) = usable_key(&rules, false).await else { return };
    // Пока смотрели таблицу, настройку могли выключить или включить заново.
    if !vpn_live(state, &rules) {
        return;
    }
    let now = Instant::now();
    for u in state.upstreams.iter() {
        u.route.restore(&key, now);
    }
}

/// Полная проверка прямого пути (TCP, рукопожатие, ответ). Отказ прокси -
/// не удача: вернёмся, только когда прямой путь правда работает.
async fn probe_direct(state: &Arc<State>, i: usize, epoch: u64) {
    let u = &state.upstreams[i];
    let Ok(Ok(bypass::Found::Paths(p))) = timeout(UPSTREAM_CONNECT_TIMEOUT, bypass::paths(&u.host, u.port)).await
    else {
        return;
    };
    let res = attempt_path(u, &p, vpn_route::Path::Direct, PROBE_HEAD, true).await;
    let Some(outcome) = outcome_of(u, &res) else { return };
    if let Some(ch) = u.route.probe_report(epoch, outcome, Instant::now()) {
        note_switch(state, i, ch);
    }
}

/// Смена пути прокси №i: в журнал событий, в лог (виден и с --quiet) и в
/// файл решений (его пишет фоновый круг, не соединение). В логе - номер
/// прокси, а не адрес: эти строки пишутся при каждой смене.
fn note_switch(state: &State, i: usize, ch: vpn_route::Switch) {
    use vpn_route::{stage, Path};
    state.vpn.record(i, ch);
    let m = format!("№{}", i + 1);
    let msg = match (ch.to, ch.stage) {
        (Path::Tunnel, stage::FAKE_IP | stage::CGNAT) => {
            format!("прокси {m}: его адрес достижим только через VPN, иду к нему через VPN")
        }
        (Path::Tunnel, stage::VPN_BLOCKS_DIRECT) => {
            format!("прокси {m}: VPN не пускает к нему напрямую, иду к нему через VPN")
        }
        (Path::Tunnel, why) => format!("прокси {m} не отвечает напрямую ({why}), иду к нему через VPN"),
        (Path::Direct, stage::PROBE) => format!("прокси {m} снова отвечает напрямую, иду к нему напрямую"),
        (Path::Direct, stage::VPN_GONE) => format!("прокси {m}: VPN выключен, иду к нему напрямую"),
        (Path::Direct, stage::NETWORK) => format!("прокси {m}: сменились VPN или сеть, снова пробую напрямую"),
        (Path::Direct, stage::RESUME) => format!("прокси {m}: компьютер проснулся, снова пробую напрямую"),
        (Path::Direct, stage::OFF) => format!("прокси {m}: запасной путь выключен, иду к нему напрямую"),
        (Path::Direct, why) => format!("прокси {m} не отвечает через VPN ({why}), иду к нему напрямую"),
    };
    state.log_event(&msg);
    state.vpn.mark_dirty();
}

/// Записать решения «через VPN» на диск (если файл решений задан).
fn save_routes(state: &State) {
    let routes = state.upstreams.iter().filter_map(|u| u.route.stored(&u.ident)).collect();
    state.vpn.save(routes);
}

/// vpn_route в /healthz. Нет поддержки на этой системе - null: программа по
/// этому полю решает, показывать ли настройку.
fn vpn_route_json(state: &State, rules: &Rules, tunnel: Option<&(bypass::TunnelId, usize)>, supported: bool) -> serde_json::Value {
    if !supported {
        return serde_json::Value::Null;
    }
    let (events, stats) = state.vpn.events_json();
    serde_json::json!({
        "enabled": rules.vpn.on,
        // Имя VPN, который забирает весь трафик; null - такого нет.
        "tunnel": tunnel.map(|t| t.0.name.as_str()),
        // Номер его интерфейса и поколение: вместе с именем программа
        // одобряет туннель (rules vpn_tunnel). Поколение растёт, когда туннель
        // пропадал или сменился, и с каждым запуском моста.
        "tunnel_index": tunnel.map(|t| t.0.index),
        "tunnel_gen": tunnel.map(|t| t.0.gen),
        "tunnels": tunnel.map_or(0, |t| t.1),
        // Запасной путь сейчас может идти через VPN: настройка включена, туннель
        // есть, и программа одобрила именно его.
        "usable": vpn_usable(rules, tunnel),
        "events": events,
        "stats": stats,
    })
}

/// Настройка включена, туннель есть, и это одобренный программой туннель.
fn vpn_usable(rules: &Rules, tunnel: Option<&(bypass::TunnelId, usize)>) -> bool {
    rules.vpn.on && tunnel.is_some_and(|t| rules.vpn.approves(&t.0))
}

struct Upstream {
    scheme: String,
    host: String,
    port: u16,
    /// base64(login:pass) для Proxy-Authorization, если в URL был auth.
    auth: Option<String>,
    /// Логин/пароль как есть - для SOCKS5 (RFC 1929).
    user: Option<(String, String)>,
    /// Сглаженное время подключения, мс (0 - ещё не мерили): «Авто»
    /// пробует сначала быстрые и стабильные прокси.
    ewma_ms: AtomicU64,
    /// URL с замаскированным паролем - для логов и /healthz.
    masked: String,
    /// Отпечаток прокси: схема, логин, адрес и порт (pool_key, без пароля),
    /// только хэш. Один адрес с разными логинами - разные прокси: по нему, а не
    /// по masked, записываются решения запасного пути (bridge-route.json).
    ident: String,
    ok: AtomicU64,
    fail: AtomicU64,
    /// Отказов подряд (сбрасывается первым успехом).
    streak: AtomicU64,
    /// Ответов 429 на CONNECT: прокси жив, но поставщик не пускает больше
    /// соединений разом. Программа по росту счётчика показывает уведомление.
    busy: AtomicU64,
    /// Когда последний раз писали 429 в журнал (не чаще BUSY_LOG_EVERY).
    busy_logged: Mutex<Option<Instant>>,
    /// Отлёжка после фейла коннекта: до этого момента upstream пропускается
    /// (passive failover). None - здоров.
    bad_until: Mutex<Option<Instant>>,
    /// Каким путём идём к этому прокси с запасным путём: мимо VPN или
    /// через него. Общий для всех входов.
    route: vpn_route::Route,
}

impl Upstream {
    fn cooling(&self) -> bool {
        self.bad_until
            .lock()
            .map(|g| g.map(|t| t > Instant::now()).unwrap_or(false))
            .unwrap_or(false)
    }
    fn healthy(&self) -> bool {
        self.streak.load(Ordering::Relaxed) < UNHEALTHY_STREAK
    }
    fn mark_ok(&self) {
        self.ok.fetch_add(1, Ordering::Relaxed);
        self.streak.store(0, Ordering::Relaxed);
        if let Ok(mut g) = self.bad_until.lock() {
            *g = None;
        }
    }
    fn note_latency(&self, ms: u64) {
        let old = self.ewma_ms.load(Ordering::Relaxed);
        let new = if old == 0 { ms } else { (old * 7 + ms * 3) / 10 };
        self.ewma_ms.store(new.max(1), Ordering::Relaxed);
    }
    /// Продлить отлёжку без счёта отказа (фоновая проверка - не трафик
    /// пользователя, в статистику ok/fail её не пишем).
    fn extend_cooling(&self) {
        if let Ok(mut g) = self.bad_until.lock() {
            *g = Some(Instant::now() + UPSTREAM_COOLDOWN);
        }
    }
    /// Поставщик отказал из-за лимита соединений (429). Здоровье не трогаем:
    /// прокси жив, и отлёжка уводила бы трафик с работающего прокси. true -
    /// пора записать в журнал (раз в BUSY_LOG_EVERY, а не на каждый запрос).
    fn mark_busy(&self) -> bool {
        self.busy.fetch_add(1, Ordering::Relaxed);
        let Ok(mut g) = self.busy_logged.lock() else { return false };
        let due = g.map_or(true, |t| t.elapsed() >= BUSY_LOG_EVERY);
        if due {
            *g = Some(Instant::now());
        }
        due
    }
    fn mark_fail(&self) {
        self.fail.fetch_add(1, Ordering::Relaxed);
        self.streak.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut g) = self.bad_until.lock() {
            *g = Some(Instant::now() + UPSTREAM_COOLDOWN);
        }
    }
}

struct State {
    started: Instant,
    listen: String,
    quiet: bool,
    routing_policy: RoutingPolicy,
    /// Правила rules-файла - общие для всех входов, меняются на лету.
    rules: Arc<LiveRules>,
    /// Сайты пользователя - общие для всех входов, меняются на лету.
    sites: Arc<Sites>,
    /// Хосты для «Подсмотреть» - только у входа сайтов.
    seen: Option<Mutex<std::collections::HashMap<String, SeenHost>>>,
    upstreams: Arc<Vec<Upstream>>,
    total: AtomicU64,
    /// Байты через туннели этого входа (см. tunnel).
    bytes: AtomicU64,
    active: AtomicU64,
    via_upstream: AtomicU64,
    via_direct: AtomicU64,
    errors: AtomicU64,
    /// Последние ошибки (секунды-от-старта, текст) - отдаются в /healthz,
    /// чтобы Dashboard мог показать пользователю ЧТО именно ломалось
    /// (супервизор запускает мост скрыто, stderr некуда смотреть).
    last_errors: Mutex<std::collections::VecDeque<(u64, String)>>,
    /// Последняя напечатанная ошибка и сколько раз она повторилась с тех пор:
    /// мёртвый прокси иначе пишет одну и ту же строку на каждый запрос.
    last_logged: Mutex<(String, u64)>,
    /// Запасной путь к прокси: журнал смен путей, фоновый круг, файл
    /// решений. Общий для всех входов.
    vpn: Arc<vpn_route::Shared>,
}

/// Сколько последних ошибок держим для /healthz.
const LAST_ERRORS_CAP: usize = 20;

impl State {
    /// Ещё один вход моста (строгий, SOCKS, закреплённый, сайтов): счётчики
    /// и ошибки свои, а правила, сайты и прокси - те же объекты, что у этого
    /// входа. Так перечитанные правила (watch_rules) действуют на всех входах
    /// сразу. «Подсмотреть» помнит хосты только вход сайтов.
    fn sibling(&self, listen: String, policy: RoutingPolicy) -> State {
        State {
            started: self.started,
            listen,
            quiet: self.quiet,
            routing_policy: policy,
            rules: self.rules.clone(),
            sites: self.sites.clone(),
            seen: (policy == RoutingPolicy::Sites).then(|| Mutex::new(std::collections::HashMap::new())),
            upstreams: self.upstreams.clone(),
            total: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            active: AtomicU64::new(0),
            via_upstream: AtomicU64::new(0),
            via_direct: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            last_errors: Mutex::new(std::collections::VecDeque::new()),
            last_logged: Mutex::new((String::new(), 0)),
            vpn: self.vpn.clone(),
        }
    }

    fn strict_ready(&self) -> bool {
        self.strict_ready_in(&self.rules.get())
    }

    /// То же по снимку правил, который соединение уже взяло.
    fn strict_ready_in(&self, rules: &Rules) -> bool {
        self.routing_policy == RoutingPolicy::UpstreamOnly
            // В мосте пока нет TLS до самого прокси. Не посылаем учётные
            // данные открытым текстом на якобы HTTPS endpoint.
            && matches!(strict_upstream(self, rules), Pin::Pinned(_))
    }

    /// Режим этого входа: вход сайтов всегда smart - через прокси только
    /// AI-домены и сайты пользователя, что бы ни стояло в правилах.
    fn mode_in(&self, rules: &Rules) -> Mode {
        if self.routing_policy == RoutingPolicy::Sites {
            Mode::Smart
        } else {
            rules.mode
        }
    }

    fn log(&self, msg: &str) {
        if !self.quiet {
            logfile::maybe_rotate();
            eprintln!("[{}] {msg}", wall_clock());
        }
    }
    /// Смена пути к прокси и настройки запасного пути: видны и в quiet-режиме
    /// (программа запускает мост с --quiet), но это не ошибки - в
    /// last_errors не идут.
    fn log_event(&self, msg: &str) {
        logfile::maybe_rotate();
        eprintln!("[{}] {msg}", wall_clock());
    }
    /// Ошибки видны и в quiet-режиме + попадают в кольцевой буфер /healthz.
    /// Подряд идущие одинаковые строки схлопываются в «повторилось N раз».
    fn log_err(&self, msg: &str) {
        logfile::maybe_rotate();
        if let Ok(mut last) = self.last_logged.lock() {
            if last.0 == msg {
                last.1 += 1;
            } else {
                if last.1 > 0 {
                    eprintln!("[{}] ERROR (предыдущее повторилось ещё {} раз)", wall_clock(), last.1);
                }
                eprintln!("[{}] ERROR {msg}", wall_clock());
                *last = (msg.to_string(), 0);
            }
        }
        if let Ok(mut g) = self.last_errors.lock() {
            if g.len() >= LAST_ERRORS_CAP {
                g.pop_front();
            }
            g.push_back((self.started.elapsed().as_secs(), msg.to_string()));
        }
    }
}

/// Собственный файл журнала (`--log FILE`). launchd пишет stderr в
/// StandardErrorPath бесконечно и сам не ротирует; мост открывает тот же
/// файл, подставляет его на место stderr и при превышении LOG_MAX_BYTES
/// переименовывает в `<файл>.1` (одна предыдущая копия) и начинает новый.
mod logfile {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};

    pub const LOG_MAX_BYTES: u64 = 1024 * 1024;
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    static LOCK: Mutex<()> = Mutex::new(());

    /// `<файл>.1` рядом с журналом.
    pub fn rotated_path(path: &Path) -> PathBuf {
        let mut p = path.as_os_str().to_owned();
        p.push(".1");
        PathBuf::from(p)
    }

    /// Переименовать журнал в `.1`, если он больше `limit`. true - ротировали.
    pub fn rotate_if_needed(path: &Path, limit: u64) -> std::io::Result<bool> {
        match std::fs::metadata(path) {
            Ok(m) if m.len() > limit => {
                std::fs::rename(path, rotated_path(path))?;
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Открыть журнал на дозапись и подставить его на место stderr.
    #[cfg(unix)]
    fn redirect_stderr(path: &Path) -> std::io::Result<()> {
        use std::os::unix::io::AsRawFd;
        let f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
        // SAFETY: dup2 атомарно заменяет fd 2 копией открытого дескриптора;
        // исходный `f` закрывается при drop, копия живёт до конца процесса.
        if unsafe { libc::dup2(f.as_raw_fd(), 2) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// Включить собственный журнал. На Windows stderr моста никуда не пишется
    /// (задача Планировщика без перенаправления) - флаг принимается, но no-op.
    pub fn init(path: &str) -> Result<(), String> {
        #[cfg(unix)]
        {
            let path = PathBuf::from(path);
            let _ = rotate_if_needed(&path, LOG_MAX_BYTES);
            redirect_stderr(&path).map_err(|e| format!("--log {}: {e}", path.display()))?;
            let _ = PATH.set(path);
        }
        #[cfg(not(unix))]
        let _ = path;
        Ok(())
    }

    /// Вызывается перед каждой записью в журнал: stat - копейки на фоне сети.
    pub fn maybe_rotate() {
        #[cfg(unix)]
        if let Some(path) = PATH.get() {
            let Ok(_guard) = LOCK.lock() else { return };
            if matches!(rotate_if_needed(path, LOG_MAX_BYTES), Ok(true)) {
                let _ = redirect_stderr(path);
            }
        }
    }
}

/// Текущее время UTC «YYYY-MM-DD HH:MM:SSZ» - без chrono: журнал launchd
/// иначе не сопоставить с жалобой пользователя («отвалилось в 4:20»).
fn wall_clock() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil-from-days (H. Hinnant), эпоха 1970-01-01.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// http://login:pass@ip:port → Upstream. Формат тот же, что у python-моста.
fn parse_upstream(raw: &str) -> Result<Upstream, String> {
    let u = url::Url::parse(raw).map_err(|e| format!("bad upstream URL: {e}"))?;
    if !matches!(u.scheme(), "http" | "https" | "socks5" | "socks5h") {
        return Err(format!(
            "upstream scheme must be http/https/socks5, got {}",
            u.scheme()
        ));
    }
    let host = u
        .host_str()
        .ok_or("upstream URL must include host")?
        .to_string();
    let port = u.port().ok_or("upstream URL must include port")?;
    let user = (!u.username().is_empty()).then(|| {
        let dec = |s: &str| {
            url::form_urlencoded::parse(s.as_bytes())
                .map(|(k, v)| if v.is_empty() { k.into_owned() } else { format!("{k}={v}") })
                .collect::<String>()
        };
        (dec(u.username()), dec(u.password().unwrap_or("")))
    });
    let (auth, masked) = if !u.username().is_empty() {
        let creds = format!("{}:{}", u.username(), u.password().unwrap_or(""));
        (
            Some(base64::engine::general_purpose::STANDARD.encode(creds)),
            format!("{}://{}:{}", u.scheme(), host, port),
        )
    } else {
        (None, format!("{}://{}:{}", u.scheme(), host, port))
    };
    Ok(Upstream {
        scheme: if u.scheme() == "socks5h" { "socks5".into() } else { u.scheme().to_string() },
        host,
        port,
        auth,
        user,
        ewma_ms: AtomicU64::new(0),
        masked,
        ident: rules_digest(&pool_key(raw)),
        ok: AtomicU64::new(0),
        fail: AtomicU64::new(0),
        streak: AtomicU64::new(0),
        busy: AtomicU64::new(0),
        busy_logged: Mutex::new(None),
        bad_until: Mutex::new(None),
        route: vpn_route::Route::default(),
    })
}

/// Запрос фоновой перепроверки упавшего прокси: CONNECT к стабильному хосту.
const PROBE_HEAD: &[u8] = b"CONNECT cp.cloudflare.com:443 HTTP/1.1\r\nHost: cp.cloudflare.com:443\r\n\r\n";
/// Как часто перепроверять упавшие прокси.
const PROBE_INTERVAL: Duration = Duration::from_secs(15);

/// Фоновая перепроверка упавших прокси. Без неё возврат на ожившего ждал
/// бы живого клиента - и тот платил бы таймаутом за каждую проверку.
/// Пока прокси мёртв, его отлёжка продлевается (трафик идёт через резерв
/// или другой прокси, никто не ждёт); ожил - отлёжка снимается, и
/// закреплённое за ним сразу возвращается на свой IP.
async fn probe_loop(state: Arc<State>) {
    loop {
        tokio::time::sleep(PROBE_INTERVAL).await;
        // Снимок правил на круг: запасной путь включают и выключают на лету.
        let rules = state.rules.get();
        for (i, u) in state.upstreams.iter().enumerate() {
            if u.streak.load(Ordering::Relaxed) == 0 {
                continue;
            }
            let alive = match attempt_upstream(&state, &rules, i, PROBE_HEAD, true).await {
                // 429 - прокси жив, просто занят лимитом соединений.
                Ok(conn) => matches!(conn.reply.as_deref().map(status_code), None | Some(Some(200..=299 | 429))),
                Err(_) => false,
            };
            if alive {
                u.mark_ok();
                state.log(&format!("прокси {} снова отвечает", u.masked));
            } else {
                u.extend_cooling();
            }
        }
    }
}

/// Правила при старте. Отсутствие файла - легальный кейс (правил нет), а
/// вот битый/нечитаемый файл дефолтами закрывать НЕЛЬЗЯ: дефолты = пустые
/// assignments, т.е. закреплённый Claude тихо уйдёт в failover на другой
/// выходной IP. Смена IP опаснее простоя, поэтому: ретраи (запись дашборда
/// могла совпасть с нашим стартом), затем fail-fast - супервизор перезапустит
/// с целым файлом. На ходу битый файл не роняет мост (см. watch_rules).
fn load_rules(path: Option<&str>, pool: usize) -> Rules {
    let Some(p) = path else {
        return Rules::builtin();
    };
    let mut last_err = String::new();
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
        let text = match std::fs::read_to_string(p) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Rules::builtin();
            }
            Err(e) => {
                last_err = format!("не читается: {e}");
                continue;
            }
        };
        match parse_rules(&text, pool) {
            Ok(parsed) => return parsed,
            Err(e) => last_err = e,
        }
    }
    eprintln!(
        "ERROR: rules file {p} {last_err} - отказ запуска: потеря закреплений опаснее простоя"
    );
    exit_on_startup_error(2);
}

// ─── Маршрутизация ───────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Route {
    Direct,
    Upstream,
}

/// Хвостовая точка FQDN ("claude.ai.") и регистр нормализуются - иначе
/// канонические имена обходили бы и роутинг, и закрепление.
fn normalize_host(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// Матч по суффиксу: "api.anthropic.com" матчится на "anthropic.com".
/// Оба аргумента уже нормализованы (normalize_host) - без аллокаций на
/// каждое сравнение: решение принимается на каждом соединении.
fn host_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

/// Сети Anthropic и Telegram (официальные диапазоны). Клиенты, идущие по
/// IP без имени (Telegram - к своим DC), иначе попадали бы в «напрямую»:
/// правила умного режима сопоставляются по доменам.
const SERVICE_NETS: &[(&str, u8)] = &[
    ("160.79.104.0", 21),
    ("2607:6bc0::", 48),
    ("149.154.160.0", 20),
    ("91.108.0.0", 16),
    ("91.105.192.0", 23),
    ("95.161.64.0", 20),
    ("185.76.151.0", 24),
    ("2001:b28:f23d::", 48),
    ("2001:b28:f23f::", 48),
    ("2001:67c:4e8::", 48),
    ("2a0a:f280::", 32),
];

fn is_service_ip(host: &str) -> bool {
    let Ok(ip) = host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>() else {
        return false;
    };
    let bits = |ip: std::net::IpAddr| -> u128 {
        match ip {
            std::net::IpAddr::V4(v) => u32::from(v) as u128,
            std::net::IpAddr::V6(v) => u128::from(v),
        }
    };
    SERVICE_NETS.iter().any(|(net, len)| {
        let Ok(net) = net.parse::<std::net::IpAddr>() else { return false };
        if net.is_ipv4() != ip.is_ipv4() {
            return false;
        }
        let width = if ip.is_ipv4() { 32 } else { 128 };
        let shift = width - *len as u32;
        (bits(ip) >> shift) == (bits(net) >> shift)
    })
}

fn decide(state: &State, rules: &Rules, host: &str) -> Route {
    if !state.routing_policy.uses_rules() {
        return Route::Upstream;
    }
    if rules.direct_domains.iter().any(|d| host_matches(host, d)) {
        return Route::Direct;
    }
    match state.mode_in(rules) {
        Mode::All => Route::Upstream,
        Mode::Smart => {
            if rules.proxy_domains.iter().any(|d| host_matches(host, d)) || is_service_ip(host) {
                Route::Upstream
            } else {
                Route::Direct
            }
        }
    }
}

// ─── Сеть: помощники ─────────────────────────────────────────────

/// TCP keepalive: NAT/файрвол между нами и upstream не должен тихо убивать
/// idle-соединение посреди долгого SSE-стрима Claude Code (та же логика,
/// что была в python-мосте).
fn enable_keepalive(stream: &TcpStream) {
    use socket2::{SockRef, TcpKeepalive};
    let ka = TcpKeepalive::new()
        .with_time(Duration::from_secs(30))
        .with_interval(Duration::from_secs(10));
    // 3 пробы вместо системных 8 (macOS): мёртвый пир виден за ~60с, а не ~110с.
    #[cfg(not(windows))]
    let ka = ka.with_retries(3);
    let _ = SockRef::from(stream).set_tcp_keepalive(&ka);
    let _ = stream.set_nodelay(true);
}

/// Прочитать заголовки первого запроса (до \r\n\r\n, лимит HEAD_LIMIT).
/// Дедлайн один на ВСЮ голову: per-read таймаут позволял клиенту, капающему
/// по байту, держать permit семафора бесконечно.
async fn read_head(client: &mut TcpStream) -> Result<Vec<u8>, String> {
    read_head_within(client, HEAD_TIMEOUT).await
}

/// То же для любого потока и дедлайна (ответ upstream'а на CONNECT).
/// Возвращает всё прочитанное: байты после головы (ServerHello, пришедший
/// одним пакетом с «200») тоже принадлежат клиенту.
async fn read_head_within<S: AsyncRead + Unpin>(
    stream: &mut S,
    deadline: Duration,
) -> Result<Vec<u8>, String> {
    read_head_tracked(stream, deadline).await.map_err(|(e, _)| e)
}

/// То же, но ошибка говорит, пришло ли до неё хоть что-то: байты без
/// конца заголовков - это ответ (не тот), а не молчание.
async fn read_head_tracked<S: AsyncRead + Unpin>(
    stream: &mut S,
    deadline: Duration,
) -> Result<Vec<u8>, (String, bool)> {
    let got = std::sync::atomic::AtomicBool::new(false);
    let read_all = async {
        let mut buf = Vec::with_capacity(2048);
        let mut chunk = [0u8; 8192];
        loop {
            let n = stream
                .read(&mut chunk)
                .await
                .map_err(|e| format!("head read: {e}"))?;
            if n == 0 {
                return Err("peer closed before full head".to_string());
            }
            got.store(true, Ordering::Relaxed);
            // Ищем конец только в новом хвосте (+3 байта стыка), а не
            // пересканируем весь буфер на каждом read.
            let from = buf.len().saturating_sub(3);
            buf.extend_from_slice(&chunk[..n]);
            if find_head_end(&buf[from..]).is_some() {
                return Ok(buf);
            }
            if buf.len() > HEAD_LIMIT {
                return Err("headers too large".to_string());
            }
        }
    };
    match timeout(deadline, read_all).await {
        Ok(Ok(buf)) => Ok(buf),
        Ok(Err(e)) => Err((e, got.load(Ordering::Relaxed))),
        Err(_) => Err(("head read timeout".to_string(), got.load(Ordering::Relaxed))),
    }
}

/// Код статуса из первой строки ответа ("HTTP/1.1 200 Connection established").
fn status_code(head: &[u8]) -> Option<u16> {
    let line_end = head.windows(2).position(|w| w == b"\r\n")?;
    let line = std::str::from_utf8(&head[..line_end]).ok()?;
    let mut parts = line.split_whitespace();
    if !parts.next()?.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse().ok()
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Убрать hop-by-hop proxy-заголовки; опционально добавить Proxy-Authorization.
/// Работает и для CONNECT, и для обычного запроса - правится только блок
/// заголовков до \r\n\r\n, остальные байты (начало тела) не трогаются.
///
/// `force_close`: мы форвардим ТОЛЬКО первый запрос соединения, дальше идёт
/// слепой pipe - keep-alive для plain-HTTP через мост опасен (второй запрос
/// ушёл бы без auth и/или на сокет первого хоста). Поэтому не-CONNECT
/// запросы принудительно закрываются: клиент откроет новое соединение.
/// HTTPS (CONNECT-туннели) это не касается.
fn rewrite_head(
    head: &[u8],
    auth: Option<&str>,
    strip_proxy_headers: bool,
    force_close: bool,
) -> Vec<u8> {
    let end = match find_head_end(head) {
        Some(i) => i,
        None => return head.to_vec(),
    };
    let (lines_part, rest) = head.split_at(end);
    let mut out: Vec<&[u8]> = Vec::new();
    for line in lines_part.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        let lower: Vec<u8> = line.iter().map(|b| b.to_ascii_lowercase()).collect();
        // Наш Proxy-Authorization всегда заменяет клиентский; Proxy-Connection
        // убираем при DIRECT (origin-серверу он не нужен и вреден).
        if lower.starts_with(b"proxy-authorization:") {
            continue;
        }
        if strip_proxy_headers && lower.starts_with(b"proxy-connection:") {
            continue;
        }
        if force_close
            && (lower.starts_with(b"connection:") || lower.starts_with(b"proxy-connection:"))
        {
            continue;
        }
        out.push(line);
    }
    let mut result = Vec::with_capacity(head.len() + 64);
    for (i, line) in out.iter().enumerate() {
        if i > 0 {
            result.extend_from_slice(b"\r\n");
        }
        result.extend_from_slice(line);
    }
    if let Some(a) = auth {
        result.extend_from_slice(format!("\r\nProxy-Authorization: Basic {a}").as_bytes());
    }
    if force_close {
        result.extend_from_slice(b"\r\nConnection: close");
    }
    result.extend_from_slice(rest); // rest начинается с \r\n\r\n
    result
}

/// Результат поиска назначения для хоста.
#[derive(Clone, Copy, PartialEq)]
enum Pin {
    /// Назначения нет - обычный маршрут и failover.
    None,
    /// Закреплён за живым индексом пула.
    Pinned(usize),
    /// Назначение есть, но индекс за пределами пула (rules и argv разошлись).
    /// По семантике закрепления это жёсткий отказ, а НЕ failover: уйти на
    /// другой прокси = сменить выходной IP сервиса.
    Broken,
}

/// Индекс прокси, назначенного хосту: самый длинный суффикс-матч из
/// assignments (индекс как в файле, без сверки с пулом).
fn assigned(rules: &Rules, host: &str) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None; // (длина домена, индекс)
    for (domain, idx) in &rules.assignments {
        if host_matches(host, domain) && best.map(|(l, _)| domain.len() > l).unwrap_or(true) {
            best = Some((domain.len(), *idx));
        }
    }
    best.map(|(_, i)| i)
}

/// Назначенный прокси для хоста: самый длинный суффикс-матч из assignments.
fn preferred_upstream(state: &State, rules: &Rules, host: &str) -> Pin {
    match assigned(rules, host) {
        None => Pin::None,
        Some(i) if i < state.upstreams.len() => Pin::Pinned(i),
        Some(_) => Pin::Broken,
    }
}

/// Хосты строгого входа Claude: у всех один прокси.
const STRICT_HOSTS: [&str; 3] = ["claude.ai", "claude.com", "anthropic.com"];

/// The dedicated Claude listener uses one identity for every destination.
/// Missing assignments pin the primary proxy; conflicting assignments fail closed.
fn strict_upstream(state: &State, rules: &Rules) -> Pin {
    let mut selected = None;
    for host in STRICT_HOSTS {
        match preferred_upstream(state, rules, host) {
            Pin::Broken => return Pin::Broken,
            Pin::Pinned(i) => {
                if selected.is_some_and(|previous| previous != i) {
                    return Pin::Broken;
                }
                selected = Some(i);
            }
            Pin::None => {}
        }
    }
    match selected {
        Some(i) => Pin::Pinned(i),
        None if !state.upstreams.is_empty() => Pin::Pinned(0),
        None => Pin::Broken,
    }
}

fn request_upstream(state: &State, rules: &Rules, host: &str) -> Pin {
    match state.routing_policy {
        RoutingPolicy::UpstreamOnly => strict_upstream(state, rules),
        RoutingPolicy::Socks => socks_upstream(state, rules),
        RoutingPolicy::Fixed(i) if i < state.upstreams.len() => Pin::Pinned(i),
        RoutingPolicy::Fixed(_) => Pin::Broken,
        RoutingPolicy::Rules | RoutingPolicy::Sites => preferred_upstream(state, rules, host),
    }
}

/// Сайт пользователя, под который попадает хост: (домен сайта, прокси).
fn site_for(state: &State, host: &str) -> Option<(String, Option<usize>)> {
    state
        .sites
        .get()
        .iter()
        .find(|(d, _)| host_matches(host, d))
        .cloned()
}

/// Куда отправить соединение: назначения сервисов (закрепления Claude)
/// главнее всего; затем сайты пользователя (через прокси, даже если домен в
/// direct_domains); затем обычные правила режима. Сайт с выбранным прокси -
/// строгое закрепление, как у сервисов: прокси вне пула = отказ, не failover.
/// `rules` - снимок, который соединение взяло один раз: перечитывание файла
/// посреди решения не смешает старые и новые правила.
fn route_plan(state: &State, rules: &Rules, host: &str) -> (Pin, Route, Option<String>) {
    let pin = request_upstream(state, rules, host);
    if pin != Pin::None {
        return (pin, Route::Upstream, None);
    }
    if state.routing_policy.uses_rules() {
        if let Some((site, proxy)) = site_for(state, host) {
            let pin = match proxy {
                Some(i) if i < state.upstreams.len() => Pin::Pinned(i),
                Some(_) => Pin::Broken,
                None => Pin::None,
            };
            return (pin, Route::Upstream, Some(site));
        }
    }
    (Pin::None, decide(state, rules, host), None)
}

/// Разобрать bridge-sites.json в таблицу. Пустой/отсутствующий файл - пусто.
fn parse_sites(text: &str) -> Result<SiteTable, String> {
    let f: SitesFile = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("не парсится: {e}"))?;
    let mut t: SiteTable = f
        .sites
        .into_iter()
        .flat_map(|s| {
            let proxy = s.proxy;
            s.domains.into_iter().map(move |d| (d, proxy))
        })
        .map(|(d, p)| (normalize_host(d.trim().trim_start_matches("*.").trim_start_matches('.')), p))
        .filter(|(d, _)| !d.is_empty())
        .collect();
    // Детерминированно: длина ↓, имя, затем «Авто» раньше закреплённого.
    t.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)).then_with(|| a.1.cmp(&b.1)));
    t.dedup_by(|a, b| a.0 == b.0);
    Ok(t)
}

fn load_sites(path: &str) -> Result<SiteTable, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_sites(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("не читается: {e}")),
    }
}

/// Исключённые программы из файла сайтов; ошибка - пусто (их таблица сайтов
/// при битом файле и так остаётся прежней, см. watch_sites).
fn load_bypass(path: &str) -> Vec<String> {
    std::fs::read_to_string(path).ok().and_then(|t| parse_bypass(&t).ok()).unwrap_or_default()
}

fn file_mtime(path: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Перечитывать сайты при изменении файла (раз в 2с по mtime). Битый файл -
/// оставляем прежнюю таблицу: в отличие от rules, падать тут нельзя - это
/// уронило бы и Claude, и всё остальное.
async fn watch_sites(path: String, sites: Arc<Sites>, log: Arc<State>) {
    let mut seen = file_mtime(&path);
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let now = file_mtime(&path);
        if now == seen {
            continue;
        }
        seen = now;
        match load_sites(&path) {
            Ok(t) => {
                log.log(&format!("сайты перечитаны: {} доменов", t.len()));
                sites.set(t);
                sites.set_bypass(load_bypass(&path));
            }
            Err(e) => log.log_err(&format!("файл сайтов {path} {e} - оставляю прежний список")),
        }
    }
}

/// Запомнить хост для «Подсмотреть» (только вход сайтов).
fn note_host(state: &State, host: &str, upstream: bool, site: Option<String>) {
    let Some(seen) = &state.seen else { return };
    let now = state.started.elapsed().as_millis() as u64;
    let Ok(mut map) = seen.lock() else { return };
    if let Some(h) = map.get_mut(host) {
        h.count += 1;
        h.last_ms = now;
        h.upstream = upstream;
        h.site = site;
        return;
    }
    if map.len() >= SEEN_CAP {
        if let Some(oldest) = map.iter().min_by_key(|(_, h)| h.last_ms).map(|(k, _)| k.clone()) {
            map.remove(&oldest);
        }
    }
    map.insert(host.to_string(), SeenHost { count: 1, first_ms: now, last_ms: now, upstream, site });
}

/// GET /hosts[?since=MS] - хосты с last ≥ since, свежие первыми.
fn hosts_json(state: &State, since: u64) -> String {
    let now = state.started.elapsed().as_millis() as u64;
    let mut hosts: Vec<serde_json::Value> = Vec::new();
    if let Some(Ok(map)) = state.seen.as_ref().map(|m| m.lock()) {
        let mut v: Vec<(&String, &SeenHost)> = map.iter().filter(|(_, h)| h.last_ms >= since).collect();
        v.sort_by(|a, b| b.1.last_ms.cmp(&a.1.last_ms).then_with(|| a.0.cmp(b.0)));
        hosts = v
            .into_iter()
            .map(|(host, h)| {
                serde_json::json!({
                    "host": host,
                    "count": h.count,
                    "first_ms": h.first_ms,
                    "last_ms": h.last_ms,
                    "via": if h.upstream { "proxy" } else { "direct" },
                    "site": h.site,
                })
            })
            .collect();
    }
    serde_json::json!({ "now_ms": now, "hosts": hosts }).to_string()
}

/// Telegram ходит по IP дата-центров, а не по доменам - назначение берём для
/// группы целиком (по «telegram.org»), иначе основной прокси. Один прокси на
/// все соединения: Telegram, как и Claude, не любит скачков IP.
fn socks_upstream(state: &State, rules: &Rules) -> Pin {
    match preferred_upstream(state, rules, "telegram.org") {
        Pin::None if !state.upstreams.is_empty() => Pin::Pinned(0),
        Pin::None => Pin::Broken,
        pin => pin,
    }
}

/// Установленный через upstream канал: сокет + ответ upstream'а на CONNECT
/// (его отдаём клиенту как есть; для plain HTTP ответ придёт через pipe).
/// Поток к цели через прокси: TCP, TLS (HTTPS-прокси) - для остального кода одно и то же.
trait Duplex: AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Duplex for T {}
type BoxStream = Box<dyn Duplex>;

struct UpstreamConn {
    stream: BoxStream,
    reply: Option<Vec<u8>>,
}

/// Почему попытка не удалась - для решения о пути (vpn_route).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fail {
    /// Путь до прокси не прошёл: стадия (vpn_route::stage).
    Path(&'static str),
    /// Прокси уже доказал путь (TLS, вход SOCKS) и потом замолчал или
    /// закрыл соединение: похоже, беда сайта, а не пути.
    Site(&'static str),
    /// Прямой путь закрыла сама система: VPN не пускает мимо себя.
    Local,
    /// Прокси отказал сам: другой путь не поможет.
    Refused,
    /// Ошибка наша (настройка, запрос): другой путь не поможет.
    Own,
}

/// Почему попытка не удалась. Без запасного пути важен только текст.
struct AttemptErr {
    msg: String,
    fail: Fail,
    /// Запрос мог уйти к сайту. Обычный HTTP после этого другим путём не
    /// повторяем: он мог дойти, а повтор сделал бы действие дважды.
    sent: bool,
    /// Попытка шла запасным путём (attempt_routed).
    routed: bool,
    /// Пробовали все пути, которые позволял план (оба или единственный: адрес
    /// fake-ip, пауза запасного пути): вторая попытка того же прокси только
    /// удвоила бы ожидание.
    exhausted: bool,
}

impl AttemptErr {
    fn new(fail: Fail, msg: impl Into<String>) -> Self {
        AttemptErr { msg: msg.into(), fail, sent: false, routed: false, exhausted: false }
    }

    fn path(stage: &'static str, msg: impl Into<String>) -> Self {
        Self::new(Fail::Path(stage), msg)
    }

    fn own(msg: impl Into<String>) -> Self {
        Self::new(Fail::Own, msg)
    }

    fn refused(msg: impl Into<String>) -> Self {
        Self::new(Fail::Refused, msg)
    }

    fn sent(mut self) -> Self {
        self.sent = true;
        self
    }

    /// Можно ли повторить другим путём: путь не прошёл, и запрос ещё не
    /// мог дойти до сайта (CONNECT повторять можно всегда).
    fn other_path_ok(&self, is_connect: bool) -> bool {
        matches!(self.fail, Fail::Path(_) | Fail::Site(_) | Fail::Local) && (is_connect || !self.sent)
    }

    fn outcome(&self) -> Option<vpn_route::Outcome> {
        use vpn_route::Outcome;
        Some(match self.fail {
            Fail::Path(s) => Outcome::Blocked(s),
            Fail::Site(s) => Outcome::Site(s),
            Fail::Local => Outcome::Local,
            Fail::Refused => Outcome::Refused,
            Fail::Own => return None,
        })
    }

    /// Не открылось само соединение.
    fn tcp(&self) -> bool {
        matches!(self.fail, Fail::Path(vpn_route::stage::TCP) | Fail::Local)
    }
}

/// Сколько ждать прокси после TCP.
#[derive(Clone, Copy)]
enum Budget {
    /// Каждый шаг (TLS, ответ на CONNECT) - своё время: как без запасного пути.
    Each(Duration),
    /// Все шаги вместе - до срока: так ограничен каждый путь запасного пути.
    Until(Instant),
}

impl Budget {
    fn left(self) -> Duration {
        match self {
            Budget::Each(d) => d,
            Budget::Until(t) => t.saturating_duration_since(Instant::now()),
        }
    }
}

/// TCP мимо VPN с запасным путём - как обычный коннект к прокси: медленный,
/// но рабочий прямой путь не должен уходить в VPN.
const DIRECT_CONNECT_TIMEOUT: Duration = UPSTREAM_CONNECT_TIMEOUT;
/// Весь один путь запасного пути: TCP, TLS, вход, ответ на CONNECT. Ответ
/// прокси при этом ждём столько же, сколько без запасного пути (медленный
/// сайт не должен выглядеть молчанием прокси), но не дольше этого срока.
/// Худший случай попытки - адрес прокси (до 4 с) и два пути по 12 с, 28 с:
/// второй попытки после неё нет (exhausted). Проверка моста в программе с
/// включённым запасным путём ждёт дольше (35 с).
const PATH_TOTAL: Duration = Duration::from_secs(12);

/// Одна попытка: TCP-коннект, отправка первого запроса с auth и - для
/// CONNECT - ожидание ответа прокси. Ошибка = клиенту ещё ничего не ушло,
/// попытку можно безопасно повторить. С включённым запасным путём внутри
/// может быть второй заход к тому же прокси другим путём.
async fn attempt_upstream(
    state: &State,
    rules: &Rules,
    i: usize,
    head: &[u8],
    is_connect: bool,
) -> Result<UpstreamConn, AttemptErr> {
    let u = &state.upstreams[i];
    if rules.vpn.on && vpn_route::supported() && vpn_live(state, rules) {
        match timeout(UPSTREAM_CONNECT_TIMEOUT, bypass::paths(&u.host, u.port)).await {
            Err(_) => return Err(AttemptErr::path(vpn_route::stage::TCP, "нет ответа на TCP-коннект")),
            // Адрес не определился: дальше как без запасного пути, с той же
            // ошибкой. Второго пути у такого прокси нет - программа не скажет
            // «пробую через VPN».
            Ok(Err(_)) => u.route.note(Some(bypass::NOTE_DNS)),
            // Пока искали адрес, запасной путь выключили: решение не трогаем.
            Ok(Ok(_)) if !vpn_live(state, rules) => {}
            Ok(Ok(bypass::Found::Paths(p))) => {
                u.route.note(None);
                // Прокси в исключениях Happ: Happ сам ведёт его напрямую,
                // «через VPN» был бы тот же прямой путь. Выбирать не из чего.
                // Туннель не тот, что одобрила программа (рабочий VPN, даже с
                // тем же именем), - для запасного пути VPN нет: как в 1.0.
                // Одобрение - по живым правилам: снимок соединения мог устареть.
                if !rules.vpn.excludes(&u.host) && state.rules.get().vpn.approves(&p.tunnel_id) {
                    return attempt_routed(state, rules, i, &p, head, is_connect).await;
                }
                if let Some(ch) = u.route.sync(None, Instant::now()) {
                    note_switch(state, i, ch);
                }
            }
            Ok(Ok(bypass::Found::None(why))) => {
                u.route.note(why);
                if let Some(ch) = u.route.sync(None, Instant::now()) {
                    note_switch(state, i, ch);
                }
            }
        }
    }
    attempt_plain(u, head, is_connect).await
}

/// Снимок правил соединения ещё держит запасной путь: его не выключили и
/// не включили заново после того, как снимок взят (долгий круг проверок,
/// долгое соединение). Иначе устаревший снимок оживил бы решение после
/// выключения.
fn vpn_live(state: &State, rules: &Rules) -> bool {
    let now = state.rules.get();
    now.vpn.on && now.vpn.gen == rules.vpn.gen
}

/// Попытка как без запасного пути (как в 1.19): TCP через bypass::connect -
/// мимо VPN с подстраховкой обычным путём.
async fn attempt_plain(u: &Upstream, head: &[u8], is_connect: bool) -> Result<UpstreamConn, AttemptErr> {
    let t0 = Instant::now();
    let tcp = timeout(
        UPSTREAM_CONNECT_TIMEOUT,
        // Мимо VPN, если он забрал весь трафик (см. bypass).
        bypass::connect(u.host.as_str(), u.port),
    )
    .await
    .map_err(|_| AttemptErr::path(vpn_route::stage::TCP, "нет ответа на TCP-коннект"))?
    .map_err(|e| AttemptErr::path(vpn_route::stage::TCP, format!("коннект: {e}")))?;
    enable_keepalive(&tcp);
    u.note_latency(t0.elapsed().as_millis() as u64);
    handshake(u, tcp, head, is_connect, Budget::Each(UPSTREAM_REPLY_TIMEOUT)).await
}

/// Попытка с двумя путями: сначала выбранный, и если он не прошёл - один
/// повтор другим. Прокси и его адрес те же самые: мимо прокси не ходим.
async fn attempt_routed(
    state: &State,
    rules: &Rules,
    i: usize,
    p: &bypass::Paths,
    head: &[u8],
    is_connect: bool,
) -> Result<UpstreamConn, AttemptErr> {
    let u = &state.upstreams[i];
    let key = format!("{}|{}", rules.vpn.gen, p.key);
    let (plan, ch) = u.route.plan(&key, p.direct_unknown, Instant::now());
    if let Some(ch) = ch {
        note_switch(state, i, ch);
    }
    let host = parse_request(head).map(|r| r.host).unwrap_or_default();
    let first = match routed_try(state, i, p, plan, plan.first, &host, head, is_connect).await {
        Err(e) if e.other_path_ok(is_connect) => e,
        Err(e) => return Err(AttemptErr { routed: true, ..e }),
        Ok(c) => return Ok(c),
    };
    let Some(second) = plan.second else {
        // Другого пути план не даёт: повтор того же пути - лишнее ожидание.
        return Err(AttemptErr { routed: true, exhausted: true, ..first });
    };
    match routed_try(state, i, p, plan, second, &host, head, is_connect).await {
        Ok(c) => Ok(c),
        Err(e) => {
            if first.tcp() && e.tcp() {
                bypass::note_routed(Some(false));
            }
            // Причина - прямого пути, она понятнее. Прямой путь закрыл сам
            // VPN - тогда пути через VPN.
            let (direct, tunnel) = if plan.first == vpn_route::Path::Direct { (first, e) } else { (e, first) };
            let sent = direct.sent || tunnel.sent;
            let main = if direct.fail == Fail::Local { tunnel } else { direct };
            Err(AttemptErr { sent, routed: true, exhausted: true, ..main })
        }
    }
}

/// Один путь запасного пути с отчётом о нём (vpn_route).
#[allow(clippy::too_many_arguments)]
async fn routed_try(
    state: &State,
    i: usize,
    p: &bypass::Paths,
    plan: vpn_route::Plan,
    path: vpn_route::Path,
    host: &str,
    head: &[u8],
    is_connect: bool,
) -> Result<UpstreamConn, AttemptErr> {
    use vpn_route::{Outcome, Path};
    let u = &state.upstreams[i];
    let t0 = Instant::now();
    let res = attempt_path(u, p, path, head, is_connect).await;
    // Обычный HTTP через HTTP-прокси: запрос ушёл, ответа прокси ещё не
    // видели - путь не доказан. Ошибка наша - тоже ничего не значит.
    let Some(outcome) = outcome_of(u, &res) else { return res };
    if path == Path::Direct || outcome.path_ok() {
        bypass::note_routed((path == Path::Direct && outcome.path_ok()).then_some(true));
    }
    let r = u.route.report(plan.epoch, path, t0, outcome, host, Instant::now());
    state.vpn.count(path, outcome, &r);
    if let Some(ch) = r.switch {
        note_switch(state, i, ch);
    }
    if r.refused {
        state.log_event(&format!("прокси №{} через VPN отказал: похоже, он пускает только с вашего адреса", i + 1));
    }
    match (res, outcome) {
        // Отказ через VPN ничего не доказывает: клиенту - ошибка первого пути.
        (Ok(c), Outcome::Refused) if path != plan.first => Err(AttemptErr::refused(reply_msg(&c)).sent()),
        // Редирект вместо ответа прокси - подмена по дороге: путь не прошёл.
        (Ok(c), Outcome::Blocked(st)) => Err(AttemptErr::path(st, reply_msg(&c)).sent()),
        (res, _) => res,
    }
}

/// Итог попытки для решения о пути. None - ничего не доказывает.
fn outcome_of(u: &Upstream, res: &Result<UpstreamConn, AttemptErr>) -> Option<vpn_route::Outcome> {
    use vpn_route::Outcome;
    match res {
        Ok(c) => match c.reply.as_deref() {
            // Обычный HTTP: у SOCKS вход прошёл, у HTTPS-прокси прошёл TLS -
            // путь доказан. У HTTP-прокси ответа ещё не было.
            None if u.scheme == "http" => None,
            None => Some(Outcome::Ok),
            Some(r) => Some(match status_code(r) {
                // 5xx - прокси жив, не дошёл до сайта. 429 - прокси жив,
                // но поставщик упёрся в лимит соединений: путь доказан.
                Some(200..=299 | 429 | 500..=599) => Outcome::Ok,
                // Настоящий прокси на CONNECT редиректом не отвечает: так
                // подменяет ответ провайдер или страница входа в сеть.
                Some(300..=399) => Outcome::Blocked(vpn_route::stage::INTERCEPTED),
                _ => Outcome::Refused,
            }),
        },
        Err(e) => e.outcome(),
    }
}

fn reply_msg(c: &UpstreamConn) -> String {
    let code = c.reply.as_deref().and_then(status_code).map(|c| c.to_string()).unwrap_or_else(|| "?".into());
    format!("ответил {code} на CONNECT")
}

/// Попытка строго одним путём.
async fn attempt_path(
    u: &Upstream,
    p: &bypass::Paths,
    path: vpn_route::Path,
    head: &[u8],
    is_connect: bool,
) -> Result<UpstreamConn, AttemptErr> {
    use vpn_route::{stage, Path};
    let t0 = Instant::now();
    let tcp = match path {
        Path::Direct => match timeout(DIRECT_CONNECT_TIMEOUT, p.dial_direct()).await {
            Err(_) => return Err(AttemptErr::path(stage::TCP, "нет ответа на TCP-коннект")),
            Ok(Err(bypass::DirectErr::Vpn(e))) => return Err(AttemptErr::new(Fail::Local, format!("коннект: {e}"))),
            Ok(Err(bypass::DirectErr::Net(e))) => return Err(AttemptErr::path(stage::TCP, format!("коннект: {e}"))),
            Ok(Ok(s)) => s,
        },
        Path::Tunnel => timeout(UPSTREAM_CONNECT_TIMEOUT, p.dial_tunnel())
            .await
            .map_err(|_| AttemptErr::path(stage::TCP, "нет ответа на TCP-коннект"))?
            .map_err(|e| AttemptErr::path(stage::TCP, format!("коннект: {e}")))?,
    };
    enable_keepalive(&tcp);
    // «Авто» сортирует прокси по скорости прямого пути: время через VPN её не мерит.
    if path == Path::Direct {
        u.note_latency(t0.elapsed().as_millis() as u64);
    }
    let until = (Instant::now() + UPSTREAM_REPLY_TIMEOUT).min(t0 + PATH_TOTAL);
    handshake(u, tcp, head, is_connect, Budget::Until(until)).await
}

/// Рукопожатие с прокси поверх готового TCP.
async fn handshake(
    u: &Upstream,
    tcp: TcpStream,
    head: &[u8],
    is_connect: bool,
    budget: Budget,
) -> Result<UpstreamConn, AttemptErr> {
    match u.scheme.as_str() {
        "socks5" => socks5_upstream(u, tcp, head, is_connect, budget).await,
        "https" => {
            let tls = timeout(budget.left(), tls_connect(&u.host, tcp))
                .await
                .map_err(|_| AttemptErr::path(vpn_route::stage::TLS, "TLS к прокси: нет ответа"))??;
            http_upstream(u, Box::new(tls), head, is_connect, budget, true).await
        }
        _ => http_upstream(u, Box::new(tcp), head, is_connect, budget, false).await,
    }
}

/// HTTP(S)-прокси: первый запрос с Proxy-Authorization; для CONNECT - ждём ответ.
/// `proven` - путь до прокси уже доказан (TLS прошёл).
async fn http_upstream(
    u: &Upstream,
    mut stream: BoxStream,
    head: &[u8],
    is_connect: bool,
    budget: Budget,
    proven: bool,
) -> Result<UpstreamConn, AttemptErr> {
    use vpn_route::stage;
    let rewritten = rewrite_head(head, u.auth.as_deref(), false, !is_connect);
    stream
        .write_all(&rewritten)
        .await
        .map_err(|e| AttemptErr::path(stage::CLOSED, format!("запись запроса: {e}")).sent())?;
    if !is_connect {
        // Ответ на обычный HTTP - это ответ origin'а, он может думать долго
        // (стрим LLM): таймаут на него вешать нельзя.
        return Ok(UpstreamConn { stream, reply: None });
    }
    let reply = read_head_tracked(&mut stream, budget.left())
        .await
        .map_err(|(e, got)| {
            let silent = e.contains("timeout");
            let msg = if silent {
                "принял соединение, но молчит на CONNECT".to_string()
            } else {
                format!("ответ на CONNECT: {e}")
            };
            let st = if silent { stage::SILENT } else { stage::CLOSED };
            let fail = match (got, proven) {
                // Байты без конца заголовков - прокси ответил, но не то.
                (true, _) => Fail::Refused,
                (false, true) => Fail::Site(st),
                (false, false) => Fail::Path(st),
            };
            AttemptErr::new(fail, msg).sent()
        })?;
    Ok(UpstreamConn { stream, reply: Some(reply) })
}

/// TLS до HTTPS-прокси: логин/пароль больше не идут открытым текстом.
async fn tls_connect(
    host: &str,
    tcp: TcpStream,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, AttemptErr> {
    use std::sync::OnceLock;
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    let config = CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            Arc::new(
                rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                    .with_safe_default_protocol_versions()
                    .expect("TLS versions")
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone();
    // Неверное имя - наша настройка, другой путь не поможет.
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| AttemptErr::own(format!("TLS: неверное имя прокси {host}")))?;
    tokio_rustls::TlsConnector::from(config)
        .connect(name, tcp)
        .await
        .map_err(|e| AttemptErr::path(vpn_route::stage::TLS, format!("TLS к прокси: {e}")))
}

/// SOCKS5-прокси (RFC 1928/1929): CONNECT к цели по имени (резолвит прокси -
/// DNS не утекает). Клиенту на CONNECT отвечаем сами «200», хвост запроса
/// (ранний ClientHello) уходит цели; обычный HTTP - в origin-form.
async fn socks5_upstream(
    u: &Upstream,
    mut tcp: TcpStream,
    head: &[u8],
    is_connect: bool,
    budget: Budget,
) -> Result<UpstreamConn, AttemptErr> {
    use vpn_route::stage;
    let req = parse_request(head).map_err(AttemptErr::own)?;
    // Вход прошёл: дальше путь доказан, молчание и обрыв - беда сайта.
    let passed = std::sync::atomic::AtomicBool::new(false);
    let io = |e: std::io::Error| {
        let fail = if passed.load(Ordering::Relaxed) { Fail::Site(stage::CLOSED) } else { Fail::Path(stage::SOCKS) };
        AttemptErr::new(fail, format!("SOCKS5: {e}"))
    };
    let hs = async {
        let methods: &[u8] = if u.user.is_some() { &[5, 2, 0, 2] } else { &[5, 1, 0] };
        tcp.write_all(methods).await.map_err(io)?;
        let mut sel = [0u8; 2];
        tcp.read_exact(&mut sel).await.map_err(io)?;
        match sel {
            [5, 0] => {}
            [5, 2] => {
                let (user, pass) = u.user.as_ref().ok_or_else(|| AttemptErr::refused("SOCKS5: прокси требует логин"))?;
                if user.len() > 255 || pass.len() > 255 {
                    return Err(AttemptErr::own("SOCKS5: слишком длинный логин или пароль"));
                }
                let mut auth = vec![1, user.len() as u8];
                auth.extend(user.as_bytes());
                auth.push(pass.len() as u8);
                auth.extend(pass.as_bytes());
                tcp.write_all(&auth).await.map_err(io)?;
                let mut st = [0u8; 2];
                tcp.read_exact(&mut st).await.map_err(io)?;
                if st[1] != 0 {
                    return Err(AttemptErr::refused("SOCKS5: прокси отклонил логин/пароль"));
                }
            }
            _ => return Err(AttemptErr::refused("SOCKS5: прокси не принял способ входа")),
        }
        passed.store(true, Ordering::Relaxed);
        let host = req.host.as_bytes();
        if host.len() > 255 {
            return Err(AttemptErr::own("SOCKS5: слишком длинное имя"));
        }
        let mut c = vec![5, 1, 0, 3, host.len() as u8];
        c.extend(host);
        c.extend(req.port.to_be_bytes());
        tcp.write_all(&c).await.map_err(io)?;
        let mut rep = [0u8; 4];
        tcp.read_exact(&mut rep).await.map_err(io)?;
        if rep[1] != 0 {
            return Err(AttemptErr::refused(format!("SOCKS5: прокси не открыл соединение (код {})", rep[1])));
        }
        let skip = match rep[3] {
            1 => 4 + 2,
            4 => 16 + 2,
            3 => {
                let mut l = [0u8; 1];
                tcp.read_exact(&mut l).await.map_err(io)?;
                l[0] as usize + 2
            }
            _ => return Err(AttemptErr::refused("SOCKS5: неизвестный ответ")),
        };
        let mut rest = vec![0u8; skip];
        tcp.read_exact(&mut rest).await.map_err(io)?;
        Ok::<(), AttemptErr>(())
    };
    timeout(budget.left(), hs).await.map_err(|_| {
        let fail = if passed.load(Ordering::Relaxed) { Fail::Site(stage::SILENT) } else { Fail::Path(stage::SOCKS) };
        AttemptErr::new(fail, "SOCKS5: прокси молчит")
    })??;

    let end = find_head_end(head).map(|e| e + 4).unwrap_or(head.len());
    if is_connect {
        let tail = &head[end..];
        if !tail.is_empty() {
            tcp.write_all(tail).await.map_err(io)?;
        }
        let reply = b"HTTP/1.1 200 Connection Established\r\n\r\n".to_vec();
        return Ok(UpstreamConn { stream: Box::new(tcp), reply: Some(reply) });
    }
    tcp.write_all(&origin_form(head)).await.map_err(|e| io(e).sent())?;
    Ok(UpstreamConn { stream: Box::new(tcp), reply: None })
}

/// «GET http://host/path HTTP/1.1» → «GET /path HTTP/1.1» без прокси-заголовков,
/// с Connection: close (дальше слепой pipe) - для отправки прямо серверу.
fn origin_form(head: &[u8]) -> Vec<u8> {
    let clean = rewrite_head(head, None, true, true);
    let Some(line_end) = clean.windows(2).position(|w| w == b"\r\n") else {
        return clean;
    };
    let line = String::from_utf8_lossy(&clean[..line_end]).to_string();
    let mut parts = line.splitn(3, ' ');
    let (Some(method), Some(target), Some(ver)) = (parts.next(), parts.next(), parts.next()) else {
        return clean;
    };
    let path = url::Url::parse(target)
        .map(|u| match u.query() {
            Some(q) => format!("{}?{q}", u.path()),
            None => u.path().to_string(),
        })
        .unwrap_or_else(|_| target.to_string());
    let mut out = format!("{method} {path} {ver}").into_bytes();
    out.extend_from_slice(&clean[line_end..]);
    out
}

/// Вторую попытку того же прокси не делать. Запасной путь: все пути уже
/// пробовали - лишнего таймаута не будет; обычный HTTP, который мог уйти,
/// вторым заходом не повторяем (с включённым запасным путём - и когда путь
/// не выбирался). Выключен - как в 1.19.
fn no_second_attempt(e: &AttemptErr, rules: &Rules, is_connect: bool) -> bool {
    let fallback = e.routed || (rules.vpn.on && vpn_route::supported());
    (e.routed && e.exhausted) || (fallback && e.sent && !is_connect)
}

/// Попытки к upstream'у №i с учётом статистики. `retry` - повторить один раз
/// тот же прокси (IP не меняется), прежде чем сдаться.
async fn try_upstream(
    state: &State,
    rules: &Rules,
    i: usize,
    pinned: bool,
    retry: bool,
    head: &[u8],
    is_connect: bool,
) -> Option<UpstreamConn> {
    let u = &state.upstreams[i];
    let attempts = if retry { UPSTREAM_ATTEMPTS } else { 1 };
    let mut last_err = String::new();
    for attempt in 0..attempts {
        match attempt_upstream(state, rules, i, head, is_connect).await {
            Ok(conn) => {
                match conn.reply.as_deref().map(status_code) {
                    // 2xx (или plain HTTP) - прокси жив и пустил нас.
                    None | Some(Some(200..=299)) => u.mark_ok(),
                    // 5xx - прокси ЖИВ, но не достучался до сайта (видеосервер
                    // YouTube, недоступный из страны прокси, и т.п.). Это беда
                    // сайта, не прокси: здоровье прокси не трогаем - иначе
                    // пара недоступных адресов красила весь дашборд в красный
                    // при работающем Claude. Повторяем один раз; ответ отдаём
                    // клиенту как есть - молча менять IP нельзя.
                    Some(Some(code @ 500..=599)) => {
                        if attempt + 1 < attempts {
                            last_err = format!("ответил {code}");
                            continue;
                        }
                        let host = parse_request(head).map(|r| r.host).unwrap_or_default();
                        state.log(&format!("прокси {}: {host} недоступен ({code})", u.masked));
                    }
                    // 429 - поставщик не пускает больше соединений разом. Прокси
                    // жив: здоровье не трогаем и не повторяем (повтор только
                    // добавит нагрузки), ответ отдаём клиенту как есть.
                    Some(Some(429)) => {
                        if u.mark_busy() {
                            state.log_err(&format!(
                                "прокси {} упёрся в лимит одновременных соединений у поставщика (429)",
                                u.masked
                            ));
                        }
                    }
                    // Прокси отказал сам (407 - логин/пароль и т.п.) - это его беда.
                    Some(code) => {
                        u.mark_fail();
                        let code = code.map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                        if code == "407" {
                            state.log_err(&format!(
                                "прокси {} отклонил логин/пароль (407) - проверьте данные прокси",
                                u.masked
                            ));
                        } else {
                            state.log_err(&format!("прокси {} ответил {code} на CONNECT", u.masked));
                        }
                    }
                }
                if attempt > 0 {
                    state.log(&format!("прокси {}: успех со второй попытки", u.masked));
                }
                return Some(conn);
            }
            Err(e) => {
                let stop = no_second_attempt(&e, rules, is_connect);
                last_err = e.msg;
                if stop {
                    break;
                }
            }
        }
    }
    u.mark_fail();
    state.log_err(&if pinned {
        format!(
            "назначенный прокси {} не отвечает ({last_err}) - жду восстановления, IP не меняю",
            u.masked
        )
    } else {
        format!("прокси {} не отвечает ({last_err}) - пробую следующий", u.masked)
    });
    None
}

/// Выбрать живой upstream и подключиться.
/// `pinned` (назначенный домену прокси) - СТРОГО: пробуем только его, на
/// другие НЕ уходим - выходной IP сервиса не должен прыгать. Зато ему (как и
/// единственному прокси в пуле) положен повтор: зависание одного TCP-коннекта
/// к прокси - частый сбой, и второй коннект обычно проходит.
/// Без назначения - passive failover: первый проход пропускает остывающих,
/// второй шанс даётся ТОЛЬКО пропущенным (повторять только что упавших -
/// удвоение таймаута для клиента без шанса на успех).
/// `rules` - снимок соединения: резервы и запасной путь из тех же правил,
/// что и закрепление.
async fn connect_upstream(
    state: &State,
    rules: &Rules,
    pinned: Option<usize>,
    head: &[u8],
    is_connect: bool,
) -> Option<(UpstreamConn, usize)> {
    let n = state.upstreams.len();
    let fallbacks = &rules.fallbacks;
    let (order, is_pin): (Vec<usize>, bool) = match pinned {
        // Закреплённый с резервами - цепочка: сам, затем резервы по порядку.
        Some(p) if p < n && !fallbacks.backups(p).is_empty() => {
            let chain: Vec<usize> = std::iter::once(p).chain(fallbacks.backups(p).iter().copied()).collect();
            return connect_chain(state, rules, &chain, head, is_connect).await;
        }
        Some(p) if p < n => (vec![p], true),
        Some(_) => return None, // битый индекс - сюда не должен дойти (Pin::Broken отсекается раньше)
        None => {
            // «Авто»: сначала стабильные (меньше отказов подряд), среди них -
            // быстрые (сглаженное время подключения; ещё не мерянные - после).
            let mut idx: Vec<usize> = (0..n).collect();
            // Запасной путь: прокси, к которому мост сейчас идёт через VPN, -
            // после тех, что отвечают напрямую (его скорость - прошлая, прямого
            // пути). Меньше хождения через VPN.
            let via_vpn = rules.vpn.on && vpn_route::supported();
            idx.sort_by_key(|&i| {
                let u = &state.upstreams[i];
                let ms = u.ewma_ms.load(Ordering::Relaxed);
                let ms = match ms {
                    0 => u64::MAX / 2,
                    _ if via_vpn && u.route.on_tunnel() => u64::MAX / 4,
                    ms => ms,
                };
                // Резервы - после всех обычных прокси: они для своих «хозяев».
                (fallbacks.is_backup(i), u.streak.load(Ordering::Relaxed).min(UNHEALTHY_STREAK), ms, i)
            });
            (idx, false)
        }
    };
    let retry = is_pin || n == 1;
    if is_pin {
        // Остывание для закреплённого бессмысленно: альтернативы нет.
        return try_upstream(state, rules, order[0], true, retry, head, is_connect)
            .await
            .map(|c| (c, order[0]));
    }
    let mut skipped: Vec<usize> = Vec::new();
    for &i in &order {
        if state.upstreams[i].cooling() {
            skipped.push(i);
            continue;
        }
        if let Some(c) = try_upstream(state, rules, i, false, retry, head, is_connect).await {
            return Some((c, i));
        }
    }
    for &i in &skipped {
        if let Some(c) = try_upstream(state, rules, i, false, retry, head, is_connect).await {
            return Some((c, i));
        }
    }
    None
}

/// Закреплённый прокси с резервами: сам (`chain[0]`), затем резервы по порядку.
/// Остывающих (недавно упавших) пропускаем - соединение сразу идёт через
/// живой резерв, без таймаута на мёртвом; фоновая проверка вернёт трафик,
/// когда прокси оживёт. Остыли все - пробуем всех по порядку. Повтор (тот
/// же IP) - только у самого прокси: случайное зависание одного коннекта не
/// должно уводить сервис на другой IP.
async fn connect_chain(
    state: &State,
    rules: &Rules,
    chain: &[usize],
    head: &[u8],
    is_connect: bool,
) -> Option<(UpstreamConn, usize)> {
    let p = chain[0];
    let mut skipped: Vec<usize> = Vec::new();
    for &i in chain {
        if state.upstreams[i].cooling() {
            skipped.push(i);
            continue;
        }
        if let Some(c) = try_upstream(state, rules, i, false, i == p, head, is_connect).await {
            return Some((c, i));
        }
    }
    for &i in &skipped {
        if let Some(c) = try_upstream(state, rules, i, false, false, head, is_connect).await {
            return Some((c, i));
        }
    }
    None
}

// ─── счётчик байт ────────────────────────────────────────────────

/// Байты, прошедшие через туннели одного входа (в обе стороны), считаются в
/// `State::bytes`. Растут по ходу передачи, а не в конце соединения: по ним
/// программа видит долгий ответ в уже открытом соединении (/healthz, поле
/// "bytes"). Счётчик у каждого входа свой: вход Telegram с его пингами не
/// должен мешать судить о трафике Claude.

/// Обёртка клиентского сокета: считает всё прочитанное и записанное.
struct Counted<'a, S>(S, &'a AtomicU64);

impl<S: AsyncRead + Unpin> AsyncRead for Counted<'_, S> {
    fn poll_read(mut self: IoPin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let r = IoPin::new(&mut self.0).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &r {
            self.1.fetch_add((buf.filled().len() - before) as u64, Ordering::Relaxed);
        }
        r
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<'_, S> {
    fn poll_write(mut self: IoPin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
        let r = IoPin::new(&mut self.0).poll_write(cx, data);
        if let Poll::Ready(Ok(n)) = &r {
            self.1.fetch_add(*n as u64, Ordering::Relaxed);
        }
        r
    }
    fn poll_flush(mut self: IoPin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        IoPin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: IoPin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        IoPin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// Слепой туннель клиент <-> сервер с подсчётом байт.
async fn tunnel<A, B>(client: &mut A, server: &mut B, bytes: &AtomicU64)
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin + ?Sized,
{
    let mut counted = Counted(client, bytes);
    let _ = tokio::io::copy_bidirectional_with_sizes(&mut counted, server, 32 * 1024, 32 * 1024).await;
}

// ─── /healthz ────────────────────────────────────────────────────

fn healthz_json(state: &State) -> String {
    // serde_json вместо ручной сборки: в last_errors живой текст (имена хостов,
    // ошибки ОС) - экранирование должно быть железным.
    let rules = state.rules.get();
    let supported = vpn_route::supported();
    // Туннель - по последней проверке, без новой (healthz не трогает сеть).
    let tunnel = if supported { bypass::tunnel() } else { None };
    // Путь каждого прокси - решение моста (оно живёт и без туннеля, пока
    // VPN ненадолго пропал); исключения Happ - только пока через VPN можно идти.
    let enabled = supported && rules.vpn.on;
    let usable = supported && vpn_usable(&rules, tunnel.as_ref());
    let ups: Vec<serde_json::Value> = state
        .upstreams
        .iter()
        .enumerate()
        .map(|(i, u)| {
            let route = if supported {
                u.route.json(enabled, usable && rules.vpn.excludes(&u.host))
            } else {
                serde_json::Value::Null
            };
            serde_json::json!({
                "url": u.masked,
                "healthy": u.healthy(),
                "cooling": u.cooling(),
                "ok": u.ok.load(Ordering::Relaxed),
                "fail": u.fail.load(Ordering::Relaxed),
                "fail_streak": u.streak.load(Ordering::Relaxed),
                // Отказов 429 с запуска (мост ≥1.20.1): лимит соединений поставщика.
                "busy": u.busy.load(Ordering::Relaxed),
                "latency_ms": u.ewma_ms.load(Ordering::Relaxed),
                "backups": rules.fallbacks.backups(i),
                // Запасной путь: путь к прокси сейчас и итоги путей - коды, без
                // адресов и текста ошибок.
                "route": route,
            })
        })
        .collect();
    let errors: Vec<serde_json::Value> = state
        .last_errors
        .lock()
        .map(|g| {
            g.iter()
                .map(|(t, msg)| serde_json::json!({ "t": t, "msg": msg }))
                .collect()
        })
        .unwrap_or_default();
    serde_json::json!({
        "status": if state.routing_policy == RoutingPolicy::UpstreamOnly && !state.strict_ready_in(&rules) { "error" } else { "ok" },
        "service": "clod-bridge",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_sec": state.started.elapsed().as_secs(),
        "listen": state.listen,
        "port": state.listen.parse::<SocketAddr>().ok().map(|addr| addr.port()),
        "mode": if state.routing_policy == RoutingPolicy::UpstreamOnly { "all" } else { state.mode_in(&rules).as_str() },
        "routing_policy": state.routing_policy.as_str(),
        "direct_allowed": state.routing_policy.uses_rules(),
        "sites": state.sites.get().len(),
        "strict_ready": state.strict_ready_in(&rules),
        "strict_upstream_index": if state.routing_policy == RoutingPolicy::UpstreamOnly {
            match strict_upstream(state, &rules) { Pin::Pinned(i) => Some(i), _ => None }
        } else { None },
        // Мост перечитывает rules-файл на лету (≥1.19): отпечаток применённого
        // текста. Нет поля - старый мост, новые правила только перезапуском.
        "rules_digest": rules.digest,
        "strict_failover_allowed": false,
        "active": state.active.load(Ordering::Relaxed),
        "total": state.total.load(Ordering::Relaxed),
        "bytes": state.bytes.load(Ordering::Relaxed),
        "via_upstream": state.via_upstream.load(Ordering::Relaxed),
        "via_direct": state.via_direct.load(Ordering::Relaxed),
        "errors": state.errors.load(Ordering::Relaxed),
        "upstreams": ups,
        "vpn_bypass": bypass::status_json(),
        // Есть поле - мост умеет запасной путь (≥1.20); null - не на этой системе.
        "vpn_route": vpn_route_json(state, &rules, tunnel.as_ref(), supported),
        "last_errors": errors,
    })
    .to_string()
}

/// PAC-файл для системной автонастройки прокси («Сайты во всех браузерах»):
/// через вход сайтов - ровно то, что он сам отправил бы в прокси (AI-домены,
/// закреплённые сервисы, сайты пользователя), остальное браузер ведёт
/// напрямую, мимо моста. Без «; DIRECT» в конце: упавший мост не должен
/// пускать Claude и сайты из списка с настоящего IP.
/// `all` - на время «Подсмотреть»: весь трафик через вход, иначе мост не
/// увидел бы адресов, которых ещё нет в списке (решает он же: чужое - напрямую).
#[cfg(test)]
fn pac_js(state: &State, all: bool) -> String {
    pac_js_with(state, all, "DIRECT")
}

/// Запасной путь PAC для сайтов не из списка: прокси, который стоял в
/// системе до нас (например, локальный прокси Zapret). Параметр `fb` -
/// `http:h:p,socks:h:p`; всё непонятное отбрасывается, пусто - DIRECT.
fn pac_fallback(query: &str) -> String {
    let Some(fb) = query.split('&').find_map(|kv| kv.strip_prefix("fb=")) else {
        return "DIRECT".into();
    };
    let ok_host =
        |h: &str| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    let mut out: Vec<String> = Vec::new();
    for item in fb.split(',').take(6) {
        let Some((kind, hp)) = item.split_once(':') else { continue };
        let Some((host, port)) = hp.rsplit_once(':') else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        if port == 0 || !ok_host(host) {
            continue;
        }
        match kind {
            "http" => out.push(format!("PROXY {host}:{port}")),
            "socks" => {
                out.push(format!("SOCKS5 {host}:{port}"));
                out.push(format!("SOCKS {host}:{port}"));
            }
            _ => {}
        }
    }
    if out.is_empty() {
        "DIRECT".into()
    } else {
        out.join("; ")
    }
}

/// Сети сервисов для PAC: IPv4 - парой «адрес, маска» для isInNet, IPv6 -
/// строкой «адрес/длина» (так их принимает isInNetEx; расширение сможет брать
/// их отсюда).
fn pac_nets() -> (Vec<(String, String)>, Vec<String>) {
    let mut v4 = Vec::new();
    let mut v6 = Vec::new();
    for (net, len) in SERVICE_NETS {
        match net.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(ip)) => {
                let mask = std::net::Ipv4Addr::from(u32::MAX.checked_shl(32 - *len as u32).unwrap_or(0));
                v4.push((ip.to_string(), mask.to_string()));
            }
            Ok(std::net::IpAddr::V6(ip)) => v6.push(format!("{ip}/{len}")),
            Err(_) => {}
        }
    }
    (v4, v6)
}

/// Начало FindProxyForURL: имя приводится к виду, в котором его сравнивает
/// мост (normalize_host). «Claude.AI.» с точкой в конце - тот же сайт, и без
/// этого он не совпал бы со списком и ушёл напрямую. IPv6 - без скобок.
const PAC_HOST_NORMALIZE: &str = "host = host.toLowerCase().replace(/^\\[|\\]$/g, \"\").replace(/\\.+$/, \"\");";

/// Свой компьютер и имена без точки - всегда напрямую. 127.* - только адрес
/// целиком: имя вида «127.example.com» - обычный сайт, его решает список.
/// Адрес IPv6 - не «имя без точки» ни в каком движке: в Chrome и Firefox
/// isPlainHostName для адресов и так даёт false, а движки попроще смотрят только
/// на точки и отпустили бы IPv6 напрямую. Поэтому «::1» - отдельной проверкой.
const PAC_LOCAL: &str = "if ((isPlainHostName(host) && host.indexOf(\":\") < 0) || host === \"localhost\" || \
     host === \"::1\" || /^127\\.\\d+\\.\\d+\\.\\d+$/.test(host)) return \"DIRECT\";";

/// Адрес IPv6 в сети вида «2607:6bc0::/48». Своя проверка, а не isInNetEx:
/// эту функцию знают не все движки PAC. Не адрес - false.
const PAC_IN6: &str = "function h6(a) {\n  var p = a.split(\"::\");\n  if (p.length > 2) return null;\n  \
     var g = p[0] ? p[0].split(\":\") : [], t = p.length > 1 && p[1] ? p[1].split(\":\") : [];\n  \
     for (var z = 8 - g.length - t.length; p.length > 1 && z > 0; z--) g.push(\"0\");\n  g = g.concat(t);\n  \
     if (g.length !== 8) return null;\n  for (var i = 0; i < 8; i++) {\n    \
     if (!/^[0-9a-f]{1,4}$/.test(g[i])) return null;\n    g[i] = parseInt(g[i], 16);\n  }\n  return g;\n}\n\
     function in6(a, c) {\n  var s = c.split(\"/\"), x = h6(a), y = h6(s[0]), b = +s[1];\n  \
     if (!x || !y || !(b >= 0 && b <= 128)) return false;\n  for (var i = 0; b > 0; i++, b -= 16) {\n    \
     var k = b >= 16 ? 0 : 16 - b;\n    if ((x[i] >> k) !== (y[i] >> k)) return false;\n  }\n  return true;\n}\n";

/// `fallback` - куда вести сайты не из списка (pac_fallback).
fn pac_js_with(state: &State, all: bool, fallback: &str) -> String {
    let proxy = format!("PROXY {}", state.listen);
    let (norm, local) = (PAC_HOST_NORMALIZE, PAC_LOCAL);
    if all {
        return format!("function FindProxyForURL(url, host) {{\n  {norm}\n  {local}\n  return \"{proxy}\";\n}}\n");
    }
    let rules = state.rules.get();
    let mut domains: Vec<String> = rules
        .proxy_domains
        .iter()
        .cloned()
        .chain(rules.assignments.iter().map(|(d, _)| d.clone()))
        .chain(state.sites.get().iter().map(|(d, _)| d.clone()))
        // Заблокированное (реклама Google, телеметрия) тоже ведём в мост: иначе
        // браузер пошёл бы к ним напрямую, мимо блокировки.
        .chain(rules.blocked.iter().cloned())
        .filter(|d| !d.is_empty())
        .collect();
    domains.sort();
    domains.dedup();
    // Сети сервисов (Telegram и Anthropic ходят и по IP) - только для адресов
    // без имени: isInNet с именем хоста резолвил бы DNS на каждом запросе.
    // IPv6-сети - своей функцией in6. IPv6 вне этих сетей, кроме «::1», идёт
    // туда же, куда сайты не из списка (так было и раньше в Chrome и Firefox).
    let (nets, nets6) = pac_nets();
    format!(
        "var D = {d};\nvar N = {n};\nvar N6 = {n6};\n{PAC_IN6}function FindProxyForURL(url, host) {{\n  {norm}\n  \
         if (host.indexOf(\":\") >= 0) {{\n    for (var k = 0; k < N6.length; k++) {{\n      \
         if (in6(host, N6[k])) return \"{proxy}\";\n    }}\n  }}\n  {local}\n  \
         for (var i = 0; i < D.length; i++) {{\n    if (host === D[i] || dnsDomainIs(host, \".\" + D[i])) return \"{proxy}\";\n  }}\n  \
         if (/^\\d+\\.\\d+\\.\\d+\\.\\d+$/.test(host)) {{\n    for (var j = 0; j < N.length; j++) {{\n      \
         if (isInNet(host, N[j][0], N[j][1])) return \"{proxy}\";\n    }}\n  }}\n  return \"{fallback}\";\n}}\n",
        d = serde_json::to_string(&domains).unwrap_or_else(|_| "[]".into()),
        n = serde_json::to_string(&nets).unwrap_or_else(|_| "[]".into()),
        n6 = serde_json::to_string(&nets6).unwrap_or_else(|_| "[]".into()),
    )
}

/// Запрос к самому мосту пришёл по адресу этого компьютера, а не по чужому
/// имени. Защита от перепривязки DNS: имя страницы evil.example вдруг
/// указывает на 127.0.0.1, и её скрипт шлёт «GET /hosts» с
/// «Host: evil.example:8887» - без проверки он прочёл бы адреса сайтов,
/// список из PAC и ошибки моста. Подделать Host браузер странице не даёт,
/// поэтому сверяем только имя: порт может отличаться при пробросе порта.
/// Без Host пишут не браузеры (HTTP/1.0, свои проверки) - таких пускаем.
/// CONNECT и запросы с полным адресом сюда не попадают: там Host - сайт.
fn local_host_allowed(head: &[u8]) -> bool {
    let end = find_head_end(head).unwrap_or(head.len());
    String::from_utf8_lossy(&head[..end])
        .split('\n')
        .skip(1)
        .filter_map(|line| line.trim_end_matches('\r').split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("host"))
        .all(|(_, value)| is_loopback_authority(value.trim()))
}

/// Заголовок, которым программа помечает свои запросы к мосту, меняющие
/// состояние (сброс записи «Подсмотреть»). Простой <img> или форма с чужой
/// страницы его не пошлют, а fetch с ним требует предварительного запроса,
/// который мост не одобряет. Проверка Host от этого не спасает: браузер сам
/// шлёт «Host: 127.0.0.1:8887».
const APP_HEADER: &str = "x-clod-helper";

fn from_app(head: &[u8]) -> bool {
    let end = find_head_end(head).unwrap_or(head.len());
    String::from_utf8_lossy(&head[..end])
        .split('\n')
        .skip(1)
        .filter_map(|line| line.trim_end_matches('\r').split_once(':'))
        .any(|(name, value)| name.trim().eq_ignore_ascii_case(APP_HEADER) && value.trim() == "1")
}

/// «127.0.0.1:8887», «localhost», «[::1]:8887» - адрес этого компьютера.
fn is_loopback_authority(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    let digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    let host = if let Some(rest) = value.strip_prefix('[') {
        match rest.split_once(']') {
            Some((h, tail)) if tail.is_empty() || tail.strip_prefix(':').is_some_and(digits) => h,
            _ => return false,
        }
    } else {
        match value.rsplit_once(':') {
            Some((h, port)) if digits(port) => h,
            Some(_) => return false,
            None => value.as_str(),
        }
    };
    let host = host.trim_end_matches('.');
    host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// `app` - запрос пришёл от программы (заголовок `APP_HEADER`): только тогда
/// он может менять состояние моста.
async fn serve_local(client: &mut TcpStream, path: &str, state: &State, app: bool) {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    if path == "/proxy.pac" && state.routing_policy == RoutingPolicy::Sites {
        let all = query.split('&').any(|kv| kv == "all=1");
        let body = pac_js_with(state, all, &pac_fallback(query));
        // no-store: таблица сайтов меняется на лету, а WinINET и браузеры
        // охотно кэшируют PAC (свежесть дополнительно форсирует ?v= в адресе).
        // nosniff: чужая страница не подключит PAC как <script> и не прочтёт
        // список сайтов из его переменных. Сам PAC браузеры и Windows читают
        // как прежде - этот заголовок их не касается.
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nCache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        );
        let _ = client.write_all(resp.as_bytes()).await;
        return;
    }
    let (code, body) = if path == "/hosts" && state.seen.is_some() {
        // «Подсмотреть» начинает запись с чистого листа: тогда first_ms -
        // когда хост появился ПОСЛЕ старта записи, и по нему видно, какие
        // адреса пришли вместе со страницей сайта, а какие - фон. Сброс -
        // только по просьбе программы: чужая страница не сотрёт запись.
        if app && query.split('&').any(|kv| kv == "reset=1") {
            if let Some(Ok(mut map)) = state.seen.as_ref().map(|m| m.lock()) {
                map.clear();
            }
        }
        let since = query
            .split('&')
            .find_map(|kv| kv.strip_prefix("since="))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        ("200 OK", hosts_json(state, since))
    } else if path == "/healthz" || path == "/stats" {
        let code = if state.routing_policy == RoutingPolicy::UpstreamOnly && !state.strict_ready() {
            "503 Service Unavailable"
        } else {
            "200 OK"
        };
        (code, healthz_json(state))
    } else {
        ("404 Not Found", "{\"error\":\"not found\"}".to_string())
    };
    let resp = format!(
        "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    );
    let _ = client.write_all(resp.as_bytes()).await;
}

// ─── Обработка соединения ────────────────────────────────────────

struct Parsed {
    is_connect: bool,
    /// origin-form запрос к самому мосту (например GET /healthz).
    local_path: Option<String>,
    host: String,
    port: u16,
}

fn parse_request(head: &[u8]) -> Result<Parsed, String> {
    let first_line_end = head
        .windows(2)
        .position(|w| w == b"\r\n")
        .ok_or("no request line")?;
    let line = String::from_utf8_lossy(&head[..first_line_end]);
    let mut parts = line.split_whitespace();
    let method = parts.next().ok_or("empty request line")?.to_string();
    let target = parts.next().ok_or("no target in request line")?.to_string();

    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port_s) = target.rsplit_once(':').ok_or("CONNECT without port")?;
        let port: u16 = port_s.parse().map_err(|_| "bad CONNECT port")?;
        // IPv6-литерал приходит в скобках ("[::1]:443") - для connect() их надо снять.
        let host = host.trim_start_matches('[').trim_end_matches(']');
        return Ok(Parsed {
            is_connect: true,
            local_path: None,
            host: host.to_string(),
            port,
        });
    }
    if target.starts_with('/') {
        // origin-form → запрос к самому мосту (healthz).
        return Ok(Parsed {
            is_connect: false,
            local_path: Some(target),
            host: String::new(),
            port: 0,
        });
    }
    // absolute-form: GET http://host:port/path
    let u = url::Url::parse(&target).map_err(|e| format!("bad absolute-URI: {e}"))?;
    // host_str() для IPv6 отдаёт хост СО скобками - для connect() их надо снять.
    let host = u
        .host_str()
        .ok_or("absolute-URI without host")?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = u.port_or_known_default().unwrap_or(80);
    Ok(Parsed {
        is_connect: false,
        local_path: None,
        host,
        port,
    })
}

/// RAII-декремент active-счётчика.
struct ActiveGuard<'a>(&'a State);
impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn handle(mut client: TcpStream, state: Arc<State>, sem: Arc<Semaphore>) {
    let head = match read_head(&mut client).await {
        Ok(h) => h,
        Err(e) => {
            state.log(&format!("bad head: {e}"));
            return;
        }
    };
    let mut req = match parse_request(&head) {
        Ok(r) => r,
        Err(e) => {
            state.log(&format!("bad request: {e}"));
            let _ = client
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                .await;
            return;
        }
    };

    // Запрос к самому мосту (healthz/stats) - метрики НЕ трогаем: поллинг
    // дашборда раз в 5с иначе рисует тысячи фантомных «соединений» за ночь.
    if let Some(path) = req.local_path {
        if !local_host_allowed(&head) {
            // Не log_err: такие запросы шлёт чужая страница, и ими нельзя
            // засорять «последние ошибки» в программе.
            state.log("запрос к мосту с чужим Host - отказ");
            let _ = client
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            return;
        }
        serve_local(&mut client, &path, &state, from_app(&head)).await;
        return;
    }

    // Лимит - только на проксируемые соединения: /healthz отвечает даже при
    // забитом пуле, и дашборд видит «мост жив, но перегружен», а не «мёртв».
    let _permit = match sem.try_acquire_owned() {
        Ok(p) => p,
        Err(_) => {
            state.log_err(&format!("лимит {MAX_CONNECTIONS} соединений - отбиваю запрос, сервер жив"));
            let _ = client
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            return;
        }
    };
    req.host = normalize_host(&req.host);
    // Один снимок правил на всё соединение: блокировка, закрепление и
    // резервы - из одних правил, даже если файл перечитают посреди решения.
    let rules = state.rules.get();

    // Заблокированное (телеметрия) не уходит никуда - ни через прокси, ни напрямую.
    if rules.blocks(&req.host) {
        let _ = client
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return;
    }

    state.total.fetch_add(1, Ordering::Relaxed);
    state.active.fetch_add(1, Ordering::Relaxed);
    let _guard = ActiveGuard(&state);

    if state.routing_policy == RoutingPolicy::UpstreamOnly && !state.strict_ready_in(&rules) {
        state.errors.fetch_add(1, Ordering::Relaxed);
        state.log_err("строгий вход: назначенный прокси вне пула");
        let _ = client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await;
        return;
    }

    // Назначение сильнее режима: закреплённый домен идёт через свой upstream,
    // даже если smart-режим отправил бы его напрямую (или домен попал в
    // direct_domains) - иначе он утёк бы с реальным IP пользователя.
    // Сайты пользователя - следом за назначениями (см. route_plan).
    // Исключённая программа (антидетект-браузер и т.п.): Clod Helper её не
    // трогает - напрямую, без прокси, закреплений и записи в «Подсмотреть».
    let (pin, route, site) = if client_bypassed(&state, &client).await {
        (Pin::None, Route::Direct, None)
    } else {
        let plan = route_plan(&state, &rules, &req.host);
        if plan.0 != Pin::Broken {
            note_host(&state, &req.host, plan.1 == Route::Upstream, plan.2.clone());
        }
        plan
    };
    let _ = &site;
    let route = match pin {
        Pin::Pinned(_) => Route::Upstream,
        Pin::Broken => {
            state.errors.fetch_add(1, Ordering::Relaxed);
            state.log_err(&format!(
                "назначение для {} указывает на прокси вне пула - отказываю (IP менять нельзя)",
                req.host
            ));
            let _ = client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await;
            return;
        }
        Pin::None => route,
    };

    // Устанавливаем исходящее соединение. Для Upstream запоминаем auth ИМЕННО
    // того прокси, к которому реально подключились (failover мог выбрать не первый).
    // via_* считаем только по факту успешного коннекта - неудачи идут в errors.
    let (mut server, upstream_reply): (BoxStream, Option<Vec<u8>>) = match route {
        Route::Direct => {
            match timeout(
                CONNECT_TIMEOUT,
                TcpStream::connect((req.host.as_str(), req.port)),
            )
            .await
            {
                Ok(Ok(s)) => {
                    state.via_direct.fetch_add(1, Ordering::Relaxed);
                    enable_keepalive(&s);
                    (Box::new(s) as BoxStream, None)
                }
                _ => {
                    state.errors.fetch_add(1, Ordering::Relaxed);
                    state.log_err(&format!(
                        "прямое соединение с {}:{} не удалось",
                        req.host, req.port
                    ));
                    let _ = client
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                        .await;
                    return;
                }
            }
        }
        Route::Upstream => {
            let pinned = match pin {
                Pin::Pinned(i) => Some(i),
                _ => None,
            };
            match connect_upstream(&state, &rules, pinned, &head, req.is_connect).await {
                Some((c, _)) => {
                    state.via_upstream.fetch_add(1, Ordering::Relaxed);
                    (c.stream, c.reply)
                }
                None => {
                    state.errors.fetch_add(1, Ordering::Relaxed);
                    // Закреплённый отказ уже залогирован в try_upstream.
                    if pinned.is_none() && state.upstreams.len() > 1 {
                        state.log_err("все upstream-прокси недоступны");
                    }
                    let _ = client
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                        .await;
                    return;
                }
            }
        }
    };

    enable_keepalive(&client);

    match route {
        Route::Direct => {
            if req.is_connect {
                // Туннель установлен нами - отвечаем клиенту сами.
                if client
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await
                    .is_err()
                {
                    return;
                }
                // Клиент мог оптимистично прислать TLS ClientHello одним write
                // с CONNECT - хвост за \r\n\r\n обязан уйти серверу, иначе
                // TLS-handshake зависнет до таймаута.
                if let Some(end) = find_head_end(&head) {
                    let tail = &head[end + 4..];
                    if !tail.is_empty() && server.write_all(tail).await.is_err() {
                        return;
                    }
                }
            } else {
                // Обычный HTTP напрямую: чистим proxy-заголовки, форвардим.
                let clean = rewrite_head(&head, None, true, true);
                if server.write_all(&clean).await.is_err() {
                    return;
                }
            }
        }
        Route::Upstream => {
            // Первый запрос с auth уже ушёл upstream'у (connect_upstream).
            // Ответ на CONNECT прочитан там же - отдаём клиенту как есть,
            // вместе с данными, пришедшими следом.
            if let Some(reply) = upstream_reply {
                if client.write_all(&reply).await.is_err() {
                    return;
                }
            }
        }
    }

    tunnel(&mut client, &mut server, &state.bytes).await;
}

// ─── SOCKS5 (Telegram) ───────────────────────────────────────────

/// Код ответа SOCKS5 (RFC 1928 §6).
const SOCKS_OK: u8 = 0x00;
const SOCKS_GENERAL_FAILURE: u8 = 0x01;
const SOCKS_HOST_UNREACHABLE: u8 = 0x04;
const SOCKS_CONNECTION_REFUSED: u8 = 0x05;
const SOCKS_COMMAND_NOT_SUPPORTED: u8 = 0x07;
const SOCKS_ADDRESS_NOT_SUPPORTED: u8 = 0x08;

async fn socks_reply(client: &mut TcpStream, code: u8) -> std::io::Result<()> {
    // BND.ADDR/PORT клиентам не нужны (Telegram их не читает) - нули.
    client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

/// Рукопожатие SOCKS5 без аутентификации (вход только на loopback) и запрос
/// CONNECT → (хост, порт). UDP ASSOCIATE/BIND не поддерживаются: звонки
/// Telegram через прокси не пойдут (это же ограничение у HTTP-прокси).
async fn socks_handshake(client: &mut TcpStream) -> Result<(String, u16), String> {
    let mut hdr = [0u8; 2];
    client.read_exact(&mut hdr).await.map_err(|e| format!("greeting: {e}"))?;
    if hdr[0] != 5 {
        return Err(format!("не SOCKS5 (версия {})", hdr[0]));
    }
    let mut methods = vec![0u8; hdr[1] as usize];
    client.read_exact(&mut methods).await.map_err(|e| format!("methods: {e}"))?;
    if !methods.contains(&0) {
        let _ = client.write_all(&[5, 0xFF]).await;
        return Err("клиент требует аутентификацию - вход без пароля".into());
    }
    client.write_all(&[5, 0]).await.map_err(|e| format!("greeting reply: {e}"))?;

    let mut req = [0u8; 4];
    client.read_exact(&mut req).await.map_err(|e| format!("request: {e}"))?;
    if req[0] != 5 {
        return Err("битый запрос SOCKS5".into());
    }
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            client.read_exact(&mut a).await.map_err(|e| e.to_string())?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len).await.map_err(|e| e.to_string())?;
            let mut name = vec![0u8; len[0] as usize];
            client.read_exact(&mut name).await.map_err(|e| e.to_string())?;
            String::from_utf8(name).map_err(|_| "домен не UTF-8".to_string())?
        }
        4 => {
            let mut a = [0u8; 16];
            client.read_exact(&mut a).await.map_err(|e| e.to_string())?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        other => {
            let _ = socks_reply(client, SOCKS_ADDRESS_NOT_SUPPORTED).await;
            return Err(format!("тип адреса {other} не поддерживается"));
        }
    };
    let mut port = [0u8; 2];
    client.read_exact(&mut port).await.map_err(|e| e.to_string())?;
    if req[1] != 1 {
        let _ = socks_reply(client, SOCKS_COMMAND_NOT_SUPPORTED).await;
        return Err(format!("команда SOCKS {} не поддерживается (только CONNECT)", req[1]));
    }
    Ok((host, u16::from_be_bytes(port)))
}

async fn handle_socks(mut client: TcpStream, state: Arc<State>, sem: Arc<Semaphore>) {
    let (host, port) = match timeout(HEAD_TIMEOUT, socks_handshake(&mut client)).await {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => {
            state.log(&format!("socks: {e}"));
            return;
        }
        Err(_) => return,
    };
    let Ok(_permit) = sem.try_acquire_owned() else {
        state.log_err(&format!("лимит {MAX_CONNECTIONS} соединений SOCKS - отбиваю запрос"));
        let _ = socks_reply(&mut client, SOCKS_GENERAL_FAILURE).await;
        return;
    };
    state.total.fetch_add(1, Ordering::Relaxed);
    state.active.fetch_add(1, Ordering::Relaxed);
    let _guard = ActiveGuard(&state);

    let host = normalize_host(&host);
    // Один снимок правил на всё соединение (как в handle).
    let rules = state.rules.get();
    if rules.blocks(&host) {
        let _ = socks_reply(&mut client, SOCKS_CONNECTION_REFUSED).await;
        return;
    }
    let Pin::Pinned(i) = request_upstream(&state, &rules, &host) else {
        state.errors.fetch_add(1, Ordering::Relaxed);
        state.log_err("SOCKS: назначенный Telegram прокси вне пула - отказываю (IP менять нельзя)");
        let _ = socks_reply(&mut client, SOCKS_GENERAL_FAILURE).await;
        return;
    };
    let authority = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let head = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
    let Some((conn, _)) = connect_upstream(&state, &rules, Some(i), head.as_bytes(), true).await else {
        state.errors.fetch_add(1, Ordering::Relaxed);
        let _ = socks_reply(&mut client, SOCKS_HOST_UNREACHABLE).await;
        return;
    };
    let reply = conn.reply.unwrap_or_default();
    if !matches!(status_code(&reply), Some(200..=299)) {
        state.errors.fetch_add(1, Ordering::Relaxed);
        let _ = socks_reply(&mut client, SOCKS_CONNECTION_REFUSED).await;
        return;
    }
    state.via_upstream.fetch_add(1, Ordering::Relaxed);
    let mut server = conn.stream;
    if socks_reply(&mut client, SOCKS_OK).await.is_err() {
        return;
    }
    // Байты, пришедшие от сервера вместе с «200» от прокси, - клиенту.
    if let Some(end) = find_head_end(&reply) {
        let tail = &reply[end + 4..];
        if !tail.is_empty() && client.write_all(tail).await.is_err() {
            return;
        }
    }
    enable_keepalive(&client);
    tunnel(&mut client, &mut server, &state.bytes).await;
}

async fn serve_socks_listener(listener: TcpListener, state: Arc<State>, sem: Arc<Semaphore>) {
    loop {
        match listener.accept().await {
            Ok((client, _)) => {
                tokio::spawn(handle_socks(client, state.clone(), sem.clone()));
            }
            Err(e) => {
                state.log_err(&format!("socks accept: {e} - продолжаю слушать"));
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

// ─── main ────────────────────────────────────────────────────────

struct Args {
    upstreams: Vec<String>,
    listen: String,
    strict_listen: String,
    /// SOCKS5-вход для Telegram; None - выключен (`--socks-listen off`).
    socks_listen: Option<String>,
    /// Закреплённые входы: (адрес, индекс upstream'а).
    pin_listen: Vec<(String, usize)>,
    /// Файл сайтов пользователя (перечитывается на лету).
    sites: Option<String>,
    /// Вход сайтов для браузера; None - выключен.
    sites_listen: Option<String>,
    quiet: bool,
    rules: Option<String>,
    /// Собственный файл журнала с ротацией (см. mod logfile).
    log: Option<String>,
    /// Режим супервизора: перезапускать себя-воркера при падении.
    supervise: bool,
}

fn parse_args() -> Result<Args, String> {
    parse_args_from(std::env::args().skip(1).collect())
}

fn parse_args_from(argv: Vec<String>) -> Result<Args, String> {
    let mut a = Args {
        upstreams: Vec::new(),
        listen: "127.0.0.1:8888".into(),
        strict_listen: "127.0.0.1:8890".into(),
        socks_listen: Some("127.0.0.1:8891".into()),
        pin_listen: Vec::new(),
        sites: None,
        sites_listen: None,
        quiet: false,
        rules: None,
        log: None,
        supervise: false,
    };
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--upstream" => {
                i += 1;
                a.upstreams
                    .push(argv.get(i).ok_or("--upstream requires URL")?.clone());
            }
            "--upstream-file" => {
                // Файл (0600) вместо argv: аргументы процесса видит любой
                // пользователь машины через ps, а с ними - пароль прокси.
                i += 1;
                let path = argv.get(i).ok_or("--upstream-file requires FILE")?;
                a.upstreams.extend(read_upstream_file(path)?);
            }
            "--listen" => {
                i += 1;
                a.listen = argv.get(i).ok_or("--listen requires HOST:PORT")?.clone();
            }
            "--pin-listen" => {
                // 127.0.0.1:8892=1 - вход, где всё идёт только через upstream №1.
                i += 1;
                let v = argv.get(i).ok_or("--pin-listen requires IP:PORT=INDEX")?;
                let (addr, idx) = v.rsplit_once('=').ok_or("--pin-listen requires IP:PORT=INDEX")?;
                let idx: usize = idx.parse().map_err(|_| "--pin-listen: bad upstream index")?;
                a.pin_listen.push((addr.to_string(), idx));
            }
            "--sites" => {
                i += 1;
                a.sites = Some(argv.get(i).ok_or("--sites requires FILE")?.clone());
            }
            "--sites-listen" => {
                i += 1;
                a.sites_listen = Some(argv.get(i).ok_or("--sites-listen requires IP:PORT")?.clone());
            }
            "--socks-listen" => {
                i += 1;
                let v = argv.get(i).ok_or("--socks-listen requires IP:PORT or off")?;
                a.socks_listen = (v != "off").then(|| v.clone());
            }
            "--strict-listen" => {
                i += 1;
                a.strict_listen = argv
                    .get(i)
                    .ok_or("--strict-listen requires IP:PORT")?
                    .clone();
            }
            "--rules" => {
                i += 1;
                a.rules = Some(argv.get(i).ok_or("--rules requires FILE")?.clone());
            }
            "--log" => {
                i += 1;
                a.log = Some(argv.get(i).ok_or("--log requires FILE")?.clone());
            }
            "--quiet" => a.quiet = true,
            "--supervise" => a.supervise = true,
            "--version" => {
                println!("clod-bridge {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            other => return Err(format!("unknown arg: {other}")),
        }
        i += 1;
    }
    if a.upstreams.is_empty() {
        return Err("--upstream is required".into());
    }
    // Главный вход (smart/PAC) без пароля - только на loopback, иначе это
    // открытый прокси в локальную сеть (случайный --listen 0.0.0.0 отдал бы
    // прокси всем соседям по Wi-Fi).
    let listen_addr = a
        .listen
        .parse::<SocketAddr>()
        .map_err(|_| "--listen requires a literal loopback IP and port")?;
    if !listen_addr.ip().is_loopback() || listen_addr.port() == 0 {
        return Err("--listen must use a loopback IP and a non-zero port".into());
    }
    let strict_addr = a
        .strict_listen
        .parse::<SocketAddr>()
        .map_err(|_| "--strict-listen requires a literal loopback IP and port")?;
    if !strict_addr.ip().is_loopback() || strict_addr.port() == 0 {
        return Err("--strict-listen must use a loopback IP and a non-zero port".into());
    }
    // Вход без пароля - только на loopback, иначе это открытый прокси в сеть.
    for (addr, _) in &a.pin_listen {
        let sa = addr
            .parse::<SocketAddr>()
            .map_err(|_| "--pin-listen requires a literal loopback IP and port")?;
        if !sa.ip().is_loopback() || sa.port() == 0 {
            return Err("--pin-listen must use a loopback IP and a non-zero port".into());
        }
    }
    if let Some(sites) = &a.sites_listen {
        let sa = sites
            .parse::<SocketAddr>()
            .map_err(|_| "--sites-listen requires a literal loopback IP and port")?;
        if !sa.ip().is_loopback() || sa.port() == 0 {
            return Err("--sites-listen must use a loopback IP and a non-zero port".into());
        }
    }
    // SOCKS без пароля - только на loopback, иначе это открытый прокси в сеть.
    if let Some(socks) = &a.socks_listen {
        let addr = socks
            .parse::<SocketAddr>()
            .map_err(|_| "--socks-listen requires a literal loopback IP and port")?;
        if !addr.ip().is_loopback() || addr.port() == 0 {
            return Err("--socks-listen must use a loopback IP and a non-zero port".into());
        }
    }
    Ok(a)
}

/// Upstream'ы из файла: по одному URL в строке, пустые строки и `#` игнорируются.
fn read_upstream_file(path: &str) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("--upstream-file {path}: {e}"))?;
    Ok(text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect())
}

/// launchd по умолчанию даёт процессу 256 дескрипторов: ~120 туннелей и
/// EMFILE раньше, чем сработает MAX_CONNECTIONS. Поднимаем мягкий лимит.
#[cfg(unix)]
fn raise_fd_limit() {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit/setrlimit пишут/читают только переданную структуру.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) == 0 {
            let want: libc::rlim_t = 4096;
            if lim.rlim_cur < want {
                lim.rlim_cur = want.min(lim.rlim_max);
                libc::setrlimit(libc::RLIMIT_NOFILE, &lim);
            }
        }
    }
}

/// Цикл самосупервизии: спавним себя-воркера (те же argv минус --supervise),
/// ждём завершения и поднимаем заново (пауза - next_restart_delay). Замена
/// VBS/wscript-циклу.
/// Один супервизор на exe - эксклюзивный lock-файл (share_mode 0).
fn run_supervisor() -> ! {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ERROR: current_exe: {e}");
            std::process::exit(1);
        }
    };
    #[cfg(target_os = "windows")]
    let _lock = {
        use std::os::windows::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .share_mode(0)
            .open(exe.with_extension("supervisor.lock"))
        {
            Ok(f) => f,
            // Лок занят → супервизор уже работает (задача + watchdog GUI
            // могли стартовать одновременно) - тихо уходим, дубли не плодим.
            Err(_) => std::process::exit(0),
        }
    };
    let child_args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| a != "--supervise")
        .collect();
    let mut delay = None;
    loop {
        let started = Instant::now();
        let outcome = std::process::Command::new(&exe).args(&child_args).status();
        let next = next_restart_delay(delay, started.elapsed());
        delay = Some(next);
        match outcome {
            Ok(s) => eprintln!("supervisor: мост завершился ({s}) - перезапуск через {}с", next.as_secs()),
            Err(e) => eprintln!("supervisor: не удалось запустить воркер: {e} - повтор через {}с", next.as_secs()),
        }
        std::thread::sleep(next);
    }
}

/// Воркер, проживший меньше, упал по причине, которая сама не пройдёт:
/// порт занят, битый файл правил, битый адрес прокси.
const SHORT_LIFE: Duration = Duration::from_secs(30);
const RESTART_MIN: Duration = Duration::from_secs(5);
const RESTART_MAX: Duration = Duration::from_secs(120);

/// Пауза перед следующим запуском воркера: 5 с после долгой работы, а при
/// падениях сразу после старта - вдвое больше прошлой, до 2 минут. Иначе
/// постоянная причина давала ~17 тысяч запусков в сутки (и каждый раз
/// проверку антивирусом).
fn next_restart_delay(prev: Option<Duration>, lived: Duration) -> Duration {
    match prev {
        Some(p) if lived < SHORT_LIFE => (p * 2).clamp(RESTART_MIN, RESTART_MAX),
        _ => RESTART_MIN,
    }
}

/// Выход при ошибке запуска. Под --supervise паузу держит супервизор. На
/// macOS мост поднимает launchd (KeepAlive) со своим ограничением частоты:
/// процесс выходит сразу, чтобы программа видела, что мост не работает, и
/// «Запустить» сразу пробовал снова.
fn exit_on_startup_error(code: i32) -> ! {
    std::process::exit(code)
}

#[tokio::main]
async fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("ERROR: {e}");
            eprintln!(
                "usage: clod-bridge --upstream http://user:pass@host:port [--upstream …] \
                 [--listen 127.0.0.1:8888] [--strict-listen 127.0.0.1:8890] \
                 [--rules FILE] [--log FILE] [--quiet] [--supervise]"
            );
            exit_on_startup_error(1);
        }
    };

    if args.supervise {
        run_supervisor();
    }
    #[cfg(unix)]
    raise_fd_limit();
    if let Some(path) = args.log.as_deref() {
        if let Err(e) = logfile::init(path) {
            // Не фатально: пишем в унаследованный stderr, как раньше.
            eprintln!("ERROR: {e}");
        }
    }

    let mut upstreams = Vec::new();
    for raw in &args.upstreams {
        match parse_upstream(raw) {
            Ok(u) => upstreams.push(u),
            Err(e) => {
                eprintln!("ERROR: {e}");
                exit_on_startup_error(1);
            }
        }
    }

    // При старте правила применяются всегда (как раньше): задача и файлы
    // пишутся вместе. Сверка списка прокси - только на ходу (watch_rules).
    let pool = Pool::of(&args.upstreams);
    let rules = Arc::new(LiveRules::new(load_rules(args.rules.as_deref(), pool.len)));
    // Решения запасного пути - в файле рядом с правилами: переживают перезапуск.
    let store = args.rules.as_deref().and_then(|p| std::path::Path::new(p).parent().map(|d| d.join(ROUTE_STORE)));
    let vpn = Arc::new(vpn_route::Shared::new(store));
    let sites = Arc::new(Sites::default());
    // Битый файл сайтов при старте - не повод не стартовать (см. watch_sites).
    let sites_err = match args.sites.as_deref().map(load_sites) {
        Some(Ok(t)) => {
            sites.set(t);
            sites.set_bypass(args.sites.as_deref().map(load_bypass).unwrap_or_default());
            None
        }
        Some(Err(e)) => Some(e),
        None => None,
    };

    let state = Arc::new(State {
        started: Instant::now(),
        listen: args.listen.clone(),
        quiet: args.quiet,
        routing_policy: RoutingPolicy::Rules,
        rules: rules.clone(),
        sites: sites.clone(),
        seen: None,
        upstreams: Arc::new(upstreams),
        total: AtomicU64::new(0),
        bytes: AtomicU64::new(0),
        active: AtomicU64::new(0),
        via_upstream: AtomicU64::new(0),
        via_direct: AtomicU64::new(0),
        errors: AtomicU64::new(0),
        last_errors: Mutex::new(std::collections::VecDeque::new()),
        last_logged: Mutex::new((String::new(), 0)),
        vpn: vpn.clone(),
    });

    // Запасной путь включён: решения прошлого запуска (не старше 10 минут) и
    // фоновый круг. Выключен - ни круга, ни чтения файла.
    if rules.get().vpn.on && vpn_route::supported() {
        let stored = vpn.load();
        for u in state.upstreams.iter() {
            u.route.seed(&u.ident, &stored);
        }
        state.log_event("запасной путь к прокси: включён");
        ensure_route_loop(&state);
        // Восстановить решения сразу (таблица маршрутов - в фоне, старт не ждёт).
        let st = state.clone();
        tokio::spawn(async move { restore_routes(&st).await });
    }

    // Остальные входы - от общего: правила, сайты и прокси у всех одни.
    let strict_state = Arc::new(state.sibling(args.strict_listen.clone(), RoutingPolicy::UpstreamOnly));
    let socks_state = Arc::new(state.sibling(args.socks_listen.clone().unwrap_or_default(), RoutingPolicy::Socks));

    // Коллизия строгого порта запрещает запуск Claude, но не должна
    // останавливать сеть остальных приложений на обычном входе.
    // Проверка Claude требует health именно строгого порта.
    let (listener, strict_listener) = match bind_listeners(&args.listen, &args.strict_listen).await
    {
        Ok(listeners) => listeners,
        Err(e) => {
            eprintln!("ERROR: {e}");
            eprintln!("Is another process already listening on this port?");
            exit_on_startup_error(1);
        }
    };

    {
        let ups: Vec<&str> = state.upstreams.iter().map(|u| u.masked.as_str()).collect();
        state.log(&format!(
            "clod-bridge {} listening on {} → {} | mode={}",
            env!("CARGO_PKG_VERSION"),
            args.listen,
            ups.join(", "),
            rules.get().mode.as_str(),
        ));
    }

    tokio::spawn(probe_loop(state.clone()));

    // Семафор - как в python-мосте: лишние соединения не валят процесс.
    // Свой пул у каждого входа: браузерный трафик на общем входе не должен
    // выедать слоты Claude Desktop на строгом. Accept-цикл НИКОГДА не падает.
    let sem = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let strict_sem = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    // Закреплённые входы: у каждого свой upstream и свой пул соединений.
    for (addr, idx) in &args.pin_listen {
        let pin_state = Arc::new(state.sibling(addr.clone(), RoutingPolicy::Fixed(*idx)));
        match TcpListener::bind(addr).await {
            Ok(l) => {
                pin_state.log(&format!("pinned listener on {addr} → upstream #{idx}"));
                tokio::spawn(serve_listener(l, pin_state, Arc::new(Semaphore::new(MAX_CONNECTIONS))));
            }
            Err(e) => state.log_err(&format!("cannot bind pinned listener {addr} - {e}")),
        }
    }

    if let Some(e) = sites_err {
        state.log_err(&format!("файл сайтов {} {e} - сайты пока не применены", args.sites.as_deref().unwrap_or("")));
    }
    if let Some(path) = args.sites.clone() {
        tokio::spawn(watch_sites(path, sites.clone(), state.clone()));
    }
    if let Some(path) = args.rules.clone() {
        tokio::spawn(watch_rules(path, rules.clone(), pool, state.clone()));
    }
    // Вход сайтов (браузер «только сайты»): всегда smart, помнит хосты.
    if let Some(addr) = args.sites_listen.as_deref() {
        let sites_state = Arc::new(state.sibling(addr.to_string(), RoutingPolicy::Sites));
        match TcpListener::bind(addr).await {
            Ok(l) => {
                sites_state.log(&format!("sites listener on {addr} | сайтов: {}", sites.get().len()));
                tokio::spawn(serve_listener(l, sites_state, Arc::new(Semaphore::new(MAX_CONNECTIONS))));
            }
            Err(e) => state.log_err(&format!("cannot bind sites listener {addr} - {e}")),
        }
    }

    // SOCKS-вход независим от остальных: занятый порт 8891 не мешает Claude.
    if let Some(addr) = args.socks_listen.as_deref() {
        match TcpListener::bind(addr).await {
            Ok(l) => {
                socks_state.log(&format!("SOCKS5 (Telegram) upstream-only listener on {addr}"));
                tokio::spawn(serve_socks_listener(
                    l,
                    socks_state,
                    Arc::new(Semaphore::new(MAX_CONNECTIONS)),
                ));
            }
            Err(e) => state.log_err(&format!(
                "cannot bind SOCKS listener {addr} - {e}; Telegram через мост недоступен"
            )),
        }
    }
    match strict_listener {
        Ok(strict_listener) => {
            strict_state.log(&format!(
                "Claude upstream-only listener on {} | ready={}",
                args.strict_listen,
                strict_state.strict_ready(),
            ));
            tokio::join!(
                serve_listener(listener, state, sem.clone()),
                serve_listener(strict_listener, strict_state, strict_sem),
            );
        }
        Err(error) => {
            state.log_err(&format!(
                "{error}; Claude strict listener unavailable; shared listener remains active"
            ));
            serve_listener(listener, state, sem).await;
        }
    }
}

async fn bind_listeners(
    listen: &str,
    strict_listen: &str,
) -> Result<(TcpListener, Result<TcpListener, String>), String> {
    let regular = TcpListener::bind(listen)
        .await
        .map_err(|e| format!("cannot bind {listen} - {e}"))?;
    let strict = TcpListener::bind(strict_listen)
        .await
        .map_err(|e| format!("cannot bind strict listener {strict_listen} - {e}"));
    Ok((regular, strict))
}

async fn serve_listener(listener: TcpListener, state: Arc<State>, sem: Arc<Semaphore>) {
    loop {
        let (client, _addr) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                state.log_err(&format!("accept: {e} - продолжаю слушать"));
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        // Слот берётся внутри handle и без ожидания: раньше accept-цикл
        // стоял до 5с в ожидании слота, и в это время не отвечал даже /healthz.
        tokio::spawn(handle(client, state.clone(), sem.clone()));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod procmap_tests {
    /// Владелец локального соединения находится по портам - это сам тест.
    #[test]
    fn finds_own_connection_owner() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let ours = l.local_addr().unwrap().port();
        let c = std::net::TcpStream::connect(("127.0.0.1", ours)).unwrap();
        let _accepted = l.accept().unwrap();
        let client = c.local_addr().unwrap().port();
        let me = std::env::current_exe().unwrap().to_string_lossy().replace('/', "\\").to_lowercase();
        assert_eq!(super::procmap::owner_path(client, ours).as_deref(), Some(me.as_str()));
        // client_in пропускает свой процесс (мост сам себе не клиент) - поэтому
        // проверяем отбор через чужую папку: ни один процесс там не держит сокет.
        assert!(!super::procmap::client_in(client, ours, &["\\nonexistent\\".into()]));
    }
}

#[cfg(test)]
mod tests {
    /// Запасной путь к прокси через VPN: тесты на поддельных прокси. Только
    /// там, где он есть (vpn_route::supported, признак из build.rs).
    #[cfg(vpn_fallback)]
    mod vpn_path {
        include!("vpn_path_tests.rs");
    }

    #[test]
    fn service_ips_go_upstream() {
        assert!(is_service_ip("160.79.104.10"));
        assert!(is_service_ip("149.154.167.51"));
        assert!(is_service_ip("[2001:b28:f23d:f001::a]"));
        assert!(is_service_ip("2607:6bc0::10"));
        assert!(!is_service_ip("160.79.112.1"), "за пределами /21");
        assert!(!is_service_ip("1.1.1.1"));
        assert!(!is_service_ip("api.anthropic.com"));
    }
    use super::*;

    fn test_state(policy: RoutingPolicy, upstreams: Vec<Upstream>) -> State {
        State {
            started: Instant::now(),
            listen: "127.0.0.1:8890".into(),
            quiet: true,
            routing_policy: policy,
            rules: Arc::new(LiveRules::new(Rules {
                mode: Mode::Smart,
                proxy_domains: vec!["anthropic.com".into()],
                direct_domains: vec!["127.0.0.1".into(), "example.invalid".into()],
                assignments: Vec::new(),
                fallbacks: Fallbacks::default(),
                blocked: Vec::new(),
                vpn: VpnRules::default(),
                digest: None,
            })),
            sites: Arc::default(),
            seen: None,
            upstreams: Arc::new(upstreams),
            total: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            active: AtomicU64::new(0),
            via_upstream: AtomicU64::new(0),
            via_direct: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            last_errors: Mutex::new(std::collections::VecDeque::new()),
            last_logged: Mutex::new((String::new(), 0)),
            vpn: Arc::default(),
        }
    }

    /// Список из `n` прокси (для сверки правил на ходу).
    fn pool(n: usize) -> Pool {
        Pool::of(&(1..=n).map(|p| format!("http://127.0.0.1:{p}")).collect::<Vec<_>>())
    }

    /// Поменять правила входа - так же, как их меняет перечитывание файла.
    fn edit_rules(state: &State, f: impl FnOnce(&mut Rules)) {
        let mut r = (*state.rules.get()).clone();
        f(&mut r);
        state.rules.set(r);
    }

    /// Сколько ждём ответа моста в тестах. С запасом: на Windows коннект к
    /// закрытому локальному порту («мёртвый» прокси) отклоняется не сразу, а
    /// после повторов SYN - около 2 с на попытку, а попыток у моста две.
    const IO_WAIT: Duration = Duration::from_secs(15);

    async fn single_request(state: Arc<State>, request: String) -> Vec<u8> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (client, _) = listener.accept().await.unwrap();
            handle(client, state, Arc::new(Semaphore::new(MAX_CONNECTIONS))).await;
        });
        let mut client = TcpStream::connect(addr).await.unwrap();
        client.write_all(request.as_bytes()).await.unwrap();
        client.shutdown().await.unwrap();
        let mut response = Vec::new();
        timeout(IO_WAIT, client.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        timeout(IO_WAIT, server)
            .await
            .unwrap()
            .unwrap();
        response
    }

    async fn assert_no_connection(listener: &TcpListener) {
        assert!(
            timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err(),
            "destination was contacted directly"
        );
    }

    #[test]
    fn rules_cannot_downgrade_strict_listener() {
        let mut state = test_state(RoutingPolicy::UpstreamOnly, Vec::new());
        for mode in [Mode::Smart, Mode::All] {
            edit_rules(&state, |r| r.mode = mode);
            for host in [
                "example.invalid",
                "unlisted.invalid",
                "api.anthropic.com",
                "127.0.0.1",
                "::1",
            ] {
                assert!(decide(&state, &state.rules.get(), host) == Route::Upstream);
            }
        }
        state.routing_policy = RoutingPolicy::Rules;
        assert!(decide(&state, &state.rules.get(), "example.invalid") == Route::Direct);
        edit_rules(&state, |r| r.mode = Mode::Smart);
        assert!(decide(&state, &state.rules.get(), "unlisted.invalid") == Route::Direct);
        assert!(decide(&state, &state.rules.get(), "api.anthropic.com") == Route::Upstream);
    }

    /// Умный режим - теперь режим по умолчанию: даже без доменов из rules
    /// основные адреса Claude Code идут через прокси, а игры - напрямую.
    #[test]
    fn smart_builtin_list_covers_claude_code_core() {
        let state = test_state(RoutingPolicy::Rules, Vec::new());
        edit_rules(&state, |r| r.mode = Mode::Smart);
        edit_rules(&state, |r| r.direct_domains.clear());
        edit_rules(&state, |r| r.proxy_domains = DEFAULT_PROXY_DOMAINS.iter().map(|s| s.to_string()).collect());
        for host in [
            "api.anthropic.com",
            "mcp-proxy.anthropic.com",
            "claude.ai",
            "downloads.claude.ai",
            "platform.claude.com",
            "sso.claude.com",
            "160.79.104.10",
        ] {
            assert!(decide(&state, &state.rules.get(), host) == Route::Upstream, "{host}");
        }
        for host in ["epicgames.com", "fortnite.com", "unrealengine.com"] {
            assert!(decide(&state, &state.rules.get(), host) == Route::Direct, "{host}");
        }
    }

    /// Редакторы с AI: модели и вход Cursor и Windsurf (Devin Desktop) идут
    /// через прокси и без rules-файла; магазин расширений Cursor - напрямую.
    #[test]
    fn smart_builtin_list_covers_ai_editors() {
        let state = test_state(RoutingPolicy::Rules, Vec::new());
        edit_rules(&state, |r| r.mode = Mode::Smart);
        edit_rules(&state, |r| r.direct_domains.clear());
        edit_rules(&state, |r| r.proxy_domains = DEFAULT_PROXY_DOMAINS.iter().map(|s| s.to_string()).collect());
        for host in [
            "api2.cursor.sh",
            "repo42.cursor.sh",
            "authenticator.cursor.sh",
            "accounts.x.ai",
            "accounts.spacexsi.com",
            "cli-chat-proxy.grok.com",
            "server.codeium.com",
            "windsurf-stable.codeiumdata.com",
            "windsurf.com",
            "static.devin.ai",
        ] {
            assert!(decide(&state, &state.rules.get(), host) == Route::Upstream, "{host}");
        }
        for host in ["marketplace.cursorapi.com", "spacexsi.com"] {
            assert!(decide(&state, &state.rules.get(), host) == Route::Direct, "{host}");
        }
    }

    /// Новые адреса AI-редакторов и имена с точкой в конце работают вместе:
    /// адреса попадают в список PAC сайтов («Во всех браузерах»), а имя вида
    /// «API2.Cursor.sh.» мост ведёт через прокси, как и без точки.
    #[test]
    fn ai_editor_names_reach_pac_and_survive_trailing_dot() {
        let state = test_state(RoutingPolicy::Rules, Vec::new());
        edit_rules(&state, |r| r.direct_domains.clear());
        edit_rules(&state, |r| r.proxy_domains = DEFAULT_PROXY_DOMAINS.iter().map(|s| s.to_string()).collect());
        let pac = pac_js_with(&state, false, "DIRECT");
        for d in ["cursor.sh", "grok.com", "accounts.spacexsi.com", "windsurf.com", "codeium.com", "codeiumdata.com", "devin.ai"] {
            assert!(pac.contains(&format!("\"{d}\"")), "{d} нет в списке PAC");
        }
        for host in ["API2.Cursor.sh.", "windsurf.com.", "Server.Codeium.com.", "static.devin.ai."] {
            assert!(decide(&state, &state.rules.get(), &normalize_host(host)) == Route::Upstream, "{host}");
        }
        assert!(decide(&state, &state.rules.get(), &normalize_host("marketplace.cursorapi.com.")) == Route::Direct);
    }

    #[test]
    fn reloaded_json_rules_cannot_downgrade_strict_listener() {
        let path = std::env::temp_dir().join(format!(
            "clod-bridge-rules-test-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let state = test_state(RoutingPolicy::UpstreamOnly, Vec::new());
        for rules in [
            r#"{"mode":"all"}"#,
            r#"{"mode":"smart","direct_domains":["example.invalid"],"routing_policy":"rules"}"#,
        ] {
            std::fs::write(&path, rules).unwrap();
            state.rules.set(load_rules(path.to_str(), 0));
            assert!(decide(&state, &state.rules.get(), "example.invalid") == Route::Upstream);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn shared_smart_listener_keeps_existing_direct_behavior() {
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = origin.local_addr().unwrap();
        let origin_task = tokio::spawn(async move {
            let (mut stream, _) = origin.accept().await.unwrap();
            let mut request = Vec::new();
            stream.read_to_end(&mut request).await.unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\ndirect")
                .await
                .unwrap();
        });
        let state = Arc::new(test_state(RoutingPolicy::Rules, Vec::new()));
        let response = single_request(
            state.clone(),
            format!("GET http://{target}/ HTTP/1.1\r\n\r\n"),
        )
        .await;
        assert!(response.ends_with(b"direct"));
        assert_eq!(state.via_direct.load(Ordering::Relaxed), 1);
        assert_eq!(state.via_upstream.load(Ordering::Relaxed), 0);
        origin_task.await.unwrap();
    }

    #[tokio::test]
    async fn connect_and_http_always_reach_upstream_even_for_direct_exclusion() {
        for is_connect in [true, false] {
            let other_proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target = origin.local_addr().unwrap();
            let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let upstream_addr = upstream.local_addr().unwrap();
            let upstream_task = tokio::spawn(async move {
                let (mut stream, _) = upstream.accept().await.unwrap();
                // Как настоящий прокси: отвечает, дочитав заголовки, а не EOF.
                let mut request = read_head_within(&mut stream, Duration::from_secs(3))
                    .await
                    .unwrap();
                let response = if is_connect {
                    b"HTTP/1.1 200 Connection Established\r\n\r\nupstream tunnel".as_slice()
                } else {
                    b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\nupstream http".as_slice()
                };
                stream.write_all(response).await.unwrap();
                stream.read_to_end(&mut request).await.unwrap();
                request
            });
            let state = test_state(
                RoutingPolicy::UpstreamOnly,
                vec![
                    parse_upstream(&format!("http://{}", other_proxy.local_addr().unwrap()))
                        .unwrap(),
                    parse_upstream(&format!("http://test-user:test-password@{upstream_addr}"))
                        .unwrap(),
                ],
            );
            edit_rules(&state, |r| r.assignments = vec![("claude.ai".into(), 1), ("127.0.0.1".into(), 0)]);
            let state = Arc::new(state);
            let request = if is_connect {
                format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nProxy-Authorization: Basic untrusted\r\n\r\ntunnel payload")
            } else {
                format!("GET http://{target}/healthz HTTP/1.1\r\nHost: {target}\r\n\r\n")
            };
            let response = single_request(state.clone(), request.clone()).await;
            assert!(String::from_utf8_lossy(&response).contains("upstream "));
            let forwarded = timeout(Duration::from_secs(3), upstream_task)
                .await
                .unwrap()
                .unwrap();
            let forwarded = String::from_utf8(forwarded).unwrap();
            assert!(forwarded.starts_with(request.lines().next().unwrap()));
            assert!(!forwarded.contains("untrusted"));
            assert!(forwarded.contains(&format!(
                "Proxy-Authorization: Basic {}",
                base64::engine::general_purpose::STANDARD.encode("test-user:test-password")
            )));
            if is_connect {
                assert!(forwarded.ends_with("tunnel payload"));
            } else {
                assert!(forwarded.contains("Connection: close"));
            }
            assert_eq!(state.via_upstream.load(Ordering::Relaxed), 1);
            assert_eq!(state.via_direct.load(Ordering::Relaxed), 0);
            assert_no_connection(&origin).await;
            assert_no_connection(&other_proxy).await;
        }
    }

    #[test]
    fn dedicated_pin_ignores_destination_and_rejects_conflicts() {
        let mut state = test_state(
            RoutingPolicy::UpstreamOnly,
            vec![
                parse_upstream("http://127.0.0.1:10001").unwrap(),
                parse_upstream("http://127.0.0.1:10002").unwrap(),
            ],
        );
        assert!(strict_upstream(&state, &state.rules.get()) == Pin::Pinned(0));
        edit_rules(&state, |r| r.assignments = vec![("claude.ai".into(), 1), ("openai.com".into(), 0)]);
        for host in [
            "claude.ai",
            "api.openai.com",
            "payment.invalid",
            "example.invalid",
        ] {
            assert!(request_upstream(&state, &state.rules.get(), host) == Pin::Pinned(1));
        }
        state.routing_policy = RoutingPolicy::Rules;
        assert!(request_upstream(&state, &state.rules.get(), "api.openai.com") == Pin::Pinned(0));
        assert!(request_upstream(&state, &state.rules.get(), "payment.invalid") == Pin::None);
        state.routing_policy = RoutingPolicy::UpstreamOnly;
        edit_rules(&state, |r| r.assignments.push(("anthropic.com".into(), 0)));
        assert!(!state.strict_ready());
        edit_rules(&state, |r| r.assignments = vec![("claude.ai".into(), 99)]);
        assert!(!state.strict_ready());
    }

    #[tokio::test]
    async fn dedicated_pin_never_fails_over_to_other_proxy() {
        let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        for assigned in [true, false] {
            let alive = parse_upstream(&format!("http://{}", other.local_addr().unwrap())).unwrap();
            let dead = parse_upstream(&format!("http://{dead_addr}")).unwrap();
            let state = test_state(
                RoutingPolicy::UpstreamOnly,
                if assigned {
                    vec![alive, dead]
                } else {
                    vec![dead, alive]
                },
            );
            if assigned {
                edit_rules(&state, |r| r.assignments = vec![("claude.ai".into(), 1)]);
            }
            let state = Arc::new(state);
            for request in [
                "CONNECT payment.invalid:443 HTTP/1.1\r\n\r\n",
                "GET http://payment.invalid/ HTTP/1.1\r\n\r\n",
            ] {
                let response = single_request(state.clone(), request.into()).await;
                assert!(response.starts_with(b"HTTP/1.1 502"));
                assert_no_connection(&other).await;
            }
            assert_eq!(state.via_direct.load(Ordering::Relaxed), 0);
        }
    }

    #[tokio::test]
    async fn dead_or_missing_upstream_never_falls_back_to_destination() {
        let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = unused.local_addr().unwrap();
        drop(unused);
        for upstreams in [
            Vec::new(),
            vec![parse_upstream(&format!("http://{dead_addr}")).unwrap()],
        ] {
            let state = Arc::new(test_state(RoutingPolicy::UpstreamOnly, upstreams));
            for is_connect in [true, false] {
                let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let target = origin.local_addr().unwrap();
                let request = if is_connect {
                    format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n")
                } else {
                    format!("GET http://{target}/ HTTP/1.1\r\nHost: {target}\r\n\r\n")
                };
                let response = single_request(state.clone(), request).await;
                assert!(response.starts_with(b"HTTP/1.1 502"));
                assert_no_connection(&origin).await;
            }
            assert_eq!(state.via_direct.load(Ordering::Relaxed), 0);
            assert_eq!(state.errors.load(Ordering::Relaxed), 2);
        }
    }

    #[tokio::test]
    async fn https_upstream_never_sends_plaintext_credentials() {
        // «Прокси», который не умеет TLS: мост начинает TLS-рукопожатие, оно
        // проваливается - и логин/пароль так и не уходят открытым текстом.
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = upstream.local_addr().unwrap();
        let seen = tokio::spawn(async move {
            let (mut s, _) = upstream.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = timeout(Duration::from_secs(2), s.read(&mut buf)).await.ok().and_then(|r| r.ok()).unwrap_or(0);
            buf.truncate(n);
            buf
        });
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream(&format!("https://test-user:test-password@{addr}")).unwrap()],
        ));
        let response = single_request(state.clone(), "CONNECT example.invalid:443 HTTP/1.1\r\n\r\n".into()).await;
        assert!(response.starts_with(b"HTTP/1.1 502"));
        let bytes = String::from_utf8_lossy(&seen.await.unwrap()).to_string();
        assert!(!bytes.contains("test-password") && !bytes.contains("Proxy-Authorization"));
        let health = single_request(state, "GET /healthz HTTP/1.1\r\n\r\n".into()).await;
        assert!(!String::from_utf8_lossy(&health).contains("test-password"));
        assert!(!String::from_utf8_lossy(&health).contains("test-user"));
    }

    /// Фейковый SOCKS5-прокси с логином/паролем: отдаёт рукопожатие и эхо.
    async fn fake_socks5() -> (SocketAddr, tokio::task::JoinHandle<(String, String, String, Vec<u8>)>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut g = [0u8; 2];
            s.read_exact(&mut g).await.unwrap();
            let mut m = vec![0u8; g[1] as usize];
            s.read_exact(&mut m).await.unwrap();
            s.write_all(&[5, 2]).await.unwrap();
            let mut v = [0u8; 2];
            s.read_exact(&mut v).await.unwrap();
            let mut user = vec![0u8; v[1] as usize];
            s.read_exact(&mut user).await.unwrap();
            let mut pl = [0u8; 1];
            s.read_exact(&mut pl).await.unwrap();
            let mut pass = vec![0u8; pl[0] as usize];
            s.read_exact(&mut pass).await.unwrap();
            s.write_all(&[1, 0]).await.unwrap();
            let mut r = [0u8; 5];
            s.read_exact(&mut r).await.unwrap();
            let mut host = vec![0u8; r[4] as usize];
            s.read_exact(&mut host).await.unwrap();
            let mut port = [0u8; 2];
            s.read_exact(&mut port).await.unwrap();
            s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
            let mut first = vec![0u8; 256];
            let n = timeout(Duration::from_secs(2), s.read(&mut first)).await.ok().and_then(|r| r.ok()).unwrap_or(0);
            first.truncate(n);
            s.write_all(b"from-target").await.unwrap();
            (
                String::from_utf8_lossy(&user).into(),
                String::from_utf8_lossy(&pass).into(),
                format!("{}:{}", String::from_utf8_lossy(&host), u16::from_be_bytes(port)),
                first,
            )
        });
        (addr, h)
    }

    #[tokio::test]
    async fn socks5_upstream_connect_with_auth() {
        let (addr, h) = fake_socks5().await;
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream(&format!("socks5://u%40x:p%3Aw@{addr}")).unwrap()],
        ));
        let resp = single_request(state, "CONNECT claude.ai:443 HTTP/1.1\r\n\r\nclienthello".into()).await;
        let text = String::from_utf8_lossy(&resp);
        assert!(text.starts_with("HTTP/1.1 200"), "{text}");
        assert!(text.ends_with("from-target"), "{text}");
        let (user, pass, target, first) = h.await.unwrap();
        assert_eq!((user.as_str(), pass.as_str()), ("u@x", "p:w"), "логин/пароль декодированы");
        assert_eq!(target, "claude.ai:443", "имя резолвит прокси");
        assert_eq!(first, b"clienthello", "ранний ClientHello дошёл до цели");
    }

    #[tokio::test]
    async fn socks5_upstream_plain_http_goes_origin_form() {
        let (addr, h) = fake_socks5().await;
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream(&format!("socks5://u:p@{addr}")).unwrap()],
        ));
        let _ = single_request(
            state,
            "GET http://example.org/a?b=1 HTTP/1.1\r\nHost: example.org\r\nProxy-Connection: keep-alive\r\n\r\n".into(),
        )
        .await;
        let (_, _, target, first) = h.await.unwrap();
        let first = String::from_utf8_lossy(&first);
        assert_eq!(target, "example.org:80");
        assert!(first.starts_with("GET /a?b=1 HTTP/1.1\r\n"), "{first}");
        assert!(!first.contains("Proxy-Connection"));
        assert!(first.contains("Connection: close"));
    }

    #[test]
    fn auto_prefers_stable_fast_upstreams() {
        let a = parse_upstream("http://127.0.0.1:1").unwrap();
        let b = parse_upstream("http://127.0.0.1:2").unwrap();
        let c = parse_upstream("http://127.0.0.1:3").unwrap();
        a.note_latency(900);
        b.note_latency(120);
        c.note_latency(50);
        for _ in 0..UNHEALTHY_STREAK {
            c.mark_fail();
        }
        let st = test_state(RoutingPolicy::Rules, vec![a, b, c]);
        let mut idx: Vec<usize> = (0..3).collect();
        idx.sort_by_key(|&i| {
            let u = &st.upstreams[i];
            let ms = u.ewma_ms.load(Ordering::Relaxed);
            (u.streak.load(Ordering::Relaxed).min(UNHEALTHY_STREAK), if ms == 0 { u64::MAX / 2 } else { ms }, i)
        });
        assert_eq!(idx, vec![1, 0, 2], "быстрый и стабильный первым, падающий последним");
    }

    #[tokio::test]
    async fn local_health_identifies_listener_without_proxy_credentials() {
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream("http://private-user:private-password@127.0.0.1:9999").unwrap()],
        ));
        let response = single_request(state.clone(), "GET /healthz HTTP/1.1\r\n\r\n".into()).await;
        assert!(response.starts_with(b"HTTP/1.1 200"));
        let body_start = find_head_end(&response).unwrap() + 4;
        let health: serde_json::Value = serde_json::from_slice(&response[body_start..]).unwrap();
        assert_eq!(health["service"], "clod-bridge");
        assert_eq!(health["routing_policy"], "upstream_only");
        assert_eq!(health["direct_allowed"], false);
        assert_eq!(health["strict_ready"], true);
        assert_eq!(health["port"], 8890);
        assert_eq!(health["mode"], "all");
        assert_eq!(health["total"], 0);
        assert!(!String::from_utf8_lossy(&response).contains("private-user"));
        assert!(!String::from_utf8_lossy(&response).contains("private-password"));
    }

    #[tokio::test]
    async fn strict_port_collision_keeps_shared_listener_without_claiming_strict_protection() {
        let occupied = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (shared, strict) =
            bind_listeners("127.0.0.1:0", &occupied.local_addr().unwrap().to_string())
                .await
                .unwrap();
        assert!(strict.unwrap_err().contains("strict listener"));
        let addr = shared.local_addr().unwrap();
        let state = Arc::new(test_state(RoutingPolicy::Rules, Vec::new()));
        let server = tokio::spawn(async move {
            let (client, _) = shared.accept().await.unwrap();
            handle(client, state, Arc::new(Semaphore::new(MAX_CONNECTIONS))).await;
        });
        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(b"GET /healthz HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        client.shutdown().await.unwrap();
        let mut response = Vec::new();
        timeout(Duration::from_secs(3), client.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        server.await.unwrap();
        assert!(response.starts_with(b"HTTP/1.1 200"));
        let body_start = find_head_end(&response).unwrap() + 4;
        let health: serde_json::Value = serde_json::from_slice(&response[body_start..]).unwrap();
        assert_eq!(health["routing_policy"], "rules");
        assert_eq!(health["strict_ready"], false);
        assert_eq!(health["direct_allowed"], true);
        assert_no_connection(&occupied).await;
    }

    #[test]
    fn strict_endpoint_is_loopback_only_and_has_stable_default() {
        let args = |endpoint: Option<&str>| {
            let mut argv = vec!["--upstream".into(), "http://127.0.0.1:9999".into()];
            if let Some(endpoint) = endpoint {
                argv.extend(["--strict-listen".into(), endpoint.into()]);
            }
            parse_args_from(argv)
        };
        assert_eq!(args(None).unwrap().strict_listen, "127.0.0.1:8890");
        assert!(args(Some("[::1]:8890")).is_ok());
        for endpoint in [
            "0.0.0.0:8890",
            "192.0.2.1:8890",
            "[::]:8890",
            "localhost:8890",
            "127.0.0.1:0",
        ] {
            assert!(args(Some(endpoint)).is_err(), "accepted {endpoint}");
        }
    }

    #[test]
    fn main_listen_is_loopback_only_and_has_stable_default() {
        let args = |endpoint: Option<&str>| {
            let mut argv = vec!["--upstream".into(), "http://127.0.0.1:9999".into()];
            if let Some(endpoint) = endpoint {
                argv.extend(["--listen".into(), endpoint.into()]);
            }
            parse_args_from(argv)
        };
        assert_eq!(args(None).unwrap().listen, "127.0.0.1:8888");
        assert!(args(Some("[::1]:8888")).is_ok());
        // Открытый наружу вход, не-IP и порт 0 - отклоняем: иначе смарт-прокси
        // (роутит весь трафик) оказался бы открыт в локальную сеть.
        for endpoint in [
            "0.0.0.0:8888",
            "192.0.2.1:8888",
            "[::]:8888",
            "localhost:8888",
            "127.0.0.1:0",
        ] {
            assert!(args(Some(endpoint)).is_err(), "accepted {endpoint}");
        }
    }

    /// Фейковый прокси: на i-е соединение отвечает replies[i] (None - молчит,
    /// держа сокет). Возвращает адрес и счётчик принятых соединений.
    async fn scripted_proxy(replies: Vec<Option<&'static [u8]>>) -> (SocketAddr, Arc<AtomicU64>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicU64::new(0));
        let counter = accepted.clone();
        tokio::spawn(async move {
            let mut held = Vec::new();
            for reply in replies {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                counter.fetch_add(1, Ordering::Relaxed);
                let _ = read_head_within(&mut stream, Duration::from_secs(3)).await;
                match reply {
                    // Ответил и закрыл - туннель завершится, клиент получит EOF.
                    Some(r) => {
                        let _ = stream.write_all(r).await;
                    }
                    None => held.push(stream),
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        (addr, accepted)
    }

    #[tokio::test]
    async fn pinned_proxy_with_backup_fails_over_and_skips_the_dead_one_next_time() {
        // №0 молчит (мёртв у провайдера), №1 - его резерв, отвечает.
        let (dead, dead_accepted) = scripted_proxy(vec![None; 8]).await;
        let (alive, alive_accepted) = scripted_proxy(vec![
            Some(b"HTTP/1.1 200 Connection Established\r\n\r\none"),
            Some(b"HTTP/1.1 200 Connection Established\r\n\r\ntwo"),
        ])
        .await;
        let ups = vec![
            parse_upstream(&format!("http://{dead}")).unwrap(),
            parse_upstream(&format!("http://{alive}")).unwrap(),
        ];
        let fb = Fallbacks::new(2, &[(0, vec![1])]);
        assert!(fb.is_backup(1) && fb.backups(0) == [1]);
        let state = Arc::new(test_state(RoutingPolicy::Fixed(0), ups));
        edit_rules(&state, |r| r.fallbacks = fb);
        let req = "CONNECT claude.ai:443 HTTP/1.1\r\n\r\n";
        let first = String::from_utf8_lossy(&single_request(state.clone(), req.into()).await).to_string();
        assert!(first.starts_with("HTTP/1.1 200") && first.ends_with("one"), "{first}");
        assert_eq!(dead_accepted.load(Ordering::Relaxed), 2, "свой прокси - с повтором (тот же IP)");
        // Мёртвый остывает - следующее соединение сразу через резерв, без таймаута.
        let second = String::from_utf8_lossy(&single_request(state.clone(), req.into()).await).to_string();
        assert!(second.ends_with("two"), "{second}");
        assert_eq!(dead_accepted.load(Ordering::Relaxed), 2, "остывающий мёртвый не трогаем");
        assert_eq!(alive_accepted.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn pinned_proxy_without_backup_stays_strict() {
        let (dead, _) = scripted_proxy(vec![None; 4]).await;
        let (alive, alive_accepted) =
            scripted_proxy(vec![Some(b"HTTP/1.1 200 Connection Established\r\n\r\n")]).await;
        let ups = vec![
            parse_upstream(&format!("http://{dead}")).unwrap(),
            parse_upstream(&format!("http://{alive}")).unwrap(),
        ];
        let state = Arc::new(test_state(RoutingPolicy::Fixed(0), ups));
        let resp = single_request(state, "CONNECT claude.ai:443 HTTP/1.1\r\n\r\n".into()).await;
        assert!(resp.starts_with(b"HTTP/1.1 502"), "без резервов IP не меняется");
        assert_eq!(alive_accepted.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn fallbacks_are_parsed_and_sanitized() {
        let rules = parse_rules(r#"{"fallbacks":{"0":[2,2,0,9],"2":[1],"1":[3]}}"#, 4).unwrap();
        let fb = &rules.fallbacks;
        assert_eq!(fb.backups(0), [2], "дубли, ссылка на себя и чужой индекс отброшены");
        assert!(fb.backups(2).is_empty(), "резерв не может иметь своих резервов");
        assert!(fb.backups(1).is_empty(), "№1 сам резерв (у №2) - своих резервов нет");
        assert!(fb.is_backup(1) && fb.is_backup(2) && fb.is_backup(3) && !fb.is_backup(0));
        assert!(fb.backups(9).is_empty() && !fb.is_backup(9), "индекс вне пула - пусто");
    }
    #[tokio::test]
    async fn silent_upstream_is_retried_on_the_same_proxy() {
        let (addr, accepted) = scripted_proxy(vec![
            None,
            Some(b"HTTP/1.1 200 Connection Established\r\n\r\nhello"),
        ])
        .await;
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream(&format!("http://u:p@{addr}")).unwrap()],
        ));
        let response = single_request(state.clone(), "CONNECT claude.ai:443 HTTP/1.1\r\n\r\n".into()).await;
        let text = String::from_utf8_lossy(&response);
        assert!(text.starts_with("HTTP/1.1 200"), "{text}");
        assert!(text.ends_with("hello"), "данные после головы ответа потеряны: {text}");
        assert_eq!(accepted.load(Ordering::Relaxed), 2);
        let u = &state.upstreams[0];
        assert_eq!(u.ok.load(Ordering::Relaxed), 1);
        assert!(u.healthy());
    }

    #[tokio::test]
    async fn proxy_refusal_is_forwarded_without_retry_or_ip_change() {
        let (addr, accepted) =
            scripted_proxy(vec![Some(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")]).await;
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream(&format!("http://u:p@{addr}")).unwrap()],
        ));
        let response = single_request(state.clone(), "CONNECT claude.ai:443 HTTP/1.1\r\n\r\n".into()).await;
        assert!(response.starts_with(b"HTTP/1.1 407"));
        assert_eq!(accepted.load(Ordering::Relaxed), 1);
        assert_eq!(state.upstreams[0].fail.load(Ordering::Relaxed), 1);
        assert_eq!(state.via_direct.load(Ordering::Relaxed), 0);
    }

    /// Прокси ответил 502 - недоступен сайт, а не прокси: ответ клиенту как
    /// есть, но прокси остаётся здоровым, сколько бы таких сайтов ни было
    /// (видеосерверы YouTube красили дашборд в красный при живом Claude).
    #[tokio::test]
    async fn unreachable_site_does_not_make_proxy_unhealthy() {
        let (addr, accepted) = scripted_proxy(vec![Some(b"HTTP/1.1 502 Bad Gateway\r\n\r\n"); 8]).await;
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream(&format!("http://{addr}")).unwrap()],
        ));
        let request = "CONNECT rr1---sn-x.googlevideo.invalid:443 HTTP/1.1\r\n\r\n";
        for _ in 0..4 {
            let response = single_request(state.clone(), request.into()).await;
            assert!(response.starts_with(b"HTTP/1.1 502"));
        }
        assert_eq!(accepted.load(Ordering::Relaxed), 8, "повтор 5xx один раз на запрос");
        let u = &state.upstreams[0];
        assert!(u.healthy(), "сайт недоступен - прокси здоров");
        assert_eq!(u.fail.load(Ordering::Relaxed), 0);
        assert!(state.last_errors.lock().unwrap().is_empty(), "не «перебои» в дашборде");
    }

    /// Прокси ответил 429 - поставщик упёрся в лимит одновременных
    /// соединений. Прокси жив: не «нездоров», без отлёжки и повтора, ответ
    /// клиенту как есть. В журнал - одна понятная строка, а не на каждый
    /// запрос; счётчик busy растёт для уведомления программы.
    #[tokio::test]
    async fn connection_limit_429_keeps_proxy_healthy_and_is_counted() {
        let (addr, accepted) = scripted_proxy(vec![Some(b"HTTP/1.1 429 Too Many Requests\r\n\r\n"); 5]).await;
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream(&format!("http://u:p@{addr}")).unwrap()],
        ));
        for _ in 0..5 {
            let response = single_request(state.clone(), "CONNECT claude.ai:443 HTTP/1.1\r\n\r\n".into()).await;
            assert!(response.starts_with(b"HTTP/1.1 429"));
        }
        assert_eq!(accepted.load(Ordering::Relaxed), 5, "429 не повторяем");
        let u = &state.upstreams[0];
        assert!(u.healthy());
        assert!(!u.cooling());
        assert_eq!(u.fail.load(Ordering::Relaxed), 0);
        let errors = state.last_errors.lock().unwrap().clone();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].1.contains("лимит одновременных соединений"), "{errors:?}");
        let health: serde_json::Value = serde_json::from_str(&healthz_json(&state)).unwrap();
        assert_eq!(health["upstreams"][0]["busy"], 5);
        assert_eq!(health["upstreams"][0]["healthy"], true);
    }

    #[tokio::test]
    async fn silent_upstream_gives_502_and_unhealthy_only_after_a_streak() {
        let (addr, accepted) = scripted_proxy(vec![None; 6]).await;
        let state = Arc::new(test_state(
            RoutingPolicy::UpstreamOnly,
            vec![parse_upstream(&format!("http://{addr}")).unwrap()],
        ));
        let request = "CONNECT claude.ai:443 HTTP/1.1\r\n\r\n";
        let response = single_request(state.clone(), request.into()).await;
        assert!(response.starts_with(b"HTTP/1.1 502"));
        assert_eq!(accepted.load(Ordering::Relaxed), 2, "одна попытка + один повтор");
        assert!(state.upstreams[0].healthy(), "один сбой - ещё не «нездоров»");
        for _ in 0..2 {
            single_request(state.clone(), request.into()).await;
        }
        assert!(!state.upstreams[0].healthy());
        let health: serde_json::Value = serde_json::from_str(&healthz_json(&state)).unwrap();
        assert_eq!(health["upstreams"][0]["fail_streak"], 3);
    }

    #[test]
    fn upstream_file_skips_comments_and_bom() {
        let path = std::env::temp_dir().join(format!("clod-upstreams-{}.txt", std::process::id()));
        std::fs::write(&path, "\u{feff}# основной\nhttp://a:b@127.0.0.1:1\n\n  http://127.0.0.1:2  \n").unwrap();
        let args = parse_args_from(vec!["--upstream-file".into(), path.to_str().unwrap().into()]).unwrap();
        assert_eq!(args.upstreams, vec!["http://a:b@127.0.0.1:1", "http://127.0.0.1:2"]);
        std::fs::remove_file(path).unwrap();
        assert!(parse_args_from(vec!["--upstream-file".into(), "/nonexistent/clod".into()]).is_err());
    }

    #[test]
    fn host_matching_is_suffix_safe() {
        assert!(host_matches("api.anthropic.com", "anthropic.com"));
        assert!(host_matches("anthropic.com", "anthropic.com"));
        assert!(!host_matches("evilanthropic.com", "anthropic.com"));
        assert_eq!(normalize_host("Claude.AI."), "claude.ai");
    }

    #[test]
    fn wall_clock_formats_utc() {
        let t = wall_clock();
        assert_eq!(t.len(), 20, "{t}");
        assert!(t.starts_with("20") && t.ends_with('Z'));
    }

    #[test]
    fn log_rotates_only_past_the_limit() {
        let dir = std::env::temp_dir().join(format!("clod-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bridge.log");
        assert!(!logfile::rotate_if_needed(&path, 10).unwrap(), "нет файла - не ошибка");
        std::fs::write(&path, b"0123456789").unwrap();
        assert!(!logfile::rotate_if_needed(&path, 10).unwrap());
        std::fs::write(&path, b"0123456789ab").unwrap();
        assert!(logfile::rotate_if_needed(&path, 10).unwrap());
        assert!(!path.exists());
        let rotated = logfile::rotated_path(&path);
        assert_eq!(rotated.file_name().unwrap(), "bridge.log.1");
        assert_eq!(std::fs::read(&rotated).unwrap(), b"0123456789ab");
        // Вторая ротация затирает старую копию - на диске максимум 2 файла.
        std::fs::write(&path, b"new-content-xx").unwrap();
        assert!(logfile::rotate_if_needed(&path, 10).unwrap());
        assert_eq!(std::fs::read(&rotated).unwrap(), b"new-content-xx");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            parse_args_from(vec!["--upstream".into(), "http://127.0.0.1:1".into(), "--log".into(), "/x/b.log".into()])
                .unwrap()
                .log
                .as_deref(),
            Some("/x/b.log")
        );
    }

    /// Прогнать один SOCKS-диалог: клиент шлёт `script`, ответ читается до EOF.
    async fn socks_session(state: Arc<State>, script: Vec<u8>) -> Vec<u8> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (client, _) = listener.accept().await.unwrap();
            handle_socks(client, state, Arc::new(Semaphore::new(MAX_CONNECTIONS))).await;
        });
        let mut client = TcpStream::connect(addr).await.unwrap();
        client.write_all(&script).await.unwrap();
        let mut out = Vec::new();
        timeout(IO_WAIT, client.read_to_end(&mut out)).await.unwrap().unwrap();
        // Туннель живёт, пока открыты обе стороны - закрываем клиентскую.
        drop(client);
        timeout(IO_WAIT, server).await.unwrap().unwrap();
        out
    }

    fn socks_state(upstreams: Vec<Upstream>) -> State {
        let st = test_state(RoutingPolicy::Socks, upstreams);
        edit_rules(&st, |r| r.direct_domains = vec!["149.154.167.51".into()]); // правила SOCKS не касаются
        st
    }

    #[tokio::test]
    async fn socks_connect_goes_through_upstream_only() {
        let (addr, accepted) = scripted_proxy(vec![Some(
            b"HTTP/1.0 200 Connection established\r\n\r\nmtproto",
        )])
        .await;
        let state = Arc::new(socks_state(vec![parse_upstream(&format!("http://u:p@{addr}")).unwrap()]));
        // greeting(no-auth) + CONNECT 149.154.167.51:443 (IPv4)
        let mut script = vec![5, 1, 0, 5, 1, 0, 1, 149, 154, 167, 51];
        script.extend(443u16.to_be_bytes());
        let out = socks_session(state.clone(), script).await;
        assert_eq!(&out[..2], &[5, 0], "выбран метод без пароля");
        assert_eq!(&out[2..4], &[5, SOCKS_OK]);
        assert!(out.ends_with(b"mtproto"), "данные после «200» потеряны");
        assert_eq!(accepted.load(Ordering::Relaxed), 1);
        assert_eq!(state.via_upstream.load(Ordering::Relaxed), 1);
        assert_eq!(state.via_direct.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn socks_domain_target_uses_assigned_telegram_proxy() {
        let (addr, accepted) = scripted_proxy(vec![Some(b"HTTP/1.1 200 OK\r\n\r\n")]).await;
        let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let st = socks_state(vec![
            parse_upstream(&format!("http://{}", other.local_addr().unwrap())).unwrap(),
            parse_upstream(&format!("http://{addr}")).unwrap(),
        ]);
        edit_rules(&st, |r| r.assignments = vec![("telegram.org".into(), 1)]);
        let state = Arc::new(st);
        let mut script = vec![5, 1, 0, 5, 1, 0, 3, 12];
        script.extend(b"web.telegram");
        script.extend(443u16.to_be_bytes());
        let out = socks_session(state, script).await;
        assert_eq!(&out[2..4], &[5, SOCKS_OK]);
        assert_eq!(accepted.load(Ordering::Relaxed), 1);
        assert_no_connection(&other).await;
    }

    #[tokio::test]
    async fn socks_rejects_udp_auth_and_dead_upstream() {
        let (addr, _) = scripted_proxy(vec![]).await;
        let state = Arc::new(socks_state(vec![parse_upstream(&format!("http://{addr}")).unwrap()]));
        // UDP ASSOCIATE (cmd 3) - не поддерживаем.
        let out = socks_session(state.clone(), vec![5, 1, 0, 5, 3, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        assert_eq!(&out[2..4], &[5, SOCKS_COMMAND_NOT_SUPPORTED]);
        // Только логин/пароль (метод 2) - отказ 0xFF.
        let out = socks_session(state, vec![5, 1, 2]).await;
        assert_eq!(out, vec![5, 0xFF]);
        // Мёртвый upstream - host unreachable, никаких прямых соединений.
        let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        let state = Arc::new(socks_state(vec![parse_upstream(&format!("http://{dead_addr}")).unwrap()]));
        let mut script = vec![5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1];
        script.extend(443u16.to_be_bytes());
        let out = socks_session(state.clone(), script).await;
        assert_eq!(&out[2..4], &[5, SOCKS_HOST_UNREACHABLE]);
        assert_eq!(state.via_direct.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn socks_listen_is_loopback_only_and_can_be_disabled() {
        let parse = |v: &str| {
            parse_args_from(vec![
                "--upstream".into(),
                "http://127.0.0.1:1".into(),
                "--socks-listen".into(),
                v.into(),
            ])
        };
        assert_eq!(
            parse_args_from(vec!["--upstream".into(), "http://127.0.0.1:1".into()])
                .unwrap()
                .socks_listen
                .as_deref(),
            Some("127.0.0.1:8891")
        );
        assert!(parse("off").unwrap().socks_listen.is_none());
        assert!(parse("0.0.0.0:8891").is_err());
        assert!(parse("[::1]:8891").is_ok());
    }

    #[tokio::test]
    async fn pinned_listener_uses_only_its_upstream() {
        let (addr, accepted) = scripted_proxy(vec![Some(b"HTTP/1.1 200 Connection established\r\n\r\n")]).await;
        let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let st = test_state(
            RoutingPolicy::Fixed(1),
            vec![
                parse_upstream(&format!("http://{}", other.local_addr().unwrap())).unwrap(),
                parse_upstream(&format!("http://{addr}")).unwrap(),
            ],
        );
        // Ни правила, ни назначения не уводят закреплённый вход с его прокси.
        edit_rules(&st, |r| r.direct_domains = vec!["2ip.io".into()]);
        edit_rules(&st, |r| r.assignments = vec![("2ip.io".into(), 0)]);
        let response = single_request(Arc::new(st), "CONNECT 2ip.io:443 HTTP/1.1\r\n\r\n".into()).await;
        assert!(response.starts_with(b"HTTP/1.1 200"));
        assert_eq!(accepted.load(Ordering::Relaxed), 1);
        assert_no_connection(&other).await;
        // Индекс за пределами пула - отказ, а не другой прокси.
        let st = test_state(RoutingPolicy::Fixed(5), vec![parse_upstream("http://127.0.0.1:1").unwrap()]);
        let response = single_request(Arc::new(st), "CONNECT 2ip.io:443 HTTP/1.1\r\n\r\n".into()).await;
        assert!(response.starts_with(b"HTTP/1.1 502"));
    }

    #[test]
    fn pin_listen_args() {
        let a = parse_args_from(
            ["--upstream", "http://127.0.0.1:1", "--pin-listen", "127.0.0.1:8892=0", "--pin-listen", "127.0.0.1:8893=1"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        )
        .unwrap();
        assert_eq!(a.pin_listen, vec![("127.0.0.1:8892".into(), 0), ("127.0.0.1:8893".into(), 1)]);
        assert!(parse_args_from(["--upstream", "http://127.0.0.1:1", "--pin-listen", "0.0.0.0:8892=0"].iter().map(|s| s.to_string()).collect()).is_err());
    }

    // ─── Сайты пользователя ──────────────────────────────────────

    fn two_upstreams() -> Vec<Upstream> {
        vec![
            parse_upstream("http://127.0.0.1:1").unwrap(),
            parse_upstream("http://127.0.0.1:2").unwrap(),
        ]
    }

    fn sites_state(policy: RoutingPolicy, sites_json: &str) -> State {
        let st = test_state(policy, two_upstreams());
        st.sites.set(parse_sites(sites_json).unwrap());
        st
    }

    #[test]
    fn sites_parse_normalizes_and_orders() {
        let t = parse_sites(
            "\u{feff}{\"sites\":[{\"domains\":[\"YouTube.com.\",\"*.googlevideo.com\",\" \"],\"proxy\":1},\
             {\"domains\":[\"youtube.com\",\"m.youtube.com\"]}]}",
        )
        .unwrap();
        assert_eq!(
            t,
            vec![
                ("googlevideo.com".to_string(), Some(1)),
                ("m.youtube.com".to_string(), None),
                ("youtube.com".to_string(), None), // дубль: «Авто» раньше закреплённого
            ]
        );
        assert!(parse_sites("{bad").is_err());
        assert!(parse_sites("{}").unwrap().is_empty());
    }

    #[test]
    fn site_goes_upstream_even_in_smart_and_over_direct_domains() {
        let st = sites_state(RoutingPolicy::Rules, r#"{"sites":[{"domains":["example.invalid","yt.invalid"]}]}"#);
        // example.invalid в direct_domains, но сайт пользователя главнее.
        let (pin, route, site) = route_plan(&st, &st.rules.get(), "www.example.invalid");
        assert!(pin == Pin::None && route == Route::Upstream);
        assert_eq!(site.as_deref(), Some("example.invalid"));
        let (_, route, site) = route_plan(&st, &st.rules.get(), "other.invalid");
        assert!(route == Route::Direct && site.is_none());
        // Строгий и закреплённые входы сайтами не управляются.
        let strict = sites_state(RoutingPolicy::Fixed(1), r#"{"sites":[{"domains":["yt.invalid"],"proxy":0}]}"#);
        assert!(route_plan(&strict, &strict.rules.get(), "yt.invalid").0 == Pin::Pinned(1));
    }

    #[test]
    fn site_proxy_pin_is_strict() {
        let st = sites_state(
            RoutingPolicy::Sites,
            r#"{"sites":[{"domains":["yt.invalid"],"proxy":1},{"domains":["gone.invalid"],"proxy":7}]}"#,
        );
        assert!(route_plan(&st, &st.rules.get(), "a.yt.invalid").0 == Pin::Pinned(1));
        assert!(route_plan(&st, &st.rules.get(), "gone.invalid").0 == Pin::Broken, "прокси вне пула - отказ, не failover");
    }

    #[test]
    fn service_assignment_beats_site() {
        let st = sites_state(RoutingPolicy::Rules, r#"{"sites":[{"domains":["claude.ai"],"proxy":1}]}"#);
        edit_rules(&st, |r| r.assignments = vec![("claude.ai".into(), 0)]);
        let (pin, route, site) = route_plan(&st, &st.rules.get(), "claude.ai");
        assert!(pin == Pin::Pinned(0) && route == Route::Upstream && site.is_none());
    }

    #[test]
    fn sites_listener_is_smart_regardless_of_mode() {
        let st = sites_state(RoutingPolicy::Sites, r#"{"sites":[{"domains":["yt.invalid"]}]}"#);
        edit_rules(&st, |r| r.mode = Mode::All); // глобальный режим входу сайтов не указ
        assert!(route_plan(&st, &st.rules.get(), "unlisted.invalid").1 == Route::Direct);
        assert!(route_plan(&st, &st.rules.get(), "api.anthropic.com").1 == Route::Upstream);
        assert!(route_plan(&st, &st.rules.get(), "yt.invalid").1 == Route::Upstream);
    }

    #[test]
    fn sites_table_hot_reload() {
        let path = std::env::temp_dir().join(format!("clod-bridge-sites-test-{}.json", std::process::id()));
        let p = path.to_str().unwrap().to_string();
        assert!(load_sites(&p).unwrap().is_empty(), "нет файла - пустой список");
        std::fs::write(&path, r#"{"sites":[{"domains":["a.invalid"]}]}"#).unwrap();
        let st = test_state(RoutingPolicy::Rules, Vec::new());
        st.sites.set(load_sites(&p).unwrap());
        assert!(site_for(&st, "a.invalid").is_some());
        std::fs::write(&path, "{broken").unwrap();
        assert!(load_sites(&p).is_err(), "битый файл не подменяет таблицу");
        assert!(site_for(&st, "a.invalid").is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn seen_hosts_are_capped_and_filtered() {
        let mut st = test_state(RoutingPolicy::Sites, Vec::new());
        st.seen = Some(Mutex::new(std::collections::HashMap::new()));
        note_host(&st, "first.invalid", false, None);
        note_host(&st, "first.invalid", true, Some("first.invalid".into()));
        {
            let map = st.seen.as_ref().unwrap().lock().unwrap();
            let h = &map["first.invalid"];
            assert_eq!(h.count, 2);
            assert!(h.upstream);
        }
        for i in 0..SEEN_CAP + 5 {
            note_host(&st, &format!("h{i}.invalid"), false, None);
        }
        let len = st.seen.as_ref().unwrap().lock().unwrap().len();
        assert_eq!(len, SEEN_CAP);
        let v: serde_json::Value = serde_json::from_str(&hosts_json(&st, u64::MAX)).unwrap();
        assert!(v["hosts"].as_array().unwrap().is_empty(), "since в будущем - пусто");
        assert!(v["now_ms"].is_u64());
    }

    #[tokio::test]
    async fn hosts_endpoint_only_on_sites_listener() {
        let mut st = test_state(RoutingPolicy::Sites, Vec::new());
        st.seen = Some(Mutex::new(std::collections::HashMap::new()));
        note_host(&st, "seen.invalid", false, None);
        let out = single_request(Arc::new(st), "GET /hosts?since=0 HTTP/1.1\r\nHost: 127.0.0.1:8887\r\n\r\n".into()).await;
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("HTTP/1.1 200"), "{text}");
        assert!(text.contains("seen.invalid"));
        let plain = test_state(RoutingPolicy::Rules, Vec::new());
        let out = single_request(Arc::new(plain), "GET /hosts HTTP/1.1\r\nHost: 127.0.0.1:8887\r\n\r\n".into()).await;
        assert!(String::from_utf8_lossy(&out).starts_with("HTTP/1.1 404"));
    }

    #[tokio::test]
    async fn blocked_domains_are_refused_and_reloaded() {
        let dir = std::env::temp_dir().join(format!("clod-block-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let rules = dir.join("rules.json");
        std::fs::write(&rules, r#"{"mode":"smart","block_domains":["Blocked-Telemetry.invalid."]}"#).unwrap();
        let p = rules.to_string_lossy().to_string();
        let live = load_rules(Some(p.as_str()), 0);
        assert!(live.blocks("blocked-telemetry.invalid"));
        assert!(live.blocks("o1.ingest.blocked-telemetry.invalid"), "поддомены тоже");
        assert!(!live.blocks("notblocked-telemetry.invalid"));
        // PAC ведёт заблокированное в мост - иначе браузер пошёл бы напрямую.
        let sites = sites_state(RoutingPolicy::Sites, r#"{"sites":[]}"#);
        sites.rules.set(live.clone());
        let pac = pac_js(&sites, false);
        assert!(pac.contains("\"blocked-telemetry.invalid\""), "{pac}");
        let st = Arc::new(test_state(RoutingPolicy::Rules, Vec::new()));
        st.rules.set(live);
        for req in [
            "CONNECT o1.blocked-telemetry.invalid:443 HTTP/1.1\r\nHost: o1.blocked-telemetry.invalid:443\r\n\r\n",
            "POST http://blocked-telemetry.invalid/api HTTP/1.1\r\nHost: blocked-telemetry.invalid\r\nContent-Length: 0\r\n\r\n",
        ] {
            let out = single_request(st.clone(), req.into()).await;
            assert!(String::from_utf8_lossy(&out).starts_with("HTTP/1.1 403"), "{}", String::from_utf8_lossy(&out));
        }
        assert_eq!(st.total.load(Ordering::Relaxed), 0, "в статистику не идёт");
        // Битый файл - блок-лист прежний; без поля - пусто (тумблер выключен).
        assert!(reload_rules("{oops", &pool(0), &st.rules).is_err());
        assert!(st.rules.get().blocks("blocked-telemetry.invalid"));
        assert!(reload_rules(r#"{"mode":"smart"}"#, &pool(0), &st.rules).unwrap());
        assert!(!st.rules.get().blocks("blocked-telemetry.invalid"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bypass_dirs_are_normalized() {
        let b = parse_bypass(r#"{"sites":[],"bypass_apps":["C:/Users/U/AppData/Local/1browser","D:\\Apps\\X\\","",".."]}"#).unwrap();
        assert_eq!(b, vec![r"c:\users\u\appdata\local\1browser\", r"d:\apps\x\"]);
        assert!(parse_bypass(r#"{"sites":[]}"#).unwrap().is_empty(), "старый файл без поля");
    }

    #[test]
    fn supervisor_backs_off_on_quick_failures() {
        let s = Duration::from_secs;
        let quick = s(1);
        let mut prev = None;
        let mut got = Vec::new();
        for _ in 0..8 {
            let d = next_restart_delay(prev, quick);
            got.push(d.as_secs());
            prev = Some(d);
        }
        assert_eq!(got, [5, 10, 20, 40, 80, 120, 120, 120]);
        // Проработал долго и упал - снова 5 с, а следующий быстрый отказ - 10.
        assert_eq!(next_restart_delay(Some(s(120)), s(31)), s(5));
        assert_eq!(next_restart_delay(Some(s(5)), quick), s(10));
        assert_eq!(next_restart_delay(Some(s(120)), s(29)), s(120));
    }

    #[test]
    fn old_snapshot_does_not_cover_new_connection() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_millis(5);
        assert!(!snapshot_covers(t0, t1), "снимок до соединения - перечитать");
        assert!(snapshot_covers(t1, t0));
        assert!(snapshot_covers(t0, t0));
    }

    /// Снимок таблицы, снятый для первого соединения, не мешает узнать
    /// второе, открытое позже: старый снимок перечитывается.
    #[cfg(windows)]
    #[tokio::test]
    async fn later_connection_is_found_after_cached_snapshot() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let our = listener.local_addr().unwrap().port();
        let a = TcpStream::connect(("127.0.0.1", our)).await.unwrap();
        let _a_srv = listener.accept().await.unwrap();
        assert!(procmap::client_exe(a.local_addr().unwrap().port(), our, Instant::now()).is_some());
        let b = TcpStream::connect(("127.0.0.1", our)).await.unwrap();
        let _b_srv = listener.accept().await.unwrap();
        let me = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
        assert_eq!(procmap::client_exe(b.local_addr().unwrap().port(), our, Instant::now()), Some(me));
    }

    /// Мост узнаёт программу по соединению: тест подключается сам к себе.
    #[cfg(windows)]
    #[tokio::test]
    async fn bypassed_app_is_recognized_by_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let our = listener.local_addr().unwrap().port();
        let client = TcpStream::connect(("127.0.0.1", our)).await.unwrap();
        let (server_side, _) = listener.accept().await.unwrap();
        let exe = procmap::client_exe(client.local_addr().unwrap().port(), our, Instant::now()).expect("владелец соединения");
        let me = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
        assert_eq!(exe, me);

        let mut st = test_state(RoutingPolicy::Sites, Vec::new());
        assert!(!client_bypassed(&st, &server_side).await, "список пуст");
        let dir = std::path::Path::new(&me).parent().unwrap().to_string_lossy().to_string();
        st.sites.set_bypass(vec![norm_dir(&dir)]);
        assert!(client_bypassed(&st, &server_side).await);
        st.routing_policy = RoutingPolicy::Rules;
        assert!(!client_bypassed(&st, &server_side).await, "только вход сайтов");
    }

    #[tokio::test]
    async fn hosts_reset_starts_a_clean_recording() {
        let mut st = test_state(RoutingPolicy::Sites, Vec::new());
        st.seen = Some(Mutex::new(std::collections::HashMap::new()));
        note_host(&st, "old.invalid", false, None);
        let st = Arc::new(st);
        let out = single_request(
            st.clone(),
            "GET /hosts?reset=1&since=0 HTTP/1.1\r\nHost: 127.0.0.1:8887\r\nX-Clod-Helper: 1\r\n\r\n".into(),
        )
        .await;
        assert!(!String::from_utf8_lossy(&out).contains("old.invalid"));
        assert!(st.seen.as_ref().unwrap().lock().unwrap().is_empty());
    }

    /// Чужая страница (<img src="http://127.0.0.1:8887/hosts?reset=1">) шлёт
    /// тот же запрос, но без заголовка программы: запись не стирается.
    #[tokio::test]
    async fn hosts_reset_needs_the_app_header() {
        let mut st = test_state(RoutingPolicy::Sites, Vec::new());
        st.seen = Some(Mutex::new(std::collections::HashMap::new()));
        note_host(&st, "kept.invalid", false, None);
        let st = Arc::new(st);
        for head in [
            "GET /hosts?reset=1&since=0 HTTP/1.1\r\nHost: 127.0.0.1:8887\r\n\r\n",
            "GET /hosts?reset=1&since=0 HTTP/1.1\r\nHost: 127.0.0.1:8887\r\nX-Clod-Helper: 0\r\n\r\n",
        ] {
            let out = single_request(st.clone(), head.into()).await;
            assert!(String::from_utf8_lossy(&out).contains("kept.invalid"), "{head}");
        }
        assert_eq!(st.seen.as_ref().unwrap().lock().unwrap().len(), 1);
    }

    #[test]
    fn pac_lists_exactly_what_goes_through_proxy() {
        let mut st = sites_state(RoutingPolicy::Sites, r#"{"sites":[{"domains":["yt.invalid"]}]}"#);
        st.listen = "127.0.0.1:8887".into();
        edit_rules(&st, |r| r.assignments = vec![("pinned.invalid".into(), 0)]);
        let pac = pac_js(&st, false);
        for d in ["\"anthropic.com\"", "\"yt.invalid\"", "\"pinned.invalid\""] {
            assert!(pac.contains(d), "{d} в PAC:\n{pac}");
        }
        assert!(!pac.contains("example.invalid"), "direct-домены в PAC не нужны");
        assert!(pac.contains("\"PROXY 127.0.0.1:8887\""));
        assert!(!pac.contains("; DIRECT"), "без фолбэка: упавший мост не раскрывает IP");
        assert!(pac.contains("[\"149.154.160.0\",\"255.255.240.0\"]"), "сети Telegram /20");
        // IPv6-сети - отдельным списком N6 в виде «адрес/длина», а в N
        // по-прежнему только IPv4: N так же читает расширение браузера.
        assert!(pac.contains("var N6 = [\"2607:6bc0::/48\",\"2001:b28:f23d::/48\","), "{pac}");
        assert!(pac.contains(",\"2a0a:f280::/32\"];"), "{pac}");
        let n_line = pac.lines().find(|l| l.starts_with("var N = ")).unwrap();
        assert!(!n_line.contains(':'), "в N только IPv4: {n_line}");
        // «Подсмотреть»: весь трафик через вход сайтов, кроме локального.
        let all = pac_js(&st, true);
        assert!(all.contains("return \"PROXY 127.0.0.1:8887\";") && !all.contains("var D"));
        // Прокси, стоявший до нас (Zapret и т.п.), - путь для сайтов не из списка.
        let fb = pac_fallback("v=1&fb=http:127.0.0.1:1080,socks:127.0.0.1:988");
        assert_eq!(fb, "PROXY 127.0.0.1:1080; SOCKS5 127.0.0.1:988; SOCKS 127.0.0.1:988");
        let pac = pac_js_with(&st, false, &fb);
        assert!(pac.contains("return \"PROXY 127.0.0.1:1080; SOCKS5 127.0.0.1:988; SOCKS 127.0.0.1:988\";"));
        assert!(!pac.contains("return \"DIRECT\";\n}"));
        assert!(pac.contains("\"PROXY 127.0.0.1:8887\""), "сайты из списка - по-прежнему в мост");
    }

    #[test]
    fn pac_fallback_rejects_junk() {
        assert_eq!(pac_fallback("v=1"), "DIRECT");
        assert_eq!(pac_fallback("fb="), "DIRECT");
        assert_eq!(pac_fallback("fb=http:a\";alert(1):80"), "DIRECT");
        assert_eq!(pac_fallback("fb=ftp:1.2.3.4:21,http:1.2.3.4:0,http:1.2.3.4:x"), "DIRECT");
        assert_eq!(pac_fallback("fb=socks:[::1]:988"), "SOCKS5 [::1]:988; SOCKS [::1]:988");
    }

    #[tokio::test]
    async fn pac_endpoint_uses_fallback() {
        let st = sites_state(RoutingPolicy::Sites, r#"{"sites":[{"domains":["yt.invalid"]}]}"#);
        let out =
            single_request(Arc::new(st), "GET /proxy.pac?v=3&fb=socks:127.0.0.1:988 HTTP/1.1\r\nHost: 127.0.0.1:8887\r\n\r\n".into()).await;
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("return \"SOCKS5 127.0.0.1:988; SOCKS 127.0.0.1:988\";"), "{text}");
    }

    #[tokio::test]
    async fn pac_endpoint_only_on_sites_listener() {
        let st = sites_state(RoutingPolicy::Sites, r#"{"sites":[{"domains":["yt.invalid"]}]}"#);
        let out = single_request(Arc::new(st), "GET /proxy.pac?v=3 HTTP/1.1\r\nHost: 127.0.0.1:8887\r\n\r\n".into()).await;
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("HTTP/1.1 200"), "{text}");
        assert!(text.contains("application/x-ns-proxy-autoconfig") && text.contains("yt.invalid"));
        let plain = test_state(RoutingPolicy::Rules, Vec::new());
        let out = single_request(Arc::new(plain), "GET /proxy.pac HTTP/1.1\r\nHost: 127.0.0.1:8887\r\n\r\n".into()).await;
        assert!(String::from_utf8_lossy(&out).starts_with("HTTP/1.1 404"));
    }

    /// PAC в настоящем движке JavaScript решает так же, как мост: имена с
    /// точкой в конце, IPv6-сети сервисов, «127.*» - только как адрес. Node
    /// есть у разработчика и в сборке; нет его - проверка пропускается.
    #[test]
    fn pac_script_routes_like_bridge_in_js() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        // Стандартные функции PAC, как в браузерах. DNS не нужен: в isInNet
        // сценарий моста передаёт только адреса. isPlainHostName - как в Chrome
        // и Firefox: адрес IPv6 (без точек, но с двоеточием) - не имя без домена.
        const PAC_STD: &str = "function dnsDomainIs(h, d) { return h.length >= d.length && h.substring(h.length - d.length) === d; }\n\
             function isInNet(ip, net, mask) {\n  \
             var n = function (a) { return a.split('.').reduce(function (s, x) { return s * 256 + +x; }, 0); };\n  \
             var m = n(mask);\n  return ((n(ip) & m) >>> 0) === ((n(net) & m) >>> 0);\n}\n";
        const PLAIN_CHROME: &str = "function isPlainHostName(h) { return h.indexOf('.') < 0 && h.indexOf(':') < 0; }\n";
        // Движок попроще смотрит только на точки и IPv6 считает именем без домена.
        const PLAIN_DOTS: &str = "function isPlainHostName(h) { return h.indexOf('.') < 0; }\n";
        let run = |plain: &str, pac: String, cases: &[(&str, &str)]| -> Option<Vec<String>> {
            let hosts: Vec<&str> = cases.iter().map(|c| c.0).collect();
            let script = format!(
                "{plain}{PAC_STD}{pac}\nconsole.log(JSON.stringify({}.map(function (h) {{ return FindProxyForURL('http://' + h + '/', h); }})));\n",
                serde_json::to_string(&hosts).unwrap()
            );
            let mut node = Command::new("node");
            node.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
            // Без окна консоли: тесты идут, пока человек работает за компьютером.
            #[cfg(windows)]
            std::os::windows::process::CommandExt::creation_flags(&mut node, 0x0800_0000);
            let mut child = node.spawn().ok()?;
            child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "node: {}", String::from_utf8_lossy(&out.stderr));
            Some(serde_json::from_slice(&out.stdout).unwrap())
        };
        let mut st = sites_state(RoutingPolicy::Sites, r#"{"sites":[{"domains":["yt.invalid"]}]}"#);
        st.listen = "127.0.0.1:8887".into();
        let (p, fb) = ("PROXY 127.0.0.1:8887", "SOCKS5 127.0.0.1:988");
        let cases: &[(&str, &str)] = &[
            ("api.anthropic.com", p),
            ("Anthropic.COM.", p),
            ("api.anthropic.com.", p),
            ("www.yt.invalid.", p),
            ("127.yt.invalid", p),
            ("notanthropic.com", fb),
            ("example.org.", fb),
            ("160.79.104.10", p),
            ("160.79.112.1", fb),
            ("2607:6bc0::10", p),
            ("[2607:6bc0::10]", p),
            ("2001:b28:f23d:f001::a", p),
            ("2a0a:f280:1::1", p),
            ("2607:6bc1::1", fb),
            ("fe80::1", fb),
            ("::1", "DIRECT"),
            ("[::1]", "DIRECT"),
            ("localhost.", "DIRECT"),
            ("127.0.0.1", "DIRECT"),
            ("intranet", "DIRECT"),
        ];
        // «Подсмотреть»: всё в мост, кроме своего компьютера.
        let all: &[(&str, &str)] = &[
            ("example.org", p),
            ("2607:6bc1::1", p),
            ("localhost.", "DIRECT"),
            ("127.0.0.1", "DIRECT"),
            ("::1", "DIRECT"),
            ("[::1]", "DIRECT"),
            ("intranet", "DIRECT"),
        ];
        // Решения не зависят от того, как движок понимает isPlainHostName.
        for plain in [PLAIN_CHROME, PLAIN_DOTS] {
            for (pac, cases) in [(pac_js_with(&st, false, fb), cases), (pac_js_with(&st, true, fb), all)] {
                let Some(got) = run(plain, pac, cases) else {
                    eprintln!("node не найден - проверка PAC в движке JS пропущена");
                    return;
                };
                assert_eq!(got.len(), cases.len());
                for ((host, want), got) in cases.iter().zip(&got) {
                    assert_eq!(got, want, "{host} ({plain})");
                }
            }
        }
    }

    /// Имя с точкой в конце («claude.ai.») - тот же сайт: мост ведёт его
    /// через прокси, как и без точки, и в CONNECT, и в обычном HTTP.
    #[tokio::test]
    async fn trailing_dot_names_follow_the_lists() {
        for (policy, request) in [
            (RoutingPolicy::Rules, "CONNECT API.ai.invalid.:443 HTTP/1.1\r\nHost: API.ai.invalid.:443\r\n\r\n"),
            (RoutingPolicy::Rules, "GET http://ai.invalid./x HTTP/1.1\r\nHost: ai.invalid.\r\n\r\n"),
            (RoutingPolicy::Sites, "CONNECT www.yt.invalid.:443 HTTP/1.1\r\nHost: www.yt.invalid.:443\r\n\r\n"),
        ] {
            let (addr, accepted) =
                scripted_proxy(vec![Some(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nup")]).await;
            let st = test_state(policy, vec![parse_upstream(&format!("http://{addr}")).unwrap()]);
            edit_rules(&st, |r| r.proxy_domains = vec!["ai.invalid".into()]);
            st.sites.set(parse_sites(r#"{"sites":[{"domains":["yt.invalid"]}]}"#).unwrap());
            let st = Arc::new(st);
            let out = single_request(st.clone(), request.into()).await;
            let text = String::from_utf8_lossy(&out);
            assert!(text.ends_with("up"), "{request}: {text}");
            assert_eq!(accepted.load(Ordering::Relaxed), 1, "{request}");
            assert_eq!(st.via_direct.load(Ordering::Relaxed), 0, "{request}");
        }
    }

    #[test]
    fn loopback_authority_is_strict() {
        for ok in ["127.0.0.1:8887", "127.0.0.1", "localhost:8890", "LocalHost", "localhost.", "[::1]:8887", "[::1]", "127.0.0.2:8887"] {
            assert!(is_loopback_authority(ok), "{ok}");
        }
        for bad in [
            "",
            "evil.example:8887",
            "127.0.0.1.evil.example",
            "localhost.evil.example:8887",
            "evil.localhost:8887",
            "[::1]x",
            "[::1]:x",
            "localhost:abc",
            "0.0.0.0:8887",
            "192.168.1.5:8887",
            "::1",
            "[2607:6bc0::1]:8887",
        ] {
            assert!(!is_loopback_authority(bad), "{bad}");
        }
        assert!(local_host_allowed(b"GET /healthz HTTP/1.1\r\n\r\n"), "без Host");
        assert!(local_host_allowed(b"GET /healthz HTTP/1.1\r\nhOsT:  localhost:8887 \r\nX-Host: evil.example\r\n\r\n"));
        assert!(local_host_allowed(b"POST /x HTTP/1.1\r\nHost: localhost\r\n\r\nHost: evil.example"), "после пустой строки - тело");
        assert!(!local_host_allowed(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nHost: evil.example\r\n\r\n"));
    }

    /// Перепривязка DNS: страница чужого сайта, имя которого вдруг указало на
    /// 127.0.0.1, не читает ни состояние моста, ни адреса сайтов, ни PAC.
    /// Программа, расширение браузера и Windows (адрес 127.0.0.1) - читают.
    #[tokio::test]
    async fn local_endpoints_answer_only_to_loopback_host() {
        let mut st = sites_state(RoutingPolicy::Sites, r#"{"sites":[{"domains":["yt.invalid"]}]}"#);
        st.seen = Some(Mutex::new(std::collections::HashMap::new()));
        note_host(&st, "seen.invalid", false, None);
        let st = Arc::new(st);
        for path in ["/healthz", "/hosts?since=0", "/proxy.pac", "/nope"] {
            for host in ["evil.example:8887", "evil.example", "127.0.0.1.evil.example:8887", "localhost.evil.example", ""] {
                let out = single_request(st.clone(), format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n")).await;
                let text = String::from_utf8_lossy(&out);
                assert!(text.starts_with("HTTP/1.1 403"), "{path} {host}: {text}");
                assert!(!text.contains("yt.invalid") && !text.contains("seen.invalid") && !text.contains("clod-bridge"));
            }
        }
        for host in ["127.0.0.1:8887", "localhost:8887", "LOCALHOST", "127.0.0.1", "[::1]:8887"] {
            let out = single_request(st.clone(), format!("GET /hosts?since=0 HTTP/1.1\r\nHost: {host}\r\n\r\n")).await;
            let text = String::from_utf8_lossy(&out);
            assert!(text.starts_with("HTTP/1.1 200") && text.contains("seen.invalid"), "{host}: {text}");
        }
        let out = single_request(st.clone(), "GET /healthz HTTP/1.0\r\n\r\n".into()).await;
        assert!(out.starts_with(b"HTTP/1.1 200"), "без Host пишут не браузеры");
        let pac = single_request(st.clone(), "GET /proxy.pac HTTP/1.1\r\nHost: 127.0.0.1:8887\r\n\r\n".into()).await;
        let pac = String::from_utf8_lossy(&pac);
        assert!(pac.starts_with("HTTP/1.1 200") && pac.contains("X-Content-Type-Options: nosniff\r\n"), "{pac}");
    }

    #[test]
    fn sites_args() {
        let a = parse_args_from(
            ["--upstream", "http://127.0.0.1:1", "--sites", "s.json", "--sites-listen", "127.0.0.1:8887"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        )
        .unwrap();
        assert_eq!((a.sites.as_deref(), a.sites_listen.as_deref()), (Some("s.json"), Some("127.0.0.1:8887")));
        assert!(parse_args_from(["--upstream", "http://127.0.0.1:1", "--sites-listen", "0.0.0.0:8887"].iter().map(|s| s.to_string()).collect()).is_err());
    }

    #[tokio::test]
    async fn tunnel_counts_bytes_in_both_directions_while_open() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut client_app, mut client_side) = tokio::io::duplex(1024);
        let (mut server_app, mut server_side) = tokio::io::duplex(1024);
        let bytes = std::sync::Arc::new(AtomicU64::new(0));
        let counter = bytes.clone();
        let task = tokio::spawn(async move { tunnel(&mut client_side, &mut server_side, &counter).await });
        client_app.write_all(b"hello").await.unwrap();
        let mut buf = [0u8; 5];
        server_app.read_exact(&mut buf).await.unwrap();
        server_app.write_all(b"world!!").await.unwrap();
        let mut buf2 = [0u8; 7];
        client_app.read_exact(&mut buf2).await.unwrap();
        // Соединение ещё открыто, а счётчик уже вырос.
        assert_eq!(bytes.load(Ordering::Relaxed), 12);
        assert!(!task.is_finished());
        drop(client_app);
        drop(server_app);
        let _ = task.await;
    }

    // ─── Правила на лету ─────────────────────────────────────────

    /// Отпечаток - общий с программой (bridge_rules::digest): FNV-1a, 64 бита.
    #[test]
    fn rules_digest_is_fnv1a64() {
        assert_eq!(rules_digest(""), "cbf29ce484222325");
        assert_eq!(rules_digest("a"), "af63dc4c8601ec8c");
        assert_eq!(rules_digest("foobar"), "85944171f73967e8");
    }

    /// Входы собираются так же, как в main(): от общего через sibling. У всех
    /// входов (строгий 8890, SOCKS 8891, закреплённые 8892+, сайтов 8889) -
    /// тот же объект правил, сайтов и прокси, что у общего.
    #[test]
    fn every_listener_shares_rules_sites_and_proxies() {
        let main = test_state(RoutingPolicy::Rules, two_upstreams());
        for policy in [
            RoutingPolicy::UpstreamOnly,
            RoutingPolicy::Socks,
            RoutingPolicy::Fixed(0),
            RoutingPolicy::Fixed(1),
            RoutingPolicy::Sites,
        ] {
            let st = main.sibling("127.0.0.1:0".into(), policy);
            assert!(st.routing_policy == policy);
            assert!(Arc::ptr_eq(&st.rules, &main.rules), "{}", policy.as_str());
            assert!(Arc::ptr_eq(&st.sites, &main.sites));
            assert!(Arc::ptr_eq(&st.upstreams, &main.upstreams));
            assert_eq!(st.seen.is_some(), policy == RoutingPolicy::Sites, "«Подсмотреть» - только у входа сайтов");
        }
    }

    /// Добавили программу (WhatsApp): её домены, прокси, резервы и блокировка
    /// сразу действуют на всех входах, без перезапуска; Claude остаётся на
    /// своём прокси. Тот же текст ничего не меняет, битый - оставляет прежние
    /// правила, смену режима мост на ходу не применяет.
    #[tokio::test]
    async fn rules_reload_applies_to_all_listeners() {
        let before = r#"{"mode":"smart","assignments":{"claude.ai":1}}"#;
        let after = r#"{"mode":"smart","proxy_domains":["whatsapp.net"],"assignments":{"claude.ai":1,"whatsapp.net":0},"fallbacks":{"0":[1]},"block_domains":["blocked.invalid"]}"#;
        let main = test_state(RoutingPolicy::Rules, two_upstreams());
        main.rules.set(parse_rules(before, 2).unwrap());
        let shared = main.rules.clone();
        let sites = main.sibling("127.0.0.1:0".into(), RoutingPolicy::Sites);
        let strict = main.sibling("127.0.0.1:0".into(), RoutingPolicy::UpstreamOnly);
        let socks = Arc::new(main.sibling("127.0.0.1:0".into(), RoutingPolicy::Socks));
        let pinned = Arc::new(main.sibling("127.0.0.1:0".into(), RoutingPolicy::Fixed(1)));
        let media = "media-fra3-1.cdn.whatsapp.net";
        assert!(route_plan(&main, &main.rules.get(), media) == (Pin::None, Route::Direct, None));
        assert!(strict_upstream(&strict, &strict.rules.get()) == Pin::Pinned(1));

        assert_eq!(reload_rules(after, &pool(2), &shared), Ok(true));
        assert!(route_plan(&main, &main.rules.get(), media) == (Pin::Pinned(0), Route::Upstream, None));
        assert!(route_plan(&sites, &sites.rules.get(), "mmg.whatsapp.net").0 == Pin::Pinned(0));
        assert!(pac_js(&sites, false).contains("\"whatsapp.net\""));
        assert!(strict_upstream(&strict, &strict.rules.get()) == Pin::Pinned(1), "Claude на своём прокси");
        // SOCKS (Telegram на основном прокси) берёт резервы основного из новых правил.
        assert!(socks_upstream(&socks, &socks.rules.get()) == Pin::Pinned(0));
        assert_eq!(socks.rules.get().fallbacks.backups(0), [1]);
        let digest = rules_digest(after);
        let health: serde_json::Value = serde_json::from_str(&healthz_json(&main)).unwrap();
        assert_eq!(health["rules_digest"], digest.as_str());
        assert_eq!(health["upstreams"][0]["backups"], serde_json::json!([1]));
        // Новая блокировка - на SOCKS и закреплённом входе тоже.
        let mut script = vec![5, 1, 0, 5, 1, 0, 3, 15];
        script.extend(b"blocked.invalid");
        script.extend(443u16.to_be_bytes());
        let out = socks_session(socks.clone(), script).await;
        assert_eq!(&out[2..4], &[5, SOCKS_CONNECTION_REFUSED]);
        let response = single_request(pinned, "CONNECT blocked.invalid:443 HTTP/1.1\r\n\r\n".into()).await;
        assert!(response.starts_with(b"HTTP/1.1 403"));

        assert_eq!(reload_rules(after, &pool(2), &shared), Ok(false), "тот же текст");
        assert!(matches!(reload_rules("{oops", &pool(2), &shared), Err(Reject::Broken(_))));
        assert_eq!(shared.get().digest.as_deref(), Some(digest.as_str()), "битый файл - прежние правила");

        // Режим на ходу не меняется: применит перезапуск.
        let all = r#"{"mode":"all","proxy_domains":["whatsapp.net"],"assignments":{"claude.ai":1,"whatsapp.net":0}}"#;
        assert!(matches!(reload_rules(all, &pool(2), &shared), Err(Reject::Later(_))));
        assert!(route_plan(&main, &main.rules.get(), "example.org").1 == Route::Direct);
        assert_eq!(shared.get().digest.as_deref(), Some(digest.as_str()));
        // Убрали программу - её адреса снова напрямую.
        assert_eq!(reload_rules(before, &pool(2), &shared), Ok(true));
        assert!(route_plan(&main, &main.rules.get(), media) == (Pin::None, Route::Direct, None));
    }

    /// На ходу мост не меняет режим и прокси Claude и Telegram: старые
    /// соединения на прежнем прокси, новые на другом - два IP у одного
    /// сервиса. Прокси программы из магазина (WhatsApp) меняется на ходу.
    #[test]
    fn reload_leaves_mode_and_claude_telegram_proxy_to_restart() {
        let base = r#"{"mode":"smart","assignments":{"claude.ai":1,"anthropic.com":1,"whatsapp.net":0}}"#;
        let fresh = || LiveRules::new(parse_rules(base, 2).unwrap());
        for (text, what) in [
            (r#"{"mode":"all","assignments":{"claude.ai":1,"anthropic.com":1,"whatsapp.net":0}}"#, "режим"),
            (r#"{"mode":"smart","assignments":{"claude.ai":0,"anthropic.com":0,"whatsapp.net":0}}"#, "прокси Claude"),
            (r#"{"mode":"smart","assignments":{"whatsapp.net":0}}"#, "Claude ушёл на основной"),
            (r#"{"mode":"smart","assignments":{"claude.ai":1,"anthropic.com":1,"claude.com":0,"whatsapp.net":0}}"#, "claude.com"),
            (r#"{"mode":"smart","assignments":{"claude.ai":1,"anthropic.com":1,"telegram.org":1,"whatsapp.net":0}}"#, "Telegram"),
        ] {
            let live = fresh();
            assert!(matches!(reload_rules(text, &pool(2), &live), Err(Reject::Later(_))), "{what}");
            assert_eq!(live.get().digest.as_deref(), Some(rules_digest(base).as_str()), "{what}: прежние правила");
        }
        let live = fresh();
        let moved = r#"{"mode":"smart","assignments":{"claude.ai":1,"anthropic.com":1,"whatsapp.net":1},"block_domains":["x.invalid"]}"#;
        assert_eq!(reload_rules(moved, &pool(2), &live), Ok(true), "WhatsApp на другом прокси - на ходу");
        // Поддомен с тем же прокси - эффективный прокси Claude не меняется.
        let same = r#"{"mode":"smart","assignments":{"claude.ai":1,"anthropic.com":1,"api.anthropic.com":1,"whatsapp.net":1}}"#;
        assert_eq!(reload_rules(same, &pool(2), &live), Ok(true));
    }

    /// Файл читается целиком каждый раз: перезапись того же размера в тот же
    /// тик часов файла не теряется (по времени и размеру она невидима).
    #[test]
    fn rules_check_sees_same_size_rewrite() {
        let dir = std::env::temp_dir().join(format!("clod-rules-size-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bridge-rules.json");
        let p = path.to_string_lossy().to_string();
        let a = r#"{"mode":"smart","proxy_domains":["a.invalid"]}"#;
        let b = r#"{"mode":"smart","proxy_domains":["b.invalid"]}"#;
        assert_eq!(a.len(), b.len());
        std::fs::write(&path, a).unwrap();
        let live = LiveRules::new(load_rules(Some(p.as_str()), 2));
        let mut noted = None;
        assert_eq!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Same);
        let stamp = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::write(&path, b).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(stamp).unwrap();
        let m = std::fs::metadata(&path).unwrap();
        assert_eq!((m.modified().unwrap(), m.len()), (stamp, a.len() as u64), "для отметки файл тот же");
        assert_eq!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Applied);
        assert!(live.get().proxy_domains.iter().any(|d| d == "b.invalid"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Временная ошибка чтения (антивирус, блокировка) не оставляет старые
    /// правила до следующей записи: файл без изменений читается снова, как
    /// только откроется. Одна и та же беда в журнал - один раз.
    #[test]
    fn rules_check_retries_after_read_error() {
        let dir = std::env::temp_dir().join(format!("clod-rules-locked-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bridge-rules.json");
        let p = path.to_string_lossy().to_string();
        std::fs::write(&path, r#"{"mode":"smart"}"#).unwrap();
        let live = LiveRules::new(load_rules(Some(p.as_str()), 2));
        let mut noted = None;
        let next = r#"{"mode":"smart","proxy_domains":["whatsapp.net"]}"#;
        std::fs::write(&path, next).unwrap();
        let lock = lock_file(&path);
        if std::fs::read_to_string(&path).is_ok() {
            // Root на Unix читает и без прав - проверять нечего.
            drop(lock);
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        assert!(matches!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Broken(_)));
        assert_eq!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Same, "та же беда - без повтора");
        assert_eq!(live.get().digest.as_deref(), Some(rules_digest(r#"{"mode":"smart"}"#).as_str()));
        drop(lock);
        assert_eq!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Applied, "файл не менялся, но прочитан снова");
        assert_eq!(live.get().digest.as_deref(), Some(rules_digest(next).as_str()));
        // Битый текст - одна запись, затем тишина, пока файл тот же.
        std::fs::write(&path, "{oops").unwrap();
        assert!(matches!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Broken(_)));
        assert_eq!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Same);
        // Правила для другого списка прокси - ожидаемое, не ошибка.
        std::fs::write(&path, r#"{"mode":"smart","pool":"0123456789abcdef"}"#).unwrap();
        assert!(matches!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Later(_)));
        assert_eq!(check_rules(&p, &pool(2), &live, &mut noted), RulesCheck::Same);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Не дать читать файл, пока жив возвращённый замок.
    #[cfg(windows)]
    fn lock_file(path: &std::path::Path) -> impl Sized {
        use std::os::windows::fs::OpenOptionsExt;
        // Без общего доступа: чужое открытие файла - ошибка «занят другим процессом».
        std::fs::File::options().read(true).share_mode(0).open(path).unwrap()
    }

    #[cfg(unix)]
    fn lock_file(path: &std::path::Path) -> impl Sized {
        use std::os::unix::fs::PermissionsExt;
        struct Unlock(std::path::PathBuf);
        impl Drop for Unlock {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o644));
            }
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
        Unlock(path.to_path_buf())
    }

    /// Отпечаток списка прокси - без паролей и общий с программой
    /// (bridge_rules::pool_digest, те же контрольные значения).
    #[test]
    fn pool_digest_skips_passwords() {
        assert_eq!(pool_key("http://user:secret@10.0.0.1:8000"), "http://user@10.0.0.1:8000");
        assert_eq!(pool_key(" socks5://10.0.0.2:1080 "), "socks5://10.0.0.2:1080");
        assert_eq!(pool_key("http://u:p@ss@h.invalid:3"), "http://u@h.invalid:3");
        assert_eq!(pool_key("http://u@h.invalid:3"), "http://u@h.invalid:3");
        let list = ["http://user:secret@10.0.0.1:8000".to_string(), "socks5://10.0.0.2:1080".to_string()];
        assert_eq!(pool_digest(&list), "6a2799f19196b2c4");
        let other = ["http://user:other@10.0.0.1:8000".to_string(), "socks5://10.0.0.2:1080".to_string()];
        assert_eq!(pool_digest(&other), pool_digest(&list), "пароль не влияет");
        let swapped = [list[1].clone(), list[0].clone()];
        assert_ne!(pool_digest(&swapped), pool_digest(&list), "порядок влияет");
        assert_eq!(pool(2).digest, "6e17180042b04364");
    }

    /// Правила, составленные для другого списка прокси (его сменили, мост
    /// ещё не перезапущен), на ходу не применяются: «прокси №1» в них -
    /// другой прокси. Для своего списка и без отметки - применяются.
    #[test]
    fn reload_refuses_rules_for_another_proxy_list() {
        let live = LiveRules::new(parse_rules(r#"{"mode":"smart","assignments":{"claude.ai":1}}"#, 2).unwrap());
        let foreign = r#"{"mode":"smart","assignments":{"claude.ai":0},"pool":"0123456789abcdef"}"#;
        assert!(matches!(reload_rules(foreign, &pool(2), &live), Err(Reject::Later(_))), "ожидаемое, не ошибка");
        assert_eq!(live.get().assignments, vec![("claude.ai".to_string(), 1)], "прежние правила");
        let own = format!(r#"{{"mode":"smart","assignments":{{"claude.ai":1,"whatsapp.net":0}},"pool":"{}"}}"#, pool(2).digest);
        assert!(reload_rules(&own, &pool(2), &live).unwrap());
        assert_eq!(live.get().assignments.len(), 2);
        // При старте отметка не мешает: задача и файлы пишутся вместе.
        assert_eq!(parse_rules(foreign, 2).unwrap().assignments, vec![("claude.ai".to_string(), 0)]);
    }

    /// Мост без rules-файла не умеет подтвердить правила: rules_digest пуст,
    /// и программа применяет их перезапуском, как раньше.
    #[test]
    fn healthz_without_rules_file_has_empty_digest() {
        let st = test_state(RoutingPolicy::Rules, Vec::new());
        let health: serde_json::Value = serde_json::from_str(&healthz_json(&st)).unwrap();
        assert!(health.get("rules_digest").is_some_and(serde_json::Value::is_null));
        assert!(load_rules(None, 0).digest.is_none());
    }

    /// Перечитывание правил не рвёт открытое соединение: туннель, открытый по
    /// старым правилам, работает и после того, как новые отправили бы этот
    /// адрес другим путём (новое соединение туда уже не пускают).
    #[tokio::test]
    async fn open_tunnel_survives_rules_reload() {
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = origin.local_addr().unwrap();
        let echo = tokio::spawn(async move {
            let (mut s, _) = origin.accept().await.unwrap();
            let mut buf = [0u8; 64];
            loop {
                let n = s.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                s.write_all(&buf[..n]).await.unwrap();
            }
        });
        // 127.0.0.1 - в direct_domains: туннель идёт напрямую.
        let state = Arc::new(test_state(RoutingPolicy::Rules, Vec::new()));
        let bridge = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = bridge.local_addr().unwrap();
        tokio::spawn(serve_listener(bridge, state.clone(), Arc::new(Semaphore::new(MAX_CONNECTIONS))));
        let connect = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
        let mut client = TcpStream::connect(addr).await.unwrap();
        client.write_all(connect.as_bytes()).await.unwrap();
        let mut reply = [0u8; 39];
        timeout(IO_WAIT, client.read_exact(&mut reply)).await.unwrap().unwrap();
        assert!(reply.starts_with(b"HTTP/1.1 200"));
        let mut buf = [0u8; 3];
        client.write_all(b"one").await.unwrap();
        timeout(IO_WAIT, client.read_exact(&mut buf)).await.unwrap().unwrap();
        assert_eq!(&buf, b"one");

        // Новые правила: этот адрес - через прокси (а его в пуле нет).
        assert_eq!(reload_rules(r#"{"mode":"smart","proxy_domains":["127.0.0.1"]}"#, &pool(0), &state.rules), Ok(true));
        client.write_all(b"two").await.unwrap();
        timeout(IO_WAIT, client.read_exact(&mut buf)).await.unwrap().unwrap();
        assert_eq!(&buf, b"two", "открытый туннель жив");
        let fresh = single_request(state.clone(), connect).await;
        assert!(fresh.starts_with(b"HTTP/1.1 502"), "новое соединение - по новым правилам");
        drop(client);
        timeout(IO_WAIT, echo).await.unwrap().unwrap();
    }

    /// watch_rules подхватывает переписанный файл сам (как его пишет
    /// программа: временный файл и замена), без перезапуска.
    #[tokio::test]
    async fn watch_rules_picks_up_rewritten_file() {
        let dir = std::env::temp_dir().join(format!("clod-rules-watch-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bridge-rules.json");
        let first = r#"{"mode":"smart"}"#;
        std::fs::write(&path, first).unwrap();
        let p = path.to_string_lossy().to_string();
        let live = Arc::new(LiveRules::new(load_rules(Some(p.as_str()), 2)));
        let log = Arc::new(test_state(RoutingPolicy::Rules, Vec::new()));
        let watcher = tokio::spawn(watch_rules(p.clone(), live.clone(), pool(2), log));
        let second = r#"{"mode":"smart","proxy_domains":["whatsapp.net"],"assignments":{"whatsapp.net":1}}"#;
        let tmp = dir.join("bridge-rules.json.tmp");
        std::fs::write(&tmp, second).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        let want = rules_digest(second);
        let deadline = Instant::now() + Duration::from_secs(10);
        while live.get().digest.as_deref() != Some(want.as_str()) {
            assert!(Instant::now() < deadline, "мост не перечитал правила");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(live.get().assignments, vec![("whatsapp.net".to_string(), 1)]);
        watcher.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
