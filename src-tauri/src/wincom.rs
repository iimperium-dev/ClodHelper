//! Windows: COM вместо PowerShell - правила брандмауэра (INetFwPolicy2),
//! задача Планировщика (ITaskService) и ярлыки (IShellLinkW).
//!
//! Раньше всё это делали скрытые запуски powershell.exe. Microsoft Defender
//! после выпуска 0.9.6 удалил программу за поведение «Persistence»: набор из
//! неподписанного exe, скрытого PowerShell, автозапуска и задачи Планировщика
//! похож на закрепление вредоноса. Те же действия через системные COM-объекты
//! не порождают дочерних процессов вовсе.

use std::path::Path;

use windows::core::{Interface, BSTR, HSTRING};
use windows::Win32::Foundation::{S_OK, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, NetFwPolicy2, NetFwRule, NET_FW_ACTION_BLOCK, NET_FW_IP_PROTOCOL_ANY,
    NET_FW_IP_PROTOCOL_UDP, NET_FW_PROFILE2_ALL, NET_FW_RULE_DIR_OUT,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::TaskScheduler::{
    ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN,
};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_DISPATCH};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

/// COM на время вызова. Поток мог уже войти в COM в другом режиме
/// (RPC_E_CHANGED_MODE) - тогда работаем в нём и не выходим.
struct Com(bool);

impl Com {
    fn init() -> Self {
        // SAFETY: обычная инициализация COM текущего потока.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: парный вызов к успешному CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    }
}

/// COM - в отдельном потоке. В главном потоке окна STA-COM, пока ждёт
/// ответа службы (брандмауэр, Планировщик), прокачивает сообщения окна, и
/// библиотека окна падает: «either event handler is re-entrant». Свой поток
/// со своим COM этого не допускает; вызывающий просто ждёт результат.
fn on_com_thread<T: Send>(f: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let _com = Com::init();
                f()
            })
            .join()
            .unwrap_or_else(|_| Err("сбой при обращении к Windows".to_string()))
    })
}

/// Текст ошибки COM: сообщение Windows и код.
fn text(e: &windows::core::Error) -> String {
    let message = e.message();
    let message = message.trim();
    if message.is_empty() {
        format!("код 0x{:08X}", e.code().0)
    } else {
        format!("{message} (0x{:08X})", e.code().0)
    }
}

// ─── Брандмауэр ─────────────────────────────────────────────────

pub use crate::fwrule::{FwRule, NewRule};

fn policy() -> windows::core::Result<INetFwPolicy2> {
    // SAFETY: CLSID и интерфейс брандмауэра Windows.
    unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
}

/// Все правила брандмауэра (обход коллекции через IEnumVARIANT).
fn all_rules(policy: &INetFwPolicy2) -> windows::core::Result<Vec<INetFwRule>> {
    let mut out = Vec::new();
    // SAFETY: вызовы COM над живыми интерфейсами; каждый VARIANT очищается.
    unsafe {
        let enumerator: IEnumVARIANT = policy.Rules()?._NewEnum()?.cast()?;
        loop {
            let mut item = [VARIANT::default()];
            let mut fetched = 0u32;
            if enumerator.Next(&mut item, &mut fetched) != S_OK || fetched == 0 {
                break;
            }
            let inner = &item[0].Anonymous.Anonymous;
            let dispatch: Option<IDispatch> =
                if inner.vt == VT_DISPATCH { (*inner.Anonymous.pdispVal).clone() } else { None };
            let _ = VariantClear(&mut item[0]);
            if let Some(rule) = dispatch.and_then(|d| d.cast::<INetFwRule>().ok()) {
                out.push(rule);
            }
        }
    }
    Ok(out)
}

fn describe(rule: &INetFwRule) -> windows::core::Result<FwRule> {
    // SAFETY: чтение свойств живого правила.
    unsafe {
        let app = rule.ApplicationName().map(|s| s.to_string()).unwrap_or_default();
        Ok(FwRule {
            id: String::new(),
            name: rule.Name()?.to_string(),
            group: rule.Grouping().map(|s| s.to_string()).unwrap_or_default(),
            active_block: rule.Enabled()? == VARIANT_TRUE
                && rule.Direction()? == NET_FW_RULE_DIR_OUT
                && rule.Action()? == NET_FW_ACTION_BLOCK,
            app: (!app.is_empty()).then_some(app),
        })
    }
}

