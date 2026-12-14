//! Общие Linux-утилиты: systemd --user, окружение сессии, ярлыки .desktop,
//! xdg-open, значок у часов.
//!
//! Аналоги Windows-механик:
//! - Планировщик задач → служба `systemd --user` (Restart=always: systemd сам
//!   поднимает упавший мост, супервизор не нужен);
//! - User env → `~/.config/environment.d` (программы сессии после входа) +
//!   окружение менеджера служб (то, что запускается через systemd и D-Bus,
//!   сразу) + блок в `~/.bashrc` (новые терминалы сразу);
//! - `.lnk` в меню «Пуск» → `.desktop` в `~/.local/share/applications`.

// На других ОС модуль собирается только в тестах - чистые функции.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `systemctl --user <args>` → (успех, stdout+stderr).
pub fn systemctl_user(args: &[&str]) -> (bool, String) {
    run("systemctl", &[&["--user"], args].concat())
}

/// Запустить программу и собрать её вывод: (успех, stdout+stderr).
pub fn run(program: &str, args: &[&str]) -> (bool, String) {
    match Command::new(program).args(args).output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).to_string();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.success(), s)
        }
        Err(e) => (false, e.to_string()),
    }
}

/// Папка служб пользователя: `~/.config/systemd/user`.
pub fn user_units_dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("systemd").join("user"))
}

/// Аргумент для `ExecStart=`: в двойных кавычках, `\` и `"` экранированы.
/// `%` - спецификатор systemd, `$` - подстановка переменной: удваиваем оба.
pub fn systemd_quote(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for c in arg.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            '$' => out.push_str("$$"),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Описание службы systemd --user.
pub struct Service<'a> {
    pub description: &'a str,
    pub exec: &'a [String],
    /// Поднимать при любом завершении (мост).
    pub restart: bool,
}

/// Текст юнита службы. Restart=always + RestartSec=5 - тот же темп, что у
/// супервизора моста на Windows; лимит дескрипторов - как у агента на Mac.
pub fn service_text(s: &Service) -> String {
    let exec: Vec<String> = s.exec.iter().map(|a| systemd_quote(a)).collect();
    let restart = if s.restart {
        // StartLimitIntervalSec=0: без него systemd после 5 падений подряд
        // за 10 с перестаёт поднимать службу совсем.
        "Restart=always\nRestartSec=5\n"
    } else {
        ""
    };
    format!(
        "# Создано Clod Helper. Удаляется кнопкой «Вернуть как было».\n\
         [Unit]\n\
         Description={desc}\n\
         StartLimitIntervalSec=0\n\
         \n\
         [Service]\n\
         ExecStart={exec}\n\
         {restart}\
         LimitNOFILE=4096\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        desc = s.description.replace(['\n', '\r'], " "),
        exec = exec.join(" "),
    )
}

/// Записать файл атомарно (tmp + rename) с правами `mode`.
pub fn write_private(path: &Path, text: &str, mode: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    set_mode(&tmp, mode);
    std::fs::rename(&tmp, path).map_err(|e| format!("replace {}: {e}", path.display()))
}

pub fn set_mode(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}

/// Состояние службы: `active`, `inactive`, `failed`, `activating`…
pub fn unit_state(unit: &str) -> Option<String> {
    let (_, out) = systemctl_user(&["is-active", unit]);
    let s = out.lines().next()?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Код выхода основного процесса службы (последний запуск).
pub fn unit_exit_status(unit: &str) -> Option<String> {
    let (ok, out) = systemctl_user(&["show", unit, "-p", "ExecMainStatus", "-p", "Result"]);
    if !ok {
        return None;
    }
    parse_exit_status(&out)
}

/// «ExecMainStatus=78» и «Result=exit-code» → подсказка. 0 - не причина.
pub fn parse_exit_status(show: &str) -> Option<String> {
    let field = |name: &str| {
        show.lines()
            .find_map(|l| l.trim().strip_prefix(name)?.strip_prefix('='))
            .map(str::trim)
    };
    let status = field("ExecMainStatus").filter(|v| !v.is_empty() && *v != "0");
    let result = field("Result").filter(|v| !v.is_empty() && *v != "success");
    match (status, result) {
        (Some(code), _) => Some(format!("systemd: код выхода {code}")),
        (None, Some(r)) => Some(format!("systemd: {r}")),
        _ => None,
    }
}

/// Окружение менеджера служб пользователя (`systemctl --user
/// show-environment`). None - systemd --user недоступен.
pub fn session_env() -> Option<HashMap<String, String>> {
    let out = Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(parse_env_lines(&String::from_utf8_lossy(&out.stdout)))
}

/// Строки `KEY=VALUE`. Значения со спецсимволами systemd печатает как
/// `$'…'` - снимаем эту обёртку (наши значения - адреса, без экзотики).
pub fn parse_env_lines(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            let v = v
                .strip_prefix("$'")
                .and_then(|v| v.strip_suffix('\''))
                .map(|v| v.replace("\\'", "'").replace("\\\\", "\\"))
                .unwrap_or_else(|| v.to_string());
            Some((k.trim().to_string(), v))
        })
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

