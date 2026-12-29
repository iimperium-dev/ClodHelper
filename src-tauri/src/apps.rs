//! Профили приложений, которые проксируются через мост.
//!
//! Модель: каждый профиль знает КАК его запустить (обычный exe с флагом
//! `--proxy-server`, MSIX-приложение через `shell:AppsFolder`, или кастомный
//! exe добавленный пользователем) и КАКИЕ процессы блокировать при killswitch
//! (сам процесс + его сетевые дети - node/git/python/агентный рантайм).
//!
//! Зачем `process_names` отдельно от пути запуска: killswitch-файрвол вешаем
//! по ИМЕНИ процесса, а не по полному пути. MSIX-приложения (Codex, Claude
//! Desktop) живут в `C:\Program Files\WindowsApps\<pkg>_<ВЕРСИЯ>_...` -
//! версионированный путь меняется при каждом апдейте из Store, и правило по
//! пути отвалилось бы. Имя (`ChatGPT.exe`) переживает апдейты.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::shim::LISTEN_PORT;

/// Как запускать приложение.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum LaunchKind {
    /// Обычный exe: запускаем напрямую с флагом `--proxy-server` и env-переменными.
    ExeFlag,
    /// MSIX-пакет из Microsoft Store: активируем через `shell:AppsFolder\<app_id>`.
    /// Флаг `--proxy-server` несём через ярлык (`.lnk`), т.к. в MSIX-активацию
    /// аргументы командной строки надёжнее доходят именно из ярлыка.
    Msix,
    /// Кастомный exe, добавленный пользователем. Ведём себя как ExeFlag, но
    /// помечаем отдельно чтобы UI показывал «своё приложение».
    Custom,
}

/// Профиль приложения для проксирования.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppProfile {
    /// Стабильный идентификатор (`vscode`, `codex`, или `custom-<n>`).
    pub id: String,
    /// Имя для UI («VS Code», «ChatGPT Codex»).
    pub name: String,
    pub kind: LaunchKind,
    /// Для ExeFlag/Custom - полный путь к exe. Для Msix - None.
    #[serde(default)]
    pub exe_path: Option<String>,
    /// Для Msix - AppUserModelID (`OpenAI.Codex_2p2nqsd0c76g0!App`). Иначе None.
    #[serde(default)]
    pub app_id: Option<String>,
    /// Имена процессов для killswitch-файрвола (сам процесс + сетевые дети).
    /// Например Codex: ChatGPT.exe + node.exe + codex.exe + codex-command-runner.exe.
    #[serde(default)]
    pub process_names: Vec<String>,
    /// Включён ли профиль (проксируется). Пользователь отмечает галочкой.
    #[serde(default)]
    pub enabled: bool,
    /// Это встроенный пресет (нельзя удалить, только выключить) или кастомный.
    #[serde(default)]
    pub builtin: bool,
    /// Убран пользователем из списка (встроенные не удаляются, а прячутся;
    /// вернуть - через «Добавить»).
    #[serde(default)]
    pub hidden: bool,
    /// Свой прокси из пула (индекс) для приложений, запускаемых с
    /// --proxy-server (VS Code, свои программы). None - «Авто».
    /// Для Claude / Codex / Telegram выбор хранится в назначениях сервисов.
    #[serde(default)]
    pub proxy: Option<usize>,
    /// Весь трафик через прокси (true) или только AI-сайты (false).
    /// None - по умолчанию: свои программы целиком, встроенные - только AI.
    #[serde(default)]
    pub full_proxy: Option<bool>,
    /// «Без прокси»: программа открывается без переменных прокси (с ними
    /// не запускаются антидетект-браузеры). Через мост она не идёт, о
    /// прямых соединениях Clod Helper не предупреждает (direct_launch.rs).
    #[serde(default)]
    pub no_proxy: bool,
}

/// Runtime-статус профиля для UI - найдено ли приложение на этом ПК.
#[derive(Debug, Clone, Serialize)]
pub struct AppProfileStatus {
    pub id: String,
    pub name: String,
    pub kind: LaunchKind,
    pub enabled: bool,
    pub builtin: bool,
    pub hidden: bool,
    pub proxy: Option<usize>,
    pub full_proxy: bool,
    /// Найдено ли приложение (exe существует / MSIX-пакет установлен).
    pub installed: bool,
    /// Путь/AppID для показа в UI.
    pub location: Option<String>,
    /// Существует ли ярлык «<name> (proxy)» на рабочем столе.
    pub desktop_shortcut: bool,
    /// Режим «Без прокси».
    pub no_proxy: bool,
    /// Есть ли ярлык «<name> (без прокси)» на рабочем столе.
    pub no_proxy_shortcut: bool,
    pub process_names: Vec<String>,
    /// Своя программа из магазина Windows: как идёт через прокси.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store: Option<crate::store_apps::StoreRow>,
}

// ─── Пресеты ─────────────────────────────────────────────────────

/// Встроенные пресеты. Пути/AppID НЕ хардкодим намертво - при первом запросе
/// пробуем найти на диске; в settings храним то что нашли (или None).
#[cfg(not(target_os = "windows"))]
pub fn builtin_presets() -> Vec<AppProfile> {
    // macOS: все профили - обычные .app (exe_path = путь к бандлу), запуск
    // через `open -a … --args --proxy-server`. process_names - для единообразия
    // UI: killswitch на macOS недоступен.
    vec![
        crate::claude_desktop::preset(),
        AppProfile {
            id: "vscode".into(),
            name: "VS Code".into(),
            kind: LaunchKind::ExeFlag,
            exe_path: find_vscode_exe().map(|p| p.to_string_lossy().to_string()),
            app_id: None,
            process_names: vec!["Code".into(), "node".into(), "git".into()],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        },
        AppProfile {
            id: "codex".into(),
            name: "ChatGPT Codex".into(),
            kind: LaunchKind::ExeFlag,
            exe_path: find_codex_app().map(|p| p.to_string_lossy().to_string()),
            app_id: None,
            process_names: vec!["Codex".into(), "codex".into(), "node".into()],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        },
        AppProfile {
            id: "antigravity".into(),
            name: "Antigravity".into(),
            kind: LaunchKind::ExeFlag,
            exe_path: find_antigravity_exe().map(|p| p.to_string_lossy().to_string()),
            app_id: None,
            // Electron-оболочка + Go-помощник language_server (он и ходит к
            // модели) + node расширений. Запуск как у VS Code: умный вход,
            // через прокси идут только адреса сервиса (см. tasks::SERVICE_GROUPS).
            process_names: vec!["Antigravity".into(), "language_server".into(), "node".into()],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        },
        editor_preset(CURSOR_ID, "Cursor", find_cursor_exe(), &["Cursor", "node", "git"]),
        {
            let exe = find_windsurf_exe();
            let name = windsurf_name(exe.as_deref());
            editor_preset(WINDSURF_ID, name, exe, &["Devin", "Windsurf", "node", "git"])
        },
        // Telegram не понимает --proxy-server и HTTP-прокси: он ходит через
        // SOCKS-вход моста, настраивается в самом Telegram (telegram.rs),
        // а «Открыть» просто запускает его.
        AppProfile {
            id: TELEGRAM_ID.into(),
            name: "Telegram".into(),
            kind: LaunchKind::ExeFlag,
            exe_path: find_telegram_exe().map(|p| p.to_string_lossy().to_string()),
            app_id: None,
            process_names: vec!["Telegram".into()],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        },
    ]
}

/// Профиль Telegram.
pub const TELEGRAM_ID: &str = "telegram";
/// Бывший профиль «Терминал» (сборки до 0.7.0): убирается из настроек.
pub const OBSOLETE_IDS: &[&str] = &["terminal"];
/// Cursor. С 30.11.2026 называется Grok Build, но программа та же: файл
/// Cursor.exe (Cursor.app), папка установки и запись установщика прежние.
pub const CURSOR_ID: &str = "cursor";
/// Windsurf. С 02.06.2026 называется Devin Desktop: обновление переименовало
/// программу в Devin.exe (Devin.app), запись установщика - «Devin».
pub const WINDSURF_ID: &str = "windsurf";
/// Встроенная строка, которая ложится в настройки, только когда программа
/// найдена: все встроенные, кроме Claude Desktop. Строка Claude Desktop
/// лежит всегда (на неё опираются запуск, ярлык и проверки), но и она, как
/// любая встроенная, в список «Приложений» сама не попадает: найденные
/// программы ложатся убранными (`hidden`) и предлагаются в мастере и в
/// «Есть на компьютере». В список - только по выбору человека (`choose`).
pub fn only_when_found(p: &AppProfile) -> bool {
    p.builtin && p.id != crate::claude_desktop::PROFILE_ID
}

/// Человек выбрал встроенную программу: строка мастера, «Добавить» в
/// «Приложениях», подключение Claude Desktop или Telegram. Строка - в
/// списке. Программы, которые Clod Helper открывает через прокси, ещё и
/// включены: за ними следит bypass_watch. У Claude Desktop и Telegram своё
/// подключение (политика, окно прокси), флаг им не нужен - как и раньше.
/// Один путь для мастера и «Приложений»: `commands::apps_add_builtin`,
/// `settings::choose_app`.
pub fn choose(list: &mut [AppProfile], id: &str) -> Result<(), String> {
    let p = list
        .iter_mut()
        .find(|p| p.id == id && p.builtin)
        .ok_or_else(|| "Программа не найдена на компьютере".to_string())?;
    p.hidden = false;
    if p.id != crate::claude_desktop::PROFILE_ID && p.id != TELEGRAM_ID {
        p.enabled = true;
    }
    Ok(())
}

/// Убрать из списка: встроенная прячется и снова предлагается в «Есть на
/// компьютере», своя удаляется. Встроенная выключается: убранная программа
/// не выбрана, уведомлений о ней нет.
pub fn unchoose(list: &mut Vec<AppProfile>, id: &str) {
    if let Some(p) = list.iter_mut().find(|p| p.id == id && p.builtin) {
        p.hidden = true;
        p.enabled = false;
    } else {
        list.retain(|p| p.id != id);
    }
}

/// Добавить найденную встроенную программу в список (`choose`), если она
/// правда стоит на компьютере. Та же программа уже в списке своей строкой
/// (её когда-то добавили поиском) - вторая строка не нужна: ничего не меняем.
pub fn add_builtin(list: &mut [AppProfile], id: &str) -> Result<(), String> {
    let p = list
        .iter()
        .find(|p| p.id == id && p.builtin)
        .filter(|p| profile_installed(p).0)
        .ok_or_else(|| "Программа не найдена на компьютере".to_string())?;
    if own_copy_chosen(list, p) {
        return Ok(());
    }
    choose(list, id)
}

/// Среди выбранных своих приложений есть программа с тем же файлом, что у
/// встроенной строки.
fn own_copy_chosen(list: &[AppProfile], builtin: &AppProfile) -> bool {
    let Some(file) = profile_file(builtin) else { return false };
    list.iter()
        .any(|o| !o.builtin && !o.hidden && o.exe_path.as_deref().is_some_and(|e| same_path(e, &file)))
}

/// Есть ли ярлык «<имя> (proxy)», который делает Clod Helper: на рабочем
/// столе или в меню «Пуск» (macOS - в «Программах»).
pub fn has_proxy_shortcut(name: &str) -> bool {
    let file = format!("{name} (proxy).{SHORTCUT_EXT}");
    #[cfg(target_os = "windows")]
    let menu = start_menu_programs();
    #[cfg(not(target_os = "windows"))]
    let menu = dirs::home_dir().map(|h| h.join("Applications"));
    [desktop_dir(), menu].into_iter().flatten().any(|d| d.join(&file).exists())
}

// ─── Переход на выбор программ (1.1.0) ───────────────────────────
//
// До 1.1.0 найденные встроенные программы сами ложились в «Приложения»
// видимыми. Один раз при обновлении строки, которые человек не трогал,
// становятся невыбранными: уходят в «Есть на компьютере». Что он включал,
// настраивал или чем пользовался - остаётся как было. Сомневаемся - оставляем.

/// Следы использования встроенных программ: собираются до блокировки
/// настроек (соединения, политика Claude, защита от утечек - это команды
/// системы) и не зовут чтение настроек с пресетами.
#[derive(Debug, Default, Clone)]
pub struct UseFacts {
    /// Программы, у которых сейчас есть соединения через мост.
    pub via_bridge: Vec<String>,
    /// Программы, открытые сейчас.
    pub running: Vec<String>,
    /// Программы с ярлыком «(proxy)».
    pub shortcuts: Vec<String>,
    /// Политика прокси Claude Desktop стоит.
    pub claude_policy: bool,
    /// Сервисы, которым защита от утечек закрывает прямой выход («telegram»,
    /// «codex», «claude»): её включают только действием человека.
    pub guards: Vec<String>,
    /// Правила защиты не прочитались - не знаем: строки с защитой оставляем.
    pub guards_unknown: bool,
    /// Окно прокси в Telegram уже показывали (кнопка или автоподсказка 1.0.0).
    pub telegram_prompted: bool,
    /// Включён патч региона Antigravity.
    pub antigravity_patch: bool,
    /// Человек менял «Не отправлять телеметрию» в настройках Claude Desktop.
    pub claude_telemetry_set: bool,
    /// Группы сервисов, за которыми человек закрепил прокси.
    pub assigned_groups: Vec<String>,
    /// Строки, которые человек сам положил в свои папки «Приложений».
    pub own_folders: Vec<String>,
}

/// Умные папки «Приложений» (src/lib/appLayout.ts): в них строки ложатся сами.
const SMART_FOLDERS: &[&str] = &["ai", "browsers", "messengers", "dev", "other"];

/// id строк из своих папок человека (не умных) в сохранённой раскладке.
pub(crate) fn own_folder_apps(layout: Option<&serde_json::Value>) -> Vec<String> {
    let Some(folders) = layout.and_then(|l| l.get("folders")).and_then(|f| f.as_array()) else {
        return Vec::new();
    };
    folders
        .iter()
        .filter(|f| f.get("id").and_then(|id| id.as_str()).is_some_and(|id| !SMART_FOLDERS.contains(&id)))
        .filter_map(|f| f.get("apps").and_then(|a| a.as_array()))
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_string))
        .collect()
}

impl UseFacts {
    /// Собрать по сохранённым строкам (без поиска программ).
    pub fn collect(s: &crate::settings::Settings) -> Self {
        let rows: Vec<AppProfile> =
            s.app_profiles.iter().filter(|p| p.builtin && !p.hidden).cloned().collect();
        let live = crate::traffic::snapshot(&rows);
        let ids = |f: &dyn Fn(&crate::traffic::AppTraffic) -> bool| {
            live.iter().filter(|t| f(t)).map(|t| t.id.clone()).collect::<Vec<_>>()
        };
        let guards = crate::leak_guard::guarded_services();
        UseFacts {
            via_bridge: ids(&|t| t.via_bridge > 0),
            running: ids(&|t| t.running),
            shortcuts: rows.iter().filter(|p| has_proxy_shortcut(&p.name)).map(|p| p.id.clone()).collect(),
            // Политику не прочитать - не знаем: оставляем строку.
            claude_policy: rows.iter().any(|p| p.id == crate::claude_desktop::PROFILE_ID)
                && crate::claude_policy::status().map_or(true, |st| st.configured),
            guards_unknown: guards.is_err(),
            guards: guards.unwrap_or_default(),
            telegram_prompted: s.telegram_prompted,
            antigravity_patch: crate::settings::antigravity_patch_on(s),
            claude_telemetry_set: s.block_claude_telemetry.is_some(),
            assigned_groups: s.proxy_assignments.keys().cloned().collect(),
            own_folders: own_folder_apps(s.apps_layout.as_ref()),
        }
    }

    /// Явные следы того, что человек пользовался строкой.
    fn traced(&self, p: &AppProfile) -> bool {
        let has = |list: &[String]| list.iter().any(|x| x == &p.id);
        let guard = |svc: &str| self.guards_unknown || self.guards.iter().any(|g| g == svc);
        let group = match p.id.as_str() {
            crate::claude_desktop::PROFILE_ID => Some("anthropic"),
            "codex" => Some("openai"),
            TELEGRAM_ID => Some("telegram"),
            "antigravity" => Some("antigravity"),
            _ => None,
        };
        p.enabled
            || p.proxy.is_some()
            || p.full_proxy.is_some()
            || has(&self.via_bridge)
            || has(&self.shortcuts)
            || has(&self.own_folders)
            || group.is_some_and(|g| self.assigned_groups.iter().any(|x| x == g))
            || match p.id.as_str() {
                crate::claude_desktop::PROFILE_ID => {
                    self.claude_policy || guard("claude") || self.claude_telemetry_set
                }
                // Защиту Codex (WebRTC) ставит только Windows - и только по действию.
                "codex" => guard("codex"),
                TELEGRAM_ID => guard("telegram"),
                "antigravity" => self.antigravity_patch,
                _ => false,
            }
    }

    /// Telegram: окно прокси уже показывали, а других следов нет и сам он
    /// закрыт. Окно в 1.0.0 чаще всего открывала автоподсказка, а не
    /// человек: решаем при первом запуске Telegram (`telegram_verdict`), до
    /// тех пор строка остаётся.
    pub fn telegram_later(&self, p: &AppProfile) -> bool {
        p.id == TELEGRAM_ID
            && self.telegram_prompted
            && !self.traced(p)
            && !self.running.iter().any(|x| x == TELEGRAM_ID)
    }

    /// Человек пользовался этой встроенной строкой (или мы не уверены).
    pub fn used(&self, p: &AppProfile) -> bool {
        self.traced(p) || self.telegram_later(p)
    }
}

/// Отложенное решение по Telegram (переход 1.1.0, `telegram_later`):
/// Some(true) - убрать в «Есть на компьютере», Some(false) - оставить в
/// списке, None - ждать (Telegram закрыт или ещё не вышел в сеть).
pub fn telegram_verdict(row: &AppProfile, t: Option<&crate::traffic::AppTraffic>, guarded: bool) -> Option<bool> {
    // Убрал сам, настроил или подключил («Не пускать мимо прокси») - решено.
    if row.hidden || row.proxy.is_some() || row.full_proxy.is_some() || guarded {
        return Some(false);
    }
    let t = t.filter(|t| t.running)?;
    if t.via_bridge > 0 {
        return Some(false);
    }
    // Открыт и ходит мимо моста - напрямую или через свой прокси: не наш.
    (t.direct > 0 || t.other_proxy.is_some()).then_some(true)
}

/// Монитор, раз в минуту при живом мосте: отложенный Telegram решается,
/// когда он открыт (`telegram_verdict`).
pub fn settle_telegram_choice() {
    let s = crate::settings::load();
    if !s.apps_choice_tg_pending {
        return;
    }
    let row = s.app_profiles.iter().find(|p| p.id == TELEGRAM_ID && p.builtin).cloned();
    let verdict = match &row {
        None => Some(false),
        Some(row) => {
            let t = crate::traffic::snapshot(std::slice::from_ref(row)).into_iter().find(|t| t.id == TELEGRAM_ID);
            // Защиту проверяем, только когда она решает (Telegram открыт мимо моста).
            let open_direct = t.as_ref().is_some_and(|t| t.running && t.via_bridge == 0);
            let guarded = open_direct
                && crate::leak_guard::guarded_services().map_or(true, |g| g.iter().any(|x| x == "telegram"));
            telegram_verdict(row, t.as_ref(), guarded)
        }
    };
    let Some(hide) = verdict else { return };
    let _ = crate::settings::with_settings_strict(|s| {
        s.apps_choice_tg_pending = false;
        if hide {
            if let Some(p) = s.app_profiles.iter_mut().find(|p| p.id == TELEGRAM_ID && p.builtin && !p.hidden) {
                p.hidden = true;
                p.enabled = false;
            }
        }
        Ok(())
    });
}

/// Один раз при обновлении: встроенные строки, которые сами легли в список и
/// которыми человек не пользовался, - невыбранные (`hidden`). Свои
/// приложения и уже убранные не трогаем. true - что-то поменялось.
pub fn hide_unchosen(list: &mut [AppProfile], used: &dyn Fn(&AppProfile) -> bool) -> bool {
    let mut changed = false;
    for p in list.iter_mut().filter(|p| p.builtin && !p.hidden) {
        if !used(p) {
            p.hidden = true;
            changed = true;
        }
    }
    changed
}

/// Редактор на основе VS Code (Cursor, Windsurf): запуск как у VS Code -
/// с флагом прокси на общий умный вход. Через прокси идут адреса сервиса
/// (группа «Остальные AI»). У Cursor обновления и расширения - напрямую. У
/// Windsurf нет: его обновления (update.windsurf.com) и скачивания
/// (windsurf-stable.codeiumdata.com) на тех же доменах, что и сервер, и идут
/// через прокси (вопрос владельцу).
///
/// Cursor: не проверено вживую. С 3.9 запросы чата и агента идут по HTTP/2
/// из отдельного процесса, и по форуму Cursor (темы о always-local-singleton
/// и «Agent ignores http.proxy and HTTPS_PROXY when HTTP/2 is enabled») они
/// не слушают ни http.proxy, ни HTTPS_PROXY. Флаг --proxy-server их, скорее
/// всего, тоже не ведёт. Тогда «Открыть» ведёт через мост сам редактор, а
/// агент к api2.cursor.sh идёт напрямую: это видно по счётчику «мимо моста».
/// Обход в Cursor - «cursor.general.disableHttp2»; правка его settings.json
/// и подсказка в строке - на решение владельца.
fn editor_preset(id: &str, name: &str, exe: Option<PathBuf>, process_names: &[&str]) -> AppProfile {
    AppProfile {
        id: id.into(),
        name: name.into(),
        kind: LaunchKind::ExeFlag,
        exe_path: exe.map(|p| p.to_string_lossy().to_string()),
        app_id: None,
        process_names: process_names.iter().map(|n| n.to_string()).collect(),
        enabled: false,
        builtin: true,
        hidden: false,
        proxy: None,
        full_proxy: None,
        no_proxy: false,
    }
}

