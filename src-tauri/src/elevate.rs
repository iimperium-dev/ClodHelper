//! Windows: действие с правами администратора - ровно одно окно UAC.
//!
//! Раньше операцию выполнял скрытый elevated powershell.exe со скриптом.
//! Microsoft Defender счёл такое поведение закреплением вредоноса
//! (Behavior:Win32/Persistence.A!ml) и удалил программу. Теперь Clod Helper
//! запускает сам себя через окно UAC (ShellExecuteExW, глагол "runas"):
//! `clod-helper.exe --elevated <папка операции>`. Запрос (request.json) -
//! только данные: тип операции и проверенные значения; всю работу делает
//! Rust-код программы (winreg, COM брандмауэра). Итог (JSON, той же формы,
//! что писали скрипты) - в result.json рядом: stdout elevated-процесса нам
//! недоступен. Папка операции - в папке настроек Helper, не в общем %TEMP%,
//! и удаляется после операции.
//!
//! Итогу на слово не верим: каждый вызывающий перечитывает фактическое
//! состояние (реестр, правила брандмауэра) без прав администратора.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Флаг командной строки elevated-режима.
pub const FLAG: &str = "--elevated";

/// Итог elevated-операции.
pub struct Outcome {
    /// Пользователь отказал в окне UAC.
    pub cancelled: bool,
    /// Elevated-процесс завершился с кодом 0.
    pub success: bool,
    /// result.json, если операция успела его записать (в т.ч. с ошибкой).
    pub result: Option<String>,
    /// Для отчёта о сбое: код выхода elevated-процесса или почему он не
    /// запустился. Без него «не удалось» в админке не разобрать.
    pub detail: String,
}

/// Операция с правами администратора. Значения проверяет и вызывающий, и
/// elevated-процесс: файл запроса лежит в папке пользователя.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Request {
    /// Политика Claude: "Enable" или "Disable". `guard` - сначала включить
    /// защиту от утечек для этих сервисов (её сбой операции не мешает).
    ClaudePolicy {
        action: String,
        #[serde(default)]
        guard: Option<String>,
        /// Пути exe для запрета UDP (сервис, путь).
        #[serde(default)]
        programs: Vec<(String, String)>,
    },
    /// Политика браузеров: сначала снять с `disable`, потом поставить
    /// `enable` с входом моста `server`.
    BrowserPolicy {
        #[serde(default)]
        enable: Vec<String>,
        #[serde(default)]
        disable: Vec<String>,
        #[serde(default)]
        server: String,
    },
    /// Защита от утечек: сервисы ("claude,telegram") или пусто - снять.
    LeakGuard {
        services: String,
        #[serde(default)]
        programs: Vec<(String, String)>,
    },
    /// Killswitch: пути exe; пусто - снять все правила.
    Killswitch {
        #[serde(default)]
        programs: Vec<String>,
    },
    /// Прокси для программ из магазина с окном на движке Edge
    /// (webview2_route.rs): записать (AppID, аргументы) и снять по AppID.
    #[serde(rename = "webview2-args")]
    WebView2Args {
        #[serde(default)]
        set: Vec<(String, String)>,
        #[serde(default)]
        remove: Vec<String>,
    },
    /// «Отключить и вернуть как было» (restore.rs): всё, что требует прав, -
    /// в одном окне UAC. Каждая часть - своей обычной операцией выключения.
    Restore {
        #[serde(default)]
        claude_policy: bool,
        #[serde(default)]
        leak_guard: bool,
        /// Браузеры, с которых снять политику.
        #[serde(default)]
        browsers: Vec<String>,
        #[serde(default)]
        killswitch: bool,
        /// Программы из магазина (AppID), с которых снять настройку прокси.
        #[serde(default)]
        store_apps: Vec<String>,
    },
}