/// Значение для файла environment.d: без спецсимволов - как есть, иначе в
/// двойных кавычках (там работают `$`-подстановки и `\` - экранируем).
pub fn env_d_value(v: &str) -> String {
    let plain = v.chars().all(|c| c.is_ascii_alphanumeric() || ".,:/_-@[]+=~*".contains(c));
    if plain {
        return v.to_string();
    }
    let mut out = String::from("\"");
    for c in v.chars() {
        match c {
            '\\' | '"' | '$' | '`' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Открыть адрес или файл программой по умолчанию.
pub fn xdg_open(target: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(reap)
        .map_err(|e| format!("Не удалось открыть {target}: {e}"))
}

/// Показать файл в файловом менеджере: штатный вызов FileManager1 (Nautilus,
/// Dolphin, Nemo выделяют файл), иначе - просто открыть папку.
pub fn reveal_in_files(path: &Path) {
    let uri = format!("file://{}", path.to_string_lossy());
    let ok = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("['{}']", uri.replace('\'', "%27")),
            "",
        ])
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        if let Some(dir) = path.parent() {
            let _ = xdg_open(&dir.to_string_lossy());
        }
    }
}

/// Дождаться выхода дочернего процесса в фоне: иначе завершившаяся программа
/// висела бы «зомби» до выхода Clod Helper.
pub fn reap(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Есть ли на панели место для значка (хозяин StatusNotifier): в Ubuntu его
/// даёт встроенное расширение AppIndicator, в «чистом» GNOME его нет - и
/// спрятанное в трей окно было бы не вернуть.
pub fn tray_available() -> bool {
    Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.DBus",
            "--object-path",
            "/org/freedesktop/DBus",
            "--method",
            "org.freedesktop.DBus.NameHasOwner",
            "org.kde.StatusNotifierWatcher",
        ])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("true"))
}

// ─── Ярлыки .desktop ─────────────────────────────────────────────

/// Запись `[Desktop Entry]` из .desktop-файла (нужные нам поля).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopEntry {
    /// Путь к файлу.
    pub path: PathBuf,
    /// Имя для человека (с переводом на русский, если он есть).
    pub name: String,
    pub exec: String,
    pub icon: Option<String>,
    /// Ярлык служебный или спрятан (NoDisplay/Hidden) - в поиске не показываем.
    pub hidden: bool,
    pub terminal: bool,
}

/// Разобрать текст .desktop: только группа `[Desktop Entry]`, тип Application.
pub fn parse_desktop(path: &Path, text: &str) -> Option<DesktopEntry> {
    let mut in_main = false;
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            fields.entry(k.trim()).or_insert(v.trim());
        }
    }
    if fields.get("Type").is_some_and(|t| *t != "Application") {
        return None;
    }
    let name = fields
        .get("Name[ru]")
        .or_else(|| fields.get("Name[ru_RU]"))
        .or_else(|| fields.get("Name"))?
        .to_string();
    let exec = fields.get("Exec")?.to_string();
    let yes = |k: &str| fields.get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    Some(DesktopEntry {
        path: path.to_path_buf(),
        name,
        exec,
        icon: fields.get("Icon").map(|s| s.to_string()).filter(|s| !s.is_empty()),
        hidden: yes("NoDisplay") || yes("Hidden"),
        terminal: yes("Terminal"),
    })
}

