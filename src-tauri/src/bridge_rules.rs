//! Новые правила моста без перезапуска, когда мост это умеет.
//!
//! Мост ≥1.19 сам перечитывает bridge-rules.json (раз в секунду) и отдаёт в
//! /healthz отпечаток применённого текста (`rules_digest`). Программа пишет
//! файл и ждёт этот отпечаток. Перезапуск - только если мост старый, не
//! подтвердил правила или правила меняют то, что должно смениться у всех
//! соединений сразу. Перезапуск рвёт все открытые соединения: ответы Claude
//! Code, звонки и загрузки в WhatsApp.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

/// Как применить переписанный файл правил к работающему мосту. Уходит и в
/// окно: «мост перезапущен» пишем только при Restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Apply {
    /// Мост уже держит эти правила или не работает: правила возьмёт его
    /// запуск (на паузе перезапуск снял бы паузу).
    Nothing,
    /// Мост перечитывает файл сам, открытые соединения не рвутся.
    Reload,
    /// Перезапуск моста, как раньше.
    Restart,
}

/// Решение по прежнему и новому тексту правил и /healthz общего входа.
/// `alive` - порт моста открыт, `health` - его /healthz (None - не ответил).
pub fn plan(old: Option<&str>, new: &str, alive: bool, health: Option<&Value>) -> Apply {
    let changed = old != Some(new);
    if !alive {
        return Apply::Nothing;
    }
    // Режим, список прокси и прокси AI-сервисов меняются у всех соединений
    // сразу - даже если мост уже перечитал файл сам.
    if changed && needs_cut(old, new) {
        return Apply::Restart;
    }
    let Some(health) = health else {
        // Порт открыт, а /healthz молчит (мост занят): из-за этого рабочий
        // мост не перезапускаем. Ожидание подтверждения решит само: не
        // подтвердил (Stuck) или мост старый (Unsupported) - перезапуск.
        return if changed { Apply::Reload } else { Apply::Nothing };
    };
    let Some(live) = health.get("rules_digest").and_then(Value::as_str) else {
        // Мост старше 1.19 (нет поля) или запущен без файла правил (null):
        // правила он берёт только при запуске.
        return if changed { Apply::Restart } else { Apply::Nothing };
    };
    if live == digest(new) {
        Apply::Nothing
    } else if !changed {
        // Файл тот же, а мост держит другое: файл переписали только что (мост
        // смотрит раз в секунду) или мост отказался от него на ходу. Ждём
        // подтверждения; не будет - перезапуск.
        Apply::Reload
    } else if old.map(digest).as_deref() != Some(live) {
        // Мост держит не прежний текст файла (пропустил запись или отказался
        // от неё): разница прежнего и нового текста не говорит, что на деле
        // сменится у открытых соединений.
        Apply::Restart
    } else {
        Apply::Reload
    }
}

/// Правила меняют то, что должно смениться у всех соединений сразу:
/// режим (всё через прокси или только нужное), список прокси (индексы
/// правил значат уже другие прокси), прокси AI-сервиса и Telegram или
/// список доменов AI-сервисов. Их выходной IP не должен двоиться: старые
/// соединения на прежнем пути, новые на другом - так сервис видит скачки
/// IP, а в режиме smart старые прямые соединения с настоящим IP живут рядом
/// с новыми через прокси. Домены и прокси программ из магазина (WhatsApp) -
/// не повод рвать всё. Прежний текст неизвестен или не читается -
/// перезапуск, как раньше.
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
        || service_domains(&old) != service_domains(&new)
}

/// Домены через прокси, кроме доменов программ из магазина: домены
/// AI-сервисов той версии программы, что писала файл. Сравниваем весь
/// список, а не пересечение с ai_domains() этой версии: так видно и домен,
/// который новая версия убрала.
fn service_domains(rules: &Value) -> BTreeSet<&str> {
    let store = |d: &str| crate::store_apps::STORE_SERVICE_GROUPS.iter().any(|(_, list)| list.contains(&d));
    rules
        .get("proxy_domains")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|d| !store(d))
        .collect()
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

