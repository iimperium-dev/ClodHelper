//! Подключённое приложение открылось мимо прокси: уведомление в углу,
//! клик - перезапуск через мост.
//!
//! Так бывает после перезагрузки: macOS (и Windows) сами открывают программы,
//! которые были открыты до неё, без флага `--proxy-server`. ChatGPT и свои
//! приложения тогда идут напрямую, с настоящего IP. Пока окно программы
//! закрыто, на странице «Приложения» этого никто не видит.
//!
//! Решение по живым соединениям (traffic::snapshot), как и статус на
//! странице «Приложения»: всё мимо моста и ничего через мост. Две проверки
//! подряд, чтобы не сработать на случайном соединении. Об одном и том же
//! запуске приложения говорим один раз: заново - после того, как оно
//! закрылось или пошло через мост.

use std::collections::{HashMap, HashSet};

use tauri::AppHandle;

use crate::apps::AppProfile;
use crate::traffic::AppTraffic;

/// Начало id уведомления; дальше - id приложений через запятую.
pub const TOAST_PREFIX: &str = "bypass-";

/// Telegram подключают в нём самом (окно «Добавить прокси» по кнопке), его
/// путь видно в «Приложениях» - уведомление с перезапуском ему не поможет.
/// VS Code ходит к своим серверам напрямую по замыслу: прокси нужен только
/// терминалу и расширениям (переменные окружения).
const SKIP: &[&str] = &["telegram", "vscode"];

/// Столько проверок подряд приложение должно идти мимо моста.
const STREAK: u8 = 2;

#[derive(Default)]
pub struct Watch {
    streak: HashMap<String, u8>,
    told: HashSet<String>,
}

impl Watch {
    /// Какие приложения назвать в уведомлении сейчас.
    pub fn due(&mut self, profiles: &[AppProfile], traffic: &[AppTraffic]) -> Vec<String> {
        let mut out = Vec::new();
        for p in profiles.iter().filter(|p| watched(p)) {
            let t = traffic.iter().find(|t| t.id == p.id);
            let running = t.is_some_and(|t| t.running);
            if !running {
                self.streak.remove(&p.id);
                self.told.remove(&p.id);
                continue;
            }
            let t = t.expect("running implies some");
            if t.direct > 0 && t.via_bridge == 0 {
                let n = self.streak.entry(p.id.clone()).or_insert(0);
                *n = n.saturating_add(1);
                if *n >= STREAK && self.told.insert(p.id.clone()) {
                    out.push(p.id.clone());
                }
            } else {
                self.streak.remove(&p.id);
                if t.via_bridge > 0 && t.direct == 0 {
                    self.told.remove(&p.id);
                }
            }
        }
        out
    }
}

/// Только программы, которые человек выбрал (в списке и включены): о
/// найденных, но не выбранных, Clod Helper молчит.
fn watched(p: &AppProfile) -> bool {
    p.enabled && !p.hidden && !p.no_proxy && !SKIP.contains(&p.id.as_str())
}

/// Браузер подключён только для сайтов из списка (или только для AI):
/// остальные сайты в нём и должны идти напрямую. Прямые соединения при
/// пустом мосте тут обычное дело - человек просто открыл сайт не из списка.
fn browser_direct_by_design(p: &AppProfile) -> bool {
    crate::apps::is_chromium_browser(p) && crate::apps::browser_mode(p) != "all"
}

/// Заголовок и подпись уведомления. `restart` - клик перезапустит программы;
/// для браузеров клик только открывает Clod Helper: закрыть браузер с
/// вкладками без вопроса - слишком неожиданно.
pub fn toast_text(names: &[String], restart: bool) -> (String, &'static str) {
    let title = match names {
        [one] => format!("{one} открыт мимо прокси"),
        [a, b] => format!("{a} и {b} открыты мимо прокси"),
        [first, rest @ ..] => format!("{first} и ещё {} открыты мимо прокси", rest.len()),
        [] => String::new(),
    };
    let sub = if restart { "Нажмите, чтобы перезапустить через прокси" } else { "Нажмите, чтобы открыть Clod Helper" };
    (title, sub)
}

/// Клик по уведомлению только открывает Clod Helper, без перезапуска:
/// браузер (вкладки), окно на движке Edge из магазина (в нём может идти
/// звонок, а без настройки Windows перезапуск не поможет).
fn opens_window(p: &AppProfile) -> bool {
    crate::apps::is_chromium_browser(p) || crate::store_apps::opens_window_instead(p)
}

/// Есть ли что проверять: подключённое приложение, кроме браузеров «только
/// сайты» (их не проверяем вовсе, см. browser_direct_by_design).
fn any_to_check(profiles: &[AppProfile]) -> bool {
    profiles.iter().any(|p| watched(p) && !browser_direct_by_design(p))
}

