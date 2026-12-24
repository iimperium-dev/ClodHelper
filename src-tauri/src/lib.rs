mod antigravity;
mod apps;
mod auto_update;
mod autostart;
mod bridge_file;
mod bridge_rules;
mod bridge_pause;
mod claude_desktop;
mod claude_policy;
mod claude_proxy;
mod claude_chats_export;
mod claude_wipe;
mod commands;
mod conn_log;
mod diagnostics;
mod direct_launch;
mod media;
mod notices;
mod telemetry;
mod telemetry_scrub;
#[cfg(target_os = "windows")]
mod elevate;
mod env_proxy;
#[cfg_attr(not(target_os = "windows"), path = "firewall_stub.rs")]
mod firewall;
// В тестах модуль собирается и на Windows: его чистые функции покрыты
// юнит-тестами, а реальный прогон на macOS доступен только в CI.
#[cfg(any(not(target_os = "windows"), test))]
mod macos;
// Linux: systemd --user, окружение сессии, ярлыки .desktop. В тестах - на любой ОС.
#[cfg(any(target_os = "linux", test))]
mod linux;
// Разбор ярлыков .lnk: нужен на Windows, тесты - на любой ОС.
#[cfg(any(target_os = "windows", test))]
mod lnk;
mod monitor;
mod net_bypass;
mod proxy;
mod reach;
mod regval;
mod restore;
mod settings;
mod settings_transfer;
mod shim;
mod site_rule;
mod store_apps;
mod shop;
mod tasks;
mod telegram;
mod traffic;
mod tray_pin;
mod browser_ext;
mod browser_policy;
mod bypass_watch;
mod leak_guard;
mod claude_update;
mod claude_update_other;
mod claude_activity;
mod privacy;
mod sound;
mod system_pac;
mod update_notify;
#[cfg(target_os = "windows")]
mod update_splash;
mod updater;
mod vscode_config;
mod webview_vis;
// Окна сами поднимаются после сбоя WebView2: на Windows, тесты - на любой ОС.
#[cfg(any(target_os = "windows", test))]
mod webview_guard;
mod webview2_route;
mod vpn;
mod vpn_fallback;
mod usage;
#[cfg(target_os = "windows")]
mod win;
#[cfg(target_os = "windows")]
mod wincom;
#[cfg(any(target_os = "windows", test))]
mod fwrule;

use tauri::{
    tray::TrayIconBuilder,
    Manager, WindowEvent,
};

/// Флаг установщика при удалении (src-tauri/windows/hooks.nsh).
#[cfg(target_os = "windows")]
const STORE_APPS_CLEANUP_FLAG: &str = "--store-apps-cleanup";

/// Название системы для текстов («Windows не дала…», отчёт диагностики).
pub(crate) const OS_NAME: &str = if cfg!(target_os = "windows") {
    "Windows"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "Linux"
};

/// Служебные CLI-режимы, которые отрабатывают и выходят без GUI
/// (LaunchAgent переменных прокси; на Windows - операция с правами
/// администратора и ярлык Claude Desktop). None - обычный запуск приложения.
pub fn cli_mode() -> Option<i32> {
    #[cfg(target_os = "windows")]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Some(code) = elevate::cli(&args) {
            return Some(code);
        }
        if let Some(code) = claude_desktop::launch_cli(&args) {
            return Some(code);
        }
        // Ярлык «<Имя> (без прокси)»: открыть программу без переменных
        // прокси и выйти, окно Clod Helper не открывается.
        if let Some(code) = direct_launch::cli(&args) {
            return Some(code);
        }
        // Удаление Clod Helper (хук установщика): снять настройки прокси
        // программ из магазина, пока мост ещё на месте.
        if args.iter().any(|a| a == STORE_APPS_CLEANUP_FLAG) {
            return Some(store_apps::uninstall_cleanup());
        }
    }
    // Linux: ярлык Claude Desktop запускает Clod Helper без окна.
    #[cfg(target_os = "linux")]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Some(code) = claude_desktop::launch_cli(&args) {
            return Some(code);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let args: Vec<String> = std::env::args().collect();
        if let Some(code) = env_proxy::apply_env_cli(&args) {
            return Some(code);
        }
        if let Some(code) = autostart::login_item_cli(&args) {
            return Some(code);
        }
    }
    None
}

