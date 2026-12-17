//! Управление ГЛОБАЛЬНЫМИ прокси-переменными Windows (User scope).
//!
//! Это ГЛАВНЫЙ механизм доставки прокси (модель Фазы 1). Опыт эксплуатации
//! показал: впрыскивание env только в дочерние процессы лаунчера хрупко
//! (VS Code пересобирает окружение терминала, MSIX глотает аргументы,
//! приложения запускают не через хелпер). Глобальные HTTP(S)_PROXY в User
//! scope наследует ЛЮБОЙ новый процесс - VS Code, его терминал, Claude Code,
//! git, node - без флагов, ярлыков и правки конфигов. Указывают они на
//! локальный мост (127.0.0.1:8889), так что «шляпа» не глобальная: браузеры
//! env-прокси не читают, а мост сам решает, что гнать через upstream.
//!
//! Читаем/пишем User-scope переменные окружения через реестр
//! HKCU\Environment (то же, что делает setx / System Properties).
//!
//! macOS: аналога User-scope env нет. Используем три слоя:
//! - `launchctl setenv` - переменные получают приложения, запущенные из
//!   Dock/Finder ПОСЛЕ включения (это и есть «состояние тумблера»);
//! - LaunchAgent, повторяющий setenv при входе в систему (иначе ребут
//!   стирает значения);
//! - управляемый блок в `~/.zshenv` - новые вкладки уже открытого Терминала
//!   (его окружение снято до включения) и ssh-сессии.
//!
//! На macOS имена регистрозависимы, а curl читает только `http_proxy` в
//! нижнем регистре - поэтому пишем оба варианта.
//!
//! Рядом с адресом моста ставим NODE_USE_ENV_PROXY=1: встроенный fetch в
//! Node 22.21+ и 24+ (и http/https с 22.21 и 24.5) без неё HTTP(S)_PROXY не
//! читает и ходит напрямую (nodejs.org, «Enterprise network configuration»).
//! Так мимо моста шли AI-инструменты на Node, которые прокси сами не
//! настраивают. Ставится и снимается вместе с остальными.

use serde::Serialize;

/// Прокси-переменные с адресом моста: по значению видно, наши ли они.
const PROXY_KEYS: [&str; 2] = ["HTTP_PROXY", "HTTPS_PROXY"];
/// Включает в Node чтение прокси-переменных.
pub const NODE_KEY: &str = "NODE_USE_ENV_PROXY";
const NODE_VALUE: &str = "1";
/// Все переменные, которые программа ставит и снимает. NO_PROXY и
/// NODE_USE_ENV_PROXY адреса не содержат - их «наши или чужие» решает
/// foreign_values по прокси-переменным рядом.
const MANAGED_KEYS: [&str; 4] = ["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", NODE_KEY];

/// Текущее состояние глобальных прокси-переменных.
#[derive(Debug, Clone, Serialize)]
pub struct GlobalProxyEnv {
    /// Заданы ли какие-либо HTTP(S)_PROXY в User-scope.
    pub present: bool,
    /// Заданы ОБА HTTP_PROXY и HTTPS_PROXY, и все значения указывают на наш
    /// мост (127.0.0.1:8889). Без HTTPS_PROXY тумблер «ВКЛ» врал бы: весь
    /// https-трафик (т.е. Claude) шёл бы мимо моста.
    /// false при present=true → чужой/неполный прокси, UI показывает warning.
    pub points_to_bridge: bool,
    /// Значения найденных переменных (name → value) для показа в UI.
    pub values: Vec<(String, String)>,
}

/// Прочитать User-scope прокси-переменные.
pub fn read() -> GlobalProxyEnv {
    let values = backend::read_values(&PROXY_KEYS);
    let bridge_needle = format!("127.0.0.1:{}", crate::shim::LISTEN_PORT);
    let has_http = values
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("HTTP_PROXY"));
    let has_https = values
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("HTTPS_PROXY"));
    let points_to_bridge =
        has_http && has_https && values.iter().all(|(_, v)| v.contains(&bridge_needle));
    GlobalProxyEnv {
        present: !values.is_empty(),
        points_to_bridge,
        values,
    }
}

