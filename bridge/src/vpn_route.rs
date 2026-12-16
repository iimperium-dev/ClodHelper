//! Запасной путь к прокси через VPN: каким путём идти к каждому прокси и
//! когда менять решение. Здесь только решения, без сети: подключается
//! attempt_upstream (main.rs), сокеты открывает bypass.
//!
//! Путь меняется только ДО прокси: последний в цепочке всё равно он, сайт
//! видит его адрес. Мимо прокси этот модуль не ходит.
//!
//! Настройка (включён ли запасной путь) живёт в снимке правил (Rules.vpn) и
//! меняется на лету вместе с ним. Глобальных переключателей здесь нет.
//!
//! Правила (на каждый прокси отдельно):
//! - сначала мимо VPN; путь не прошёл - один повтор через VPN;
//! - SWITCH_AFTER неудач мимо VPN подряд и удача через VPN - новые
//!   соединения сразу идут через VPN;
//! - отказ прокси (407, 403, отказ входа SOCKS) - не удача пути: через VPN
//!   он ничего не доказывает и переход не вызывает;
//! - молчание, когда прокси уже доказал путь (TLS, вход SOCKS), - беда сайта,
//!   а не пути: в счёт не идёт;
//! - пока идём через VPN, в фоне проверяем прямой путь; RETURN_AFTER удач
//!   подряд - возвращаемся;
//! - вернулись и скоро опять упало - следующие проверки реже;
//! - VPN пропал дольше GONE_GRACE, сменился VPN или сеть, компьютер проснулся,
//!   настройку выключили - всё с начала, сначала прямо;
//! - прямой путь невозможен (адрес fake-ip, VPN режет всё мимо себя) - идём
//!   через VPN сразу и говорим почему.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Работает ли запасной путь на этой системе. Linux - нет (нет таблицы
/// маршрутов и привязки к интерфейсу). Системы задаёт build.rs
/// (vpn_fallback_cfg) одной строкой: по тому же признаку собираются и
/// тесты запасного пути, поэтому выключенная система не ломает их.
pub const fn supported() -> bool {
    cfg!(vpn_fallback)
}

const SWITCH_AFTER: u32 = 2;
const RETURN_AFTER: u32 = 3;
/// Неудачи, между которыми прошло больше, подряд не считаем.
const FAIL_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Запасной путь тоже не помог - столько его не пробуем: иначе каждое
/// соединение ждало бы двойной таймаут.
const RETRY_COOLDOWN: Duration = Duration::from_secs(30);
const PROBE_GAP: Duration = Duration::from_secs(60);
const PROBE_GAP_MAX: Duration = Duration::from_secs(15 * 60);
/// Упало раньше этого срока после возврата - возвращались зря.
const RETURN_PROVEN: Duration = Duration::from_secs(10 * 60);
/// VPN пропал: столько ждём, что он вернётся (переподключение занимает
/// 2-5 с), прежде чем забыть решение. В паузе путей нет, соединения идут
/// как без запасного пути.
const GONE_GRACE: Duration = Duration::from_secs(30);
/// Молчание на CONNECT у HTTP-прокси бывает и из-за сайта: запасной путь
/// откладываем, только когда молчат столько разных сайтов подряд.
const SILENT_SITES: usize = 2;
/// Последних событий в /healthz.
const EVENTS_CAP: usize = 16;
/// Решение «через VPN» после перезапуска моста действует, если записано
/// не раньше этого.
const STORE_FRESH: Duration = Duration::from_secs(10 * 60);
/// Пока какой-то прокси идёт через VPN, запись обновляется так часто.
const STORE_REFRESH: Duration = Duration::from_secs(5 * 60);
/// Часы ушли вперёд больше, чем прошло между кругами, на столько - компьютер
/// спал.
const RESUME_JUMP: Duration = Duration::from_secs(60);

/// Коды стадий и причин: без текста ОС и адресов, программа сама решает,
/// что сказать человеку.
pub mod stage {
    pub const OK: &str = "ok";
    /// TCP до прокси не открылся.
    pub const TCP: &str = "tcp";
    /// TLS до прокси не прошёл.
    pub const TLS: &str = "tls";
    /// Приветствие или вход SOCKS не прошли.
    pub const SOCKS: &str = "socks";
    /// Прокси принял соединение и молчит.
    pub const SILENT: &str = "silent";
    /// Соединение закрыли до ответа.
    pub const CLOSED: &str = "closed";
    /// Прокси ответил отказом (407, 403, отказ SOCKS).
    pub const REFUSED: &str = "refused";
    /// На CONNECT пришёл редирект: так подменяет ответ провайдер или
    /// страница входа в сеть, настоящий прокси так не отвечает.
    pub const INTERCEPTED: &str = "intercepted";
    /// VPN не пускает мимо себя (kill switch).
    pub const VPN_BLOCKS_DIRECT: &str = "vpn_blocks_direct";
    pub const FAKE_IP: &str = "fake_ip";
    pub const CGNAT: &str = "cgnat";
    /// Фоновая проверка прямого пути прошла.
    pub const PROBE: &str = "probe";
    pub const VPN_GONE: &str = "vpn_gone";
    /// Сменились VPN или сеть.
    pub const NETWORK: &str = "network";
    /// Компьютер проснулся.
    pub const RESUME: &str = "resume";
    /// Настройку выключили.
    pub const OFF: &str = "off";
}

// ─── Состояние одного прокси ─────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    Direct,
    Tunnel,
}

