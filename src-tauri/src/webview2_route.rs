//! Программа из магазина с окном на движке Edge (WhatsApp) через прокси.
//!
//! Флаги запуска такой программе не передать, а её .NET-часть не читает
//! переменные прокси. Но движок берёт дополнительные аргументы из политики
//! Windows: HKLM\SOFTWARE\Policies\Microsoft\Edge\WebView2\
//! AdditionalBrowserArguments, значение с именем AppID программы
//! («Семейство!Id»), данные `--proxy-server=http://127.0.0.1:порт`. Движок
//! дописывает их к своим, когда программа запускается заново.
//!
//! Запись - одним окном прав администратора (elevate.rs), как у политики
//! браузеров. Своё значение помечено записью владения (SOFTWARE\ClodHelper\
//! WebView2Args): снимаем только своё, чужое не перезаписываем. Логика -
//! чистые функции над RegStore (тесты на любой ОС).

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use serde::Serialize;

use crate::regval::{RegStore, RegValue};

pub const POLICY_KEY: &str = r"SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments";
const PARENT_KEY: &str = r"SOFTWARE\Policies\Microsoft\Edge\WebView2";
/// Запись владения: имя - как у значения политики, данные - что записали.
pub const OWNER_KEY: &str = r"SOFTWARE\ClodHelper\WebView2Args";
/// Ключ Clod Helper в HKLM: пустой после снятия - убираем и его.
const OWNER_PARENT: &str = r"SOFTWARE\ClodHelper";

/// Переменные движка. Заданная (у пользователя или в системе) может
/// подменить движок или его аргументы - настройка тогда не сработает.
pub const ENV_VARS: [&str; 5] = [
    "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
    "WEBVIEW2_USER_DATA_FOLDER",
    "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
    "WEBVIEW2_RELEASE_CHANNEL_PREFERENCE",
    "WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER",
];

/// Входы моста, которые может указывать наша настройка.
const BRIDGE_PORTS: std::ops::RangeInclusive<u16> = 8887..=8899;

/// Чужое значение под тем же именем (ответ процесса с правами: имени
/// программы он не знает).
pub const FOREIGN_TEXT: &str = "Другая программа уже задала свою настройку. Clod Helper её не трогает";

/// Чужая настройка этой программы.
pub fn foreign_text(name: &str) -> String {
    format!("Другая программа уже задала {name} свою настройку. Clod Helper её не трогает, поэтому прокси не включится")
}

/// Задана переменная движка Windows - она главнее настройки.
pub fn env_text(name: &str) -> String {
    format!("В Windows задана настройка, которая перебивает прокси для {name}. Clod Helper её не трогает")
}

pub fn conflict_text(name: &str, conflict: Option<Conflict>) -> String {
    match conflict {
        Some(Conflict::Env) => env_text(name),
        _ => foreign_text(name),
    }
}
/// Отказ в окне прав.
pub const DENIED_TEXT: &str = "Разрешение не дано";

/// Аргументы движка для входа моста.
pub fn args_for(port: u16) -> String {
    format!("--proxy-server=http://127.0.0.1:{port}")
}

/// Порт из аргументов ровно нашей формы; другое - None.
pub fn parse_args(s: &str) -> Option<u16> {
    let port = s.strip_prefix("--proxy-server=http://127.0.0.1:")?;
    if port.is_empty() || port.len() > 5 || !port.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    port.parse::<u16>().ok().filter(|p| *p != 0)
}

/// Имя значения: AppID программы или имя её exe (запасной вариант движка).
pub fn valid_name(name: &str) -> bool {
    crate::store_apps::valid_aumid(name) || valid_exe_name(name)
}

fn valid_exe_name(name: &str) -> bool {
    name.len() <= 80
        && name.to_ascii_lowercase().ends_with(".exe")
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Что с настройкой программы сейчас.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Наша, на нужный вход моста.
    Ready,
    /// Нет - нужно разрешение Windows.
    NeedsApply,
    /// Наша, но на другой вход (сменили прокси) - нужно разрешение снова.
    Stale,
    /// Мешает чужое (см. Conflict).
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    /// Задана переменная движка (ENV_VARS).
    Env,
    /// Под этим именем уже чужое значение.
    Foreign,
}

/// Значение - наше: записано нами (запись владения совпадает) или ровно
/// нашей формы на вход моста.
pub fn is_ours(store: &dyn RegStore, name: &str, value: &str) -> bool {
    store.read(OWNER_KEY, name).is_str(value) || parse_args(value).is_some_and(|p| BRIDGE_PORTS.contains(&p))
}