/// Прописать глобальные прокси-переменные → мост (User scope).
///
/// HTTP_PROXY/HTTPS_PROXY = URL моста; NO_PROXY мержится с существующим
/// значением пользователя (его домены-исключения сохраняем, локальные адреса
/// гарантируем); NODE_USE_ENV_PROXY=1. В Windows имена переменных окружения
/// регистронезависимы: `HTTP_PROXY` и `http_proxy` - одна и та же запись. Поэтому после записи
/// UPPERCASE нельзя отдельно «удалять lowercase»: это удалит только что
/// записанное значение и тумблер мгновенно вернётся в состояние «выключен».
///
/// Действует на процессы, запущенные ПОСЛЕ (WM_SETTINGCHANGE рассылаем
/// автоматически). Прав администратора не требует (User scope).
pub fn set(proxy_url: &str) -> Result<(), String> {
    // Чужие значения (корпоративный прокси, свой VPN-тул) сохраняем ПЕРЕД
    // перезаписью: «выключить» обязано вернуть их, а не стереть насовсем -
    // иначе у пользователя «после вашей проги сломался интернет для CLI».
    let bridge_needle = format!("127.0.0.1:{}", crate::shim::LISTEN_PORT);
    let current: Vec<(&str, Option<String>)> =
        MANAGED_KEYS.iter().map(|k| (*k, backend::read_user_env(k))).collect();
    let ours = crate::settings::load().proxy_env_ours;
    let foreign = foreign_values(&current, &bridge_needle, ours);
    if !foreign.is_empty() {
        let _ = crate::settings::add_saved_proxy_env(foreign);
    }
    backend::enable(proxy_url, &merged_no_proxy())?;
    let _ = crate::settings::set_proxy_env_ours(true);
    Ok(())
}

/// Чужие значения, которые «выключить» должно вернуть. Прокси-переменные -
/// по адресу: не мост, значит чужие. NO_PROXY и NODE_USE_ENV_PROXY по
/// значению от наших не отличить. Наши они, если переменные ставили мы
/// (`ours_set`: флаг в настройках от включения до выключения) или хоть одна
/// прокси-переменная ещё на мосту. Флаг нужен, когда другая программа стёрла
/// обе прокси-переменные (SOTA VPN): без него наш NO_PROXY и наш
/// NODE_USE_ENV_PROXY=1 сошли бы за чужие и после «выключить» остались бы в
/// системе. NO_PROXY без адресов этого компьютера - не наш: свой мы всегда
/// пишем с ними.
fn foreign_values(
    current: &[(&str, Option<String>)],
    bridge_needle: &str,
    ours_set: bool,
) -> std::collections::HashMap<String, String> {
    let ours_present = ours_set
        || current.iter().any(|(k, v)| {
            PROXY_KEYS.contains(k) && v.as_deref().is_some_and(|v| v.contains(bridge_needle))
        });
    current
        .iter()
        .filter_map(|(k, v)| {
            let v = v.as_ref()?;
            let foreign = if PROXY_KEYS.contains(k) {
                !v.contains(bridge_needle)
            } else if *k == "NO_PROXY" {
                !ours_present || !covers_this_computer(v)
            } else {
                !ours_present
            };
            foreign.then(|| (k.to_string(), v.clone()))
        })
        .collect()
}

/// Влить чужие значения в сохранённые. Уже сохранённое не трогаем: это
/// значения до нашего первого включения, а повторное включение не должно
/// их терять.
pub fn merge_saved(
    saved: &mut Option<std::collections::HashMap<String, String>>,
    foreign: std::collections::HashMap<String, String>,
) {
    let saved = saved.get_or_insert_with(Default::default);
    for (k, v) in foreign {
        saved.entry(k).or_insert(v);
    }
}

/// Переменные на мосту, а NODE_USE_ENV_PROXY нет (поставлены версией до
/// неё): дописать при запуске, иначе Node-инструменты так и ходили бы
/// напрямую до следующего включения. Фоном, ошибки - в журнал.
pub fn ensure_node_flag() {
    if !read().points_to_bridge {
        return;
    }
    // Настройки не читаются - не гадаем, чьи переменные: до следующего запуска.
    let Ok(settings) = crate::settings::load_checked() else { return };
    let node = backend::read_user_env(NODE_KEY);
    let no_proxy = backend::read_user_env("NO_PROXY").unwrap_or_default();
    if !settings.proxy_env_ours {
        // Переменные поставила версия до флага «наши» (1.0). Она
        // NODE_USE_ENV_PROXY не писала: если он есть, он человека - вернуть
        // его при выключении, а не удалить.
        if let Some(v) = node.clone() {
            let _ = crate::settings::add_saved_proxy_env([(NODE_KEY.to_string(), v)].into());
        }
        let _ = crate::settings::set_proxy_env_ours(true);
    }
    // Наш NO_PROXY без «[::1]» (поставлен версией до неё): fetch в Node иначе
    // понёс бы запросы к http://[::1]:порт в мост.
    let v6 = no_proxy.split(',').any(|p| p.trim() == LOOPBACK_V6_URL_HOST);
    if node.is_some() && v6 {
        return;
    }
    match set(&format!("http://127.0.0.1:{}", crate::shim::LISTEN_PORT)) {
        Ok(()) => tracing::info!("переменные прокси: дописаны {NODE_KEY} и адреса этого компьютера в NO_PROXY"),
        Err(e) => tracing::warn!("переменные прокси не дописаны: {e}"),
    }
}

/// Стоит ли NODE_USE_ENV_PROXY (для диагностики).
pub fn node_flag_set() -> bool {
    backend::read_user_env(NODE_KEY).is_some()
}