impl Path {
    pub fn as_str(self) -> &'static str {
        match self {
            Path::Direct => "direct",
            Path::Tunnel => "vpn",
        }
    }

    fn other(self) -> Path {
        match self {
            Path::Direct => Path::Tunnel,
            Path::Tunnel => Path::Direct,
        }
    }
}

/// Итог попытки одним путём.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Путь прошёл: 2xx или 5xx на CONNECT (прокси жив, не дошёл до сайта),
    /// SOCKS прошёл вход, TLS-прокси принял запрос.
    Ok,
    /// Прокси ответил отказом: путь до него есть, но пускать он не стал.
    Refused,
    /// Путь не прошёл: стадия, на которой встал.
    Blocked(&'static str),
    /// Прокси уже доказал путь и потом замолчал: похоже, беда сайта.
    Site(&'static str),
    /// Прямой путь закрыла сама система (VPN с kill switch).
    Local,
}

impl Outcome {
    fn stage(self) -> &'static str {
        match self {
            Outcome::Ok => stage::OK,
            Outcome::Refused => stage::REFUSED,
            Outcome::Blocked(s) | Outcome::Site(s) => s,
            Outcome::Local => stage::VPN_BLOCKS_DIRECT,
        }
    }
}

/// Каким путём идти сейчас. `epoch` возвращается вместе с итогом: итог
/// попытки, начатой до смены пути или VPN, решения уже не меняет.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub epoch: u64,
    pub first: Path,
    pub second: Option<Path>,
}

/// Смена пути: откуда, куда и почему (код стадии).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switch {
    pub from: Path,
    pub to: Path,
    pub stage: &'static str,
}

/// Что дал отчёт о попытке.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Reported {
    pub switch: Option<Switch>,
    /// Через VPN прокси впервые отказал (пускает только с домашнего адреса?).
    pub refused: bool,
    /// Впервые не вышло ни так, ни так.
    pub via_failed: bool,
}

#[derive(Clone, Copy)]
struct Last {
    ok: bool,
    at: Instant,
    stage: &'static str,
}

struct Inner {
    /// Настройка, VPN и сеть: сменились - всё с начала.
    key: String,
    epoch: u64,
    /// Номер смены пути (для программы: сказать о каждой один раз).
    switch_id: u64,
    path: Path,
    fails: u32,
    last_fail: Option<Instant>,
    /// Стадия последней неудачи прямого пути - причина перехода.
    fail_stage: &'static str,
    probe_ok: u32,
    probe_gap: Duration,
    next_probe: Option<Instant>,
    returned: Option<Instant>,
    direct: Option<Last>,
    tunnel: Option<Last>,
    /// Когда можно снова пробовать запасной путь.
    retry_at: Option<Instant>,
    /// Последний раз не вышло ни так, ни так.
    via_failed: bool,
    /// Через VPN прокси отказал.
    via_refused: bool,
    /// Сайты, которые подряд молчали через запасной путь (M3).
    silent_sites: Vec<String>,
    /// Прямой путь невозможен по адресу прокси (fake_ip, cgnat).
    class: Option<&'static str>,
    /// VPN режет прямой путь (kill switch).
    blocks_direct: bool,
    /// Почему запасной путь к этому прокси не применим (ipv6).
    note: Option<&'static str>,
    /// VPN пропал в этот момент (ждём GONE_GRACE).
    gone_since: Option<Instant>,
    /// Последняя смена пути по часам (переживает сброс и перезапуск).
    switched_at: Option<SystemTime>,
    /// Решение «через VPN» взято из записи прошлого запуска моста.
    restored: bool,
}

impl Inner {
    fn new(key: String, epoch: u64, switch_id: u64, switched_at: Option<SystemTime>) -> Self {
        Inner {
            key,
            epoch,
            switch_id,
            path: Path::Direct,
            fails: 0,
            last_fail: None,
            fail_stage: stage::SILENT,
            probe_ok: 0,
            probe_gap: PROBE_GAP,
            next_probe: None,
            returned: None,
            direct: None,
            tunnel: None,
            retry_at: None,
            via_failed: false,
            via_refused: false,
            silent_sites: Vec::new(),
            class: None,
            blocks_direct: false,
            note: None,
            gone_since: None,
            switched_at,
            restored: false,
        }
    }

    /// То же состояние с нуля (сначала прямо). Был путь через VPN - это
    /// тоже смена пути.
    fn restart(&mut self, key: String, stage: &'static str, now: SystemTime) -> Option<Switch> {
        let was = self.path == Path::Tunnel;
        let at = if was { Some(now) } else { self.switched_at };
        *self = Inner::new(key, self.epoch + 1, self.switch_id + was as u64, at);
        was.then_some(Switch { from: Path::Tunnel, to: Path::Direct, stage })
    }

    fn switch(&mut self, to: Path, now: Instant, stage: &'static str) -> Switch {
        let from = self.path;
        self.path = to;
        self.epoch += 1;
        self.switch_id += 1;
        self.switched_at = Some(SystemTime::now());
        self.restored = false;
        self.fails = 0;
        self.last_fail = None;
        self.retry_at = None;
        self.via_failed = false;
        self.via_refused = false;
        self.silent_sites.clear();
        match to {
            Path::Direct => {
                self.next_probe = None;
                self.returned = Some(now);
                self.blocks_direct = false;
            }
            Path::Tunnel => {
                self.probe_ok = 0;
                self.probe_gap = match self.returned {
                    // VPN режет прямой путь: проверять его часто незачем.
                    _ if self.blocks_direct => PROBE_GAP_MAX,
                    Some(t) if now.saturating_duration_since(t) < RETURN_PROVEN => {
                        (self.probe_gap * 2).min(PROBE_GAP_MAX)
                    }
                    _ => PROBE_GAP,
                };
                self.next_probe = Some(now + self.probe_gap);
            }
        }
        Switch { from, to, stage }
    }