/// Проверить и, если пора, показать уведомление.
pub fn check(app: &AppHandle, watch: &mut Watch) {
    // Сначала сохранённые профили, а поиск установленных программ
    // (load_with_presets) - только если есть что проверять. Иначе он шёл
    // каждые 30 секунд весь день, даже когда ничего не подключено.
    // Встроенные профили приходят выключенными, поэтому подключённый
    // профиль всегда уже лежит в настройках.
    if !any_to_check(&crate::settings::load().app_profiles) {
        return;
    }
    let mut s = crate::settings::load_with_presets();
    // Браузеры «только сайты» не проверяем вовсе (см. browser_direct_by_design).
    s.app_profiles.retain(|p| !(watched(p) && browser_direct_by_design(p)));
    if !s.app_profiles.iter().any(watched) {
        return;
    }
    let traffic = crate::traffic::snapshot(&s.app_profiles);
    let ids = watch.due(&s.app_profiles, &traffic);
    if ids.is_empty() {
        return;
    }
    let names: Vec<String> = ids
        .iter()
        .filter_map(|id| s.app_profiles.iter().find(|p| &p.id == id).map(|p| p.name.clone()))
        .collect();
    tracing::info!("мимо моста после открытия не через программу: {}", ids.join(", "));
    let restart = !ids.iter().any(|id| s.app_profiles.iter().any(|p| &p.id == id && opens_window(p)));
    let (title, sub) = toast_text(&names, restart);
    let id = format!("{TOAST_PREFIX}{}", ids.join(","));
    crate::update_notify::show_toast_text(app, &id, &title, sub);
}

