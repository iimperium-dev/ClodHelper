//! Claude's native fixed proxy policy. This routes cooperating clients; it is
//! not a network boundary or a claim that all Claude traffic is protected.

#[cfg(target_os = "macos")]
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::regval::{RegStore, RegValue};

pub const PROXY_URL: &str = "http://127.0.0.1:8890";
/// macOS: `/Library/Managed Preferences/com.anthropic.claudefordesktop.plist`.
#[cfg(target_os = "macos")]
const POLICY_SCRIPT: &str = include_str!("../resources/claude-proxy-policy.sh");

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ClaudePolicyStatus {
    /// The registry policy matches Helper; this does not observe a running VM.
    pub configured: bool,
    /// Helper has the original-value backup and owns this policy operation.
    pub managed: bool,
    pub conflict: Option<String>,
    /// Unknown policy URLs are not returned, since they can contain credentials.
    pub proxy_url: Option<String>,
    pub pac_configured: bool,
    pub notice: Option<String>,
    /// macOS: стоит служба, возвращающая настройку, если система её сотрёт.
    #[serde(default)]
    pub auto_restore: bool,
}

#[derive(Deserialize)]
#[cfg_attr(target_os = "linux", allow(dead_code))]
struct PolicyResult {
    ok: bool,
    status: Option<ClaudePolicyStatus>,
    error: Option<String>,
}

/// Ключ политики и запись владения Helper (HKLM; те же, что у прежнего
/// скрипта claude-proxy-policy.ps1 - записи старых версий читаются).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const POLICY_KEY: &str = r"SOFTWARE\Policies\Claude";
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const OWNER_KEY: &str = r"SOFTWARE\ClodHelper\ClaudeProxyPolicy";

/// Reads the 64-bit machine policy and ownership record, without elevation -
/// straight from the registry: PowerShell costs seconds on every poll.
#[cfg(target_os = "windows")]
pub fn status() -> Result<ClaudePolicyStatus, String> {
    status_in(&crate::win::HiveStore::machine())
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn status_in(store: &dyn RegStore) -> Result<ClaudePolicyStatus, String> {
    status_from(
        &store.read(POLICY_KEY, "egressProxyUrl"),
        &store.read(POLICY_KEY, "egressProxyPacUrl"),
        &store.read(OWNER_KEY, "State"),
    )
}

/// Чужая настройка прокси Claude Desktop - понятные тексты (те же в
/// resources/claude-proxy-policy.sh для macOS). Их видят «Приложения» и
/// итог мастера.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const CONFLICT_PAC: &str =
    "Claude Desktop уже получает прокси из сценария настройки, обычно его ставит компания. Clod Helper эту настройку не трогает.";
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const CONFLICT_CHANGED: &str =
    "Настройку прокси Claude Desktop поменяла другая программа или администратор. Clod Helper её не трогает.";
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const CONFLICT_FOREIGN: &str = "Claude Desktop уже настроен на другой прокси. Clod Helper эту настройку не трогает.";

/// The same rules as Get-ClaudePolicyStatus in the former
/// claude-proxy-policy.ps1.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn status_from(fixed: &RegValue, pac: &RegValue, owner: &RegValue) -> Result<ClaudePolicyStatus, String> {
    let original = owned_original(owner)?;
    // PAC has precedence; even an empty value is a conflict.
    let pac_active = pac.exists();
    let ours = fixed.is_str(PROXY_URL);
    let conflict = if pac_active {
        Some(CONFLICT_PAC)
    } else if original.as_ref().is_some_and(|o| !ours && fixed != o) {
        Some(CONFLICT_CHANGED)
    } else if original.is_none() && fixed.exists() && !fixed.is_str("") {
        Some(CONFLICT_FOREIGN)
    } else {
        None
    };
    Ok(ClaudePolicyStatus {
        configured: ours && !pac_active,
        managed: original.is_some(),
        conflict: conflict.map(String::from),
        proxy_url: ours.then(|| PROXY_URL.to_string()),
        pac_configured: pac_active,
        notice: None,
        auto_restore: false,
    })
}