/// Состояние настройки программы `name` для входа `port`.
pub fn status_in(store: &dyn RegStore, env_set: bool, name: &str, port: u16) -> (State, Option<Conflict>) {
    if env_set {
        return (State::Conflict, Some(Conflict::Env));
    }
    match store.read(POLICY_KEY, name) {
        RegValue::Absent => (State::NeedsApply, None),
        RegValue::Str(v) if is_ours(store, name, &v) => {
            if v == args_for(port) {
                (State::Ready, None)
            } else {
                (State::Stale, None)
            }
        }
        _ => (State::Conflict, Some(Conflict::Foreign)),
    }
}

/// Записать и снять (в процессе с правами администратора). Сначала запись
/// владения, потом значение; записанное перечитывается. Чужое значение -
/// отказ без записи. Снимается только своё.
pub fn apply(store: &dyn RegStore, set: &[(String, String)], remove: &[String]) -> Result<(), String> {
    for name in remove {
        if !valid_name(name) {
            return Err("Некорректное имя программы".into());
        }
        if let RegValue::Str(v) = store.read(POLICY_KEY, name) {
            if is_ours(store, name, &v) {
                store.remove(POLICY_KEY, name)?;
            }
        }
        store.remove(OWNER_KEY, name)?;
    }
    for (name, args) in set {
        if !valid_name(name) || parse_args(args).is_none() {
            return Err("Некорректная настройка прокси".into());
        }
        match store.read(POLICY_KEY, name) {
            RegValue::Absent => {}
            RegValue::Str(v) if is_ours(store, name, &v) => {}
            _ => return Err(FOREIGN_TEXT.into()),
        }
        store.write_str(OWNER_KEY, name, args)?;
        store.write_str(POLICY_KEY, name, args)?;
        if !store.read(POLICY_KEY, name).is_str(args) {
            return Err("Не удалось записать настройку прокси".into());
        }
    }
    if !remove.is_empty() {
        for key in [POLICY_KEY, PARENT_KEY, OWNER_KEY, OWNER_PARENT] {
            let _ = store.remove_key_if_empty(key);
        }
    }
    Ok(())
}

/// Итог elevated-процесса: `{"ok":…,"error":…}`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_result(payload: &str) -> Result<(), String> {
    let v: serde_json::Value =
        serde_json::from_str(payload.trim()).map_err(|e| format!("Некорректный ответ операции: {e}"))?;
    if v.get("ok").and_then(|o| o.as_bool()) == Some(true) {
        return Ok(());
    }
    Err(v
        .get("error")
        .and_then(|e| e.as_str())
        .unwrap_or("Не удалось изменить настройку прокси")
        .to_string())
}

#[cfg(target_os = "windows")]
mod os {
    use super::*;

    /// Задана ли переменная движка у пользователя или в системе.
    pub fn env_conflict() -> bool {
        const MACHINE_ENV: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
        ENV_VARS.iter().any(|name| {
            let set = |v: Option<String>| v.is_some_and(|s| !s.trim().is_empty());
            set(crate::win::user_env(name)) || set(crate::win::string(&crate::win::hklm(), MACHINE_ENV, name))
        })
    }

    pub fn status(name: &str, port: u16) -> (State, Option<Conflict>) {
        status_in(&crate::win::HiveStore::machine(), env_conflict(), name, port)
    }

    /// Наше значение под этим именем стоит (на любой вход моста).
    pub fn has_ours(name: &str) -> bool {
        let store = crate::win::HiveStore::machine();
        match store.read(POLICY_KEY, name) {
            RegValue::Str(v) => is_ours(&store, name, &v),
            _ => false,
        }
    }

    /// Имена наших значений в политике (для «Вернуть как было» и проверки
    /// при запуске).
    pub fn our_names() -> Vec<String> {
        let store = crate::win::HiveStore::machine();
        let Ok(key) = crate::win::open(&crate::win::hklm(), POLICY_KEY) else {
            return Vec::new();
        };
        key.enum_values()
            .flatten()
            .map(|(name, _)| name)
            // Имя не нашей формы («*», с пробелом) снять нельзя: «Вернуть
            // как было» спотыкалась бы о него всегда.
            .filter(|name| valid_name(name))
            .filter(|name| match store.read(POLICY_KEY, name) {
                RegValue::Str(v) => is_ours(&store, name, &v),
                _ => false,
            })
            .collect()
    }

    /// Записать / снять одним окном прав администратора.
    pub fn set(set: Vec<(String, String)>, remove: Vec<String>) -> Result<(), String> {
        if set.iter().any(|(n, a)| !valid_name(n) || parse_args(a).is_none()) || remove.iter().any(|n| !valid_name(n)) {
            return Err("Некорректная настройка прокси".into());
        }
        if !set.is_empty() {
            // Значение в HKLM - для всех пользователей этого компьютера.
            tracing::info!("настройка прокси программ из магазина (для всех пользователей ПК): {:?}", set);
        }
        let request = crate::elevate::Request::WebView2Args { set, remove };
        let outcome = crate::elevate::run("webview2-args", &request)?;
        if outcome.cancelled {
            return Err(DENIED_TEXT.into());
        }
        let payload = outcome
            .result
            .ok_or_else(|| format!("Не удалось изменить настройку прокси ({})", outcome.detail))?;
        parse_result(&payload)
    }
}