/// Имя строки Windsurf - как программа называется у человека: прежняя
/// установка - «Windsurf», новая или обновлённая - «Devin Desktop».
fn windsurf_name(exe: Option<&Path>) -> &'static str {
    // Разбор без учёта ОС: «C:\…\Windsurf.exe», «/Applications/Windsurf.app».
    let path = exe.map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let leaf = path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    if leaf == "windsurf.exe" || leaf == "windsurf.app" || leaf == "windsurf" {
        "Windsurf"
    } else {
        "Devin Desktop"
    }
}

/// Программа на macOS (бандл в «Программах») или на Linux (по ярлыку
/// .desktop из пакета или snap, иначе по известным путям).
#[cfg(not(target_os = "windows"))]
fn find_native(mac: &[&str], linux_desktop_ids: &[&str], linux_paths: &[&str]) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let _ = (linux_desktop_ids, linux_paths);
        crate::macos::find_app(mac)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = mac;
        crate::linux::find_program(linux_desktop_ids, linux_paths)
    }
}

/// Cursor на macOS - обычный бандл; на Linux - пакет .deb (/usr/share/cursor).
#[cfg(not(target_os = "windows"))]
pub fn find_cursor_exe() -> Option<PathBuf> {
    find_native(&["Cursor.app"], &["cursor.desktop"], &["/usr/share/cursor/cursor", "/opt/Cursor/cursor"])
}

/// Telegram на macOS - бандл; на Linux - пакет telegram-desktop (apt, snap)
/// или своя распаковка с сайта (ярлык org.telegram.desktop._….desktop).
#[cfg(not(target_os = "windows"))]
pub fn find_telegram_exe() -> Option<PathBuf> {
    let found = find_native(
        &["Telegram.app", "Telegram Desktop.app"],
        &["org.telegram.desktop.desktop", "telegram-desktop_telegram-desktop.desktop", "telegramdesktop.desktop"],
        &["/usr/bin/telegram-desktop", "/snap/bin/telegram-desktop"],
    );
    #[cfg(target_os = "linux")]
    let found = found.or_else(|| {
        crate::linux::desktop_entries()
            .into_iter()
            .filter_map(|e| crate::linux::exec_program(&e.exec))
            .map(PathBuf::from)
            .find(|p| p.file_name().is_some_and(|n| n == "Telegram" || n == "telegram-desktop") && p.is_file())
    });
    found
}

/// Windsurf на macOS: после переименования - Devin.app.
#[cfg(not(target_os = "windows"))]
pub fn find_windsurf_exe() -> Option<PathBuf> {
    find_native(
        &["Devin.app", "Windsurf.app"],
        &["devin.desktop", "windsurf.desktop"],
        &["/usr/share/devin/devin", "/usr/share/windsurf/windsurf"],
    )
}

/// Cursor на Windows: установка для пользователя
/// (%LOCALAPPDATA%\Programs\cursor) или для всех (Program Files\cursor);
/// иначе - по записи установщика («Cursor (User)», «Cursor»).
#[cfg(target_os = "windows")]
pub fn find_cursor_exe() -> Option<PathBuf> {
    cached_detect(CURSOR_ID, || {
        find_in_program_dirs(&["cursor\\Cursor.exe"])
            .or_else(|| installer_entry_exe(&["Cursor"], &["cursor.exe"]))
    })
}

/// Windsurf на Windows: Devin.exe новых установок и обновлённых, Windsurf.exe
/// прежних; запись установщика - «Devin» или «Windsurf».
#[cfg(target_os = "windows")]
pub fn find_windsurf_exe() -> Option<PathBuf> {
    cached_detect(WINDSURF_ID, || {
        find_in_program_dirs(&["Devin\\Devin.exe", "Windsurf\\Devin.exe", "Windsurf\\Windsurf.exe"])
            .or_else(|| installer_entry_exe(&["Devin", "Windsurf"], &["devin.exe", "windsurf.exe"]))
    })
}

/// Первый существующий файл из `rel` в папках установки программ: для
/// пользователя, затем для всех.
#[cfg(target_os = "windows")]
fn find_in_program_dirs(rel: &[&str]) -> Option<PathBuf> {
    let bases: Vec<PathBuf> = [
        std::env::var("LOCALAPPDATA").ok().map(|l| PathBuf::from(l).join("Programs")),
        std::env::var("PROGRAMFILES").ok().map(PathBuf::from),
        std::env::var("ProgramFiles(x86)").ok().map(PathBuf::from),
    ]
    .into_iter()
    .flatten()
    .collect();
    bases.iter().flat_map(|b| rel.iter().map(move |r| b.join(r))).find(|p| p.is_file())
}

/// Exe из записи установщика в «Приложениях и возможностях»: имя записи
/// начинается с одного из `names`, а значок указывает на один из `exes`.
/// Так находится установка в свою папку.
#[cfg(target_os = "windows")]
fn installer_entry_exe(names: &[&str], exes: &[&str]) -> Option<PathBuf> {
    crate::win::uninstall_entries()
        .into_iter()
        .filter(|(name, _)| names.iter().any(|n| name.starts_with(n)))
        .filter_map(|(_, icon)| icon_exe(&icon).map(PathBuf::from))
        .find(|p| {
            let file = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
            exes.contains(&file.as_str()) && !is_devin_cli(p) && p.is_file()
        })
}

/// Devin CLI: отдельная программа для терминала, а файл называется как у
/// Devin Desktop - %LOCALAPPDATA%\devin\bin\devin.exe (документация Devin
/// Desktop, FAQ). Ни строкой Windsurf, ни её соединениями он не считается.
/// Разбор без учёта ОС.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn is_devin_cli(path: &Path) -> bool {
    let p = path.to_string_lossy().to_lowercase().replace('\\', "/");
    p.ends_with("/devin/bin/devin.exe") || p.ends_with("/devin/bin/devin")
}

/// Детект с кэшем на 30 с: встроенные пресеты ищутся при каждом чтении
/// настроек, а перебор записей установщиков - не бесплатный.
#[cfg(target_os = "windows")]
fn cached_detect(id: &'static str, detect: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<HashMap<&'static str, (Instant, Option<PathBuf>)>>> = Mutex::new(None);
    if let Some((t, found)) = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(id).cloned())) {
        if t.elapsed() < Duration::from_secs(30) {
            return found;
        }
    }
    let found = detect();
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(id, (Instant::now(), found.clone()));
    }
    found
}

/// На Mac Codex поставляется внутри десктопного ChatGPT.app.
#[cfg(not(target_os = "windows"))]
fn find_codex_app() -> Option<PathBuf> {
    find_native(&["Codex.app", "ChatGPT.app"], &["codex.desktop", "chatgpt.desktop"], &[])
}

/// Antigravity на macOS - обычный бандл в /Applications.
#[cfg(not(target_os = "windows"))]
pub fn find_antigravity_exe() -> Option<PathBuf> {
    find_native(&["Antigravity.app"], &["antigravity.desktop"], &["/usr/share/antigravity/antigravity"])
}

/// Antigravity на Windows - установка Electron для пользователя (обычно в
/// %LOCALAPPDATA%\Programs\Antigravity) либо общесистемно в Program Files.
#[cfg(target_os = "windows")]
pub fn find_antigravity_exe() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&local).join("Programs/Antigravity/Antigravity.exe"));
    }
    if let Ok(pf) = std::env::var("PROGRAMFILES") {
        candidates.push(PathBuf::from(&pf).join("Antigravity/Antigravity.exe"));
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(&pf86).join("Antigravity/Antigravity.exe"));
    }
    candidates.into_iter().find(|p| p.exists())
}

#[cfg(target_os = "windows")]
pub fn builtin_presets() -> Vec<AppProfile> {
    vec![
        crate::claude_desktop::preset(),
        AppProfile {
            id: "vscode".into(),
            name: "VS Code".into(),
            kind: LaunchKind::ExeFlag,
            exe_path: find_vscode_exe().map(|p| p.to_string_lossy().to_string()),
            app_id: None,
            // Code.exe + сетевые дети, которые запускает Claude Code внутри
            // терминала VS Code. git/python могут ходить в сеть напрямую.
            process_names: vec![
                "Code.exe".into(),
                "node.exe".into(),
                "git.exe".into(),
                "python.exe".into(),
            ],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        },
        AppProfile {
            id: "codex".into(),
            name: "ChatGPT Codex".into(),
            kind: LaunchKind::Msix,
            exe_path: None,
            app_id: find_codex_app_id(),
            // Codex - Electron в MSIX: main-процесс ChatGPT.exe + встроенный
            // агентный рантайм (node.exe, codex.exe, codex-command-runner.exe).
            // Блокируем ВСЕ - иначе агент утечёт мимо моста своим node.
            process_names: vec![
                "ChatGPT.exe".into(),
                "Codex.exe".into(),
                "codex.exe".into(),
                "codex-command-runner.exe".into(),
                "codex-code-mode-host.exe".into(),
                "node.exe".into(),
            ],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        },
        AppProfile {
            id: "antigravity".into(),
            name: "Antigravity".into(),
            kind: LaunchKind::ExeFlag,
            exe_path: find_antigravity_exe().map(|p| p.to_string_lossy().to_string()),
            app_id: None,
            // Electron-оболочка Antigravity.exe + Go-помощник language_server.exe
            // (он и ходит к модели) + node расширений. Запуск как у VS Code:
            // умный вход, через прокси идут только адреса сервиса.
            process_names: vec![
                "Antigravity.exe".into(),
                "language_server.exe".into(),
                "node.exe".into(),
            ],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        },
        // Как у VS Code: сам редактор + сетевые дети агента в его терминале.
        editor_preset(
            CURSOR_ID,
            "Cursor",
            find_cursor_exe(),
            &["Cursor.exe", "node.exe", "git.exe", "python.exe"],
        ),
        {
            let exe = find_windsurf_exe();
            let name = windsurf_name(exe.as_deref());
            editor_preset(
                WINDSURF_ID,
                name,
                exe,
                &["Devin.exe", "Windsurf.exe", "node.exe", "git.exe", "python.exe"],
            )
        },
        // Telegram Desktop: ходит через SOCKS-вход моста (настройка - в его
        // окне прокси по ссылке tg://socks), «Открыть» - без параметров.
        AppProfile {
            id: TELEGRAM_ID.into(),
            name: "Telegram".into(),
            kind: LaunchKind::ExeFlag,
            exe_path: find_telegram_exe().map(|p| p.to_string_lossy().to_string()),
            app_id: None,
            process_names: vec!["Telegram.exe".into()],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        },
    ]
}

/// Пакет Telegram Desktop из Microsoft Store (PackageFamilyName
/// TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm).
#[cfg(target_os = "windows")]
const TELEGRAM_STORE_PACKAGE: &str = "TelegramMessengerLLP.TelegramDesktop";

/// Telegram.exe в папке пакета Store: путь из его манифеста, иначе в корне.
#[cfg(target_os = "windows")]
fn telegram_in_store_package(root: &Path, manifest: Option<&str>) -> PathBuf {
    let rel = manifest
        .and_then(|xml| crate::win::manifest_app_in(xml, "Telegram.exe"))
        .map(|(exe, _)| exe)
        .unwrap_or_else(|| "Telegram.exe".into());
    root.join(rel)
}

/// Telegram из Microsoft Store - по реестру пакетов пользователя. Записей
/// установщика и обработчика tg:// в HKCU у него нет, а сохранённый путь
/// ведёт в папку версии и пропадает после обновления из Store: без этого
/// он находился бы, только пока запущен.
#[cfg(target_os = "windows")]
fn telegram_store_exe() -> Option<PathBuf> {
    crate::win::store_packages(TELEGRAM_STORE_PACKAGE).into_iter().find_map(|p| {
        let xml = std::fs::read_to_string(p.root.join("AppxManifest.xml")).ok();
        Some(telegram_in_store_package(&p.root, xml.as_deref())).filter(|exe| exe.is_file())
    })
}

/// Telegram Desktop на Windows. Сначала дешёвое: запись установщика (своя
/// папка вроде D:\Telegram Desktop), обычные папки, обработчик ссылок tg://,
/// пакет Microsoft Store; затем «Приложения и возможности» и запущенный
/// Telegram.exe (переносная копия). Обработчик tg:// перезаписывает каждый
/// запущенный Telegram, и при втором аккаунте (копия exe под другим именем)
/// он указывает на копию - поэтому от него берём только Telegram.exe. Кэш
/// 30 с: детект идёт при каждом чтении настроек.
#[cfg(target_os = "windows")]
pub fn find_telegram_exe() -> Option<PathBuf> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Option<PathBuf>)>> = Mutex::new(None);
    if let Some((t, found)) = CACHE.lock().ok().and_then(|c| c.clone()) {
        if t.elapsed() < Duration::from_secs(30) {
            return found;
        }
    }
    let found = telegram_installer_entry()
        .or_else(|| {
            [dirs::config_dir(), dirs::data_local_dir().map(|d| d.join("Programs"))]
                .into_iter()
                .flatten()
                .map(|d| d.join("Telegram Desktop").join("Telegram.exe"))
                .find(|p| p.is_file())
        })
        .or_else(|| telegram_link_handler().filter(|p| is_telegram_exe_name(p)))
        .or_else(telegram_store_exe)
        .or_else(|| {
            crate::win::uninstall_entries()
                .into_iter()
                .filter(|(name, _)| name.starts_with("Telegram Desktop"))
                .filter_map(|(_, icon)| icon_exe(&icon).map(PathBuf::from))
                .find(|p| is_telegram_exe_name(p) && p.is_file())
        })
        .or_else(|| running_exes(|name, _| name.eq_ignore_ascii_case("Telegram.exe")).into_iter().next());
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), found.clone()));
    }
    found
}

/// Telegram.exe по записи его установщика (Inno Setup, AppId Telegram
/// Desktop) - прямое чтение одного ключа реестра.
#[cfg(target_os = "windows")]
fn telegram_installer_entry() -> Option<PathBuf> {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{53F49750-6209-4FBF-9CA8-7A333C87D1ED}_is1";
    const KEY_32: &str =
        r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\{53F49750-6209-4FBF-9CA8-7A333C87D1ED}_is1";
    use crate::win::{hkcu, hklm, string};
    [(hkcu(), KEY), (hklm(), KEY), (hklm(), KEY_32)].iter().find_map(|(root, key)| {
        string(root, key, "InstallLocation")
            .map(|dir| PathBuf::from(dir).join("Telegram.exe"))
            .or_else(|| string(root, key, "DisplayIcon").and_then(|i| icon_exe(&i)).map(PathBuf::from))
            .filter(|p| p.is_file())
    })
}

/// Exe обработчика ссылок tg:// (HKCU) - чтение реестра, микросекунды.
/// Им может быть и копия Telegram под другим именем.
#[cfg(target_os = "windows")]
fn telegram_link_handler() -> Option<PathBuf> {
    let command = crate::win::string(&crate::win::hkcu(), r"Software\Classes\tg\shell\open\command", "")?;
    link_handler_exe(&command).filter(|p| p.is_file())
}

/// Запущенный процесс из общего снимка (см. running_processes).
#[derive(Debug, Clone)]
// На Mac пока нужны только имена (VPN, Telegram).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) struct RunningProc {
    pub pid: u32,
    /// Имя образа как есть («Telegram.exe», на Mac - «Telegram»).
    pub name: String,
    /// Путь к exe; None - система не дала (чужой или защищённый процесс).
    pub exe: Option<PathBuf>,
    /// Родительский процесс (окна движка Edge - дети своей программы).
    pub parent: Option<u32>,
}

/// Сколько живёт общий снимок процессов. Статусы (VPN, трафик программ,
/// Telegram) спрашивают его из разных окон и потоков почти одновременно -
/// одного перебора на всех хватает.
const PROC_SNAPSHOT_TTL: std::time::Duration = std::time::Duration::from_secs(2);

/// Общий снимок запущенных процессов для фоновых статусов. Раньше каждый
/// статус собирал с нуля свою таблицу: новый System, перебор всех процессов
/// и путь к exe каждого. Здесь таблица одна и живёт всё время: путь к exe
/// читается один раз на PID, а сам перебор - не чаще раза в PROC_SNAPSHOT_TTL.
/// Для действий, где важен «прямо сейчас» (ждать закрытия программы, закрыть
/// её), - свой свежий перебор (pids_where).
pub(crate) fn running_processes() -> std::sync::Arc<Vec<RunningProc>> {
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Instant;
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    struct Table {
        sys: System,
        at: Option<Instant>,
        snap: Arc<Vec<RunningProc>>,
    }
    static TABLE: OnceLock<Mutex<Table>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        Mutex::new(Table { sys: System::new(), at: None, snap: Arc::new(Vec::new()) })
    });
    let mut t = table.lock().unwrap_or_else(|e| e.into_inner());
    if t.at.is_some_and(|at| at.elapsed() < PROC_SNAPSHOT_TTL) {
        return t.snap.clone();
    }
    t.sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_exe(UpdateKind::OnlyIfNotSet),
    );
    let snap: Arc<Vec<RunningProc>> = Arc::new(
        t.sys
            .processes()
            .iter()
            .map(|(pid, p)| RunningProc {
                pid: pid.as_u32(),
                name: p.name().to_string_lossy().into_owned(),
                exe: p.exe().map(Path::to_path_buf),
                parent: p.parent().map(|x| x.as_u32()),
            })
            .collect(),
    );
    t.snap = snap.clone();
    t.at = Some(Instant::now());
    snap
}

/// Пути exe запущенных процессов, подходящих под условие (имя образа, путь).
#[cfg(target_os = "windows")]
fn running_exes(matches: impl Fn(&str, &Path) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for proc in running_processes().iter() {
        let Some(exe) = proc.exe.as_deref() else { continue };
        if !out.iter().any(|p| p == exe) && matches(&proc.name, exe) {
            out.push(exe.to_path_buf());
        }
    }
    out
}

/// Другие запущенные Telegram Desktop, кроме `main`: копии под своим именем
/// (второй аккаунт - «Vtoroy-Acc.exe» в отдельной папке) и другие установки.
/// Узнаём по описанию файла, а не по имени; читаем его только у тех, рядом с
/// кем лежит папка данных Telegram «tdata» (у копии она своя), - чтение
/// версий всех процессов заняло бы секунду.
#[cfg(target_os = "windows")]
pub fn other_running_telegrams(main: &str) -> Vec<PathBuf> {
    running_exes(|name, exe| {
        if same_path(&exe.to_string_lossy(), main) {
            return false;
        }
        name.eq_ignore_ascii_case("Telegram.exe")
            || (exe.parent().is_some_and(|d| d.join("tdata").is_dir())
                && crate::win::file_description(exe).as_deref() == Some("Telegram Desktop"))
    })
}

/// Exe из команды обработчика ссылок: «"D:\…\Telegram.exe" -- "%1"».
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn link_handler_exe(command: &str) -> Option<PathBuf> {
    let c = command.trim();
    let exe = match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => c.split_whitespace().next()?,
    };
    exe.to_lowercase().ends_with(".exe").then(|| PathBuf::from(exe))
}

/// Сам Telegram.exe, а не копия или чужая программа со ссылками tg://.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_telegram_exe_name(p: &Path) -> bool {
    let path = p.to_string_lossy();
    path.rsplit(['\\', '/']).next().is_some_and(|n| n.eq_ignore_ascii_case("Telegram.exe"))
}

// ─── Детект приложений ───────────────────────────────────────────

#[cfg(not(target_os = "windows"))]
pub fn find_vscode_exe() -> Option<PathBuf> {
    // Linux: пакет Microsoft (/usr/share/code) или snap (code_code.desktop).
    find_native(&["Visual Studio Code.app"], &["code.desktop", "code_code.desktop"], &["/usr/share/code/code"])
}

#[cfg(target_os = "windows")]
pub fn find_vscode_exe() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(&local).join("Programs/Microsoft VS Code/Code.exe"),
        );
    }
    if let Ok(pf) = std::env::var("PROGRAMFILES") {
        candidates.push(PathBuf::from(&pf).join("Microsoft VS Code/Code.exe"));
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(&pf86).join("Microsoft VS Code/Code.exe"));
    }
    candidates.into_iter().find(|p| p.exists())
}

/// AppUserModelID установленного Codex в форме `<PackageFamilyName>!App` -
/// этим запускается MSIX. Пакет - из реестра пакетов пользователя (не
/// Get-AppxPackage: тот стоит секунды, а статусы опрашиваются постоянно).
#[cfg(not(target_os = "windows"))]
pub fn find_codex_app_id() -> Option<String> {
    None
}

#[cfg(target_os = "windows")]
pub fn find_codex_app_id() -> Option<String> {
    // PackageFamilyName Codex стабилен между версиями (меняется только версия
    // в PackageFullName).
    crate::win::store_packages("OpenAI.Codex")
        .first()
        .map(|p| format!("{}!App", p.family()))
}