/// Original value from Helper's ownership record; None - no record. Only an
/// absent or empty original is valid: a damaged record is never trusted.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn owned_original(owner: &RegValue) -> Result<Option<RegValue>, String> {
    let json = match owner {
        RegValue::Absent => return Ok(None),
        RegValue::Other(_) => {
            return Err(
                "Не получилось прочитать копию прежней настройки Claude Desktop, поэтому Clod Helper ничего не меняет."
                    .into(),
            )
        }
        RegValue::Str(s) => s,
    };
    let damaged = || {
        "Копия прежней настройки Claude Desktop повреждена, поэтому Clod Helper ничего не меняет.".to_string()
    };
    let state: serde_json::Value = serde_json::from_str(json).map_err(|_| damaged())?;
    let original = RegValue::from_backup(&state["original"]).ok_or_else(damaged)?;
    if state["owner"] != "ClodHelper"
        || state["version"].as_i64() != Some(1)
        || state["proxy_url"] != PROXY_URL
        || !(original == RegValue::Absent || original.is_str(""))
    {
        return Err(damaged());
    }
    Ok(Some(original))
}

/// Запись политики (в elevated-процессе) - перенос Invoke-ClaudeProxyPolicy
/// из прежнего claude-proxy-policy.ps1 шаг в шаг, с теми же текстами:
/// резервная копия до записи политики, проверка каждой записи, чужое
/// значение не перетирается.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn apply(store: &dyn RegStore, operation: &str) -> Result<ClaudePolicyStatus, String> {
    const FIXED: &str = "egressProxyUrl";
    if operation == "Status" {
        return status_in(store);
    }
    let desired = RegValue::Str(PROXY_URL.to_string());
    let current = store.read(POLICY_KEY, FIXED);
    let state = owned_original(&store.read(OWNER_KEY, "State"))?;
    if operation == "Enable" {
        if let Some(conflict) = status_in(store)?.conflict {
            return Err(conflict);
        }
        if state.is_none() {
            let record = serde_json::json!({
                "owner": "ClodHelper",
                "version": 1,
                "proxy_url": PROXY_URL,
                "original": current.backup_json(),
            })
            .to_string();
            // Persist the backup before touching policy, so a failed write is recoverable.
            store.write_str(OWNER_KEY, "State", &record)?;
            if store.read(OWNER_KEY, "State") != RegValue::Str(record) {
                return Err("Не получилось сохранить копию прежней настройки Claude Desktop. Ничего не изменено.".into());
            }
        }
        // Detect an intervening policy writer before replacing the allowed empty value.
        if store.read(POLICY_KEY, FIXED) != current {
            return Err(
                "Настройка прокси Claude Desktop поменялась прямо во время подключения. Нажмите «Подключить» ещё раз."
                    .into(),
            );
        }
        store.write_str(POLICY_KEY, FIXED, PROXY_URL)?;
        let mut status = status_in(store)?;
        if !status.configured || !status.managed || status.conflict.is_some() {
            return Err(NOT_CONFIRMED.into());
        }
        status.notice =
            Some("Готово. Перезапустите Claude Desktop (закройте его через значок в трее и откройте снова).".into());
        return Ok(status);
    }
    if operation != "Disable" {
        return Err("Неизвестная операция с политикой Claude.".into());
    }
    let Some(original) = state else { return status_in(store) };
    // Re-read immediately before restoring, after loading the backup. Windows
    // registry writes have no compare-and-swap, so a concurrent administrator
    // can still race the subsequent operation, but an observed edit is preserved.
    let current = store.read(POLICY_KEY, FIXED);
    let changed_externally = current != desired && current != original;
    if current == desired {
        store.restore(POLICY_KEY, FIXED, &original)?;
        if store.read(POLICY_KEY, FIXED) != original {
            return Err("Не удалось подтвердить восстановление политики Claude. Резервная копия сохранена.".into());
        }
    }
    // An externally changed value belongs to its writer. Do not overwrite it.
    store.remove(OWNER_KEY, "State")?;
    if owned_original(&store.read(OWNER_KEY, "State"))?.is_some() {
        return Err("Не удалось удалить запись владения политикой Claude.".into());
    }
    let mut status = status_in(store)?;
    status.notice = Some(if changed_externally {
        "Политика изменена вне Helper и сохранена без изменений. Запись владения Helper удалена.".into()
    } else {
        "Предыдущая политика прокси Claude восстановлена. Перезапустите Claude Desktop, чтобы применить изменение.".into()
    });
    Ok(status)
}