/// Отпечаток одного прокси: схема, логин, адрес и порт, без пароля, только
/// хэш. Как Upstream.ident моста: один адрес с разными логинами - разные
/// прокси. В /healthz адрес без логина, поэтому сверять прокси - по нему.
pub fn proxy_ident(raw: &str) -> String {
    digest(&pool_key(raw))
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

/// Одно изменение правил за раз. Иначе второе, пока мост не взял первое,
/// видело бы у моста «не прежний текст» и перезапускало бы его без нужды.
static REFRESH: Mutex<()> = Mutex::new(());

/// Записать правила по настройкам и применить к работающему мосту.
pub fn refresh() -> Result<Apply, String> {
    refresh_parts()?
}

/// То же, но сбой записи файла (внешний Err) отдельно от сбоя применения к
/// мосту (внутренний): настройку, которую не удалось записать в правила,
/// окно возвращает назад, а неудачный перезапуск моста - не повод.
pub fn refresh_parts() -> Result<Result<Apply, String>, String> {
    let _one = REFRESH.lock().unwrap_or_else(|p| p.into_inner());
    let w = crate::tasks::write_rules()?;
    Ok(apply(&w))
}

/// Применить уже записанные правила: перечитыванием, если мост это умеет,
/// иначе перезапуском. Мост не работает (пауза, остановлен) - не трогаем.
pub fn apply(w: &crate::tasks::RulesWrite) -> Result<Apply, String> {
    apply_with(w, crate::shim::port_alive, health_now, crate::shim::restart, CONFIRM_WITHIN)
}

/// apply с подставляемым мостом (тесты): `alive` - порт открыт, `health` -
/// /healthz, `restart` - перезапуск, `within` - сколько ждать подтверждения.
fn apply_with(
    w: &crate::tasks::RulesWrite,
    alive: impl Fn() -> bool,
    health: impl Fn() -> Option<Value>,
    restart: impl FnOnce() -> Result<(), String>,
    within: Duration,
) -> Result<Apply, String> {
    let up = alive();
    // Занятый мост может не ответить за полсекунды: второй запрос, а не
    // перезапуск рабочего моста.
    let now = if up { health().or_else(&health) } else { None };
    match plan(w.old.as_deref(), &w.new, up, now.as_ref()) {
        Apply::Nothing => Ok(Apply::Nothing),
        Apply::Reload => {
            let want = digest(&w.new);
            let waited = wait_applied(
                &want,
                within,
                CONFIRM_STEP,
                &health,
                || std::fs::read_to_string(&w.path).ok().map(|t| digest(&t)),
                &alive,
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
            restart().map(|_| Apply::Restart)
        }
        Apply::Restart => restart().map(|_| Apply::Restart),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::{Cell, RefCell};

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

    /// /healthz моста, который держит правила `text`.
    fn holds(text: &str) -> Value {
        json!({ "rules_digest": digest(text) })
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
        assert_eq!(plan(Some(&before), &added, true, Some(&holds(&before))), Apply::Reload);
        assert_eq!(plan(Some(&added), &before, true, Some(&holds(&added))), Apply::Reload, "убрали строку");
        // Прокси группы программы сменился (в её окне настроек или прежний её не пускал).
        let moved = rules(
            "smart",
            json!({"claude.ai": 1, "anthropic.com": 1, "whatsapp.net": 2, "whatsapp.com": 2}),
            &["claude.ai", "whatsapp.com", "whatsapp.net"],
        );
        assert_eq!(plan(Some(&added), &moved, true, Some(&holds(&added))), Apply::Reload);
    }

    /// Запасной путь к прокси включили, выключили или сменился список Happ:
    /// мост перечитывает файл сам, открытые соединения не рвутся.
    #[test]
    fn vpn_fallback_reloads_without_restart() {
        let off = rules("smart", json!({"claude.ai": 0}), &["claude.ai"]);
        let mut v: Value = serde_json::from_str(&off).unwrap();
        v["vpn_fallback"] = json!(true);
        let on = serde_json::to_string_pretty(&v).unwrap();
        v["vpn_direct_hosts"] = json!(["5.6.7.8"]);
        let happ = serde_json::to_string_pretty(&v).unwrap();
        assert_eq!(plan(Some(&off), &on, true, Some(&holds(&off))), Apply::Reload);
        assert_eq!(plan(Some(&on), &off, true, Some(&holds(&on))), Apply::Reload, "выключили");
        assert_eq!(plan(Some(&on), &happ, true, Some(&holds(&on))), Apply::Reload, "список Happ");
        assert_eq!(plan(Some(&happ), &off, true, Some(&holds(&happ))), Apply::Reload);
    }

    /// Старый мост не умеет перечитывать правила - перезапуск, как раньше.
    /// Мост не работает (пауза) - не трогаем. Текст тот же - ничего.
    #[test]
    fn old_or_stopped_bridge_keeps_previous_behavior() {
        let before = rules("smart", json!({}), &[]);
        let after = rules("smart", json!({"whatsapp.net": 0}), &["whatsapp.net"]);
        let old_bridge = json!({"version": "1.18.2"});
        assert_eq!(plan(Some(&before), &after, true, Some(&old_bridge)), Apply::Restart);
        assert_eq!(plan(Some(&after), &after, true, Some(&old_bridge)), Apply::Nothing);
        let no_file = json!({"rules_digest": null});
        assert_eq!(plan(Some(&before), &after, true, Some(&no_file)), Apply::Restart, "мост без файла правил");
        assert_eq!(plan(Some(&before), &after, false, None), Apply::Nothing);
        assert_eq!(plan(Some(&before), &after, false, Some(&holds(&before))), Apply::Nothing);
        assert_eq!(plan(Some(&after), &after, true, Some(&holds(&after))), Apply::Nothing);
        assert_eq!(plan(None, &after, true, Some(&holds(&before))), Apply::Restart, "прежний текст неизвестен");
        assert_eq!(plan(Some("{oops"), &after, true, Some(&holds("{oops"))), Apply::Restart);
    }

    /// Режим и прокси AI-сервисов меняются у всех соединений сразу.
    #[test]
    fn mode_and_ai_service_proxy_need_restart() {
        let base = rules("smart", json!({"claude.ai": 1, "anthropic.com": 1}), &[]);
        let at = holds(&base);
        assert_eq!(plan(Some(&base), &base.replace("smart", "all"), true, Some(&at)), Apply::Restart);
        let moved = rules("smart", json!({"claude.ai": 0, "anthropic.com": 0}), &[]);
        assert_eq!(plan(Some(&base), &moved, true, Some(&at)), Apply::Restart);
        let unpinned = rules("smart", json!({}), &[]);
        assert_eq!(plan(Some(&base), &unpinned, true, Some(&at)), Apply::Restart, "Claude ушёл с прокси №1");
        let telegram = rules("smart", json!({"claude.ai": 1, "anthropic.com": 1, "telegram.org": 2}), &[]);
        assert_eq!(plan(Some(&base), &telegram, true, Some(&at)), Apply::Restart);
        // Даже если мост уже перечитал файл сам: открытые соединения - на прежнем прокси.
        assert_eq!(plan(Some(&base), &moved, true, Some(&holds(&moved))), Apply::Restart);
        assert_eq!(plan(Some(&base), &moved, true, None), Apply::Restart, "мост не ответил");
    }

    /// Новая версия программы добавила или убрала домен AI-сервиса без
    /// закрепления: в smart старые прямые соединения жили бы рядом с новыми
    /// через прокси - перезапуск. Домены WhatsApp - на ходу.
    #[test]
    fn ai_domain_list_change_needs_restart() {
        let base = rules("smart", json!({}), &["claude.ai", "openai.com"]);
        let at = holds(&base);
        let added = rules("smart", json!({}), &["claude.ai", "new-ai.example", "openai.com"]);
        assert_eq!(plan(Some(&base), &added, true, Some(&at)), Apply::Restart);
        let removed = rules("smart", json!({}), &["claude.ai"]);
        assert_eq!(plan(Some(&base), &removed, true, Some(&at)), Apply::Restart);
        let store = rules("smart", json!({}), &["claude.ai", "openai.com", "wa.me", "whatsapp.com"]);
        assert_eq!(plan(Some(&base), &store, true, Some(&at)), Apply::Reload);
        assert!(service_domains(&serde_json::from_str(&store).unwrap()).into_iter().eq(["claude.ai", "openai.com"]));
    }

    /// Что держит мост, решает вместе с текстами: молчащий /healthz - не повод
    /// перезапускать рабочий мост, а мост с другими правилами - не повод
    /// верить разнице прежнего и нового текста.
    #[test]
    fn bridge_rules_digest_drives_the_decision() {
        let a = rules("smart", json!({}), &["claude.ai"]);
        let b = rules("smart", json!({"whatsapp.net": 0}), &["claude.ai", "whatsapp.net"]);
        let c = rules("smart", json!({"whatsapp.net": 1}), &["claude.ai", "whatsapp.net"]);
        // /healthz не ответил и со второго раза: ждать подтверждения.
        assert_eq!(plan(Some(&a), &b, true, None), Apply::Reload);
        assert_eq!(plan(Some(&b), &b, true, None), Apply::Nothing);
        // Мост уже взял новый текст.
        assert_eq!(plan(Some(&a), &b, true, Some(&holds(&b))), Apply::Nothing);
        // Файл тот же, а мост держит другое (пропустил запись или отказался) - ждать.
        assert_eq!(plan(Some(&b), &b, true, Some(&holds(&a))), Apply::Reload);
        // Мост держит не прежний текст файла - перезапуск.
        assert_eq!(plan(Some(&b), &c, true, Some(&holds(&a))), Apply::Restart);
        assert_eq!(plan(Some(&b), &c, true, Some(&holds(&b))), Apply::Reload);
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

    /// Отпечаток одного прокси: пароль не влияет, логин - да; самого адреса
    /// и логина в нём нет.
    #[test]
    fn proxy_ident_is_login_aware_hash() {
        let a = proxy_ident("http://userA:p1@gw.example:8000");
        assert_eq!(a, proxy_ident("http://userA:other@gw.example:8000"), "пароль не в счёт");
        assert_ne!(a, proxy_ident("http://userB:p1@gw.example:8000"), "другой логин - другой прокси");
        assert_ne!(a, proxy_ident("http://gw.example:8000"));
        assert_eq!(a, digest("http://userA@gw.example:8000"), "как Upstream.ident моста");
        assert!(!a.contains("gw") && !a.contains("userA") && a.len() == 16);
    }

    /// Сменился список прокси - индексы правил значат другие прокси:
    /// только перезапуск.
    #[test]
    fn proxy_list_change_needs_restart() {
        let base = rules("smart", json!({"claude.ai": 1}), &[]);
        let other = base.replace("6e17180042b04364", "6a2799f19196b2c4");
        assert_eq!(plan(Some(&base), &other, true, Some(&holds(&base))), Apply::Restart);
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

    /// Записанные правила во временном файле (по нему ожидание видит, что
    /// файл не переписан снова).
    fn written(name: &str, old: &str, new: &str) -> crate::tasks::RulesWrite {
        let dir = std::env::temp_dir().join(format!("clod-bridge-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.json"));
        std::fs::write(&path, new).unwrap();
        crate::tasks::RulesWrite { path, old: Some(old.to_string()), new: new.to_string() }
    }

    /// Подставной мост: ответы /healthz по очереди (кончились - молчит).
    fn answers(list: Vec<Option<Value>>) -> impl Fn() -> Option<Value> {
        let list = RefCell::new(list.into_iter());
        move || list.borrow_mut().next().flatten()
    }

    /// apply целиком: решение, ожидание и перезапуск - на подставном мосте.
    #[test]
    fn apply_waits_confirms_or_restarts() {
        let a = rules("smart", json!({}), &["claude.ai"]);
        let b = rules("smart", json!({"whatsapp.net": 0}), &["claude.ai", "whatsapp.net"]);
        let restarts = Cell::new(0);
        let restart = || {
            restarts.set(restarts.get() + 1);
            Ok(())
        };
        let long = Duration::from_secs(5);

        // Мост выключен (пауза): ничего, мост не запускаем.
        let w = written("off", &a, &b);
        assert_eq!(apply_with(&w, || false, answers(vec![]), restart, long), Ok(Apply::Nothing));
        assert_eq!(restarts.get(), 0);

        // Мост подтвердил новые правила - без перезапуска.
        let w = written("ok", &a, &b);
        let health = answers(vec![Some(holds(&a)), Some(holds(&a)), Some(holds(&b))]);
        assert_eq!(apply_with(&w, || true, health, restart, long), Ok(Apply::Reload));
        assert_eq!(restarts.get(), 0);

        // Первый /healthz молчал, второй ответил: рабочий мост не перезапускаем.
        let w = written("slow", &a, &b);
        let health = answers(vec![None, Some(holds(&a)), Some(holds(&b))]);
        assert_eq!(apply_with(&w, || true, health, restart, long), Ok(Apply::Reload));
        assert_eq!(restarts.get(), 0);

        // Не подтвердил за отведённое время (Stuck) - перезапуск.
        let w = written("stuck", &a, &b);
        let health = answers(vec![Some(holds(&a)), Some(holds(&a)), Some(holds(&a))]);
        assert_eq!(apply_with(&w, || true, health, restart, Duration::ZERO), Ok(Apply::Restart));
        assert_eq!(restarts.get(), 1);

        // Ответил старый мост посреди ожидания (Unsupported) - перезапуск.
        let w = written("old", &a, &b);
        let health = answers(vec![None, None, Some(json!({"version": "1.18.2"}))]);
        assert_eq!(apply_with(&w, || true, health, restart, long), Ok(Apply::Restart));
        assert_eq!(restarts.get(), 2);

        // Смена режима - перезапуск сразу, без ожидания.
        let w = written("mode", &a, &a.replace("smart", "all"));
        assert_eq!(apply_with(&w, || true, answers(vec![Some(holds(&a))]), restart, long), Ok(Apply::Restart));
        assert_eq!(restarts.get(), 3);

        // Ошибка перезапуска доходит до вызова.
        let w = written("fail", &a, &a.replace("smart", "all"));
        let failed = apply_with(&w, || true, answers(vec![Some(holds(&a))]), || Err("нет".to_string()), long);
        assert_eq!(failed, Err("нет".to_string()));
        let _ = std::fs::remove_dir_all(w.path.parent().unwrap());
    }
}
