//! Регистрация задачи моста через `schtasks /Create /XML`.
//!
//! Раньше задачу ставил Register-ScheduledTask, а запуск PowerShell на этой
//! машине стоит около 2 секунд. Регистрация идёт при каждой смене пула,
//! резервов, назначений и режима. XML ниже повторяет поле в поле и в том же
//! порядке файл задачи, который записывал PowerShell (сверено с
//! `%SystemRoot%\System32\Tasks\ClodBridge` и `schtasks /Query /XML`).
//! Если schtasks отказал - тот же XML через COM Планировщика (ITaskService):
//! он и задачу поставит, и вернёт понятный текст ошибки. PowerShell больше
//! не запускается: Defender счёл его скрытые запуски закреплением вредоноса.

use std::path::PathBuf;

/// Пользователь в виде DOMAIN\user, как `$env:USERDOMAIN\$env:USERNAME`
/// у прежней регистрации через PowerShell.
fn task_user() -> Option<String> {
    let user = std::env::var("USERNAME").ok().filter(|u| !u.is_empty())?;
    Some(match std::env::var("USERDOMAIN") {
        Ok(d) if !d.is_empty() => format!("{d}\\{user}"),
        _ => user,
    })
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// XML задачи. Настройки - как у New-ScheduledTaskSettingsSet
/// -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
/// -RestartCount 999 -RestartInterval 1 мин -ExecutionTimeLimit 0
/// -MultipleInstances IgnoreNew; вход Interactive, права обычные.
pub(super) fn task_xml(user: &str, command: &str, arguments: &str) -> String {
    let user = esc(user);
    let command = esc(command);
    let arguments = esc(arguments);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.3" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo />
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <Duration>PT10M</Duration>
      <WaitTimeout>PT1H</WaitTimeout>
      <StopOnIdleEnd>true</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <DisallowStartOnRemoteAppSession>false</DisallowStartOnRemoteAppSession>
    <UseUnifiedSchedulingEngine>true</UseUnifiedSchedulingEngine>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>999</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
    .replace('\n', "\r\n")
}

/// Временный файл XML в UTF-16 LE с BOM: так schtasks читает кириллицу в
/// путях профиля без потерь. Удаляется при выходе из области видимости.
struct TempXml(PathBuf);

impl TempXml {
    fn write(xml: &str) -> Result<Self, String> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "clod-helper-task-{}-{}.xml",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        let bytes: Vec<u8> = [0xFF_u8, 0xFE]
            .into_iter()
            .chain(xml.encode_utf16().flat_map(|u| u.to_le_bytes()))
            .collect();
        std::fs::write(&path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for TempXml {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `schtasks /Create /XML`. Err - текст schtasks (для журнала).
fn register_via_schtasks(name: &str, command: &str, arguments: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let user = task_user().ok_or("нет имени пользователя в окружении")?;
    let file = TempXml::write(&task_xml(&user, command, arguments))?;
    let out = std::process::Command::new("schtasks")
        .arg("/Create")
        .arg("/TN")
        .arg(name)
        .arg("/XML")
        .arg(&file.0)
        .arg("/F")
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("schtasks не запустился: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let mut text = oem_to_string(&out.stderr);
    if text.trim().is_empty() {
        text = oem_to_string(&out.stdout);
    }
    Err(format!("schtasks {}: {}", out.status, text.trim()))
}

/// Вывод консольной программы в OEM-кодировке (cp866 на русской Windows).
fn oem_to_string(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};
    if bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).to_string();
    }
    let mut wide = vec![0u16; bytes.len() * 2];
    // SAFETY: длины переданы явно, буфер с запасом.
    let n = unsafe {
        MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), bytes.len() as i32, wide.as_mut_ptr(), wide.len() as i32)
    };
    String::from_utf16_lossy(&wide[..n.max(0) as usize])
}

