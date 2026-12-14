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
#[tauri::command(async)]
pub fn wizard_open_store(app: String) -> Result<(), String> {
    let url = store_url(&app).ok_or("Неизвестное приложение")?;
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| format!("Не удалось открыть магазин: {e}"))
}

/// macOS: «Объекты входа» в Системных настройках - там разрешают автозапуск
/// программы (13+ - «Основные», 11-12 - «Пользователи и группы»). Адрес - из
/// кода, как у магазина: интерфейс такие схемы сам не открывает.
#[tauri::command(async)]
pub fn open_login_items() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        tauri_plugin_opener::open_url(crate::autostart::login_items_url(), None::<&str>)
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
        // Тот же отказ после самовосстановления задачи - внутри «Не удалось запустить мост: ...».
        let healed = task_error_text(&format!("Не удалось запустить мост: {owner}; мост не запускается"));
        assert_eq!(healed, owner);
        let raw = task_error_text("write C:\\Users\\u\\settings.json.tmp: The device is not ready. (os error 21)");
        assert!(raw.starts_with("Мост не запустился") && !raw.contains("os error"), "{raw}");
    }

    /// Причины из Планировщика (tasks::exit_hint) точнее общего «Повторите»:
    /// Smart App Control, антивирус, политика - каждой свой совет.
    #[test]
    fn task_exit_hints_keep_their_reason() {
        let sac = task_error_text(
            "Не удалось запустить мост: новая задача запущена, но процесс моста не появился; итог задачи 0x800711C7 - Windows не пускает мост: его заблокировал Smart App Control или политика организации",
        );
        assert!(sac.starts_with("Windows не пускает мост") && sac.contains("Smart App Control"), "{sac}");
        assert!(!sac.contains("0x"), "{sac}");
        let policy = task_error_text("Не удалось запустить мост: задача запущена; мост не запускается: итог задачи 0x800704EC - запуск запрещён политикой");
        assert_eq!(policy, sac);
        let av = task_error_text("Не удалось запустить мост: задача запущена, но процесс моста не появился; итог задачи 0x800700E1 - файл заблокирован антивирусом");
        assert!(av.starts_with("Антивирус") && !av.contains("0x"), "{av}");
        // Нет прав - тоже со словом «антивирус»: мастер покажет «Безопасность Windows».
        let rights = task_error_text("Не удалось запустить мост: что-то; не хватает прав на папку");
        assert!(rights.contains("не хватает прав") && rights.contains("антивирус"), "{rights}");
    }

    #[test]
    fn claude_errors_are_human() {
        let late = claude_error_text("Мост Claude не отвечает на порту 8890");
        assert!(late.starts_with("Мост ещё запускается"), "{late}");
        // Тексты чужой настройки (claude_policy.rs и claude-proxy-policy.sh) - короче, тем же смыслом.
        let foreign = claude_error_text("Claude Desktop уже настроен на другой прокси. Clod Helper эту настройку не трогает.");
        assert!(foreign.contains("другой прокси") && foreign.contains("не трогаю"), "{foreign}");
        let pac = claude_error_text(
            "Claude Desktop уже получает прокси из сценария настройки, обычно его ставит компания. Clod Helper эту настройку не трогает.",
        );
        assert!(pac.contains("другой настройки"), "{pac}");
        let changed = claude_error_text(
            "Настройку прокси Claude Desktop поменяла другая программа или администратор. Clod Helper её не трогает.",
        );
        assert!(changed.contains("другая программа"), "{changed}");
        // Отказ в окне прав - как есть, без точки в конце (как строки рядом).
        let denied = claude_error_text("В окне Windows не дали разрешения, Claude Desktop остался как был.");
        assert_eq!(denied, "В окне Windows не дали разрешения, Claude Desktop остался как был");
        assert_eq!(claude_error_text("Пароль Mac не ввели, Claude Desktop остался как был."), "Пароль Mac не ввели, Claude Desktop остался как был");
        // Мост запущен, но не подтвердил режим - это не «ещё запускается».
        let mode = claude_error_text("Мост Claude не подтвердил режим без прямых соединений. Обновите мост и проверьте HTTP-прокси.");
        assert!(!mode.contains("запускается"), "{mode}");
        let other = claude_error_text("Не удалось обновить мост: os error 32");
        assert_eq!(other, mode);
        let copy = claude_error_text("Не получилось сохранить копию прежней настройки Claude Desktop. Ничего не изменено.");
        assert_eq!(copy, mode, "длинная причина - общей строкой");
        // «Готово» показывает причину вместо общей строки: она называет Claude
        // Desktop, «Подключить» - кнопка рядом, и всё помещается в одну строку.
        for t in [&late, &foreign, &pac, &changed, &denied, &mode] {
            assert!(t.contains("Claude Desktop") && !t.contains("«Приложениях»") && !t.contains("os error"), "{t}");
            assert!(t.chars().count() <= CLAUDE_TEXT_MAX && !t.ends_with('.'), "{t}");
        }
    }

    fn facts(conf: crate::system_pac::ProxyConf) -> BrowserFacts {
        BrowserFacts { selected: false, on: false, chosen: Vec::new(), conf: Ok(conf), switched_off: false, other_service: Ok(false) }
    }

    /// Браузер: мастер спрашивает, а чужой прокси или сценарий в системе не заменяет.
    #[test]
    fn browser_offer_and_foreign_proxy() {
        use crate::system_pac::ProxyConf;
        let clean = ProxyConf { flags: 1 | 8, ..Default::default() };
        let plan = browser_plan(&facts(clean.clone()));
        assert_eq!((plan.state, plan.mode, plan.note), ("offer", "all", None), "автоопределение Windows - не чужая настройка");
        // Наш сценарий уже стоит - спрашивать нечего.
        let ours = ProxyConf::ours(crate::system_pac::PAC_BASE);
        assert_eq!(browser_plan(&BrowserFacts { on: true, ..facts(ours) }).state, "on");
        let manual = ProxyConf { flags: 1 | 2, server: Some("127.0.0.1:2080".into()), ..Default::default() };
        let plan = browser_plan(&facts(manual));
        assert_eq!(plan.state, "blocked");
        assert!(plan.note.as_deref().is_some_and(|n| n.contains("другой прокси") && n.contains("«Сайтах»")), "{plan:?}");
        let corp = ProxyConf { flags: 1 | 4, pac_url: Some("http://corp/wpad.dat".into()), ..Default::default() };
        assert_eq!(browser_plan(&facts(corp)).note.as_deref(), Some(BROWSER_FOREIGN));
        // macOS: своя настройка у другой сети - тоже чужой прокси; не прочиталось - не трогаем.
        assert_eq!(browser_plan(&BrowserFacts { other_service: Ok(true), ..facts(clean.clone()) }).note.as_deref(), Some(BROWSER_FOREIGN));
        assert_eq!(browser_plan(&BrowserFacts { other_service: Err("x".into()), ..facts(clean.clone()) }).state, "blocked");
        assert_eq!(browser_plan(&BrowserFacts { conf: Err("x".into()), ..facts(clean.clone()) }).note.as_deref(), Some(BROWSER_LATER));
        // Отключённую программу («Вернуть как было») не включаем: мост не запущен.
        assert_eq!(browser_plan(&BrowserFacts { switched_off: true, ..facts(clean) }).note.as_deref(), Some(BROWSER_LATER));
    }

    /// «Только в выбранных»: кнопка включает этот режим и те браузеры, что
    /// были выбраны до «Вернуть как было».
    #[test]
    fn browser_selected_mode_returns_saved_browsers() {
        use crate::system_pac::ProxyConf;
        let clean = ProxyConf { flags: 1, ..Default::default() };
        let scope = [("com.google.Chrome", "off"), ("com.microsoft.Edge", "conflict"), ("com.brave.Browser", "off")];
        let saved = vec!["com.google.Chrome".to_string(), "com.microsoft.Edge".to_string()];
        // Edge с чужой политикой не трогаем, Brave не был выбран.
        let chosen = chosen_browsers(&scope, &saved);
        assert_eq!(chosen, ["com.google.Chrome"]);
        let plan = browser_plan(&BrowserFacts { selected: true, chosen, ..facts(clean.clone()) });
        assert_eq!((plan.state, plan.mode), ("offer", "selected"));
        // Включать некого - одна строка, куда идти.
        assert!(chosen_browsers(&scope, &[]).is_empty());
        let plan = browser_plan(&BrowserFacts { selected: true, ..facts(clean.clone()) });
        assert_eq!((plan.state, plan.note.as_deref()), ("blocked", Some(SCOPE_EMPTY)));
        // Политика уже стоит - режим работает.
        assert_eq!(browser_plan(&BrowserFacts { selected: true, on: true, ..facts(clean) }).state, "on");
    }

    /// Выбор на шаге мастера: «только в выбранных» включает выбранные
    /// браузеры без политики; браузеры с чужой политикой не трогает; режим
    /// работает, когда у всех выбранных политика уже стоит.
    #[test]
    fn browser_choice_from_wizard_step() {
        assert_eq!(BrowserChoice::from_args(None, None), None);
        assert_eq!(BrowserChoice::from_args(Some("x".into()), None), None);
        assert_eq!(BrowserChoice::from_args(Some("all".into()), Some(vec!["a".into()])), Some(BrowserChoice::default()));
        let pick = BrowserChoice::from_args(Some("selected".into()), Some(vec!["chrome".into(), "edge".into()])).unwrap();
        assert!(pick.selected);
        let scope = [("chrome", "off"), ("edge", "conflict"), ("brave", "off"), ("yandex", "pac")];
        // Edge с чужой политикой не в счёт, Brave не выбран.
        assert_eq!(selected_state(&scope, &[], Some(&pick)), (false, vec!["chrome".to_string()]));
        // Уже с политикой - включено, включать некого.
        let on = [("chrome", "pac"), ("edge", "conflict")];
        assert_eq!(selected_state(&on, &[], Some(&pick)), (true, Vec::new()));
        // Выбраны только браузеры, которые не включить, - включать некого.
        let only_edge = BrowserChoice { selected: true, browsers: vec!["edge".into()] };
        let (now, chosen) = selected_state(&scope, &[], Some(&only_edge));
        assert!(!now && chosen.is_empty());
        let clean = crate::system_pac::ProxyConf { flags: 1, ..Default::default() };
        let plan = browser_plan(&BrowserFacts { selected: true, on: now, chosen, ..facts(clean) });
        assert_eq!((plan.state, plan.note.as_deref()), ("blocked", Some(SCOPE_EMPTY)));
        // Без выбора - как раньше: запомненные браузеры и хоть одна политика.
        let saved = vec!["brave".to_string()];
        assert_eq!(selected_state(&scope, &saved, None), (true, vec!["brave".to_string()]));
    }

    /// Программа на шаге мастера: включается только выбранная, Claude
    /// Desktop и Telegram - своими командами, неизвестный id - ошибка.
    #[test]
    fn app_on_marks_only_the_chosen_program() {
        let mut list = crate::apps::builtin_presets();
        assert!(list.iter().all(|p| !p.enabled));
        let cursor = list.iter().position(|p| p.id == "cursor").expect("Cursor есть среди встроенных");
        list[cursor].hidden = true;
        mark_app_on(&mut list, "cursor").unwrap();
        assert!(list[cursor].enabled && !list[cursor].hidden, "выбранную программу вернули в список и включили");
        assert_eq!(list.iter().filter(|p| p.enabled).count(), 1, "остальные не тронуты");
        for id in ["claude-desktop", "telegram", "nope"] {
            assert!(mark_app_on(&mut list, id).is_err(), "{id}");
        }
    }

    /// Тексты «Готово» - одной строкой, без точки в конце (как строки рядом).
    #[test]
    fn browser_texts_fit_one_line() {
        for t in [BROWSER_LATER, BROWSER_FOREIGN, SCOPE_EMPTY, BRIDGE_NOT_READY, BROWSER_CANCELLED, BROWSER_FAILED] {
            assert!(t.chars().count() <= 80 && !t.ends_with('.'), "{t}");
        }
        assert_eq!(browser_error_text("Запрос прав администратора отменён"), BROWSER_CANCELLED);
        assert_eq!(browser_error_text("Запрос пароля отменён"), BROWSER_CANCELLED);
        assert_eq!(browser_error_text("WinINet: os error 5"), BROWSER_FAILED);
    }

    /// macOS: своя настройка у любой сетевой службы - по выводу networksetup.
    #[test]
    fn mac_service_with_own_proxy_is_foreign() {
        let off = "Enabled: No\nServer: \nPort: 0\nAuthenticated Proxy Enabled: 0\n";
        let no_pac = "URL: (null)\nEnabled: No\n";
        assert!(!mac_service_foreign(no_pac, &[off, off, off]));
        let corp_pac = "URL: http://corp.example/wpad.dat\nEnabled: Yes\n";
        assert!(mac_service_foreign(corp_pac, &[off, off, off]));
        // Сценарий записан, но выключен - не в счёт.
        assert!(!mac_service_foreign("URL: http://corp.example/wpad.dat\nEnabled: No\n", &[off, off, off]));
        let ours = format!("URL: {}?v=1\nEnabled: Yes\n", crate::system_pac::PAC_BASE);
        assert!(!mac_service_foreign(&ours, &[off, off, off]));
        let web = "Enabled: Yes\nServer: 10.0.0.1\nPort: 3128\nAuthenticated Proxy Enabled: 0\n";
        assert!(mac_service_foreign(no_pac, &[off, web, off]));
        // «Authenticated Proxy Enabled: 1» - не включённый прокси.
        let auth_only = "Enabled: No\nServer: 10.0.0.1\nPort: 3128\nAuthenticated Proxy Enabled: 1\n";
        assert!(!mac_service_foreign(no_pac, &[auth_only, off, off]));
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
    // Терминал мастер не включает вместе с Claude Desktop: он - своя строка выбора.
    enable_claude(app.clone(), false).await.map(|_| ()).map_err(|e| {
        tracing::warn!("мастер: Claude Desktop не подключился: {e}");
        claude_error_text(&e)
    })
}

