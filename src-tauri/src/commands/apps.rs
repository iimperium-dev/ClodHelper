//! Профили приложений: список, запуск, ярлыки, статус по соединениям.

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

// ─── App profiles (проксируемые приложения) ─────────────────────

/// Синхронная работа с настройками и детектом приложений (реестр, диск,
/// Store-пакеты - бывает секунды) - в отдельном потоке, а не на async-воркере:
/// иначе она подтормаживает остальные команды.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Профиль по id (с детектом приложений - не на async-воркере).
async fn profile_by_id(id: String) -> Result<AppProfile, String> {
    blocking(move || settings::load_with_presets().app_profiles.into_iter().find(|p| p.id == id))
        .await?
        .ok_or_else(|| "Профиль не найден".to_string())
}

/// Список профилей + их runtime-статус (найдено ли приложение, есть ли ярлык).
/// Внутри Get-AppxPackage (секунды!) - только spawn_blocking.
#[tauri::command]
pub async fn apps_list() -> Result<Vec<AppProfileStatus>, String> {
    tokio::task::spawn_blocking(|| {
        let s = settings::load_with_presets();
        apps::statuses(&s.app_profiles)
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Иконки программ (data-URL PNG) для подсказок и строк своих приложений.
#[tauri::command]
pub async fn apps_icons(paths: Vec<String>) -> Result<std::collections::HashMap<String, String>, String> {
    tokio::task::spawn_blocking(move || apps::icons(&paths))
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Поиск установленных программ по названию (Spotlight / меню «Пуск»).
#[tauri::command]
pub async fn apps_search(query: String) -> Result<Vec<apps::FoundApp>, String> {
    tokio::task::spawn_blocking(move || {
        // Убранные из списка (встроенные прячутся) - тоже находятся.
        let hidden: Vec<(String, String)> = settings::load_with_presets()
            .app_profiles
            .into_iter()
            .filter(|p| p.hidden)
            // Приложения из Store (Codex/ChatGPT) - по AppID: файла не видно.
            .filter_map(|p| Some((apps::profile_file(&p).or_else(|| apps::profile_store_id(&p))?, p)))
            .map(|(path, p)| (p.name, path))
            .collect();
        apps::search_with_hidden(&query, &hidden)
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Настройки приложения: свой прокси (None - «Авто») и «весь трафик».
/// Для Claude / Codex / Telegram прокси задаётся назначением сервиса (UI
/// вызывает proxy_assignments_set) - здесь только профиль.
#[tauri::command]
pub async fn apps_settings_set(
    id: String,
    proxy: Option<usize>,
    full_proxy: Option<bool>,
) -> Result<Vec<AppProfileStatus>, String> {
    blocking(move || -> Result<Vec<AppProfileStatus>, String> {
        let mut s = settings::load_with_presets();
        let p = s
            .app_profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| "Профиль не найден".to_string())?;
        p.proxy = proxy;
        p.full_proxy = full_proxy;
        let saved = settings::set_profiles(s.app_profiles)?;
        Ok(apps::statuses(&saved.app_profiles))
    })
    .await?
}

/// Раскладка «Приложений» (вид, папки, порядок) - JSON от UI.
#[tauri::command]
pub async fn apps_layout_get() -> Result<Option<serde_json::Value>, String> {
    blocking(|| settings::load().apps_layout).await
}

#[tauri::command]
pub async fn apps_layout_set(layout: serde_json::Value) -> Result<(), String> {
    blocking(move || {
        settings::with_settings(|s| {
            s.apps_layout = Some(layout);
            Ok(())
        })
        .map(|_| ())
    })
    .await?
}

/// Открыть в браузере страницу расширения, перехватившего прокси.
#[tauri::command]
pub async fn apps_open_extension(id: String, ext_id: String) -> Result<(), String> {
    let profile = profile_by_id(id).await?;
    if profile.exe_path.is_none() {
        return Err("Профиль не найден".into());
    }
    let path = profile.exe_path.clone().unwrap_or_default();
    #[cfg(not(target_os = "windows"))]
    return tokio::task::spawn_blocking(move || crate::browser_ext::open_extension_page(&path, &ext_id))
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    // Windows: адрес chrome://extensions передаётся exe браузера - так же,
    // как «Открыть», через мост (запущенный браузер просто откроет вкладку).
    #[cfg(target_os = "windows")]
    return tokio::task::spawn_blocking(move || {
        let url = crate::browser_ext::extension_page_url(&path, &ext_id)?;
        apps::open_in_browser(&profile, &url)
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
}

/// Через мост ли идёт каждое приложение - по живым соединениям. Только
/// строки, которые видит интерфейс (как apps_list): иначе «Кто использует
/// прокси» каждый раз видел бы незнакомый id и перечитывал список.
#[tauri::command]
pub async fn apps_traffic() -> Result<Vec<crate::traffic::AppTraffic>, String> {
    tokio::task::spawn_blocking(|| {
        let s = settings::load_with_presets();
        crate::traffic::snapshot(&apps::shown_profiles(s.app_profiles))
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Добавить кастомный профиль (пользователь указал exe).
#[tauri::command]
pub async fn apps_add_custom(
    name: String,
    exe_path: String,
) -> Result<Vec<AppProfileStatus>, String> {
    blocking(move || add_custom_blocking(name, exe_path)).await?
}

fn add_custom_blocking(name: String, exe_path: String) -> Result<Vec<AppProfileStatus>, String> {
    // macOS: WhatsApp пока не пустить через прокси - честно, без строки.
    if crate::store_apps::mac_unsupported(&exe_path) {
        return Err(apps::MAC_UNSUPPORTED.into());
    }
    // Программа из магазина Windows: путь - AppID «Семейство!Id».
    if exe_path.contains('!') && !exe_path.contains(['\\', '/']) {
        return add_store_blocking(name, exe_path);
    }
    let mut s = settings::load_with_presets();
    // Программа уже есть, но не выбрана или убрана (в т.ч. встроенная, которую
    // Clod Helper нашёл сам) - вернуть в список тем же путём, что «Добавить»
    // в «Есть на компьютере». Путь сверяем с тем, где она стоит сейчас: поиск
    // отдаёт путь из «Пуска» или реестра, у встроенной он мог быть сохранён
    // иначе или не сохранён.
    if let Some(p) = s.app_profiles.iter_mut().find(|p| {
        p.hidden
            && (p.exe_path.as_deref().is_some_and(|e| apps::same_path(e, &exe_path))
                || apps::profile_file(p).is_some_and(|f| apps::same_path(&f, &exe_path))
                || apps::profile_store_id(p).is_some_and(|id| id.eq_ignore_ascii_case(&exe_path)))
    }) {
        if p.builtin {
            let id = p.id.clone();
            apps::choose(&mut s.app_profiles, &id)?;
        } else {
            p.hidden = false;
        }
        let saved = settings::set_profiles(s.app_profiles)?;
        return Ok(apps::statuses(&saved.app_profiles));
    }
    // Программа уже в списке встроенной строкой (её выбрали в мастере или
    // в другом окне, пока был открыт поиск). Вторая строка с тем же файлом
    // не нужна.
    if s.app_profiles.iter().any(|p| {
        p.builtin && !p.hidden && apps::profile_file(p).is_some_and(|f| apps::same_path(&f, &exe_path))
    }) {
        return Ok(apps::statuses(&s.app_profiles));
    }
    // Тот же браузер уже в списке, но найден по другому пути (ярлык «Пуска»,
    // папка x86, своя строка рядом со встроенной): вторая строка не нужна.
    // Edge и Firefox так попадали в список дважды (обращение 30).
    if apps::browser_leaf(&exe_path).is_some_and(|leaf| {
        s.app_profiles.iter().any(|p| !p.hidden && p.process_names.iter().any(|n| n.eq_ignore_ascii_case(leaf)))
    }) {
        return Ok(apps::statuses(&s.app_profiles));
    }
    // Новое своё приложение - только настоящий файл.
    if !std::path::Path::new(&exe_path).exists() {
        return Err("Файл не найден по указанному пути".into());
    }
    let id = apps::next_custom_id(&s.app_profiles);
    let leaf = std::path::Path::new(&exe_path)
        .file_name()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|| "app.exe".into());
    s.app_profiles.push(AppProfile {
        id,
        name,
        kind: apps::LaunchKind::Custom,
        exe_path: Some(exe_path),
        app_id: None,
        process_names: vec![leaf],
        enabled: true,
        builtin: false,
        hidden: false,
        proxy: None,
        full_proxy: None,
        no_proxy: false,
    });
    let saved = settings::set_profiles(s.app_profiles)?;
    Ok(apps::statuses(&saved.app_profiles))
}

/// Программа из магазина Windows по AppID. Пакет встроенной строки (Claude
/// Desktop, Codex, Telegram) - её строка. Программа в песочнице Windows -
/// отказ. Окно на движке Edge (WhatsApp) - сначала разрешение Windows (одно
/// окно прав), и только потом строка: отказ - ничего не добавлено, строки
/// «добавлен, но не работает» не бывает.
fn add_store_blocking(name: String, aumid: String) -> Result<Vec<AppProfileStatus>, String> {
    let item = crate::store_apps::route_of(&aumid);
    // Примерка на копии списка: встроенная строка, повтор, отказ - без
    // окна прав.
    let mut trial = settings::load_with_presets().app_profiles;
    let id = apps::add_store(&mut trial, &name, &aumid, item.as_ref())?;
    let row = trial.iter().find(|p| p.id == id && crate::store_apps::is_store_row(p)).cloned();
    if let (Some(row), Some(item)) = (row.as_ref(), item.as_ref()) {
        if matches!(item.route, crate::store_apps::Route::WebView { .. }) {
            grant_store_route(row, &item.aumid)?;
        }
    }
    // За время окна прав настройки могли поменяться - добавляем в свежие.
    let mut s = settings::load_with_presets();
    apps::add_store(&mut s.app_profiles, &name, &aumid, item.as_ref())?;
    let saved = settings::set_profiles(s.app_profiles)?;
    // Домены программы и её прокси - в правила моста (мост перечитывает их
    // сам, открытые соединения не рвутся).
    if row.as_ref().and_then(|p| crate::store_apps::group_for(p.app_id.as_deref()?)).is_some() {
        std::thread::spawn(crate::store_apps::refresh_rules);
    }
    Ok(apps::statuses(&saved.app_profiles))
}

/// Настройка Windows для окна на движке Edge: сначала прокси группы, который
/// пускает программу (назначение пишется явно), затем одно окно прав.
/// Чужая настройка - отказ, не перезаписываем. Итогу окна прав не верим -
/// перечитываем.
fn grant_store_route(p: &AppProfile, aumid: &str) -> Result<(), String> {
    use crate::webview2_route::{self as wv, State};
    if let Some(group) = crate::store_apps::group_for(aumid) {
        crate::store_apps::ensure_group_proxy(group, false);
    }
    let s = settings::load();
    let port = crate::store_apps::policy_port(p, &s, apps::pinned_listeners_available());
    let (state, conflict) = wv::status(aumid, port);
    match state {
        State::Ready => Ok(()),
        State::Conflict => Err(wv::conflict_text(&p.name, conflict)),
        State::NeedsApply | State::Stale => {
            wv::set(vec![(aumid.to_string(), wv::args_for(port))], Vec::new())?;
            if wv::status(aumid, port).0 != State::Ready {
                return Err("Не получилось подтвердить настройку. Попробуйте ещё раз".into());
            }
            Ok(())
        }
    }
}

/// «Разрешить» в строке программы из магазина с окном на движке Edge:
/// одно окно прав администратора - настройка Windows ведёт её окно в мост.
/// Перед этим - прокси, который пускает программу. Чужая настройка - отказ,
/// не перезаписываем. Итог - перечитанные строки.
#[tauri::command]
pub async fn apps_store_route_apply(id: String) -> Result<Vec<AppProfileStatus>, String> {
    blocking(move || -> Result<Vec<AppProfileStatus>, String> {
        let s = settings::load_with_presets();
        let p = s
            .app_profiles
            .iter()
            .find(|p| p.id == id && crate::store_apps::is_store_row(p))
            .cloned()
            .ok_or_else(|| "Программа не найдена".to_string())?;
        let aumid = p
            .app_id
            .clone()
            .filter(|a| crate::store_apps::valid_aumid(a))
            .ok_or_else(|| "Программа не найдена".to_string())?;
        let item = crate::store_apps::route_of(&aumid).ok_or_else(|| format!("{} не найден на этом ПК", p.name))?;
        if !matches!(item.route, crate::store_apps::Route::WebView { .. }) {
            return Ok(apps::statuses(&s.app_profiles));
        }
        let granted = grant_store_route(&p, &aumid);
        // Назначение прокси группы могло поменяться - в правила моста.
        if crate::store_apps::group_for(&aumid).is_some() {
            crate::store_apps::refresh_rules();
        }
        granted?;
        Ok(apps::statuses(&settings::load_with_presets().app_profiles))
    })
    .await?
}

/// Добавить найденную встроенную программу в список: строка мастера «Что
/// пустить через прокси» и «Добавить» в «Есть на компьютере» - один путь
/// (apps::add_builtin). Подключение (окно прокси Telegram, политика Claude
/// Desktop, перезапуск через мост) - следом своими командами.
#[tauri::command]
pub async fn apps_add_builtin(id: String) -> Result<Vec<AppProfileStatus>, String> {
    blocking(move || -> Result<Vec<AppProfileStatus>, String> {
        let mut s = settings::load_with_presets();
        apps::add_builtin(&mut s.app_profiles, &id)?;
        let saved = settings::set_profiles(s.app_profiles)?;
        Ok(apps::statuses(&saved.app_profiles))
    })
    .await?
}

/// Убрать приложение из списка (встроенные прячутся и снова предлагаются в
/// «Есть на компьютере», свои удаляются); у браузера заодно снимается
/// политика «Всегда через мост».
#[tauri::command]
pub async fn apps_remove(id: String) -> Result<Vec<AppProfileStatus>, String> {
    // Браузер с политикой «Всегда через мост»: убрать из списка = снять и её,
    // иначе браузер продолжает ходить через мост при любом запуске (политика
    // главнее флагов). Отмена пароля - не убираем, чтобы не было рассинхрона.
    if let Ok(domain) = browser_domain_of(&id).await {
        let configured = tokio::task::spawn_blocking(move || crate::browser_policy::status(domain))
            .await
            .map_err(|e| format!("Внутренняя ошибка: {e}"))?
            .is_ok_and(|st| st.configured);
        if configured {
            tokio::task::spawn_blocking(move || crate::browser_policy::set(domain, None))
                .await
                .map_err(|e| format!("Внутренняя ошибка: {e}"))?
                .map_err(|e| format!("Не удалось снять «Всегда через мост»: {e}"))?;
        }
    }
    // Telegram и Claude: убрать из списка = снять и их защиту от утечек.
    // Иначе брандмауэр так и закрывает им прямой выход, а переключатель
    // «Не пускать мимо прокси» живёт в настройках уже скрытой строки.
    if let Some(service) = guard_service_of(&id) {
        tokio::task::spawn_blocking(move || crate::leak_guard::release(service))
            .await
            .map_err(|e| format!("Внутренняя ошибка: {e}"))?
            .map_err(|e| format!("Не удалось снять защиту от утечек: {e}"))?;
    }
    // Программа из магазина с настройкой Windows (WhatsApp): убрать из
    // списка = снять и её (окно прав). Отказ - строка остаётся: иначе
    // программа так и ходила бы в мост, а строки, чтобы это снять, уже нет.
    let store_id = id.clone();
    let store = blocking(move || {
        settings::load_with_presets()
            .app_profiles
            .into_iter()
            .find(|p| p.id == store_id && crate::store_apps::is_store_row(p))
    })
    .await?;
    if let Some(aumid) = store.as_ref().and_then(|p| p.app_id.clone()) {
        let name = aumid.clone();
        let ours = blocking(move || crate::webview2_route::has_ours(&name)).await?;
        if ours {
            blocking(move || crate::webview2_route::set(Vec::new(), vec![aumid])).await??;
        }
    }
    blocking(move || -> Result<Vec<AppProfileStatus>, String> {
        let mut s = settings::load_with_presets();
        // «Без прокси»: строки больше нет - и её ярлыка тоже.
        if let Some(p) = s.app_profiles.iter_mut().find(|p| p.id == id && p.no_proxy) {
            if let Err(e) = crate::direct_launch::remove_shortcut(&p.name) {
                tracing::warn!("ярлык без прокси не убран: {e}");
            }
            p.no_proxy = false;
        }
        // Встроенный не удаляем (пресеты пересеялись бы при запуске) - прячем
        // и выключаем: он снова только найден, не выбран.
        apps::unchoose(&mut s.app_profiles, &id);
        let saved = settings::set_profiles(s.app_profiles)?;
        // Домены убранной программы из магазина - из правил моста.
        if store.is_some() {
            crate::store_apps::refresh_rules();
        }
        Ok(apps::statuses(&saved.app_profiles))
    })
    .await?
}

/// Проверить, какие прокси пускают программу из магазина (после смены прокси
/// в её настройках: новый прокси ещё не проверен). Проверка - только если
/// прошлой нет или она старше суток. Выбор человека не меняется. Итог -
/// перечитанные строки (пометки «не пускает»).
#[tauri::command]
pub async fn apps_store_probe(id: String) -> Result<Vec<AppProfileStatus>, String> {
    blocking(move || {
        let s = settings::load_with_presets();
        if let Some(group) = s
            .app_profiles
            .iter()
            .find(|p| p.id == id && crate::store_apps::is_store_row(p))
            .and_then(|p| crate::store_apps::group_for(p.app_id.as_deref()?))
        {
            crate::store_apps::probe_if_stale(group);
        }
        apps::statuses(&settings::load_with_presets().app_profiles)
    })
    .await
}

/// Наши настройки Windows без своей строки (или без моста).
#[tauri::command]
pub async fn apps_store_orphans() -> Result<Vec<crate::store_apps::Orphan>, String> {
    blocking(crate::store_apps::orphans).await
}

/// Снять такие настройки (одно окно прав). Снимаются только наши значения.
#[tauri::command]
pub async fn apps_store_orphans_clear(ids: Vec<String>) -> Result<Vec<crate::store_apps::Orphan>, String> {
    blocking(move || -> Result<Vec<crate::store_apps::Orphan>, String> {
        let ours = crate::webview2_route::our_names();
        let remove: Vec<String> = ids.into_iter().filter(|id| ours.iter().any(|o| o.eq_ignore_ascii_case(id))).collect();
        if !remove.is_empty() {
            crate::webview2_route::set(Vec::new(), remove)?;
        }
        Ok(crate::store_apps::orphans())
    })
    .await?
}

/// Программы, у которых без моста нет связи (для подписей паузы).
#[tauri::command]
pub async fn apps_store_bridge_only() -> Result<Vec<String>, String> {
    blocking(crate::store_apps::bridge_only_names).await
}

/// Сервис защиты от утечек, который закрывает прямой выход приложению.
fn guard_service_of(id: &str) -> Option<&'static str> {
    match id {
        crate::apps::TELEGRAM_ID => Some("telegram"),
        crate::claude_desktop::PROFILE_ID => Some("claude"),
        // Только Windows ставит Codex защиту; на Mac снимать нечего.
        "codex" => Some("codex"),
        _ => None,
    }
}

/// Запустить приложение через мост.
#[tauri::command]
pub async fn apps_launch(id: String) -> Result<(), String> {
    let profile = profile_by_id(id).await?;
    let builtin = profile.builtin;
    wait_claude_bridge(&profile.id).await;
    let r = tokio::task::spawn_blocking(move || apps::launch(&profile))
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    report_launch_failure(&r, builtin, "apps::launch");
    r
}

/// Закрыть приложение, открытое мимо моста, и запустить через мост.
#[tauri::command]
pub async fn apps_relaunch(id: String) -> Result<(), String> {
    let profile = profile_by_id(id).await?;
    let builtin = profile.builtin;
    // «Без прокси» через мост не перезапускают - просто открыть.
    if profile.no_proxy {
        return tokio::task::spawn_blocking(move || apps::launch(&profile))
            .await
            .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    }
    let r = tokio::task::spawn_blocking(move || apps::relaunch(&profile))
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    report_launch_failure(&r, builtin, "apps::relaunch");
    r
}

/// Claude Desktop открывается только через мост Claude, который подтвердил
/// работу без прямых соединений. Сразу после смены прокси или VPN мост
/// несколько секунд перезапускается, и лаунчер отказывал «Мост Claude ... не
/// подтвердил работу без DIRECT», хотя через миг всё было бы готово. Ждём
/// его до 6 секунд; не дождались - лаунчер сам объяснит причину. Claude уже
/// открыт - лаунчер не нужен (окно выводится вперёд или предлагается
/// перезапуск), ждать нечего.
async fn wait_claude_bridge(id: &str) {
    if id != crate::claude_desktop::PROFILE_ID || crate::claude_proxy::check_bridge().await.is_ok() {
        return;
    }
    if tokio::task::spawn_blocking(crate::claude_desktop::running).await.unwrap_or(true) {
        return;
    }
    let _ = crate::claude_proxy::wait_for_bridge().await;
}

/// Настоящий сбой запуска или перезапуска - в отчёты об ошибках (только
/// встроенные приложения: имя своего приложения - уже личное). Предложение
/// перезапустить Claude Desktop и ожидаемые состояния (is_expected_launch_error)
/// - не сбой, их не отправляем: человек видит текст и знает, что сделать.
pub(crate) fn report_launch_failure(r: &Result<(), String>, builtin: bool, place: &str) {
    if let Err(e) = r {
        if builtin && e != crate::claude_desktop::RESTART_OFFER && !is_expected_launch_error(e) {
            crate::telemetry::report_app(e, place);
        }
    }
}

/// Отказ запуска, который описывает состояние у человека, а не поломку
/// программы. Текст остаётся на экране, но в отчёты об ошибках не уходит:
/// - «X не закрылся - закройте его…»: программа спросила о несохранённом
///   или запущена от администратора, закрыть её может только человек;
/// - мост Claude не готов / штатный прокси Claude не настроен: прокси не
///   задан или Claude ещё не подключали («Подключить» в его карточке).
///   Падение самого моста отдельно сообщает сторож моста;
/// - «X не найден на этом ПК»: программы нет или её удалили;
/// - совет включить псевдоним запуска для пакета Microsoft Store.
pub(crate) fn is_expected_launch_error(e: &str) -> bool {
    e.contains("не закрылся - закройте")
        || e.contains("не подтвердил работу без DIRECT")
        || e.starts_with("Штатный прокси Claude ещё не настроен")
        || e.ends_with("не найден на этом ПК")
        || e.starts_with("Windows не даёт открыть")
}

#[cfg(test)]
mod launch_report_tests {
    use super::is_expected_launch_error;

    #[test]
    fn user_states_are_not_reported_as_crashes() {
        // Тексты групп из админки (ноябрь 2026).
        for e in [
            "ChatGPT Codex не закрылся - закройте его и нажмите «Открыть»",
            "RiotClientServices не закрылся - закройте его и нажмите «Открыть»",
            "Мост Claude на 127.0.0.1:8890 не подтвердил работу без DIRECT. Откройте Clod Helper → Приложения → Claude Desktop → «Подключить».",
            "Штатный прокси Claude ещё не настроен или изменён другой программой. Откройте Clod Helper → Приложения → Claude Desktop → «Подключить».",
            "ChatGPT Codex не найден на этом ПК",
            "Windows не даёт открыть ChatGPT Codex из Microsoft Store напрямую. Включите для него псевдоним в «Параметры → Приложения → Дополнительные параметры → Псевдонимы выполнения приложений» и нажмите «Открыть» снова",
        ] {
            assert!(is_expected_launch_error(e), "{e}");
        }
        // Настоящие сбои по-прежнему уходят.
        for e in [
            "Не удалось запустить ChatGPT Codex: Отказано в доступе. (os error 5)",
            "Claude Desktop не найден. Установите приложение из Microsoft Store или с claude.ai/download.",
            "Не удалось запустить Telegram через Microsoft Store: Отказано в доступе. (os error 5)",
        ] {
            assert!(!is_expected_launch_error(e), "{e}");
        }
    }
}

/// Создать ярлык «<name> (proxy)» на рабочем столе или в панели задач.
#[tauri::command]
pub async fn apps_create_shortcut(
    id: String,
    target: ShortcutTarget,
) -> Result<String, String> {
    let profile = profile_by_id(id).await?;
    tokio::task::spawn_blocking(move || {
        if !profile.no_proxy {
            return apps::create_shortcut(&profile, target);
        }
        // «Без прокси»: ярлык без переменных прокси - только на рабочий стол.
        match target {
            ShortcutTarget::Desktop => crate::direct_launch::create_shortcut(&profile),
            ShortcutTarget::StartMenu => Err("Для этой программы есть только ярлык на рабочем столе".into()),
        }
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}

/// Режим «Без прокси»: включить - ярлык «<Имя> (без прокси)» на рабочем
/// столе и «Открыть» без переменных прокси; выключить - ярлык убирается.
/// Ярлык не создался или не убрался - режим не меняется. Папки рабочего
/// стола нет вовсе (бывает на Linux) - режим включается без ярлыка:
/// «Открыть» в Clod Helper всё равно запускает без переменных прокси.
#[tauri::command]
pub async fn apps_no_proxy_set(id: String, on: bool) -> Result<Vec<AppProfileStatus>, String> {
    blocking(move || -> Result<Vec<AppProfileStatus>, String> {
        let s = settings::load_with_presets();
        let p = s
            .app_profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| "Профиль не найден".to_string())?;
        if on {
            crate::direct_launch::target_of(&p)?;
            if crate::direct_launch::shortcut_path(&p.name).is_some() {
                crate::direct_launch::create_shortcut(&p)?;
            }
        } else {
            crate::direct_launch::remove_shortcut(&p.name)?;
        }
        // Пока шёл ярлык, настройки могли поменяться - пишем в свежие.
        let mut s = settings::load_with_presets();
        if let Some(row) = s.app_profiles.iter_mut().find(|p| p.id == id) {
            row.no_proxy = on;
        }
        let saved = settings::set_profiles(s.app_profiles)?;
        Ok(apps::statuses(&saved.app_profiles))
    })
    .await?
}


// ─── Приватность и политика браузера ────────────────────────────

/// Проверка приватности: IP выхода и настоящий, DNS, кто идёт мимо моста.
#[tauri::command]
pub async fn privacy_check() -> Result<crate::privacy::PrivacyReport, String> {
    let leaking = tokio::task::spawn_blocking(|| {
        // Те же строки, что в «Приложениях»: имени программы, которой нет
        // на компьютере, в итоге проверки не бывает.
        let profiles = apps::shown_profiles(settings::load_with_presets().app_profiles);
        let traffic = crate::traffic::snapshot(&profiles);
        profiles
            .iter()
            .filter(|p| !p.hidden)
            .filter(|p| {
                traffic.iter().any(|t| {
                    t.id == p.id && (t.proxy_extension.is_some() || t.direct > 0)
                })
            })
            .map(|p| p.name.clone())
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    Ok(crate::privacy::check_within(leaking, std::time::Duration::from_secs(25)).await)
}

async fn browser_domain_of(id: &str) -> Result<&'static str, String> {
    let path = profile_by_id(id.to_string())
        .await?
        .exe_path
        .ok_or_else(|| "Профиль не найден".to_string())?;
    crate::browser_policy::policy_domain(&path)
        .ok_or_else(|| "Этот браузер не поддерживает закрепление политикой".to_string())
}

/// Состояние «всегда через мост» у браузера; None - браузер без политик.
#[tauri::command]
pub async fn browser_policy_status(id: String) -> Result<Option<crate::browser_policy::BrowserPolicyStatus>, String> {
    let Ok(domain) = browser_domain_of(&id).await else { return Ok(None) };
    tokio::task::spawn_blocking(move || crate::browser_policy::status(domain).map(Some))
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}

/// Включить/снять «всегда через мост» (пароль Mac / окно UAC). Вход - как у «Открыть».
#[tauri::command]
pub async fn browser_policy_set(id: String, enable: bool) -> Result<crate::browser_policy::BrowserPolicyStatus, String> {
    let domain = browser_domain_of(&id).await?;
    let server = if enable {
        let profile = profile_by_id(id).await?;
        Some(apps::launch_proxy_url(&profile).trim_start_matches("http://").to_string())
    } else {
        None
    };
    tokio::task::spawn_blocking(move || crate::browser_policy::set(domain, server.as_deref()))
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}

/// macOS: есть ли новая версия Claude Desktop (спрашиваем через мост).
#[tauri::command]
pub async fn claude_update_check() -> Result<crate::claude_update::ClaudeUpdateInfo, String> {
    crate::claude_update::check().await
}

fn claude_update_progress(app: tauri::AppHandle) -> crate::claude_update::ProgressFn {
    use tauri::Emitter;
    std::sync::Arc::new(move |p| {
        let _ = app.emit("claude-update:progress", p);
    })
}

fn log_claude_update<T>(r: Result<T, String>) -> Result<T, String> {
    if let Err(e) = &r {
        tracing::warn!("обновление Claude: {e}");
    }
    r
}

/// macOS: скачать и проверить новую версию Claude Desktop; заодно понять,
/// идёт ли в Claude работа (next: install | countdown | ask). Claude не трогает.
/// Ход - событие `claude-update:progress`.
#[tauri::command]
pub async fn claude_update_prepare(app: tauri::AppHandle) -> Result<crate::claude_update::PrepareResult, String> {
    log_claude_update(crate::claude_update::prepare(claude_update_progress(app)).await)
}

/// macOS: поставить скачанное. mode: closed | if_quiet | now (человек подтвердил).
#[tauri::command]
pub async fn claude_update_apply(
    app: tauri::AppHandle,
    mode: crate::claude_update::ApplyMode,
) -> Result<crate::claude_update::InstallResult, String> {
    log_claude_update(crate::claude_update::apply(mode, claude_update_progress(app)).await)
}

/// macOS: поставить, когда в Claude 2 минуты тихо или его закроют.
#[tauri::command]
pub async fn claude_update_wait(app: tauri::AppHandle) -> Result<crate::claude_update::InstallResult, String> {
    crate::claude_update::wait(claude_update_progress(app)).await
}

#[tauri::command]
pub fn claude_update_cancel_wait() {
    crate::claude_update::cancel_wait();
}

/// Windows и Linux: как обновляется Claude Desktop (store | installer | apt | none).
#[tauri::command]
pub async fn claude_update_kind() -> crate::claude_update_other::Kind {
    tokio::task::spawn_blocking(crate::claude_update_other::kind)
        .await
        .unwrap_or(crate::claude_update_other::Kind::None)
}

/// Windows: открыть Microsoft Store - обновления (версия из Store) или поиск
/// Claude (переход с установщика на версию из Store).
#[tauri::command]
pub async fn claude_update_open_store(app: tauri::AppHandle, kind: crate::claude_update_other::Kind) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(crate::claude_update_other::store_link(kind), None::<&str>)
        .map_err(|e| format!("Не удалось открыть Microsoft Store: {e}"))
}

/// Linux: обновить claude-desktop через apt и мост (окно пароля). Версия.
#[tauri::command]
pub async fn claude_update_apt() -> Result<String, String> {
    log_claude_update(
        tokio::task::spawn_blocking(crate::claude_update_other::apt_upgrade)
            .await
            .map_err(|e| format!("Внутренняя ошибка: {e}"))?,
    )
}
