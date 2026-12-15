//! Новые правила моста без перезапуска, когда мост это умеет.
//!
//! Мост ≥1.19 сам перечитывает bridge-rules.json (раз в секунду) и отдаёт в
//! /healthz отпечаток применённого текста (`rules_digest`). Программа пишет
//! файл и ждёт этот отпечаток. Перезапуск - только если мост старый, не
//! подтвердил правила или правила меняют то, что должно смениться у всех
//! соединений сразу. Перезапуск рвёт все открытые соединения: ответы Claude
//! Code, звонки и загрузки в WhatsApp.

use std::time::{Duration, Instant};

use serde_json::Value;

/// Как применить переписанный файл правил к работающему мосту.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Apply {
    /// Файл не менялся или мост не работает: правила возьмёт его запуск
    /// (на паузе перезапуск снял бы паузу).
    Nothing,
    /// Мост перечитывает файл сам, открытые соединения не рвутся.
    Reload,
    /// Перезапуск моста, как раньше.
    Restart,
}

/// Решение по прежнему и новому тексту правил. `alive` - мост отвечает,
/// `hot` - он сам перечитывает правила (в /healthz есть rules_digest).
pub fn plan(old: Option<&str>, new: &str, alive: bool, hot: bool) -> Apply {
    if old == Some(new) || !alive {
        Apply::Nothing
    } else if !hot || needs_cut(old, new) {
        Apply::Restart
    } else {
        Apply::Reload
    }
}

/// Правила меняют то, что должно смениться у всех соединений сразу:
/// режим (всё через прокси или только нужное), список прокси (индексы
/// правил значат уже другие прокси) или прокси AI-сервиса и Telegram. Их
/// выходной IP не должен двоиться: старые соединения на прежнем прокси,
/// новые на другом - так сервис видит скачки IP. Новые домены и прокси
/// программ из магазина (WhatsApp) - не повод рвать всё. Прежний текст
/// неизвестен или не читается - перезапуск, как раньше.
fn needs_cut(old: Option<&str>, new: &str) -> bool {
    let parse = |t: &str| serde_json::from_str::<Value>(t).ok();
    let (Some(old), Some(new)) = (old.and_then(parse), parse(new)) else {
        return true;
    };
    if old.get("mode") != new.get("mode") || old.get("pool") != new.get("pool") {
        return true;
    }
    let pin = |v: &Value, d: &str| v.get("assignments").and_then(|a| a.get(d)).cloned();
    crate::site_rule::ai_domains().iter().any(|d| pin(&old, d) != pin(&new, d))
}

/// Отпечаток текста правил - как считает мост (FNV-1a, 64 бита, hex).
/// Формула общая с мостом (rules_digest в bridge/src/main.rs).
pub fn digest(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Прокси без пароля: «схема://логин@адрес:порт» - как pool_key моста.
fn pool_key(raw: &str) -> String {
    let raw = raw.trim();
    let Some((scheme, rest)) = raw.split_once("://") else {
        return raw.to_string();
    };
    match rest.rsplit_once('@') {
        Some((userinfo, host)) => {
            let user = userinfo.split_once(':').map_or(userinfo, |(u, _)| u);
            format!("{scheme}://{user}@{host}")
        }
        None => raw.to_string(),
    }
}

/// Отпечаток списка прокси моста (пул, затем резервы) для поля «pool»
/// rules-файла. Без паролей; формула общая с мостом (pool_digest).
pub fn pool_digest(upstreams: &[String]) -> String {
    digest(&upstreams.iter().map(|u| pool_key(u)).collect::<Vec<_>>().join("\n"))
}

/// Мост сам перечитывает правила: в /healthz есть rules_digest (строка).
/// Нет поля - мост старше 1.19; null - мост запущен без файла правил.
pub fn hot(health: Option<&Value>) -> bool {
    health.and_then(|h| h.get("rules_digest")).is_some_and(Value::is_string)
}

/// Чем кончилось ожидание новых правил.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Мост отдаёт отпечаток нового текста.
    Applied,
    /// Файл уже переписан снова (другое изменение): применит тот, кто писал.
    Superseded,
    /// Мост перестал отвечать: правила возьмёт его запуск.
    Gone,
    /// Мост сменился на старый, без перечитывания.
    Unsupported,
    /// Мост работает, но правила за отведённое время не подтвердил.
    Stuck,
}

impl Wait {
    /// Нужен ли после такого ожидания перезапуск.
    pub fn needs_restart(self) -> bool {
        matches!(self, Wait::Unsupported | Wait::Stuck)
    }
}