/// Существующий NO_PROXY пользователя + обязательные локальные адреса.
fn merged_no_proxy() -> String {
    merge_no_proxy(&backend::read_user_env("NO_PROXY").unwrap_or_default())
}

/// Локальные адреса - всегда напрямую: с NODE_USE_ENV_PROXY Node-программы
/// иначе понесли бы в мост и запросы к своим локальным серверам.
fn merge_no_proxy(existing: &str) -> String {
    let mut parts: Vec<String> = existing
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    for r in THIS_COMPUTER.iter().chain([&LOOPBACK_V6_URL_HOST]) {
        if !parts.iter().any(|p| p.eq_ignore_ascii_case(r)) {
            parts.push((*r).to_string());
        }
    }
    parts.join(",")
}

/// Адреса этого компьютера: наш NO_PROXY всегда с ними (по ним
/// `covers_this_computer` узнаёт свой NO_PROXY, в том числе от прежних версий).
const THIS_COMPUTER: &[&str] = &["localhost", "127.0.0.1", "::1"];

/// «::1» в скобках, как в адресе http://[::1]:порт. fetch в Node (undici)
/// сравнивает NO_PROXY с хостом в скобках, а запись «::1» понимает как хост
/// «:» с портом 1: без этой записи запрос к своему серверу по [::1] ушёл бы
/// в прокси. Дописывается к нашему NO_PROXY, но для «наш или чужой» не
/// нужна: старое значение без неё - тоже наше.
const LOOPBACK_V6_URL_HOST: &str = "[::1]";

/// NO_PROXY для программ, которые Clod Helper сам запускает через мост:
/// адреса этого компьютера - напрямую.
pub const NO_PROXY_LOCAL: &str = "localhost,127.0.0.1,::1,[::1]";

/// В NO_PROXY есть все адреса этого компьютера (так пишет merge_no_proxy).
fn covers_this_computer(no_proxy: &str) -> bool {
    THIS_COMPUTER
        .iter()
        .all(|r| no_proxy.split(',').any(|p| p.trim().eq_ignore_ascii_case(r)))
}

/// Удалить все глобальные HTTP(S)_PROXY из User-scope.
///
/// Если при включении мы перезаписали чужие значения - возвращаем их, а не
/// просто зануляем (см. set()). Прав администратора НЕ требует. Уже
/// запущенные процессы (включая нас) свои унаследованные копии сохраняют до
/// перезапуска - это ожидаемо.
pub fn clear() -> Result<(), String> {
    let saved = crate::settings::load().saved_proxy_env.unwrap_or_default();
    backend::disable(&saved)?;
    let _ = crate::settings::set_saved_proxy_env(None);
    let _ = crate::settings::set_proxy_env_ours(false);
    Ok(())
}

/// «Остановить мост»: переменные указывают на мост, и без него всё, что их
/// читает (Claude Code, VS Code, node, python), теряет сеть. Человек жмёт
/// «стоп», чтобы ходить напрямую, - снимаем их и помним, что вернуть.
pub fn pause_for_stop() {
    if !read().points_to_bridge {
        return;
    }
    match clear() {
        Ok(()) => {
            let _ = crate::settings::set_env_paused(true);
        }
        Err(e) => tracing::warn!("переменные прокси не сняты при остановке моста: {e}"),
    }
}

/// Мост снова работает: вернуть переменные, снятые остановкой.
pub fn resume_after_start() {
    if !crate::settings::load().env_paused {
        return;
    }
    match set(&format!("http://127.0.0.1:{}", crate::shim::LISTEN_PORT)) {
        Ok(()) => {
            let _ = crate::settings::set_env_paused(false);
        }
        Err(e) => tracing::warn!("переменные прокси не возвращены после запуска моста: {e}"),
    }
}

#[cfg(target_os = "windows")]
mod backend {
    /// User-переменные - прямо из HKCU\Environment (их хранилище): запуск
    /// PowerShell стоил ~1-2 с, а read() дёргается при каждом обновлении
    /// окна. Реестр регистронезависим - читаем только UPPERCASE-имена.
    pub fn read_values(keys: &[&str]) -> Vec<(String, String)> {
        keys.iter()
            .filter_map(|k| read_user_env(k).map(|v| (k.to_string(), v)))
            .collect()
    }

    /// Пишет HKCU\Environment напрямую (тип значения сохраняется) и один раз
    /// рассылает WM_SETTINGCHANGE, чтобы новые процессы унаследовали.
    /// Раньше это делал PowerShell: 1,5-2 с на запуск плюс рассылка на
    /// каждую переменную, и шаг мастера с тумблером ждали десятки секунд.
    pub fn enable(proxy_url: &str, no_proxy: &str) -> Result<(), String> {
        write_all(
            &[
                ("HTTP_PROXY", Some(proxy_url)),
                ("HTTPS_PROXY", Some(proxy_url)),
                ("NO_PROXY", Some(no_proxy)),
                (super::NODE_KEY, Some(super::NODE_VALUE)),
            ],
            "Не удалось записать переменные",
        )
    }