/// Причина отказа подключения Claude Desktop для итога мастера. Тексты
/// политики (чужой прокси, отказ в окне прав) уже для человека и называют
/// Claude Desktop. Мост только что перезапущен и может ещё подниматься;
/// прочие ошибки (режим моста, обновление моста, реестр) - технические.
/// «Готово» показывает причину вместо общей строки «пока идёт напрямую»,
/// поэтому каждая называет Claude Desktop; где подключить - кнопка рядом.
/// Строка - одна (CLAUDE_TEXT_MAX знаков): экран «Готово» без прокрутки.
/// Длинные тексты чужой настройки - короче, тем же смыслом.
fn claude_error_text(e: &str) -> String {
    let short = if e.starts_with("Мост Claude не отвечает") {
        Some("Мост ещё запускается. Подключите Claude Desktop через минуту")
    } else if e.contains("сценария настройки") {
        Some("Claude Desktop уже берёт прокси из другой настройки, её не трогаю")
    } else if e.contains("поменяла другая программа") {
        Some("Настройку Claude Desktop поменяла другая программа, её не трогаю")
    } else if e.contains("настроен на другой прокси") {
        Some("Claude Desktop уже настроен на другой прокси, его не трогаю")
    } else {
        None
    };
    if let Some(s) = short {
        return s.into();
    }
    let own = e.trim().trim_end_matches('.');
    if own.contains("Claude Desktop") && own.chars().count() <= CLAUDE_TEXT_MAX {
        return own.into();
    }
    "Claude Desktop не подключился. Если повторится, сообщите о проблеме".into()
}

