//! macOS: идёт ли в Claude Desktop работа - чтобы не закрыть его посреди
//! ответа или задачи Claude Code ради обновления (claude_update.rs).
//!
//! Чаты не читаем - смотрим снаружи, по процессам и сети:
//!   - сессии Claude Code: у каждой свой процесс внутри Claude
//!     (…/Claude/claude-code/<версия>/…/MacOS/claude); работа в ней - это
//!     процессор её дерева процессов (сама сессия и команды, которые она
//!     запускает) и её трафик; плюс запущенная команда агента: Claude Code
//!     выполняет её как `<shell> -c source …/.claude/shell-snapshots/…`, и
//!     такой процесс в дереве сессии - работа, даже если команда просто ждёт;
//!   - ответ в чате: трафик остальных процессов Claude (окно ходит в сеть
//!     через сетевую службу Electron).
//!
//! Процессор - из `ps` (накопленное время), трафик - из `nettop` (накопленные
//! байты по процессам, прав администратора не нужно). Снимки делаются в фоне,
//! пока качается обновление, и к концу загрузки ответ уже готов: сравниваем
//! первый и последний снимок окна.
//!
//! Это догадка, а не гарантия: агент, который просто ждёт долгую команду без
//! нагрузки, или недописанный текст в поле ввода снаружи не видны. Поэтому
//! даже при «тихо» перед закрытием есть отсчёт с «Отменой».

// Вне macOS не используется: обновление Claude из Clod Helper - только Mac.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::collections::{HashMap, HashSet};

use serde::Serialize;

/// Сессия работает: больше 3% одного ядра за окно…
const SESSION_CPU_SHARE: f64 = 0.03;
/// …или больше 16 КБ трафика за окно.
const SESSION_BYTES: u64 = 16 * 1024;
/// Окно Claude: больше 32 КБ трафика за окно - идёт ответ или загрузка.
const APP_BYTES: u64 = 32 * 1024;

/// Что делается в Claude Desktop.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Activity {
    pub running: bool,
    /// Открытых сессий Claude Code.
    pub sessions: u32,
    /// Из них работают (процессор или сеть за окно).
    pub working: u32,
    /// Окно Claude активно в сети (ответ в чате, загрузка).
    pub chat: bool,
    /// Итог: закрывать сейчас нельзя без вопроса.
    pub busy: bool,
    /// За сколько секунд замер.
    pub window_s: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// Накопленное время процессора, с.
    pub cpu: f64,
    pub cmd: String,
}

/// Время процессора из `ps -o time`: `0:03.21`, `125:10.47`, `1:02:03`, `2-01:02:03`.
pub fn parse_cpu_time(s: &str) -> Option<f64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<f64>().ok()?, r),
        None => (0.0, s),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut total = 0.0;
    for p in &parts {
        total = total * 60.0 + p.parse::<f64>().ok()?;
    }
    Some(days * 86400.0 + total)
}

/// `ps -axo pid=,ppid=,time=,command=`.
pub fn parse_ps(text: &str) -> Vec<Proc> {
    text.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let cpu = parse_cpu_time(it.next()?)?;
            let cmd = it.collect::<Vec<_>>().join(" ");
            Some(Proc { pid, ppid, cpu, cmd })
        })
        .collect()
}

/// `nettop -P -L 1 -x -J bytes_in,bytes_out`: «имя.pid,вход,выход,» → pid → байты.
pub fn parse_nettop(text: &str) -> HashMap<u32, u64> {
    let mut out = HashMap::new();
    for l in text.lines() {
        let mut f = l.split(',');
        let (Some(name), Some(i), Some(o)) = (f.next(), f.next(), f.next()) else { continue };
        let Some(pid) = name.rsplit_once('.').and_then(|(_, p)| p.parse::<u32>().ok()) else { continue };
        let (Ok(i), Ok(o)) = (i.trim().parse::<u64>(), o.trim().parse::<u64>()) else { continue };
        *out.entry(pid).or_default() += i + o;
    }
    out
}

/// Команда, которую выполняет агент Claude Code (инструмент Bash).
fn is_agent_command(cmd: &str) -> bool {
    cmd.contains("/.claude/shell-snapshots/")
}