/// Ждать, пока мост подтвердит текст с отпечатком `want`. `health` -
/// /healthz общего входа (None - не ответил), `on_disk` - отпечаток файла
/// сейчас, `alive` - порт моста открыт. Опрос - раз в `step`.
pub fn wait_applied(
    want: &str,
    within: Duration,
    step: Duration,
    mut health: impl FnMut() -> Option<Value>,
    mut on_disk: impl FnMut() -> Option<String>,
    mut alive: impl FnMut() -> bool,
) -> Wait {
    let deadline = Instant::now() + within;
    loop {
        if on_disk().as_deref() != Some(want) {
            return Wait::Superseded;
        }
        if let Some(h) = health() {
            match h.get("rules_digest") {
                Some(Value::String(d)) if d == want => return Wait::Applied,
                Some(Value::String(_)) => {}
                _ => return Wait::Unsupported,
            }
        }
        if Instant::now() >= deadline {
            return if alive() { Wait::Stuck } else { Wait::Gone };
        }
        std::thread::sleep(step);
    }
}

/// Сколько ждать подтверждения. Мост смотрит на файл раз в секунду - запас
/// на медленный диск и занятый процессор.
const CONFIRM_WITHIN: Duration = Duration::from_secs(6);
const CONFIRM_STEP: Duration = Duration::from_millis(200);

fn health_now() -> Option<Value> {
    crate::monitor::fetch_healthz_port(crate::shim::LISTEN_PORT, Duration::from_millis(500))
}

/// Записать правила по настройкам и применить к работающему мосту.
pub fn refresh() -> Result<Apply, String> {
    apply(&crate::tasks::write_rules()?)
}