/// Проверить, установлен ли профиль на этом ПК прямо сейчас.
fn profile_installed(p: &AppProfile) -> (bool, Option<String>) {
    if p.id == crate::claude_desktop::PROFILE_ID {
        return match crate::claude_desktop::detect() {
            Some(i) => (true, i.app_id.or(Some(i.exe_path))),
            None => (false, None),
        };
    }
    match p.kind {
        LaunchKind::ExeFlag | LaunchKind::Custom => {
            // Пресет мог быть сохранён без пути (не найден при установке) -
            // перепроверяем детектом на случай если приложение поставили позже.
            let path = p
                .exe_path
                .clone()
                .filter(|s| PathBuf::from(s).exists())
                .or_else(|| match p.id.as_str() {
                    "vscode" => find_vscode_exe().map(|x| x.to_string_lossy().to_string()),
                    "antigravity" => find_antigravity_exe().map(|x| x.to_string_lossy().to_string()),
                    // Сохранённый Windsurf.exe пропадает после переименования в Devin.exe.
                    CURSOR_ID => find_cursor_exe().map(|x| x.to_string_lossy().to_string()),
                    WINDSURF_ID => find_windsurf_exe().map(|x| x.to_string_lossy().to_string()),
                    // Telegram переставили в другую папку: строка не пропадает.
                    TELEGRAM_ID => find_telegram_exe().map(|x| x.to_string_lossy().to_string()),
                    #[cfg(not(target_os = "windows"))]
                    "codex" => find_codex_app().map(|x| x.to_string_lossy().to_string()),
                    _ => None,
                });
            (path.is_some(), path)
        }
        LaunchKind::Msix => {
            // Codex: сохранённый AppID остаётся и после удаления программы,
            // поэтому стоит ли пакет - каждый раз по реестру пакетов.
            // Своя программа из магазина: AppID в строке остаётся и после
            // удаления пакета - стоит ли он, тоже по реестру пакетов.
            let id = if p.id == "codex" {
                find_codex_app_id()
            } else if !p.builtin {
                p.app_id.clone().filter(|a| store_installed(a))
            } else {
                p.app_id.clone()
            };
            (id.is_some(), id)
        }
    }
}

/// Файл программы профиля на этом ПК (exe или .app): сохранённый путь или
/// найденный детектом. None - не найдена или известна только как AppID.
pub fn profile_file(p: &AppProfile) -> Option<String> {
    let exists = |s: &String| Path::new(s).exists();
    p.exe_path.clone().filter(exists).or_else(|| {
        let (installed, location) = profile_installed(p);
        location.filter(|l| installed && exists(l))
    })
}

/// Приложение из Microsoft Store, известное только по AppID (файла в
/// закрытой WindowsApps не видно): AppID, если оно установлено.
pub fn profile_store_id(p: &AppProfile) -> Option<String> {
    if p.kind != LaunchKind::Msix {
        return None;
    }
    let (installed, id) = profile_installed(p);
    id.filter(|i| installed && i.contains('!'))
}

/// Один ли это файл: на Windows регистр и «/» против «\» не важны.
pub fn same_path(a: &str, b: &str) -> bool {
    if cfg!(target_os = "windows") {
        a.replace('/', "\\").to_lowercase() == b.replace('/', "\\").to_lowercase()
    } else {
        a == b
    }
}

// ─── Ярлык на рабочем столе ──────────────────────────────────────

/// Рабочий стол через известную папку Windows (dirs → SHGetKnownFolderPath):
/// при OneDrive Known Folder Move реальный Desktop лежит в OneDrive, и сырой
/// `USERPROFILE\Desktop` его не видит - ярлык «не находился», а запуск падал
/// в fallback без прокси.
pub fn desktop_dir() -> Option<PathBuf> {
    dirs::desktop_dir().or_else(|| {
        std::env::var("USERPROFILE")
            .ok()
            .map(|p| PathBuf::from(p).join("Desktop"))
    })
}

/// Расширение ярлыка: `.lnk` на Windows, `.app`-обёртка на macOS.
#[cfg(target_os = "windows")]
pub const SHORTCUT_EXT: &str = "lnk";
#[cfg(target_os = "macos")]
pub const SHORTCUT_EXT: &str = "app";
#[cfg(target_os = "linux")]
pub const SHORTCUT_EXT: &str = "desktop";

pub(crate) fn desktop_shortcut_path(name: &str) -> Option<PathBuf> {
    Some(desktop_dir()?.join(format!("{name} (proxy).{SHORTCUT_EXT}")))
}

/// Знает ли интерфейс о строке: свои приложения - всегда, встроенные (и
/// Claude Desktop) - пока программа стоит на компьютере. Строк «Не
/// установлен» нет. Выбрана ли программа или только найдена («Есть на
/// компьютере»), интерфейс решает по `hidden`.
fn shown(p: &AppProfile, installed: bool) -> bool {
    installed || !p.builtin
}

/// Профили, которые видит интерфейс («Приложения», мастер, трей, «Кто
/// использует прокси», проверка приватности): встроенных, чьей программы нет
/// на компьютере, нет. Из настроек они не удаляются: у людей с прежних
/// версий такая строка уже сохранена со своим выбором (включение, прокси).
/// Поставят программу снова - строка вернётся такой, какой была.
pub fn shown_profiles(profiles: Vec<AppProfile>) -> Vec<AppProfile> {
    profiles
        .into_iter()
        .filter(|p| !p.builtin || profile_installed(p).0)
        .collect()
}

/// Собрать статус профилей для UI - только видимых (см. `shown_profiles`).
pub fn statuses(profiles: &[AppProfile]) -> Vec<AppProfileStatus> {
    // Настройки - только если в списке есть программа из магазина.
    let settings = profiles
        .iter()
        .any(crate::store_apps::is_store_row)
        .then(crate::settings::load);
    profiles
        .iter()
        .filter_map(|p| {
            let (installed, location) = profile_installed(p);
            if !shown(p, installed) {
                return None;
            }
            let desktop_shortcut = desktop_shortcut_path(&p.name)
                .map(|x| x.exists())
                .unwrap_or(false);
            Some(AppProfileStatus {
                id: p.id.clone(),
                name: p.name.clone(),
                kind: p.kind.clone(),
                enabled: p.enabled,
                builtin: p.builtin,
                hidden: p.hidden,
                proxy: p.proxy,
                full_proxy: full_proxy_of(p),
                no_proxy: p.no_proxy,
                no_proxy_shortcut: p.no_proxy && crate::direct_launch::has_shortcut(&p.name),
                installed,
                location,
                desktop_shortcut,
                process_names: p.process_names.clone(),
                store: settings.as_ref().and_then(|s| crate::store_apps::row(p, s)),
            })
        })
        .collect()
}

/// Пакет программы из магазина установлен (AppID «Семейство!Id»).
fn store_installed(aumid: &str) -> bool {
    aumid
        .split_once('!')
        .is_some_and(|(family, _)| appx_install_location(family).is_some())
}

/// Номер для новой своей строки: больше всех занятых. По числу строк
/// нельзя: после удаления строки номер совпал бы с живой.
pub fn next_custom_id(list: &[AppProfile]) -> String {
    let max = list
        .iter()
        .filter_map(|p| p.id.strip_prefix("custom-")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    format!("custom-{}", max + 1)
}

/// Программа из магазина пока не идёт через прокси.
pub const STORE_UNSUPPORTED: &str = "Эту программу пока нельзя пустить через прокси";
/// macOS: программа, которую пока нельзя пустить через прокси.
pub const MAC_UNSUPPORTED: &str = "На Mac эту программу пока нельзя пустить через прокси";

/// Добавить программу из магазина по AppID. Пакет встроенной строки
/// (Claude Desktop, Codex, Telegram) - её строка, не вторая. Уже в списке -
/// та же строка. `item` - установленный пакет (None - не найден).
/// Возвращает id строки.
pub fn add_store(
    list: &mut Vec<AppProfile>,
    name: &str,
    aumid: &str,
    item: Option<&crate::store_apps::StoreItem>,
) -> Result<String, String> {
    if !crate::store_apps::valid_aumid(aumid) {
        return Err("Программа не найдена на компьютере".into());
    }
    if let Some(builtin) = crate::store_apps::builtin_for(aumid) {
        let hidden = list
            .iter()
            .find(|p| p.id == builtin && p.builtin)
            .ok_or_else(|| "Программа не найдена на компьютере".to_string())?
            .hidden;
        if hidden {
            choose(list, builtin)?;
        }
        return Ok(builtin.to_string());
    }
    if let Some(p) = list
        .iter_mut()
        .find(|p| !p.builtin && p.app_id.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(aumid)))
    {
        p.hidden = false;
        return Ok(p.id.clone());
    }
    let item = item.ok_or_else(|| "Программа не найдена на компьютере".to_string())?;
    if matches!(item.route, crate::store_apps::Route::Unsupported(_)) {
        return Err(STORE_UNSUPPORTED.into());
    }
    let id = next_custom_id(list);
    let name = if name.trim().is_empty() { item.name.clone() } else { name.trim().to_string() };
    list.push(AppProfile {
        id: id.clone(),
        name,
        kind: LaunchKind::Msix,
        exe_path: None,
        app_id: Some(item.aumid.clone()),
        process_names: if item.exe.is_empty() { Vec::new() } else { vec![item.exe.clone()] },
        enabled: true,
        builtin: false,
        hidden: false,
        proxy: None,
        full_proxy: None,
        no_proxy: false,
    });
    Ok(id)
}

// ─── Запуск ──────────────────────────────────────────────────────

/// Весь трафик приложения через прокси? Своё приложение (браузер) и AI-
/// клиенты (Codex) - по умолчанию целиком: иначе вход через Google, проверка
/// «я не робот», сбор ошибок и статистики уходили напрямую, с настоящим IP и
/// DNS провайдера. Редакторы (VS Code) - только AI-сайты (умный общий вход).
pub fn full_proxy_of(p: &AppProfile) -> bool {
    p.full_proxy
        .unwrap_or(p.kind == LaunchKind::Custom || crate::store_apps::is_store_row(p) || service_group_of(p).is_some())
}

/// Группа сервиса, чей прокси - прокси приложения целиком (назначение в
/// «Прокси»). Claude Desktop сюда не входит: у него свой строгий вход 8890.
fn service_group_of(p: &AppProfile) -> Option<&'static str> {
    (p.id == "codex").then_some("openai")
}

/// Закреплённый вход прокси, назначенного группе сервиса (нет назначения -
/// основной №0). Так «весь трафик» Codex идёт с IP OpenAI, а не с IP Claude,
/// как было бы на строгом входе 8890.
fn group_pin_port(group: &str, s: &crate::settings::Settings, pool: usize) -> Option<u16> {
    let i = s.proxy_assignments.get(group).copied().unwrap_or(0);
    (i < pool).then(|| crate::tasks::PIN_PORT_BASE + i as u16)
}

/// Через какой вход моста запускать приложение:
/// - выбран конкретный прокси → закреплённый вход 8892+N (всё через него);
/// - «весь трафик» → строгий вход 8890 (без DIRECT);
/// - Chromium-браузер → вход сайтов 8887 (только AI и сайты пользователя,
///   что бы ни стояло в глобальном режиме);
/// - иначе общий умный вход 8889.
pub fn launch_proxy_url(p: &AppProfile) -> String {
    let settings = crate::settings::load();
    let pool = crate::settings::effective_proxies(&settings).len();
    match p.proxy {
        // Закреплённые входы есть у моста ≥1.7 (macOS и Windows).
        Some(i) if i < pool && pinned_listeners_available() => {
            format!("http://127.0.0.1:{}", crate::tasks::PIN_PORT_BASE + i as u16)
        }
        _ if full_proxy_of(p) => match service_group_of(p) {
            // Строгий вход 8890 ходит с IP Claude - AI-клиенту другого
            // сервиса туда нельзя. Нет закреплённых входов (старый мост) -
            // общий вход: домены сервиса там всё равно идут через его прокси.
            Some(group) => match group_pin_port(group, &settings, pool).filter(|_| pinned_listeners_available()) {
                Some(port) => format!("http://127.0.0.1:{port}"),
                None => local_proxy_url(),
            },
            // Своя программа из магазина (Electron, .NET): основной прокси
            // целиком, не строгий вход Claude (он может не пускать её адреса).
            None if crate::store_apps::is_store_row(p) => {
                match crate::store_apps::launch_port(pool, pinned_listeners_available()) {
                    Some(port) => format!("http://127.0.0.1:{port}"),
                    None => local_proxy_url(),
                }
            }
            None => crate::claude_policy::PROXY_URL.to_string(),
        },
        // VS Code и прочие - на общий вход: терминальный режим «всё через
        // прокси» должен действовать и в их терминалах.
        _ if is_chromium_browser(p) && sites_listener_available() => {
            format!("http://127.0.0.1:{}", crate::tasks::SITES_PORT)
        }
        _ => local_proxy_url(),
    }
}

/// Имена файлов браузеров: один браузер - одна строка в «Приложениях»,
/// с какого бы пути его ни добавили.
const BROWSER_LEAVES: &[&str] = &[
    "msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "opera.exe",
    "vivaldi.exe", "browser.exe", "chromium.exe", "arc.exe", "comet.exe",
];

/// Имя файла браузера из пути, если это браузер (без учёта регистра).
pub fn browser_leaf(path: &str) -> Option<&'static str> {
    let leaf = path.rsplit(['\\', '/']).next()?;
    BROWSER_LEAVES.iter().copied().find(|b| b.eq_ignore_ascii_case(leaf))
}

#[cfg(test)]
mod browser_leaf_tests {
    #[test]
    fn same_browser_from_any_path() {
        assert_eq!(super::browser_leaf(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"), Some("msedge.exe"));
        assert_eq!(super::browser_leaf(r"C:\Program Files\Mozilla Firefox\FIREFOX.EXE"), Some("firefox.exe"));
        assert_eq!(super::browser_leaf(r"C:\Tools\notepad.exe"), None);
    }
}

/// Профиль - Chromium-браузер (Chrome, Edge, Brave, Chromium).
pub fn is_chromium_browser(p: &AppProfile) -> bool {
    // Linux: политик браузеров нет, домена политики нет ни у кого - браузер
    // узнаём по имени программы (google-chrome, chromium, brave…).
    #[cfg(target_os = "linux")]
    return p.exe_path.as_deref().is_some_and(crate::browser_ext::is_chromium_browser);
    #[cfg(not(target_os = "linux"))]
    p.exe_path
        .as_deref()
        .and_then(crate::browser_policy::policy_domain)
        .is_some_and(|d| d != crate::browser_policy::FIREFOX)
}

/// Режим браузера для раздела «Сайты».
pub fn browser_mode(p: &AppProfile) -> &'static str {
    let pool = crate::settings::effective_proxies(&crate::settings::load()).len();
    if p.proxy.is_some_and(|i| i < pool) || full_proxy_of(p) {
        "all"
    } else if sites_listener_available() {
        "sites"
    } else {
        "ai"
    }
}

/// Мост поднимает вход сайтов (≥1.9)? Проба версии exe кэшируется в tasks.
pub fn sites_listener_available() -> bool {
    crate::shim::bridge_exe_path()
        .filter(|p| p.exists())
        .is_some_and(|exe| crate::tasks::bridge_supports_sites(&exe))
}

/// WebRTC (звонки, видео в браузере) ходит по UDP к STUN-серверам мимо
/// любого HTTP-прокси - сайты так видят настоящий IP (ipleak: «WebRTC
/// detection»). Флаги запрещают WebRTC ходить мимо прокси. Проверено вживую
/// (STUN-кандидаты): Chrome и Edge слушают только первый флаг, движок
/// Chromium без браузерной части - только второй (`force-`), поэтому оба.
/// Electron (Claude Desktop, Codex) не передаёт ни один в процессы страниц -
/// их закрывает запрет UDP в защите от утечек (leak_guard.rs).
const WEBRTC_FLAGS: [&str; 2] = [
    "--webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
];
/// Те же флаги одной строкой - для ярлыков и команд оболочки.
#[cfg_attr(target_os = "linux", allow(dead_code))]
const WEBRTC_GUARD: &str =
    "--webrtc-ip-handling-policy=disable_non_proxied_udp --force-webrtc-ip-handling-policy=disable_non_proxied_udp";

/// Мост поднимает закреплённые входы (≥1.7)? Проба версии exe кэшируется в tasks.
pub(crate) fn pinned_listeners_available() -> bool {
    crate::shim::bridge_exe_path()
        .filter(|p| p.exists())
        .is_some_and(|exe| crate::tasks::bridge_supports_pin_listen(&exe))
}

/// Строка прокси для локального моста, которую впрыскиваем приложению.
fn local_proxy_url() -> String {
    format!("http://127.0.0.1:{LISTEN_PORT}")
}

/// Запустить приложение через мост.
///
/// ExeFlag/Custom: прямой запуск exe с `--proxy-server` + env HTTP(S)_PROXY.
///   Дочерние процессы (терминал, node, git) наследуют env → Claude Code
///   внутри VS Code проксируется автоматически.
/// Msix: активируем через ярлык `.lnk` (несёт `--proxy-server`), если он есть;
///   иначе - голая MSIX-активация (UI-прокси может не подхватиться, но
///   killswitch-файрвол всё равно держит трафик в мосте).
/// Приложение уже открыто мимо моста: настройки прокси применяются только при
/// старте, поэтому закрываем его штатно (как Cmd+Q - с вопросами о
/// несохранённом) и запускаем заново через мост.
#[cfg(target_os = "macos")]
pub fn relaunch(p: &AppProfile) -> Result<(), String> {
    let (installed, location) = profile_installed(p);
    if !installed {
        return Err(format!("{} не найден", p.name));
    }
    let exe = location.ok_or_else(|| format!("Путь к {} не определён", p.name))?;
    let name = std::path::Path::new(exe.trim_end_matches('/'))
        .file_stem()
        .map(|s| s.to_string_lossy().replace('"', ""))
        .ok_or_else(|| format!("Путь к {} не определён", p.name))?;
    let is_running = || {
        Command::new("/usr/bin/osascript")
            .args(["-e", &format!("application \"{name}\" is running")])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "true")
            .unwrap_or(false)
    };
    if is_running() {
        let _ = Command::new("/usr/bin/osascript")
            .args(["-e", &format!("tell application \"{name}\" to quit")])
            .status();
        // Ждём до 20с: приложение может спросить про несохранённое.
        for _ in 0..40 {
            if !is_running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        if is_running() {
            return Err(format!("{} не закрылся - закройте его и нажмите «Открыть»", p.name));
        }
        // Chromium-браузер: вернуть все окна и вкладки, как было до закрытия
        // (на Windows это делает закрытие «как перед обновлением системы»).
        if crate::browser_ext::is_chromium_browser(&exe) {
            return open_app_with(&exe, &launch_proxy_url(p), &p.name, &["--restore-last-session"]);
        }
    }
    launch(p)
}

/// Linux: закрыть программу сигналом SIGTERM - Chromium и Electron на него
/// сохраняют сессию и выходят штатно (как при выключении компьютера).
/// Сигнал - только главному процессу: вкладки и помощники закрывает он сам,
/// а убитые по отдельности вкладки браузер считал бы упавшими. Кто не вышел
/// за 8 с - завершаем. Трогаем только процессы этой программы (по файлу).
#[cfg(target_os = "linux")]
pub fn relaunch(p: &AppProfile) -> Result<(), String> {
    use std::time::{Duration, Instant};
    let exe = if p.id == crate::claude_desktop::PROFILE_ID {
        crate::claude_desktop::detect().map(|i| i.exe_path)
    } else {
        profile_installed(p).1
    };
    let Some(exe) = exe else { return launch(p) };
    let running = program_pids(Path::new(&exe));
    if running.is_empty() {
        return launch(p);
    }
    let not_closed = || format!("{} не закрылся - закройте его и нажмите «Открыть»", p.name);
    let wait = |secs: u64| -> Vec<u32> {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let left = alive_pids(&running.iter().map(|(pid, _)| *pid).collect::<Vec<_>>());
            if left.is_empty() || Instant::now() >= deadline {
                return left;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
    };
    let roots: Vec<u32> = running
        .iter()
        .filter(|(_, parent)| !parent.is_some_and(|pp| running.iter().any(|(pid, _)| *pid == pp)))
        .map(|(pid, _)| *pid)
        .collect();
    signal_pids(&roots, sysinfo::Signal::Term);
    let left = wait(8);
    if !left.is_empty() {
        kill_pids(&left);
        if !wait(3).is_empty() {
            return Err(not_closed());
        }
    }
    if crate::browser_ext::is_chromium_browser(&exe) && matches!(p.kind, LaunchKind::ExeFlag | LaunchKind::Custom) {
        return launch_exe(p, &["--restore-last-session"]);
    }
    launch(p)
}

/// Linux: процессы программы `exe` - (PID, PID родителя). Свой файл у
/// процесса совпадает с файлом программы (ссылки раскрываем: /usr/bin/code
/// ведёт в /usr/share/code); snap-обёртка /snap/bin/<имя> - процессы из
/// /snap/<имя>/.
#[cfg(target_os = "linux")]
pub(crate) fn program_pids(exe: &Path) -> Vec<(u32, Option<u32>)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let real = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let snap = exe
        .strip_prefix("/snap/bin")
        .ok()
        .and_then(|n| n.to_str())
        .map(|n| format!("/snap/{}/", n.split('.').next().unwrap_or(n)));
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_exe(UpdateKind::OnlyIfNotSet),
    );
    let me = std::process::id();
    sys.processes()
        .iter()
        .filter(|(pid, _)| pid.as_u32() != me)
        .filter(|(_, proc)| {
            let Some(pe) = proc.exe() else { return false };
            let pe_str = pe.to_string_lossy();
            let pe_str = pe_str.trim_end_matches(" (deleted)");
            Path::new(pe_str) == real || snap.as_deref().is_some_and(|s| pe_str.starts_with(s))
        })
        .map(|(pid, proc)| (pid.as_u32(), proc.parent().map(|p| p.as_u32())))
        .collect()
}