/// Главный процесс Claude Desktop этой установки.
fn is_main(cmd: &str, app: &str) -> bool {
    let exe = format!("{app}/Contents/MacOS/Claude");
    cmd == exe || cmd.starts_with(&format!("{exe} "))
}

/// Процесс сессии Claude Code (не обёртка disclaimer, которая её запускает).
fn is_session(cmd: &str) -> bool {
    let exe = cmd.split(" --").next().unwrap_or(cmd);
    exe.contains("/claude-code/") && exe.ends_with("/MacOS/claude")
}

/// Снимок: время процессора и байты по сессиям и по остальному Claude.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snap {
    /// Секунды от начала замера.
    pub at: f64,
    pub running: bool,
    /// pid сессии → (процессор дерева, байты дерева).
    pub sessions: HashMap<u32, (f64, u64)>,
    /// Сессии, у которых прямо сейчас выполняется команда агента.
    pub running_tool: HashSet<u32>,
    /// Байты остальных процессов Claude.
    pub app_bytes: u64,
}

/// Собрать снимок из списка процессов и байтов.
pub fn snap_from(procs: &[Proc], bytes: &HashMap<u32, u64>, app: &str, at: f64) -> Snap {
    let mut children: HashMap<u32, Vec<&Proc>> = HashMap::new();
    for p in procs {
        children.entry(p.ppid).or_default().push(p);
    }
    let tree = |root: u32| -> Vec<u32> {
        let mut out = vec![root];
        let mut i = 0;
        while i < out.len() {
            if let Some(c) = children.get(&out[i]) {
                out.extend(c.iter().map(|p| p.pid));
            }
            i += 1;
        }
        out
    };
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut s = Snap { at, ..Default::default() };
    for main in procs.iter().filter(|p| is_main(&p.cmd, app)) {
        s.running = true;
        let all = tree(main.pid);
        let mut in_sessions: HashSet<u32> = HashSet::new();
        for &pid in &all {
            if !is_session(&by_pid[&pid].cmd) || in_sessions.contains(&pid) {
                continue;
            }
            let t = tree(pid);
            let cpu = t.iter().map(|p| by_pid[p].cpu).sum();
            let b = t.iter().filter_map(|p| bytes.get(p)).sum();
            if t.iter().skip(1).any(|p| is_agent_command(&by_pid[p].cmd)) {
                s.running_tool.insert(pid);
            }
            in_sessions.extend(t);
            s.sessions.insert(pid, (cpu, b));
        }
        s.app_bytes += all.iter().filter(|p| !in_sessions.contains(p)).filter_map(|p| bytes.get(p)).sum::<u64>();
    }
    s
}

/// Сравнить два снимка окна.
pub fn judge(a: &Snap, b: &Snap) -> Activity {
    let dt = (b.at - a.at).max(1.0);
    let mut working = 0;
    for (pid, (cpu, bytes)) in &b.sessions {
        let busy = b.running_tool.contains(pid) || match a.sessions.get(pid) {
            // Сессия появилась за окно - её только что открыли, она работает.
            None => true,
            Some((cpu0, bytes0)) => {
                (cpu - cpu0) / dt > SESSION_CPU_SHARE || bytes.saturating_sub(*bytes0) > SESSION_BYTES
            }
        };
        working += busy as u32;
    }
    let chat = b.running && a.running && b.app_bytes.saturating_sub(a.app_bytes) > APP_BYTES;
    Activity {
        running: b.running,
        sessions: b.sessions.len() as u32,
        working,
        chat,
        busy: b.running && (working > 0 || chat),
        window_s: dt.round() as u32,
    }
}

#[cfg(target_os = "macos")]
pub mod mac {
    use super::*;
    use std::collections::VecDeque;
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// Шаг снимков и длина окна.
    const STEP: Duration = Duration::from_secs(5);
    pub const WINDOW: Duration = Duration::from_secs(30);
    /// Окно короче этого - досняв до него (загрузка была слишком быстрой).
    const MIN_WINDOW: Duration = Duration::from_secs(10);
    /// Обновление так и не поставили - снимки в фоне не вечны.
    const MAX_LIFETIME: Duration = Duration::from_secs(3 * 3600);

