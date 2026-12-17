//! macOS: «Обновить Claude» - обновление Claude Desktop через мост.
//!
//! Встроенный обновлятор Claude Desktop на Маке (Squirrel/ShipIt) ходит к
//! api.anthropic.com только по системным настройкам прокси. Прокси, который
//! Clod Helper задаёт самому Claude (egressProxyUrl и флаг запуска), он не
//! видит, идёт напрямую - и защита от утечек (pf, leak-guard.sh) его
//! сбрасывает: «Не удалось подключиться к серверу». Системные настройки сети
//! ради этого не трогаем - Clod Helper обновляет Claude сам:
//!
//! 1. через мост спрашивает у Anthropic адрес свежего dmg (официальная ссылка
//!    «скачать для Mac» отвечает редиректом на downloads.claude.ai, в пути -
//!    номер версии);
//! 2. качает dmg через мост (докачка, повторы);
//! 3. подключает dmg только для чтения и проверяет Claude.app: подпись
//!    Anthropic (TeamIdentifier, bundle id), целостность (codesign --deep
//!    --strict), нотаризацию (spctl) и что версия - та, что обещали;
//! 4. закрывает Claude, ставит новую версию на место старой (через соседнюю
//!    папку: старая не исчезает, пока новая не скопирована целиком) и, если
//!    Claude был открыт, открывает его снова через мост.

// Вне macOS работает только отказ «только на macOS»: разбор и проверки не нужны.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use serde::Serialize;

/// Официальная ссылка «скачать Claude для Mac» (универсальная сборка).
const LATEST_URL: &str = "https://api.anthropic.com/api/desktop/darwin/universal/dmg/latest/redirect";
/// Откуда берём dmg: только CDN Anthropic.
const DOWNLOAD_HOST: &str = "downloads.claude.ai";
/// Подпись Claude Desktop: Anthropic PBC.
const TEAM_ID: &str = "Q6L2SF6YDW";
const BUNDLE_ID: &str = "com.anthropic.claudefordesktop";

/// Для UI: что стоит и что есть.
#[derive(Debug, Clone, Serialize)]
pub struct ClaudeUpdateInfo {
    /// Установленная версия (None - Claude Desktop не найден).
    pub installed: Option<String>,
    pub latest: String,
    /// Свежая версия новее установленной.
    pub available: bool,
}

/// Ход обновления - событие `claude-update:progress`.
#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    /// download | verify | close | install | launch
    pub stage: &'static str,
    pub done: u64,
    pub total: u64,
}

/// Итог для UI.
#[derive(Debug, Clone, Serialize)]
pub struct InstallResult {
    pub version: String,
    /// Claude был открыт и открыт снова (через мост).
    pub relaunched: bool,
    /// Был открыт, но снова открыть не вышло - текст причины.
    pub launch_error: Option<String>,
}

/// Что делать после загрузки.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Next {
    /// Claude закрыт - ставим сразу.
    Install,
    /// Открыт, но тихо - отсчёт с «Отменой», потом закрыть и поставить.
    Countdown,
    /// Идёт работа - спросить человека.
    Ask,
}

pub fn decide(a: &crate::claude_activity::Activity) -> Next {
    if !a.running {
        Next::Install
    } else if a.busy {
        Next::Ask
    } else {
        Next::Countdown
    }
}

/// Итог загрузки для UI.
#[derive(Debug, Clone, Serialize)]
pub struct PrepareResult {
    pub version: String,
    pub activity: crate::claude_activity::Activity,
    pub next: Next,
}

/// Можно ли закрыть открытый Claude ради установки.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyMode {
    /// Только если Claude уже закрыт.
    Closed,
    /// Закрыть, если в нём по-прежнему тихо (после отсчёта).
    IfQuiet,
    /// Закрыть в любом случае - человек подтвердил.
    Now,
}

pub const NEEDS_CLOSE: &str = "Claude открыт - закройте его или нажмите «Обновить сейчас»";
pub const BECAME_BUSY: &str = "В Claude началась работа - обновление не ставлю, чтобы её не прервать";
pub const WAIT_CANCELLED: &str = "Ожидание отменено";

/// Сколько секунд подряд должно быть тихо в режиме «Подождать».
pub const QUIET_FOR_S: f64 = 120.0;