/// Подключение не подтвердилось: прежняя настройка цела, можно повторить.
const NOT_CONFIRMED: &str =
    "Не получилось убедиться, что Claude Desktop подключился. Прежняя настройка сохранена, можно повторить.";

/// Окно прав закрыли без разрешения (и при подключении, и при отключении).
#[cfg(target_os = "windows")]
const CANCELLED: &str = "В окне Windows не дали разрешения, Claude Desktop остался как был.";
#[cfg(target_os = "macos")]
const CANCELLED: &str = "Пароль Mac не ввели, Claude Desktop остался как был.";

/// Explicit user action only: this can present a Windows UAC prompt.
/// Refuses an existing foreign fixed proxy or PAC policy before requesting UAC.
pub fn enable() -> Result<ClaudePolicyStatus, String> {
    let current = status()?;
    if let Some(conflict) = current.conflict.as_ref() {
        return Err(conflict.clone());
    }
    // macOS: уже настроенным без службы автовосстановления повторный Enable
    // её доставит (политика при этом не меняется - значение уже наше).
    if current.configured && current.managed && (current.auto_restore || cfg!(not(target_os = "macos"))) {
        return Ok(current);
    }
    mutate("Enable")
}

/// Restores only a value that still equals ours; an external edit is preserved.
/// Explicit user action only: this can present a Windows UAC prompt.
pub fn disable() -> Result<ClaudePolicyStatus, String> {
    let current = status()?;
    if !current.managed {
        return Ok(current);
    }
    mutate("Disable")
}

fn mutate(action: &str) -> Result<ClaudePolicyStatus, String> {
    let applied = elevate(action)?;
    // Do not trust just an elevated process exit or its result. Re-read the
    // actual policy state (HKLM / Managed Preferences) before reporting success.
    let mut observed = status()?;
    if action == "Enable"
        && (!observed.configured
            || !observed.managed
            || observed.conflict.is_some()
            || observed.proxy_url.as_deref() != Some(PROXY_URL))
    {
        return Err(NOT_CONFIRMED.into());
    }
    if action == "Disable" && observed.managed {
        return Err("Не удалось подтвердить восстановление политики Claude".into());
    }
    observed.notice = applied.notice;
    Ok(observed)
}

/// Run the policy operation with administrator rights (one UAC prompt).
/// Enable включает в том же окне UAC и защиту от утечек для Claude (как на
/// Mac): из России Claude напрямую не работает, прямой выход только выдаёт IP.
#[cfg(target_os = "windows")]
fn elevate(action: &str) -> Result<ClaudePolicyStatus, String> {
    let guard = (action == "Enable")
        .then(crate::leak_guard::status)
        .and_then(Result::ok)
        .and_then(|st| {
            let list = crate::leak_guard::with_service(&st, "claude", true).ok()?;
            // Уже включена с тем же набором - второй раз правила не трогаем.
            (!st.enabled || st.services != list).then_some(list)
        });
    // Пути exe для запрета UDP (WebRTC) у Claude Desktop.
    let programs = if guard.is_some() { crate::leak_guard::program_list() } else { Vec::new() };
    let request = crate::elevate::Request::ClaudePolicy { action: action.to_string(), guard, programs };
    let outcome = crate::elevate::run("claude-policy", &request)?;
    parse_elevated_result(&outcome)
}

/// Linux: у бета-версии Claude Desktop для Linux нет штатной политики
/// прокси. Подключение - это запуск через строгий вход моста (флаг
/// --proxy-server у «Открыть» и ярлыка) и переменные окружения. Здесь -
/// только отметка, что человек подключил Claude: интерфейс показывает
/// честное состояние, а «Вернуть как было» её снимает. Прав не нужно.
#[cfg(target_os = "linux")]
fn linux_mark() -> Option<std::path::PathBuf> {
    Some(crate::settings::data_dir()?.join("claude-proxy-linux"))
}

