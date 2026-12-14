//! Мастер установки одним вызовом.

#![allow(unused_imports)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::apps::{self, AppProfile, AppProfileStatus, ShortcutTarget};
use crate::env_proxy::{self, GlobalProxyEnv};
use crate::firewall::{self, KillswitchStatus};
use crate::proxy::{self, ProxyCheckResult, ProxyConfig};
use crate::settings::{self, Settings};
use crate::shim::{self, ShimStatus, ShimTestResult};

use super::*;

// ─── Новый мастер (3 шага): установка одним вызовом ──────────────

/// Результат установки нового мастера.
#[derive(Debug, Serialize)]
pub struct WizardInstallResult {
    /// Реальная проверка соединения через мост (не «зелёный pill по флагу»).
    pub test: shim::ShimTestResult,
    /// Включилось ли системное проксирование (env). false - не фатально,
    /// режим включается в «Приложениях» → Claude Desktop → ⚙.
    pub env_on: bool,
    /// Браузер («Во всех браузерах»: системная автонастройка прокси): "ok" -
    /// сайты AI-сервисов идут через мост, "skip" - не включали (причина в
    /// browser_note), "err" - не вышло.
    pub browser: &'static str,
    /// Почему браузер не подключён - одной строкой для «Готово».
    pub browser_note: Option<String>,
    /// Claude Desktop: "ok" - подключён к мосту, "err" - не вышло (отказ в
    /// окне системы, чужая политика), "absent" - не установлен.
    pub claude: &'static str,
    /// Почему Claude Desktop не подключился - для «Готово».
    pub claude_error: Option<String>,
    /// Claude Desktop был открыт во время подключения: настройка прокси
    /// подхватится только после перезапуска.
    pub claude_running: bool,
}

/// Какие приложения уже стоят: мастер предлагает поставить недостающие и
/// опрашивает это раз в несколько секунд, пока идёт установка.
#[derive(Debug, Serialize)]
pub struct WizardApps {
    pub claude: bool,
    pub codex: bool,
}

/// Свежая проверка без кэша: человек только что поставил приложение.
#[tauri::command]
pub async fn wizard_apps() -> WizardApps {
    tokio::task::spawn_blocking(|| WizardApps {
        claude: crate::claude_desktop::detect_now().is_some(),
        codex: apps::codex_installed(),
    })
    .await
    .unwrap_or(WizardApps { claude: false, codex: false })
}

/// Где поставить приложение. Windows - страница в Microsoft Store (ID
/// сверены с каталогом Store: пакеты AnthropicPBC.Claude и OpenAI.Codex,
/// их же ищет детект), macOS - страница загрузки на сайте разработчика.
fn store_url(id: &str) -> Option<&'static str> {
    #[cfg(target_os = "windows")]
    let url = match id {
        "claude" => "ms-windows-store://pdp/?ProductId=9P6K58THS811",
        "codex" => "ms-windows-store://pdp/?ProductId=9PLM9XGG6VKS",
        _ => return None,
    };
    #[cfg(not(target_os = "windows"))]
    let url = match id {
        "claude" => "https://claude.com/download",
        "codex" => "https://openai.com/codex/",
        _ => return None,
    };
    Some(url)
}

/// Открыть страницу установки приложения. Адреса - только свои, из кода:
/// схема ms-windows-store открывается отсюда, а не из интерфейса.
#[tauri::command]
pub fn wizard_open_store(app: String) -> Result<(), String> {
    let url = store_url(&app).ok_or("Неизвестное приложение")?;
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| format!("Не удалось открыть магазин: {e}"))
}