/// Счётчик тишины для «Подождать».
#[derive(Debug, Default)]
pub struct QuietClock {
    since: Option<f64>,
}

impl QuietClock {
    /// true - пора ставить: Claude закрыт или тихо QUIET_FOR_S подряд.
    pub fn tick(&mut self, a: &crate::claude_activity::Activity, now: f64) -> bool {
        if !a.running {
            return true;
        }
        if a.busy {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        now - since >= QUIET_FOR_S
    }

    pub fn quiet_for(&self, now: f64) -> f64 {
        self.since.map_or(0.0, |s| now - s)
    }
}

/// Версия вида 1.2.3: только цифры и точки, без пустых частей.
fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 32 && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Адрес dmg из редиректа официальной ссылки → (версия, адрес). Принимаем
/// только https://downloads.claude.ai/releases/darwin/universal/<версия>/<имя>.dmg.
pub fn parse_location(location: &str) -> Option<(String, String)> {
    let u = url::Url::parse(location).ok()?;
    if u.scheme() != "https" || u.host_str() != Some(DOWNLOAD_HOST) || u.port().is_some() {
        return None;
    }
    let parts: Vec<&str> = u.path_segments()?.collect();
    let [releases, darwin, universal, version, file] = parts.as_slice() else { return None };
    let file_ok = file.ends_with(".dmg")
        && file.len() <= 128
        && file.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if *releases != "releases" || *darwin != "darwin" || *universal != "universal" || !valid_version(version) || !file_ok {
        return None;
    }
    Some((version.to_string(), u.to_string()))
}

/// `latest` новее `installed` (по числам: 1.10 > 1.9).
pub fn is_newer(latest: &str, installed: &str) -> bool {
    let nums = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (nums(latest), nums(installed));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// TeamIdentifier и Identifier из вывода `codesign -dv` (он пишет в stderr).
pub fn signer_of(codesign_dv: &str) -> (Option<String>, Option<String>) {
    let field = |key: &str| {
        codesign_dv
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty() && v != "not set")
    };
    (field("TeamIdentifier="), field("Identifier="))
}

/// Куда сообщать ход обновления.
pub type ProgressFn = std::sync::Arc<dyn Fn(Progress) + Send + Sync>;

/// Идёт обновление: второе нажатие не запускает вторую загрузку.
static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
    /// Нет данных столько - обрыв, докачиваем.
    const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
    const ATTEMPTS: usize = 4;

    fn bridge() -> String {
        format!("http://127.0.0.1:{}", crate::claude_desktop::PROXY_PORT)
    }