/// Программа не смогла стартовать. Без WebView2 на Windows раньше было
/// молчаливое падение: человек жал на ярлык, и ничего не происходило.
/// Теперь сначала окно с объяснением и ссылкой на установку. Паника после
/// него - тем же текстом, что раньше давал expect: сбой по-прежнему уходит
/// в отчёт той же группой.
fn startup_failed(e: tauri::Error) -> ! {
    #[cfg(target_os = "windows")]
    if win::is_webview_startup_error(&e.to_string()) {
        win::webview_missing_box();
    }
    panic!("error while running tauri application: {e:?}")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Из Dock/Finder приложение получает PATH без Homebrew/nvm - node, npm и
    // claude не нашлись бы. Сразу ставим PATH из кэша прошлого запуска (без
    // шелла: окно и трей его не ждут), шелл спрашиваем в фоне из setup.
    // Первой строкой: set_var безопасен, пока других потоков нет.
    #[cfg(not(target_os = "windows"))]
    macos::init_path_env();
    // Linux: WebKitGTK с DMA-BUF на части видеокарт (NVIDIA, виртуальные
    // машины) рисует пустое окно. Тот же рецепт, что у других программ на
    // Tauri; человек может переопределить переменную сам.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    // Linux под Wayland: окно не может само выбрать место на экране, и
    // уведомление в углу появлялось бы посреди экрана. Через XWayland место
    // соблюдается. Только если XWayland есть (DISPLAY задан); свой
    // GDK_BACKEND человека не трогаем. После запуска GTK переменная
    // убирается (setup) - запускаемым программам она не передаётся.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var_os("DISPLAY").is_some()
        && std::env::var_os("GDK_BACKEND").is_none()
    {
        std::env::set_var("GDK_BACKEND", "x11");
        std::env::set_var("CLOD_SET_GDK_BACKEND", "1");
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "clod_helper_lib=info".into()),
        )
        .init();

    // Сбои Rust: запись на диск до аварийного выхода, отправка при старте.
    telemetry::install_panic_hook();

    // Контекст (с ресурсами фронтенда) создаётся один раз: второй вызов
    // generate_context! вшил бы фронтенд в exe повторно.
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    // Запуск в трей (--tray: автозапуск, тихое обновление): главное окно
    // сразу создаётся скрытым, без мелькания на экране.
    if std::env::args().any(|a| a == "--tray") {
        for w in context.config_mut().app.windows.iter_mut().filter(|w| w.label == "main") {
            w.visible = false;
        }
    }

    // Заставка на время установки обновления - отдельный короткий режим.
    #[cfg(target_os = "windows")]
    {
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|a| a == update_splash::FLAG) {
            update_splash::run(&args, context);
            return;
        }
    }

    let builder = tauri::Builder::default();
    // Одна копия: второй запуск сразу выходит, а запущенная показывает окно
    // (кроме тихого автозапуска --tray). Плагин должен стоять первым.
    // macOS сам не запускает вторую копию (LaunchServices).
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
        if !args.iter().any(|a| a == "--tray") {
            show_main_window(app);
        }
    }));
    // Упал движок окон (WebView2) - окна поднимаются сами, программа не
    // выходит, даже когда окон на миг не осталось ни одного.
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(webview_guard::plugin());
    // Ссылки clodhelper:// со страницы покупки. Вторая копия, открытая
    // ссылкой, передаёт её сюда через single-instance (фича deep-link).
    let builder = builder.plugin(tauri_plugin_deep_link::init());
    // Автозапуск: на Windows - плагин (ключ Run), на Linux - он же (ярлык в
    // ~/.config/autostart), на macOS - SMAppService (src/autostart.rs);
    // плагин там больше не регистрируется.
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_autostart::init(
        tauri_plugin_autostart::MacosLauncher::LaunchAgent,
        Some(vec!["--tray"]),
    ));

    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            commands::check_proxy,
            commands::claude_proxy_status,
            commands::claude_update_check,
            commands::claude_update_prepare,
            commands::claude_update_apply,
            commands::claude_update_wait,
            commands::claude_update_cancel_wait,
            commands::claude_update_kind,
            commands::claude_update_open_store,
            commands::claude_update_apt,
            commands::telegram_status,
            commands::apps_traffic,
            commands::apps_open_extension,
            commands::privacy_check,
            commands::update_check,
            commands::update_install,
            commands::update_latest,
            commands::update_toast_open,
            commands::update_toast_close,
            commands::update_snooze,
            commands::connection_events,
            commands::tray_pin,
            commands::whats_new_take,
            commands::auto_update_get,
            commands::auto_update_set,
            commands::privacy_get,
            commands::privacy_set,
            commands::privacy_notice_seen,
            commands::telemetry_report_preview,
            commands::telemetry_ui_error,
            commands::telemetry_report,
            commands::notice_event,
            commands::notices_banners,
            commands::notices_setup_banners,
            commands::notices_banner_dismiss,
            commands::banner_media,
            commands::play_chime,
            commands::notices_list,
            commands::notices_refresh,
            commands::notices_mark_read,
            commands::notices_clear_read,
            commands::notices_quiet_get,
            commands::notices_quiet_set,
            commands::browser_policy_status,
            commands::browser_policy_set,
            commands::leak_guard_status,
            commands::leak_guard_set,
            commands::ui_log,
            commands::apps_search,
            commands::apps_icons,
            commands::apps_layout_get,
            commands::apps_settings_set,
            commands::apps_layout_set,
            commands::apps_relaunch,
            commands::telegram_setup,
            commands::claude_proxy_enable,
            commands::claude_proxy_disable,
            // Shim control
            commands::shim_status,
            commands::shim_start,
            commands::shim_stop,
            commands::bridge_pause,
            commands::bridge_pause_get,
            commands::shim_restart,
            commands::shim_test,
            commands::shim_script_path,
            // Settings
            commands::settings_get,
            // App profiles
            commands::apps_list,
            commands::apps_add_custom,
            commands::apps_store_route_apply,
            commands::apps_store_probe,
            commands::apps_store_orphans,
            commands::apps_store_orphans_clear,
            commands::apps_store_bridge_only,
            commands::apps_remove,
            commands::apps_launch,
            commands::apps_create_shortcut,
            commands::apps_no_proxy_set,
            // Killswitch
            commands::killswitch_status,
            commands::killswitch_enable,
            commands::killswitch_disable,
            // Global env (главный выключатель)
            commands::global_proxy_env,
            commands::set_global_proxy_env,
            commands::clear_global_proxy_env,
            // Автозапуск моста (Планировщик)
            commands::bridge_task_status,
            commands::bridge_task_register,
            // Мост: здоровье и маршрутизация
            commands::bridge_health,
            commands::bridge_exe_legacy,
            commands::bridge_versions,
            commands::autostart_get,
            commands::autostart_set,
            commands::bridge_set_route_mode,
            commands::bridge_update,
            commands::wizard_install,
            commands::wizard_connect_claude,
            commands::wizard_browser,
            commands::wizard_browser_enable,
            commands::apps_add_builtin,
            commands::open_login_items,
            // Прокси-пул
            commands::proxies_get,
            commands::proxies_set,
            commands::proxy_assignments_get,
            commands::proxy_backups_get,
            commands::bridge_file_issue,
            commands::bridge_file_dismiss,
            commands::bridge_file_retry,
            commands::open_windows_security,
            commands::claude_wipe_scan,
            commands::claude_wipe_run,
            commands::claude_wipe_running,
            commands::claude_chats_export,
            commands::claude_chats_export_progress,
            commands::reveal_in_folder,
            commands::settings_export,
            commands::settings_import_preview,
            commands::settings_import,
            commands::proxy_backups_set,
            commands::proxy_assignments_set,
            commands::sites_get,
            commands::sites_set,
            commands::sites_normalize,
            commands::site_route,
            commands::sites_status,
            commands::sites_hosts,
            commands::sites_peek,
            commands::sites_proxy_extensions,
            commands::sites_scope_get,
            commands::sites_scope_set,
            commands::sites_bypass_get,
            commands::sites_bypass_candidates,
            commands::sites_bypass_from_exe,
            commands::sites_bypass_set,
            commands::sites_open_extension,
            commands::system_pac_status,
            commands::system_pac_set,
            commands::proxy_labels_get,
            commands::proxy_label_set,
            commands::proxy_alerts_muted_get,
            commands::proxy_alert_mute,
            commands::claude_telemetry_get,
            commands::claude_telemetry_set,
            commands::google_ads_get,
            commands::google_ads_set,
            commands::antigravity_status,
            commands::antigravity_patch_get,
            commands::antigravity_patch_set,
            commands::proxies_ping,
            commands::proxy_replace,
            commands::vpn_status,
            commands::proxy_usage,
            commands::internet_check,
            commands::claude_reach,
            commands::vpn_happ_add,
            commands::vpn_happ_added,
            commands::vpn_fallback_get,
            commands::vpn_fallback_set,
            commands::vpn_fallback_happ_forget,
            commands::proxy_speedtest,
            // Окна (трей-попап)
            commands::show_main_window,
            webview_vis::window_hide_self,
            commands::quit_app,
            // Купленный прокси по ссылке
            shop::shop_link_take,
            shop::shop_claim,
            shop::shop_add,
            shop::shop_remember,
            shop::shop_meta_get,
            shop::shop_renew,
            // «Отключить и вернуть как было»
            restore::restore_state,
            restore::restore_run,
        ])
        .setup(|app| {
            // GTK уже запущен - x11 для своих окон больше не нужен (см. main).
            #[cfg(target_os = "linux")]
            if std::env::var_os("CLOD_SET_GDK_BACKEND").is_some() {
                std::env::remove_var("GDK_BACKEND");
                std::env::remove_var("CLOD_SET_GDK_BACKEND");
            }
            // PATH из login-шелла - в фоне; запуски node/npm ждут его барьер.
            #[cfg(not(target_os = "windows"))]
            macos::spawn_path_resolver();

            let handles = setup_tray(app.handle())?;

            setup_deep_link(app.handle());
            // Срок прокси из магазина: сверка раз в сутки, напоминания за 3 дня и за день.
            shop::spawn_expiry_check(app.handle().clone());

            // Трей-монитор: живая иконка (зелёная/жёлтая/красная точка),
            // tooltip со счётчиками и системные уведомления о переходах
            // (мост упал/ожил, upstream лежит, высокий пинг).
            monitor::spawn(app.handle().clone(), handles);
            // Замирающие прокси: тихая перепроверка раз в 15 минут, только
            // помеченные и только пока программа включена.
            commands::spawn_stall_recheck(app.handle().clone());

            // Watchdog: авто-подъём упавшего шима (корневой фикс «деплой роняет
            // мост → Claude Code теряет связь»). Фоновый поток, переживает любые
            // ошибки, поднимает шим за ~5с после падения. Второй эшелон после
            // RestartOnFailure Планировщика (тот работает и без нашего GUI).
            // Где лежит встроенный мост - чтобы вернуть его, если антивирус
            // удалит установленный (до watchdog: тот первым заметит пропажу).
            bridge_file::init(
                app.handle(),
                commands::resolve_resource(app.handle(), shim::BRIDGE_EXE).ok(),
            );
            // Программу отключили кнопкой «Вернуть как было» - мост не
            // поднимать, пока человек не включит её снова (и пауза моста
            // тоже: её таймер запустил бы мост).
            restore::init(app.handle());
            // Пауза моста с прошлого запуска - до watchdog и автообновления
            // моста: они не должны поднять мост на паузе.
            bridge_pause::init(app.handle());
            shim::spawn_watchdog();

            // Миграция старых установок: .vbs в Startup → задача Планировщика
            // с автоперезапуском. Фоново - PS-вызовы медленные, UI не ждёт.
            if !restore::is_off() {
                std::thread::spawn(tasks::migrate_from_startup_vbs);
            }
            // Ярлыки Claude Desktop прежних версий запускали powershell.exe.
            #[cfg(target_os = "windows")]
            std::thread::spawn(apps::migrate_claude_shortcuts);
            // Программы из магазина Windows: список для поиска «Добавить» -
            // заранее, и проверка своей настройки окна (WhatsApp).
            store_apps::warm_up();
            #[cfg(target_os = "windows")]
            std::thread::spawn(store_apps::startup_check);

            // Мост обновляется вместе с приложением: встроенный новее
            // установленного - тихо заменить (перезапуск моста ~1 с).
            // Отключённую программу не трогаем: перезапуск моста включил бы
            // её снова (задача могла остаться, если её не удалось снять).
            if !restore::is_off() {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    commands::auto_update_bridge(handle).await;
                });
            }

            // Фоновая проверка обновлений: новая версия - уведомление в углу
            // экрана со звуком (одно на версию).
            update_notify::spawn_watcher(app.handle().clone());
            // Тихая автоустановка: скачивание заранее и установка при простое;
            // итог установки, начатой прошлой копией, проверяется тут же.
            auto_update::spawn(app.handle().clone());

            // Статистика (раз в сутки) и отчёт о сбое прошлого запуска.
            // Метка установки - здесь: единственный экземпляр уже проверен,
            // режим заставки обновления сюда не доходит.
            telemetry::mark_legacy();
            telemetry::spawn();

            // Переменные на мосту без NODE_USE_ENV_PROXY или без «[::1]» в
            // NO_PROXY (поставлены версией до них) - дописать, иначе
            // Node-программы ходят напрямую. Первым: он же решает, чьи
            // переменные, и сохраняет NODE_USE_ENV_PROXY человека, пока его
            // не переписала миграция ниже.
            // macOS: агент переменных старого формата (`/bin/sh -c`, виден в
            // «Объектах входа» как безымянный «sh») → `clod-helper --apply-env`.
            // Обе записи включают переменные: отключённую программу не трогаем.
            if !restore::is_off() {
                std::thread::spawn(|| {
                    env_proxy::ensure_node_flag();
                    #[cfg(target_os = "macos")]
                    env_proxy::migrate_legacy_agent();
                });
            }

            // Автозапуск плагина («Clod Helper.plist») → SMAppService. Тоже
            // включение: после «Вернуть как было» его нет.
            if !restore::is_off() {
                std::thread::spawn(autostart::migrate_legacy);
            }

            // «Сайты во всех браузерах»: снять зависшую запись «Подсмотреть»
            // (окно закрыли посреди неё) и освежить метку PAC.
            std::thread::spawn(system_pac::on_startup);

            // Если запущены с флагом --tray (после автозапуска Windows) -
            // прячем главное окно при старте, видна только иконка в трее.
            let args: Vec<String> = std::env::args().collect();
            if args.iter().any(|a| a == "--tray") {
                if let Some(win) = app.get_webview_window("main") {
                    webview_vis::hide(&win);
                }
                set_dock_visible(app.handle(), false);
            }
            // Трей-попап создаётся скрытым (visible:false), но страница в нём
            // при этом считалась видимой и рисовала кадры. Прячем и её.
            if let Some(win) = app.get_webview_window("tray") {
                webview_vis::park(&win);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    // Linux без значка у часов («чистый» GNOME без расширения
                    // AppIndicator): спрятанное окно было бы не вернуть. Там
                    // крестик закрывает программу, мост работает дальше
                    // (служба systemd), а открыть её снова - из меню программ.
                    #[cfg(target_os = "linux")]
                    if window.label() == "main" && !linux::tray_available() {
                        window.app_handle().exit(0);
                        return;
                    }
                    // Close-to-tray: крестик прячет окно, не закрывает приложение.
                    // Полный выход - только через меню трея "Выход".
                    api.prevent_close();
                    webview_vis::defer_hide(window.app_handle(), window.label());
                    if window.label() == "main" {
                        set_dock_visible(window.app_handle(), false);
                    }
                }
                // Трей-попап: light dismiss - потерял фокус → спрятался
                // (паттерн Tailscale/WARP).
                WindowEvent::Focused(false) if window.label() == "tray" => {
                    webview_vis::defer_hide(window.app_handle(), "tray");
                    #[cfg(target_os = "macos")]
                    mac_highlight_tray(window.app_handle(), false);
                }
                // Свернули или развернули главное окно (кнопка в заголовке,
                // панель задач, Win+M): свёрнутое - без страницы.
                WindowEvent::Resized(_) if window.label() == "main" => {
                    webview_vis::defer_sync(window.app_handle(), "main");
                }
                // Страховка: окно получило фокус, а страница почему-то
                // спрятана (его показали в обход webview_vis) - вернуть её,
                // а не держать пустое окно.
                WindowEvent::Focused(true) => {
                    webview_vis::defer_sync(window.app_handle(), window.label());
                }
                _ => {}
            }
        })
        .build(context)
        .unwrap_or_else(|e| startup_failed(e))
        .run(|app, event| {
            // macOS: окно спрятано в трей (close-to-tray), а клик по иконке
            // в Dock должен вернуть его, как у любого mac-приложения.
            #[cfg(target_os = "macos")]
            {
                if let tauri::RunEvent::Reopen { .. } = event {
                    show_main_window(app);
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}

fn setup_tray(app: &tauri::AppHandle) -> tauri::Result<monitor::TrayHandles> {
    // Нативного меню НЕТ намеренно: Windows не даёт его стилизовать, и оно
    // выглядело «как у старых приложух». Вместо него фирменный попап -
    // паттерн Cloudflare WARP. Вся функциональность меню (статус, тест,
    // тумблеры, рестарт/стоп, выход) живёт в попапе.
    // Windows: правый щелчок - попап, двойной левый - главное окно (привычная
    // схема трея). Одиночный левый ничего не делает: иначе перед главным
    // окном мелькал бы попап от первого щелчка двойного.
    // macOS: значок в строке меню - любой щелчок открывает попап.
    let builder = TrayIconBuilder::with_id("main-tray");
    // macOS: сразу монохромная template-иконка (цветная иконка приложения в
    // строке меню выглядит чужеродно); дальше её ведёт monitor.
    #[cfg(target_os = "macos")]
    let builder = builder
        .icon(tauri::image::Image::from_bytes(monitor::MAC_TEMPLATE)?)
        .icon_as_template(true);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.icon(app.default_window_icon().unwrap().clone());
    // Linux: значок у часов (AppIndicator) не сообщает программе о щелчке -
    // только показывает меню. Поэтому там короткое нативное меню, а попап
    // недоступен; всё остальное - в главном окне.
    #[cfg(target_os = "linux")]
    let builder = {
        use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
        let open = MenuItem::with_id(app, "open", "Открыть Clod Helper", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Выйти из Clod Helper", true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&open, &PredefinedMenuItem::separator(app)?, &quit])?;
        builder
            .menu(&menu)
            .on_menu_event(|app, event| match event.id.as_ref() {
                "open" => show_main_window(app),
                "quit" => app.exit(0),
                _ => {}
            })
    };
    let builder = builder.tooltip("Clod Helper");
    #[cfg(not(target_os = "linux"))]
    use tauri::tray::{MouseButtonState, TrayIconEvent};
    #[cfg(not(target_os = "linux"))]
    let builder = builder.on_tray_icon_event(|tray, event| match event {
            #[cfg(target_os = "windows")]
            TrayIconEvent::DoubleClick {
                button: tauri::tray::MouseButton::Left,
                ..
            } => show_main_window(tray.app_handle()),
            #[cfg(target_os = "windows")]
            TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Right,
                button_state: MouseButtonState::Up,
                position,
                rect,
                ..
            } => show_tray_popup(tray.app_handle(), position.x, position.y, rect),
            #[cfg(target_os = "macos")]
            TrayIconEvent::Click {
                button_state: MouseButtonState::Up,
                position,
                rect,
                ..
            } => show_tray_popup(tray.app_handle(), position.x, position.y, rect),
            _ => {}
        });
    let tray = builder.build(app)?;

    Ok(monitor::TrayHandles { tray })
}

/// Показать трей-попап у точки клика (physical px). Позиция: над курсором,
/// правый край примерно под иконкой (таскбар Windows обычно снизу справа);
/// клампится в границы монитора - на случай таскбара сверху/сбоку.
/// macOS: окно попапа - неактивирующая панель, как системные меню строки
/// меню. Обычное окно при показе активирует приложение, а macOS при активации
/// уводит пользователя в пространство с главным окном Clod Helper - поверх
/// полноэкранного приложения меню не появлялось. Поэтому класс окна меняется
/// на подкласс NSPanel (canBecomeKeyWindow = YES), стиль - nonactivatingPanel;
/// плюс: на всех рабочих столах, поверх полноэкранных, уровень всплывающего меню.
#[cfg(target_os = "macos")]
pub(crate) fn mac_popup_window(win: &tauri::WebviewWindow) -> bool {
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
    use objc2::{msg_send, sel};
    use std::sync::OnceLock;

    let Ok(ptr) = win.ns_window() else { return false };
    if ptr.is_null() {
        return false;
    }
    const CAN_JOIN_ALL_SPACES: usize = 1 << 0;
    const STATIONARY: usize = 1 << 4;
    const FULL_SCREEN_AUXILIARY: usize = 1 << 8;
    const NONACTIVATING_PANEL: usize = 1 << 7;
    const POP_UP_MENU_LEVEL: isize = 101;

    static PANEL: OnceLock<Option<&'static AnyClass>> = OnceLock::new();
    let panel = *PANEL.get_or_init(|| {
        extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
            Bool::YES
        }
        let sup = AnyClass::get(c"NSPanel")?;
        let mut b = ClassBuilder::new(c"ClodHelperTrayPanel", sup)?;
        // SAFETY: сигнатура совпадает с -[NSWindow canBecomeKeyWindow].
        unsafe {
            b.add_method(sel!(canBecomeKeyWindow), yes as extern "C-unwind" fn(_, _) -> _);
        }
        Some(b.register())
    });
    let Some(panel) = panel else { return false };

    // SAFETY: ns_window() - живой NSWindow этого окна; вызов на главном потоке
    // (обработчик событий трея исполняется в цикле событий). Подкласс NSPanel
    // не добавляет ivar'ов, поэтому смена класса безопасна (так делает и
    // tauri-nspanel); делегат окна (события фокуса) остаётся прежним.
    unsafe {
        let w = &*(ptr as *const AnyObject);
        if !std::ptr::eq(w.class(), panel) {
            AnyObject::set_class(w, panel);
        }
        let mask: usize = msg_send![w, styleMask];
        let _: () = msg_send![w, setStyleMask: mask | NONACTIVATING_PANEL];
        let _: () = msg_send![w, setHidesOnDeactivate: false];
        let behavior = CAN_JOIN_ALL_SPACES | STATIONARY | FULL_SCREEN_AUXILIARY;
        let _: () = msg_send![w, setCollectionBehavior: behavior];
        let _: () = msg_send![w, setLevel: POP_UP_MENU_LEVEL];
    }
    true
}

/// macOS: значок в строке меню «нажат», пока открыт попап - как у системных
/// меню; вместе с панелью под ним это читается как одно целое.
#[cfg(target_os = "macos")]
fn mac_highlight_tray(app: &tauri::AppHandle, on: bool) {
    let Some(tray) = app.tray_by_id("main-tray") else { return };
    let _ = tray.with_inner_tray_icon(move |t| {
        let Some(item) = t.ns_status_item() else { return };
        // SAFETY: живой NSStatusItem трея; вызов на главном потоке.
        unsafe {
            let item = &*(objc2::rc::Retained::as_ptr(&item) as *const objc2::runtime::AnyObject);
            let button: *const objc2::runtime::AnyObject = objc2::msg_send![item, button];
            if let Some(button) = button.as_ref() {
                let _: () = objc2::msg_send![button, highlight: on];
            }
        }
    });
}

/// macOS: показать поверх всего, не делая окно ключевым (уведомление не
/// забирает ввод у программы, где человек печатает).
#[cfg(target_os = "macos")]
pub(crate) fn mac_order_front(win: &tauri::WebviewWindow) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    let Ok(ptr) = win.ns_window() else { return };
    if ptr.is_null() {
        return;
    }
    // SAFETY: живой NSWindow этого окна, главный поток (вызывается из
    // обработчиков событий приложения).
    unsafe {
        let w = &*(ptr as *const AnyObject);
        let _: () = msg_send![w, orderFrontRegardless];
    }
}

/// macOS: показать панель поверх всего и сделать её ключевой - без
/// активации приложения (никакого переключения рабочих столов).
#[cfg(target_os = "macos")]
fn mac_show_panel(win: &tauri::WebviewWindow) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    let Ok(ptr) = win.ns_window() else { return };
    if ptr.is_null() {
        return;
    }
    // SAFETY: см. mac_popup_window.
    unsafe {
        let w = &*(ptr as *const AnyObject);
        let _: () = msg_send![w, orderFrontRegardless];
        let _: () = msg_send![w, makeKeyWindow];
    }
}