    pub fn snap(app: &str, at: f64) -> Snap {
        let ps = Command::new("/bin/ps")
            .args(["-axo", "pid=,ppid=,time=,command="])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        let procs = parse_ps(&ps);
        // nettop нужен только если Claude открыт.
        let bytes = if procs.iter().any(|p| is_main(&p.cmd, app)) {
            Command::new("/usr/bin/nettop")
                .args(["-P", "-L", "1", "-x", "-J", "bytes_in,bytes_out"])
                .output()
                .map(|o| parse_nettop(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        snap_from(&procs, &bytes, app, at)
    }

    /// Снимки в фоне: последние WINDOW секунд.
    pub struct Sampler {
        app: String,
        start: Instant,
        snaps: Arc<Mutex<VecDeque<Snap>>>,
        stop: Arc<AtomicBool>,
    }

    impl Sampler {
        pub fn start(app: &str) -> Self {
            let s = Sampler {
                app: app.to_string(),
                start: Instant::now(),
                snaps: Arc::new(Mutex::new(VecDeque::new())),
                stop: Arc::new(AtomicBool::new(false)),
            };
            let (app, start, snaps, stop) = (s.app.clone(), s.start, s.snaps.clone(), s.stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) && start.elapsed() < MAX_LIFETIME {
                    let sn = snap(&app, start.elapsed().as_secs_f64());
                    if let Ok(mut q) = snaps.lock() {
                        q.push_back(sn);
                        while q.len() > 1 && q.front().is_some_and(|f| start.elapsed().as_secs_f64() - f.at > WINDOW.as_secs_f64() + 1.0) {
                            q.pop_front();
                        }
                    }
                    std::thread::sleep(STEP);
                }
            });
            s
        }

        /// Итог за последнее окно. Окно короче MIN_WINDOW - ждёт до него.
        pub fn activity(&self) -> Activity {
            let now = self.start.elapsed().as_secs_f64();
            // Снимки остановились (прошло MAX_LIFETIME) - старый снимок не в счёт.
            let first = self
                .snaps
                .lock()
                .ok()
                .and_then(|q| q.front().cloned())
                .filter(|f| now - f.at <= (WINDOW + STEP * 2).as_secs_f64());
            let first = match first {
                Some(f) => f,
                None => snap(&self.app, self.start.elapsed().as_secs_f64()),
            };
            let short = MIN_WINDOW.as_secs_f64() - (self.start.elapsed().as_secs_f64() - first.at);
            if short > 0.0 {
                std::thread::sleep(Duration::from_secs_f64(short));
            }
            let last = snap(&self.app, self.start.elapsed().as_secs_f64());
            judge(&first, &last)
        }
    }

    /// Живой замер (ничего не меняет): cargo test live_claude_activity -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_claude_activity() {
        let s = Sampler::start("/Applications/Claude.app");
        println!("{:?}", s.activity());
    }

    impl Drop for Sampler {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "/Applications/Claude.app";

    #[test]
    fn cpu_time_formats() {
        assert_eq!(parse_cpu_time("0:03.21"), Some(3.21));
        assert_eq!(parse_cpu_time("125:10.50"), Some(125.0 * 60.0 + 10.5));
        assert_eq!(parse_cpu_time("1:02:03"), Some(3723.0));
        assert_eq!(parse_cpu_time("2-01:02:03"), Some(2.0 * 86400.0 + 3723.0));
        assert_eq!(parse_cpu_time("x"), None);
    }

    #[test]
    fn nettop_lines() {
        let t = "Claude Helper.18435,49408403,4978793,\nclaude.18545,84871,3422585,\ntime,bytes_in,bytes_out,\n";
        let m = parse_nettop(t);
        assert_eq!(m[&18435], 49408403 + 4978793);
        assert_eq!(m[&18545], 84871 + 3422585);
        assert_eq!(m.len(), 2);
    }