    /// Только через мост: напрямую сеть Anthropic закрыта защитой от утечек,
    /// а без неё запрос ушёл бы с настоящего IP.
    fn client(redirects: bool) -> Result<reqwest::Client, String> {
        let policy = if redirects { reqwest::redirect::Policy::limited(5) } else { reqwest::redirect::Policy::none() };
        reqwest::Client::builder()
            .user_agent(concat!("ClodHelper/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(CONNECT_TIMEOUT)
            .no_proxy()
            .proxy(reqwest::Proxy::all(bridge()).map_err(|e| format!("Обновление Claude: {e}"))?)
            .redirect(policy)
            .build()
            .map_err(|e| format!("Обновление Claude: {e}"))
    }

    fn app_path() -> Result<PathBuf, String> {
        crate::claude_desktop::detect_now()
            .map(|i| PathBuf::from(i.exe_path.trim_end_matches('/')))
            .filter(|p| p.extension().is_some_and(|e| e == "app") && p.exists())
            .ok_or_else(|| "Claude Desktop не найден".to_string())
    }

    fn plist_version(app: &Path) -> Option<String> {
        let out = Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
            .arg(app.join("Contents/Info.plist"))
            .output()
            .ok()?;
        let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && valid_version(&v)).then_some(v)
    }

    /// Свежая версия у Anthropic: (версия, адрес dmg).
    async fn latest() -> Result<(String, String), String> {
        let r = client(false)?
            .get(LATEST_URL)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() {
                    "Мост Claude не отвечает - подключите Claude в Clod Helper и попробуйте ещё раз".to_string()
                } else {
                    format!("Не удалось узнать версию Claude: {e}")
                }
            })?;
        if !r.status().is_redirection() {
            return Err(format!("Не удалось узнать версию Claude: сервер ответил {}", r.status().as_u16()));
        }
        let loc = r
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        parse_location(loc).ok_or_else(|| "Anthropic вернул неожиданный адрес загрузки - обновление не ставлю".to_string())
    }

    pub async fn check() -> Result<ClaudeUpdateInfo, String> {
        let installed = tokio::task::spawn_blocking(|| app_path().ok().and_then(|p| plist_version(&p)))
            .await
            .unwrap_or(None);
        let (latest, _) = latest().await?;
        let available = installed.as_deref().is_some_and(|i| is_newer(&latest, i));
        Ok(ClaudeUpdateInfo { installed, latest, available })
    }

    fn content_range_start(v: &str) -> Option<u64> {
        v.trim().strip_prefix("bytes ")?.split_once('-')?.0.trim().parse().ok()
    }

    /// Скачать в `dest` с докачкой. Целостность проверяет подпись (verify):
    /// суммы для dmg Anthropic не публикует.
    async fn download(url: &str, dest: &Path, progress: &(dyn Fn(Progress) + Send + Sync)) -> Result<(), String> {
        use tokio::io::AsyncWriteExt;
        let c = client(true)?;
        let mut last_err = String::new();
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
            }
            let have = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
            let mut req = c.get(url);
            if have > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
            }
            let mut resp = match tokio::time::timeout(IDLE_TIMEOUT, req.send()).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    last_err = e.to_string();
                    continue;
                }
                Err(_) => {
                    last_err = "сервер не отвечает".into();
                    continue;
                }
            };
            let status = resp.status().as_u16();
            let resumed = status == 206
                && resp
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(content_range_start)
                    == Some(have);
            match status {
                206 if resumed => {}
                200 => {}
                206 | 416 => {
                    // Начатый кусок не подходит - заново.
                    let _ = std::fs::remove_file(dest);
                    last_err = "сервер не принял докачку".into();
                    continue;
                }
                408 | 429 | 500..=599 => {
                    last_err = format!("сервер ответил {status}");
                    continue;
                }
                _ => return Err(format!("Загрузка Claude: сервер ответил {status}")),
            }
            let base = if resumed { have } else { 0 };
            let total = base + resp.content_length().unwrap_or(0);
            let mut opts = tokio::fs::OpenOptions::new();
            opts.create(true).write(true);
            if resumed {
                opts.append(true);
            } else {
                opts.truncate(true);
            }
            let mut file = opts.open(dest).await.map_err(|e| format!("Не удалось сохранить Claude: {e}"))?;
            let mut got = base;
            let mut last = std::time::Instant::now();
            progress(Progress { stage: "download", done: got, total });
            let ended = loop {
                match tokio::time::timeout(IDLE_TIMEOUT, resp.chunk()).await {
                    Err(_) => break Err("нет данных 45 с".to_string()),
                    Ok(Err(e)) => break Err(e.to_string()),
                    Ok(Ok(None)) => break Ok(()),
                    Ok(Ok(Some(chunk))) => {
                        file.write_all(&chunk).await.map_err(|e| format!("Не удалось сохранить Claude: {e}"))?;
                        got += chunk.len() as u64;
                        if last.elapsed() >= Duration::from_millis(150) {
                            last = std::time::Instant::now();
                            progress(Progress { stage: "download", done: got, total });
                        }
                    }
                }
            };
            file.flush().await.map_err(|e| format!("Не удалось сохранить Claude: {e}"))?;
            match ended {
                Ok(()) if total == base || got == total => {
                    progress(Progress { stage: "download", done: got, total: got });
                    return Ok(());
                }
                Ok(()) => last_err = format!("обрыв: получено {got} из {total} байт"),
                Err(e) => last_err = e,
            }
        }
        Err(format!("Загрузка Claude не удалась: {last_err}"))
    }

    fn run(cmd: &mut Command) -> Result<(String, String), String> {
        let out = cmd.output().map_err(|e| e.to_string())?;
        let (so, se) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
        if out.status.success() {
            Ok((so, se))
        } else {
            Err(if se.trim().is_empty() { so } else { se }.trim().to_string())
        }
    }

    /// Подключённый dmg: отключается при выходе из области видимости.
    struct Mounted(PathBuf);
    impl Drop for Mounted {
        fn drop(&mut self) {
            let _ = Command::new("/usr/bin/hdiutil").arg("detach").arg(&self.0).arg("-force").output();
        }
    }

    fn mount(dmg: &Path, at: &Path) -> Result<Mounted, String> {
        std::fs::create_dir_all(at).map_err(|e| format!("Не удалось подготовить папку: {e}"))?;
        run(Command::new("/usr/bin/hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-noverify", "-mountpoint"])
            .arg(at)
            .arg(dmg))
        .map_err(|e| format!("Не удалось открыть dmg Claude: {e}"))?;
        Ok(Mounted(at.to_path_buf()))
    }

    /// Claude.app из dmg - настоящий: подпись Anthropic, не изменён,
    /// нотаризован, та самая версия.
    fn verify(app: &Path, want_version: &str) -> Result<(), String> {
        let bad = |why: &str| Err(format!("Claude из загрузки не прошёл проверку ({why}) - не ставлю"));
        if run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(app)).is_err() {
            return bad("подпись повреждена");
        }
        let (_, info) = match run(Command::new("/usr/bin/codesign").args(["-dv", "--verbose=2"]).arg(app)) {
            Ok(o) => o,
            Err(_) => return bad("нет подписи"),
        };
        let (team, id) = signer_of(&info);
        if team.as_deref() != Some(TEAM_ID) || id.as_deref() != Some(BUNDLE_ID) {
            return bad("подписан не Anthropic");
        }
        if run(Command::new("/usr/sbin/spctl").args(["--assess", "--type", "execute"]).arg(app)).is_err() {
            return bad("Gatekeeper не принял");
        }
        if plist_version(app).as_deref() != Some(want_version) {
            return bad("другая версия");
        }
        Ok(())
    }

    /// Закрыть Claude штатно (как ⌘Q) и дождаться.
    fn close_claude() -> Result<(), String> {
        let _ = Command::new("/usr/bin/osascript")
            .args(["-e", &format!("tell application id \"{BUNDLE_ID}\" to quit")])
            .output();
        for _ in 0..60 {
            if !crate::claude_desktop::running() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err("Claude Desktop не закрылся - закройте его и нажмите «Обновить» ещё раз".into())
    }

    /// Поставить `new_app` на место `target`: копия рядом, потом подмена
    /// переименованием. Сбой на любом шаге оставляет прежний Claude.
    fn replace(new_app: &Path, target: &Path) -> Result<(), String> {
        let dir = target.parent().ok_or("Неверный путь Claude")?;
        let staged = dir.join(".Claude.app.clodhelper-new");
        let old = dir.join(".Claude.app.clodhelper-old");
        for p in [&staged, &old] {
            if p.exists() {
                let _ = std::fs::remove_dir_all(p);
            }
        }
        let denied = |e: String| {
            if e.contains("Permission denied") || e.contains("Operation not permitted") {
                format!("Нет прав на папку {} - скачайте Claude вручную с claude.ai/download", dir.display())
            } else {
                format!("Не удалось скопировать новую версию Claude: {e}")
            }
        };
        if let Err(e) = run(Command::new("/usr/bin/ditto").arg(new_app).arg(&staged)) {
            let _ = std::fs::remove_dir_all(&staged);
            return Err(denied(e));
        }
        std::fs::rename(target, &old).map_err(|e| {
            let _ = std::fs::remove_dir_all(&staged);
            denied(e.to_string())
        })?;
        if let Err(e) = std::fs::rename(&staged, target) {
            // Вернуть прежний.
            let _ = std::fs::rename(&old, target);
            let _ = std::fs::remove_dir_all(&staged);
            return Err(format!("Не удалось поставить новую версию Claude: {e}"));
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    }

    /// Скачанное и проверенное обновление и замер активности Claude, который
    /// шёл всё время загрузки (к её концу ответ «тихо или работа» уже готов).
    struct Prepared {
        version: String,
        dmg: PathBuf,
        work: PathBuf,
        target: PathBuf,
        sampler: Arc<crate::claude_activity::mac::Sampler>,
    }
    static PREPARED: Mutex<Option<Prepared>> = Mutex::new(None);
    /// Номер ожидания: «Отменить» и новое ожидание гасят прежнее.
    static WAIT_GEN: AtomicU64 = AtomicU64::new(0);

    fn work_dir() -> Result<PathBuf, String> {
        Ok(dirs::cache_dir().ok_or("Нет папки кэша")?.join("ru.iimperium.clodhelper").join("claude-update"))
    }

    pub async fn prepare(progress: ProgressFn) -> Result<PrepareResult, String> {
        let target = tokio::task::spawn_blocking(app_path).await.map_err(|e| e.to_string())??;
        let installed = plist_version(&target);
        let (version, url) = latest().await?;
        if installed.as_deref().is_some_and(|i| !is_newer(&version, i)) {
            return Err(format!("Уже стоит последняя версия Claude ({version})"));
        }
        // Замер активности - параллельно загрузке, в её последние 30 секунд.
        let app = target.to_string_lossy().to_string();
        let sampler = Arc::new(crate::claude_activity::mac::Sampler::start(&app));
        let work = work_dir()?;
        std::fs::create_dir_all(&work).map_err(|e| format!("Не удалось подготовить папку: {e}"))?;
        // Прерванная загрузка этой версии докачивается, остальное - прочь.
        let keep = format!("Claude-{version}.dmg");
        if let Ok(rd) = std::fs::read_dir(&work) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy() != keep {
                    let _ = std::fs::remove_file(e.path()).or_else(|_| std::fs::remove_dir_all(e.path()));
                }
            }
        }
        let dmg = work.join(&keep);
        download(&url, &dmg, &*progress).await?;

        (*progress)(Progress { stage: "verify", done: 0, total: 0 });
        let (dmg2, version2, mnt) = (dmg.clone(), version.clone(), work.join("mnt"));
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            let mounted = mount(&dmg2, &mnt)?;
            let r = verify(&mounted.0.join("Claude.app"), &version2);
            drop(mounted);
            if r.is_err() {
                // Негодный файл не оставляем: следующая попытка скачает заново.
                let _ = std::fs::remove_file(&dmg2);
            }
            r
        })
        .await
        .map_err(|e| e.to_string())??;

        let s2 = sampler.clone();
        let activity = tokio::task::spawn_blocking(move || s2.activity()).await.map_err(|e| e.to_string())?;
        let next = decide(&activity);
        if let Ok(mut g) = PREPARED.lock() {
            *g = Some(Prepared { version: version.clone(), dmg, work, target, sampler });
        }
        Ok(PrepareResult { version, activity, next })
    }

    /// Поставить подготовленное. `mode` решает, можно ли закрыть открытый Claude.
    pub async fn apply(mode: ApplyMode, progress: ProgressFn) -> Result<InstallResult, String> {
        let (version, dmg, work, target, sampler) = {
            let g = PREPARED.lock().map_err(|e| e.to_string())?;
            let p = g.as_ref().ok_or("Обновление ещё не скачано - нажмите «Обновить»")?;
            (p.version.clone(), p.dmg.clone(), p.work.clone(), p.target.clone(), p.sampler.clone())
        };
        let p2 = progress.clone();
        let (version2, mnt) = (version.clone(), work.join("mnt"));
        let closed_by_us = tokio::task::spawn_blocking(move || -> Result<bool, String> {
            let mounted = mount(&dmg, &mnt)?;
            let new_app = mounted.0.join("Claude.app");
            // Файл лежал на диске - проверяем ещё раз перед установкой.
            verify(&new_app, &version2)?;
            let mut closed = false;
            if crate::claude_desktop::running() {
                match mode {
                    ApplyMode::Closed => return Err(NEEDS_CLOSE.into()),
                    ApplyMode::IfQuiet if sampler.activity().busy => return Err(BECAME_BUSY.into()),
                    _ => {}
                }
                (*p2)(Progress { stage: "close", done: 0, total: 0 });
                close_claude()?;
                closed = true;
            }
            (*p2)(Progress { stage: "install", done: 0, total: 0 });
            replace(&new_app, &target)?;
            Ok(closed)
        })
        .await
        .map_err(|e| e.to_string())??;
        if let Ok(mut g) = PREPARED.lock() {
            *g = None;
        }
        WAIT_GEN.fetch_add(1, Ordering::SeqCst);
        let _ = std::fs::remove_dir_all(&work);

        let mut res = InstallResult { version, relaunched: false, launch_error: None };
        // Снова открываем только то, что закрыли сами.
        if closed_by_us {
            (*progress)(Progress { stage: "launch", done: 0, total: 0 });
            let _ = crate::claude_proxy::wait_for_bridge().await;
            match tokio::task::spawn_blocking(crate::claude_desktop::launch).await.map_err(|e| e.to_string())? {
                Ok(()) => res.relaunched = true,
                Err(e) => res.launch_error = Some(e),
            }
        }
        Ok(res)
    }

    /// Ждать тишины: Claude закрыли - ставим; тихо QUIET_FOR_S подряд -
    /// закрываем и ставим. Ход - стадия "wait" (done - секунд тишины).
    pub async fn wait(progress: ProgressFn) -> Result<InstallResult, String> {
        let generation = WAIT_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        let sampler = {
            let g = PREPARED.lock().map_err(|e| e.to_string())?;
            g.as_ref().ok_or("Обновление ещё не скачано - нажмите «Обновить»")?.sampler.clone()
        };
        let start = std::time::Instant::now();
        let mut clock = QuietClock::default();
        loop {
            if WAIT_GEN.load(Ordering::SeqCst) != generation {
                return Err(WAIT_CANCELLED.into());
            }
            let s2 = sampler.clone();
            let act = tokio::task::spawn_blocking(move || s2.activity()).await.map_err(|e| e.to_string())?;
            let now = start.elapsed().as_secs_f64();
            if clock.tick(&act, now) {
                if WAIT_GEN.load(Ordering::SeqCst) != generation {
                    return Err(WAIT_CANCELLED.into());
                }
                let mode = if act.running { ApplyMode::IfQuiet } else { ApplyMode::Closed };
                // Человек мог как раз нажать «Обновить сейчас» - не ставим дважды.
                let Ok(_busy) = super::take_busy() else {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                };
                match apply(mode, progress.clone()).await {
                    // Работа началась в последний миг или Claude успели открыть - ждём дальше.
                    Err(e) if e == BECAME_BUSY || e == NEEDS_CLOSE => clock = QuietClock::default(),
                    r => return r,
                }
            }
            (*progress)(Progress { stage: "wait", done: clock.quiet_for(now) as u64, total: QUIET_FOR_S as u64 });
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }

    pub fn cancel_wait() {
        WAIT_GEN.fetch_add(1, Ordering::SeqCst);
    }

    /// Живая проверка без установки (Claude не закрывается и не меняется):
    /// версия у Anthropic, загрузка dmg через мост, подпись и нотаризация.
    /// cargo test live_claude_update -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_claude_update() {
        let info = check().await.expect("версия");
        println!("{info:?}");
        let (version, url) = latest().await.expect("адрес");
        let dir = std::env::temp_dir().join("clodhelper-live-claude-update");
        std::fs::create_dir_all(&dir).unwrap();
        let dmg = dir.join(format!("Claude-{version}.dmg"));
        download(&url, &dmg, &|p: Progress| {
            if p.done == p.total {
                println!("{p:?}");
            }
        })
        .await
        .expect("загрузка");
        let mounted = mount(&dmg, &dir.join("mnt")).expect("dmg");
        verify(&mounted.0.join("Claude.app"), &version).expect("подпись");
        println!("ok: {version} - подпись Anthropic, Gatekeeper принял");
    }
}

