//! Claude Desktop discovery and launch. Store paths are resolved again on
//! every launch.
//!   - Windows: всё делает сама программа (без PowerShell); ярлык «Claude
//!     Desktop (proxy)» запускает Clod Helper с флагом LAUNCH_FLAG;
//!   - macOS: sh-лаунчер, общий с ярлыком;
//!   - Linux: как Windows - всё делает сама программа, ярлык .desktop
//!     запускает Clod Helper с флагом LAUNCH_FLAG. Официальная бета для
//!     Linux (пакет claude-desktop) штатной политики прокси не имеет: прокси
//!     задаёт флаг запуска и переменные окружения.

use std::{
    path::PathBuf,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Deserialize;

use crate::apps::{AppProfile, LaunchKind};

pub const PROFILE_ID: &str = "claude-desktop";
pub const PROXY_PORT: u16 = 8890;
/// macOS: exe_path - путь к бандлу `Claude.app`.
#[cfg(target_os = "macos")]
const LAUNCHER: &str = include_str!("../resources/claude-desktop-launch.sh");
static INSTALL_CACHE: Mutex<Option<(Instant, Option<Installation>)>> = Mutex::new(None);

#[derive(Debug, Clone, Deserialize)]
pub struct Installation {
    pub exe_path: String,
    pub app_id: Option<String>,
    pub kind: LaunchKind,
}

#[cfg(target_os = "macos")]
const DETECT_ARGS: &str = "--detect-only";

/// Порт зашит в sh-лаунчер (8890), как и в его проверке /healthz.
#[cfg(target_os = "macos")]
fn launch_args() -> String {
    String::new()
}

/// macOS: тот же лаунчер, что у ярлыка, - через stdin, без временных файлов.
#[cfg(target_os = "macos")]
fn run_script(arguments: &str) -> Result<String, String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("/bin/sh")
        .arg("-s")
        .arg("--")
        .args(arguments.split_whitespace())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Не удалось запустить Claude Desktop: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(LAUNCHER.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("Не удалось запустить Claude Desktop: {e}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if error.is_empty() {
            "Не удалось запустить Claude Desktop через прокси".into()
        } else {
            error
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(target_os = "macos")]
pub fn detect_fresh() -> Result<Option<Installation>, String> {
    let json = run_script(DETECT_ARGS)?;
    serde_json::from_str(&json)
        .map_err(|e| format!("Не удалось определить установку Claude Desktop: {e}"))
}

/// Linux: пакет claude-desktop (apt-репозиторий Anthropic) - его ярлык в
/// меню или команда claude-desktop. Claude Code CLI (`claude`) - не он.
#[cfg(target_os = "linux")]
pub fn detect_fresh() -> Result<Option<Installation>, String> {
    let exe = crate::linux::find_program(
        &["claude-desktop.desktop", "com.anthropic.claude-desktop.desktop", "com.anthropic.Claude.desktop"],
        &["/usr/bin/claude-desktop", "/usr/lib/claude-desktop/claude-desktop", "/opt/Claude/claude-desktop"],
    );
    Ok(exe.map(|p| Installation { exe_path: p.to_string_lossy().to_string(), app_id: None, kind: LaunchKind::ExeFlag }))
}

/// Windows: та же логика, что Resolve-ClaudeDesktopInstallation прежнего
/// claude-desktop-launch.ps1, но без PowerShell (Get-AppxPackage - секунды
/// на каждый опрос): пакет Store из реестра пакетов пользователя (новые
/// версии первыми), иначе известные папки установщика.
#[cfg(target_os = "windows")]
pub fn detect_fresh() -> Result<Option<Installation>, String> {
    let found = |path: PathBuf, app_id: Option<String>, kind: LaunchKind| {
        Ok(Some(Installation { exe_path: path.to_string_lossy().to_string(), app_id, kind }))
    };
    // Современный пакет Store; старые сборки MSIX назывались «Claude».
    for name in ["AnthropicPBC.Claude", "Claude"] {
        for package in crate::win::store_packages(name) {
            if let Some((exe, id)) = crate::win::manifest_app(&package.root, "Claude.exe") {
                let path = package.root.join(&exe);
                if path.is_file() {
                    return found(path, Some(format!("{}!{id}", package.family())), LaunchKind::Msix);
                }
            }
            // Повреждённый манифест не должен прятать рабочий exe.
            for rel in ["app\\Claude.exe", "Claude.exe"] {
                let path = package.root.join(rel);
                if path.is_file() {
                    return found(path, None, LaunchKind::Msix);
                }
            }
        }
    }
    // Только известные папки установщика - Claude Code CLI из PATH не берём.
    let Some(local) = dirs::data_local_dir() else { return Ok(None) };
    for rel in ["AnthropicClaude", "Claude", "Programs\\claude-desktop", "Programs\\Claude", "Programs\\AnthropicClaude"] {
        let root = local.join(rel);
        let direct = root.join("Claude.exe");
        if direct.is_file() {
            return found(direct, None, LaunchKind::ExeFlag);
        }
        // Squirrel оставляет несколько app-* после обновлений - новейшая версия.
        let mut versions: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let dir = e.file_name().to_string_lossy().to_string();
                let version = dir.strip_prefix("app-")?.split('-').next()?.to_string();
                let key = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
                Some((key, e.path().join("Claude.exe")))
            })
            .filter(|(_, exe)| exe.is_file())
            .collect();
        versions.sort();
        if let Some((_, exe)) = versions.pop() {
            return found(exe, None, LaunchKind::ExeFlag);
        }
    }
    Ok(None)
}