/// Записать запрос в свежую папку операции и выполнить его с правами
/// администратора (одно окно UAC), дождавшись завершения.
pub fn run(operation: &str, request: &Request) -> Result<Outcome, String> {
    let dir = OperationDir::create(operation)?;
    let body = serde_json::to_string(request).map_err(|e| format!("Не удалось подготовить операцию: {e}"))?;
    std::fs::write(dir.path.join("request.json"), body)
        .map_err(|e| format!("Не удалось подготовить операцию: {e}"))?;
    let exe = std::env::current_exe().map_err(|e| format!("Не удалось запросить права администратора: {e}"))?;
    let launched = shell_runas(&exe, &parameters(&dir.path));
    let result = std::fs::read_to_string(dir.path.join("result.json")).ok();
    Ok(match launched {
        Launch::Exited(code) => Outcome {
            cancelled: false,
            success: code == 0,
            result,
            detail: format!("код {code}"),
        },
        Launch::Cancelled => Outcome { cancelled: true, success: false, result, detail: "отменено".into() },
        Launch::Failed(message) => Outcome {
            cancelled: false,
            success: false,
            result,
            detail: format!("не запустился: {}", message.chars().take(160).collect::<String>()),
        },
    })
}

/// Командная строка elevated-процесса. В путях Windows не бывает кавычек.
fn parameters(dir: &Path) -> String {
    format!("{FLAG} \"{}\"", dir.to_string_lossy())
}

enum Launch {
    Exited(u32),
    Cancelled,
    Failed(String),
}

/// ShellExecuteExW "runas" без окна; ждём завершения процесса.
fn shell_runas(exe: &Path, parameters: &str) -> Launch {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let verb = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let params = wide(parameters.as_ref());
    // SAFETY: структура заполнена нулями и нужными полями; строки живут до
    // конца вызова; дескриптор процесса закрывается ниже.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            let code = GetLastError();
            // ERROR_CANCELLED: пользователь отказал в окне UAC.
            if code == 1223 {
                return Launch::Cancelled;
            }
            return Launch::Failed(std::io::Error::from_raw_os_error(code as i32).to_string());
        }
        if info.hProcess.is_null() {
            return Launch::Failed("нет дескриптора процесса".into());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Launch::Exited(code)
    }
}

/// Режим elevated-процесса: `args` - аргументы после имени программы.
/// None - это обычный запуск.
pub fn cli(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some(FLAG) {
        return None;
    }
    let dir = PathBuf::from(args.get(1)?);
    Some(execute(&dir))
}

/// Выполнить запрос из папки операции и записать result.json.
fn execute(dir: &Path) -> i32 {
    let request = std::fs::read_to_string(dir.join("request.json"))
        .map_err(|e| format!("Не удалось прочитать операцию: {e}"))
        .and_then(|t| serde_json::from_str::<Request>(&t).map_err(|e| format!("Некорректная операция: {e}")));
    let result = match request {
        Ok(request) => perform(&request, is_admin()),
        Err(e) => Err(e),
    };
    let ok = result.is_ok();
    let json = match result {
        Ok(status) => serde_json::json!({"ok": true, "status": status, "error": null}),
        Err(error) => serde_json::json!({"ok": false, "status": null, "error": error}),
    };
    let _ = std::fs::write(dir.join("result.json"), json.to_string());
    if ok {
        0
    } else {
        1
    }
}