#[cfg(not(target_os = "linux"))]
fn show_tray_popup(app: &tauri::AppHandle, cx: f64, cy: f64, icon: tauri::Rect) {
    // Окна умерли вместе с движком и сами не поднялись - поднять сейчас
    // (главное окно - как было); попап - следующим щелчком. Окно на
    // странице ошибки - перезагрузить.
    #[cfg(target_os = "windows")]
    if webview_guard::revive(app, false) {
        return;
    }
    // Окно объявлено в tauri.conf.json и создаётся при старте; если его нет
    // (создание упало) - создаём на лету, иначе клик по трею «молчит».
    let win = match app.get_webview_window("tray") {
        Some(w) => w,
        None => {
            match tauri::WebviewWindowBuilder::new(
                app,
                "tray",
                tauri::WebviewUrl::App("index.html?view=tray".into()),
            )
            .title("Clod Helper")
            .inner_size(332.0, 460.0)
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .focused(false)
            .build()
            {
                Ok(w) => w,
                Err(e) => {
                    tracing::warn!("не удалось создать окно трей-попапа: {e}");
                    return;
                }
            }
        }
    };
    // Повторный клик при открытом попапе: blur уже спрятал его до того, как
    // пришёл Click, так что здесь попап почти всегда скрыт - просто покажем.
    // Позиция над курсором + кламп в границы монитора клика.
    let place = |w: f64, h: f64| -> (f64, f64) {
        let mut x = cx - w + 24.0;
        let mut y = cy - h - 8.0;
        if let Ok(monitors) = win.available_monitors() {
            let m = monitors.iter().find(|m| {
                let p = m.position();
                let s = m.size();
                cx >= p.x as f64
                    && cx < p.x as f64 + s.width as f64
                    && cy >= p.y as f64
                    && cy < p.y as f64 + s.height as f64
            });
            if let Some(m) = m {
                let (mx, my) = (m.position().x as f64, m.position().y as f64);
                let (mw, mh) = (m.size().width as f64, m.size().height as f64);
                x = x.clamp(mx + 8.0, (mx + mw - w - 8.0).max(mx + 8.0));
                // Таскбар сверху: клик в верхней трети экрана → попап под курсором.
                if y < my + 8.0 {
                    y = cy + 16.0;
                }
                y = y.clamp(my + 8.0, (my + mh - h - 8.0).max(my + 8.0));
            }
        }
        (x, y)
    };

    // macOS: значок - в строке меню сверху. Попап висит прямо под ним, по
    // центру значка, как системные меню; поверх всех рабочих столов и
    // полноэкранных приложений (иначе macOS открывал его на «своём» столе).
    #[cfg(target_os = "macos")]
    {
        let _ = (cx, cy, &place);
        let panel = mac_popup_window(&win);
        let scale = win.scale_factor().unwrap_or(2.0);
        let ip: tauri::PhysicalPosition<f64> = icon.position.to_physical(scale);
        let is: tauri::PhysicalSize<f64> = icon.size.to_physical(scale);
        let w = win.outer_size().map(|s| s.width as f64).unwrap_or(332.0 * scale);
        let mut x = ip.x + is.width / 2.0 - w / 2.0;
        // Вплотную к строке меню: значок занимает её по высоте, а зазор в
        // пару точек даёт сама панель (отступ сверху в TrayPopup).
        let y = ip.y + is.height;
        if let Ok(Some(m)) = win.monitor_from_point(ip.x, ip.y) {
            let (mx, mw) = (m.position().x as f64, m.size().width as f64);
            x = x.clamp(mx + 6.0 * scale, (mx + mw - w - 6.0 * scale).max(mx));
        }
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
        if panel {
            mac_show_panel(&win);
            mac_highlight_tray(app, true);
        } else {
            webview_vis::show(&win);
            let _ = win.set_focus();
        }
    }
    // Windows: трей внизу - попап над курсором, клампится в монитор клика.
    #[cfg(not(target_os = "macos"))]
    {
        let _ = icon;
        let size = win.outer_size().unwrap_or(tauri::PhysicalSize::new(332, 460));
        let (x, y) = place(size.width as f64, size.height as f64);
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
        // Смешанные DPI: перенос окна на монитор с другим масштабом меняет его
        // physical-размер - первый кламп считался по старому. Перемеряем и, если
        // размер сменился, позиционируем ещё раз по фактическому.
        if let Ok(after) = win.outer_size() {
            if after.width != size.width || after.height != size.height {
                let (x2, y2) = place(after.width as f64, after.height as f64);
                let _ = win.set_position(tauri::PhysicalPosition::new(x2, y2));
            }
        }
        webview_vis::show(&win);
        let _ = win.set_focus();
    }
}