    /// Возвращает сохранённые чужие значения, остальные наши переменные
    /// удаляет из HKCU\Environment, и рассылает WM_SETTINGCHANGE.
    pub fn disable(saved: &std::collections::HashMap<String, String>) -> Result<(), String> {
        let changes: Vec<(&str, Option<&str>)> = super::MANAGED_KEYS
            .into_iter()
            .map(|key| (key, saved.get(key).map(String::as_str)))
            .collect();
        write_all(&changes, "Не удалось очистить переменные")
    }

    /// Как прежний скрипт: идём по всем переменным по порядку, даже если
    /// одна не записалась, и рассылаем изменение, если хоть что-то поменяли.
    fn write_all(changes: &[(&str, Option<&str>)], fail: &str) -> Result<(), String> {
        let mut errors = Vec::new();
        let mut changed = false;
        for (key, value) in changes {
            match crate::win::set_user_env(key, *value) {
                Ok(()) => changed = true,
                Err(e) => errors.push(format!("{key}: {e}")),
            }
        }
        if changed {
            crate::win::broadcast_environment_change();
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!("{fail}: {}", errors.join("; ")))
        }
    }

    pub fn read_user_env(name: &str) -> Option<String> {
        let v = crate::win::user_env(name)?;
        let v = v.trim();
        (!v.is_empty()).then(|| v.to_string())
    }
}

#[cfg(target_os = "macos")]
mod backend {
    use std::path::PathBuf;

    use crate::macos;

    /// LaunchAgent, повторяющий `launchctl setenv` при каждом входе в систему.
    const ENV_AGENT: &str = "ru.iimperium.clodhelper.env";
    const ZSH_BEGIN: &str = "# >>> clod-helper proxy >>>";
    const ZSH_END: &str = "# <<< clod-helper proxy <<<";
    const KEYS: [&str; 4] = super::MANAGED_KEYS;
    pub const APPLY_ENV_FLAG: &str = "--apply-env";

    /// Имена переменной на macOS: прокси-переменные - в обоих регистрах
    /// (curl читает только `http_proxy`), NODE_USE_ENV_PROXY Node читает
    /// только так.
    pub(super) fn names(key: &str) -> Vec<String> {
        if key == super::NODE_KEY {
            vec![key.to_string()]
        } else {
            vec![key.to_string(), key.to_lowercase()]
        }
    }

    /// `clod-helper --apply-env K=V …` (из LaunchAgent при входе в систему):
    /// выставить переменные через launchctl и выйти, не поднимая GUI.
    /// Принимаем только наши ключи - агент не превращается в «setenv чего угодно».
    pub fn apply_env_cli(args: &[String]) -> Option<i32> {
        if args.get(1).map(String::as_str) != Some(APPLY_ENV_FLAG) {
            return None;
        }
        let mut code = 0;
        for pair in &args[2..] {
            let Some((k, v)) = pair.split_once('=') else { continue };
            if !KEYS.iter().any(|key| key.eq_ignore_ascii_case(k)) {
                continue;
            }
            if !macos::launchctl(&["setenv", k, v]).0 {
                code = 1;
            }
        }
        Some(code)
    }

    pub fn read_values(keys: &[&str]) -> Vec<(String, String)> {
        keys.iter()
            .filter_map(|k| read_user_env(k).map(|v| (k.to_string(), v)))
            .collect()
    }

    /// Переписать агент старого формата (`/bin/sh -c "launchctl setenv …"`)
    /// на `clod-helper --apply-env` с теми же значениями. Разово при старте.
    pub fn migrate_legacy_agent() {
        let Some(plist) = agent_plist().filter(|p| p.exists()) else { return };
        let Ok(text) = std::fs::read_to_string(&plist) else { return };
        if !text.contains("<string>/bin/sh</string>") {
            return;
        }
        let (Some(url), Some(no_proxy)) = (read_user_env("HTTPS_PROXY"), read_user_env("NO_PROXY"))
        else {
            return;
        };
        if let Err(e) = enable(&url, &no_proxy) {
            tracing::warn!("миграция агента переменных не удалась: {e}");
        }
    }

    pub fn read_user_env(name: &str) -> Option<String> {
        let (ok, out) = macos::launchctl(&["getenv", name]);
        if !ok {
            return None;
        }
        Some(out.trim().to_string()).filter(|s| !s.is_empty())
    }

