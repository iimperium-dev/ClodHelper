//! Режим «Без прокси»: программа открывается без переменных прокси.
//!
//! Clod Helper ставит глобальные HTTP_PROXY / HTTPS_PROXY / NO_PROXY /
//! NODE_USE_ENV_PROXY (env_proxy.rs). Часть программ (антидетект-браузеры)
//! с ними не запускается. Для них - запуск без этих переменных, а всё
//! остальное продолжает ходить через мост:
//! - «Открыть» в Clod Helper: дочерний процесс без переменных прокси;
//! - ярлык «<Имя> (без прокси)» на рабочем столе:
//!   Windows - ярлык на сам Clod Helper с `--launch-direct "<путь>"`
//!   (Clod Helper запускает программу и сразу выходит, окна не открывает);
//!   macOS - .app-обёртка: скрипт запускает бинарь бандла через
//!   `env -u ...` (через `open` нельзя - LaunchServices вернёт переменные
//!   launchd);
//!   Linux - .desktop с `Exec=env -u ... <программа>`.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::apps::{desktop_dir, AppProfile, LaunchKind, SHORTCUT_EXT};

/// Переменные, которых у программы в режиме «Без прокси» нет.
pub const PROXY_VARS: [&str; 9] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "http_proxy",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
    crate::env_proxy::NODE_KEY,
];

/// Аргумент Clod Helper для ярлыка Windows: открыть программу без прокси.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub const FLAG: &str = "--launch-direct";

/// Программа без своего файла (только из магазина Windows) или со своим
/// способом подключения.
pub const UNSUPPORTED: &str = "Эту программу пока нельзя открывать без прокси";

/// Имя ярлыка: «<Имя> (без прокси)».
pub fn shortcut_name(name: &str) -> String {
    format!("{name} (без прокси)")
}

/// Ярлык на рабочем столе.
pub fn shortcut_path(name: &str) -> Option<PathBuf> {
    Some(desktop_dir()?.join(format!("{}.{SHORTCUT_EXT}", shortcut_name(name))))
}

pub fn has_shortcut(name: &str) -> bool {
    shortcut_path(name).is_some_and(|p| p.exists())
}

/// Можно ли включить режим для строки (без обращения к диску).
pub fn supported(p: &AppProfile) -> bool {
    p.id != crate::claude_desktop::PROFILE_ID && p.kind != LaunchKind::Msix
}

/// Файл программы (exe, .app или исполняемый файл), который откроется.
pub fn target_of(p: &AppProfile) -> Result<String, String> {
    if !supported(p) {
        return Err(UNSUPPORTED.into());
    }
    crate::apps::profile_file(p).ok_or_else(|| format!("{} не найден на этом ПК", p.name))
}

/// Убрать переменные прокси из окружения команды.
pub fn strip_env(cmd: &mut Command) {
    for key in PROXY_VARS {
        cmd.env_remove(key);
    }
}

/// «Открыть» в Clod Helper.
pub fn launch(p: &AppProfile) -> Result<(), String> {
    let target = target_of(p)?;
    #[cfg(target_os = "windows")]
    crate::win::allow_foreground();
    spawn(Path::new(&target), &p.name)
}

/// Запустить программу без переменных прокси.
pub fn spawn(target: &Path, name: &str) -> Result<(), String> {
    crate::apps::spawn_app(target, |prog| command_for(prog), name, false)
}

/// Команда запуска без переменных прокси.
fn command_for(prog: &Path) -> Command {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        // Бандл: через тот же скрипт, что и в ярлыке.
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(mac_script(&prog.to_string_lossy()));
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = Command::new(prog);
    if let Some(dir) = prog.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    strip_env(&mut cmd);
    cmd
}

// ─── Windows: ярлык на Clod Helper ───────────────────────────────

/// Аргументы ярлыка Windows. Кавычек в пути Windows не бывает.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn lnk_args(target: &str) -> String {
    format!("{FLAG} \"{target}\"")
}

/// Путь программы из аргументов Clod Helper (после имени программы).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn parse_cli(args: &[String]) -> Option<&str> {
    match args {
        [flag, target, ..] if flag == FLAG && !target.trim().is_empty() => Some(target.as_str()),
        _ => None,
    }
}

/// Режим ярлыка: запустить программу и выйти, не открывая окно Clod Helper.
/// None - обычный запуск. Ошибка - в окне сообщения.
#[cfg(target_os = "windows")]
pub fn cli(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some(FLAG) {
        return None;
    }
    let result = match parse_cli(args) {
        None => Err("Ярлык без пути к программе. Создайте его заново в Clod Helper".to_string()),
        Some(target) => {
            let path = Path::new(target);
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| target.to_string());
            if path.is_file() {
                crate::win::allow_foreground();
                spawn(path, &name)
            } else {
                Err(format!("{name} не найден по пути {target}"))
            }
        }
    };
    Some(match result {
        Ok(()) => 0,
        Err(message) => {
            crate::win::message_box("Clod Helper", &message);
            1
        }
    })
}