/// Послать сигнал процессам (Linux).
#[cfg(target_os = "linux")]
pub(crate) fn signal_pids(pids: &[u32], signal: sysinfo::Signal) {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    if pids.is_empty() {
        return;
    }
    let list: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(*p)).collect();
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&list), true, ProcessRefreshKind::new());
    for pid in pids {
        if let Some(proc) = sys.process(Pid::from_u32(*pid)) {
            let _ = proc.kill_with(signal);
        }
    }
}

/// Windows: закрыть так же, как Windows закрывает программы для обновления
/// (win::end_session - программа сохраняет состояние и выходит), дождаться
/// выхода и запустить через мост. Кто после этого не вышел сам (Electron
/// ждёт, что его завершит система), - завершаем: состояние уже сохранено.
/// Трогаем только главный процесс программы (по пути к exe): не node.exe
/// Codex и не claude.exe Claude Code в терминалах.
#[cfg(target_os = "windows")]
pub fn relaunch(p: &AppProfile) -> Result<(), String> {
    use std::time::{Duration, Instant};
    // Окно на движке Edge без готовой настройки Windows не закрываем: после
    // перезапуска оно всё равно пошло бы мимо моста (или не открылось).
    if let Some(why) = crate::store_apps::relaunch_refusal(p) {
        return Err(why);
    }
    let store = crate::store_apps::is_store_row(p);
    // Claude Desktop из Store: в профиле - AppID, путь к exe - из детекта.
    let exe = if p.id == crate::claude_desktop::PROFILE_ID {
        crate::claude_desktop::detect().map(|i| i.exe_path)
    } else if store {
        // Своя программа из магазина: exe - из манифеста пакета.
        p.app_id
            .as_deref()
            .and_then(crate::store_apps::main_exe)
            .map(|e| e.to_string_lossy().to_string())
    } else {
        profile_installed(p).1
    }
    .filter(|l| l.to_lowercase().ends_with(".exe") && l.contains('\\'));
    // Имя образа - по найденному exe (программу могли переименовать:
    // Windsurf.exe → Devin.exe), иначе первое из имён процессов профиля.
    let image = exe
        .as_deref()
        .and_then(|e| Path::new(e).file_name())
        .map(|n| n.to_string_lossy().to_lowercase())
        .or_else(|| {
            p.process_names.first().map(|n| {
                let n = n.to_lowercase();
                if n.ends_with(".exe") { n } else { format!("{n}.exe") }
            })
        });
    let Some(image) = image else {
        return launch(p);
    };
    // Claude Desktop - по правилам лаунчера: и прежняя версия из Store.
    let claude = p.id == crate::claude_desktop::PROFILE_ID;
    let pids = || {
        if claude {
            crate::claude_desktop::running_pids()
        } else {
            main_pids(&image, exe.as_deref())
        }
    };
    // Ждём выхода тех самых процессов: в цикле - дешёвая проверка только их
    // PID, без снимка всех процессов системы с путями (раньше выходило до 40
    // полных снимков на один клик). Итог - один полный снимок: что осталось.
    let wait = |watch: &[u32], secs: u64| -> Vec<u32> {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !alive_pids(watch).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(400));
        }
        pids()
    };
    let not_closed = || format!("{} не закрылся - закройте его и нажмите «Открыть»", p.name);
    let running = pids();
    if running.is_empty() {
        return launch(p);
    }
    // Окна движка Edge программы из магазина - запомнить до закрытия: потом
    // родителя уже нет.
    let engine = if store { engine_children(&running) } else { Vec::new() };
    if !crate::win::end_session(&running) {
        return Err(not_closed());
    }
    let left = wait(&running, 5);
    if !left.is_empty() {
        kill_pids(&left);
        if !wait(&left, 5).is_empty() {
            return Err(not_closed());
        }
    }
    // Движок выходит следом за программой. Новый запуск, пока старый движок
    // жив, подхватил бы его - без прокси. Ждём до 5 с, остаток завершаем.
    if !engine.is_empty() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut alive = alive_pids(&engine);
        while !alive.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(300));
            alive = alive_pids(&alive);
        }
        kill_pids(&alive);
    }
    // Браузер на Chromium: вернуть все окна и вкладки, как его собственный
    // перезапуск (chrome://restart), что бы ни стояло в «При запуске».
    let restore = exe
        .as_deref()
        .and_then(crate::browser_policy::policy_domain)
        .is_some_and(|d| d != crate::browser_policy::FIREFOX);
    if restore && matches!(p.kind, LaunchKind::ExeFlag | LaunchKind::Custom) {
        return launch_exe(p, &["--restore-last-session"]);
    }
    // Claude закрыли, а лаунчер всё ещё видит его открытым - это «не закрылся»,
    // а не новое предложение перезапуститься.
    launch(p).map_err(|e| if claude && e == crate::claude_desktop::RESTART_OFFER { not_closed() } else { e })
}

/// Окна движка Edge (msedgewebview2.exe) - потомки этих процессов.
#[cfg(target_os = "windows")]
fn engine_children(roots: &[u32]) -> Vec<u32> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::new());
    let procs: Vec<(u32, Option<u32>, String)> = sys
        .processes()
        .iter()
        .map(|(pid, p)| (pid.as_u32(), p.parent().map(|x| x.as_u32()), p.name().to_string_lossy().into_owned()))
        .collect();
    descendants_named(&procs, roots, "msedgewebview2.exe")
}

/// Потомки `roots` на любой глубине с этим именем образа. `procs` - (PID,
/// родитель, имя).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn descendants_named(procs: &[(u32, Option<u32>, String)], roots: &[u32], image: &str) -> Vec<u32> {
    let mut tree: Vec<u32> = Vec::new();
    let mut queue: Vec<u32> = roots.to_vec();
    while let Some(parent) = queue.pop() {
        for (pid, pp, _) in procs {
            if *pp == Some(parent) && !roots.contains(pid) && !tree.contains(pid) {
                tree.push(*pid);
                queue.push(*pid);
            }
        }
    }
    tree.retain(|pid| procs.iter().any(|(p, _, n)| p == pid && n.eq_ignore_ascii_case(image)));
    tree
}

/// PID главного процесса программы: имя образа и, если известен, путь к exe.
#[cfg(target_os = "windows")]
pub(crate) fn main_pids(image: &str, exe: Option<&str>) -> Vec<u32> {
    match exe {
        Some(path) => pids_where(image, |e| e.eq_ignore_ascii_case(path)),
        None => pids_where(image, |_| true),
    }
}

/// PID процессов с этим именем образа, путь к exe которых подходит `path_ok`
/// (без пути - только если подходит пустая строка).
#[cfg(target_os = "windows")]
pub(crate) fn pids_where(image: &str, path_ok: impl Fn(&str) -> bool) -> Vec<u32> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_exe(UpdateKind::OnlyIfNotSet),
    );
    sys.processes()
        .iter()
        .filter(|(_, proc)| proc.name().to_string_lossy().eq_ignore_ascii_case(image))
        .filter(|(_, proc)| path_ok(&proc.exe().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()))
        .map(|(pid, _)| pid.as_u32())
        .collect()
}

/// Какие из этих PID ещё живы. Обновляет только их - без снимка всех
/// процессов системы и без путей к exe.
#[cfg(not(target_os = "macos"))]
pub(crate) fn alive_pids(pids: &[u32]) -> Vec<u32> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    if pids.is_empty() {
        return Vec::new();
    }
    let list: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(*p)).collect();
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&list), true, ProcessRefreshKind::new());
    pids.iter().copied().filter(|p| sys.process(Pid::from_u32(*p)).is_some()).collect()
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn kill_pids(pids: &[u32]) {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    if pids.is_empty() {
        return;
    }
    let list: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(*p)).collect();
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&list), true, ProcessRefreshKind::new());
    for pid in pids {
        if let Some(proc) = sys.process(Pid::from_u32(*pid)) {
            proc.kill();
        }
    }
}

pub fn launch(p: &AppProfile) -> Result<(), String> {
    // «Без прокси»: без переменных прокси и без флагов моста.
    if p.no_proxy {
        return crate::direct_launch::launch(p);
    }
    // Claude Desktop или Codex обновились из Store - запрет UDP (WebRTC)
    // переезжает на новый exe до запуска, иначе новая версия ходит мимо него.
    if p.id == crate::claude_desktop::PROFILE_ID {
        crate::leak_guard::refresh_if_stale("claude");
    } else if p.id == "codex" {
        crate::leak_guard::refresh_if_stale("codex");
    } else if p.id == "antigravity" {
        // Если включён патч региона - доложить его на (возможно обновлённые)
        // файлы до запуска. Программа ещё закрыта, менять файлы безопасно.
        crate::antigravity::patch_before_launch_if_enabled();
    }
    // Уже запущенная программа на «Открыть» выводит своё окно вперёд.
    #[cfg(target_os = "windows")]
    crate::win::allow_foreground();
    if p.id == crate::claude_desktop::PROFILE_ID {
        return launch_claude_desktop(p);
    }
    match p.kind {
        LaunchKind::ExeFlag | LaunchKind::Custom => launch_exe(p, &[]),
        LaunchKind::Msix => launch_msix(p),
    }
}

/// Claude Desktop уже открыт: лаунчер такой запуск отвергает (Electron отдал
/// бы его открытому окну без прокси). Через мост - просто выводим окно
/// вперёд. Мимо моста - не закрываем молча, а предлагаем перезапуск
/// (RESTART_OFFER, кнопка «Перезапустить» в интерфейсе). Это ожидаемая
/// ситуация, а не сбой: в отчёты об ошибках не уходит.
fn launch_claude_desktop(p: &AppProfile) -> Result<(), String> {
    use crate::claude_desktop::{is_already_running_error, RESTART_OFFER};
    if !crate::claude_desktop::running() {
        // Скрипт увидел открытый Claude, а детект нет (гонка с запуском).
        return crate::claude_desktop::launch().map_err(|e| {
            if is_already_running_error(&e) { RESTART_OFFER.to_string() } else { e }
        });
    }
    let t = crate::traffic::snapshot(std::slice::from_ref(p)).into_iter().next();
    let policy = || crate::claude_policy::status().is_ok_and(|s| s.configured);
    if claude_goes_around(t.as_ref().map(|t| (t.direct, t.via_bridge)), policy) {
        Err(RESTART_OFFER.into())
    } else {
        crate::claude_desktop::focus()
    }
}

/// Открытый Claude Desktop ходит мимо моста: есть прямые соединения, или
/// через мост нет ни одного, а прокси политикой Claude не задан (значит,
/// открыт без флага прокси). `policy` спрашивается только при нужде.
fn claude_goes_around(traffic: Option<(u32, u32)>, policy: impl FnOnce() -> bool) -> bool {
    match traffic {
        Some((direct, _)) if direct > 0 => true,
        Some((_, via)) if via > 0 => false,
        _ => !policy(),
    }
}

/// Программа, которая не запускается с флагом прокси в командной строке.
/// Gemini для Windows (`%LOCALAPPDATA%\Google\Gemini\`) при `--proxy-server`
/// пишет в журнал «refusing to start» и сразу закрывается. Такие программы
/// запускаем без флагов: их ведёт системный прокси.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn rejects_proxy_switch(exe: &str) -> bool {
    let path = exe.replace('/', "\\").to_lowercase();
    let file = path.rsplit('\\').next().unwrap_or("");
    path.contains("\\google\\gemini\\") && matches!(file, "gemini.exe" | "geminiapplauncher.exe")
}

/// `extra` - дополнительные флаги запуска (например, восстановить сессию).
fn launch_exe(p: &AppProfile, extra: &[&str]) -> Result<(), String> {
    let (installed, location) = profile_installed(p);
    if !installed {
        return Err(format!("{} не найден на этом ПК", p.name));
    }
    let exe = location.ok_or_else(|| format!("Путь к {} не определён", p.name))?;
    // Свои программы (браузер и т.п.) - ЦЕЛИКОМ через прокси: строгий вход
    // 8890 без DIRECT. Общий вход в умном режиме пускал бы не-AI сайты
    // напрямую (2ip.io показывал IP пользователя), а человек, добавивший
    // браузер, ждёт, что весь браузер идёт через прокси.
    let proxy = launch_proxy_url(p);

    // Терминал VS Code (и Claude Code в нём) покрывается глобальными User
    // env-переменными (env_proxy.rs) - правка settings.json больше не нужна.

    // macOS: бандл запускаем через LaunchServices. Env через `open` не
    // передаётся - его дают глобальные переменные (launchctl setenv).
    #[cfg(target_os = "macos")]
    {
        if p.id == TELEGRAM_ID {
            // Прокси Telegram - в его собственных настройках (SOCKS моста):
            // флаги командной строки он не понимает.
            let ok = Command::new("/usr/bin/open")
                .arg("-a")
                .arg(&exe)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            return if ok { Ok(()) } else { Err("Не удалось запустить Telegram".into()) };
        }
        if exe.trim_end_matches('/').ends_with(".app") {
            return open_app(&exe, &proxy, &p.name);
        }
    }

    if p.id == TELEGRAM_ID || rejects_proxy_switch(&exe) {
        // Прокси Telegram - в его настройках (SOCKS моста), флагов он не знает:
        // Telegram из Store можно открыть и простой активацией пакета.
        // Gemini с флагом прокси отказывается запускаться: его ведёт системный
        // прокси (режим «Сайты во всех браузерах»).
        return spawn_app(
            Path::new(&exe),
            |prog| {
                let mut cmd = Command::new(prog);
                apply_no_window(&mut cmd);
                cmd
            },
            &p.name,
            true,
        );
    }
    spawn_app(
        Path::new(&exe),
        |prog| {
            let mut cmd = Command::new(prog);
            cmd.arg(format!("--proxy-server={proxy}"));
            cmd.args(WEBRTC_FLAGS);
            cmd.args(extra);
            // env для дочерних процессов (терминал → Claude Code → bash/node/git).
            cmd.env("HTTP_PROXY", &proxy);
            cmd.env("HTTPS_PROXY", &proxy);
            cmd.env("http_proxy", &proxy);
            cmd.env("https_proxy", &proxy);
            // NO_PROXY: локалхост и служебные - не гонять через мост.
            cmd.env("NO_PROXY", crate::env_proxy::NO_PROXY_LOCAL);
            // fetch в Node (агенты в терминале, расширения) без неё
            // прокси-переменные не читает.
            cmd.env(crate::env_proxy::NODE_KEY, "1");
            // macOS: программа не из бандла (CLI и т.п.) - с полным PATH шелла,
            // чтобы её дочерние node/git находились.
            #[cfg(not(target_os = "windows"))]
            cmd.env("PATH", crate::macos::user_path());
            apply_no_window(&mut cmd);
            cmd
        },
        &p.name,
        // Своя программа без флага прокси пошла бы мимо моста - не открываем.
        false,
    )
}

/// Отказ Windows открыть файл: «Отказано в доступе» (os error 5).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_access_denied(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(5)
}

/// Запустить программу командой `build(путь)`.
///
/// Windows: exe из пакета Store (папка WindowsApps) открывается напрямую не
/// у всех - у папки пакета бывает только право запуска «для самого пакета»,
/// и CreateProcess отвечает «Отказано в доступе» (os error 5). Тогда та же
/// команда идёт через псевдоним запуска пакета (%LOCALAPPDATA%\Microsoft\
/// WindowsApps\имя.exe): он запускает тот же exe и передаёт ему аргументы и
/// переменные - прокси сохраняется (проверено на Codex: все соединения через
/// мост). Псевдонима нет, а флаги программе не нужны (`plain_ok`) -
/// активация пакета через shell:AppsFolder.
#[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
pub(crate) fn spawn_app(exe: &Path, build: impl Fn(&Path) -> Command, name: &str, plain_ok: bool) -> Result<(), String> {
    let mut first = build(exe);
    // Linux: своя группа процессов - программа живёт дальше, когда закрывают
    // Clod Helper; её вывод - не в наш журнал.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        first
            .process_group(0)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
    }
    let err = match first.spawn() {
        Ok(child) => {
            // Дождаться выхода в фоне, иначе закрытая программа висит «зомби».
            #[cfg(target_os = "linux")]
            crate::linux::reap(child);
            #[cfg(not(target_os = "linux"))]
            drop(child);
            return Ok(());
        }
        Err(e) => e,
    };
    #[cfg(target_os = "windows")]
    if is_access_denied(&err) {
        if let Some(store) = crate::win::store_launch_for(exe) {
            tracing::info!("{name}: прямой запуск из пакета Store запрещён ({err}), запускаю через пакет");
            let mut via_alias = None;
            if let Some(alias) = &store.alias {
                match build(alias).spawn() {
                    Ok(_) => return Ok(()),
                    // 1920 «нет доступа к файлу из системы» и 26 «нет доступа
                    // к диску»: псевдоним есть, но выключен в параметрах (или
                    // пакет обновляется) - как если бы его не было, человеку
                    // нужен совет включить, а не системная ошибка.
                    Err(e) if alias_unusable(&e) => {}
                    Err(e) => via_alias = Some(e),
                }
            }
            if plain_ok {
                let mut cmd = Command::new("explorer.exe");
                cmd.arg(format!("shell:AppsFolder\\{}", store.aumid));
                return cmd
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| format!("Не удалось запустить {name}: {e}"));
            }
            return Err(store_denied_text(name, via_alias.as_ref()));
        }
    }
    Err(format!("Не удалось запустить {name}: {err}"))
}

/// Псевдоним запуска пакета Store есть, но не работает: выключен в
/// параметрах или пакет обновляется. Windows отвечает 1920 («нет доступа к
/// файлу из системы») или 26 («нет доступа к диску»).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn alias_unusable(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(1920 | 26))
}

#[cfg(test)]
mod alias_tests {
    #[test]
    fn disabled_alias_errors_lead_to_advice() {
        use std::io::Error;
        assert!(super::alias_unusable(&Error::from_raw_os_error(1920)));
        assert!(super::alias_unusable(&Error::from_raw_os_error(26)));
        assert!(!super::alias_unusable(&Error::from_raw_os_error(5)));
        assert!(super::store_denied_text("ChatGPT Codex", None).starts_with("Windows не даёт открыть"));
    }
}

/// Текст, когда пакет Store не дал запустить программу с прокси.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn store_denied_text(name: &str, alias_err: Option<&std::io::Error>) -> String {
    match alias_err {
        Some(e) => format!("Не удалось запустить {name} через Microsoft Store: {e}"),
        None => format!(
            "Windows не даёт открыть {name} из Microsoft Store напрямую. Включите для него псевдоним \
             в «Параметры → Приложения → Дополнительные параметры → Псевдонимы выполнения приложений» \
             и нажмите «Открыть» снова"
        ),
    }
}