/// Выполнить операцию (в elevated-процессе).
fn perform(request: &Request, admin: bool) -> Result<serde_json::Value, String> {
    match request {
        Request::ClaudePolicy { action, guard, programs } => {
            if !admin {
                return Err("Для изменения политики Claude требуются права администратора.".into());
            }
            // Сначала защита от утечек - молча: её сбой не мешает политике.
            if let Some(services) = guard.as_deref().filter(|s| !s.is_empty()) {
                if let Err(e) = crate::leak_guard::apply_elevated(services, programs) {
                    tracing::warn!("защита от утечек вместе с политикой Claude: {e}");
                }
            }
            with_mutex(
                "Global\\ClodHelper.ClaudeProxyPolicy",
                "Другая операция с политикой Claude ещё выполняется.",
                || crate::claude_policy::apply(&crate::win::HiveStore::machine(), action),
            )
            .map(|s| json(&s))
        }
        Request::BrowserPolicy { enable, disable, server } => {
            if !admin {
                return Err("Нужны права администратора.".into());
            }
            with_mutex(
                "Global\\ClodHelper.BrowserProxyPolicy",
                "Другая операция с политикой браузера ещё выполняется.",
                || crate::browser_policy::apply(&crate::win::HiveStore::machine(), enable, disable, server),
            )
            .map(|s| json(&s))
        }
        Request::LeakGuard { services, programs } => {
            if !admin {
                return Err("Нужны права администратора.".into());
            }
            crate::leak_guard::apply_elevated(services, programs).map(|s| json(&s))
        }
        Request::Killswitch { programs } => {
            if !admin {
                return Err("Нужны права администратора.".into());
            }
            crate::firewall::apply_elevated(programs).map(|()| serde_json::json!({}))
        }
        Request::WebView2Args { set, remove } => {
            if !admin {
                return Err("Нужны права администратора.".into());
            }
            with_mutex(
                "Global\\ClodHelper.WebView2Args",
                "Другая операция с настройкой прокси программ ещё выполняется.",
                || crate::webview2_route::apply(&crate::win::HiveStore::machine(), set, remove),
            )
            .map(|()| serde_json::json!({}))
        }
        Request::Restore { claude_policy, leak_guard, browsers, killswitch, store_apps } => {
            if !admin {
                return Err("Нужны права администратора.".into());
            }
            // Порядок и пропуски - restore::admin_steps: сначала защита и
            // старая блокировка, политики - только если они снялись. Итог по
            // частям: null - без ошибки; вызывающий всё равно перечитывает
            // состояние сам.
            use crate::restore::Part;
            let mut parts = Vec::new();
            for (on, part) in [
                (*leak_guard, Part::LeakGuard),
                (*killswitch, Part::Killswitch),
                (*claude_policy, Part::ClaudePolicy),
                (!browsers.is_empty(), Part::Browsers),
                (!store_apps.is_empty(), Part::StoreApps),
            ] {
                if on {
                    parts.push(part);
                }
            }
            let steps = crate::restore::admin_steps(&parts, |part| match part {
                Part::LeakGuard => crate::leak_guard::apply_elevated("", &[]).map(|_| ()),
                Part::Killswitch => crate::firewall::apply_elevated(&[]),
                Part::ClaudePolicy => with_mutex(
                    "Global\\ClodHelper.ClaudeProxyPolicy",
                    "Другая операция с политикой Claude ещё выполняется.",
                    || crate::claude_policy::apply(&crate::win::HiveStore::machine(), "Disable"),
                )
                .map(|_| ()),
                Part::Browsers => with_mutex(
                    "Global\\ClodHelper.BrowserProxyPolicy",
                    "Другая операция с политикой браузера ещё выполняется.",
                    || crate::browser_policy::apply(&crate::win::HiveStore::machine(), &[], browsers, ""),
                )
                .map(|_| ()),
                Part::StoreApps => with_mutex(
                    "Global\\ClodHelper.WebView2Args",
                    "Другая операция с настройкой прокси программ ещё выполняется.",
                    || crate::webview2_route::apply(&crate::win::HiveStore::machine(), &[], store_apps),
                ),
                _ => Ok(()),
            });
            let out: serde_json::Map<String, serde_json::Value> = steps
                .into_iter()
                .map(|(part, error)| (part.name().to_string(), error.map_or(serde_json::Value::Null, serde_json::Value::String)))
                .collect();
            Ok(serde_json::Value::Object(out))
        }
    }
}

fn json<T: Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
}