/// Проверка без кэша, с записью в кэш: мастер ждёт установку Claude Desktop,
/// и после находки остальной код не должен минуту видеть старое «нет».
pub fn detect_now() -> Option<Installation> {
    let installation = detect_fresh().ok().flatten();
    if let Ok(mut guard) = INSTALL_CACHE.lock() {
        *guard = Some((Instant::now(), installation.clone()));
    }
    installation
}

pub fn detect() -> Option<Installation> {
    let mut guard = INSTALL_CACHE.lock().ok()?;
    if let Some((time, installation)) = guard.as_ref() {
        if time.elapsed() < Duration::from_secs(60)
            && installation
                .as_ref()
                .map_or(true, |i| PathBuf::from(&i.exe_path).exists())
        {
            return installation.clone();
        }
    }
    let installation = match detect_fresh() {
        Ok(found) => found,
        // Проверка сама не прошла (скрипт macOS не ответил): прежняя находка,
        // если её файл на месте. Разовый сбой не должен прятать выбранный
        // Claude Desktop из «Приложений» и трея.
        Err(_) => guard
            .as_ref()
            .and_then(|(_, i)| i.clone())
            .filter(|i| PathBuf::from(&i.exe_path).exists()),
    };
    *guard = Some((Instant::now(), installation.clone()));
    installation
}

pub fn preset() -> AppProfile {
    let installation = detect();
    AppProfile {
        id: PROFILE_ID.into(),
        name: "Claude Desktop".into(),
        kind: installation
            .as_ref()
            .map(|i| i.kind.clone())
            .unwrap_or(if cfg!(target_os = "windows") {
                LaunchKind::Msix
            } else {
                LaunchKind::ExeFlag
            }),
        exe_path: installation.as_ref().map(|i| i.exe_path.clone()),
        app_id: installation.and_then(|i| i.app_id),
        process_names: vec![if cfg!(target_os = "windows") {
            "Claude.exe"
        } else if cfg!(target_os = "linux") {
            "claude-desktop"
        } else {
            "Claude"
        }
        .into()],
        enabled: false,
        builtin: true,
        hidden: false,
        proxy: None,
        full_proxy: None,
        no_proxy: false,
    }
}

#[cfg(target_os = "macos")]
pub fn launch() -> Result<(), String> {
    // The launcher checks the bridge and rejects existing Desktop processes:
    // Electron's single-instance handoff would otherwise ignore the proxy flag.
    run_script(&launch_args()).map(|_| ())
}