    /// Снимок как на этом Маке: Claude, его помощники, сессия Claude Code
    /// под обёрткой disclaimer, команда bash внутри сессии.
    fn ps(session_cpu: &str, bash_cpu: &str) -> String {
        format!(
            "  1 0 0:10.00 /sbin/launchd\n\
             18393 1 1:00.00 {APP}/Contents/MacOS/Claude --proxy-server=http://127.0.0.1:8890\n\
             18435 18393 0:30.00 {APP}/Contents/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper --type=utility\n\
             18544 18393 0:00.10 {APP}/Contents/Helpers/disclaimer --pgroup -- /Users/u/Library/Application Support/Claude/claude-code/2.1.317/91184d3d9ba3/claude.app/Contents/MacOS/claude --output-format stream-json\n\
             18545 18544 {session_cpu} /Users/u/Library/Application Support/Claude/claude-code/2.1.317/91184d3d9ba3/claude.app/Contents/MacOS/claude --output-format stream-json --verbose\n\
             20000 18545 {bash_cpu} /bin/zsh -c cargo test\n\
             30000 1 5:00.00 /Applications/Other.app/Contents/MacOS/claude-code/MacOS/claude\n"
        )
    }

    fn snap(at: f64, session_cpu: &str, bash_cpu: &str, session_b: u64, app_b: u64) -> Snap {
        let bytes = HashMap::from([(18545, session_b), (18435, app_b), (30000, 999_999)]);
        snap_from(&parse_ps(&ps(session_cpu, bash_cpu)), &bytes, APP, at)
    }

    #[test]
    fn finds_sessions_inside_claude_only() {
        let s = snap(0.0, "0:01.00", "0:02.00", 100, 1000);
        assert!(s.running);
        // Одна сессия (обёртка disclaimer - не сессия; чужой процесс вне Claude - тоже).
        assert_eq!(s.sessions.len(), 1);
        // Процессор сессии - вместе с её командой.
        assert_eq!(s.sessions[&18545], (3.0, 100));
        assert_eq!(s.app_bytes, 1000);
    }

    #[test]
    fn quiet_session_waiting_for_human() {
        let a = snap(0.0, "0:01.00", "0:00.00", 100, 1000);
        let b = snap(30.0, "0:01.20", "0:00.00", 600, 5000);
        let act = judge(&a, &b);
        assert_eq!(act, Activity { running: true, sessions: 1, working: 0, chat: false, busy: false, window_s: 30 });
    }

    #[test]
    fn session_running_a_command_is_busy() {
        // Сессия молчит, но её cargo test грузит процессор.
        let a = snap(0.0, "0:01.00", "0:00.00", 100, 1000);
        let b = snap(30.0, "0:01.00", "0:20.00", 100, 1000);
        let act = judge(&a, &b);
        assert!(act.busy);
        assert_eq!(act.working, 1);
    }

    #[test]
    fn session_streaming_answer_is_busy() {
        let a = snap(0.0, "0:01.00", "0:00.00", 100, 1000);
        let b = snap(30.0, "0:01.10", "0:00.00", 100 + 40_000, 1000);
        assert!(judge(&a, &b).busy);
    }

    #[test]
    fn session_waiting_for_its_command_is_busy() {
        // Агент ждёт команду, которая ничего не грузит (sleep, долгая сборка на сервере).
        let quiet = |at: f64, extra: &str| {
            let text = ps("0:01.00", "0:00.00") + extra;
            snap_from(&parse_ps(&text), &HashMap::new(), APP, at)
        };
        let tool = "27349 18545 0:00.01 /bin/zsh -c source /Users/u/.claude/shell-snapshots/snapshot-zsh-1.sh 2>/dev/null || true && eval 'sleep 600'\n";
        let a = quiet(0.0, tool);
        let b = quiet(30.0, tool);
        assert!(b.running_tool.contains(&18545));
        let act = judge(&a, &b);
        assert!(act.busy && act.working == 1);
        // Команда закончилась - снова тихо.
        assert!(!judge(&a, &quiet(60.0, "")).busy);
    }

    #[test]
    fn chat_traffic_is_busy() {
        let a = snap(0.0, "0:01.00", "0:00.00", 100, 1000);
        let b = snap(30.0, "0:01.00", "0:00.00", 100, 1000 + 200_000);
        let act = judge(&a, &b);
        assert!(act.chat && act.busy && act.working == 0);
    }

    #[test]
    fn new_session_counts_as_working_and_closed_claude_is_quiet() {
        let empty = Snap { at: 0.0, running: true, ..Default::default() };
        let b = snap(30.0, "0:01.00", "0:00.00", 100, 1000);
        assert_eq!(judge(&empty, &b).working, 1);
        let closed = Snap { at: 30.0, ..Default::default() };
        let act = judge(&b, &closed);
        assert!(!act.running && !act.busy);
    }
}