    /// Причина перехода на VPN.
    fn why_tunnel(&self) -> &'static str {
        self.class.unwrap_or(if self.blocks_direct { stage::VPN_BLOCKS_DIRECT } else { self.fail_stage })
    }

    /// Неудача текущего пути. Пачка одновременных соединений - одна неудача.
    fn count_fail(&mut self, started: Instant, now: Instant) {
        match self.last_fail {
            Some(t) if started <= t => return,
            Some(t) if now.saturating_duration_since(t) > FAIL_WINDOW => self.fails = 1,
            _ => self.fails += 1,
        }
        self.last_fail = Some(now);
    }
}

/// Решение прошлого запуска моста (см. Shared::load).
#[derive(Clone)]
struct Seed {
    /// URL прокси без пароля: вместе с меткой сети даёт id записи.
    owner: String,
    entries: Vec<Stored>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Stored {
    /// Отпечаток «прокси | сеть»: без адресов.
    pub id: String,
    /// Когда перешли на VPN (unix, с).
    pub at: u64,
    /// fake_ip, cgnat - если переход из-за адреса.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
}

#[derive(Default)]
pub struct Route {
    inner: Mutex<Inner>,
    seed: Mutex<Option<Seed>>,
}

impl Default for Inner {
    fn default() -> Self {
        Inner::new(String::new(), 0, 0, None)
    }
}

/// Отпечаток записи: прокси и сеть (метка без поколения настройки).
fn stored_id(owner: &str, key: &str) -> String {
    let net = key.split_once('|').map_or(key, |(_, net)| net);
    crate::rules_digest(&format!("{owner}|{net}"))
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn known_class(c: &str) -> Option<&'static str> {
    [stage::FAKE_IP, stage::CGNAT].into_iter().find(|k| *k == c)
}

impl Route {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Есть ли что помнить: прокси шёл к VPN хоть раз с этой настройкой.
    pub fn active(&self) -> bool {
        !self.lock().key.is_empty()
    }

    /// Сейчас через VPN.
    pub fn on_tunnel(&self) -> bool {
        self.lock().path == Path::Tunnel
    }

    /// Учесть текущий VPN и сеть. None - VPN нет: решение живёт ещё
    /// GONE_GRACE (короткое переподключение его не стирает). Другая метка -
    /// всё с начала. Some(смена) - шли через VPN, теперь прямо.
    pub fn sync(&self, key: Option<&str>, now: Instant) -> Option<Switch> {
        let mut s = self.lock();
        match key {
            None => {
                if s.key.is_empty() {
                    return None;
                }
                let since = *s.gone_since.get_or_insert(now);
                if now.saturating_duration_since(since) < GONE_GRACE {
                    return None;
                }
                s.restart(String::new(), stage::VPN_GONE, SystemTime::now())
            }
            Some(k) if k == s.key => {
                s.gone_since = None;
                None
            }
            Some(k) => {
                // С пустой метки путь всегда прямой: первая метка - не смена.
                let ch = s.restart(k.to_string(), stage::NETWORK, SystemTime::now());
                self.apply_seed(&mut s, now);
                ch
            }
        }
    }

    /// Сбросить решение (компьютер проснулся, настройку выключили).
    pub fn reset(&self, stage: &'static str) -> Option<Switch> {
        let mut s = self.lock();
        if s.key.is_empty() && s.path == Path::Direct {
            return None;
        }
        // Метку сети не держим: следующая попытка начнёт с прямого пути.
        s.restart(String::new(), stage, SystemTime::now())
    }

    /// Почему запасной путь не применим к этому прокси (ipv6) - для /healthz.
    pub fn note(&self, why: Option<&'static str>) {
        let mut s = self.lock();
        if s.note != why {
            s.note = why;
        }
    }

    /// Решение прошлого запуска: применится, когда мост увидит ту же сеть.
    pub fn seed(&self, owner: &str, entries: Vec<Stored>) {
        if entries.is_empty() {
            return;
        }
        *self.seed.lock().unwrap_or_else(|e| e.into_inner()) = Some(Seed { owner: owner.to_string(), entries });
    }

    fn apply_seed(&self, s: &mut Inner, now: Instant) {
        let Some(seed) = self.seed.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let id = stored_id(&seed.owner, &s.key);
        let Some(e) = seed.entries.iter().find(|e| e.id == id) else { return };
        s.path = Path::Tunnel;
        s.restored = true;
        s.class = e.class.as_deref().and_then(known_class);
        s.switched_at = Some(UNIX_EPOCH + Duration::from_secs(e.at));
        s.probe_gap = PROBE_GAP;
        s.next_probe = s.class.is_none().then_some(now + PROBE_GAP);
    }

    /// Что записать, чтобы решение пережило перезапуск моста: только путь
    /// через VPN (прямой - и так начало).
    pub fn stored(&self, owner: &str) -> Option<Stored> {
        let s = self.lock();
        (s.path == Path::Tunnel && !s.key.is_empty()).then(|| Stored {
            id: stored_id(owner, &s.key),
            at: s.switched_at.map(unix).unwrap_or(0),
            class: s.class.map(str::to_string),
        })
    }