// ─── macOS: .app-обёртка ─────────────────────────────────────────

/// Скрипт запуска без переменных прокси. Бандл (.app) - его бинарь из
/// Contents/MacOS (имя читаем при запуске: обновление программы его не
/// ломает); иначе - сам файл.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn mac_script(app: &str) -> String {
    let unset: String = PROXY_VARS.iter().map(|k| format!(" -u {k}")).collect();
    let app_q = sh_quote(app);
    if app.trim_end_matches('/').ends_with(".app") {
        format!(
            "APP={app_q}\n\
             BIN=$(/usr/bin/defaults read \"$APP/Contents/Info\" CFBundleExecutable 2>/dev/null)\n\
             [ -n \"$BIN\" ] || BIN=$(/bin/ls \"$APP/Contents/MacOS\" | /usr/bin/head -n 1)\n\
             exec /usr/bin/env{unset} \"$APP/Contents/MacOS/$BIN\""
        )
    } else {
        format!("exec /usr/bin/env{unset} {app_q}")
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

// ─── Linux: .desktop ─────────────────────────────────────────────

/// Строка Exec ярлыка: `env -u ... <программа>`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn linux_exec(app: &str) -> Vec<String> {
    let mut v = vec!["env".to_string()];
    for k in PROXY_VARS {
        v.push("-u".into());
        v.push(k.into());
    }
    v.push(app.into());
    v
}

/// Наш ли это .desktop-ярлык (чужой с тем же именем не удаляем).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn is_our_desktop_file(text: &str) -> bool {
    text.lines().any(|l| l.trim() == "X-ClodHelper=1")
}

// ─── Ярлык ───────────────────────────────────────────────────────

/// Создать ярлык «<Имя> (без прокси)» на рабочем столе. Возвращает путь.
pub fn create_shortcut(p: &AppProfile) -> Result<String, String> {
    let target = target_of(p)?;
    let dest = shortcut_path(&p.name).ok_or_else(|| "Не нашёл папку рабочего стола".to_string())?;
    write_shortcut(p, &target, &dest)?;
    Ok(dest.to_string_lossy().to_string())
}

#[cfg(target_os = "windows")]
fn write_shortcut(_p: &AppProfile, target: &str, dest: &Path) -> Result<(), String> {
    let helper = std::env::current_exe().map_err(|e| format!("Не найден файл Clod Helper: {e}"))?;
    crate::wincom::create_shortcut(dest, &helper.to_string_lossy(), &lnk_args(target), target)
}

#[cfg(target_os = "macos")]
fn write_shortcut(p: &AppProfile, target: &str, dest: &Path) -> Result<(), String> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    crate::macos::create_app_wrapper(dest, &shortcut_name(&p.name), &mac_script(target), Some(Path::new(target)))
}

#[cfg(target_os = "linux")]
fn write_shortcut(p: &AppProfile, target: &str, dest: &Path) -> Result<(), String> {
    // Папка рабочего стола из настроек XDG может быть ещё не создана.
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let icon = crate::linux::entry_for_program(target).and_then(|e| e.icon);
    let text = crate::linux::shortcut_text(
        &shortcut_name(&p.name),
        &linux_exec(target),
        icon.as_deref(),
        "Запуск без прокси через Clod Helper",
    );
    crate::linux::write_private(dest, &text, 0o755)?;
    crate::linux::trust_desktop_file(dest);
    Ok(())
}

/// Убрать ярлык «<Имя> (без прокси)», если он наш. Нет ярлыка - не ошибка.
pub fn remove_shortcut(name: &str) -> Result<(), String> {
    let Some(path) = shortcut_path(name) else { return Ok(()) };
    if !path.exists() || !is_ours(&path) {
        return Ok(());
    }
    let r = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    r.map_err(|e| format!("Не удалось убрать ярлык: {e}"))
}

#[cfg(target_os = "windows")]
fn is_ours(path: &Path) -> bool {
    let dir = path.parent().unwrap_or(Path::new(""));
    std::fs::read(path)
        .ok()
        .and_then(|b| crate::lnk::parse(&b, dir))
        .is_some_and(|l| l.args.starts_with(FLAG))
}

#[cfg(target_os = "macos")]
fn is_ours(path: &Path) -> bool {
    std::fs::read_to_string(path.join("Contents/MacOS/launcher")).is_ok_and(|t| t.contains("/usr/bin/env -u"))
}