#[cfg(target_os = "linux")]
pub fn status() -> Result<ClaudePolicyStatus, String> {
    let on = linux_mark().is_some_and(|m| m.exists());
    Ok(ClaudePolicyStatus {
        configured: on,
        managed: on,
        conflict: None,
        proxy_url: on.then(|| PROXY_URL.to_string()),
        pac_configured: false,
        notice: None,
        auto_restore: false,
    })
}

#[cfg(target_os = "linux")]
fn elevate(action: &str) -> Result<ClaudePolicyStatus, String> {
    let mark = linux_mark().ok_or("Не нашёл папку настроек Clod Helper")?;
    if action == "Enable" {
        if let Some(dir) = mark.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Не удалось сохранить настройку Claude: {e}"))?;
        }
        std::fs::write(&mark, PROXY_URL).map_err(|e| format!("Не удалось сохранить настройку Claude: {e}"))?;
    } else if let Err(e) = std::fs::remove_file(&mark) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(format!("Не удалось снять настройку Claude: {e}"));
        }
    }
    status()
}

/// macOS: the shell script reads Managed Preferences without elevation.
#[cfg(target_os = "macos")]
pub fn status() -> Result<ClaudePolicyStatus, String> {
    use std::io::Write;
    let mut child = Command::new("/bin/sh")
        .args(["-s", "--", "Status"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Не удалось прочитать политику Claude: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(POLICY_SCRIPT.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("Не удалось прочитать политику Claude: {e}"))?;
    parse_result(&String::from_utf8_lossy(&output.stdout))
}

/// macOS: one system password prompt via `do shell script … with
/// administrator privileges`. The script travels as base64 inside the command
/// (no root-executed file a user process could swap) and always exits 0, so
/// its JSON reaches stdout even on failure - osascript drops stdout of a
/// failing command.
#[cfg(target_os = "macos")]
fn elevate(action: &str) -> Result<ClaudePolicyStatus, String> {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(POLICY_SCRIPT);
    // Enable кладёт копию скрипта в root-папку - её запускает служба
    // автовосстановления (LaunchDaemon). Пишет root в root-owned каталог:
    // пользовательский процесс подменить копию не может.
    // Подпись окна пароля - про то, что сейчас правда делается.
    let mut prompt = "Clod Helper отключает Claude от моста и возвращает прежние настройки.";
    let shell = if action == "Enable" {
        // В том же окне пароля - защита от утечек для Claude (по умолчанию):
        // из России Claude напрямую не работает, прямой выход только выдаёт IP.
        let guard = crate::leak_guard::status()
            .ok()
            .and_then(|st| crate::leak_guard::with_service(&st, "claude", true).ok())
            .map(|list| format!("{}; ", crate::leak_guard::shell_enable(&list)))
            .unwrap_or_default();
        prompt = if guard.is_empty() {
            "Clod Helper подключает Claude через мост."
        } else {
            "Clod Helper подключает Claude через мост и включает защиту от утечек."
        };
        format!(
            "/bin/mkdir -p '{dir}' && /usr/sbin/chown root:wheel '{dir}' && /bin/chmod 755 '{dir}' && \
             /bin/echo {encoded} | /usr/bin/base64 -D > '{dir}/claude-proxy-policy.sh'; \
             {guard}/bin/echo {encoded} | /usr/bin/base64 -D | /bin/sh -s -- {action}; exit 0",
            dir = "/Library/Application Support/ClodHelper",
        )
    } else {
        format!("/bin/echo {encoded} | /usr/bin/base64 -D | /bin/sh -s -- {action}; exit 0")
    };
    let apple = format!("do shell script \"{shell}\" with prompt \"{prompt}\" with administrator privileges");
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", &apple])
        .output()
        .map_err(|e| format!("Не удалось запросить права администратора: {e}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("-128") {
        return Err(CANCELLED.into());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || stdout.trim().is_empty() {
        tracing::warn!("политика Claude, osascript: {}", stderr.trim());
        return Err(ELEVATED_FAILED.into());
    }
    parse_result(&stdout)
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn parse_result(payload: &str) -> Result<ClaudePolicyStatus, String> {
    let result: PolicyResult = serde_json::from_str(payload.trim().trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Некорректный ответ проверки политики Claude: {e}"))?;
    if !result.ok {
        // Тексты операции уже для человека (см. apply и скрипт macOS).
        return Err(result.error.unwrap_or_else(|| ELEVATED_FAILED.into()));
    }
    result
        .status
        .ok_or_else(|| "Проверка политики Claude не вернула состояние".into())
}

/// Процесс с правами администратора не справился: подробности - в журнал.
#[cfg_attr(target_os = "linux", allow(dead_code))]
const ELEVATED_FAILED: &str =
    "Системе не удалось сохранить настройку Claude Desktop. Повторите или перезагрузите компьютер.";

#[cfg(target_os = "windows")]
fn parse_elevated_result(outcome: &crate::elevate::Outcome) -> Result<ClaudePolicyStatus, String> {
    if outcome.cancelled {
        return Err(CANCELLED.into());
    }
    // Error details from the operation remain useful even for a nonzero exit.
    if let Some(payload) = outcome.result.as_deref() {
        let status = parse_result(payload)?;
        if outcome.success {
            return Ok(status);
        }
    }
    tracing::warn!("политика Claude с правами администратора: success={} ({})", outcome.success, outcome.detail);
    Err(if outcome.success { NOT_CONFIRMED.into() } else { ELEVATED_FAILED.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUCCESS: &str = r#"{"ok":true,"status":{"configured":true,"managed":true,"conflict":null,"proxy_url":"http://127.0.0.1:8890","pac_configured":false,"notice":null},"error":null}"#;

    #[test]
    fn result_requires_valid_status_and_success() {
        assert_eq!(
            parse_result(SUCCESS).unwrap().proxy_url.as_deref(),
            Some(PROXY_URL)
        );
        assert!(parse_result(r#"{"ok":true,"status":null}"#).is_err());
        assert!(parse_result("invalid json").is_err());
        assert!(parse_result(r#"{"ok":false,"error":"PAC policy exists"}"#)
            .unwrap_err()
            .contains("PAC policy exists"));
    }

    /// Статус из реестра - те же случаи, что в tests/claude-proxy-policy.Tests.ps1.
    #[test]
    fn registry_status_matches_policy_script_rules() {
        use RegValue::{Absent, Other, Str};
        let s = |v: &str| Str(v.to_string());
        let owner = |original: &str| {
            s(&format!(
                r#"{{"owner":"ClodHelper","version":1,"proxy_url":"{PROXY_URL}","original":{original}}}"#
            ))
        };
        let absent = r#"{"exists":false,"kind":null,"data":null}"#;
        let empty = r#"{"exists":true,"kind":"String","data":""}"#;

        let st = status_from(&Absent, &Absent, &Absent).unwrap();
        assert!(!st.configured && !st.managed && st.conflict.is_none() && st.proxy_url.is_none());

        let st = status_from(&s(PROXY_URL), &Absent, &owner(absent)).unwrap();
        assert!(st.configured && st.managed && st.conflict.is_none());
        assert_eq!(st.proxy_url.as_deref(), Some(PROXY_URL));

        // Наше значение без записи владения: скрипт Windows считает его чужим.
        let st = status_from(&s(PROXY_URL), &Absent, &Absent).unwrap();
        assert!(st.configured && !st.managed && st.conflict.is_some());

        // Чужие прокси и PAC - конфликт; пустая строка - нет.
        assert!(status_from(&s("http://corp:3128"), &Absent, &Absent).unwrap().conflict.unwrap().contains("уже настроен на другой прокси"));
        assert!(status_from(&Other("DWord".into()), &Absent, &Absent).unwrap().conflict.is_some());
        assert!(status_from(&s(""), &Absent, &Absent).unwrap().conflict.is_none());
        let pac = status_from(&s(PROXY_URL), &s(""), &owner(absent)).unwrap();
        assert!(pac.pac_configured && !pac.configured && pac.conflict.unwrap().contains("сценария настройки"));

        // Изменено вне Helper после включения - конфликт; откат к исходному - нет.
        assert!(status_from(&s("http://other:1"), &Absent, &owner(absent)).unwrap().conflict.unwrap().contains("поменяла другая программа"));
        assert!(status_from(&Absent, &Absent, &owner(absent)).unwrap().conflict.is_none());
        assert!(status_from(&s(""), &Absent, &owner(empty)).unwrap().conflict.is_none());

        // Повреждённая запись владения никогда не принимается.
        for bad in [
            s("not json"),
            s(r#"{"owner":"Someone","version":1,"proxy_url":"http://127.0.0.1:8890","original":{"exists":false}}"#),
            owner(r#"{"exists":true,"kind":"String","data":"http://corp:3128"}"#),
            owner(r#"{"exists":"yes"}"#),
            s(r#"{"owner":"ClodHelper","version":1,"proxy_url":"http://127.0.0.1:8890"}"#),
        ] {
            assert!(status_from(&Absent, &Absent, &bad).unwrap_err().contains("повреждена"));
        }
        assert!(status_from(&Absent, &Absent, &Other("DWord".into())).unwrap_err().contains("Не получилось прочитать копию"));
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn elevation_denial_missing_result_and_failed_exit_never_report_success() {
        use crate::elevate::Outcome;
        let out = |cancelled, success, result: Option<&str>| Outcome {
            cancelled,
            success,
            result: result.map(String::from),
            detail: "код 1".into(),
        };
        assert_eq!(parse_elevated_result(&out(false, false, None)).unwrap_err(), ELEVATED_FAILED);
        assert!(parse_elevated_result(&out(true, false, None))
            .unwrap_err()
            .contains("не дали разрешения"));
        assert!(parse_elevated_result(&out(false, true, None)).is_err());
        assert!(parse_elevated_result(&out(false, false, Some(SUCCESS))).is_err());
        assert!(
            parse_elevated_result(&out(false, false, Some(r#"{"ok":false,"error":"write denied"}"#)))
                .unwrap_err()
                .contains("write denied")
        );
        assert!(parse_elevated_result(&out(false, true, Some(SUCCESS))).is_ok());
    }

    /// Запись политики - те же случаи, что были в tests/claude-proxy-policy.Tests.ps1.
    mod apply_rules {
        use super::super::*;
        use crate::regval::mem::MemReg;
        use std::cell::RefCell;

        const FIXED: (&str, &str) = (POLICY_KEY, "egressProxyUrl");
        const PAC: (&str, &str) = (POLICY_KEY, "egressProxyPacUrl");
        const OWNER: (&str, &str) = (OWNER_KEY, "State");

        fn id((k, n): (&str, &str)) -> String {
            format!("{k}|{n}")
        }
        fn get(r: &MemReg, (k, n): (&str, &str)) -> RegValue {
            r.read(k, n)
        }
        fn put(r: &MemReg, (k, n): (&str, &str), v: RegValue) {
            r.set(k, n, v)
        }
        fn s(v: &str) -> RegValue {
            RegValue::Str(v.into())
        }

        #[test]
        fn enable_and_disable_restore_the_original() {
            let r = MemReg::default();
            let st = apply(&r, "Status").unwrap();
            assert!(!st.configured && !st.managed);
            assert!(r.writes.borrow().is_empty(), "Status performs no writes");

            put(&r, (POLICY_KEY, "unrelatedSetting"), s("keep-me"));
            let st = apply(&r, "Enable").unwrap();
            assert!(st.configured && st.managed);
            assert!(st.notice.unwrap().starts_with("Готово."));
            assert_eq!(r.writes.borrow()[0], id(OWNER), "Backup is written before the proxy");
            assert_eq!(r.writes.borrow()[1], id(FIXED), "Proxy follows the durable backup");
            assert_eq!(get(&r, FIXED), s(PROXY_URL), "Fixed proxy is REG_SZ");
            let saved = get(&r, OWNER);
            apply(&r, "Enable").unwrap();
            assert_eq!(get(&r, OWNER), saved, "Repeated enable retains original backup");
            let st = apply(&r, "Disable").unwrap();
            assert_eq!(get(&r, FIXED), RegValue::Absent, "Disable restores a missing original value");
            assert!(!st.managed, "Successful disable removes ownership");
            assert!(st.notice.unwrap().contains("восстановлена"));
            assert_eq!(get(&r, (POLICY_KEY, "unrelatedSetting")), s("keep-me"), "Unrelated policy values survive");

            let r = MemReg::default();
            put(&r, FIXED, s(""));
            apply(&r, "Enable").unwrap();
            apply(&r, "Disable").unwrap();
            assert_eq!(get(&r, FIXED), s(""), "An originally empty string is restored as REG_SZ");
        }

        #[test]
        fn foreign_values_are_never_overwritten() {
            for (setup, pattern) in [
                (vec![(FIXED, s("http://corp:3128"))], "уже настроен на другой прокси"),
                (vec![(PAC, s("http://corp/proxy.pac"))], "сценария настройки"),
                (vec![(FIXED, RegValue::Other("REG_DWORD".into()))], "уже настроен на другой прокси"),
            ] {
                let r = MemReg::default();
                for (at, v) in &setup {
                    put(&r, *at, v.clone());
                }
                assert!(apply(&r, "Enable").unwrap_err().contains(pattern), "{pattern}");
                assert!(r.writes.borrow().is_empty(), "conflict causes zero writes");
                apply(&r, "Disable").unwrap();
                for (at, v) in &setup {
                    assert_eq!(&get(&r, *at), v, "Disable preserves unowned policy");
                }
            }
        }

        #[test]
        fn external_edits_belong_to_their_writer() {
            let r = MemReg::default();
            apply(&r, "Enable").unwrap();
            put(&r, FIXED, s("http://new-owner:8080"));
            assert!(apply(&r, "Enable").unwrap_err().contains("поменяла другая программа"));
            let st = apply(&r, "Disable").unwrap();
            assert_eq!(get(&r, FIXED), s("http://new-owner:8080"), "Disable preserves an external policy edit");
            assert!(!st.managed, "External edit releases Helper ownership");
            assert!(st.notice.unwrap().contains("сохранена без изменений"));

            // PAC появился после включения: не «настроено», и Disable его не трогает.
            let r = MemReg::default();
            apply(&r, "Enable").unwrap();
            put(&r, PAC, s("http://pac"));
            assert!(!apply(&r, "Status").unwrap().configured);
            apply(&r, "Disable").unwrap();
            assert!(get(&r, PAC).exists(), "Disable never removes PAC added by another writer");
        }

        /// Значение меняется между чтением записи владения и восстановлением.
        #[test]
        fn disable_rereads_after_loading_the_backup() {
            struct Racing<'a> {
                inner: &'a MemReg,
                replace: RefCell<Option<String>>,
            }
            impl RegStore for Racing<'_> {
                fn read(&self, key: &str, name: &str) -> RegValue {
                    let v = self.inner.read(key, name);
                    if key == OWNER_KEY {
                        if let Some(new) = self.replace.borrow_mut().take() {
                            self.inner.set(POLICY_KEY, "egressProxyUrl", RegValue::Str(new));
                        }
                    }
                    v
                }
                fn write_str(&self, k: &str, n: &str, d: &str) -> Result<(), String> {
                    self.inner.write_str(k, n, d)
                }
                fn remove(&self, k: &str, n: &str) -> Result<(), String> {
                    self.inner.remove(k, n)
                }
                fn remove_key_if_empty(&self, k: &str) -> Result<(), String> {
                    self.inner.remove_key_if_empty(k)
                }
            }
            let r = MemReg::default();
            apply(&r, "Enable").unwrap();
            let racing = Racing { inner: &r, replace: RefCell::new(Some("http://concurrent-owner:8080".into())) };
            let st = apply(&racing, "Disable").unwrap();
            assert_eq!(get(&r, FIXED), s("http://concurrent-owner:8080"));
            assert!(st.notice.unwrap().contains("сохранена без изменений"));
        }

        #[test]
        fn failed_writes_never_report_success() {
            let r = MemReg::default();
            *r.fail_write.borrow_mut() = id(OWNER);
            assert!(apply(&r, "Enable").unwrap_err().contains("write denied"));
            assert_eq!(get(&r, FIXED), RegValue::Absent, "Failed backup leaves proxy unchanged");

            let r = MemReg::default();
            *r.drop_write.borrow_mut() = id(OWNER);
            assert!(apply(&r, "Enable").unwrap_err().contains("сохранить копию прежней настройки"));
            assert_eq!(get(&r, FIXED), RegValue::Absent, "Unverified backup prevents policy change");

            let r = MemReg::default();
            *r.fail_write.borrow_mut() = id(FIXED);
            assert!(apply(&r, "Enable").unwrap_err().contains("write denied"));
            assert!(get(&r, OWNER).exists(), "Failed apply retains recovery backup");
            r.fail_write.borrow_mut().clear();
            apply(&r, "Disable").unwrap();
            assert!(!get(&r, OWNER).exists(), "Disable recovers an interrupted apply");

            let r = MemReg::default();
            *r.drop_write.borrow_mut() = id(FIXED);
            assert!(apply(&r, "Enable").unwrap_err().contains("убедиться, что Claude Desktop подключился"));

            let r = MemReg::default();
            apply(&r, "Enable").unwrap();
            *r.fail_remove.borrow_mut() = id(FIXED);
            assert!(apply(&r, "Disable").unwrap_err().contains("removal denied"));
            assert!(get(&r, OWNER).exists(), "Failed restore keeps ownership backup");

            let r = MemReg::default();
            put(&r, OWNER, s("{broken"));
            assert!(apply(&r, "Enable").unwrap_err().contains("повреждена"));
            assert!(apply(&r, "Disable").unwrap_err().contains("повреждена"));
            assert!(r.writes.borrow().is_empty(), "Damaged state causes zero writes");
            assert!(apply(&MemReg::default(), "Reset").unwrap_err().contains("Неизвестная операция"));
        }

        /// Запись прежних версий (скрипт PowerShell) читается, а новая запись -
        /// той же формы.
        #[test]
        fn ownership_record_keeps_the_script_format() {
            let r = MemReg::default();
            put(&r, OWNER, s(r#"{"owner":"ClodHelper","version":1,"proxy_url":"http://127.0.0.1:8890","original":{"exists":false,"kind":null,"data":null}}"#));
            put(&r, FIXED, s(PROXY_URL));
            assert!(apply(&r, "Status").unwrap().managed);
            apply(&r, "Disable").unwrap();
            assert_eq!(get(&r, FIXED), RegValue::Absent);

            let r = MemReg::default();
            put(&r, FIXED, s(""));
            apply(&r, "Enable").unwrap();
            let RegValue::Str(record) = get(&r, OWNER) else { panic!("нет записи владения") };
            let v: serde_json::Value = serde_json::from_str(&record).unwrap();
            assert_eq!(v["original"], serde_json::json!({"exists": true, "kind": "String", "data": ""}));
            assert_eq!(v["owner"], "ClodHelper");
        }

        /// Настоящий реестр: временная ветка HKCU, удаляется после теста.
        #[test]
        #[cfg(target_os = "windows")]
        fn real_registry_roundtrip() {
            let prefix = format!("Software\\ClodHelperTest-{}-claude", std::process::id());
            let store = crate::win::HiveStore::under(crate::win::hkcu(), &prefix);
            let run = || {
                store.write_str(POLICY_KEY, "egressProxyUrl", "")?;
                let st = apply(&store, "Enable")?;
                assert!(st.configured && st.managed);
                assert_eq!(store.read(POLICY_KEY, "egressProxyUrl"), RegValue::Str(PROXY_URL.into()));
                let st = apply(&store, "Disable")?;
                assert!(!st.managed && !st.configured);
                assert_eq!(store.read(POLICY_KEY, "egressProxyUrl"), RegValue::Str(String::new()));
                assert_eq!(store.read(OWNER_KEY, "State"), RegValue::Absent);
                Ok::<(), String>(())
            };
            let result = run();
            let _ = crate::win::hkcu().delete_subkey_all(&prefix);
            result.unwrap();
        }
    }
}