/// Клик по уведомлению: перезапустить названные приложения через мост.
/// Не вышло - главное окно (там статус и кнопка) и причина в уведомлении.
pub fn relaunch_from_toast(app: &AppHandle, id: &str) {
    let ids: Vec<String> = id
        .strip_prefix(TOAST_PREFIX)
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let app = app.clone();
    std::thread::spawn(move || {
        let profiles = crate::settings::load_with_presets().app_profiles;
        // Среди названных есть браузер или окно на движке Edge: не закрываем
        // его, а открываем Clod Helper - там статус и кнопка.
        if ids.iter().any(|id| profiles.iter().any(|p| &p.id == id && opens_window(p))) {
            crate::show_main_window(&app);
            return;
        }
        let mut errors = Vec::new();
        for id in ids {
            let Some(p) = profiles.iter().find(|p| p.id == id) else { continue };
            let r = crate::apps::relaunch(p);
            crate::commands::report_launch_failure(&r, p.builtin, "bypass_watch::relaunch");
            if let Err(e) = r {
                errors.push(e);
            }
        }
        if !errors.is_empty() {
            crate::show_main_window(&app);
            use tauri_plugin_notification::NotificationExt;
            let _ = app
                .notification()
                .builder()
                .title("Clod Helper")
                .body(errors.join("\n"))
                .show();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, enabled: bool) -> AppProfile {
        let mut p = crate::apps::builtin_presets().into_iter().next().expect("есть профиль");
        p.id = id.into();
        p.name = id.into();
        p.enabled = enabled;
        p.hidden = false;
        p
    }

    fn t(id: &str, running: bool, via: u32, direct: u32) -> AppTraffic {
        AppTraffic { id: id.into(), running, via_bridge: via, direct, ..Default::default() }
    }

    #[test]
    fn tells_once_after_two_checks_and_again_after_restart() {
        let ps = [profile("codex", true)];
        let mut w = Watch::default();
        assert!(w.due(&ps, &[t("codex", true, 0, 3)]).is_empty());
        assert_eq!(w.due(&ps, &[t("codex", true, 0, 3)]), ["codex"]);
        assert!(w.due(&ps, &[t("codex", true, 0, 3)]).is_empty(), "второй раз про тот же запуск не говорим");
        // Закрыли и снова открыли мимо моста - скажем снова.
        assert!(w.due(&ps, &[t("codex", false, 0, 0)]).is_empty());
        assert!(w.due(&ps, &[t("codex", true, 0, 1)]).is_empty());
        assert_eq!(w.due(&ps, &[t("codex", true, 0, 1)]), ["codex"]);
    }

    #[test]
    fn going_through_bridge_resets() {
        let ps = [profile("custom-1", true)];
        let mut w = Watch::default();
        w.due(&ps, &[t("custom-1", true, 0, 2)]);
        assert_eq!(w.due(&ps, &[t("custom-1", true, 0, 2)]), ["custom-1"]);
        // Перезапустили через мост, потом снова открыли мимо.
        assert!(w.due(&ps, &[t("custom-1", true, 4, 0)]).is_empty());
        w.due(&ps, &[t("custom-1", true, 0, 2)]);
        assert_eq!(w.due(&ps, &[t("custom-1", true, 0, 2)]), ["custom-1"]);
    }

    #[test]
    fn quiet_for_partial_idle_disabled_and_skipped() {
        let ps = [profile("codex", false), profile("claude-desktop", true), profile("telegram", true), profile("vscode", true)];
        let mut w = Watch::default();
        for _ in 0..3 {
            let tr = [
                t("codex", true, 0, 5),          // не подключён в программе
                t("claude-desktop", true, 2, 1), // частично: это уже видно на странице
                t("telegram", true, 0, 5),       // у Telegram своё окно
                t("vscode", true, 0, 5),         // VS Code напрямую по замыслу
            ];
            assert!(w.due(&ps, &tr).is_empty());
        }
        let mut w = Watch::default();
        for _ in 0..3 {
            assert!(w.due(&ps, &[t("claude-desktop", true, 0, 0)]).is_empty(), "без соединений молчим");
        }
    }

    #[test]
    fn interrupted_streak_starts_over() {
        let ps = [profile("codex", true)];
        let mut w = Watch::default();
        w.due(&ps, &[t("codex", true, 0, 1)]);
        w.due(&ps, &[t("codex", true, 0, 0)]);
        assert!(w.due(&ps, &[t("codex", true, 0, 1)]).is_empty());
        assert_eq!(w.due(&ps, &[t("codex", true, 0, 1)]), ["codex"]);
    }

    #[test]
    fn toast_names_one_two_many() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(toast_text(&s(&["ChatGPT Codex"]), true).0, "ChatGPT Codex открыт мимо прокси");
        assert_eq!(toast_text(&s(&["ChatGPT Codex", "Claude Desktop"]), true).0, "ChatGPT Codex и Claude Desktop открыты мимо прокси");
        assert_eq!(toast_text(&s(&["A", "B", "C"]), true).0, "A и ещё 2 открыты мимо прокси");
        assert_eq!(toast_text(&s(&["Google Chrome"]), false).1, "Нажмите, чтобы открыть Clod Helper");
    }

    #[test]
    fn sites_only_browser_is_not_watched() {
        let mut chrome = profile("custom-chrome", true);
        chrome.exe_path = Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe".into());
        chrome.full_proxy = Some(false);
        chrome.proxy = None;
        assert!(crate::apps::is_chromium_browser(&chrome));
        assert!(browser_direct_by_design(&chrome), "только сайты: прямые соединения - норма");
        chrome.full_proxy = Some(true);
        assert!(!browser_direct_by_design(&chrome), "весь трафик: мимо моста - повод сказать");
    }

    /// WhatsApp из магазина: уведомление не закрывает его (звонок), а
    /// открывает Clod Helper.
    #[test]
    fn store_window_is_never_closed_from_the_toast() {
        let mut wa = profile("custom-3", true);
        wa.builtin = false;
        wa.kind = crate::apps::LaunchKind::Msix;
        wa.exe_path = None;
        wa.app_id = Some("Nope.NotInstalled_abcdefghijklm!App".into());
        assert!(opens_window(&wa), "способ неизвестен - не закрываем");
        assert!(!opens_window(&profile("codex", true)));
    }

    #[test]
    fn nothing_to_check_without_connected_apps() {
        assert!(!any_to_check(&[]));
        let mut hidden = profile("codex", true);
        hidden.hidden = true;
        let quiet = [profile("codex", false), hidden, profile("telegram", true), profile("vscode", true)];
        assert!(!any_to_check(&quiet), "выключенные, убранные и SKIP - поиск программ не нужен");
        assert!(any_to_check(&[profile("codex", false), profile("custom-1", true)]));
        // Подключён только браузер «только сайты» - его не проверяем,
        // значит и поиск программ не нужен. Весь трафик - уже нужен.
        let mut chrome = profile("custom-chrome", true);
        chrome.exe_path = Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe".into());
        chrome.full_proxy = Some(false);
        chrome.proxy = None;
        assert!(!any_to_check(&[chrome.clone()]), "браузер «только сайты» - нечего проверять");
        chrome.full_proxy = Some(true);
        assert!(any_to_check(&[chrome]));
    }

    /// check() смотрит сохранённые профили до поиска программ: встроенный
    /// профиль, включённый с самого начала, проверка бы не увидела.
    #[test]
    fn builtin_presets_come_disabled() {
        for p in crate::apps::builtin_presets() {
            assert!(!p.enabled, "{} включён по умолчанию", p.id);
        }
    }
}
