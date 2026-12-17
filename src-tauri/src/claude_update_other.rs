//! «Обновить Claude» на Windows и Linux (на macOS - claude_update.rs).
//!
//! Windows:
//! - Claude из Microsoft Store обновляет сам Store, с серверов Microsoft:
//!   защита от утечек их не трогает, своё обновление тут не нужно. Кнопка
//!   открывает «Загрузки и обновления» Store.
//! - Claude, поставленный установщиком с сайта (Squirrel, Update.exe), ищет
//!   обновления сам, но Update.exe берёт только системный прокси Windows:
//!   мимо моста, а защита от утечек такой выход режет. Чинить это ценой
//!   системного прокси не будем - предлагаем перейти на версию из Store, её
//!   обновления приходят без сбоев.
//!
//! Linux: пакет claude-desktop обновляет apt от root. sudo и pkexec
//! отбрасывают переменные прокси, поэтому apt идёт напрямую и из страны, где
//! Anthropic закрыт, обновление тихо не приходит. Кнопка запускает apt через
//! мост (`-o Acquire::http(s)::Proxy`); подпись пакета проверяет сам apt по
//! ключу репозитория.

#![cfg_attr(target_os = "macos", allow(dead_code))]

use serde::Serialize;

/// Как на этой системе обновляется Claude Desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Windows, Microsoft Store: обновляет Store.
    Store,
    /// Windows, установщик с сайта: обновления идут мимо моста.
    Installer,
    /// Linux, пакет claude-desktop: обновим через apt и мост.
    Apt,
    /// Claude Desktop не найден (или macOS - там своя секция).
    None,
}

/// Адрес моста для apt: тот же, что в переменных прокси.
const BRIDGE: &str = "http://127.0.0.1:8889";
/// Пакет Claude Desktop в apt-репозитории Anthropic.
const APT_PACKAGE: &str = "claude-desktop";

pub const LINUX_NO_PASSWORD: &str = "Обновление отменено: пароль не введён";
pub const LINUX_RUNNING: &str = "Claude открыт - закройте его и нажмите «Обновить» ещё раз";

/// Вид установки по найденному Claude Desktop.
pub fn kind() -> Kind {
    #[cfg(windows)]
    {
        match crate::claude_desktop::detect() {
            Some(i) if i.kind == crate::apps::LaunchKind::Msix => Kind::Store,
            Some(_) => Kind::Installer,
            None => Kind::None,
        }
    }
    #[cfg(target_os = "linux")]
    {
        if crate::claude_desktop::detect().is_some() {
            Kind::Apt
        } else {
            Kind::None
        }
    }
    #[cfg(target_os = "macos")]
    {
        Kind::None
    }
}

/// Ссылка Store: обновления для версии из Store, поиск Claude - для перехода.
pub fn store_link(kind: Kind) -> &'static str {
    match kind {
        Kind::Store => "ms-windows-store://downloadsandupdates",
        _ => "ms-windows-store://search/?query=Claude%20Anthropic",
    }
}

/// Аргументы apt: только пакет Claude, через мост, без вопросов.
pub fn apt_args() -> Vec<String> {
    vec![
        "-o".into(),
        format!("Acquire::http::Proxy={BRIDGE}"),
        "-o".into(),
        format!("Acquire::https::Proxy={BRIDGE}"),
        "-y".into(),
        "--only-upgrade".into(),
        "install".into(),
        APT_PACKAGE.into(),
    ]
}

/// Скрипт для pkexec: обновить списки и поставить новую версию - через мост.
/// Одна команда - одно окно пароля.
pub fn apt_script() -> String {
    let proxy = format!("-o Acquire::http::Proxy={BRIDGE} -o Acquire::https::Proxy={BRIDGE}");
    format!(
        "apt-get {proxy} update >/dev/null 2>&1; apt-get {} && dpkg-query -W -f='${{Version}}' {APT_PACKAGE}",
        apt_args().join(" ")
    )
}

/// Версия из вывода dpkg-query (последняя непустая строка).
pub fn version_of(stdout: &str) -> Option<String> {
    stdout.lines().map(str::trim).filter(|l| !l.is_empty()).last().map(str::to_string)
}

#[cfg(target_os = "linux")]
fn claude_running() -> bool {
    std::process::Command::new("pgrep")
        .args(["-x", "claude-desktop"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Linux: обновить claude-desktop через apt и мост. Возвращает версию.
#[cfg(target_os = "linux")]
pub fn apt_upgrade() -> Result<String, String> {
    if claude_running() {
        return Err(LINUX_RUNNING.into());
    }
    let out = std::process::Command::new("pkexec")
        .args(["sh", "-c", &apt_script()])
        .env("DEBIAN_FRONTEND", "noninteractive")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "В системе нет pkexec. Обновите Claude командой: sudo apt-get install --only-upgrade claude-desktop".to_string()
            } else {
                format!("Не удалось запустить обновление: {e}")
            }
        })?;
    if !out.status.success() {
        return Err(match out.status.code() {
            Some(126) | Some(127) => LINUX_NO_PASSWORD.into(),
            code => {
                let err = String::from_utf8_lossy(&out.stderr);
                match err.lines().map(str::trim).filter(|l| !l.is_empty()).last() {
                    Some(why) => format!("Не удалось обновить Claude: {why}"),
                    None => format!("Не удалось обновить Claude: код {}", code.unwrap_or(-1)),
                }
            }
        });
    }
    version_of(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| "Claude обновлён".to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn apt_upgrade() -> Result<String, String> {
    Err("Это обновление - только для Ubuntu".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_links() {
        assert_eq!(store_link(Kind::Store), "ms-windows-store://downloadsandupdates");
        assert!(store_link(Kind::Installer).starts_with("ms-windows-store://search/"));
    }

    #[test]
    fn apt_goes_through_bridge_and_only_claude() {
        let a = apt_args();
        assert!(a.contains(&"Acquire::https::Proxy=http://127.0.0.1:8889".to_string()));
        assert!(a.contains(&"Acquire::http::Proxy=http://127.0.0.1:8889".to_string()));
        assert!(a.contains(&"--only-upgrade".to_string()));
        assert_eq!(a.last().map(String::as_str), Some("claude-desktop"));
        let s = apt_script();
        assert!(s.starts_with("apt-get -o Acquire::http::Proxy=http://127.0.0.1:8889 -o Acquire::https::Proxy=http://127.0.0.1:8889 update"));
        assert!(s.ends_with("dpkg-query -W -f='${Version}' claude-desktop"));
    }

    #[test]
    fn version_is_last_line() {
        assert_eq!(version_of("Reading...\n\n0.14.10\n"), Some("0.14.10".into()));
        assert_eq!(version_of("  \n"), None);
    }

    #[test]
    fn kind_serializes_snake() {
        assert_eq!(serde_json::to_string(&Kind::Installer).unwrap(), "\"installer\"");
    }
}