    /// Каким путём пробовать. `class` - прямой путь невозможен по адресу
    /// прокси (fake_ip, cgnat): тогда только через VPN.
    pub fn plan(&self, key: &str, class: Option<&'static str>, now: Instant) -> (Plan, Option<Switch>) {
        let mut ch = self.sync(Some(key), now);
        let mut s = self.lock();
        if s.class != class {
            // Адрес прокси стал другим (VPN сменил DNS): прежний опыт не в счёт.
            let k = s.key.clone();
            ch = ch.or(s.restart(k, stage::NETWORK, SystemTime::now()));
            s.class = class;
        }
        let plan = if s.class.is_some() {
            Plan { epoch: s.epoch, first: Path::Tunnel, second: None }
        } else {
            let cooled = s.retry_at.is_none_or(|t| now >= t);
            Plan { epoch: s.epoch, first: s.path, second: cooled.then(|| s.path.other()) }
        };
        (plan, ch)
    }

    /// Итог попытки путём `path`. `host` - сайт соединения (для правила о
    /// молчащих сайтах).
    pub fn report(
        &self,
        epoch: u64,
        path: Path,
        started: Instant,
        outcome: Outcome,
        host: &str,
        now: Instant,
    ) -> Reported {
        let mut s = self.lock();
        let mut r = Reported::default();
        if s.epoch != epoch {
            return r;
        }
        if !matches!(outcome, Outcome::Site(_)) {
            let last = Some(Last { ok: outcome == Outcome::Ok, at: now, stage: outcome.stage() });
            match path {
                Path::Direct => s.direct = last,
                Path::Tunnel => s.tunnel = last,
            }
        }
        match (path, outcome) {
            (_, Outcome::Ok) => {
                s.via_failed = false;
                if path == Path::Tunnel {
                    s.via_refused = false;
                    s.silent_sites.clear();
                } else {
                    s.blocks_direct = false;
                }
            }
            (Path::Direct, Outcome::Local) => s.blocks_direct = true,
            (Path::Direct, Outcome::Blocked(st)) => s.fail_stage = st,
            _ => {}
        }
        // Адрес fake-ip: прямого пути нет, первая удача через VPN - переход.
        if s.class.is_some() {
            if path == Path::Tunnel && outcome == Outcome::Ok && s.path == Path::Direct {
                let why = s.why_tunnel();
                r.switch = Some(s.switch(Path::Tunnel, now, why));
            } else if path == Path::Tunnel && matches!(outcome, Outcome::Blocked(_) | Outcome::Refused) {
                r.via_failed = !s.via_failed;
                s.via_failed = true;
                if outcome == Outcome::Refused {
                    r.refused = !s.via_refused;
                    s.via_refused = true;
                }
            }
            return r;
        }
        match (s.path == path, outcome) {
            (true, Outcome::Ok) => {
                s.fails = 0;
                s.last_fail = None;
            }
            // Отказ и беда сайта путь не меняют ни в какую сторону.
            (true, Outcome::Refused | Outcome::Site(_)) => {}
            (true, Outcome::Blocked(_)) => s.count_fail(started, now),
            (true, Outcome::Local) => {
                // Прямого пути нет вовсе: ждать второй неудачи незачем.
                s.fails = s.fails.max(SWITCH_AFTER);
                s.last_fail = Some(now);
            }
            (false, Outcome::Ok) if s.fails >= SWITCH_AFTER => {
                let why = if path == Path::Tunnel { s.why_tunnel() } else { s.tunnel.map_or(stage::CLOSED, |l| l.stage) };
                r.switch = Some(s.switch(path, now, why));
            }
            (false, Outcome::Ok | Outcome::Site(_)) => {}
            (false, Outcome::Refused) => {
                s.retry_at = Some(now + RETRY_COOLDOWN);
                r.via_failed = !s.via_failed;
                s.via_failed = true;
                if path == Path::Tunnel {
                    r.refused = !s.via_refused;
                    s.via_refused = true;
                }
            }
            (false, Outcome::Blocked(_) | Outcome::Local) => {
                // Молчание на CONNECT у HTTP-прокси - может быть и сайт: ждём
                // второго молчащего сайта подряд.
                let counts = if outcome == Outcome::Blocked(stage::SILENT) {
                    if !s.silent_sites.iter().any(|h| h == host) {
                        s.silent_sites.push(host.to_string());
                    }
                    s.silent_sites.len() >= SILENT_SITES
                } else {
                    true
                };
                if counts {
                    s.silent_sites.clear();
                    s.retry_at = Some(now + RETRY_COOLDOWN);
                    r.via_failed = !s.via_failed;
                    s.via_failed = true;
                }
            }
        }
        r
    }

    /// Пора проверить прямой путь: epoch для probe_report. Следующая
    /// проверка сразу назначена, двух одновременно не будет.
    pub fn probe_due(&self, now: Instant) -> Option<u64> {
        let mut s = self.lock();
        if s.path != Path::Tunnel || s.class.is_some() || s.next_probe.is_none_or(|t| now < t) {
            return None;
        }
        s.next_probe = Some(now + s.probe_gap);
        Some(s.epoch)
    }