/// Правила группы `group` (читается без прав администратора).
pub fn group_rules(group: &str) -> Result<Vec<FwRule>, String> {
    on_com_thread(|| {
        let run = || -> windows::core::Result<Vec<FwRule>> {
            let mut out = Vec::new();
            for rule in all_rules(&policy()?)? {
                let r = describe(&rule)?;
                if r.group == group {
                    out.push(r);
                }
            }
            Ok(out)
        };
        run().map_err(|e| format!("Брандмауэр Windows: {}", text(&e)))
    })
}

/// Снять все правила группы. Правила с одинаковым именем снимаются по
/// одному, поэтому несколько проходов. Итог проверяет вызывающий.
pub fn remove_group(group: &str) -> Result<(), String> {
    on_com_thread(|| {
        let run = || -> windows::core::Result<()> {
            let policy = policy()?;
            // SAFETY: вызовы COM над живыми интерфейсами.
            let rules = unsafe { policy.Rules()? };
            for _ in 0..8 {
                let mut names: Vec<String> = Vec::new();
                for rule in all_rules(&policy)? {
                    let r = describe(&rule)?;
                    if r.group == group && !names.contains(&r.name) {
                        names.push(r.name);
                    }
                }
                if names.is_empty() {
                    break;
                }
                for name in names {
                    // SAFETY: см. выше.
                    let _ = unsafe { rules.Remove(&BSTR::from(name)) };
                }
            }
            Ok(())
        };
        run().map_err(|e| format!("Брандмауэр Windows: {}", text(&e)))
    })
}

/// Добавить правило (нужны права администратора).
pub fn add_rule(spec: &NewRule) -> Result<(), String> {
    on_com_thread(|| {
        let run = || -> windows::core::Result<()> {
            // SAFETY: CLSID и интерфейс правила брандмауэра; свойства - до Add.
            unsafe {
                let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
                rule.SetName(&BSTR::from(spec.name.as_str()))?;
                rule.SetDescription(&BSTR::from(spec.description.as_str()))?;
                rule.SetGrouping(&BSTR::from(spec.group.as_str()))?;
                rule.SetDirection(NET_FW_RULE_DIR_OUT)?;
                rule.SetAction(NET_FW_ACTION_BLOCK)?;
                rule.SetProtocol(if spec.udp { NET_FW_IP_PROTOCOL_UDP.0 } else { NET_FW_IP_PROTOCOL_ANY.0 })?;
                if let Some(remote) = &spec.remote {
                    rule.SetRemoteAddresses(&BSTR::from(remote.as_str()))?;
                }
                if let Some(app) = &spec.app {
                    rule.SetApplicationName(&BSTR::from(app.as_str()))?;
                }
                rule.SetProfiles(NET_FW_PROFILE2_ALL.0)?;
                rule.SetEnabled(VARIANT_TRUE)?;
                policy()?.Rules()?.Add(&rule)
            }
        };
        run().map_err(|e| format!("Не удалось добавить правило брандмауэра «{}»: {}", spec.name, text(&e)))
    })
}

// ─── Планировщик заданий ────────────────────────────────────────

fn task_root() -> windows::core::Result<ITaskFolder> {
    // SAFETY: CLSID и интерфейсы Планировщика; пустые VARIANT - локальный
    // компьютер и текущий пользователь.
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let empty = VARIANT::default();
        service.Connect(&empty, &empty, &empty, &empty)?;
        service.GetFolder(&BSTR::from("\\"))
    }
}

/// Нет такой задачи (ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND).
fn task_missing(e: &windows::core::Error) -> bool {
    matches!(e.code().0 as u32, 0x8007_0002 | 0x8007_0003)
}