pub async fn check() -> Result<ClaudeUpdateInfo, String> {
    #[cfg(target_os = "macos")]
    {
        mac::check().await
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Обновление Claude из Clod Helper - только на macOS".into())
    }
}

/// Занято (загрузка или установка): второе нажатие не запускает вторую.
fn take_busy() -> Result<impl Drop, String> {
    use std::sync::atomic::Ordering;
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("Claude уже обновляется".into());
    }
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    Ok(Release)
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
const ONLY_MAC: &str = "Обновление Claude из Clod Helper - только на macOS";

/// Скачать и проверить обновление; заодно понять, идёт ли в Claude работа.
pub async fn prepare(progress: ProgressFn) -> Result<PrepareResult, String> {
    let _busy = take_busy()?;
    #[cfg(target_os = "macos")]
    {
        mac::prepare(progress).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = progress;
        Err(ONLY_MAC.into())
    }
}

/// Поставить скачанное.
pub async fn apply(mode: ApplyMode, progress: ProgressFn) -> Result<InstallResult, String> {
    let _busy = take_busy()?;
    #[cfg(target_os = "macos")]
    {
        mac::apply(mode, progress).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (mode, progress);
        Err(ONLY_MAC.into())
    }
}

/// Поставить, когда в Claude станет тихо или его закроют.
pub async fn wait(progress: ProgressFn) -> Result<InstallResult, String> {
    #[cfg(target_os = "macos")]
    {
        mac::wait(progress).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = progress;
        Err(ONLY_MAC.into())
    }
}