/// Применить уже записанные правила: перечитыванием, если мост это умеет,
/// иначе перезапуском. Мост не работает (пауза, остановлен) - не трогаем.
pub fn apply(w: &crate::tasks::RulesWrite) -> Result<Apply, String> {
    if !w.changed() {
        return Ok(Apply::Nothing);
    }
    let alive = crate::shim::port_alive();
    let health = if alive { health_now() } else { None };
    match plan(w.old.as_deref(), &w.new, alive, hot(health.as_ref())) {
        Apply::Nothing => Ok(Apply::Nothing),
        Apply::Reload => {
            let want = digest(&w.new);
            let waited = wait_applied(
                &want,
                CONFIRM_WITHIN,
                CONFIRM_STEP,
                health_now,
                || std::fs::read_to_string(&w.path).ok().map(|t| digest(&t)),
                crate::shim::port_alive,
            );
            match waited {
                Wait::Applied => tracing::info!("правила моста применены без перезапуска"),
                Wait::Superseded => tracing::info!("правила моста переписаны снова - применит следующее изменение"),
                Wait::Gone => tracing::info!("мост не отвечает - новые правила возьмёт его запуск"),
                Wait::Unsupported | Wait::Stuck => {}
            }
            if !waited.needs_restart() {
                return Ok(Apply::Reload);
            }
            tracing::warn!("мост не подтвердил новые правила ({waited:?}) - перезапуск");
            crate::shim::restart().map(|_| Apply::Restart)
        }
        Apply::Restart => crate::shim::restart().map(|_| Apply::Restart),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules(mode: &str, assignments: Value, domains: &[&str]) -> String {
        serde_json::to_string_pretty(&json!({
            "mode": mode,
            "proxy_domains": domains,
            "assignments": assignments,
            "fallbacks": {},
            "block_domains": [],
            "pool": "6e17180042b04364",
        }))
        .unwrap()
    }

    /// Отпечаток совпадает с мостом (те же контрольные значения FNV-1a).
    #[test]
    fn digest_matches_bridge() {
        assert_eq!(digest(""), "cbf29ce484222325");
        assert_eq!(digest("a"), "af63dc4c8601ec8c");
        assert_eq!(digest("foobar"), "85944171f73967e8");
    }

    /// Добавили или убрали WhatsApp: новые домены и прокси его группы -
    /// мост перечитывает файл сам, без перезапуска.
    #[test]
    fn store_app_rows_reload_without_restart() {
        let before = rules("smart", json!({"claude.ai": 1, "anthropic.com": 1}), &["claude.ai"]);
        let added = rules(
            "smart",
            json!({"claude.ai": 1, "anthropic.com": 1, "whatsapp.net": 0, "whatsapp.com": 0}),
            &["claude.ai", "whatsapp.com", "whatsapp.net"],
        );
        assert_eq!(plan(Some(&before), &added, true, true), Apply::Reload);
        assert_eq!(plan(Some(&added), &before, true, true), Apply::Reload, "убрали строку");
        // Прокси группы программы сменился (прежний её не пускал).
        let moved = rules(
            "smart",
            json!({"claude.ai": 1, "anthropic.com": 1, "whatsapp.net": 2, "whatsapp.com": 2}),
            &["claude.ai", "whatsapp.com", "whatsapp.net"],
        );
        assert_eq!(plan(Some(&added), &moved, true, true), Apply::Reload);
    }

    /// Старый мост не умеет перечитывать правила - перезапуск, как раньше.
    /// Мост не работает (пауза) - не трогаем. Текст тот же - ничего.
    #[test]
    fn old_or_stopped_bridge_keeps_previous_behavior() {
        let before = rules("smart", json!({}), &[]);
        let after = rules("smart", json!({"whatsapp.net": 0}), &["whatsapp.net"]);
        assert_eq!(plan(Some(&before), &after, true, false), Apply::Restart);
        assert_eq!(plan(Some(&before), &after, false, true), Apply::Nothing);
        assert_eq!(plan(Some(&before), &after, false, false), Apply::Nothing);
        assert_eq!(plan(Some(&after), &after, true, true), Apply::Nothing);
        assert_eq!(plan(None, &after, true, true), Apply::Restart, "прежний текст неизвестен");
        assert_eq!(plan(Some("{oops"), &after, true, true), Apply::Restart);
    }

    /// Режим и прокси AI-сервисов меняются у всех соединений сразу.
    #[test]
    fn mode_and_ai_service_proxy_need_restart() {
        let base = rules("smart", json!({"claude.ai": 1, "anthropic.com": 1}), &[]);
        assert_eq!(plan(Some(&base), &base.replace("smart", "all"), true, true), Apply::Restart);
        let moved = rules("smart", json!({"claude.ai": 0, "anthropic.com": 0}), &[]);
        assert_eq!(plan(Some(&base), &moved, true, true), Apply::Restart);
        let unpinned = rules("smart", json!({}), &[]);
        assert_eq!(plan(Some(&base), &unpinned, true, true), Apply::Restart, "Claude ушёл с прокси №1");
        let telegram = rules("smart", json!({"claude.ai": 1, "anthropic.com": 1, "telegram.org": 2}), &[]);
        assert_eq!(plan(Some(&base), &telegram, true, true), Apply::Restart);
    }

    /// Отпечаток списка прокси совпадает с мостом и не зависит от паролей.
    #[test]
    fn pool_digest_matches_bridge() {
        let list = ["http://user:secret@10.0.0.1:8000".to_string(), "socks5://10.0.0.2:1080".to_string()];
        assert_eq!(pool_digest(&list), "6a2799f19196b2c4");
        let other = ["http://user:other@10.0.0.1:8000".to_string(), list[1].clone()];
        assert_eq!(pool_digest(&other), pool_digest(&list));
        assert_eq!(pool_digest(&["http://127.0.0.1:1".into(), "http://127.0.0.1:2".into()]), "6e17180042b04364");
        assert_eq!(pool_key("http://u:p@ss@h.invalid:3"), "http://u@h.invalid:3");
    }

    /// Сменился список прокси - индексы правил значат другие прокси:
    /// только перезапуск.
    #[test]
    fn proxy_list_change_needs_restart() {
        let base = rules("smart", json!({"claude.ai": 1}), &[]);
        let other = base.replace("6e17180042b04364", "6a2799f19196b2c4");
        assert_eq!(plan(Some(&base), &other, true, true), Apply::Restart);
    }

    #[test]
    fn hot_reload_is_detected_by_healthz_field() {
        assert!(hot(Some(&json!({"rules_digest": "cbf29ce484222325"}))));
        assert!(!hot(Some(&json!({"rules_digest": null}))), "мост без файла правил");
        assert!(!hot(Some(&json!({"version": "1.18.2"}))), "старый мост");
        assert!(!hot(None));
    }

    fn waited(
        health: Vec<Option<Value>>,
        disk: &'static str,
        alive: bool,
        within: Duration,
    ) -> Wait {
        let mut health = health.into_iter();
        wait_applied(
            "new",
            within,
            Duration::from_millis(1),
            move || health.next().flatten(),
            move || Some(disk.to_string()),
            move || alive,
        )
    }

    /// Ожидание подтверждения: что делать дальше в каждом исходе.
    #[test]
    fn waiting_for_confirmation() {
        let at = |d: &str| Some(json!({ "rules_digest": d }));
        let long = Duration::from_secs(5);
        assert_eq!(waited(vec![at("old"), None, at("new")], "new", true, long), Wait::Applied);
        assert_eq!(waited(vec![at("old")], "newer", true, long), Wait::Superseded);
        assert_eq!(waited(vec![Some(json!({"version": "1.18.2"}))], "new", true, long), Wait::Unsupported);
        assert_eq!(waited(vec![at("old")], "new", true, Duration::ZERO), Wait::Stuck);
        assert_eq!(waited(vec![None], "new", false, Duration::ZERO), Wait::Gone);
        assert!(!Wait::Applied.needs_restart() && !Wait::Superseded.needs_restart() && !Wait::Gone.needs_restart());
        assert!(Wait::Stuck.needs_restart() && Wait::Unsupported.needs_restart());
    }
}