/// Windows: открыть адрес в браузере с теми же флагами, что и «Открыть».
/// Уже запущенный браузер флаги игнорирует и открывает адрес вкладкой; не
/// запущенный - стартует сразу через мост, а не мимо него.
#[cfg(target_os = "windows")]
pub fn open_in_browser(p: &AppProfile, url: &str) -> Result<(), String> {
    let (installed, location) = profile_installed(p);
    let exe = location
        .filter(|_| installed)
        .ok_or_else(|| format!("{} не найден на этом ПК", p.name))?;
    crate::win::allow_foreground();
    let mut cmd = Command::new(&exe);
    cmd.arg(format!("--proxy-server={}", launch_proxy_url(p)));
    cmd.args(WEBRTC_FLAGS);
    cmd.arg(url);
    apply_no_window(&mut cmd);
    cmd.spawn()
        .map_err(|e| format!("Не удалось открыть {}: {e}", p.name))?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn open_app(app: &str, proxy: &str, name: &str) -> Result<(), String> {
    open_app_with(app, proxy, name, &[])
}

/// open_app с дополнительными флагами запуска.
#[cfg(target_os = "macos")]
fn open_app_with(app: &str, proxy: &str, name: &str, extra: &[&str]) -> Result<(), String> {
    // Защита WebRTC в профилях - пока браузер закрыт (флаг ниже соблюдают не все).
    if crate::browser_ext::is_chromium_browser(app) && !crate::browser_ext::bundle_running(app) {
        let n = crate::browser_ext::guard_webrtc_prefs(app);
        if n > 0 {
            tracing::info!("WebRTC-защита записана в {n} проф. {name}");
        }
    }
    let out = Command::new("/usr/bin/open")
        .arg("-a")
        .arg(app)
        .arg("--args")
        .arg(format!("--proxy-server={proxy}"))
        .args(WEBRTC_FLAGS)
        .args(extra)
        .output()
        .map_err(|e| format!("Не удалось запустить {name}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Не удалось запустить {name}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn launch_msix(p: &AppProfile) -> Result<(), String> {
    if crate::store_apps::is_store_row(p) {
        if let Some(done) = launch_store_app(p) {
            return done;
        }
    }
    // MSIX-приложение (Codex) НЕ проксируется через `shell:AppsFolder` -
    // активатор глотает аргументы, а Electron/Chromium НЕ читает env-прокси
    // (только `--proxy-server`). Проверено вживую: `shell:AppsFolder` → Codex
    // идёт мимо моста.
    //
    // Рабочий способ (подтверждён): запустить главный exe ПРЯМО из папки
    // установленного пакета WindowsApps с флагом `--proxy-server`. Путь
    // версионированный - резолвим на лету через Get-AppxPackage, поэтому
    // апдейт Store не ломает. Тест: 4 соединения к мосту, 0 прямых.
    // Вход - как у остальных: выбранный прокси, «весь трафик» или умный.
    let proxy = launch_proxy_url(p);
    // Аргументы приложения из манифеста: Skydive - тот же ChatGPT.exe
    // с `--open-skydive`.
    let app_args: Vec<String> = if crate::store_apps::is_store_row(p) {
        p.app_id.as_deref().and_then(crate::store_apps::route_of).map(|i| i.args).unwrap_or_default()
    } else {
        Vec::new()
    };

    // У части людей Windows не даёт открыть exe из WindowsApps напрямую
    // (os error 5) - тогда spawn_app запускает его через псевдоним пакета
    // с теми же флагами, а без псевдонима отвечает, что включить.
    if let Some(exe) = msix_main_exe(p) {
        let build = |prog: &Path| {
            let mut cmd = Command::new(prog);
            cmd.arg(format!("--proxy-server={proxy}"));
            cmd.args(WEBRTC_FLAGS);
            cmd.args(&app_args);
            // env - на случай если рантайм внутри (node/codex) читает их.
            cmd.env("HTTP_PROXY", &proxy);
            cmd.env("HTTPS_PROXY", &proxy);
            cmd.env("http_proxy", &proxy);
            cmd.env("https_proxy", &proxy);
            cmd.env("NO_PROXY", crate::env_proxy::NO_PROXY_LOCAL);
            cmd.env(crate::env_proxy::NODE_KEY, "1");
            apply_no_window(&mut cmd);
            cmd
        };
        // Сначала - через псевдоним пакета: так программа запущена «как
        // приложение из магазина» и может открывать свои части. Запущенный
        // напрямую из папки ChatGPT не открывает Skydive («Процесс не имеет
        // идентификатора пакета»). Аргументы и переменные псевдоним передаёт.
        #[cfg(target_os = "windows")]
        if let Some(alias) = crate::win::store_launch_for(&exe).and_then(|s| s.alias) {
            match build(&alias).spawn() {
                Ok(_) => return Ok(()),
                Err(e) => tracing::info!("{}: псевдоним пакета не сработал ({e}), запускаю exe напрямую", p.name),
            }
        }
        return spawn_app(
            &exe,
            build,
            &p.name,
            // Без прокси Codex пошёл бы мимо моста: лучше понятный отказ.
            false,
        );
    }

    // Fallback: если не нашли exe в пакете - голая активация (без прокси, но
    // хотя бы откроется; killswitch подстрахует от утечки).
    let app_id = p
        .app_id
        .clone()
        .or_else(|| {
            if p.id == "codex" {
                find_codex_app_id()
            } else {
                None
            }
        })
        .ok_or_else(|| format!("{} не установлен (MSIX не найден)", p.name))?;
    let mut cmd = Command::new("cmd");
    cmd.args(["/c", "start", "", &format!("shell:AppsFolder\\{app_id}")]);
    apply_no_window(&mut cmd);
    cmd.spawn()
        .map_err(|e| format!("Не удалось запустить {}: {e}", p.name))?;
    Ok(())
}

/// Своя программа из магазина: запуск по способу из манифеста. None -
/// Electron/Chromium: дальше как Codex (exe пакета с `--proxy-server`).
fn launch_store_app(p: &AppProfile) -> Option<Result<(), String>> {
    use crate::store_apps::Route;
    let Some(aumid) = p.app_id.as_deref().filter(|a| crate::store_apps::valid_aumid(a)) else {
        return Some(Err(format!("{} не найден на этом ПК", p.name)));
    };
    let Some(item) = crate::store_apps::route_of(aumid) else {
        return Some(Err(format!("{} не найден на этом ПК", p.name)));
    };
    Some(match item.route {
        Route::ExeFlag => return None,
        Route::Unsupported(_) => Err(STORE_UNSUPPORTED.into()),
        Route::WebView { .. } => {
            // Прокси держит настройка Windows: без неё программа пошла бы
            // мимо моста - лучше понятный отказ.
            let s = crate::settings::load();
            let port = crate::store_apps::policy_port(p, &s, pinned_listeners_available());
            let (state, conflict) = crate::webview2_route::status(aumid, port);
            match crate::store_apps::not_ready_text(&p.name, state, conflict) {
                Some(why) => Err(why),
                None => {
                    let mut cmd = Command::new("explorer.exe");
                    cmd.arg(format!("shell:AppsFolder\\{aumid}"));
                    cmd.spawn().map(|_| ()).map_err(|e| format!("Не удалось запустить {}: {e}", p.name))
                }
            }
        }
        Route::Env => {
            // Псевдоним запуска передаёт программе переменные прокси.
            let alias = item
                .alias
                .as_deref()
                .and_then(|a| dirs::data_local_dir().map(|d| d.join("Microsoft").join("WindowsApps").join(a)))
                .filter(|a| std::fs::symlink_metadata(a).is_ok());
            match alias {
                None => Err(store_denied_text(&p.name, None)),
                Some(alias) => {
                    let proxy = launch_proxy_url(p);
                    let mut cmd = Command::new(alias);
                    for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy", "ALL_PROXY"] {
                        cmd.env(key, &proxy);
                    }
                    cmd.env("NO_PROXY", crate::env_proxy::NO_PROXY_LOCAL);
                    apply_no_window(&mut cmd);
                    cmd.spawn().map(|_| ()).map_err(|e| format!("Не удалось запустить {}: {e}", p.name))
                }
            }
        }
    })
}

/// Найти главный exe MSIX-приложения в установленном пакете (для прямого
/// запуска с `--proxy-server`). Путь версионированный - резолвим каждый раз.
fn msix_main_exe(p: &AppProfile) -> Option<PathBuf> {
    // Своя программа из магазина: exe - из манифеста пакета.
    if crate::store_apps::is_store_row(p) {
        return p.app_id.as_deref().and_then(crate::store_apps::main_exe);
    }
    let root = if p.id == "codex" {
        codex_install_root()?
    } else {
        // Для будущих MSIX-профилей: ищем корень по app_id (PackageFamilyName!App).
        let app_id = p.app_id.as_ref()?;
        let family = app_id.split('!').next()?;
        appx_install_location(family)?
    };
    // Главный exe: у Codex это app\ChatGPT.exe. Ищем первый .exe с именем из
    // process_names (первое имя = главный процесс), иначе - эвристикой.
    let main_name = p
        .process_names
        .first()
        .cloned()
        .unwrap_or_else(|| "app.exe".into());
    let direct = root.join("app").join(&main_name);
    if direct.exists() {
        return Some(direct);
    }
    // Иначе ищем рекурсивно.
    find_in_dir(&root, &main_name)
        .into_iter()
        .next()
        .map(PathBuf::from)
}

/// Папка установленного MSIX-пакета по PackageFamilyName (Имя_Издатель).
#[cfg(target_os = "windows")]
fn appx_install_location(family: &str) -> Option<PathBuf> {
    let name = family.split('_').next()?;
    // Новейшая запись без папки или манифеста (обновление не доехало) -
    // пропускаем, берём следующую.
    crate::win::store_packages(name)
        .into_iter()
        .filter(|p| p.family().eq_ignore_ascii_case(family))
        .map(|p| p.root)
        .find(|root| root.join("AppxManifest.xml").is_file())
}

#[cfg(not(target_os = "windows"))]
fn appx_install_location(_family: &str) -> Option<PathBuf> {
    None
}

// ─── Ярлык (Desktop / Taskbar) ───────────────────────────────────

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutTarget {
    Desktop,
    /// Меню Пуск. На Win11 программный «Pin to taskbar» удалён Microsoft, а вот
    /// ярлык в Start Menu создаётся штатно и оттуда пользователь может закрепить
    /// на панель задач правым кликом. Кладём туда + открываем папку.
    StartMenu,
}

/// Создать ярлык «<name> (proxy)» на рабочем столе или закрепить в панель задач.
///
/// Ярлык несёт `--proxy-server=http://127.0.0.1:<port>` в аргументах и, для
/// exe-приложений, задаёт рабочую среду. Для MSIX цель ярлыка - сам
/// `shell:AppsFolder\<app_id>`, аргумент прокси добавляется в поле Arguments.
///
/// Windows: ярлык пишет COM оболочки (IShellLinkW), без PowerShell.
/// Возвращает путь к созданному ярлыку.
///
/// macOS: `.app`-обёртка (см. macos::create_app_wrapper) на рабочем столе или
/// в `~/Applications` («Программы» - оттуда её можно перетащить в Dock).
///
/// Linux: ярлык .desktop. На рабочем столе - «<имя> (proxy).desktop»
/// (исполняемый и помеченный доверенным, иначе GNOME спросит «Доверять?»),
/// в меню программ - ~/.local/share/applications/clod-helper-<id>.desktop:
/// оттуда его можно закрепить в доке.
#[cfg(target_os = "linux")]
pub fn create_shortcut(p: &AppProfile, target: ShortcutTarget) -> Result<String, String> {
    let (installed, location) = profile_installed(p);
    if !installed {
        return Err(format!("{} не найден - сначала установите приложение", p.name));
    }
    let app = location.ok_or_else(|| "Нет пути к приложению".to_string())?;
    let icon = crate::linux::entry_for_program(&app).and_then(|e| e.icon);
    let exec: Vec<String> = if p.id == crate::claude_desktop::PROFILE_ID {
        // Ярлык запускает сам Clod Helper без окна: он проверит мост и
        // запустит Claude Desktop или покажет причину отказа.
        let helper = std::env::current_exe().map_err(|e| format!("Не найден файл Clod Helper: {e}"))?;
        vec![helper.to_string_lossy().to_string(), crate::claude_desktop::LAUNCH_FLAG.to_string()]
    } else if p.id == TELEGRAM_ID {
        // Прокси Telegram - в его собственных настройках (SOCKS моста).
        vec![app.clone()]
    } else {
        let mut v = vec![app.clone(), format!("--proxy-server={}", launch_proxy_url(p))];
        v.extend(WEBRTC_FLAGS.iter().map(|f| f.to_string()));
        v
    };
    let name = format!("{} (proxy)", p.name);
    let text = crate::linux::shortcut_text(&name, &exec, icon.as_deref(), "Запуск через Clod Helper");
    let dest = match target {
        ShortcutTarget::Desktop => desktop_shortcut_path(&p.name).ok_or("Не нашёл папку рабочего стола")?,
        ShortcutTarget::StartMenu => {
            let id: String = p.id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
            crate::linux::user_applications_dir()
                .ok_or("Не нашёл папку меню программ")?
                .join(format!("clod-helper-{id}.desktop"))
        }
    };
    crate::linux::write_private(&dest, &text, 0o755)?;
    match target {
        ShortcutTarget::Desktop => crate::linux::trust_desktop_file(&dest),
        ShortcutTarget::StartMenu => crate::linux::refresh_menu(),
    }
    Ok(dest.to_string_lossy().to_string())
}

#[cfg(target_os = "macos")]
pub fn create_shortcut(
    p: &AppProfile,
    target: ShortcutTarget,
) -> Result<String, String> {
    use crate::macos::{self, sh_quote};

    let (installed, location) = profile_installed(p);
    if !installed {
        return Err(format!("{} не найден - сначала установите приложение", p.name));
    }
    let app = location.ok_or_else(|| "Нет пути к приложению".to_string())?;
    let body = if p.id == crate::claude_desktop::PROFILE_ID {
        // Лаунчер сам проверит мост/политику и покажет причину отказа.
        let launcher = crate::claude_desktop::install_launcher()?;
        format!(
            "exec /bin/sh {} --show-error",
            sh_quote(&launcher.to_string_lossy())
        )
    } else {
        // Тот же вход, что и у «Открыть»: свой прокси / весь трафик.
        format!(
            "exec /usr/bin/open -a {} --args {} {}",
            sh_quote(&app),
            sh_quote(&format!("--proxy-server={}", launch_proxy_url(p))),
            WEBRTC_GUARD
        )
    };
    let dir = match target {
        ShortcutTarget::Desktop => desktop_dir(),
        ShortcutTarget::StartMenu => dirs::home_dir().map(|h| h.join("Applications")),
    }
    .ok_or_else(|| "Не нашёл папку для ярлыка".to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let name = format!("{} (proxy)", p.name);
    let dest = dir.join(format!("{name}.{SHORTCUT_EXT}"));
    macos::create_app_wrapper(&dest, &name, &body, Some(std::path::Path::new(&app)))?;
    if matches!(target, ShortcutTarget::StartMenu) {
        macos::reveal_in_finder(&dest);
    }
    Ok(dest.to_string_lossy().to_string())
}

#[cfg(target_os = "windows")]
pub fn create_shortcut(
    p: &AppProfile,
    target: ShortcutTarget,
) -> Result<String, String> {
    if p.id == crate::claude_desktop::PROFILE_ID {
        let installation = crate::claude_desktop::detect_fresh()?
            .ok_or_else(|| "Claude Desktop не найден - сначала установите приложение".to_string())?;
        // Ярлык запускает сам Clod Helper без окна: он проверит мост и
        // политику, запустит Claude Desktop и покажет причину отказа.
        let helper = std::env::current_exe().map_err(|e| format!("Не найден exe Clod Helper: {e}"))?;
        return write_shortcut(
            &format!("{} (proxy)", p.name),
            &helper.to_string_lossy(),
            crate::claude_desktop::LAUNCH_FLAG,
            &installation.exe_path,
            target,
        );
    }
    let (installed, location) = profile_installed(p);
    if !installed {
        return Err(format!("{} не найден - сначала установите приложение", p.name));
    }
    let proxy = launch_proxy_url(p);

    // Куда указывает ярлык + аргументы.
    let (target_path, arguments) = match p.kind {
        LaunchKind::ExeFlag | LaunchKind::Custom => {
            let exe = location.ok_or_else(|| "Нет пути к exe".to_string())?;
            if rejects_proxy_switch(&exe) {
                (exe, String::new())
            } else {
                (exe, format!("--proxy-server={proxy} {WEBRTC_GUARD}"))
            }
        }
        LaunchKind::Msix => {
            // Ярлык на ПРЯМОЙ exe пакета с флагом --proxy-server (как в launch)
            // - только так Codex реально проксируется. shell:AppsFolder аргумент
            // глотает. Путь версионированный, но ярлык одноразовый; при апдейте
            // Store пользователь пересоздаёт (или запускает через «Открыть»).
            let exe = msix_main_exe(p)
                .ok_or_else(|| "Не нашёл exe пакета для ярлыка".to_string())?;
            // Псевдоним пакета - если есть: программа запущена «из магазина»
            // (ChatGPT открывает Skydive) и путь не меняется с обновлением.
            let target = crate::win::store_launch_for(&exe).and_then(|s| s.alias).unwrap_or(exe);
            let app_args: Vec<String> = if crate::store_apps::is_store_row(p) {
                p.app_id.as_deref().and_then(crate::store_apps::route_of).map(|i| i.args).unwrap_or_default()
            } else {
                Vec::new()
            };
            let mut arguments = format!("--proxy-server={proxy} {WEBRTC_GUARD}");
            for a in app_args {
                arguments.push(' ');
                arguments.push_str(&a);
            }
            (target.to_string_lossy().to_string(), arguments)
        }
    };

    let name = format!("{} (proxy)", p.name);
    write_shortcut(&name, &target_path, &arguments, &target_path, target)
}

/// Папка ярлыков пользователя в меню «Пуск».
#[cfg(target_os = "windows")]
fn start_menu_programs() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("Microsoft\\Windows\\Start Menu\\Programs"))
}

/// Desktop: .lnk в папку рабочего стола.
/// StartMenu: .lnk в пользовательскую папку Programs меню Пуск + открываем
///   папку, чтобы пользователь мог правым кликом «Закрепить на панели задач»
///   (на Win11 это единственный рабочий путь - программный pin удалён).
#[cfg(target_os = "windows")]
fn write_shortcut(
    name: &str,
    target_path: &str,
    arguments: &str,
    icon_path: &str,
    target: ShortcutTarget,
) -> Result<String, String> {
    let dir = match target {
        ShortcutTarget::Desktop => desktop_dir(),
        ShortcutTarget::StartMenu => start_menu_programs(),
    }
    .ok_or_else(|| "Не нашёл папку для ярлыка".to_string())?;
    if matches!(target, ShortcutTarget::StartMenu) {
        std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать ярлык: {e}"))?;
    }
    let path = dir.join(format!("{name}.lnk"));
    // Сбой COM или сохранения - ошибка: интерфейс не должен сообщать о
    // ярлыке, которого нет.
    crate::wincom::create_shortcut(&path, target_path, arguments, icon_path)?;
    if matches!(target, ShortcutTarget::StartMenu) {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
    }
    Ok(path.to_string_lossy().to_string())
}

/// Ярлыки «Claude Desktop (proxy)» прежних версий запускали скрытый
/// powershell.exe с claude-desktop-launch.ps1. Defender счёл такие запуски
/// закреплением вредоноса - переписываем их на запуск самого Clod Helper
/// (рабочий стол, меню «Пуск», закреплённые на панели задач). Фоном при
/// старте; ошибки - в журнал.
#[cfg(target_os = "windows")]
pub fn migrate_claude_shortcuts() {
    // Отладочная сборка не должна перенаправлять ярлыки на себя.
    if cfg!(debug_assertions) {
        return;
    }
    let Ok(helper) = std::env::current_exe() else { return };
    let helper = helper.to_string_lossy().to_string();
    let pinned = dirs::config_dir().map(|d| d.join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar"));
    for dir in [desktop_dir(), start_menu_programs(), pinned].into_iter().flatten() {
        let path = dir.join("Claude Desktop (proxy).lnk");
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let Some(link) = crate::lnk::parse(&bytes, &dir) else { continue };
        if !is_legacy_claude_launcher(&link) {
            continue;
        }
        let icon = crate::claude_desktop::detect().map(|i| i.exe_path).unwrap_or_else(|| helper.clone());
        match crate::wincom::create_shortcut(&path, &helper, crate::claude_desktop::LAUNCH_FLAG, &icon) {
            Ok(()) => tracing::info!("ярлык Claude Desktop переведён на Clod Helper: {}", path.display()),
            Err(e) => tracing::warn!("ярлык Claude Desktop не обновлён ({}): {e}", path.display()),
        }
    }
}

/// Ярлык прежних версий: conhost/powershell с лаунчером .ps1.
#[cfg(any(target_os = "windows", test))]
fn is_legacy_claude_launcher(link: &crate::lnk::Shortcut) -> bool {
    let args = link.args.to_ascii_lowercase();
    let target = link.target.to_ascii_lowercase();
    args.contains("claude-desktop-launch.ps1")
        && (target.ends_with("conhost.exe") || target.ends_with("powershell.exe"))
}

// ─── Резолв процессов в пути (для firewall-killswitch) ───────────

/// Разрешить `process_names` включённых профилей в конкретные полные пути exe
/// для правил файрвола. Windows Firewall принимает только путь, не имя.
///
/// Логика по имени:
/// - `Code.exe` → путь VS Code (детект).
/// - `ChatGPT.exe` / `Codex.exe` / `codex-*.exe` → внутри версионированной
///   папки MSIX-пакета Codex (`WindowsApps\OpenAI.Codex_<ver>_...\app\...`).
///   Путь пересобираем КАЖДЫЙ раз → апдейт Store не ломает правило.
/// - `node.exe` / `git.exe` / `python.exe` → системные, ищем через `where`
///   + добавляем node/codex-рантаймы внутри MSIX Codex если он включён.
///
/// Возвращает уникальный список существующих путей.
pub fn resolve_process_paths(enabled_profiles: &[AppProfile]) -> Vec<String> {
    // macOS: killswitch недоступен (firewall_stub.rs) - путей не ищем.
    if cfg!(not(target_os = "windows")) {
        return Vec::new();
    }
    let mut paths: Vec<String> = Vec::new();
    let mut push = |p: String| {
        if !p.is_empty() && !paths.contains(&p) && PathBuf::from(&p).exists() {
            paths.push(p);
        }
    };

    let codex_enabled = enabled_profiles.iter().any(|p| p.id == "codex" && p.enabled);
    let codex_root = if codex_enabled { codex_install_root() } else { None };

    // «Без прокси» ходит напрямую: брандмауэр не должен его закрывать.
    for prof in enabled_profiles.iter().filter(|p| p.enabled && !p.no_proxy) {
        if prof.id == crate::claude_desktop::PROFILE_ID {
            if let Ok(Some(installation)) = crate::claude_desktop::detect_fresh() {
                push(installation.exe_path);
            }
            continue;
        }
        for name in &prof.process_names {
            let lname = name.to_lowercase();
            match lname.as_str() {
                // Antigravity: к модели ходит его Go-помощник, а не оболочка.
                "language_server.exe" => {
                    if let Some(p) = crate::antigravity::language_server_path() {
                        push(p.to_string_lossy().to_string());
                    }
                }
                "code.exe" => {
                    if let Some(p) = find_vscode_exe() {
                        push(p.to_string_lossy().to_string());
                    }
                }
                "chatgpt.exe" | "codex.exe" | "codex-command-runner.exe"
                | "codex-code-mode-host.exe" => {
                    if let Some(root) = &codex_root {
                        for found in find_in_dir(root, name) {
                            push(found);
                        }
                    }
                }
                "node.exe" => {
                    // Системный node (для VS Code / Claude Code) + node внутри Codex.
                    for p in which_all("node.exe") {
                        push(p);
                    }
                    if let Some(root) = &codex_root {
                        for found in find_in_dir(root, "node.exe") {
                            push(found);
                        }
                    }
                }
                "git.exe" => {
                    for p in which_all("git.exe") {
                        push(p);
                    }
                }
                "python.exe" => {
                    for p in which_all("python.exe") {
                        push(p);
                    }
                }
                // Своя программа из магазина: exe пакета, только Electron/
                // Chromium. Окна движка Edge общие для всех программ - их
                // не закрываем, иначе закрылись бы и чужие.
                _ if crate::store_apps::is_store_row(prof) => {
                    let aumid = prof.app_id.as_deref().unwrap_or_default();
                    let route = crate::store_apps::route_of(aumid).map(|i| i.route);
                    if route == Some(crate::store_apps::Route::ExeFlag) {
                        if let Some(exe) = crate::store_apps::main_exe(aumid) {
                            push(exe.to_string_lossy().to_string());
                        }
                    }
                }
                _ => {
                    // Свой профиль и прочие встроенные - их exe: сохранённый
                    // путь, а если его уже нет (Windsurf.exe → Devin.exe) - найденный.
                    if let Some(ep) = profile_file(prof) {
                        push(ep);
                    }
                }
            }
        }
    }
    paths
}

/// Корень установленного MSIX-пакета Codex (версионированный путь).
#[cfg(target_os = "windows")]
fn codex_install_root() -> Option<PathBuf> {
    crate::win::store_packages("OpenAI.Codex")
        .into_iter()
        .map(|p| p.root)
        .find(|root| root.exists())
}

#[cfg(not(target_os = "windows"))]
fn codex_install_root() -> Option<PathBuf> {
    None
}

/// Главный exe Codex (Electron) в пакете Store: его закрывает правило
/// «без UDP» защиты от утечек. Путь меняется с каждой версией пакета.
#[cfg(target_os = "windows")]
pub fn codex_main_exe() -> Option<PathBuf> {
    let exe = codex_install_root()?.join("app").join("ChatGPT.exe");
    exe.exists().then_some(exe)
}

/// Найти файлы с именем `name` (без учёта регистра) рекурсивно в `dir`
/// (для MSIX-рантаймов), не больше 10 - WindowsApps может быть большой.
/// Ссылки на папки не обходим.
fn find_in_dir(dir: &std::path::Path, name: &str) -> Vec<String> {
    fn walk(dir: &std::path::Path, name: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            if out.len() >= 10 {
                return;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                subdirs.push(entry.path());
            } else if kind.is_file() && entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
                out.push(entry.path().to_string_lossy().to_string());
            }
        }
        for sub in subdirs {
            if out.len() >= 10 {
                return;
            }
            walk(&sub, name, out);
        }
    }
    let mut out = Vec::new();
    walk(dir, name, &mut out);
    out
}