    pub fn enable(proxy_url: &str, no_proxy: &str) -> Result<(), String> {
        let pairs = [
            ("HTTP_PROXY", proxy_url),
            ("HTTPS_PROXY", proxy_url),
            ("NO_PROXY", no_proxy),
            (super::NODE_KEY, super::NODE_VALUE),
        ];
        for (key, value) in pairs {
            for name in names(key) {
                let (ok, out) = macos::launchctl(&["setenv", &name, value]);
                if !ok {
                    return Err(format!("launchctl setenv {name}: {}", out.trim()));
                }
            }
        }

        // Ребут стирает launchctl setenv - повторяем его при входе в систему.
        // Запускаем сам clod-helper (`--apply-env`), а не `/bin/sh -c`: в
        // «Объектах входа» безымянный «sh» выглядел как подозрительный объект.
        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let mut program_arguments = vec![exe.to_string_lossy().to_string(), APPLY_ENV_FLAG.into()];
        program_arguments.extend(
            pairs
                .iter()
                .flat_map(|(k, v)| names(k).into_iter().map(move |name| format!("{name}={v}"))),
        );
        let plist = agent_plist().ok_or_else(|| "Не нашёл домашнюю папку".to_string())?;
        macos::write_agent_plist(
            &plist,
            &macos::Agent {
                label: ENV_AGENT,
                program_arguments: &program_arguments,
                keep_alive: false,
                stderr_log: None,
            },
        )?;

        let exports: String = pairs
            .iter()
            .map(|(k, v)| {
                let q = macos::sh_quote(v);
                let assigns: Vec<String> = names(k).iter().map(|name| format!("{name}={q}")).collect();
                format!("export {}\n", assigns.join(" "))
            })
            .collect();
        write_zsh_block(Some(&exports))
    }

    pub fn disable(saved: &std::collections::HashMap<String, String>) -> Result<(), String> {
        write_zsh_block(None)?;
        if let Some(plist) = agent_plist().filter(|p| p.exists()) {
            macos::bootout(ENV_AGENT);
            std::fs::remove_file(&plist)
                .map_err(|e| format!("Не удалось удалить {}: {e}", plist.display()))?;
        }
        for key in KEYS {
            for name in names(key) {
                let (ok, out) = match saved.get(key) {
                    Some(v) => macos::launchctl(&["setenv", &name, v]),
                    None => macos::launchctl(&["unsetenv", &name]),
                };
                if !ok {
                    return Err(format!("launchctl {name}: {}", out.trim()));
                }
            }
        }
        Ok(())
    }

    fn agent_plist() -> Option<PathBuf> {
        macos::launch_agents_dir().map(|d| d.join(format!("{ENV_AGENT}.plist")))
    }

    /// Заменить (или убрать при None) наш блок в ~/.zshenv, не трогая
    /// остальное содержимое файла.
    fn write_zsh_block(body: Option<&str>) -> Result<(), String> {
        let path = dirs::home_dir()
            .ok_or_else(|| "Не нашёл домашнюю папку".to_string())?
            .join(".zshenv");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if body.is_none() && !text.contains(ZSH_BEGIN) {
            return Ok(());
        }
        let block = body.map(|b| format!("# Добавлено Clod Helper: прокси через локальный мост.\n{b}"));
        let out = macos::replace_managed_block(&text, ZSH_BEGIN, ZSH_END, block.as_deref());
        if out == text {
            return Ok(());
        }
        if out.is_empty() {
            // Файл создали мы и в нём больше ничего нет.
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        std::fs::write(&path, out).map_err(|e| format!("Не удалось записать {}: {e}", path.display()))
    }
}

/// Linux: три слоя, как на Mac.
/// - `~/.config/environment.d/90-clod-helper.conf` - переменные всей сессии
///   (GNOME, KDE и программы из меню) со следующего входа в систему;
/// - окружение менеджера служб (`systemctl --user set-environment` и
///   `dbus-update-activation-environment`) - сразу для того, что
///   запускается через systemd и D-Bus;
/// - управляемый блок в `~/.bashrc` (и `~/.zshenv`, если стоит zsh) - новые
///   терминалы сразу.
///
/// «Состояние тумблера» - окружение менеджера служб: его же видят новые
/// терминалы и программы, запущенные через D-Bus.
#[cfg(target_os = "linux")]
mod backend {
    use std::path::PathBuf;

    use crate::linux;

    const ENV_FILE: &str = "90-clod-helper.conf";
    const BLOCK_BEGIN: &str = "# >>> clod-helper proxy >>>";
    const BLOCK_END: &str = "# <<< clod-helper proxy <<<";
    const KEYS: [&str; 4] = super::MANAGED_KEYS;

    /// Прокси-переменные - в обоих регистрах (curl и wget читают только
    /// `http_proxy`), NODE_USE_ENV_PROXY Node читает только так.
    pub(super) fn names(key: &str) -> Vec<String> {
        if key == super::NODE_KEY {
            vec![key.to_string()]
        } else {
            vec![key.to_string(), key.to_lowercase()]
        }
    }

    pub fn read_values(keys: &[&str]) -> Vec<(String, String)> {
        let env = current();
        keys.iter()
            .filter_map(|k| lookup(&env, k).map(|v| (k.to_string(), v)))
            .collect()
    }