/// macOS: «Системные настройки → Основные → Объекты входа» - там разрешают
/// автозапуск программы. Адрес - из кода, как у магазина: интерфейс такие
/// схемы сам не открывает.
#[tauri::command]
pub fn open_login_items() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        tauri_plugin_opener::open_url("x-apple.systempreferences:com.apple.LoginItems-Settings.extension", None::<&str>)
            .map_err(|e| format!("Не удалось открыть Системные настройки: {e}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Только для macOS".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_urls_are_known_and_fixed() {
        for id in ["claude", "codex"] {
            let url = store_url(id).unwrap();
            if cfg!(target_os = "windows") {
                assert!(url.starts_with("ms-windows-store://pdp/?ProductId=9"));
            } else {
                assert!(url.starts_with("https://"));
            }
        }
        assert!(store_url("https://evil.example").is_none());
    }

    /// Ошибки установки моста - по-человечески, без «os error» и путей.
    #[test]
    fn install_errors_are_human() {
        use std::io::ErrorKind;
        let denied = install_error_text(Some(if cfg!(target_os = "windows") { 5 } else { 13 }), ErrorKind::PermissionDenied);
        assert!(denied.contains("антивирус") && denied.contains("«Повторить»"), "{denied}");
        assert!(install_error_text(None, ErrorKind::Other).starts_with("Не получилось установить мост"));
        if cfg!(target_os = "windows") {
            assert!(install_error_text(Some(32), ErrorKind::Other).starts_with("Файл моста занят"));
            assert!(install_error_text(Some(112), ErrorKind::Other).contains("не хватает места"));
            assert!(install_error_text(Some(225), ErrorKind::Other).starts_with("Антивирус"));
        }
        let e = std::io::Error::from_raw_os_error(if cfg!(target_os = "windows") { 5 } else { 13 });
        assert_eq!(install_error("copy C:\\x", &e), denied);
    }

    #[test]
    fn task_errors_are_human() {
        let denied = task_error_text("Не удалось запустить мост: задача запущена; итог задачи 0x80070005 - нет доступа");
        assert!(denied.contains("не хватает прав") && denied.contains("антивирус"), "{denied}");
        let quarantine = "Не найден C:\\Users\\u\\clod-bridge.exe. Проверьте журнал защиты Windows: файл мог быть помещён в карантин.";
        assert_eq!(task_error_text(quarantine), quarantine);
        let svc = "Служба «Планировщик заданий» в Windows выключена, поэтому автозапуск моста не включился.";
        assert_eq!(task_error_text(svc), svc);
        // Отказ Планировщика уже объяснён (другой пользователь или антивирус) - не переписываем.
        let owner = "Windows не дала включить автозапуск моста: не хватает прав. Так бывает, если задачу раньше создал другой пользователь или её блокирует антивирус.";
        assert_eq!(task_error_text(owner), owner);
        let raw = task_error_text("write C:\\Users\\u\\settings.json.tmp: The device is not ready. (os error 21)");
        assert!(raw.starts_with("Мост не запустился") && !raw.contains("os error"), "{raw}");
    }

    #[test]
    fn claude_errors_are_human() {
        assert!(claude_error_text("Мост Claude не отвечает на порту 8890").starts_with("Мост ещё не запустился"));
        let policy = "Claude Desktop уже настроен на другой прокси. Clod Helper эту настройку не трогает.";
        assert_eq!(claude_error_text(policy), policy);
        assert!(claude_error_text("Не удалось обновить мост: os error 32").starts_with("Не получилось подключить Claude Desktop"));
    }

    /// Браузер: чужой прокси или сценарий в системе мастер не заменяет.
    #[test]
    fn browser_left_alone_when_system_has_foreign_proxy() {
        use crate::system_pac::ProxyConf;
        let clean = ProxyConf { flags: 1 | 8, ..Default::default() };
        assert!(browser_plan(&clean, false).is_ok(), "автоопределение Windows - не чужая настройка");
        let ours = ProxyConf::ours(crate::system_pac::PAC_BASE);
        assert!(browser_plan(&ours, false).is_ok());
        let manual = ProxyConf { flags: 1 | 2, server: Some("127.0.0.1:2080".into()), ..Default::default() };
        assert!(browser_plan(&manual, false).unwrap_err().contains("другой прокси"));
        let corp = ProxyConf { flags: 1 | 4, pac_url: Some("http://corp/wpad.dat".into()), ..Default::default() };
        assert!(browser_plan(&corp, false).unwrap_err().contains("«Сайтах»"));
        assert!(browser_plan(&clean, true).is_err(), "режим «только в выбранных» не трогаем");
    }
}

/// Подключить Claude Desktop к мосту. Уже подключён - ничего не спрашиваем.
/// Windows спросит разрешение администратора, macOS - пароль, один раз.
/// Err - почему не вышло, для «Готово» (тексты политики уже для человека).
pub(crate) async fn connect_claude(app: &AppHandle) -> Result<(), String> {
    let configured = tokio::task::spawn_blocking(crate::claude_policy::status)
        .await
        .ok()
        .and_then(|r| r.ok())
        .is_some_and(|s| s.configured);
    if configured {
        return Ok(());
    }
    claude_proxy_enable(app.clone()).await.map(|_| ()).map_err(|e| {
        tracing::warn!("мастер: Claude Desktop не подключился: {e}");
        claude_error_text(&e)
    })
}

/// Причина отказа подключения Claude Desktop для итога мастера. Тексты
/// политики (чужой прокси, отказ в окне прав) уже для человека и называют
/// Claude Desktop. Проверки моста пишут о портах и режимах, прочие ошибки
/// (обновление моста, реестр) - технические: человеку важнее, что делать.
fn claude_error_text(e: &str) -> String {
    if e.starts_with("Мост Claude") {
        return "Мост ещё не запустился. Подключите Claude Desktop через минуту в «Приложениях».".into();
    }
    if e.contains("Claude Desktop") {
        return e.to_string();
    }
    "Не получилось подключить Claude Desktop. Подключите его позже в «Приложениях».".into()
}

/// Понятная причина, по которой не установился файл моста. Сырой текст -
/// в журнал (для отчёта), человеку - что случилось и что делать.
fn install_error(what: &str, e: &std::io::Error) -> String {
    tracing::warn!("мастер: {what}: {e}");
    install_error_text(e.raw_os_error(), e.kind())
}

/// Как называть систему в текстах ошибок.
const OS_NAME: &str = if cfg!(target_os = "windows") { "Windows" } else { "macOS" };

fn install_error_text(code: Option<i32>, kind: std::io::ErrorKind) -> String {
    // Windows: 5 - отказано в доступе, 225/226 - файл заражён или удалён
    // антивирусом, 32/33 - файл занят, 112 - диск полон.
    // macOS: 1/13 - нет прав, 28 - диск полон.
    let win = cfg!(target_os = "windows");
    let denied = kind == std::io::ErrorKind::PermissionDenied
        || matches!((win, code), (true, Some(5)) | (false, Some(1 | 13)));
    match (win, code) {
        (true, Some(225 | 226)) => {
            "Антивирус не дал записать файл моста. Разрешите Clod Helper в антивирусе и нажмите «Повторить».".into()
        }
        (true, Some(32 | 33)) => concat!(
            "Файл моста занят другой программой. Подождите минуту и нажмите «Повторить». ",
            "Не поможет - перезагрузите компьютер."
        )
        .into(),
        (true, Some(112)) | (false, Some(28)) => {
            "На диске не хватает места для моста. Освободите место и нажмите «Повторить».".into()
        }
        _ if denied => format!(
            "{OS_NAME} не дала записать файл моста. Часто так делает антивирус: проверьте его журнал, разрешите Clod Helper и нажмите «Повторить»."
        ),
        _ => "Не получилось установить мост. Нажмите «Повторить». Не поможет - сообщите о проблеме.".into(),
    }
}

/// Мост не встал в автозапуск или не запустился: понятный текст. Готовые
/// тексты (автозапуск, служба Планировщика, антивирус, «файл в карантине»)
/// идут как есть, коды системы - только в журнал.
fn task_error_text(raw: &str) -> String {
    tracing::warn!("мастер: автозапуск и запуск моста: {raw}");
    let human = ["Windows не дала включить автозапуск моста", "Служба «Планировщик заданий»", "Антивирус", "Не найден "];
    if human.iter().any(|p| raw.starts_with(p)) {
        return raw.to_string();
    }
    let low = raw.to_lowercase();
    let denied = ["os error 5)", "os error 13)", "access is denied", "отказано в доступе", "нет доступа", "0x80070005"]
        .iter()
        .any(|m| low.contains(m));
    if denied {
        return format!(
            "{OS_NAME} не дала запустить мост: не хватает прав. Часто так делает антивирус: проверьте его журнал, разрешите Clod Helper и нажмите «Повторить»."
        );
    }
    "Мост не запустился. Нажмите «Повторить». Не поможет - перезагрузите компьютер или сообщите о проблеме.".into()
}

/// Установка для нового мастера: мост из ресурсов → настройки + задача
/// автозапуска + старт → системное проксирование → пресеты приложений →
/// честная проверка соединения. Прогресс - события "wizard:step"
/// ("<фаза>:start|ok|err"). Легаси PS-скрипты (python-мост, npm, режимы
/// установки) в этом пути не участвуют - всё делают существующие Rust-пути.
#[tauri::command]
pub async fn wizard_install(
    app: AppHandle,
    proxy_url: String,
) -> Result<WizardInstallResult, String> {
    let step = |phase: &str, state: &str| {
        let _ = app.emit("wizard:step", format!("{phase}:{state}"));
    };
    // Пока идёт установка мастера, тихая установка обновления ждёт.
    let _busy = crate::auto_update::busy_guard();
    proxy::parse(&proxy_url)?;

    // 1) Мост: копия из ресурсов в %LOCALAPPDATA%\ClaudeDesktopProxy.
    step("bridge", "start");
    let src = resolve_resource(&app, shim::BRIDGE_EXE)?;
    let dst = shim::bridge_exe_path()
        .ok_or_else(|| "Не нашёл папку ClaudeDesktopProxy".to_string())?;
    let copied = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let _ = shim::stop(); // переустановка поверх живого моста: exe залочен
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| install_error(&format!("create dir {}", parent.display()), &e))?;
        }
        let mut last_err = None;
        for _ in 0..3 {
            match shim::install_bridge_binary(&src, &dst) {
                Ok(_) => {
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(std::time::Duration::from_millis(400));
                }
            }
        }
        match last_err {
            None => Ok(()),
            Some(e) => Err(install_error(&format!("copy {}", dst.display()), &e)),
        }
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    if let Err(e) = copied {
        step("bridge", "err");
        return Err(e);
    }
    step("bridge", "ok");

    // 2) Настройки + задача автозапуска + запуск моста.
    step("task", "start");
    let url = proxy_url.clone();
    let started = tokio::task::spawn_blocking(move || -> Result<(), String> {
        settings::set_proxy_url(url.clone())?;
        crate::tasks::register(&url)?;
        shim::restart()
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    if let Err(e) = started {
        step("task", "err");
        return Err(task_error_text(&e));
    }
    step("task", "ok");

    // 3) Системное проксирование - главный выключатель новой модели.
    //    Неудача не фатальна: режим есть в настройках Claude Desktop.
    step("env", "start");
    let env_on = tokio::task::spawn_blocking(|| {
        env_proxy::set(&format!("http://127.0.0.1:{}", shim::LISTEN_PORT)).is_ok()
    })
    .await
    .unwrap_or(false);
    step("env", if env_on { "ok" } else { "err" });

    // 4) Браузер: сайты AI-сервисов через мост («Во всех браузерах»). Без
    //    этого Claude Desktop и Claude Code просят войти, а страница входа в
    //    браузере из России не открывается. Чужой прокси в системе не трогаем.
    step("browser", "start");
    let (browser, browser_note) = tokio::task::spawn_blocking(connect_browser)
        .await
        .unwrap_or(("err", Some(BROWSER_LATER.to_string())));
    step("browser", browser);

    // 5) Пресеты профилей приложений - чтобы раздел «Приложения» был готов.
    step("presets", "start");
    let _ = tokio::task::spawn_blocking(settings::load_with_presets).await;
    step("presets", "ok");

    // 6) Claude Desktop: штатный прокси Claude - одна системная просьба
    //    (Windows - окно разрешения, macOS - пароль) прямо в мастере, а не
    //    поиск кнопки потом. Отмена или конфликт не фатальны: в «Приложениях»
    //    будет «Подключить». Нет Claude Desktop - следующий шаг мастера
    //    предложит его поставить.
    let has_claude = tokio::task::spawn_blocking(|| crate::claude_desktop::detect_now().is_some())
        .await
        .unwrap_or(false);
    let (claude, claude_error, claude_running) = if has_claude {
        step("claude", "start");
        let r = connect_claude(&app).await;
        step("claude", if r.is_ok() { "ok" } else { "err" });
        let running = tokio::task::spawn_blocking(crate::claude_desktop::running).await.unwrap_or(false);
        (if r.is_ok() { "ok" } else { "err" }, r.err(), running)
    } else {
        step("claude", "skip");
        ("absent", None, false)
    };

    // Telegram мастер не трогает: подключается по выбору пользователя кнопкой
    // в «Приложениях». Раньше мастер сам включал Telegram защиту от утечек
    // (закрывая прямой выход) - и тот оставался без связи, если человек не
    // нажал «Подключить» в окне Telegram или прокси ему был не нужен.

    // 7) Честная проверка: реальный запрос через мост, не зелёный pill.
    step("test", "start");
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let test = shim::test().await;
    step("test", if test.ok { "ok" } else { "err" });

    Ok(WizardInstallResult { test, env_on, browser, browser_note, claude, claude_error, claude_running })
}

/// Браузер не подключился - где включить потом.
const BROWSER_LATER: &str = "Браузер не подключился. Включить можно в «Сайтах», «Во всех браузерах».";

/// Можно ли мастеру включить «Во всех браузерах». Err - почему нет, одной
/// строкой для «Готово». Чужой прокси или сценарий настройки в системе
/// (VPN, программа обхода блокировок, настройка компании) мастер не
/// заменяет сам: это решение человека, а сценарий компании после замены не
/// работал бы как запасной путь. Режим «только в выбранных» тоже не трогаем.
fn browser_plan(conf: &crate::system_pac::ProxyConf, selected_only: bool) -> Result<(), &'static str> {
    if selected_only {
        return Err("Браузеры настроены раньше в «Сайтах», мастер их не трогал.");
    }
    if conf.foreign().is_some() {
        return Err(
            "В системе уже есть другой прокси, браузер оставлен как есть. Включить можно в «Сайтах».",
        );
    }
    Ok(())
}