/// Флаг командной строки: ярлык «Claude Desktop (proxy)» запускает Clod
/// Helper без окна, он проверяет мост и политику и открывает Claude Desktop.
#[cfg(not(target_os = "macos"))]
pub const LAUNCH_FLAG: &str = "--launch-claude-desktop";

/// Windows: запуск Claude Desktop через мост - перенос
/// Invoke-ClaudeDesktopProxy прежнего claude-desktop-launch.ps1 с теми же
/// проверками и текстами. Уже открытый Claude Desktop не перезапускается:
/// Electron отдал бы запуск открытому окну без прокси.
#[cfg(target_os = "windows")]
pub fn launch() -> Result<(), String> {
    let installation = detect_fresh()?.ok_or_else(|| {
        "Claude Desktop не найден. Установите приложение из Microsoft Store или с claude.ai/download.".to_string()
    })?;
    let msix = matches!(installation.kind, LaunchKind::Msix);
    if !crate::apps::pids_where("claude.exe", |path| same_install(&installation.exe_path, msix, path)).is_empty() {
        return Err("Claude Desktop уже запущен. Полностью закройте его через значок в трее Windows (Quit / Выход), затем снова запустите через Clod Helper или ярлык Claude Desktop (proxy). Это нужно, чтобы приложение применило прокси.".into());
    }
    if !bridge_ready(PROXY_PORT, Duration::from_millis(4000)) {
        return Err(format!(
            "Мост Claude на 127.0.0.1:{PROXY_PORT} не подтвердил работу без DIRECT. Откройте Clod Helper → Приложения → Claude Desktop → «Подключить»."
        ));
    }
    if !policy_ready() {
        return Err("Штатный прокси Claude ещё не настроен или изменён другой программой. Откройте Clod Helper → Приложения → Claude Desktop → «Подключить».".into());
    }
    let proxy = format!("http://127.0.0.1:{PROXY_PORT}");
    let exe = PathBuf::from(&installation.exe_path);
    let mut cmd = Command::new(&exe);
    cmd.arg(format!("--proxy-server={proxy}"))
        .env("HTTP_PROXY", &proxy)
        .env("HTTPS_PROXY", &proxy)
        .env("ALL_PROXY", &proxy)
        .env("NO_PROXY", crate::env_proxy::NO_PROXY_LOCAL)
        .env(crate::env_proxy::NODE_KEY, "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            // Store-версия: на части систем Windows запрещает запускать exe из
            // WindowsApps напрямую («Access is denied»). Прокси уже задан
            // политикой (проверена выше) - запускаем штатно, как из меню «Пуск».
            let Some(app_id) = &installation.app_id else {
                return Err(format!("Не удалось запустить Claude Desktop: {e}"));
            };
            return Command::new("explorer.exe")
                .arg(format!("shell:AppsFolder\\{app_id}"))
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Не удалось запустить Claude Desktop: {e}"));
        }
    };
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(750) {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => {
                return Err(format!(
                    "Claude Desktop завершился при запуске (код {}). Полностью закройте Claude через трей и повторите запуск.",
                    status.code().unwrap_or(-1)
                ));
            }
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    Ok(())
}

/// Linux: запуск Claude Desktop через строгий вход моста - те же проверки и
/// тексты, что на Windows, кроме политики (её у бета-версии для Linux нет).
#[cfg(target_os = "linux")]
pub fn launch() -> Result<(), String> {
    let installation = detect_fresh()?.ok_or_else(|| {
        "Claude Desktop не найден. Установите его по инструкции на claude.ai/download (пакет claude-desktop).".to_string()
    })?;
    if running() {
        return Err("Claude Desktop уже запущен. Полностью закройте его (меню Claude - Выход), затем снова запустите через Clod Helper или ярлык Claude Desktop (proxy). Это нужно, чтобы приложение применило прокси.".into());
    }
    if !bridge_ready(PROXY_PORT, Duration::from_millis(4000)) {
        return Err(format!(
            "Мост Claude на 127.0.0.1:{PROXY_PORT} не подтвердил работу без DIRECT. Откройте Clod Helper - Приложения - Claude Desktop - «Подключить»."
        ));
    }
    let proxy = format!("http://127.0.0.1:{PROXY_PORT}");
    let mut cmd = Command::new(&installation.exe_path);
    cmd.arg(format!("--proxy-server={proxy}"))
        // WebRTC мимо прокси: на Linux нет запрета UDP (leak_guard), флаг -
        // единственная защита.
        .arg("--force-webrtc-ip-handling-policy=disable_non_proxied_udp")
        .env("HTTP_PROXY", &proxy)
        .env("HTTPS_PROXY", &proxy)
        .env("ALL_PROXY", &proxy)
        .env("NO_PROXY", crate::env_proxy::NO_PROXY_LOCAL)
        .env(crate::env_proxy::NODE_KEY, "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Не удалось запустить Claude Desktop: {e}"))?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(750) {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => {
                return Err(format!(
                    "Claude Desktop завершился при запуске (код {}). Полностью закройте Claude и повторите запуск.",
                    status.code().unwrap_or(-1)
                ));
            }
            Ok(Some(_)) | Err(_) => return Ok(()),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    crate::linux::reap(child);
    Ok(())
}