/// Длина причины на «Готово», чтобы она шла одной строкой рядом с кнопкой.
const CLAUDE_TEXT_MAX: usize = 68;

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
/// идут как есть, даже внутри «Не удалось запустить мост: ...» после
/// самовосстановления задачи. Причины из Планировщика (tasks::exit_hint:
/// Smart App Control, антивирус, нет прав) - своим советом. Коды системы -
/// только в журнал.
fn task_error_text(raw: &str) -> String {
    tracing::warn!("мастер: автозапуск и запуск моста: {raw}");
    if raw.starts_with("Антивирус") || raw.starts_with("Не найден ") {
        return raw.to_string();
    }
    for p in ["Windows не дала включить автозапуск моста", "Служба «Планировщик заданий»"] {
        if let Some(i) = raw.find(p) {
            // Хвост после «; » - подробности для журнала (итог задачи, запуск напрямую).
            return raw[i..].split("; ").next().unwrap_or(&raw[i..]).to_string();
        }
    }
    let low = raw.to_lowercase();
    let has = |marks: &[&str]| marks.iter().any(|m| low.contains(m));
    if has(&["smart app control", "политика организации", "запрещён политикой"]) {
        return concat!(
            "Windows не пускает мост: его заблокировал Smart App Control или политика организации. ",
            "Настройка - в «Безопасности Windows», раздел «Управление приложениями и браузером». ",
            "На рабочем компьютере спросите администратора."
        )
        .into();
    }
    if has(&["os error 5)", "os error 13)", "access is denied", "отказано в доступе", "нет доступа", "не хватает прав", "0x80070005"]) {
        return format!(
            "{OS_NAME} не дала запустить мост: не хватает прав. Часто так делает антивирус: проверьте его журнал, разрешите Clod Helper и нажмите «Повторить»."
        );
    }
    if has(&["антивирус", "карантин"]) {
        return "Антивирус не даёт запустить мост. Проверьте его журнал, разрешите Clod Helper и нажмите «Повторить».".into();
    }
    "Мост не запустился. Нажмите «Повторить». Не поможет - перезагрузите компьютер или сообщите о проблеме.".into()
}