    pub fn read_user_env(name: &str) -> Option<String> {
        lookup(&current(), name)
    }

    /// Значение по имени: сначала как есть, потом в нижнем регистре.
    fn lookup(env: &std::collections::HashMap<String, String>, name: &str) -> Option<String> {
        env.get(name)
            .or_else(|| env.get(&name.to_lowercase()))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }

    /// Окружение сессии. Без systemd --user (контейнер, WSL без systemd) -
    /// наш файл environment.d: это то, что получит следующий вход.
    fn current() -> std::collections::HashMap<String, String> {
        linux::session_env().unwrap_or_else(|| {
            env_file()
                .and_then(|f| std::fs::read_to_string(f).ok())
                .map(|t| {
                    linux::parse_env_lines(
                        &t.lines()
                            .filter(|l| !l.trim_start().starts_with('#'))
                            .map(|l| l.replace('"', ""))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )
                })
                .unwrap_or_default()
        })
    }

    fn env_file() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("environment.d").join(ENV_FILE))
    }

    pub fn enable(proxy_url: &str, no_proxy: &str) -> Result<(), String> {
        let pairs = [
            ("HTTP_PROXY", proxy_url),
            ("HTTPS_PROXY", proxy_url),
            ("NO_PROXY", no_proxy),
            (super::NODE_KEY, super::NODE_VALUE),
        ];
        let assigns: Vec<String> = pairs
            .iter()
            .flat_map(|(k, v)| names(k).into_iter().map(move |n| format!("{n}={v}")))
            .collect();

        // 1. Следующие входы в систему.
        let file = env_file().ok_or_else(|| "Не нашёл папку настроек".to_string())?;
        let body: String = pairs
            .iter()
            .flat_map(|(k, v)| names(k).into_iter().map(move |n| format!("{n}={}\n", linux::env_d_value(v))))
            .collect();
        linux::write_private(
            &file,
            &format!("# Добавлено Clod Helper: прокси через локальный мост.\n{body}"),
            0o644,
        )?;

        // 2. Текущая сессия: службы и программы, которые поднимает D-Bus.
        let args: Vec<&str> = assigns.iter().map(String::as_str).collect();
        let (ok, out) = linux::systemctl_user(&[&["set-environment"], args.as_slice()].concat());
        if !ok {
            tracing::warn!("systemctl --user set-environment: {}", out.trim());
        }
        let _ = linux::run("dbus-update-activation-environment", &[&["--systemd"], args.as_slice()].concat());

        // 3. Новые терминалы.
        let exports: String = pairs
            .iter()
            .map(|(k, v)| {
                let q = crate::macos::sh_quote(v);
                let a: Vec<String> = names(k).iter().map(|n| format!("{n}={q}")).collect();
                format!("export {}\n", a.join(" "))
            })
            .collect();
        write_shell_blocks(Some(&exports))
    }

    pub fn disable(saved: &std::collections::HashMap<String, String>) -> Result<(), String> {
        write_shell_blocks(None)?;
        if let Some(file) = env_file().filter(|f| f.exists()) {
            std::fs::remove_file(&file)
                .map_err(|e| format!("Не удалось удалить {}: {e}", file.display()))?;
        }
        let mut restore: Vec<String> = Vec::new();
        let mut unset: Vec<String> = Vec::new();
        for key in KEYS {
            for name in names(key) {
                match saved.get(key) {
                    Some(v) => restore.push(format!("{name}={v}")),
                    None => unset.push(name),
                }
            }
        }
        if !unset.is_empty() {
            let args: Vec<&str> = unset.iter().map(String::as_str).collect();
            let (ok, out) = linux::systemctl_user(&[&["unset-environment"], args.as_slice()].concat());
            if !ok && linux::session_env().is_some() {
                return Err(format!("systemctl --user unset-environment: {}", out.trim()));
            }
        }
        if !restore.is_empty() {
            let args: Vec<&str> = restore.iter().map(String::as_str).collect();
            let _ = linux::systemctl_user(&[&["set-environment"], args.as_slice()].concat());
            let _ = linux::run("dbus-update-activation-environment", &[&["--systemd"], args.as_slice()].concat());
        }
        Ok(())
    }

    /// Блок в ~/.bashrc - всегда (оболочка Ubuntu по умолчанию), в
    /// ~/.zshenv - если человек пользуется zsh. Снятие - из обоих.
    fn write_shell_blocks(body: Option<&str>) -> Result<(), String> {
        let home = dirs::home_dir().ok_or_else(|| "Не нашёл домашнюю папку".to_string())?;
        let zsh = std::env::var("SHELL").is_ok_and(|s| s.ends_with("/zsh")) || home.join(".zshrc").exists();
        let mut files = vec![home.join(".bashrc")];
        if zsh || body.is_none() {
            files.push(home.join(".zshenv"));
        }
        for path in files {
            write_block(&path, body)?;
        }
        Ok(())
    }

    fn write_block(path: &std::path::Path, body: Option<&str>) -> Result<(), String> {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if body.is_none() && !text.contains(BLOCK_BEGIN) {
            return Ok(());
        }
        let block = body.map(|b| format!("# Добавлено Clod Helper: прокси через локальный мост.\n{b}"));
        let out = crate::macos::replace_managed_block(&text, BLOCK_BEGIN, BLOCK_END, block.as_deref());
        if out == text {
            return Ok(());
        }
        if out.is_empty() {
            // Файл создали мы и в нём больше ничего нет.
            let _ = std::fs::remove_file(path);
            return Ok(());
        }
        std::fs::write(path, out).map_err(|e| format!("Не удалось записать {}: {e}", path.display()))
    }
}