/// Состояние задачи как у Get-ScheduledTask (Ready, Running, Disabled…).
/// Ok(None) - задачи нет.
pub fn task_state(name: &str) -> Result<Option<String>, String> {
    on_com_thread(|| {
        let run = || -> windows::core::Result<Option<String>> {
            // SAFETY: вызовы COM над живыми интерфейсами.
            let task = match unsafe { task_root()?.GetTask(&BSTR::from(name)) } {
                Ok(task) => task,
                Err(e) if task_missing(&e) => return Ok(None),
                Err(e) => return Err(e),
            };
            // SAFETY: см. выше.
            let state = unsafe { task.State()? };
            Ok(Some(task_state_name(state.0).to_string()))
        };
        run().map_err(|e| text(&e))
    })
}

/// TASK_STATE → имя, как его пишет Get-ScheduledTask.
pub fn task_state_name(state: i32) -> &'static str {
    match state {
        1 => "Disabled",
        2 => "Queued",
        3 => "Ready",
        4 => "Running",
        _ => "Unknown",
    }
}

/// Запустить задачу.
pub fn run_task(name: &str) -> Result<(), String> {
    on_com_thread(|| {
        let run = || -> windows::core::Result<()> {
            // SAFETY: вызовы COM над живыми интерфейсами.
            unsafe {
                let task = task_root()?.GetTask(&BSTR::from(name))?;
                task.Run(&VARIANT::default())?;
            }
            Ok(())
        };
        run().map_err(|e| text(&e))
    })
}

/// Зарегистрировать (или заменить) задачу по XML - то же, что
/// `schtasks /Create /XML /F`. Пользователь задачи - из XML.
pub fn register_task_xml(name: &str, xml: &str) -> Result<(), String> {
    on_com_thread(|| {
        let run = || -> windows::core::Result<()> {
            let empty = VARIANT::default();
            // SAFETY: вызовы COM над живыми интерфейсами.
            unsafe {
                task_root()?.RegisterTask(
                    &BSTR::from(name),
                    &BSTR::from(xml),
                    TASK_CREATE_OR_UPDATE.0,
                    &empty,
                    &empty,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &empty,
                )?;
            }
            Ok(())
        };
        run().map_err(|e| text(&e))
    })
}

// ─── Ярлыки ─────────────────────────────────────────────────────

/// Создать (или заменить) ярлык .lnk: цель, аргументы и иконка - как
/// WScript.Shell.CreateShortcut.
pub fn create_shortcut(path: &Path, target: &str, arguments: &str, icon: &str) -> Result<(), String> {
    on_com_thread(|| {
        let run = || -> windows::core::Result<()> {
            // SAFETY: CLSID и интерфейсы ярлыка оболочки Windows.
            unsafe {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&HSTRING::from(target))?;
                link.SetArguments(&HSTRING::from(arguments))?;
                link.SetIconLocation(&HSTRING::from(icon), 0)?;
                link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
            }
        };
        run().map_err(|e| format!("Не удалось создать ярлык: {}", text(&e)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_states_match_get_scheduled_task() {
        assert_eq!(task_state_name(1), "Disabled");
        assert_eq!(task_state_name(3), "Ready");
        assert_eq!(task_state_name(4), "Running");
        assert_eq!(task_state_name(0), "Unknown");
    }

    /// Ярлык пишется и читается обратно своим же разборщиком .lnk.
    #[test]
    fn shortcut_roundtrip() {
        let dir = std::env::temp_dir().join(format!("clod-helper-lnk-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Проба (proxy).lnk");
        let target = std::env::current_exe().unwrap();
        let target = target.to_string_lossy();
        create_shortcut(&path, &target, "--launch-claude-desktop", &target).unwrap();
        let parsed = crate::lnk::parse(&std::fs::read(&path).unwrap(), &dir).unwrap();
        assert!(parsed.target.eq_ignore_ascii_case(&target), "{} != {target}", parsed.target);
        assert_eq!(parsed.args, "--launch-claude-desktop");
        // Повторное создание заменяет ярлык.
        create_shortcut(&path, &target, "--x", &target).unwrap();
        assert_eq!(crate::lnk::parse(&std::fs::read(&path).unwrap(), &dir).unwrap().args, "--x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Чтение правил и задачи без прав администратора (ничего не меняет).
    #[test]
    fn reads_firewall_and_scheduler_without_elevation() {
        assert!(group_rules("ClodHelper-нет-такой-группы").unwrap().is_empty());
        assert_eq!(task_state("ClodHelper-нет-такой-задачи").unwrap(), None);
    }
}