/// Установка для нового мастера: мост из ресурсов, настройки и задача
/// автозапуска и старт, пресеты приложений, честная проверка соединения. Прогресс - события "wizard:step"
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

    // Терминал (переменные прокси), Claude Desktop, браузер, Telegram и
    // программы установка сама не включает: что пустить через прокси,
    // человек выбирает на следующем шаге мастера.

    // 3) Пресеты профилей приложений - чтобы раздел «Приложения» был готов.
    step("presets", "start");
    let _ = tokio::task::spawn_blocking(settings::load_with_presets).await;
    step("presets", "ok");

    // 4) Честная проверка: реальный запрос через мост, не зелёный pill.
    step("test", "start");
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let test = shim::test().await;
    step("test", if test.ok { "ok" } else { "err" });

    Ok(WizardInstallResult { test })
}

// ─── «Готово»: сайты claude.ai и chatgpt.com в браузере ─────────
//
// Мастер браузер сам не включает, а спрашивает на «Готово» кнопкой
// «Включить». Кнопка - тот же механизм, что переключатель в «Сайтах»:
// режим «только в выбранных браузерах», если он выбран там (браузеры - с
// политикой PAC моста или запомненные «Вернуть как было»), иначе «Во всех
// браузерах». Тексты - одной строкой: экран «Готово» тесный.