pub fn cancel_wait() {
    #[cfg(target_os = "macos")]
    mac::cancel_wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_anthropic_dmg_urls() {
        let ok = "https://downloads.claude.ai/releases/darwin/universal/19.28495.1/Claude-be6e82c95ab7bafdada597dc61e8c231289b62a4.dmg";
        assert_eq!(parse_location(ok).map(|(v, _)| v).as_deref(), Some("19.28495.1"));
        for bad in [
            "http://downloads.claude.ai/releases/darwin/universal/1.0.0/Claude.dmg",
            "https://downloads.claude.ai.evil.com/releases/darwin/universal/1.0.0/Claude.dmg",
            "https://evil.com/releases/darwin/universal/1.0.0/Claude.dmg",
            "https://downloads.claude.ai:8443/releases/darwin/universal/1.0.0/Claude.dmg",
            "https://downloads.claude.ai/releases/win32/x64/1.0.0/Claude.exe",
            "https://downloads.claude.ai/releases/darwin/universal/1.0.0/Claude.zip",
            "https://downloads.claude.ai/releases/darwin/universal/1..0/Claude.dmg",
            "https://downloads.claude.ai/releases/darwin/universal/latest/Claude.dmg",
            "https://downloads.claude.ai/releases/darwin/universal/1.0.0/x/Claude.dmg",
            "",
        ] {
            assert!(parse_location(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn compares_versions_by_numbers() {
        assert!(is_newer("19.28495.1", "4.16336.0"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(is_newer("1.0.1", "1.0"));
        assert!(!is_newer("1.0", "1.0.0"));
        assert!(!is_newer("1.2.3", "1.2.3"));
        assert!(!is_newer("1.2.3", "1.3.0"));
    }

    fn act(running: bool, busy: bool) -> crate::claude_activity::Activity {
        crate::claude_activity::Activity { running, busy, ..Default::default() }
    }

    #[test]
    fn closes_claude_only_when_quiet_or_asked() {
        assert_eq!(decide(&act(false, false)), Next::Install);
        assert_eq!(decide(&act(true, false)), Next::Countdown);
        assert_eq!(decide(&act(true, true)), Next::Ask);
        // Режимы из UI.
        let m: ApplyMode = serde_json::from_str("\"if_quiet\"").unwrap();
        assert_eq!(m, ApplyMode::IfQuiet);
        assert!(serde_json::from_str::<ApplyMode>("\"force\"").is_err());
    }

    #[test]
    fn waiting_needs_two_quiet_minutes_in_a_row() {
        let mut c = QuietClock::default();
        assert!(!c.tick(&act(true, false), 0.0));
        assert!(!c.tick(&act(true, false), 60.0));
        // Работа сбрасывает счёт.
        assert!(!c.tick(&act(true, true), 90.0));
        assert!(!c.tick(&act(true, false), 100.0));
        assert!(!c.tick(&act(true, false), 210.0));
        assert_eq!(c.quiet_for(210.0), 110.0);
        assert!(c.tick(&act(true, false), 220.0));
        // Claude закрыли - ставим сразу.
        assert!(QuietClock::default().tick(&act(false, false), 0.0));
    }

    #[test]
    fn reads_signer_from_codesign() {
        let out = "Executable=/Volumes/Claude/Claude.app/Contents/MacOS/Claude\nIdentifier=com.anthropic.claudefordesktop\nFormat=app bundle with Mach-O universal (x86_64 arm64)\nAuthority=Developer ID Application: Anthropic PBC (Q6L2SF6YDW)\nTeamIdentifier=Q6L2SF6YDW\n";
        assert_eq!(signer_of(out), (Some("Q6L2SF6YDW".into()), Some("com.anthropic.claudefordesktop".into())));
        assert_eq!(signer_of("Identifier=x\nTeamIdentifier=not set\n"), (None, Some("x".into())));
    }
}