/// Все пути exe по имени из PATH, по порядку (может вернуть несколько) -
/// как Get-Command -All. Без внешних программ: `where.exe` писал в пайп
/// OEM-866, и пути с кириллицей (профиль «Пётр») превращались в кашу.
fn which_all(name: &str) -> Vec<String> {
    let Some(path) = std::env::var_os("PATH") else { return Vec::new() };
    which_in(&path, name)
}

fn which_in(path: &std::ffi::OsStr, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for dir in std::env::split_paths(path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        let text = candidate.to_string_lossy().to_string();
        if candidate.is_file()
            && text.to_lowercase().ends_with(".exe")
            && !out.iter().any(|o| o.eq_ignore_ascii_case(&text))
        {
            out.push(text);
        }
    }
    out
}

// ─── helpers ─────────────────────────────────────────────────────

fn apply_no_window(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
}

// ─── Поиск установленных приложений ─────────────────────────────

/// Найденное приложение для «Добавить»: имя как в Finder / меню «Пуск» и
/// путь к бандлу / exe.
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct FoundApp {
    pub name: String,
    pub path: String,
    /// Иконка (data-URL PNG) сразу с ответом - чтобы подсказка не
    /// «допрыгивала» иконкой следом (Windows; на macOS - отдельным запросом).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Программа из магазина Windows (путь - AppID): "ok" - добавится сразу,
    /// "ask" - спросит разрешение Windows, "no" - пока нельзя (см. why).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
    /// Почему нельзя: "container" | "no_method" | "mac".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl FoundApp {
    pub fn new(name: String, path: String) -> Self {
        Self { name, path, icon: None, store: None, why: None }
    }
}

/// Строки поиска: как написано, транслитом и русским названием программы.
fn needles(query: &str) -> Vec<String> {
    let q = query.trim();
    let mut v = vec![q.to_lowercase(), translit(q)];
    v.extend(crate::store_apps::alias_needles(q));
    v
}

/// Кириллица → латиница: «телег» находит Telegram, «хром» - Chrome.
fn translit(q: &str) -> String {
    const MAP: &[(char, &str)] = &[
        ('а', "a"), ('б', "b"), ('в', "v"), ('г', "g"), ('д', "d"), ('е', "e"), ('ё', "e"),
        ('ж', "zh"), ('з', "z"), ('и', "i"), ('й', "y"), ('к', "k"), ('л', "l"), ('м', "m"),
        ('н', "n"), ('о', "o"), ('п', "p"), ('р', "r"), ('с', "s"), ('т', "t"), ('у', "u"),
        ('ф', "f"), ('х', "h"), ('ц', "c"), ('ч', "ch"), ('ш', "sh"), ('щ', "sch"), ('ъ', ""),
        ('ы', "y"), ('ь', ""), ('э', "e"), ('ю', "yu"), ('я', "ya"),
    ];
    q.to_lowercase()
        .chars()
        .map(|c| MAP.iter().find(|(k, _)| *k == c).map(|(_, v)| v.to_string()).unwrap_or_else(|| c.to_string()))
        .collect()
}

/// Чем выше - тем лучше совпадение: начало имени > начало слова > внутри.
fn match_score(name: &str, needles: &[String]) -> Option<u32> {
    let n = name.to_lowercase();
    needles
        .iter()
        .filter(|q| !q.is_empty())
        .filter_map(|q| {
            if n.starts_with(q.as_str()) {
                Some(300)
            } else if n.split([' ', '-', '_', '.']).any(|w| w.starts_with(q.as_str())) {
                Some(200)
            } else if n.contains(q.as_str()) {
                Some(100)
            } else if q.chars().count() >= 2
                && n
                    .split([' ', '-', '_', '.'])
                    .filter_map(|w| w.chars().next())
                    .collect::<String>()
                    .starts_with(q.as_str())
            {
                // Первые буквы слов: «vsc» → Visual Studio Code.
                Some(150)
            } else {
                None
            }
        })
        .max()
}

/// Отбор и сортировка ответа Spotlight (`путь   kMDItemDisplayName = Имя`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn rank_found(mdfind_out: &str, query: &str, home: &str) -> Vec<FoundApp> {
    let needles = needles(query);
    let mut found: Vec<(u32, FoundApp)> = Vec::new();
    for line in mdfind_out.lines() {
        let (path, name) = match line.split_once("   kMDItemDisplayName = ") {
            Some((p, n)) => (p.trim(), n.trim().trim_end_matches(".app").to_string()),
            None => continue,
        };
        // Служебные программы внутри других бандлов, системные потроха и
        // резервные копии в ~/Library - не то, что человек ищет.
        let inner = path.trim_end_matches(".app");
        if inner.contains(".app/")
            || path.starts_with("/System/Library")
            || path.starts_with("/Library/")
            || path.starts_with(&format!("{home}/Library"))
            || path.starts_with("/private")
            || path.starts_with("/Volumes")
        {
            continue;
        }
        let file = std::path::Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let Some(mut score) = match_score(&name, &needles).max(match_score(&file, &needles)) else {
            continue;
        };
        if path.starts_with("/Applications/") {
            score += 20;
        }
        let mut app = FoundApp::new(name, path.to_string());
        // Честно: такую программу на Mac пока не пустить через прокси.
        if crate::store_apps::mac_unsupported(path) {
            app.store = Some("no".into());
            app.why = Some("mac".into());
        }
        found.push((score, app));
    }
    pick_found(found, query)
}

/// Подсказки поиска: лучшие сначала, не больше 6. То, что можно добавить, -
/// наверху. Программы «пока нельзя» - внизу, не больше двух и только на
/// точный запрос (от трёх букв, совпало начало имени или слова): иначе они
/// забивали бы подсказки на любые две буквы.
fn pick_found(mut cands: Vec<(u32, FoundApp)>, query: &str) -> Vec<FoundApp> {
    cands.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.len().cmp(&b.1.name.len())));
    let exact = query.trim().chars().count() >= 3;
    let mut ok: Vec<FoundApp> = Vec::new();
    let mut muted: Vec<FoundApp> = Vec::new();
    for (score, app) in cands {
        if ok.iter().chain(&muted).any(|f| f.path.eq_ignore_ascii_case(&app.path)) {
            continue;
        }
        if app.store.as_deref() == Some("no") {
            if exact && score >= 200 && muted.len() < 2 {
                muted.push(app);
            }
        } else {
            ok.push(app);
        }
    }
    ok.truncate(6 - muted.len());
    ok.extend(muted);
    ok
}

/// Оценка программы из магазина: по имени; запасные ключи (имя exe, хвост
/// имени пакета) - не выше 150. Так «notepad» находит «Блокнот», но ниже
/// совпадений по имени, а тихие строки по ним не показываются.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn store_score(name: &str, keys: &[String], needles: &[String]) -> Option<u32> {
    let by_key = keys.iter().filter_map(|k| match_score(k, needles)).max().map(|s| s.min(150));
    match_score(name, needles).max(by_key)
}

/// Поиск среди установленных программ через Spotlight: берём все бандлы
/// приложений разом (с именами как в Finder, в т.ч. «Терминал») и ранжируем
/// сами - так работают и транслит («телег»), и первые буквы слов («vsc»).
#[cfg(target_os = "macos")]
pub fn search_installed(query: &str) -> Vec<FoundApp> {
    let q = query.trim();
    if q.chars().count() < 2 {
        return Vec::new();
    }
    // Список всех программ кэшируется на 30 с: запрос идёт на каждую букву.
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, String)>> = std::sync::Mutex::new(None);
    let cached = CACHE.lock().ok().and_then(|c| {
        c.as_ref()
            .filter(|(t, _)| t.elapsed() < std::time::Duration::from_secs(30))
            .map(|(_, s)| s.clone())
    });
    let out = cached.unwrap_or_else(|| {
        let s = Command::new("/usr/bin/mdfind")
            .args([
                "-attr",
                "kMDItemDisplayName",
                "kMDItemContentType == 'com.apple.application-bundle'",
            ])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        if let Ok(mut c) = CACHE.lock() {
            *c = Some((std::time::Instant::now(), s.clone()));
        }
        s
    });
    let home = dirs::home_dir().map(|h| h.to_string_lossy().to_string()).unwrap_or_default();
    rank_found(&out, q, &home)
}

/// Linux: ярлыки программ из меню (.desktop из пакетов, snap, flatpak и
/// своих установок) - имя как в меню, путь - запускаемый файл. Иконки - в
/// том же ответе.
#[cfg(target_os = "linux")]
pub fn search_installed(query: &str) -> Vec<FoundApp> {
    let q = query.trim();
    if q.chars().count() < 2 {
        return Vec::new();
    }
    let needles = vec![q.to_lowercase(), translit(q)];
    let mut found: Vec<(u32, FoundApp)> = Vec::new();
    for (name, path) in linux_installed_apps() {
        let file = Path::new(&path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let Some(score) = match_score(&name, &needles).max(match_score(&file, &needles)) else { continue };
        if found.iter().any(|(_, f)| f.path == path) {
            continue;
        }
        found.push((score, FoundApp::new(name, path)));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.len().cmp(&b.1.name.len())));
    with_icons(found.into_iter().take(6).map(|(_, f)| f).collect())
}

/// Linux: программы из меню - (имя, запускаемый файл). Без служебных
/// (NoDisplay), терминальных, наших ярлыков «(proxy)» и самого Clod Helper.
/// flatpak пропускаем: обёртка `flatpak run` не принимает флаг прокси.
/// Кэш 30 с - запрос идёт на каждую букву.
#[cfg(target_os = "linux")]
fn linux_installed_apps() -> Vec<(String, String)> {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(std::time::Instant, Vec<(String, String)>)>> = Mutex::new(None);
    if let Ok(c) = CACHE.lock() {
        if let Some((t, v)) = c.as_ref() {
            if t.elapsed() < std::time::Duration::from_secs(30) {
                return v.clone();
            }
        }
    }
    let me = std::env::current_exe().ok();
    let apps: Vec<(String, String)> = crate::linux::desktop_entries()
        .into_iter()
        .filter(|e| !e.hidden && !e.terminal && !e.name.ends_with(" (proxy)"))
        .filter_map(|e| {
            let prog = crate::linux::exec_program(&e.exec)?;
            let path = Path::new(&prog);
            let leaf = path.file_name()?.to_string_lossy().to_string();
            let skip = leaf == "flatpak" || leaf == "env" || me.as_deref() == Some(path);
            (!skip && path.is_file()).then_some((e.name, prog))
        })
        .collect();
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((std::time::Instant::now(), apps.clone()));
    }
    apps
}

/// Windows: ярлыки меню «Пуск» (общие и пользователя) и «Приложения и
/// возможности» - то, что человек видит как установленные программы
/// (Telegram в своей папке без ярлыка в «Пуске» - тоже). Ярлыки разбираем
/// сами (lnk.rs, без PowerShell): ответ на каждую букву мгновенный.
#[cfg(target_os = "windows")]
pub fn search_installed(query: &str) -> Vec<FoundApp> {
    let q = query.trim();
    if q.chars().count() < 2 {
        return Vec::new();
    }
    // Ярлыки «Пуска» и программы из магазина Windows - одним списком.
    let needles = needles(q);
    let shortcuts: Vec<(String, String)> = installed_apps();
    let mut found: Vec<(u32, FoundApp)> = scored_shortcuts(&shortcuts, &needles)
        .into_iter()
        .map(|(score, name, exe)| (score, FoundApp::new(name, exe)))
        .collect();
    for s in crate::store_apps::items().iter() {
        let Some(score) = store_score(&s.name, &s.keys, &needles) else { continue };
        let mut app = FoundApp::new(s.name.clone(), s.aumid.clone());
        app.store = Some(s.route.store().into());
        app.why = s.route.why().map(Into::into);
        found.push((score, app));
    }
    with_icons(pick_found(found, q))
}

/// Windows и Linux: иконки - в том же ответе (миллисекунды; потом из кэша).
#[cfg(not(target_os = "macos"))]
fn with_icons(mut found: Vec<FoundApp>) -> Vec<FoundApp> {
    let paths: Vec<String> = found.iter().filter(|f| f.icon.is_none()).map(|f| f.path.clone()).collect();
    let mut icons = icons(&paths);
    for f in found.iter_mut().filter(|f| f.icon.is_none()) {
        f.icon = icons.remove(&f.path);
    }
    found
}

/// macOS: иконки подгружает окно поиска отдельным запросом.
#[cfg(target_os = "macos")]
fn with_icons(found: Vec<FoundApp>) -> Vec<FoundApp> {
    found
}

/// Поиск с учётом убранных из списка: встроенные приложения не удаляются, а
/// прячутся, и находятся всегда - выбор вернёт их на место, даже если
/// программы нет ни в «Пуске», ни в Spotlight. `hidden` - (имя, путь к exe).
pub fn search_with_hidden(query: &str, hidden: &[(String, String)]) -> Vec<FoundApp> {
    let mut found = search_installed(query);
    let q = query.trim();
    if q.chars().count() < 2 {
        return found;
    }
    let needles = needles(q);
    for (name, path) in hidden {
        if match_score(name, &needles).is_some() && !found.iter().any(|f| same_path(&f.path, path)) {
            found.insert(0, FoundApp::new(name.clone(), path.clone()));
        }
    }
    found.truncate(6);
    with_icons(found)
}

/// Программы из ярлыков меню «Пуск» и «Приложений и возможностей»: (имя,
/// exe); имя ярлыка главнее. Кэш 30 с - запрос идёт на каждую букву.
#[cfg(target_os = "windows")]
fn installed_apps() -> Vec<(String, String)> {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(std::time::Instant, Vec<(String, String)>)>> = Mutex::new(None);
    if let Ok(c) = CACHE.lock() {
        if let Some((t, v)) = c.as_ref() {
            if t.elapsed() < std::time::Duration::from_secs(30) {
                return v.clone();
            }
        }
    }
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let mut shortcuts = Vec::new();
    for root in [std::env::var_os("ProgramData").map(PathBuf::from), dirs::data_dir()]
        .into_iter()
        .flatten()
    {
        collect_shortcuts(&root.join("Microsoft\\Windows\\Start Menu\\Programs"), 0, &mut shortcuts);
    }
    let mut apps: Vec<(String, String)> = shortcuts
        .into_iter()
        .filter(|(name, _)| !is_service_shortcut(name))
        .filter_map(|(name, s)| Some((name, shortcut_app(&s.target, &s.args, &system_root)?)))
        .collect();
    for (name, icon) in crate::win::uninstall_entries() {
        let Some(exe) = icon_exe(&icon).and_then(|e| shortcut_app(&e, "", &system_root)) else {
            continue;
        };
        if !is_service_shortcut(&name) && !apps.iter().any(|(_, known)| known.eq_ignore_ascii_case(&exe)) {
            apps.push((clean_app_name(&name), exe));
        }
    }
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((std::time::Instant::now(), apps.clone()));
    }
    apps
}

#[cfg(target_os = "windows")]
fn collect_shortcuts(dir: &std::path::Path, depth: u32, out: &mut Vec<(String, crate::lnk::Shortcut)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < 4 {
                collect_shortcuts(&path, depth + 1, out);
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            let parsed = std::fs::read(&path).ok().and_then(|d| crate::lnk::parse(&d, dir));
            if let (Some(stem), Some(shortcut)) = (path.file_stem(), parsed) {
                out.push((stem.to_string_lossy().to_string(), shortcut));
            }
        }
    }
}

/// exe из DisplayIcon «Приложений и возможностей»: «"C:\…\x.exe",0» → C:\…\x.exe.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn icon_exe(display_icon: &str) -> Option<String> {
    let s = display_icon.trim();
    let s = match s.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => s
            .rsplit_once(',')
            .filter(|(_, index)| index.trim().parse::<i32>().is_ok())
            .map_or(s, |(path, _)| path),
    }
    .trim();
    s.to_lowercase().ends_with(".exe").then(|| s.to_string())
}

/// Имя из «Приложений и возможностей» без разрядности и версии:
/// «7-Zip 23.01 (x64)» → «7-Zip»; «Telegram Desktop» - как есть.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn clean_app_name(name: &str) -> String {
    let mut s = name.trim().to_string();
    while s.ends_with(')') {
        match s.rfind('(') {
            Some(i) => s = s[..i].trim_end().to_string(),
            None => break,
        }
    }
    let version = |w: &str| {
        let w = w.trim_start_matches(['v', 'V']);
        w.chars().any(|c| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_digit() || c == '.')
    };
    let mut words: Vec<&str> = s.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|w| version(w) || w.eq_ignore_ascii_case("version")) {
        words.pop();
    }
    words.join(" ")
}

/// Служебные ярлыки (удаление, справка, сайт) и наши же «… (proxy)» - не
/// программы, которые стоит добавлять.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_service_shortcut(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with("(proxy)")
        || [
            "uninstall", "удалить", "удаление", "readme", "read me", "help", "справка",
            "documentation", "license", "website", "release notes", "what's new",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// Подходящие по имени ярлыки с оценкой - лучшие сначала, не больше 12.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn scored_shortcuts<T: Clone>(items: &[(String, T)], needles: &[String]) -> Vec<(u32, String, T)> {
    let mut found: Vec<(u32, &(String, T))> = items
        .iter()
        .filter(|(name, _)| !is_service_shortcut(name))
        .filter_map(|s| Some((match_score(&s.0, needles)?, s)))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1 .0.len().cmp(&b.1 .0.len())));
    found.into_iter().take(12).map(|(score, s)| (score, s.0.clone(), s.1.clone())).collect()
}

/// Подходящие по имени ярлыки - лучшие сначала, не больше 12.
#[cfg(test)]
fn rank_shortcuts<T: Clone>(items: &[(String, T)], query: &str) -> Vec<(String, T)> {
    scored_shortcuts(items, &needles(query)).into_iter().map(|(_, n, t)| (n, t)).collect()
}

/// Программа, которую запускает ярлык: существующий .exe, не системная
/// утилита, не деинсталлятор и не версионная папка Store (WindowsApps -
/// путь меняется с каждым обновлением). Squirrel-приложения (Discord,
/// Slack…) запускаются через Update.exe --processStart X.exe - берём X.exe.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn shortcut_app(target: &str, args: &str, system_root: &str) -> Option<String> {
    let path = std::path::Path::new(target);
    let file = path.file_name()?.to_string_lossy().to_lowercase();
    if !file.ends_with(".exe") || file.starts_with("unins") || file.contains("uninstall") {
        return None;
    }
    let lower = target.to_lowercase();
    if lower.starts_with(&format!("{}\\", system_root.trim_end_matches('\\').to_lowercase()))
        || lower.contains("\\windowsapps\\")
    {
        return None;
    }
    let exe = if file == "update.exe" {
        squirrel_app(path, args)?
    } else {
        path.to_path_buf()
    };
    exe.is_file().then(|| exe.to_string_lossy().to_string())
}