/// Браузер на «Готово».
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WizardBrowser {
    /// "on" - сайты уже идут через мост, "offer" - можно включить кнопкой,
    /// "blocked" - включать нельзя, почему - в note.
    pub state: &'static str,
    /// Что включает кнопка: "all" - «Во всех браузерах», "selected" - только
    /// в выбранных браузерах (их политикой: Windows спросит разрешение,
    /// macOS - пароль).
    pub mode: &'static str,
    pub note: Option<String>,
}

/// Браузер не подключить: где включить потом.
const BROWSER_LATER: &str = "Браузер не подключён. Включить можно в «Сайтах»";

/// В системе чужой прокси или сценарий - браузер мастер не трогает.
const BROWSER_FOREIGN: &str = "В системе уже есть другой прокси, браузер не трогаю. Включить можно в «Сайтах»";

/// Режим «только в выбранных», а включать некого.
const SCOPE_EMPTY: &str = "Браузеры для сайтов не выбраны. Выбрать можно в «Сайтах»";

/// Вход сайтов моста ещё не слушает: сценарий настройки браузеру некому отдать.
const BRIDGE_NOT_READY: &str = "Мост ещё запускается. Нажмите «Включить» через минуту";

/// Отказ в окне прав (режим «только в выбранных»).
const BROWSER_CANCELLED: &str = "Разрешение не дано, браузеры остались как были";

/// Включить не вышло: подробности - в журнал.
const BROWSER_FAILED: &str = "Браузер не подключился. Попробуйте ещё раз или включите в «Сайтах»";