/// Мост Claude отвечает и подтверждает режим без DIRECT - как
/// Test-ClaudeDesktopBridge: попытки до `timeout`, каждая не дольше 700 мс.
#[cfg(not(target_os = "macos"))]
fn bridge_ready(port: u16, timeout: Duration) -> bool {
    let started = Instant::now();
    loop {
        let left = timeout.saturating_sub(started.elapsed()).max(Duration::from_millis(1));
        // Мост ещё запускается (нет ответа, не 2xx, не JSON) - повторяем.
        let health = healthz(port, left.min(Duration::from_millis(700)))
            .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok());
        if let Some(health) = health {
            return crate::claude_proxy::validate_health(&health).is_ok();
        }
        if started.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Ответ /healthz моста (тело при коде 2xx); None - мост не ответил.
#[cfg(not(target_os = "macos"))]
fn healthz(port: u16, timeout: Duration) -> Option<String> {
    use std::io::{Read, Write};
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = std::net::TcpStream::connect_timeout(&addr, timeout).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    let request = format!("GET /healthz HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut raw = Vec::new();
    let _ = stream.take(1 << 20).read_to_end(&mut raw);
    http_body(&raw)
}

/// Тело HTTP-ответа с кодом 2xx (Content-Length или chunked).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn http_body(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n")?;
    let mut lines = head.lines();
    let code: u16 = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    if !(200..300).contains(&code) {
        return None;
    }
    let chunked = lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    if !chunked {
        return Some(body.to_string());
    }
    let mut out = String::new();
    let mut rest = body;
    loop {
        let (size, tail) = rest.split_once("\r\n")?;
        let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        if size == 0 {
            return Some(out);
        }
        out.push_str(tail.get(..size)?);
        rest = tail.get(size..)?.strip_prefix("\r\n")?;
    }
}

/// Политика Claude указывает на мост - как Test-ClaudeDesktopProxyPolicy:
/// любая PAC-политика (даже пустая) требует «Подключить» заново.
#[cfg(target_os = "windows")]
fn policy_ready() -> bool {
    use crate::win::{hklm, value};
    let key = r"SOFTWARE\Policies\Claude";
    !value(&hklm(), key, "egressProxyPacUrl").exists()
        && value(&hklm(), key, "egressProxyUrl").is_str(&format!("http://127.0.0.1:{PROXY_PORT}"))
}

/// Режим ярлыка: `args` - аргументы после имени программы. None - обычный
/// запуск. Ошибка - в окне сообщения (у ярлыка нет другого способа сказать).
#[cfg(not(target_os = "macos"))]
pub fn launch_cli(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some(LAUNCH_FLAG) {
        return None;
    }
    #[cfg(target_os = "windows")]
    crate::win::allow_foreground();
    Some(match launch() {
        Ok(()) => 0,
        Err(message) => {
            #[cfg(target_os = "windows")]
            crate::win::message_box("Claude Desktop - прокси", &message);
            #[cfg(target_os = "linux")]
            crate::linux::message_box("Claude Desktop - прокси", &message);
            1
        }
    })
}

/// Claude Desktop открыт мимо прокси: не ошибка, а предложение. Интерфейс
/// узнаёт его по точному тексту и показывает кнопку «Перезапустить», в
/// отчёты об ошибках оно не уходит.
pub const RESTART_OFFER: &str = "Claude Desktop открыт без прокси. Перезапустить его с прокси?";

/// Лаунчер отказал, потому что Claude Desktop уже открыт (его увидел
/// скрипт, а детект - нет: например, гонка с запуском).
pub fn is_already_running_error(e: &str) -> bool {
    e.contains("Claude Desktop уже запущен")
}

/// Процесс по этому пути - та же установка Claude Desktop, как в
/// Test-ClaudeDesktopRunning лаунчера: тот же exe, прежняя версия пакета
/// Store (обновление из Store оставляет старую версию открытой) или
/// соседняя папка app-* установщика.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn same_install(installed: &str, msix: bool, process: &str) -> bool {
    let (installed, process) = (installed.to_lowercase(), process.to_lowercase());
    if installed == process {
        return true;
    }
    let parts: Vec<&str> = process.split('\\').collect();
    let n = parts.len();
    if msix && n >= 3 && parts[n - 1] == "claude.exe" {
        let pkg = if parts[n - 2] == "app" { parts[n - 3] } else { parts[n - 2] };
        if pkg.starts_with("anthropicpbc.claude_") || pkg.starts_with("claude_") {
            return true;
        }
    }
    // Папка exe и всё, что выше неё.
    let split = |p: &str| -> Option<(String, String)> {
        let (dir, _) = p.rsplit_once('\\')?;
        let (root, leaf) = dir.rsplit_once('\\')?;
        Some((leaf.to_string(), root.to_string()))
    };
    match (split(&installed), split(&process)) {
        (Some((a, ra)), Some((b, rb))) => a.starts_with("app-") && b.starts_with("app-") && ra == rb,
        _ => false,
    }
}