    /// Итог фоновой проверки прямого пути. Отказ прокси - не удача.
    pub fn probe_report(&self, epoch: u64, outcome: Outcome, now: Instant) -> Option<Switch> {
        let mut s = self.lock();
        if s.epoch != epoch || s.path != Path::Tunnel {
            return None;
        }
        s.direct = Some(Last { ok: outcome == Outcome::Ok, at: now, stage: outcome.stage() });
        if outcome == Outcome::Local {
            s.blocks_direct = true;
        }
        s.probe_ok = if outcome == Outcome::Ok { s.probe_ok + 1 } else { 0 };
        if s.probe_ok < RETURN_AFTER {
            return None;
        }
        Some(s.switch(Path::Direct, now, stage::PROBE))
    }

    /// Для /healthz. `on` - настройка включена и VPN есть; `excluded` - прокси
    /// в исключениях Happ.
    pub fn json(&self, on: bool, excluded: bool) -> serde_json::Value {
        let s = self.lock();
        let note = if on { s.note } else { None };
        let on = on && !s.key.is_empty();
        let show = |l: &Option<Last>| match l {
            Some(l) if on => serde_json::json!({
                "ok": l.ok, "age_sec": l.at.elapsed().as_secs(), "stage": l.stage,
            }),
            _ => serde_json::Value::Null,
        };
        let path = if on { s.path } else { Path::Direct };
        let unknown = if on {
            s.class.or(s.blocks_direct.then_some(stage::VPN_BLOCKS_DIRECT))
        } else {
            None
        };
        serde_json::json!({
            "path": path.as_str(),
            "switched": path == Path::Tunnel,
            "switch_id": s.switch_id,
            "since_sec": s.switched_at.and_then(|t| SystemTime::now().duration_since(t).ok()).map(|d| d.as_secs()),
            "restored": on && s.restored,
            "via_failed": on && s.via_failed,
            "via_refused": on && s.via_refused,
            "direct_unknown": unknown.or(note),
            "direct": show(&s.direct),
            "vpn": show(&s.tunnel),
            "excluded_in_happ": excluded,
        })
    }
}

// ─── Общее для процесса: журнал, круги, запись ───────────────────

struct Event {
    at: Instant,
    upstream: usize,
    from: Path,
    to: Path,
    stage: &'static str,
}

#[derive(Default)]
struct Journal {
    events: VecDeque<Event>,
    switches: u64,
    to_vpn: u64,
    to_direct: u64,
    via_failed: u64,
    tunnel_ok: u64,
    tunnel_fail: u64,
}

/// Общее для всех входов моста: последние смены путей, счётчики, фоновый
/// круг и запись решений на диск.
#[derive(Default)]
pub struct Shared {
    /// Фоновый круг route_loop запущен (только пока настройка включена).
    pub looping: AtomicBool,
    journal: Mutex<Journal>,
    /// Прошлый круг: монотонное время и часы - по разрыву видно сон.
    tick: Mutex<Option<(Instant, SystemTime)>>,
    /// Файл решений (рядом с файлом правил); None - не пишем.
    store: Option<PathBuf>,
    /// Когда писали. Замок держится и на время записи: две записи разом
    /// не смешают файл.
    saved: Mutex<Option<Instant>>,
    /// Путь сменился, а запись ещё не обновлена.
    dirty: AtomicBool,
}

impl Shared {
    pub fn new(store: Option<PathBuf>) -> Self {
        Shared { store, ..Default::default() }
    }

    fn journal(&self) -> std::sync::MutexGuard<'_, Journal> {
        self.journal.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Записать смену пути прокси №`upstream`.
    pub fn record(&self, upstream: usize, ch: Switch) {
        let mut j = self.journal();
        if j.events.len() >= EVENTS_CAP {
            j.events.pop_front();
        }
        j.events.push_back(Event { at: Instant::now(), upstream, from: ch.from, to: ch.to, stage: ch.stage });
        j.switches += 1;
        match ch.to {
            Path::Tunnel => j.to_vpn += 1,
            Path::Direct => j.to_direct += 1,
        }
    }

    /// Итог пути через VPN и «не вышло ни так, ни так» - в счётчики.
    pub fn count(&self, path: Path, outcome: Outcome, r: &Reported) {
        let mut j = self.journal();
        if path == Path::Tunnel {
            match outcome {
                Outcome::Ok => j.tunnel_ok += 1,
                Outcome::Blocked(_) | Outcome::Refused => j.tunnel_fail += 1,
                _ => {}
            }
        }
        if r.via_failed {
            j.via_failed += 1;
        }
    }

    pub fn events_json(&self) -> (serde_json::Value, serde_json::Value) {
        let j = self.journal();
        let events: Vec<serde_json::Value> = j
            .events
            .iter()
            .map(|e| {
                serde_json::json!({
                    "age_sec": e.at.elapsed().as_secs(),
                    "upstream": e.upstream,
                    "from": e.from.as_str(),
                    "to": e.to.as_str(),
                    "stage": e.stage,
                })
            })
            .collect();
        let stats = serde_json::json!({
            "switches": j.switches,
            "to_vpn": j.to_vpn,
            "to_direct": j.to_direct,
            "via_failed": j.via_failed,
            "tunnel_ok": j.tunnel_ok,
            "tunnel_fail": j.tunnel_fail,
        });
        (serde_json::Value::Array(events), stats)
    }

    /// Новый круг фоновой проверки. true - между кругами компьютер спал
    /// (часы ушли вперёд намного больше одного круга).
    pub fn note_tick(&self, now: Instant, wall: SystemTime, every: Duration) -> bool {
        let mut t = self.tick.lock().unwrap_or_else(|e| e.into_inner());
        let resumed = match *t {
            Some((_, prev)) => wall.duration_since(prev).is_ok_and(|d| d > every + RESUME_JUMP),
            None => false,
        };
        *t = Some((now, wall));
        resumed
    }