/// Общее раскрытие строкового значения .desktop: `\\`, `\s`, `\n`, `\t`, `\r`.
/// По спецификации идёт до разбора кавычек в Exec.
fn unescape_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            // Неизвестную пару оставляем как есть - её разберут кавычки.
            Some(n) => {
                out.push('\\');
                out.push(n);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Разбить строку Exec на программу и аргументы (кавычки по спецификации),
/// без кодов полей (%f, %U…).
pub fn split_exec(exec: &str) -> Vec<String> {
    let exec = unescape_value(exec);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            '\\' if quoted => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() && !quoted => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out.retain(|a| !(a.len() == 2 && a.starts_with('%')));
    out.into_iter().map(|a| a.replace("%%", "%")).collect()
}

/// Программа из строки Exec: первый аргумент после `env K=V…`. Для
/// `flatpak run <id>` и snap-обёрток - сама обёртка (её и запускаем).
pub fn exec_program(exec: &str) -> Option<String> {
    let args = split_exec(exec);
    let mut it = args.iter().peekable();
    if it.peek().is_some_and(|a| a.as_str() == "env" || a.ends_with("/env")) {
        it.next();
        while it.peek().is_some_and(|a| a.contains('=') && !a.starts_with('/')) {
            it.next();
        }
    }
    let prog = it.next()?;
    if prog.starts_with('/') {
        return Some(prog.clone());
    }
    which(prog).map(|p| p.to_string_lossy().to_string())
}

/// Найти программу в PATH (как `which`).
pub fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/bin", "/usr/local/bin", "/snap/bin"].map(PathBuf::from))
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Папки с .desktop-файлами по XDG: сначала свои пользователя, потом
/// системные (XDG_DATA_DIRS, в Ubuntu там же snap и flatpak).
pub fn applications_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    if let Some(d) = dirs::data_dir() {
        dirs_out.push(d.join("applications"));
        dirs_out.push(d.join("flatpak/exports/share/applications"));
    }
    let sys = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for d in sys.split(':').filter(|d| !d.is_empty()) {
        dirs_out.push(Path::new(d).join("applications"));
    }
    for d in ["/var/lib/snapd/desktop/applications", "/var/lib/flatpak/exports/share/applications"] {
        dirs_out.push(PathBuf::from(d));
    }
    let mut seen = std::collections::HashSet::new();
    dirs_out.retain(|d| seen.insert(d.clone()));
    dirs_out
}

/// Все ярлыки программ. Одинаковое имя файла в нескольких папках - берём
/// первый (папка пользователя перекрывает системную, как в меню).
pub fn desktop_entries() -> Vec<DesktopEntry> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for dir in applications_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
            .collect();
        files.sort();
        for path in files {
            let id = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if !seen.insert(id) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            if let Some(e) = parse_desktop(&path, &text) {
                out.push(e);
            }
        }
    }
    out
}

/// Найти программу по именам ярлыков (`code.desktop`, `code_code.desktop`
/// у snap…) или по путям к исполняемому файлу. Путь - к тому, что запускать.
pub fn find_program(desktop_ids: &[&str], paths: &[&str]) -> Option<PathBuf> {
    for p in paths {
        let p = expand_home(p);
        if p.is_file() {
            return Some(p);
        }
    }
    for dir in applications_dirs() {
        for id in desktop_ids {
            let file = dir.join(id);
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            let Some(entry) = parse_desktop(&file, &text) else { continue };
            // flatpak run не примет флаг прокси - такую установку не берём.
            let usable = |p: &PathBuf| p.is_file() && !p.ends_with("flatpak");
            if let Some(prog) = exec_program(&entry.exec).map(PathBuf::from).filter(usable) {
                return Some(prog);
            }
        }
    }
    None
}

/// `~/…` → домашняя папка.
pub fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(p),
    }
}