/// Что известно о системе для ответа на «Готово» - отдельно от решения,
/// чтобы решение проверялось тестом.
struct BrowserFacts {
    /// В «Сайтах» выбран режим «только в выбранных браузерах».
    selected: bool,
    /// Выбранный режим уже работает: наш сценарий в системе или политика
    /// PAC моста хотя бы у одного браузера.
    on: bool,
    /// «Только в выбранных»: какие браузеры включит кнопка.
    chosen: Vec<String>,
    /// Системные настройки прокси (основная сеть).
    conf: Result<crate::system_pac::ProxyConf, String>,
    /// Программа отключена («Вернуть как было»).
    switched_off: bool,
    /// macOS: своя настройка прокси у какой-то сетевой службы.
    other_service: Result<bool, String>,
}

/// Что показать на «Готово». Чужой прокси или сценарий настройки в системе
/// (VPN, программа обхода блокировок, настройка компании) мастер не
/// заменяет: это решение человека, а сценарий компании после замены не
/// работал бы как запасной путь. Программа отключена - тоже нет: снимает
/// отметку только запуск моста, а без него сценарий браузеру некому отдать.
fn browser_plan(f: &BrowserFacts) -> WizardBrowser {
    let mode = if f.selected { "selected" } else { "all" };
    let answer = |state: &'static str, note: Option<&str>| WizardBrowser { state, mode, note: note.map(String::from) };
    if f.switched_off {
        return answer("blocked", Some(BROWSER_LATER));
    }
    if f.on {
        return answer("on", None);
    }
    let Ok(conf) = &f.conf else {
        return answer("blocked", Some(BROWSER_LATER));
    };
    match (&f.other_service, conf.foreign()) {
        (Ok(true), _) | (_, Some(_)) => return answer("blocked", Some(BROWSER_FOREIGN)),
        (Err(_), None) => return answer("blocked", Some(BROWSER_LATER)),
        (Ok(false), None) => {}
    }
    if f.selected && f.chosen.is_empty() {
        return answer("blocked", Some(SCOPE_EMPTY));
    }
    answer("offer", None)
}

/// «Только в выбранных»: кого включить - запомненные браузеры, у которых
/// сейчас нет ни нашей, ни чужой политики. `scope` - (домен, состояние) из
/// «Сайтов».
fn chosen_browsers(scope: &[(&str, &str)], saved: &[String]) -> Vec<String> {
    scope
        .iter()
        .filter(|(domain, state)| *state == "off" && saved.iter().any(|s| s == domain))
        .map(|(domain, _)| domain.to_string())
        .collect()
}

/// Выбор человека на шаге мастера «Что пустить через прокси»: режим и, для
/// «только в выбранных», какие браузеры (домены политики из «Сайтов»).
#[derive(Debug, Clone, Default, PartialEq)]
struct BrowserChoice {
    selected: bool,
    browsers: Vec<String>,
}

impl BrowserChoice {
    fn from_args(mode: Option<String>, browsers: Option<Vec<String>>) -> Option<Self> {
        match mode.as_deref() {
            Some("all") => Some(Self { selected: false, browsers: Vec::new() }),
            Some("selected") => Some(Self { selected: true, browsers: browsers.unwrap_or_default() }),
            _ => None,
        }
    }
}

/// Выбранный режим уже работает и кого включить. `scope` - (домен,
/// состояние) из «Сайтов». Без выбора человека - как в «Сайтах»: хоть один
/// браузер с политикой PAC, включить - запомненные. С выбором - все
/// выбранные (с политикой или без), включить - выбранные без политики.
/// Браузеры с чужой политикой или «Всегда через мост» не трогаем.
fn selected_state(scope: &[(&str, &str)], saved: &[String], choice: Option<&BrowserChoice>) -> (bool, Vec<String>) {
    let Some(choice) = choice else {
        return (scope.iter().any(|(_, st)| *st == "pac"), chosen_browsers(scope, saved));
    };
    let wanted: Vec<(&str, &str)> = scope
        .iter()
        .copied()
        .filter(|(d, st)| (*st == "pac" || *st == "off") && choice.browsers.iter().any(|b| b == d))
        .collect();
    let on = !wanted.is_empty() && wanted.iter().all(|(_, st)| *st == "pac");
    (on, wanted.iter().filter(|(_, st)| *st == "off").map(|(d, _)| d.to_string()).collect())
}