#[cfg(target_os = "windows")]
pub use os::{has_ours, our_names, set, status};

#[cfg(not(target_os = "windows"))]
pub fn status(_name: &str, _port: u16) -> (State, Option<Conflict>) {
    (State::NeedsApply, None)
}

#[cfg(not(target_os = "windows"))]
pub fn has_ours(_name: &str) -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn our_names() -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "windows"))]
pub fn set(_set: Vec<(String, String)>, _remove: Vec<String>) -> Result<(), String> {
    Err("На этой системе настройка не нужна".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regval::mem::MemReg;

    const WA: &str = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App";

    fn s(v: &str) -> RegValue {
        RegValue::Str(v.into())
    }

    #[test]
    fn args_build_and_parse_only_our_form() {
        assert_eq!(args_for(8889), "--proxy-server=http://127.0.0.1:8889");
        assert_eq!(parse_args("--proxy-server=http://127.0.0.1:8889"), Some(8889));
        assert_eq!(parse_args("--proxy-server=http://127.0.0.1:0"), None);
        assert_eq!(parse_args("--proxy-server=http://10.0.0.1:8889"), None);
        assert_eq!(parse_args("--proxy-server=http://127.0.0.1:8889 --disable-gpu"), None);
        assert_eq!(parse_args("--proxy-server=socks5://127.0.0.1:8891"), None);
        assert_eq!(parse_args("--proxy-server=http://127.0.0.1:999999"), None);
        assert!(valid_name(WA));
        assert!(valid_name("WhatsApp.Root.exe"));
        assert!(!valid_name("*"), "общее значение для всех программ не трогаем");
        assert!(!valid_name("..\\evil.exe"));
        assert!(!valid_name("a b.exe"));
    }

    #[test]
    fn enable_then_disable_leaves_nothing() {
        let r = MemReg::default();
        assert_eq!(status_in(&r, false, WA, 8889), (State::NeedsApply, None));
        apply(&r, &[(WA.into(), args_for(8889))], &[]).unwrap();
        assert_eq!(r.read(POLICY_KEY, WA), s("--proxy-server=http://127.0.0.1:8889"));
        assert_eq!(r.read(OWNER_KEY, WA), s("--proxy-server=http://127.0.0.1:8889"), "отмечено как наше");
        assert_eq!(
            r.writes.borrow()[..2],
            [format!("{OWNER_KEY}|{WA}"), format!("{POLICY_KEY}|{WA}")],
            "сначала запись владения"
        );
        assert_eq!(status_in(&r, false, WA, 8889), (State::Ready, None));
        // Сменили вход - настройка устарела, но она наша.
        assert_eq!(status_in(&r, false, WA, 8892), (State::Stale, None));
        apply(&r, &[(WA.into(), args_for(8892))], &[]).unwrap();
        assert_eq!(status_in(&r, false, WA, 8892), (State::Ready, None));

        apply(&r, &[], &[WA.into()]).unwrap();
        assert_eq!(r.read(POLICY_KEY, WA), RegValue::Absent);
        assert_eq!(r.read(OWNER_KEY, WA), RegValue::Absent);
        let w = r.writes.borrow();
        assert!(w.contains(&format!("prune:{POLICY_KEY}")) && w.contains(&format!("prune:{PARENT_KEY}")));
        assert!(w.contains(&format!("prune:{OWNER_PARENT}")), "пустой ключ Clod Helper тоже уходит");
    }

    #[test]
    fn foreign_values_are_never_touched() {
        let r = MemReg::default();
        r.set(POLICY_KEY, WA, s("--proxy-server=http://127.0.0.1:10809"));
        assert_eq!(status_in(&r, false, WA, 8889), (State::Conflict, Some(Conflict::Foreign)));
        assert_eq!(apply(&r, &[(WA.into(), args_for(8889))], &[]).unwrap_err(), FOREIGN_TEXT);
        assert_eq!(r.read(POLICY_KEY, WA), s("--proxy-server=http://127.0.0.1:10809"), "не перезаписано");
        assert!(r.writes.borrow().is_empty(), "ни одной записи");
        // Снятие не трогает чужое.
        apply(&r, &[], &[WA.into()]).unwrap();
        assert_eq!(r.read(POLICY_KEY, WA), s("--proxy-server=http://127.0.0.1:10809"));
        // Наша запись владения есть, но значение потом поменяли - уже чужое.
        let r = MemReg::default();
        r.set(OWNER_KEY, WA, s("--proxy-server=http://127.0.0.1:8889"));
        r.set(POLICY_KEY, WA, s("--proxy-server=http://127.0.0.1:8889 --remote-debugging-port=9222"));
        assert_eq!(status_in(&r, false, WA, 8889), (State::Conflict, Some(Conflict::Foreign)));
        apply(&r, &[], &[WA.into()]).unwrap();
        assert!(r.read(POLICY_KEY, WA).exists(), "чужая правка осталась");
        // Другой тип значения - тоже чужое.
        let r = MemReg::default();
        r.set(POLICY_KEY, WA, RegValue::Other("Dword".into()));
        assert_eq!(status_in(&r, false, WA, 8889).0, State::Conflict);
    }

    #[test]
    fn wildcard_and_other_programs_are_not_conflicts() {
        let r = MemReg::default();
        r.set(POLICY_KEY, "*", s("--disable-gpu"));
        r.set(POLICY_KEY, "Other.App_abcdefghijklm!App", s("--lang=en"));
        assert_eq!(status_in(&r, false, WA, 8889), (State::NeedsApply, None));
        apply(&r, &[(WA.into(), args_for(8889))], &[]).unwrap();
        apply(&r, &[], &[WA.into()]).unwrap();
        assert_eq!(r.read(POLICY_KEY, "*"), s("--disable-gpu"));
        assert_eq!(r.read(POLICY_KEY, "Other.App_abcdefghijklm!App"), s("--lang=en"));
    }

    #[test]
    fn engine_variables_are_a_conflict() {
        let r = MemReg::default();
        assert_eq!(status_in(&r, true, WA, 8889), (State::Conflict, Some(Conflict::Env)));
        apply(&r, &[(WA.into(), args_for(8889))], &[]).unwrap();
        assert_eq!(status_in(&r, true, WA, 8889).1, Some(Conflict::Env), "и при уже записанной настройке");
    }

    #[test]
    fn our_form_without_owner_record_is_ours() {
        // Запись владения потерялась (чистили реестр) - значение нашей формы
        // на вход моста всё равно снимается.
        let r = MemReg::default();
        r.set(POLICY_KEY, WA, s("--proxy-server=http://127.0.0.1:8889"));
        assert_eq!(status_in(&r, false, WA, 8889), (State::Ready, None));
        apply(&r, &[], &[WA.into()]).unwrap();
        assert_eq!(r.read(POLICY_KEY, WA), RegValue::Absent);
        // Нашей формы, но не на мост (чужой локальный прокси) - чужое.
        let r = MemReg::default();
        r.set(POLICY_KEY, WA, s("--proxy-server=http://127.0.0.1:10809"));
        assert!(!is_ours(&r, WA, "--proxy-server=http://127.0.0.1:10809"));
    }

    #[test]
    fn bad_requests_and_failed_writes() {
        let r = MemReg::default();
        assert!(apply(&r, &[("*".into(), args_for(8889))], &[]).is_err());
        assert!(apply(&r, &[(WA.into(), "--proxy-server=http://evil:1".into())], &[]).is_err());
        assert!(apply(&r, &[], &["C:\\x".into()]).is_err());
        assert!(r.writes.borrow().is_empty());
        // Значение молча не записалось - не «готово».
        *r.drop_write.borrow_mut() = format!("{POLICY_KEY}|{WA}");
        assert!(apply(&r, &[(WA.into(), args_for(8889))], &[]).is_err());
        // Отказ записи - ошибка наружу.
        let r = MemReg::default();
        *r.fail_write.borrow_mut() = format!("{OWNER_KEY}|{WA}");
        assert!(apply(&r, &[(WA.into(), args_for(8889))], &[]).is_err());
        assert_eq!(r.read(POLICY_KEY, WA), RegValue::Absent, "без записи владения значение не пишется");
    }

    #[test]
    fn conflict_texts_name_the_program() {
        assert_eq!(
            conflict_text("WhatsApp", Some(Conflict::Foreign)),
            "Другая программа уже задала WhatsApp свою настройку. Clod Helper её не трогает, поэтому прокси не включится"
        );
        assert_eq!(
            conflict_text("WhatsApp", Some(Conflict::Env)),
            "В Windows задана настройка, которая перебивает прокси для WhatsApp. Clod Helper её не трогает"
        );
        for t in [foreign_text("X"), env_text("X"), FOREIGN_TEXT.to_string()] {
            assert!(!t.contains('\u{2014}') && !t.contains('\u{2013}'), "{t}");
        }
    }

    #[test]
    fn elevated_result_is_read() {
        assert_eq!(parse_result(r#"{"ok":true,"status":null,"error":null}"#), Ok(()));
        assert_eq!(parse_result(r#"{"ok":false,"status":null,"error":"x"}"#), Err("x".into()));
        assert!(parse_result("junk").is_err());
    }
}
