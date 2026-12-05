//! Закрепить значок программы на панели задач Windows 11 (чтобы он не
//! прятался под стрелкой «^»).
//!
//! Windows 11 хранит настройки значков трея в
//! HKCU\Control Panel\NotifyIconSettings\<номер>: у каждого значка есть
//! ExecutablePath (чей он) и IsPromoted (1 - показан на панели). Подраздел
//! появляется, когда значок хоть раз показали, поэтому на Windows 10 и до
//! первого показа его нет - тогда честно говорим, что не вышло.

// Сравнение путей нужно только Windows (и тестам на любой ОС).
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

/// Привести путь к виду для сравнения: без кавычек, одни разделители, без
/// регистра, `%VAR%` раскрыты через `env`.
pub fn normalize_path(raw: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let raw = raw.trim().trim_matches('"');
    let mut out = String::new();
    let mut rest = raw;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        match tail.find('%') {
            Some(j) => {
                match env(&tail[..j]) {
                    Some(v) => out.push_str(&v),
                    // Неизвестная переменная остаётся как есть.
                    None => out.push_str(&rest[i..i + j + 2]),
                }
                rest = &tail[j + 1..];
            }
            None => {
                out.push('%');
                rest = tail;
                break;
            }
        }
    }
    out.push_str(rest);
    out.replace('/', "\\").to_lowercase()
}

/// Начало вида «{GUID}\...» - известная папка Windows (Program Files и т.п.).
fn strip_known_folder(p: &str) -> Option<&str> {
    let rest = p.strip_prefix('{')?;
    let end = rest.find('}')?;
    rest[end + 1..].strip_prefix('\\')
}

/// Тот ли это exe: `registered` - ExecutablePath из реестра, `ours` - наш
/// путь. Сравнение без учёта регистра и с раскрытием `%VAR%`. Если реестр
/// хранит путь через известную папку («{GUID}\Clod Helper\x.exe»), сравниваем
/// хвост: он должен быть окончанием нашего пути.
pub fn same_exe(registered: &str, ours: &str, env: &dyn Fn(&str) -> Option<String>) -> bool {
    let a = normalize_path(registered, env);
    let b = normalize_path(ours, env);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    match strip_known_folder(&a) {
        Some(tail) if !tail.is_empty() => b.ends_with(&format!("\\{tail}")),
        _ => false,
    }
}

const NOT_FOUND: &str = "Windows ещё не запомнила значок программы в трее. \
Запустите Clod Helper обычным способом, подождите минуту и нажмите ещё раз. \
На Windows 10 так закрепить нельзя.";

#[cfg(target_os = "windows")]
pub fn pin() -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;

    let ours = std::env::current_exe().map_err(|e| format!("Не нашёл путь к программе: {e}"))?;
    let ours = ours.to_string_lossy().to_string();
    let env = |name: &str| std::env::var(name).ok();
    let root = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags("Control Panel\\NotifyIconSettings", KEY_READ)
        .map_err(|_| NOT_FOUND.to_string())?;
    let mut found = false;
    for name in root.enum_keys().flatten() {
        let Ok(sub) = root.open_subkey_with_flags(&name, KEY_READ | KEY_SET_VALUE) else { continue };
        let Ok(path) = sub.get_value::<String, _>("ExecutablePath") else { continue };
        if same_exe(&path, &ours, &env) {
            sub.set_value("IsPromoted", &1u32).map_err(|e| format!("Windows не дала изменить настройку: {e}"))?;
            found = true;
        }
    }
    if found {
        Ok(())
    } else {
        Err(NOT_FOUND.to_string())
    }
}

#[cfg(not(target_os = "windows"))]
pub fn pin() -> Result<(), String> {
    Err("Только для Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(name: &str) -> Option<String> {
        match name.to_ascii_lowercase().as_str() {
            "localappdata" => Some("C:\\Users\\Me\\AppData\\Local".into()),
            _ => None,
        }
    }

    #[test]
    fn same_path_ignores_case_quotes_and_slashes() {
        let ours = "C:\\Users\\Me\\AppData\\Local\\Clod Helper\\clod-helper.exe";
        assert!(same_exe("c:\\users\\me\\appdata\\local\\clod helper\\CLOD-HELPER.EXE", ours, &env));
        assert!(same_exe("\"C:/Users/Me/AppData/Local/Clod Helper/clod-helper.exe\"", ours, &env));
        assert!(same_exe("%LOCALAPPDATA%\\Clod Helper\\clod-helper.exe", ours, &env));
    }

    #[test]
    fn other_exe_does_not_match() {
        let ours = "C:\\Users\\Me\\AppData\\Local\\Clod Helper\\clod-helper.exe";
        assert!(!same_exe("C:\\Windows\\explorer.exe", ours, &env));
        assert!(!same_exe("C:\\Users\\Me\\AppData\\Local\\Clod Helper\\other.exe", ours, &env));
        assert!(!same_exe("", ours, &env));
        assert!(!same_exe(ours, "", &env));
        // Неизвестная переменная остаётся как есть и не совпадает.
        assert!(!same_exe("%NOPE%\\clod-helper.exe", ours, &env));
    }

    #[test]
    fn known_folder_prefix_matches_by_tail() {
        let ours = "C:\\Program Files\\Clod Helper\\clod-helper.exe";
        assert!(same_exe("{905E63B6-C1BF-494E-B29C-65B732D3D21A}\\Clod Helper\\clod-helper.exe", ours, &env));
        assert!(!same_exe("{905E63B6-C1BF-494E-B29C-65B732D3D21A}\\Other\\clod-helper.exe", ours, &env));
        // Хвост совпадает только по границе папки.
        assert!(!same_exe("{905E63B6-C1BF-494E-B29C-65B732D3D21A}\\d Helper\\clod-helper.exe", ours, &env));
    }

    #[test]
    fn normalize_handles_stray_percent() {
        assert_eq!(normalize_path("C:\\100%\\x.exe", &env), "c:\\100%\\x.exe");
        assert_eq!(normalize_path("%LOCALAPPDATA%", &env), "c:\\users\\me\\appdata\\local");
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn pin_fails_outside_windows() {
        assert!(pin().is_err());
    }
}
