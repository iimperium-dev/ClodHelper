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

/// Через мост ли идёт каждое приложение - по живым соединениям.
#[tauri::command]
pub async fn apps_traffic() -> Result<Vec<crate::traffic::AppTraffic>, String> {
    tokio::task::spawn_blocking(|| {
        let s = settings::load_with_presets();
        crate::traffic::snapshot(&s.app_profiles)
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
    let mut s = settings::load_with_presets();
    // Программа уже есть, но убрана из списка (в т.ч. встроенная) - вернуть.
    // Путь сверяем с тем, где она стоит сейчас: поиск отдаёт путь из «Пуска»
    // или реестра, у встроенной он мог быть сохранён иначе или не сохранён.
    if let Some(p) = s.app_profiles.iter_mut().find(|p| {
        p.hidden
            && (p.exe_path.as_deref().is_some_and(|e| apps::same_path(e, &exe_path))
                || apps::profile_file(p).is_some_and(|f| apps::same_path(&f, &exe_path))
                || apps::profile_store_id(p).is_some_and(|id| id.eq_ignore_ascii_case(&exe_path)))
    }) {
        p.hidden = false;
        let saved = settings::set_profiles(s.app_profiles)?;
        return Ok(apps::statuses(&saved.app_profiles));
    }
    // Новое своё приложение - только настоящий файл.
    if !std::path::Path::new(&exe_path).exists() {
        return Err("Файл не найден по указанному пути".into());
    }
    // id = custom-<N>
    let n = s
        .app_profiles
        .iter()
        .filter(|p| p.id.starts_with("custom-"))
        .count()
        + 1;
    let leaf = std::path::Path::new(&exe_path)
        .file_name()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|| "app.exe".into());
    s.app_profiles.push(AppProfile {
        id: format!("custom-{n}"),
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
    });
    let saved = settings::set_profiles(s.app_profiles)?;
    Ok(apps::statuses(&saved.app_profiles))
}

/// Убрать приложение из списка (встроенные прячутся, свои удаляются); у
/// браузера заодно снимается политика «Всегда через мост».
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
    blocking(move || -> Result<Vec<AppProfileStatus>, String> {
        let mut s = settings::load_with_presets();
        // Встроенный не удаляем (пресеты пересеялись бы при запуске) - прячем.
        if let Some(p) = s.app_profiles.iter_mut().find(|p| p.id == id && p.builtin) {
            p.hidden = true;
        } else {
            s.app_profiles.retain(|p| p.id != id);
        }
        let saved = settings::set_profiles(s.app_profiles)?;
        Ok(apps::statuses(&saved.app_profiles))
    })
    .await?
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
///   Падение самого моста отдельно сообщает сторож моста.
pub(crate) fn is_expected_launch_error(e: &str) -> bool {
    e.contains("не закрылся - закройте")
        || e.contains("не подтвердил работу без DIRECT")
        || e.starts_with("Штатный прокси Claude ещё не настроен")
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
    tokio::task::spawn_blocking(move || apps::create_shortcut(&profile, target))
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}


// ─── Приватность и политика браузера ────────────────────────────

/// Проверка приватности: IP выхода и настоящий, DNS, кто идёт мимо моста.
#[tauri::command]
pub async fn privacy_check() -> Result<crate::privacy::PrivacyReport, String> {
    let leaking = tokio::task::spawn_blocking(|| {
        let s = settings::load_with_presets();
        let traffic = crate::traffic::snapshot(&s.app_profiles);
        s.app_profiles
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