/// Ярлык, который ведёт на программу `exe`: имя и значок для интерфейса.
pub fn entry_for_program(exe: &str) -> Option<DesktopEntry> {
    let exe_path = Path::new(exe);
    let stem = exe_path.file_name()?.to_string_lossy().to_string();
    let entries = desktop_entries();
    entries
        .iter()
        .find(|e| exec_program(&e.exec).as_deref() == Some(exe))
        .or_else(|| {
            entries.iter().find(|e| {
                split_exec(&e.exec)
                    .first()
                    .and_then(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()))
                    .is_some_and(|n| n == stem)
            })
        })
        .cloned()
}

/// Файл значка по имени из ярлыка: абсолютный путь или поиск по теме
/// hicolor и /usr/share/pixmaps (PNG крупнее - лучше).
pub fn find_icon(icon: &str) -> Option<PathBuf> {
    let p = Path::new(icon);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(d) = dirs::data_dir() {
        roots.push(d.join("icons"));
        roots.push(d.join("flatpak/exports/share/icons"));
    }
    let sys = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for d in sys.split(':').filter(|d| !d.is_empty()) {
        roots.push(Path::new(d).join("icons"));
    }
    roots.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
    for size in ["256x256", "512x512", "128x128", "192x192", "96x96", "64x64", "48x48"] {
        for root in &roots {
            let f = root.join("hicolor").join(size).join("apps").join(format!("{icon}.png"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    for f in [format!("/usr/share/pixmaps/{icon}.png"), format!("/usr/share/pixmaps/{icon}.xpm")] {
        let f = PathBuf::from(f);
        if f.is_file() && f.extension().is_some_and(|e| e == "png") {
            return Some(f);
        }
    }
    None
}

/// Текст .desktop-ярлыка «<Имя> (proxy)», запускающего `exec`.
pub fn shortcut_text(name: &str, exec: &[String], icon: Option<&str>, comment: &str) -> String {
    let exec: Vec<String> = exec.iter().map(|a| desktop_quote(a)).collect();
    let icon = icon.map(|i| format!("Icon={i}\n")).unwrap_or_default();
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Comment={comment}\n\
         Exec={exec}\n\
         {icon}\
         Terminal=false\n\
         Categories=Network;\n\
         X-ClodHelper=1\n",
        name = name.replace(['\n', '\r'], " "),
        comment = comment.replace(['\n', '\r'], " "),
        exec = exec.join(" "),
    )
}

/// Аргумент строки Exec: в двойных кавычках по спецификации Desktop Entry
/// (экранируются `"`, `` ` ``, `$`, `\`), `%` удваивается. Обратная косая в
/// файле ещё раз удвоена: общее раскрытие строк идёт раньше кавычек, так
/// что `$` в файле - это `\\$`, а `\` - четыре косые.
pub fn desktop_quote(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=,@+".contains(c));
    if plain {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Папка ярлыков меню приложений пользователя.
pub fn user_applications_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("applications"))
}

/// Ярлык на рабочем столе GNOME запускается без вопроса «Доверять?».
pub fn trust_desktop_file(path: &Path) {
    let _ = run("gio", &["set", &path.to_string_lossy(), "metadata::trusted", "true"]);
}

/// Окно с сообщением - для режима ярлыка, где другого способа сказать нет.
/// zenity есть в Ubuntu с GNOME; без него - уведомление.
pub fn message_box(title: &str, text: &str) {
    let shown = Command::new("zenity")
        .args(["--warning", "--no-markup", "--title", title, "--text", text])
        .status()
        .is_ok();
    if !shown {
        let _ = Command::new("notify-send").args([title, text]).status();
    }
}

/// Обновить кэш меню (не обязательно: GNOME и сам следит за папкой).
pub fn refresh_menu() {
    if let Some(dir) = user_applications_dir() {
        if let Ok(child) = Command::new("update-desktop-database")
            .arg(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            reap(child);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_quote_escapes_specials() {
        assert_eq!(systemd_quote("/home/a b/clod-bridge"), "\"/home/a b/clod-bridge\"");
        assert_eq!(systemd_quote("100%"), "\"100%%\"");
        assert_eq!(systemd_quote("$HOME"), "\"$$HOME\"");
        assert_eq!(systemd_quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn service_restarts_bridge_forever() {
        let exec = vec!["/home/u/.local/share/ClaudeDesktopProxy/clod-bridge".to_string(), "--quiet".to_string()];
        let t = service_text(&Service { description: "Clod Helper: мост", exec: &exec, restart: true });
        assert!(t.contains("ExecStart=\"/home/u/.local/share/ClaudeDesktopProxy/clod-bridge\" \"--quiet\"\n"));
        assert!(t.contains("Restart=always\nRestartSec=5\n"));
        assert!(t.contains("StartLimitIntervalSec=0"));
        assert!(t.contains("WantedBy=default.target"));
    }

    #[test]
    fn exit_status_hint() {
        assert_eq!(parse_exit_status("ExecMainStatus=0\nResult=success\n"), None);
        assert_eq!(parse_exit_status("ExecMainStatus=78\nResult=exit-code\n").as_deref(), Some("systemd: код выхода 78"));
        assert_eq!(parse_exit_status("ExecMainStatus=0\nResult=signal\n").as_deref(), Some("systemd: signal"));
    }

    #[test]
    fn env_lines_parse() {
        let m = parse_env_lines("HOME=/home/u\nHTTP_PROXY=http://127.0.0.1:8889\nX=$'a b\\'c'\n");
        assert_eq!(m["HTTP_PROXY"], "http://127.0.0.1:8889");
        assert_eq!(m["X"], "a b'c");
    }

    #[test]
    fn env_d_values() {
        assert_eq!(env_d_value("http://127.0.0.1:8889"), "http://127.0.0.1:8889");
        assert_eq!(env_d_value("localhost,127.0.0.1,::1,[::1]"), "localhost,127.0.0.1,::1,[::1]");
        assert_eq!(env_d_value("a b$c"), "\"a b\\$c\"");
    }

    #[test]
    fn desktop_entry_parse_and_exec() {
        let text = "[Desktop Entry]\nName=Visual Studio Code\nName[ru]=Код\nExec=/usr/share/code/code --unity-launch %F\nIcon=vscode\nType=Application\n\n[Desktop Action new-empty-window]\nName=New Empty Window\nExec=/usr/share/code/code --new-window %F\n";
        let e = parse_desktop(Path::new("/usr/share/applications/code.desktop"), text).unwrap();
        assert_eq!(e.name, "Код");
        assert_eq!(e.exec, "/usr/share/code/code --unity-launch %F");
        assert_eq!(e.icon.as_deref(), Some("vscode"));
        assert!(!e.hidden);
        assert_eq!(split_exec(&e.exec), ["/usr/share/code/code", "--unity-launch"]);
        assert_eq!(exec_program(&e.exec).as_deref(), Some("/usr/share/code/code"));
        assert_eq!(
            exec_program("env BAMF_DESKTOP_FILE_HINT=/var/lib/snapd/desktop/applications/code_code.desktop /snap/bin/code --force-user-env %F").as_deref(),
            Some("/snap/bin/code")
        );
        assert_eq!(split_exec("\"/opt/My App/app\" --x=\"a b\""), ["/opt/My App/app", "--x=a b"]);
        let link = "[Desktop Entry]\nType=Link\nName=x\nURL=http://x\n";
        assert!(parse_desktop(Path::new("x.desktop"), link).is_none());
    }

    #[test]
    fn shortcut_quotes_args() {
        let exec = vec!["/opt/My App/app".to_string(), "--proxy-server=http://127.0.0.1:8890".to_string()];
        let t = shortcut_text("My App (proxy)", &exec, Some("myapp"), "Через Clod Helper");
        assert!(t.contains("Exec=\"/opt/My App/app\" --proxy-server=http://127.0.0.1:8890\n"));
        assert!(t.contains("Icon=myapp\n"));
        assert_eq!(desktop_quote("50%"), "\"50%%\"");
        // Общее раскрытие строк идёт до кавычек: косые в файле удвоены.
        assert_eq!(desktop_quote("a\"b$c"), r#""a\\"b\\$c""#);
        assert_eq!(desktop_quote(r"C:\x"), r#""C:\\\\x""#);
        // Туда и обратно - те же аргументы.
        let args = vec!["/opt/A B/app".to_string(), "--x=\"q\" $HOME \\ 50%".to_string()];
        let line: Vec<String> = args.iter().map(|a| desktop_quote(a)).collect();
        assert_eq!(split_exec(&line.join(" ")), args);
    }
}