/// Squirrel: «Update.exe --processStart X.exe» → постоянная заглушка X.exe
/// рядом с Update.exe (переживает обновления), иначе X.exe в новейшей app-*.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn squirrel_app(update: &std::path::Path, args: &str) -> Option<PathBuf> {
    let mut tokens = args.split_whitespace();
    tokens.find(|t| t.eq_ignore_ascii_case("--processStart"))?;
    let name = tokens.next()?.trim_matches('"');
    let root = update.parent()?;
    let stub = root.join(name);
    if stub.is_file() {
        return Some(stub);
    }
    let mut versions: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let dir = e.file_name().to_string_lossy().to_string();
            let version = dir.strip_prefix("app-")?;
            let key = version.split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect();
            Some((key, e.path().join(name)))
        })
        .filter(|(_, exe)| exe.is_file())
        .collect();
    versions.sort();
    versions.pop().map(|(_, exe)| exe)
}

#[cfg(test)]
mod search_tests {
    use super::*;

    /// Ожидание закрытия при «Перезапустить» проверяет только свои PID:
    /// живой (сам тест) находится, несуществующий - нет.
    #[cfg(target_os = "windows")]
    #[test]
    fn alive_pids_checks_only_given_pids() {
        let me = std::process::id();
        let gone = u32::MAX - 7;
        assert_eq!(alive_pids(&[me, gone]), vec![me]);
        assert!(alive_pids(&[]).is_empty());
    }

    /// Открытый Claude Desktop: когда предлагать перезапуск, а когда просто
    /// вывести окно вперёд.
    #[test]
    fn claude_around_bridge_rules() {
        assert!(claude_goes_around(Some((3, 5)), || panic!("не нужно")), "есть прямые соединения");
        assert!(!claude_goes_around(Some((0, 2)), || panic!("не нужно")), "идёт через мост");
        assert!(claude_goes_around(Some((0, 0)), || false), "тихо и без политики - открыт без флага");
        assert!(!claude_goes_around(Some((0, 0)), || true), "тихо, прокси задан политикой");
        assert!(!claude_goes_around(None, || true));
    }

    #[test]
    fn gemini_runs_without_proxy_switch() {
        assert!(rejects_proxy_switch(r"C:\Users\u\AppData\Local\Google\Gemini\Gemini.exe"));
        assert!(rejects_proxy_switch(r"C:\Users\u\AppData\Local\Google\Gemini\app-1.16.0\Gemini.exe"));
        assert!(rejects_proxy_switch("C:/Users/u/AppData/Local/Google/Gemini/GeminiAppLauncher.exe"));
        assert!(!rejects_proxy_switch(r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert!(!rejects_proxy_switch(r"C:\Tools\Gemini.exe"));
    }

    /// Оба флага WebRTC и в аргументах, и в строке для ярлыков.
    #[test]
    fn webrtc_flags_for_browsers_and_bare_chromium() {
        assert_eq!(WEBRTC_GUARD, WEBRTC_FLAGS.join(" "));
        assert!(WEBRTC_FLAGS.iter().any(|f| f.starts_with("--webrtc-ip-handling-policy=")));
        assert!(WEBRTC_FLAGS.iter().any(|f| f.starts_with("--force-webrtc-ip-handling-policy=")));
        assert!(WEBRTC_FLAGS.iter().all(|f| f.ends_with("=disable_non_proxied_udp")));
    }

    /// Codex по умолчанию целиком через прокси - и через прокси OpenAI, а не
    /// через строгий вход Claude.
    #[test]
    fn codex_goes_fully_through_the_openai_proxy() {
        let presets = builtin_presets();
        let codex = presets.iter().find(|p| p.id == "codex").unwrap();
        let vscode = presets.iter().find(|p| p.id == "vscode").unwrap();
        assert!(full_proxy_of(codex), "Codex - весь трафик через прокси");
        assert!(!full_proxy_of(vscode), "редактор - только AI-сайты");
        let mut off = codex.clone();
        off.full_proxy = Some(false);
        assert!(!full_proxy_of(&off), "выбор пользователя главнее");
        assert_eq!(service_group_of(codex), Some("openai"));
        assert_eq!(service_group_of(vscode), None);

        let mut s = crate::settings::Settings::default();
        assert_eq!(group_pin_port("openai", &s, 3), Some(crate::tasks::PIN_PORT_BASE), "без назначения - основной");
        s.proxy_assignments.insert("openai".into(), 2);
        assert_eq!(group_pin_port("openai", &s, 3), Some(crate::tasks::PIN_PORT_BASE + 2));
        assert_eq!(group_pin_port("openai", &s, 2), None, "назначение вне пула");
        assert_eq!(group_pin_port("openai", &crate::settings::Settings::default(), 0), None, "пул пуст");
    }

    #[test]
    fn antigravity_routes_only_its_addresses() {
        let presets = builtin_presets();
        let ag = presets.iter().find(|p| p.id == "antigravity").unwrap();
        // Как VS Code: не «весь трафик», своей группы полного прокси нет -
        // через прокси идут только адреса сервиса из tasks::SERVICE_GROUPS.
        assert!(!full_proxy_of(ag), "Antigravity - только нужные адреса через прокси");
        assert_eq!(service_group_of(ag), None);
        // Назначение прокси для Antigravity отдельно от Gemini: своя группа.
        let group = crate::tasks::SERVICE_GROUPS.iter().find(|(k, _)| *k == "antigravity");
        let (_, domains) = group.expect("группа antigravity есть в SERVICE_GROUPS");
        assert!(domains.contains(&"cloudcode-pa.googleapis.com"));
        assert!(domains.contains(&"aicode.googleapis.com"));
    }

    #[test]
    fn cursor_and_windsurf_launch_like_vscode() {
        let presets = builtin_presets();
        for id in [CURSOR_ID, WINDSURF_ID] {
            let p = presets.iter().find(|p| p.id == id).expect("пресет есть в списке");
            assert!(p.builtin && !p.enabled && !p.hidden);
            assert_eq!(p.kind, LaunchKind::ExeFlag, "запуск с флагом прокси, как у VS Code");
            // Редактор - только адреса сервиса через прокси, своей группы полного прокси нет.
            assert!(!full_proxy_of(p));
            assert_eq!(service_group_of(p), None);
            assert!(p.process_names.iter().any(|n| n.starts_with("node")), "агент в терминале - node");
            assert!(only_when_found(p));
        }
        let cursor = presets.iter().find(|p| p.id == CURSOR_ID).unwrap();
        assert_eq!(cursor.name, "Cursor");
        let windsurf = presets.iter().find(|p| p.id == WINDSURF_ID).unwrap();
        // Оба имени процесса: прежний Windsurf и переименованный Devin.
        let names: Vec<String> = windsurf.process_names.iter().map(|n| n.to_lowercase()).collect();
        assert!(names.iter().any(|n| n.starts_with("devin")) && names.iter().any(|n| n.starts_with("windsurf")));
    }

    #[test]
    fn windsurf_row_named_as_installed() {
        assert_eq!(windsurf_name(Some(Path::new(r"C:\Programs\Windsurf\Windsurf.exe"))), "Windsurf");
        assert_eq!(windsurf_name(Some(Path::new("/Applications/Windsurf.app"))), "Windsurf");
        assert_eq!(windsurf_name(Some(Path::new(r"C:\Programs\Windsurf\Devin.exe"))), "Devin Desktop");
        assert_eq!(windsurf_name(Some(Path::new("/Applications/Devin.app"))), "Devin Desktop");
        assert_eq!(windsurf_name(None), "Devin Desktop");
    }

    /// Строка только у тех, у кого программа стоит: все встроенные, кроме
    /// Claude Desktop (главная программа, в его строке есть установка).
    #[test]
    fn builtins_only_when_found_except_claude() {
        let presets = builtin_presets();
        for p in &presets {
            assert_eq!(only_when_found(p), p.id != crate::claude_desktop::PROFILE_ID, "{}", p.id);
        }
        for id in ["vscode", "codex", "antigravity", CURSOR_ID, WINDSURF_ID, TELEGRAM_ID] {
            assert!(presets.iter().any(|p| p.id == id), "{id} - встроенный пресет");
        }
        let mut own = presets[0].clone();
        own.id = "custom-1".into();
        own.builtin = false;
        own.kind = LaunchKind::Custom;
        assert!(!only_when_found(&own), "своё приложение - как было");
    }

    fn profile(id: &str, builtin: bool, exe: Option<String>) -> AppProfile {
        AppProfile {
            id: id.into(),
            name: id.into(),
            kind: if builtin { LaunchKind::ExeFlag } else { LaunchKind::Custom },
            exe_path: exe,
            app_id: None,
            process_names: Vec::new(),
            enabled: true,
            builtin,
            hidden: false,
            proxy: Some(1),
            full_proxy: None,
            no_proxy: false,
        }
    }

    /// В интерфейс не попадает встроенная, чьей программы нет - и Claude
    /// Desktop тоже (строк «Не установлен» нет). Свои приложения видны и без
    /// программы: их человек добавил сам.
    #[test]
    fn missing_builtin_hidden_from_ui_own_stays() {
        let here = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let gone = if cfg!(windows) { r"C:\nowhere-clod\Editor.exe" } else { "/nowhere-clod/Editor.app" };
        // Ид без своего поиска на диске: «стоит ли» решает только сохранённый путь.
        let installed = profile("test-editor", true, Some(here));
        let missing = profile("test-gone", true, Some(gone.into()));
        let no_path = profile("test-none", true, None);
        let own_gone = profile("custom-7", false, Some(gone.into()));

        assert!(shown(&installed, true));
        assert!(!shown(&missing, false));
        assert!(shown(&own_gone, false));
        let mut claude = profile(crate::claude_desktop::PROFILE_ID, true, None);
        claude.name = "Claude Desktop".into();
        assert!(!shown(&claude, false), "Claude Desktop без программы - тоже нет строки");

        let all = vec![installed, missing, no_path, own_gone];
        let want = ["test-editor", "custom-7"];
        let st = statuses(&all);
        assert_eq!(st.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), want);
        assert!(st[0].installed && !st[1].installed);
        let visible = shown_profiles(all.clone());
        assert_eq!(visible.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), want);
        // Сам профиль не трогается: выбор человека остаётся в настройках.
        assert!(all[1].enabled && all[1].proxy == Some(1));
    }

    /// Выбрать найденную программу - один путь для мастера и «Добавить»:
    /// строка в списке; программы, которые открываются через прокси, ещё и
    /// включены. Убрать - снова только найдена. Своя убирается насовсем.
    #[test]
    fn choose_and_unchoose_builtin() {
        let here = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let gone = if cfg!(windows) { r"C:\nowhere-clod\Editor.exe" } else { "/nowhere-clod/Editor.app" };
        let found = |id: &str| {
            let mut p = profile(id, true, Some(here.clone()));
            p.enabled = false;
            p.hidden = true;
            p.proxy = None;
            p
        };
        let mut missing = profile("test-gone", true, Some(gone.into()));
        missing.hidden = true;
        let mut list = vec![
            found("test-editor"),
            found(TELEGRAM_ID),
            found(crate::claude_desktop::PROFILE_ID),
            missing,
            profile("custom-1", false, Some(gone.into())),
        ];
        add_builtin(&mut list, "test-editor").unwrap();
        assert!(!list[0].hidden && list[0].enabled);
        choose(&mut list, TELEGRAM_ID).unwrap();
        choose(&mut list, crate::claude_desktop::PROFILE_ID).unwrap();
        assert!(!list[1].hidden && !list[1].enabled, "Telegram подключают в нём самом");
        assert!(!list[2].hidden && !list[2].enabled, "Claude Desktop - политикой");
        assert!(add_builtin(&mut list, "test-gone").is_err(), "программы нет на компьютере");
        assert!(list[3].hidden);
        assert!(add_builtin(&mut list, "custom-1").is_err(), "своё добавляют поиском");
        assert!(add_builtin(&mut list, "nope").is_err());

        unchoose(&mut list, "test-editor");
        assert!(list[0].hidden && !list[0].enabled, "снова в «Есть на компьютере»");
        unchoose(&mut list, "custom-1");
        assert!(list.iter().all(|p| p.id != "custom-1"));

        // Та же программа уже в списке своей строкой (добавили поиском):
        // второй строки нет, встроенная остаётся найденной.
        let mut list = vec![found("test-editor"), profile("custom-2", false, Some(here.clone()))];
        add_builtin(&mut list, "test-editor").unwrap();
        assert!(list[0].hidden && !list[0].enabled);
        list[1].hidden = true;
        add_builtin(&mut list, "test-editor").unwrap();
        assert!(!list[0].hidden, "своя строка убрана - встроенная добавляется");
    }

    /// Переход 1.1.0: прячутся только встроенные видимые строки без следов.
    #[test]
    fn hide_unchosen_touches_only_visible_builtins() {
        let here = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let mut list = vec![profile("vscode", true, Some(here.clone())), profile("custom-1", false, None)];
        list[0].enabled = false;
        list[0].proxy = None;
        assert!(hide_unchosen(&mut list, &|_| false));
        assert!(list[0].hidden && !list[1].hidden);
        assert!(!hide_unchosen(&mut list, &|_| false), "второй раз менять нечего");
    }

    /// Telegram из Microsoft Store: exe в папке пакета - по манифесту, без
    /// него (повреждён, не читается) - в корне пакета.
    #[cfg(target_os = "windows")]
    #[test]
    fn telegram_exe_in_store_package() {
        let root = Path::new(r"C:\Program Files\WindowsApps\TelegramMessengerLLP.TelegramDesktop_6.3.4.0_x64__t4vj0pshhgkwm");
        let xml = r#"<Package><Applications>
            <Application Id="Telegram.TelegramDesktop.Store" Executable="Telegram.exe" EntryPoint="Windows.FullTrustApplication">
            </Application></Applications></Package>"#;
        assert_eq!(telegram_in_store_package(root, Some(xml)), root.join("Telegram.exe"));
        let nested = xml.replace(r#"Executable="Telegram.exe""#, r#"Executable="app\Telegram.exe""#);
        assert_eq!(telegram_in_store_package(root, Some(&nested)), root.join(r"app\Telegram.exe"));
        assert_eq!(telegram_in_store_package(root, None), root.join("Telegram.exe"));
        assert!(TELEGRAM_STORE_PACKAGE.starts_with("TelegramMessengerLLP."));
    }

    #[test]
    fn same_path_as_the_os_sees_it() {
        assert!(same_path("D:\\Telegram Desktop\\Telegram.exe", "D:\\Telegram Desktop\\Telegram.exe"));
        assert!(!same_path("D:\\Telegram Desktop\\Telegram.exe", "D:\\Telegram Desktop\\Updater.exe"));
        // Путь VS Code в настройках - со смешанными слэшами.
        assert_eq!(
            same_path(
                "C:\\Users\\u\\AppData\\Local\\Programs/Microsoft VS Code/Code.exe",
                "c:\\users\\u\\appdata\\local\\programs\\microsoft vs code\\code.exe"
            ),
            cfg!(windows)
        );
        assert_eq!(same_path("D:\\Мессенджеры\\Telegram.exe", "d:\\мессенджеры\\telegram.exe"), cfg!(windows));
    }

    #[test]
    fn telegram_from_link_handler_command() {
        assert_eq!(
            link_handler_exe("\"D:\\Telegram Desktop\\Telegram.exe\"  -- \"%1\""),
            Some(PathBuf::from("D:\\Telegram Desktop\\Telegram.exe"))
        );
        assert_eq!(
            link_handler_exe("C:\\Apps\\TG\\telegram.EXE -- %1"),
            Some(PathBuf::from("C:\\Apps\\TG\\telegram.EXE"))
        );
        assert_eq!(link_handler_exe(""), None);
        // Обработчиком бывает копия Telegram (второй аккаунт) или другая
        // программа: путь отдаём, но основным Telegram считаем только Telegram.exe.
        let copy = link_handler_exe("\"E:\\Telegram\\Second Acc\\Vtoroy-Acc.exe\"  -- \"%1\"").unwrap();
        assert_eq!(copy, PathBuf::from("E:\\Telegram\\Second Acc\\Vtoroy-Acc.exe"));
        assert!(!is_telegram_exe_name(&copy));
        assert!(is_telegram_exe_name(Path::new("D:\\Telegram Desktop\\Telegram.exe")));
        assert!(is_telegram_exe_name(Path::new("C:\\Apps\\TG\\telegram.EXE")));
    }

    #[test]
    fn apps_and_features_entries() {
        assert_eq!(icon_exe("\"D:\\Telegram Desktop\\Telegram.exe\",0").as_deref(), Some("D:\\Telegram Desktop\\Telegram.exe"));
        assert_eq!(icon_exe("C:\\Program Files\\7-Zip\\7zFM.exe,1").as_deref(), Some("C:\\Program Files\\7-Zip\\7zFM.exe"));
        assert_eq!(icon_exe("C:\\Apps\\a,b\\App.exe").as_deref(), Some("C:\\Apps\\a,b\\App.exe"), "запятая в пути - не номер иконки");
        assert_eq!(icon_exe("C:\\Program Files\\App\\app.ico"), None);
        assert_eq!(icon_exe(""), None);
        assert_eq!(clean_app_name("Telegram Desktop"), "Telegram Desktop");
        assert_eq!(clean_app_name("7-Zip 23.01 (x64)"), "7-Zip");
        assert_eq!(clean_app_name("Notepad++ (64-bit x64)"), "Notepad++");
        assert_eq!(clean_app_name("Mozilla Firefox (x64 ru)"), "Mozilla Firefox");
        assert_eq!(clean_app_name("Telegram Desktop version 5.6.3"), "Telegram Desktop");
        assert_eq!(clean_app_name("Python 3.12.1"), "Python");
        assert_eq!(clean_app_name("Office 365"), "Office", "версия-число в конце уходит");
        assert_eq!(clean_app_name("1Password"), "1Password");
    }

    #[test]
    fn ranks_start_menu_shortcuts() {
        let s = |n: &str| (n.to_string(), format!("C:\\Start\\{n}.lnk"));
        let shortcuts = vec![
            s("Telegram"),
            s("Uninstall Telegram"),
            s("Удалить Telegram"),
            s("Google Chrome"),
            s("Visual Studio Code"),
            s("VS Code (proxy)"),
            s("WebTelegram"),
        ];
        let names = |q: &str| rank_shortcuts(&shortcuts, q).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(names("телег"), vec!["Telegram", "WebTelegram"]);
        // Свой ярлык Clod Helper «… (proxy)» - не программа для добавления.
        assert_eq!(names("vs"), vec!["Visual Studio Code"]);
        assert_eq!(names("vsc"), vec!["Visual Studio Code"]);
        assert_eq!(names("хром"), vec!["Google Chrome"], "транслит: hrom внутри chrome");
        assert_eq!(names("chr"), vec!["Google Chrome"]);
    }

    #[test]
    fn shortcut_targets_are_real_programs() {
        let dir = std::env::temp_dir().join(format!("clod-squirrel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app-1.0.9").join("sub")).unwrap();
        std::fs::create_dir_all(dir.join("app-1.0.10")).unwrap();
        std::fs::write(dir.join("Update.exe"), b"").unwrap();
        std::fs::write(dir.join("app-1.0.9").join("Discord.exe"), b"").unwrap();
        std::fs::write(dir.join("app-1.0.10").join("Discord.exe"), b"").unwrap();
        std::fs::write(dir.join("unins000.exe"), b"").unwrap();
        let update = dir.join("Update.exe").to_string_lossy().to_string();
        let root = "C:\\Windows";
        // Новейшая app-* по номеру версии (1.0.10 > 1.0.9), не по алфавиту.
        assert_eq!(
            shortcut_app(&update, "--processStart Discord.exe", root),
            Some(dir.join("app-1.0.10").join("Discord.exe").to_string_lossy().to_string())
        );
        // Постоянная заглушка рядом с Update.exe важнее версионной папки.
        std::fs::write(dir.join("Discord.exe"), b"").unwrap();
        assert_eq!(
            shortcut_app(&update, "--processStart \"Discord.exe\"", root),
            Some(dir.join("Discord.exe").to_string_lossy().to_string())
        );
        assert_eq!(shortcut_app(&update, "", root), None);
        assert_eq!(shortcut_app(&dir.join("unins000.exe").to_string_lossy(), "", root), None);
        assert_eq!(shortcut_app("C:\\Windows\\System32\\cmd.exe", "", root), None);
        assert_eq!(
            shortcut_app("C:\\Program Files\\WindowsApps\\OpenAI.Codex_26.9_x64__2p2\\app\\ChatGPT.exe", "", root),
            None
        );
        assert_eq!(shortcut_app(&dir.join("readme.txt").to_string_lossy(), "", root), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ranks_and_filters_spotlight_results() {
        let out = "/Applications/Telegram.app   kMDItemDisplayName = Telegram\n\
                   /Users/u/Library/Backup/Clod Helper (telegram).app   kMDItemDisplayName = Clod Helper (telegram)\n\
                   /Applications/Foo.app/Contents/Helpers/Telegram Helper.app   kMDItemDisplayName = Telegram Helper\n\
                   /Applications/WebTelegram.app   kMDItemDisplayName = WebTelegram\n\
                   /System/Applications/Utilities/Terminal.app   kMDItemDisplayName = Терминал\n";
        let r = rank_found(out, "телег", "/Users/u");
        let names: Vec<&str> = r.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["Telegram", "WebTelegram"]);
        // WhatsApp на Mac - тихая строка: только на точный запрос.
        let wa = "/Applications/WhatsApp.app   kMDItemDisplayName = WhatsApp\n";
        assert!(rank_found(wa, "wh", "/Users/u").is_empty(), "две буквы - не показываем");
        let r = rank_found(wa, "вацап", "/Users/u");
        assert_eq!((r[0].name.as_str(), r[0].store.as_deref(), r[0].why.as_deref()), ("WhatsApp", Some("no"), Some("mac")));
        let r = rank_found(out, "терм", "/Users/u");
        assert_eq!(r[0].name, "Терминал");
        let vs = "/Applications/Visual Studio Code.app   kMDItemDisplayName = Visual Studio Code\n";
        assert_eq!(rank_found(vs, "vsc", "/Users/u")[0].name, "Visual Studio Code");
        assert_eq!(translit("хром"), "hrom");
    }

    /// Живой поиск на этой машине: cargo test live_search -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_search() {
        for q in ["телег", "vs", "vsc", "терм", "chat", "хром", "ватс"] {
            println!("{q} → {:?}", search_installed(q).iter().map(|f| (&f.name, &f.path)).collect::<Vec<_>>());
        }
        let probe = if cfg!(target_os = "windows") {
            search_installed("chrome").first().map(|f| f.path.clone()).unwrap_or_default()
        } else {
            "/System/Applications/Utilities/Terminal.app".to_string()
        };
        let icons = icons(&[probe]);
        println!("icon → {}", icons.values().next().map(|v| &v[..40]).unwrap_or("нет"));
    }
}

// ─── Иконки программ ────────────────────────────────────────────

#[cfg(target_os = "macos")]
const ICON_SCRIPT: &str = include_str!("../resources/app-icons.js");

/// Иконки программ как data-URL PNG (для подсказок поиска и строк
/// приложений). Кэш в памяти и на диске: иконка не меняется, пока не
/// обновится программа - ключ включает дату её файла.
pub fn icons(paths: &[String]) -> std::collections::HashMap<String, String> {
    use base64::Engine;
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let b64 = base64::engine::general_purpose::STANDARD;

    // Дисковый кэш (…/ru.iimperium.clodhelper/icons): ключ - путь и дата
    // файла программы (Info.plist бандла / сам exe).
    let disk_dir = dirs::cache_dir().map(|d| d.join("ru.iimperium.clodhelper").join(ICON_CACHE_DIR));
    let disk_key = |p: &str| -> Option<PathBuf> {
        let m = std::fs::metadata(icon_stamp(p))
            .and_then(|m| m.modified())
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (p, m).hash(&mut h);
        Some(disk_dir.as_ref()?.join(format!("{:016x}.png", h.finish())))
    };
    if let Ok(mut c) = cache.lock() {
        for p in paths {
            if c.contains_key(p) {
                continue;
            }
            if let Some(bytes) = disk_key(p).and_then(|f| std::fs::read(f).ok()) {
                c.insert(p.clone(), format!("data:image/png;base64,{}", b64.encode(bytes)));
            }
        }
    }

    let unknown: Vec<&String> = {
        let c = cache.lock().unwrap_or_else(|e| e.into_inner());
        paths.iter().filter(|p| !c.contains_key(*p)).collect()
    };
    let missing: Vec<&String> = unknown.into_iter().filter(|p| has_icon(p)).take(24).collect();
    if !missing.is_empty() {
        let found = extract_icons(&missing);
        if let Ok(mut c) = cache.lock() {
            for (k, v) in found {
                if let (Some(f), Ok(bytes)) = (disk_key(&k), b64.decode(&v)) {
                    if let Some(dir) = f.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&f, bytes);
                }
                c.insert(k, format!("data:image/png;base64,{v}"));
            }
        }
    }
    let c = cache.lock().unwrap_or_else(|e| e.into_inner());
    paths
        .iter()
        .filter_map(|p| c.get(p).map(|v| (p.clone(), v.clone())))
        .collect()
}