#[cfg(target_os = "macos")]
pub use backend::{apply_env_cli, migrate_legacy_agent};

#[cfg(test)]
mod tests {
    use super::*;

    const NEEDLE: &str = "127.0.0.1:8889";
    const BRIDGE: &str = "http://127.0.0.1:8889";

    fn env(pairs: &[(&'static str, Option<&str>)]) -> Vec<(&'static str, Option<String>)> {
        pairs.iter().map(|(k, v)| (*k, v.map(String::from))).collect()
    }

    #[test]
    fn node_flag_is_managed_with_the_proxy_vars() {
        assert!(MANAGED_KEYS.contains(&NODE_KEY));
        assert!(MANAGED_KEYS.contains(&"NO_PROXY"));
        assert_eq!(NODE_KEY, "NODE_USE_ENV_PROXY");
        assert_eq!(NODE_VALUE, "1");
    }

    #[test]
    fn no_proxy_always_covers_this_computer() {
        assert_eq!(merge_no_proxy(""), NO_PROXY_LOCAL);
        // Свои исключения пользователя сохраняются, дублей нет.
        assert_eq!(merge_no_proxy(" .corp.local , LOCALHOST,"), ".corp.local,LOCALHOST,127.0.0.1,::1,[::1]");
        assert_eq!(merge_no_proxy(NO_PROXY_LOCAL), NO_PROXY_LOCAL);
        // Значение прежних версий дополняется адресом в скобках (fetch в Node).
        assert_eq!(merge_no_proxy("localhost,127.0.0.1,::1"), NO_PROXY_LOCAL);
        assert!(covers_this_computer(NO_PROXY_LOCAL));
    }

    #[test]
    fn old_no_proxy_without_brackets_is_still_ours() {
        // NO_PROXY от 1.0 («localhost,127.0.0.1,::1») при переписывании не
        // должен сойти за чужой: иначе после «выключить» он вернулся бы в систему.
        let current = env(&[
            ("HTTP_PROXY", Some(BRIDGE)),
            ("HTTPS_PROXY", Some(BRIDGE)),
            ("NO_PROXY", Some("localhost,127.0.0.1,::1")),
            (NODE_KEY, Some("1")),
        ]);
        assert!(foreign_values(&current, NEEDLE, true).is_empty());
        assert!(foreign_values(&current, NEEDLE, false).is_empty());
    }

    #[test]
    fn first_enable_saves_everything_foreign() {
        // Корпоративный прокси и свой NODE_USE_ENV_PROXY - вернуть при выключении.
        let current = env(&[
            ("HTTP_PROXY", Some("http://corp:3128")),
            ("HTTPS_PROXY", Some("http://corp:3128")),
            ("NO_PROXY", Some(".corp.local")),
            (NODE_KEY, Some("1")),
        ]);
        let saved = foreign_values(&current, NEEDLE, false);
        assert_eq!(saved.len(), 4);
        assert_eq!(saved.get("NO_PROXY").map(String::as_str), Some(".corp.local"));
        assert_eq!(saved.get(NODE_KEY).map(String::as_str), Some("1"));
    }

    #[test]
    fn nothing_set_nothing_saved() {
        let current = env(&[("HTTP_PROXY", None), ("HTTPS_PROXY", None), ("NO_PROXY", None), (NODE_KEY, None)]);
        assert!(foreign_values(&current, NEEDLE, false).is_empty());
    }

    #[test]
    fn repeated_enable_keeps_our_own_values_out() {
        // Уже на мосту: наш NO_PROXY и NODE_USE_ENV_PROXY не чужие - иначе они
        // затёрли бы сохранённые настоящие чужие и остались бы после «выключить».
        let current = env(&[
            ("HTTP_PROXY", Some(BRIDGE)),
            ("HTTPS_PROXY", Some(BRIDGE)),
            ("NO_PROXY", Some("localhost,127.0.0.1,::1")),
            (NODE_KEY, Some("1")),
        ]);
        assert!(foreign_values(&current, NEEDLE, false).is_empty());
    }

    #[test]
    fn half_wiped_set_is_still_ours() {
        // Чужая программа стёрла HTTPS_PROXY (VPN-клиент): остаток - наш.
        let current = env(&[
            ("HTTP_PROXY", Some(BRIDGE)),
            ("HTTPS_PROXY", None),
            ("NO_PROXY", Some("localhost,127.0.0.1,::1")),
            (NODE_KEY, Some("1")),
        ]);
        assert!(foreign_values(&current, NEEDLE, false).is_empty());
        // А чужой адрес рядом с нашим - чужой.
        let current = env(&[("HTTP_PROXY", Some(BRIDGE)), ("HTTPS_PROXY", Some("http://corp:3128"))]);
        let saved = foreign_values(&current, NEEDLE, false);
        assert_eq!(saved.get("HTTPS_PROXY").map(String::as_str), Some("http://corp:3128"));
        assert_eq!(saved.len(), 1);
    }

    #[test]
    fn fully_wiped_set_is_still_ours_while_flag_is_set() {
        // SOTA VPN стёр обе прокси-переменные, человек снова включает: наш
        // NO_PROXY и наш NODE_USE_ENV_PROXY не чужие, сохранённое не трогаем.
        let current = env(&[
            ("HTTP_PROXY", None),
            ("HTTPS_PROXY", None),
            ("NO_PROXY", Some("sota.com,localhost,127.0.0.1,::1")),
            (NODE_KEY, Some("1")),
        ]);
        assert!(foreign_values(&current, NEEDLE, true).is_empty());
        let mut saved = Some([("HTTP_PROXY".to_string(), "http://corp:3128".to_string())].into());
        merge_saved(&mut saved, foreign_values(&current, NEEDLE, true));
        assert_eq!(saved, Some([("HTTP_PROXY".to_string(), "http://corp:3128".to_string())].into()));
        // Без флага (так было раньше) они сошли бы за чужие.
        assert_eq!(foreign_values(&current, NEEDLE, false).len(), 2);
    }

    #[test]
    fn no_proxy_without_this_computer_is_not_ours() {
        // Флаг стоит, но NO_PROXY уже переписан другой программой: наш всегда
        // с адресами этого компьютера, этот - чужой, его надо вернуть.
        let current = env(&[("HTTP_PROXY", None), ("HTTPS_PROXY", None), ("NO_PROXY", Some(".corp.local"))]);
        let saved = foreign_values(&current, NEEDLE, true);
        assert_eq!(saved.get("NO_PROXY").map(String::as_str), Some(".corp.local"));
        assert!(covers_this_computer(" LOCALHOST , 127.0.0.1,::1,.corp"));
        assert!(!covers_this_computer("localhost,127.0.0.1"));
    }

    #[test]
    fn new_foreign_values_are_added_not_replacing_saved() {
        // Сохранённое при первом включении не теряется: новые чужие только
        // добавляются, а уже сохранённые значения не перезаписываются.
        let mut saved = Some(
            [
                ("HTTP_PROXY".to_string(), "http://corp:3128".to_string()),
                ("NO_PROXY".to_string(), ".corp.local".to_string()),
            ]
            .into(),
        );
        merge_saved(
            &mut saved,
            [
                ("NO_PROXY".to_string(), ".corp.local,localhost,127.0.0.1,::1".to_string()),
                (NODE_KEY.to_string(), "1".to_string()),
            ]
            .into(),
        );
        let saved = saved.unwrap();
        assert_eq!(saved.len(), 3);
        assert_eq!(saved["HTTP_PROXY"], "http://corp:3128");
        assert_eq!(saved["NO_PROXY"], ".corp.local");
        assert_eq!(saved[NODE_KEY], "1");
        // Пусто было - просто сохраняем.
        let mut none = None;
        merge_saved(&mut none, [(NODE_KEY.to_string(), "1".to_string())].into());
        assert_eq!(none.map(|m| m.len()), Some(1));
    }
}

#[cfg(all(test, not(target_os = "windows")))]
#[test]
fn node_flag_only_in_upper_case() {
    assert_eq!(backend::names("NODE_USE_ENV_PROXY"), ["NODE_USE_ENV_PROXY"]);
    assert_eq!(backend::names("HTTPS_PROXY"), ["HTTPS_PROXY", "https_proxy"]);
}

#[cfg(all(test, target_os = "macos"))]
mod apply_env_tests {
    use super::apply_env_cli;

    #[test]
    fn not_our_flag_means_normal_launch() {
        let args = vec!["clod-helper".to_string(), "--tray".to_string()];
        assert_eq!(apply_env_cli(&args), None);
        assert_eq!(apply_env_cli(&["clod-helper".to_string()]), None);
    }

    #[test]
    fn foreign_keys_are_ignored() {
        // Только чужие/битые пары - launchctl не вызывается, выход 0.
        let args: Vec<String> = ["clod-helper", "--apply-env", "PATH=/evil", "garbage", "DYLD_INSERT_LIBRARIES=x"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(apply_env_cli(&args), Some(0));
    }
}