    /// Круг запускается заново: прошлый разрыв - не сон.
    pub fn forget_tick(&self) {
        *self.tick.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Путь сменился: записать на следующем круге.
    pub fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Пора записать: путь сменился или (`tunnel` - кто-то идёт через VPN)
    /// запись пора освежить, чтобы она не устарела к перезапуску.
    pub fn save_due(&self, now: Instant, tunnel: bool) -> bool {
        if self.store.is_none() {
            return false;
        }
        let dirty = self.dirty.swap(false, Ordering::Relaxed);
        dirty
            || tunnel
                && self.saved.lock().unwrap_or_else(|e| e.into_inner()).is_none_or(|t| now.saturating_duration_since(t) >= STORE_REFRESH)
    }

    /// Записать решения «через VPN» (без адресов: только отпечатки).
    pub fn save(&self, routes: Vec<Stored>) {
        let Some(path) = self.store.as_ref() else { return };
        let mut saved = self.saved.lock().unwrap_or_else(|e| e.into_inner());
        *saved = Some(Instant::now());
        let text = serde_json::json!({ "v": 1, "saved": unix(SystemTime::now()), "routes": routes }).to_string();
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Решения прошлого запуска, если записаны недавно (STORE_FRESH).
    pub fn load(&self) -> Vec<Stored> {
        let Some(path) = self.store.as_ref() else { return Vec::new() };
        let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
        #[derive(serde::Deserialize)]
        struct File {
            saved: u64,
            #[serde(default)]
            routes: Vec<Stored>,
        }
        let Ok(f) = serde_json::from_str::<File>(&text) else { return Vec::new() };
        let age = unix(SystemTime::now()).saturating_sub(f.saved);
        if age > STORE_FRESH.as_secs() {
            return Vec::new();
        }
        f.routes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);
    const SILENT: Outcome = Outcome::Blocked(stage::SILENT);

    /// Одна попытка: мимо VPN не вышло, через VPN - `via`.
    fn no_direct(r: &Route, at: Instant, via: Outcome) -> Option<Switch> {
        attempt(r, at, SILENT, via, "claude.ai")
    }

    fn attempt(r: &Route, at: Instant, direct: Outcome, via: Outcome, host: &str) -> Option<Switch> {
        let (p, _) = r.plan("1|vpn", None, at);
        assert_eq!(p.first, Path::Direct);
        assert_eq!(r.report(p.epoch, Path::Direct, at, direct, host, at + S).switch, None);
        p.second.and_then(|path| r.report(p.epoch, path, at + S, via, host, at + S).switch)
    }

    fn switched(t: Instant) -> Route {
        let r = Route::default();
        assert_eq!(no_direct(&r, t, Outcome::Ok), None);
        let ch = no_direct(&r, t + 2 * S, Outcome::Ok).expect("переход");
        assert_eq!(ch, Switch { from: Path::Direct, to: Path::Tunnel, stage: stage::SILENT });
        r
    }

    /// Фоновая проверка прямого пути.
    fn probe(r: &Route, now: Instant, res: Outcome) -> Option<Switch> {
        let e = r.probe_due(now).expect("пора проверять");
        r.probe_report(e, res, now)
    }

    #[test]
    fn single_failure_does_not_switch() {
        let (r, t) = (Route::default(), Instant::now());
        assert_eq!(no_direct(&r, t, Outcome::Ok), None);
        let (p, _) = r.plan("1|vpn", None, t + 2 * S);
        r.report(p.epoch, Path::Direct, t + 2 * S, Outcome::Ok, "a", t + 2 * S);
        assert_eq!(no_direct(&r, t + 3 * S, Outcome::Ok), None, "удача сбросила счёт");
    }

    #[test]
    fn far_apart_failures_do_not_add_up() {
        let (r, t) = (Route::default(), Instant::now());
        no_direct(&r, t, Outcome::Ok);
        assert_eq!(no_direct(&r, t + FAIL_WINDOW + 5 * S, Outcome::Ok), None);
    }

    #[test]
    fn parallel_failures_count_once() {
        let (r, t) = (Route::default(), Instant::now());
        for _ in 0..10 {
            assert_eq!(no_direct(&r, t, Outcome::Ok), None, "все начаты разом - одна неудача");
        }
        assert!(no_direct(&r, t + 2 * S, Outcome::Ok).is_some());
    }

    #[test]
    fn failed_spare_path_waits() {
        let (r, t) = (Route::default(), Instant::now());
        attempt(&r, t, SILENT, Outcome::Blocked(stage::TCP), "a");
        assert_eq!(r.plan("1|vpn", None, t + 5 * S).0.second, None);
        let (p, _) = r.plan("1|vpn", None, t + RETRY_COOLDOWN + 2 * S);
        assert_eq!(p.second, Some(Path::Tunnel));
        assert_eq!(p.first, Path::Direct, "без удачи через VPN не переходим");
    }

    /// M2: отказ прокси через VPN - не удача пути, перехода нет.
    #[test]
    fn refusal_on_the_spare_path_never_switches() {
        let (r, t) = (Route::default(), Instant::now());
        for n in 0..4 {
            assert_eq!(no_direct(&r, t + RETRY_COOLDOWN * 2 * n, Outcome::Refused), None);
        }
        let s = r.lock();
        assert_eq!(s.path, Path::Direct);
        assert!(s.via_failed && s.via_refused);
        assert!(s.retry_at.is_some(), "через VPN пока не пробуем");
    }

    /// M2: отказ на текущем пути не сбрасывает и не наращивает счёт.
    #[test]
    fn refusal_on_the_current_path_changes_nothing() {
        let (r, t) = (Route::default(), Instant::now());
        no_direct(&r, t, Outcome::Ok);
        let (p, _) = r.plan("1|vpn", None, t + 2 * S);
        r.report(p.epoch, Path::Direct, t + 2 * S, Outcome::Refused, "a", t + 2 * S);
        assert_eq!(r.lock().fails, 1);
        assert!(no_direct(&r, t + 3 * S, Outcome::Ok).is_some(), "вторая неудача засчитана");
    }

    /// M3: молчание после того, как прокси доказал путь, - беда сайта.
    #[test]
    fn site_silence_is_not_counted() {
        let (r, t) = (Route::default(), Instant::now());
        for n in 0..5 {
            let at = t + 2 * n * S;
            attempt(&r, at, Outcome::Site(stage::SILENT), Outcome::Site(stage::SILENT), "dead.site");
        }
        let s = r.lock();
        assert_eq!((s.fails, s.retry_at, s.via_failed), (0, None, false));
    }

    /// M3: один молчащий сайт через VPN запасной путь не откладывает, два
    /// разных подряд - откладывают.
    #[test]
    fn one_silent_site_does_not_close_the_spare_path() {
        let (r, t) = (Route::default(), Instant::now());
        attempt(&r, t, SILENT, SILENT, "a.site");
        attempt(&r, t + S, SILENT, SILENT, "a.site");
        assert_eq!(r.plan("1|vpn", None, t + 2 * S).0.second, Some(Path::Tunnel), "тот же сайт");
        assert!(!r.lock().via_failed);
        attempt(&r, t + 3 * S, SILENT, SILENT, "b.site");
        assert_eq!(r.plan("1|vpn", None, t + 4 * S).0.second, None, "второй сайт - путь закрыт");
        assert!(r.lock().via_failed);
    }

    #[test]
    fn returns_after_three_good_probes_in_a_row() {
        let t = Instant::now();
        let r = switched(t);
        assert_eq!(r.probe_due(t + 5 * S), None, "ещё рано");
        assert_eq!(probe(&r, t + 70 * S, Outcome::Ok), None);
        assert_eq!(r.probe_due(t + 71 * S), None, "двух проверок сразу нет");
        assert_eq!(probe(&r, t + 140 * S, SILENT), None);
        assert_eq!(probe(&r, t + 210 * S, Outcome::Ok), None);
        assert_eq!(probe(&r, t + 280 * S, Outcome::Refused), None, "отказ - не удача");
        assert_eq!(probe(&r, t + 350 * S, Outcome::Ok), None);
        assert_eq!(probe(&r, t + 420 * S, Outcome::Ok), None);
        let ch = probe(&r, t + 490 * S, Outcome::Ok).expect("возврат");
        assert_eq!((ch.to, ch.stage), (Path::Direct, stage::PROBE));
        assert_eq!(r.plan("1|vpn", None, t + 491 * S).0.first, Path::Direct);
    }

    #[test]
    fn quick_relapse_slows_probes_and_long_calm_resets_them() {
        let mut t = Instant::now();
        let r = switched(t);
        t += 3 * S;
        let mut gap = PROBE_GAP;
        for _ in 0..6 {
            for _ in 0..RETURN_AFTER {
                t += gap + 5 * S;
                probe(&r, t, Outcome::Ok);
            }
            assert_eq!(r.lock().path, Path::Direct);
            no_direct(&r, t + S, Outcome::Ok);
            assert!(no_direct(&r, t + 3 * S, Outcome::Ok).is_some());
            gap = (gap * 2).min(PROBE_GAP_MAX);
            assert_eq!(r.lock().probe_gap, gap);
            t += 4 * S;
        }
        assert_eq!(gap, PROBE_GAP_MAX);
        for _ in 0..RETURN_AFTER {
            t += gap + 5 * S;
            probe(&r, t, Outcome::Ok);
        }
        t += RETURN_PROVEN + 5 * S;
        no_direct(&r, t, Outcome::Ok);
        no_direct(&r, t + 2 * S, Outcome::Ok);
        assert_eq!(r.lock().probe_gap, PROBE_GAP);
    }

    #[test]
    fn dead_vpn_path_falls_back_to_direct_without_probes() {
        let t = Instant::now();
        let r = switched(t);
        let mut got = None;
        for n in [9, 19] {
            let at = t + n * S;
            let (p, _) = r.plan("1|vpn", None, at);
            assert_eq!((p.first, p.second), (Path::Tunnel, Some(Path::Direct)), "один сбой VPN путь не меняет");
            r.report(p.epoch, Path::Tunnel, at, Outcome::Blocked(stage::CLOSED), "a", at + S);
            got = r.report(p.epoch, Path::Direct, at + S, Outcome::Ok, "a", at + 2 * S).switch;
        }
        assert_eq!(got.map(|c| (c.to, c.stage)), Some((Path::Direct, stage::CLOSED)));
    }

    /// M5: VPN пропал на пару секунд - решение остаётся.
    #[test]
    fn short_vpn_gap_keeps_the_decision() {
        let t = Instant::now();
        let r = switched(t);
        assert_eq!(r.sync(None, t + 10 * S), None);
        assert_eq!(r.sync(None, t + 20 * S), None);
        assert_eq!(r.sync(Some("1|vpn"), t + 25 * S), None);
        assert_eq!(r.plan("1|vpn", None, t + 26 * S).0.first, Path::Tunnel, "сразу через VPN");
        // Пропал надолго - забыли.
        assert_eq!(r.sync(None, t + 30 * S), None);
        let ch = r.sync(None, t + 30 * S + GONE_GRACE).expect("забыли");
        assert_eq!((ch.to, ch.stage), (Path::Direct, stage::VPN_GONE));
        assert_eq!(r.lock().switch_id, 2);
    }

    #[test]
    fn other_vpn_or_network_forgets_everything_and_late_results_are_ignored() {
        let t = Instant::now();
        let r = switched(t);
        let (old, _) = r.plan("1|vpn", None, t + 9 * S);
        let (p, ch) = r.plan("1|vpn-other-wifi", None, t + 10 * S);
        assert_eq!(ch.map(|c| c.stage), Some(stage::NETWORK));
        assert_eq!(p.first, Path::Direct);
        assert_eq!(r.report(old.epoch, Path::Tunnel, t, Outcome::Ok, "a", t + 10 * S).switch, None);
        assert!(r.lock().tunnel.is_none());
    }

    #[test]
    fn first_key_is_not_a_switch() {
        let r = Route::default();
        assert_eq!(r.plan("1|vpn", None, Instant::now()).1, None);
        assert_eq!(r.lock().switch_id, 0);
    }

    /// M6: адрес fake-ip - только через VPN, переход по первой удаче, без проверок.
    #[test]
    fn fake_ip_goes_straight_through_the_vpn() {
        let (r, t) = (Route::default(), Instant::now());
        let (p, _) = r.plan("1|vpn", Some(stage::FAKE_IP), t);
        assert_eq!((p.first, p.second), (Path::Tunnel, None));
        let ch = r.report(p.epoch, Path::Tunnel, t, Outcome::Ok, "a", t + S).switch.expect("переход");
        assert_eq!((ch.to, ch.stage), (Path::Tunnel, stage::FAKE_IP));
        assert_eq!(r.probe_due(t + PROBE_GAP_MAX * 2), None, "проверять нечего");
        // Адрес снова настоящий - всё с начала.
        let (p, ch) = r.plan("1|vpn", None, t + 2 * S);
        assert_eq!((p.first, ch.map(|c| c.to)), (Path::Direct, Some(Path::Direct)));
    }

    /// VPN режет прямой путь: переход по первой удаче через VPN, проверки редко.
    #[test]
    fn vpn_that_blocks_direct_switches_at_once() {
        let (r, t) = (Route::default(), Instant::now());
        let ch = attempt(&r, t, Outcome::Local, Outcome::Ok, "a").expect("сразу");
        assert_eq!(ch.stage, stage::VPN_BLOCKS_DIRECT);
        assert_eq!(r.lock().probe_gap, PROBE_GAP_MAX);
        assert_eq!(r.json(true, false)["direct_unknown"], stage::VPN_BLOCKS_DIRECT);
    }

    #[test]
    fn reset_starts_over() {
        let t = Instant::now();
        let r = switched(t);
        let ch = r.reset(stage::RESUME).unwrap();
        assert_eq!((ch.from, ch.to, ch.stage), (Path::Tunnel, Path::Direct, stage::RESUME));
        assert_eq!(r.plan("1|vpn", None, t + S), (Plan { epoch: r.lock().epoch, first: Path::Direct, second: Some(Path::Tunnel) }, None));
        assert_eq!(r.reset(stage::RESUME), None, "сбрасывать нечего");
    }

    #[test]
    fn seed_restores_the_decision_for_the_same_network_only() {
        let t = Instant::now();
        let r = switched(t);
        let stored = r.stored("http://proxy.test:8080").unwrap();
        assert!(!format!("{stored:?}").contains("proxy.test"), "без адресов");
        let fresh = Route::default();
        fresh.seed("http://proxy.test:8080", vec![stored.clone()]);
        let (p, ch) = fresh.plan("7|vpn", None, t);
        assert_eq!((p.first, ch), (Path::Tunnel, None), "поколение настройки не в счёт, смены нет");
        assert!(fresh.json(true, false)["restored"].as_bool().unwrap());
        let other = Route::default();
        other.seed("http://proxy.test:8080", vec![stored]);
        assert_eq!(other.plan("1|another-net", None, t).0.first, Path::Direct);
    }

    #[test]
    fn resume_is_a_big_jump_of_the_wall_clock() {
        let sh = Shared::default();
        let (t, w) = (Instant::now(), SystemTime::now());
        let every = Duration::from_secs(10);
        assert!(!sh.note_tick(t, w, every));
        assert!(!sh.note_tick(t + every, w + every, every));
        assert!(!sh.note_tick(t + 2 * every, w + 2 * every + 30 * S, every), "запоздал круг - не сон");
        assert!(sh.note_tick(t + 3 * every, w + Duration::from_secs(8 * 3600), every));
    }

    #[test]
    fn events_keep_the_last_sixteen() {
        let sh = Shared::default();
        for i in 0..20 {
            sh.record(i, Switch { from: Path::Direct, to: Path::Tunnel, stage: stage::SILENT });
        }
        let (events, stats) = sh.events_json();
        let events = events.as_array().unwrap();
        assert_eq!(events.len(), EVENTS_CAP);
        assert_eq!(events[0]["upstream"], 4);
        assert_eq!(stats["switches"], 20);
        assert_eq!(stats["to_vpn"], 20);
    }
}