/// PID открытого Claude Desktop этой установки (claude.exe Claude Code в
/// терминалах не считается: у него другой путь).
#[cfg(target_os = "windows")]
pub fn running_pids() -> Vec<u32> {
    let Some(i) = detect() else { return Vec::new() };
    let msix = matches!(i.kind, LaunchKind::Msix);
    crate::apps::pids_where("claude.exe", |path| same_install(&i.exe_path, msix, path))
}

/// Открыт ли Claude Desktop этой установки, в том числе прежняя версия.
pub fn running() -> bool {
    #[cfg(target_os = "windows")]
    {
        !running_pids().is_empty()
    }
    #[cfg(target_os = "linux")]
    {
        let Some(i) = detect() else { return false };
        !crate::apps::program_pids(std::path::Path::new(&i.exe_path)).is_empty()
    }
    #[cfg(target_os = "macos")]
    {
        let Some(i) = detect() else { return false };
        let app = i.exe_path.trim_end_matches('/');
        Command::new("/usr/bin/pgrep")
            .args(["-f", &format!("{app}/Contents/MacOS/Claude")])
            .output()
            .is_ok_and(|o| o.status.success())
    }
}

/// Вывести уже открытый Claude Desktop вперёд. Повторный запуск Electron
/// отдаёт открытому окну и сразу выходит, прокси при этом не меняется.
pub fn focus() -> Result<(), String> {
    let i = detect().ok_or_else(|| "Claude Desktop не найден".to_string())?;
    #[cfg(target_os = "windows")]
    let mut cmd = match &i.app_id {
        Some(id) => {
            let mut c = Command::new("explorer.exe");
            c.arg(format!("shell:AppsFolder\\{id}"));
            c
        }
        None => Command::new(&i.exe_path),
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("/usr/bin/open");
        c.arg(&i.exe_path);
        c
    };
    // Linux: повторный запуск Electron отдаёт открытому окну и выходит.
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new(&i.exe_path);
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Не удалось открыть Claude Desktop: {e}"))
}