/// Зарегистрировать (или заменить) задачу `name`, которая при входе
/// пользователя запускает `command arguments`.
pub(crate) fn register_task(name: &str, command: &str, arguments: &str) -> Result<(), String> {
    match register_via_schtasks(name, command, arguments) {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::warn!("регистрация задачи через schtasks не удалась ({e}), пробую Планировщик через COM");
            register_via_com(name, command, arguments).map_err(|com| {
                // Тексты schtasks и COM - в журнал, человеку - понятная причина.
                tracing::warn!("регистрация задачи через COM не удалась: {com}");
                register_error_text(&com, &e)
            })
        }
    }
}

/// Планировщик отказал в правах: задачу создал другой пользователь или
/// администратор, или запись блокирует антивирус.
const DENIED: &str = concat!(
    "Windows не дала включить автозапуск моста: не хватает прав. ",
    "Так бывает, если задачу раньше создал другой пользователь или её блокирует антивирус."
);

/// Отказ в правах - по коду COM, тексту schtasks или уже готовому тексту.
pub(crate) fn register_denied(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("0x80070005") || t.contains("access is denied") || t.contains("отказано в доступе") || text.starts_with(DENIED)
}

/// Оба пути регистрации отказали: причина для человека. В ответах COM и
/// schtasks часто точнее одно из двух, поэтому смотрим оба.
fn register_error_text(com: &str, schtasks: &str) -> String {
    if register_denied(com) || register_denied(schtasks) {
        return DENIED.into();
    }
    let both = format!("{com} {schtasks}").to_lowercase();
    // SCHED_E_SERVICE_NOT_RUNNING, служба отключена (ERROR_SERVICE_DISABLED).
    if both.contains("0x80041315") || both.contains("0x80070422") || both.contains("service is not running")
        || both.contains("служба планировщика")
    {
        return "Служба «Планировщик заданий» в Windows выключена, поэтому автозапуск моста не включился.".into();
    }
    "Windows не дала включить автозапуск моста. Повторите или перезагрузите компьютер.".into()
}

/// Тот же XML через COM Планировщика - запасной путь.
fn register_via_com(name: &str, command: &str, arguments: &str) -> Result<(), String> {
    let user = task_user().ok_or("нет имени пользователя в окружении")?;
    crate::wincom::register_task_xml(name, &task_xml(&user, command, arguments))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escapes_paths_and_args() {
        let xml = task_xml(r"PC\Мария & Co", r"C:\Users\Мария & Co\clod-bridge.exe", r#"--rules "C:\a<b>.json""#);
        assert!(xml.contains(r"<UserId>PC\Мария &amp; Co</UserId>"));
        assert!(xml.contains(r"<Command>C:\Users\Мария &amp; Co\clod-bridge.exe</Command>"));
        assert!(xml.contains(r"<Arguments>--rules &quot;C:\a&lt;b&gt;.json&quot;</Arguments>"));
        assert!(!xml.contains("\n\n") && xml.matches('\n').count() == xml.matches("\r\n").count());
    }

    /// Отказ регистрации - понятный текст без «schtasks» и кодов; отказ в
    /// правах узнаётся и по готовому тексту (по нему мост поднимают напрямую).
    #[test]
    fn register_errors_are_human() {
        let denied = register_error_text(
            "Отказано в доступе. (0x80070005)",
            "schtasks exit code: 1: ОШИБКА: Отказано в доступе.",
        );
        assert!(denied.starts_with("Windows не дала включить автозапуск моста: не хватает прав"));
        assert!(register_denied(&denied), "готовый текст тоже узнаётся");
        assert!(register_denied("Не удалось запустить задачу: Access is denied. (0x80070005)"));
        let off = register_error_text("Служба планировщика заданий не запущена. (0x80041315)", "schtasks exit code: 1:");
        assert!(off.contains("«Планировщик заданий»") && !register_denied(&off));
        let other = register_error_text("код 0x80004005", "schtasks exit code: 1: ОШИБКА: что-то");
        assert_eq!(other, "Windows не дала включить автозапуск моста. Повторите или перезагрузите компьютер.");
        for t in [denied, off, other] {
            assert!(!t.contains("schtasks") && !t.contains("0x"), "{t}");
        }
    }
}