fn browser_facts(choice: Option<&BrowserChoice>) -> BrowserFacts {
    let s = settings::load();
    let conf = crate::system_pac::read();
    let selected = choice.map_or(s.sites_scope_selected, |c| c.selected);
    let (on, chosen) = if selected {
        let scope = super::scope_browsers();
        let pairs: Vec<(&str, &str)> = scope.iter().map(|b| (b.domain, b.state)).collect();
        selected_state(&pairs, &s.sites_scope_saved, choice)
    } else {
        // «Во всех браузерах», а в «Сайтах» выбран режим «только в выбранных»:
        // наш сценарий в системе от прошлого раза - ещё не этот режим.
        (!s.sites_scope_selected && conf.as_ref().is_ok_and(|c| c.is_ours()), Vec::new())
    };
    #[cfg(target_os = "macos")]
    let other_service = if on { Ok(false) } else { mac_any_service_foreign() };
    #[cfg(not(target_os = "macos"))]
    let other_service = Ok(false);
    if let Err(e) = conf.as_ref() {
        tracing::warn!("мастер: настройки прокси системы не читаются: {e}");
    }
    if let Err(e) = other_service.as_ref() {
        tracing::warn!("мастер: настройки прокси сетей macOS не читаются: {e}");
    }
    BrowserFacts { selected, on, chosen, conf, switched_off: crate::restore::is_off(), other_service }
}

/// «Готово»: идут ли сайты claude.ai и chatgpt.com в браузере через мост и
/// можно ли включить это кнопкой.
#[tauri::command]
pub async fn wizard_browser() -> WizardBrowser {
    tokio::task::spawn_blocking(|| browser_plan(&browser_facts(None))).await.unwrap_or(WizardBrowser {
        state: "blocked",
        mode: "all",
        note: Some(BROWSER_LATER.into()),
    })
}

/// Включить сайты в браузере. Ok - новое состояние (в том числе «нельзя»,
/// если система изменилась после показа), Err - не вышло, можно повторить.
/// `mode` - выбор на шаге мастера: "all" - «Во всех браузерах», "selected" -
/// только в `browsers` (домены из «Сайтов»). Без него - режим из «Сайтов».
#[tauri::command]
pub async fn wizard_browser_enable(
    mode: Option<String>,
    browsers: Option<Vec<String>>,
) -> Result<WizardBrowser, String> {
    let choice = BrowserChoice::from_args(mode, browsers);
    tokio::task::spawn_blocking(move || enable_browser(choice.as_ref()))
        .await
        .map_err(|e| {
            tracing::warn!("мастер: включение браузера оборвалось: {e}");
            BROWSER_FAILED.to_string()
        })?
}

fn enable_browser(choice: Option<&BrowserChoice>) -> Result<WizardBrowser, String> {
    let facts = browser_facts(choice);
    let plan = browser_plan(&facts);
    if plan.state != "offer" {
        return Ok(plan);
    }
    // Сценарий настройки браузерам отдаёт вход сайтов моста: без него
    // браузер спрашивал бы закрытый порт и шёл напрямую.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    while !crate::tasks::sites_listener_up() {
        if std::time::Instant::now() >= deadline {
            tracing::warn!("мастер: вход сайтов моста не открылся, браузер не подключаю");
            return Err(BRIDGE_NOT_READY.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    let saved_selected = settings::load().sites_scope_selected;
    let done = if facts.selected {
        // Браузеры, что уже идут через мост, остаются: мастер ничего не выключает.
        let mut keep: Vec<String> = super::scope_browsers()
            .iter()
            .filter(|b| b.state == "pac")
            .map(|b| b.domain.to_string())
            .collect();
        keep.extend(facts.chosen.iter().cloned());
        super::scope_apply(true, &keep).map(|_| ())
    } else if saved_selected {
        // В «Сайтах» был режим «только в выбранных» - переключаем, как там.
        super::scope_apply(false, &[]).map(|_| ())
    } else {
        crate::system_pac::enable().map(|_| ())
    };
    if let Err(e) = done {
        tracing::warn!("мастер: браузер не подключился: {e}");
        return Err(browser_error_text(&e).into());
    }
    let after = browser_plan(&browser_facts(choice));
    if after.state == "on" {
        Ok(after)
    } else {
        tracing::warn!("мастер: браузер включали, но режим не подтвердился: {after:?}");
        Err(BROWSER_FAILED.into())
    }
}

/// Ошибка включения - по-человечески: отказ в окне прав или общий совет.
fn browser_error_text(e: &str) -> &'static str {
    if e.contains("отменён") {
        BROWSER_CANCELLED
    } else {
        BROWSER_FAILED
    }
}

/// Значение строки «Ключ: значение» из вывода `networksetup -get...`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn networksetup_field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix(':').map(str::trim))
}