/// Процесс с правами администратора (токен повышен).
fn is_admin() -> bool {
    // SAFETY: функция без аргументов.
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// Одна операция с политикой за раз - тот же именованный мьютекс, что у
/// прежних скриптов (ждём до 15 с; брошенный мьютекс - наш).
fn with_mutex<T>(name: &str, busy: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: имя - строка с нулём; дескриптор закрывается ниже.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
    if handle.is_null() {
        return Err(busy.to_string());
    }
    // SAFETY: живой дескриптор мьютекса.
    let wait = unsafe { WaitForSingleObject(handle, 15_000) };
    let locked = wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED;
    let result = if locked { f() } else { Err(busy.to_string()) };
    // SAFETY: освобождаем только захваченный мьютекс; дескриптор наш.
    unsafe {
        if locked {
            ReleaseMutex(handle);
        }
        CloseHandle(handle);
    }
    result
}

struct OperationDir {
    path: PathBuf,
}

impl OperationDir {
    fn create(operation: &str) -> Result<Self, String> {
        let parent = dirs::config_dir()
            .ok_or_else(|| "Не найдена папка настроек Helper".to_string())?
            .join("Clod Helper");
        std::fs::create_dir_all(&parent)
            .map_err(|e| format!("Не удалось создать папку операции: {e}"))?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let path = parent.join(format!("{operation}-{}-{nonce}", std::process::id()));
        // Никогда не переиспользуем запрос или итог прошлой операции.
        std::fs::create_dir(&path)
            .map_err(|e| format!("Не удалось создать папку операции: {e}"))?;
        Ok(Self { path })
    }
}

impl Drop for OperationDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_command_line_quotes_the_operation_dir() {
        assert_eq!(parameters(Path::new("C:\\A B\\op-1")), "--elevated \"C:\\A B\\op-1\"");
        assert_eq!(cli(&["--tray".into()]), None);
        assert_eq!(cli(&[FLAG.into()]), None, "без папки - обычный запуск");
    }

    #[test]
    fn requests_roundtrip_as_plain_data() {
        let all = [
            Request::ClaudePolicy {
                action: "Enable".into(),
                guard: Some("claude,telegram".into()),
                programs: vec![("claude".into(), "C:\\Claude.exe".into())],
            },
            Request::BrowserPolicy {
                enable: vec!["com.google.Chrome".into()],
                disable: vec![],
                server: "127.0.0.1:8890".into(),
            },
            Request::LeakGuard { services: String::new(), programs: vec![] },
            Request::Killswitch { programs: vec!["C:\\node.exe".into()] },
            Request::Restore {
                claude_policy: true,
                leak_guard: true,
                browsers: vec!["com.microsoft.Edge".into()],
                killswitch: false,
                store_apps: vec!["5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into()],
            },
            Request::WebView2Args {
                set: vec![("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into(), "--proxy-server=http://127.0.0.1:8889".into())],
                remove: vec![],
            },
        ];
        for r in all {
            let text = serde_json::to_string(&r).unwrap();
            assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), r, "{text}");
        }
        let text = serde_json::to_string(&Request::LeakGuard { services: "claude".into(), programs: vec![] }).unwrap();
        assert!(text.contains(r#""op":"leak-guard""#), "{text}");
        let text = serde_json::to_string(&Request::WebView2Args { set: vec![], remove: vec![] }).unwrap();
        assert!(text.contains(r#""op":"webview2-args""#), "{text}");
    }

    /// Без прав администратора операции ничего не делают.
    #[test]
    fn operations_require_administrator() {
        let deny = |r: Request| perform(&r, false).unwrap_err();
        assert!(deny(Request::ClaudePolicy { action: "Enable".into(), guard: None, programs: vec![] })
            .contains("требуются права администратора"));
        assert_eq!(
            deny(Request::LeakGuard { services: "claude".into(), programs: vec![] }),
            "Нужны права администратора."
        );
        assert_eq!(deny(Request::Killswitch { programs: vec![] }), "Нужны права администратора.");
        assert_eq!(
            deny(Request::BrowserPolicy { enable: vec![], disable: vec![], server: String::new() }),
            "Нужны права администратора."
        );
        assert_eq!(
            deny(Request::Restore {
                claude_policy: true,
                leak_guard: true,
                browsers: vec![],
                killswitch: true,
                store_apps: vec![]
            }),
            "Нужны права администратора."
        );
        let text = r#"{"op":"restore","leak_guard":true}"#;
        assert_eq!(
            serde_json::from_str::<Request>(text).unwrap(),
            Request::Restore { claude_policy: false, leak_guard: true, browsers: vec![], killswitch: false, store_apps: vec![] },
            "необязательные поля - по умолчанию"
        );
        assert_eq!(
            deny(Request::WebView2Args { set: vec![], remove: vec!["A.B_abcdefghijklm!App".into()] }),
            "Нужны права администратора."
        );
    }

    /// Итог пишется в result.json той же формы, что у прежних скриптов.
    #[test]
    fn execute_writes_result_json() {
        let dir = std::env::temp_dir().join(format!("clod-helper-elevate-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("request.json"), "{\"op\":\"unknown\"}").unwrap();
        assert_eq!(execute(&dir), 1);
        let result: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("result.json")).unwrap()).unwrap();
        assert_eq!(result["ok"], false);
        assert!(result["error"].as_str().unwrap().contains("Некорректная операция"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mutex_serializes_operations() {
        let name = format!("Local\\ClodHelperTest-{}", std::process::id());
        assert_eq!(with_mutex(&name, "занято", || Ok(7)), Ok(7));
        assert_eq!(with_mutex(&name, "занято", || Err::<(), _>("x".to_string())), Err("x".into()));
    }
}