/// macOS: install a stable launcher script for the .app shortcut wrapper.
/// Windows и Linux такого файла не нужно: ярлык запускает сам Clod Helper.
#[cfg(target_os = "macos")]
pub fn install_launcher() -> Result<PathBuf, String> {
    let dir = dirs::data_local_dir()
        .ok_or_else(|| "Не найдена папка LOCALAPPDATA".to_string())?
        .join("ClaudeDesktopProxy");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать папку запуска Claude: {e}"))?;
    let path = dir.join("claude-desktop-launch.sh");
    std::fs::write(&path, LAUNCHER).map_err(|e| format!("Не удалось сохранить запуск Claude: {e}"))?;
    crate::macos::set_mode(&path, 0o755);
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_install_matches_launcher_rules() {
        let store = r"C:\Program Files\WindowsApps\AnthropicPBC.Claude_1.2.0.0_x64__fnn82j28hfe8t\app\Claude.exe";
        let old = r"C:\Program Files\WindowsApps\AnthropicPBC.Claude_1.1.0.0_x64__fnn82j28hfe8t\app\claude.exe";
        assert!(same_install(store, true, store));
        assert!(same_install(store, true, old), "прежняя версия пакета Store");
        assert!(!same_install(store, true, r"C:\Users\u\.local\bin\claude.exe"), "Claude Code в терминале");
        let sq = r"C:\Users\u\AppData\Local\AnthropicClaude\app-0.9.3\claude.exe";
        assert!(same_install(sq, false, r"C:\Users\u\AppData\Local\AnthropicClaude\app-0.9.2\Claude.exe"));
        assert!(!same_install(sq, false, r"C:\Users\u\AppData\Local\Other\app-1\claude.exe"));
        assert!(!same_install(sq, false, old), "у установщика пакет Store не считается");
        assert!(is_already_running_error("Claude Desktop уже запущен. Полностью закройте его"));
        assert!(!is_already_running_error(RESTART_OFFER));
    }

    #[test]
    fn accepts_store_manifest_identity_and_legacy_installation() {
        let store: Installation = serde_json::from_str(r#"{"exe_path":"C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_2\\app\\claude.exe","app_id":"AnthropicPBC.Claude_fnn82j28hfe8t!Claude","kind":"msix"}"#).unwrap();
        assert_eq!(store.kind, LaunchKind::Msix);
        assert!(store.app_id.unwrap().ends_with("!Claude"));
        let legacy: Installation = serde_json::from_str(r#"{"exe_path":"C:\\Users\\Иван\\AppData\\Local\\AnthropicClaude\\claude.exe","app_id":null,"kind":"exe_flag"}"#).unwrap();
        assert_eq!(legacy.kind, LaunchKind::ExeFlag);
        assert!(legacy.app_id.is_none());
        assert!(serde_json::from_str::<Option<Installation>>("null")
            .unwrap()
            .is_none());
    }

    /// Ответ моста: только 2xx, обычное тело и chunked.
    #[test]
    fn health_response_body() {
        let ok = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(http_body(ok).as_deref(), Some("{}"));
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n{\"a\r\n4\r\n\":1}\r\n0\r\n\r\n";
        assert_eq!(http_body(chunked).as_deref(), Some("{\"a\":1}"));
        assert_eq!(http_body(b"HTTP/1.1 503 Busy\r\n\r\n{}"), None);
        assert_eq!(http_body(b"garbage"), None);
    }

    /// Мост не отвечает - запуск не идёт дальше проверки (порт закрыт).
    #[test]
    #[cfg(target_os = "windows")]
    fn silent_port_is_not_a_bridge() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert!(!bridge_ready(port, Duration::from_millis(300)));
    }

    #[test]
    #[ignore = "read-only smoke test requiring a locally installed Claude Desktop"]
    fn detects_installed_desktop() {
        let installation = detect_fresh()
            .unwrap()
            .expect("Claude Desktop must be installed");
        assert!(PathBuf::from(&installation.exe_path).is_file());
        assert!(installation.exe_path.to_lowercase().ends_with("claude.exe"));
        if installation.kind == LaunchKind::Msix {
            assert!(installation.app_id.unwrap().contains("!Claude"));
        }
    }
}