/// Папка дискового кэша иконок (на Windows - новые 64 px вместо прежних 32).
#[cfg(not(target_os = "windows"))]
const ICON_CACHE_DIR: &str = "icons";
#[cfg(target_os = "windows")]
const ICON_CACHE_DIR: &str = "icons64-v3";

/// Файл, по дате которого видно, что программа обновилась.
#[cfg(target_os = "macos")]
fn icon_stamp(p: &str) -> PathBuf {
    std::path::Path::new(p).join("Contents/Info.plist")
}
#[cfg(target_os = "linux")]
fn icon_stamp(p: &str) -> PathBuf {
    PathBuf::from(p)
}
#[cfg(target_os = "windows")]
fn icon_stamp(p: &str) -> PathBuf {
    match msix_root(p) {
        Some((root, _)) => root.join("AppxManifest.xml"),
        None => PathBuf::from(p),
    }
}

/// У пути есть иконка программы: бандл .app (macOS) / файл .exe или
/// приложение Store по AppUserModelId «Семейство!Приложение» (Windows).
fn has_icon(p: &str) -> bool {
    #[cfg(target_os = "windows")]
    if msix_root(p).is_some() {
        return true;
    }
    // Linux: у программ нет расширения - иконку ищем по ярлыку меню.
    if cfg!(target_os = "linux") {
        return std::path::Path::new(p).is_file();
    }
    let ext = if cfg!(target_os = "windows") { ".exe" } else { ".app" };
    p.to_ascii_lowercase().ends_with(ext) && std::path::Path::new(p).exists()
}

/// Пакет Store, к которому относится путь: AppUserModelId «Семейство!Id»
/// или exe внутри папки пакета (рядом выше лежит AppxManifest.xml).
/// Возвращает корень пакета и Id приложения (если известен).
#[cfg(target_os = "windows")]
fn msix_root(p: &str) -> Option<(PathBuf, Option<String>)> {
    if let Some((family, app)) = p.split_once('!') {
        if !p.contains(['\\', '/']) {
            // Папка - из уже собранного списка поиска: без прохода по реестру.
            let root = crate::store_apps::cached_root(p).or_else(|| appx_install_location(family))?;
            return Some((root, Some(app.to_string())));
        }
    }
    let path = std::path::Path::new(p);
    if !p.to_ascii_lowercase().contains("windowsapps") {
        return None;
    }
    path.ancestors()
        .skip(1)
        .take(4)
        .find(|d| d.join("AppxManifest.xml").exists())
        .map(|d| (d.to_path_buf(), None))
}

/// Логотип приложения Store (PNG из пакета): у Claude, Codex и других
/// MSIX иконка в exe - заглушка, настоящая лежит в Assets пакета.
#[cfg(target_os = "windows")]
fn msix_logo(p: &str) -> Option<Vec<u8>> {
    let (root, app) = msix_root(p)?;
    let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).ok()?;
    let block = app
        .as_deref()
        .and_then(|id| {
            xml.split("<Application ")
                .skip(1)
                .find(|b| b.split('>').next().is_some_and(|tag| tag.contains(&format!("Id=\"{id}\""))))
        })
        .or_else(|| xml.split("<Application ").nth(1))
        .unwrap_or(&xml);
    let attr = |name: &str| -> Option<String> {
        let start = block.find(&format!("{name}=\""))? + name.len() + 2;
        Some(block[start..].split('"').next()?.to_string())
    };
    let rel = attr("Square44x44Logo")
        .or_else(|| attr("Square150x150Logo"))
        .or_else(|| Some(xml.split("<Logo>").nth(1)?.split("</Logo>").next()?.trim().to_string()))?;
    best_logo_variant(&root.join(rel.replace('/', "\\")))
}

/// Лучший вариант ресурса MSIX для иконки 64 px.
#[cfg(target_os = "windows")]
fn best_logo_variant(base: &std::path::Path) -> Option<Vec<u8>> {
    let dir = base.parent()?;
    let stem = base.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let mut best: Option<(u32, PathBuf)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        let Some(score) = logo_score(&name, &stem) else { continue };
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, e.path()));
        }
    }
    std::fs::read(best?.1).ok()
}

/// Оценка файла логотипа (больше - лучше): самый маленький
/// «targetsize-N» от 64 (без цветной подложки - лучше), затем scale-200,
/// затем другие scale, затем мелкие targetsize. Огромный 256 px не нужен:
/// это лишние килобайты в каждом ответе поиска. None - не этот ресурс.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn logo_score(name: &str, stem: &str) -> Option<u32> {
    if !name.ends_with(".png") || !(name == format!("{stem}.png") || name.starts_with(&format!("{stem}."))) {
        return None;
    }
    // Светлая тема (lightunplated) - тёмный глиф, на нашем фоне не виден.
    if name.contains("lightunplated") || name.contains("contrast-") {
        return None;
    }
    let num = |key: &str| -> u32 {
        name.split(key)
            .nth(1)
            .map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    let unplated = name.contains("altform-unplated");
    Some(if name.contains("targetsize-") {
        let n = num("targetsize-").min(2048);
        match (n >= 64, unplated) {
            (true, true) => 9000 - n,
            (true, false) => 6000 - n,
            (false, true) => 2000 + n,
            (false, false) => 1500 + n,
        }
    } else if name.contains("scale-") {
        match num("scale-") {
            200 => 4000,
            n => 3000 + n.min(400),
        }
    } else {
        1
    })
}

/// Linux: значок из ярлыка программы в меню (тема hicolor или pixmaps,
/// только PNG): по пути - base64.
#[cfg(target_os = "linux")]
fn extract_icons(paths: &[&String]) -> std::collections::HashMap<String, String> {
    use base64::Engine;
    paths
        .iter()
        .filter_map(|p| {
            let icon = crate::linux::entry_for_program(p)?.icon?;
            let png = std::fs::read(crate::linux::find_icon(&icon)?).ok()?;
            Some((p.to_string(), base64::engine::general_purpose::STANDARD.encode(png)))
        })
        .collect()
}

/// macOS: PNG 64×64 иконок бандлов (JXA, NSWorkspace): путь → base64.
#[cfg(target_os = "macos")]
fn extract_icons(paths: &[&String]) -> std::collections::HashMap<String, String> {
    use std::io::Write;
    let child = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-"])
        .args(paths.iter().map(|p| p.as_str()))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return Default::default() };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(ICON_SCRIPT.as_bytes());
    }
    child
        .wait_with_output()
        .ok()
        .and_then(|out| serde_json::from_slice(&out.stdout).ok())
        .unwrap_or_default()
}

/// Windows: иконка из ресурсов exe, 64×64 в PNG - нативно, миллисекунды.
#[cfg(target_os = "windows")]
fn extract_icons(paths: &[&String]) -> std::collections::HashMap<String, String> {
    use base64::Engine;
    paths
        .iter()
        .filter_map(|p| {
            let png = msix_logo(p).or_else(|| crate::win::exe_icon_png(p, 64))?;
            Some((p.to_string(), base64::engine::general_purpose::STANDARD.encode(png)))
        })
        .collect()
}

#[cfg(test)]
mod store_search_smoke {
    /// Только чтение: убранный ChatGPT Codex (Store) находится поиском.
    #[test]
    #[ignore = "смотрит настоящие настройки и установленные программы"]
    fn hidden_store_app_is_found() {
        let hidden: Vec<(String, String)> = crate::settings::load_with_presets()
            .app_profiles
            .into_iter()
            .filter(|p| p.hidden)
            .filter_map(|p| Some((super::profile_file(&p).or_else(|| super::profile_store_id(&p))?, p)))
            .map(|(path, p)| (p.name, path))
            .collect();
        for q in ["chatg", "codex", "чатгпт"] {
            let found = super::search_with_hidden(q, &hidden);
            eprintln!("{q}: {:?}", found.iter().map(|f| (&f.name, &f.path)).collect::<Vec<_>>());
        }
    }
}

//// Программы из магазина Windows: строка по AppID, номера своих строк.
#[cfg(test)]
mod store_row_tests {
    use super::*;
    use crate::store_apps::{Route, StoreItem, Why};

    fn row(id: &str, builtin: bool, hidden: bool) -> AppProfile {
        AppProfile {
            id: id.into(),
            name: id.into(),
            kind: if builtin { LaunchKind::Msix } else { LaunchKind::Custom },
            exe_path: None,
            app_id: None,
            process_names: Vec::new(),
            enabled: false,
            builtin,
            hidden,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        }
    }

    const WA: &str = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App";

    fn whatsapp(route: Route) -> StoreItem {
        StoreItem::new("WhatsApp", WA, route, "WhatsApp.Root.exe")
    }

    #[test]
    fn custom_ids_never_repeat_a_living_row() {
        assert_eq!(next_custom_id(&[]), "custom-1");
        // Строку custom-1 удалили: осталась одна custom-2. По числу строк
        // новая стала бы custom-2 - второй строкой с тем же номером.
        let list = vec![row("vscode", true, false), row("custom-2", false, false)];
        assert_eq!(next_custom_id(&list), "custom-3");
        let list = vec![row("custom-9", false, false), row("custom-x", false, false), row("custom-10", false, false)];
        assert_eq!(next_custom_id(&list), "custom-11");
    }

    #[test]
    fn whatsapp_becomes_a_store_row_once() {
        let mut list = vec![row("vscode", true, false), row("custom-1", false, false)];
        let id = add_store(&mut list, "WhatsApp", WA, Some(&whatsapp(Route::WebView { calls_direct: true }))).unwrap();
        assert_eq!(id, "custom-2");
        let p = list.iter().find(|p| p.id == id).unwrap();
        assert_eq!(p.kind, LaunchKind::Msix);
        assert!(!p.builtin && !p.hidden && p.enabled);
        assert_eq!(p.app_id.as_deref(), Some(WA));
        assert_eq!(p.process_names, ["WhatsApp.Root.exe"]);
        assert_eq!(p.exe_path, None);
        assert!(crate::store_apps::is_store_row(p));
        assert!(full_proxy_of(p), "своя программа - целиком через прокси");
        // Второй раз - та же строка.
        assert_eq!(add_store(&mut list, "", WA, Some(&whatsapp(Route::WebView { calls_direct: true }))).unwrap(), id);
        assert_eq!(list.len(), 3);
    }

    #[test]
    fn store_apps_that_cannot_go_through_proxy_are_refused() {
        let mut list = Vec::new();
        let calc = StoreItem::new(
            "Калькулятор",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            Route::Unsupported(Why::Container),
            "CalculatorApp.exe",
        );
        assert_eq!(add_store(&mut list, "Калькулятор", &calc.aumid.clone(), Some(&calc)).unwrap_err(), STORE_UNSUPPORTED);
        assert_eq!(add_store(&mut list, "WhatsApp", WA, None).unwrap_err(), "Программа не найдена на компьютере");
        assert_eq!(add_store(&mut list, "x", "C:\\x.exe", None).unwrap_err(), "Программа не найдена на компьютере");
        assert!(list.is_empty(), "ничего не добавлено");
    }

    #[test]
    fn builtin_package_returns_its_builtin_row() {
        let mut codex = row("codex", true, true);
        codex.app_id = Some("OpenAI.Codex_2p2nqsd0c76g0!App".into());
        let mut list = vec![codex, row("custom-1", false, false)];
        let id = add_store(&mut list, "ChatGPT", "OpenAI.Codex_2p2nqsd0c76g0!App", None).unwrap();
        assert_eq!(id, "codex", "своя строка Codex, не вторая");
        assert_eq!(list.len(), 2);
        let c = list.iter().find(|p| p.id == "codex").unwrap();
        assert!(!c.hidden && c.enabled, "убранная встроенная вернулась в список");
        // Telegram из магазина - его строка, без включения (подключается своим окном).
        let mut list = vec![row(TELEGRAM_ID, true, true)];
        assert_eq!(
            add_store(&mut list, "Telegram", "TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store", None)
                .unwrap(),
            TELEGRAM_ID
        );
        assert!(!list[0].hidden && !list[0].enabled);
    }

    fn found(name: &str, store: Option<&str>) -> FoundApp {
        let mut f = FoundApp::new(name.into(), format!("{name}!App"));
        f.store = store.map(Into::into);
        f
    }

    /// То, что можно добавить, - наверху; «пока нельзя» - не больше двух,
    /// внизу и только на точный запрос.
    #[test]
    fn muted_store_rows_never_crowd_the_suggestions() {
        let names = |v: Vec<FoundApp>| v.into_iter().map(|f| f.name).collect::<Vec<_>>();
        let cands = vec![
            (300, found("Калькулятор", Some("no"))),
            (200, found("Камера", Some("no"))),
            (200, found("Карты", Some("no"))),
            (200, found("Office Kaspersky", None)),
            (100, found("Skype", Some("ask"))),
        ];
        assert_eq!(names(pick_found(cands.clone(), "ка")), ["Office Kaspersky", "Skype"], "две буквы - без тихих строк");
        assert_eq!(names(pick_found(cands, "кал")), ["Office Kaspersky", "Skype", "Калькулятор", "Карты"]);
        let weak = vec![(100, found("Paint", Some("no"))), (150, found("Блокнот", Some("no")))];
        assert!(pick_found(weak, "pain").is_empty(), "совпало только внутри слова или по запасному ключу");
        let many: Vec<(u32, FoundApp)> =
            (0..8).map(|i| (300, found(&format!("App{i}"), None))).chain([(300, found("Calc", Some("no")))]).collect();
        let got = pick_found(many, "app");
        assert_eq!(got.len(), 6);
        assert_eq!(got.last().unwrap().name, "Calc", "тихая строка внизу, всего 6");
        let twice = vec![(300, found("WhatsApp", Some("ask"))), (200, found("WhatsApp", Some("ask")))];
        assert_eq!(pick_found(twice, "wha").len(), 1, "без повторов");
    }

    #[test]
    fn latin_keys_rank_below_names() {
        let n = needles("notepad");
        let keys = vec!["Notepad".to_string(), "WindowsNotepad".to_string()];
        assert_eq!(store_score("Блокнот", &keys, &n), Some(150), "по имени exe, но не выше 150");
        assert_eq!(store_score("Notepad", &keys, &n), Some(300));
        assert_eq!(store_score("Блокнот", &[], &n), None);
        assert_eq!(store_score("Блокнот", &keys, &needles("блок")), Some(300));
    }

    #[test]
    fn logo_is_the_smallest_good_size() {
        let s = |n: &str| logo_score(n, "applist");
        assert!(s("applist.targetsize-64_altform-unplated.png") > s("applist.targetsize-256_altform-unplated.png"));
        assert!(s("applist.targetsize-256_altform-unplated.png") > s("applist.targetsize-64.png"), "без подложки лучше");
        assert!(s("applist.targetsize-64.png") > s("applist.scale-200.png"));
        assert!(s("applist.scale-200.png") > s("applist.scale-400.png"));
        assert!(s("applist.scale-400.png") > s("applist.targetsize-48_altform-unplated.png"), "мелкий - только если нет другого");
        assert!(s("applist.targetsize-48_altform-unplated.png") > s("applist.png"));
        assert_eq!(s("applist.targetsize-64_altform-lightunplated.png"), None);
        assert_eq!(s("applist.scale-200_contrast-black.png"), None);
        assert_eq!(s("other.scale-200.png"), None);
        assert_eq!(s("applist.scale-200.jpg"), None);
    }

    #[test]
    fn engine_windows_are_found_through_the_tree() {
        let procs = vec![
            (10, None, "WhatsApp.Root.exe".to_string()),
            (11, Some(10), "msedgewebview2.exe".into()),
            (12, Some(11), "msedgewebview2.exe".into()),
            (13, Some(11), "conhost.exe".into()),
            (20, Some(99), "msedgewebview2.exe".into()),
        ];
        let mut got = descendants_named(&procs, &[10], "MSEdgeWebView2.exe");
        got.sort();
        assert_eq!(got, [11, 12], "чужой движок (20) не трогаем");
        assert!(descendants_named(&procs, &[30], "msedgewebview2.exe").is_empty());
    }
}

// Поиск exe без PowerShell (killswitch) и распознавание старых ярлыков.
#[cfg(test)]
mod native_lookup_tests {
    use super::*;

    #[test]
    fn finds_files_recursively_and_in_path_order() {
        let root = std::env::temp_dir().join(format!("clod-helper-find-test-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b").join("deep"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("node.exe"), b"").unwrap();
        std::fs::write(b.join("NODE.EXE"), b"").unwrap();
        std::fs::write(b.join("node.txt"), b"").unwrap();
        let found = find_in_dir(&root, "node.exe");
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|f| f.to_lowercase().ends_with("node.exe")));

        let path = std::env::join_paths([b.clone(), root.join("missing"), a.clone(), b.clone()]).unwrap();
        let hits = which_in(&path, "node.exe");
        if cfg!(target_os = "linux") {
            // Регистр в имени важен: NODE.EXE - другой файл.
            assert_eq!(hits.len(), 1, "повторы PATH не дублируются: {hits:?}");
            assert!(hits[0].starts_with(&*a.to_string_lossy()), "{hits:?}");
        } else {
            assert_eq!(hits.len(), 2, "повторы PATH не дублируются: {hits:?}");
            assert!(hits[0].starts_with(&*b.to_string_lossy()), "порядок PATH");
        }
        assert!(which_in(&path, "node.txt").is_empty(), "только .exe");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_claude_shortcut_is_recognized() {
        let link = |target: &str, args: &str| crate::lnk::Shortcut { target: target.into(), args: args.into() };
        assert!(is_legacy_claude_launcher(&link(
            r"C:\Windows\System32\conhost.exe",
            r#"--headless "C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe" -File "C:\Users\u\AppData\Local\ClaudeDesktopProxy\claude-desktop-launch.ps1" -Port 8890 -ShowError"#,
        )));
        assert!(is_legacy_claude_launcher(&link(
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            r#"-File "C:\x\claude-desktop-launch.ps1" -Port 8889"#,
        )));
        assert!(!is_legacy_claude_launcher(&link(r"C:\Clod Helper\clod-helper.exe", "--launch-claude-desktop")));
    }
}