#[cfg(target_os = "linux")]
fn is_ours(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| is_our_desktop_file(&t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_proxy_vars_are_removed() {
        for k in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "http_proxy",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
            "NODE_USE_ENV_PROXY",
        ] {
            assert!(PROXY_VARS.contains(&k), "{k}");
        }
        let mut cmd = Command::new("prog");
        cmd.env("HTTP_PROXY", "http://127.0.0.1:8889");
        strip_env(&mut cmd);
        let removed: Vec<String> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().to_string())
            .collect();
        // Windows сравнивает имена без учёта регистра: пары сливаются.
        let want = if cfg!(target_os = "windows") { 5 } else { 9 };
        assert_eq!(removed.len(), want, "{removed:?}");
        assert!(removed.iter().any(|k| k.eq_ignore_ascii_case("NODE_USE_ENV_PROXY")));
        assert!(!cmd.get_envs().any(|(_, v)| v.is_some()), "заданная переменная тоже снята");
    }

    #[test]
    fn shortcut_name_is_readable() {
        assert_eq!(shortcut_name("Dolphin Anty"), "Dolphin Anty (без прокси)");
    }

    #[test]
    fn windows_shortcut_roundtrip() {
        let target = r"C:\Users\me\AppData\Local\Programs\Dolphin Anty\Dolphin Anty.exe";
        let args = lnk_args(target);
        assert_eq!(args, format!("--launch-direct \"{target}\""));
        // Так Windows разберёт строку аргументов ярлыка.
        let argv = vec![FLAG.to_string(), target.to_string()];
        assert_eq!(parse_cli(&argv), Some(target));
        assert_eq!(parse_cli(&[FLAG.to_string()]), None);
        assert_eq!(parse_cli(&[FLAG.to_string(), " ".into()]), None);
        assert_eq!(parse_cli(&["--launch-claude-desktop".to_string(), target.into()]), None);
        assert_eq!(parse_cli(&[]), None);
    }

    #[test]
    fn mac_script_runs_bundle_binary_without_proxy() {
        let s = mac_script("/Applications/Dolphin Anty.app");
        assert!(s.starts_with("APP='/Applications/Dolphin Anty.app'\n"), "{s}");
        assert!(s.contains("CFBundleExecutable"));
        assert!(s.contains("exec /usr/bin/env -u HTTP_PROXY -u HTTPS_PROXY -u http_proxy -u https_proxy -u ALL_PROXY -u all_proxy -u NO_PROXY -u no_proxy -u NODE_USE_ENV_PROXY \"$APP/Contents/MacOS/$BIN\""), "{s}");
        // Не через open: LaunchServices вернул бы переменные launchd.
        assert!(!s.contains("open"), "{s}");
        // Кавычка в имени не ломает скрипт.
        let q = mac_script("/Applications/Bob's.app/");
        assert!(q.starts_with("APP='/Applications/Bob'\\''s.app/'\n"), "{q}");
        // Не бандл - сам файл.
        assert_eq!(
            mac_script("/usr/local/bin/tool"),
            "exec /usr/bin/env -u HTTP_PROXY -u HTTPS_PROXY -u http_proxy -u https_proxy -u ALL_PROXY -u all_proxy -u NO_PROXY -u no_proxy -u NODE_USE_ENV_PROXY '/usr/local/bin/tool'"
        );
    }

    #[test]
    fn linux_desktop_file_runs_env_without_proxy() {
        let exec = linux_exec("/opt/Dolphin Anty/dolphin-anty");
        assert_eq!(exec.first().map(String::as_str), Some("env"));
        assert_eq!(exec.last().map(String::as_str), Some("/opt/Dolphin Anty/dolphin-anty"));
        assert_eq!(exec.iter().filter(|a| *a == "-u").count(), PROXY_VARS.len());
        let text = crate::linux::shortcut_text(&shortcut_name("Dolphin Anty"), &exec, Some("dolphin"), "Запуск без прокси");
        assert!(text.contains("Name=Dolphin Anty (без прокси)\n"), "{text}");
        assert!(
            text.contains("Exec=env -u HTTP_PROXY -u HTTPS_PROXY -u http_proxy -u https_proxy -u ALL_PROXY -u all_proxy -u NO_PROXY -u no_proxy -u NODE_USE_ENV_PROXY \"/opt/Dolphin Anty/dolphin-anty\"\n"),
            "{text}"
        );
        assert!(text.contains("Terminal=false\n"));
        assert!(is_our_desktop_file(&text));
        assert!(!is_our_desktop_file("[Desktop Entry]\nName=Чужой\n"));
    }

    fn row(id: &str, kind: LaunchKind) -> AppProfile {
        AppProfile {
            id: id.into(),
            name: "X".into(),
            kind,
            exe_path: None,
            app_id: None,
            process_names: vec![],
            enabled: true,
            builtin: false,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        }
    }

    #[test]
    fn only_programs_with_a_file() {
        assert!(supported(&row("custom-1", LaunchKind::Custom)));
        assert!(supported(&row("vscode", LaunchKind::ExeFlag)));
        assert!(!supported(&row("custom-2", LaunchKind::Msix)));
        assert!(!supported(&row(crate::claude_desktop::PROFILE_ID, LaunchKind::ExeFlag)));
        assert_eq!(target_of(&row("custom-2", LaunchKind::Msix)), Err(UNSUPPORTED.to_string()));
    }
}