/// macOS: иконка в Dock - только пока видно главное окно (как у менюбар-
/// утилит). Без этого после автозапуска с --tray в Dock висела иконка без окна.
pub(crate) fn set_dock_visible(app: &tauri::AppHandle, visible: bool) {
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_dock_visibility(visible);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, visible);
    }
}

/// Показать главное окно (меню трея, Dock, кнопка в трей-попапе).
/// Ссылки clodhelper://add?key=...: при холодном старте (ссылка в
/// аргументах на Windows, событие открытия на macOS) и в уже запущенной
/// программе. Сама ссылка ничего не добавляет - только показывает окно.
fn setup_deep_link(app: &tauri::AppHandle) {
    use tauri_plugin_deep_link::DeepLinkExt;
    let dl = app.deep_link();
    // Схему в реестр пишет установщик; здесь - починка, если запись стёрли
    // или программу перенесли. Отладочная сборка запись не трогает, чтобы не
    // перехватить ссылки у установленной программы (CLOD_DEEPLINK_REGISTER=1
    // - зарегистрировать и её). На macOS схема живёт в Info.plist, на Linux
    // - в ярлыке из пакета .deb (MimeType и %u, src-tauri/linux).
    #[cfg(windows)]
    if !cfg!(debug_assertions) || std::env::var("CLOD_DEEPLINK_REGISTER").is_ok_and(|v| v == "1") {
        if let Err(e) = dl.register_all() {
            tracing::warn!("deep-link: регистрация схемы: {e}");
        }
    }
    if let Ok(Some(urls)) = dl.get_current() {
        shop::on_links(app, urls.iter().map(|u| u.to_string()));
    }
    let handle = app.clone();
    dl.on_open_url(move |e| shop::on_links(&handle, e.urls().iter().map(|u| u.to_string())));
}

pub(crate) fn show_main_window(app: &tauri::AppHandle) {
    // Окна умерли вместе с движком и сами не поднялись - создать заново,
    // главное сразу на экране. Пересоздаются прямо сейчас - откроется, когда
    // будет готово.
    #[cfg(target_os = "windows")]
    if webview_guard::revive(app, true) {
        return;
    }
    if let Some(win) = app.get_webview_window("main") {
        set_dock_visible(app, true);
        webview_vis::show(&win);
        let _ = win.unminimize();
        // Окно после сбоя движка создано в трее, а до сбоя было развёрнутым.
        #[cfg(target_os = "windows")]
        if webview_guard::take_maximize_on_show() {
            let _ = win.maximize();
        }
        let _ = win.set_focus();
    }
}