/// macOS: своя настройка прокси у одной сетевой службы по выводу
/// `networksetup -getautoproxyurl` и `-getwebproxy`/`-getsecurewebproxy`/
/// `-getsocksfirewallproxy`. Наш PAC - не в счёт.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_service_foreign(autoproxy: &str, manual: &[&str]) -> bool {
    let on = |t: &str| networksetup_field(t, "Enabled").is_some_and(|v| v.eq_ignore_ascii_case("yes") || v == "1");
    let pac = networksetup_field(autoproxy, "URL").filter(|u| !u.is_empty() && *u != "(null)");
    if on(autoproxy) && pac.is_some_and(|u| !u.starts_with(crate::system_pac::PAC_BASE)) {
        return true;
    }
    manual.iter().any(|t| on(t) && networksetup_field(t, "Server").is_some_and(|s| !s.is_empty()))
}

/// macOS: system_pac::read видит только основную сеть, а включение пишет во
/// все включённые (Wi-Fi, Ethernet, службы VPN). Чужой прокси или сценарий
/// у любой из них затёрся бы, а при выключении вернулась бы только настройка
/// основной сети. Поэтому мастер смотрит каждую службу.
#[cfg(target_os = "macos")]
fn mac_any_service_foreign() -> Result<bool, String> {
    let run = |args: &[&str]| -> Result<String, String> {
        let out = std::process::Command::new("/usr/sbin/networksetup")
            .args(args)
            .output()
            .map_err(|e| format!("networksetup: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        // networksetup пишет ошибки в stdout и всё равно выходит с 0.
        if !out.status.success() || text.contains("** Error") {
            return Err(format!("networksetup {}: {}", args.join(" "), text.trim()));
        }
        Ok(text)
    };
    // Первая строка - пояснение, службы со «*» выключены (в них не пишем).
    let list = run(&["-listallnetworkservices"])?;
    for svc in list.lines().skip(1).filter(|l| !l.trim().is_empty() && !l.starts_with('*')) {
        let pac = run(&["-getautoproxyurl", svc])?;
        let web = run(&["-getwebproxy", svc])?;
        let secure = run(&["-getsecurewebproxy", svc])?;
        let socks = run(&["-getsocksfirewallproxy", svc])?;
        if mac_service_foreign(&pac, &[&web, &secure, &socks]) {
            return Ok(true);
        }
    }
    Ok(false)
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

/// Шаг мастера «Что пустить через прокси»: программа включена - Clod Helper
/// следит, чтобы она шла через прокси (bypass_watch подскажет, если её
/// открыли мимо), и считает её подключённой. Перезапуск открытой программы
/// через мост - отдельно (apps_relaunch). Claude Desktop и Telegram
/// подключаются своими командами (wizard_connect_claude, telegram_setup).
fn mark_app_on(list: &mut [AppProfile], id: &str) -> Result<(), String> {
    if id == crate::claude_desktop::PROFILE_ID || id == "telegram" {
        return Err(format!("{id} подключается своей командой"));
    }
    let p = list.iter_mut().find(|p| p.id == id).ok_or_else(|| "Программа не найдена".to_string())?;
    p.enabled = true;
    p.hidden = false;
    Ok(())
}

#[tauri::command]
pub async fn wizard_app_on(id: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let mut s = settings::load_with_presets();
        mark_app_on(&mut s.app_profiles, &id)?;
        settings::set_profiles(s.app_profiles).map(|_| ())
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}