/// Включить «Во всех браузерах» для мастера: ("ok" | "skip" | "err", причина).
/// Мост только что перезапущен - ждём вход сайтов (он и отдаёт сценарий PAC),
/// иначе браузер спрашивал бы сценарий у закрытого порта.
fn connect_browser() -> (&'static str, Option<String>) {
    let conf = match crate::system_pac::read() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("мастер: настройки прокси системы не читаются: {e}");
            return ("skip", Some(BROWSER_LATER.into()));
        }
    };
    if let Err(why) = browser_plan(&conf, settings::load().sites_scope_selected) {
        return ("skip", Some(why.into()));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    while !crate::tasks::sites_listener_up() {
        if std::time::Instant::now() >= deadline {
            tracing::warn!("мастер: вход сайтов моста не открылся, браузер не подключаю");
            return ("skip", Some(BROWSER_LATER.into()));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    match crate::system_pac::enable() {
        Ok(st) if st.active => ("ok", None),
        Ok(_) => ("err", Some(BROWSER_LATER.into())),
        Err(e) => {
            tracing::warn!("мастер: «Во всех браузерах» не включилось: {e}");
            ("err", Some(BROWSER_LATER.into()))
        }
    }
}

/// Подключение Claude Desktop из шага «Приложения».
#[derive(Debug, Serialize)]
pub struct WizardClaudeConnect {
    /// false - отказ в окне системы или ошибка (можно позже в «Приложениях»).
    pub ok: bool,
    /// Открыт (магазин часто сам запускает приложение после установки):
    /// прокси подхватится после перезапуска.
    pub running: bool,
    /// Почему не подключился - для «Готово».
    pub error: Option<String>,
}

/// Мастер: Claude Desktop только что поставили - подключить к мосту.
/// Err - Claude Desktop так и не нашёлся.
#[tauri::command]
pub async fn wizard_connect_claude(app: AppHandle) -> Result<WizardClaudeConnect, String> {
    let found = tokio::task::spawn_blocking(|| crate::claude_desktop::detect_now().is_some())
        .await
        .unwrap_or(false);
    if !found {
        return Err("Claude Desktop не найден".into());
    }
    let r = connect_claude(&app).await;
    let running = tokio::task::spawn_blocking(crate::claude_desktop::running).await.unwrap_or(false);
    Ok(WizardClaudeConnect { ok: r.is_ok(), running, error: r.err() })
}
