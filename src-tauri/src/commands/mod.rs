//! Tauri-команды, разнесённые по темам. Все пункты переэкспортируются
//! отсюда: `commands::имя` в lib.rs и между модулями (через `super::*`).
//!
//! ВАЖНО: синхронные #[tauri::command] выполняются в ГЛАВНОМ потоке окна.
//! Команды, спавнящие процессы/сканирующие систему, - async + spawn_blocking.
//! Короткие команды, которые читают или пишут settings.json, открывают
//! ссылку или программу, - #[tauri::command(async)]: тело то же, но идёт в
//! пуле потоков. В главном потоке они подвешивали окно и меню значка на
//! медленном диске или под антивирусом. Проверка - тест ниже.
//!
//! Цена: в пуле вызовы идут без очереди. Записи настроек ждут друг друга
//! на блокировке, но порядок среди ждущих не гарантирован. Если щёлкнуть
//! переключатель несколько раз, пока идёт одна медленная запись, в
//! настройках может остаться не последний выбор. Случай редкий, приняли
//! сознательно.
//!
//! ui_log остаётся синхронным: строки журнала интерфейса должны идти по
//! порядку, а пишутся они редко (ошибки и самовосстановление окна).

mod setup;
mod control;
mod apps;
mod antigravity;
mod killswitch;
mod env;
mod bridge;
mod autostart;
mod wizard;
mod proxies;
mod windows;
mod sites;
mod transfer;
mod vpn_fallback;

pub(crate) use setup::*;
pub(crate) use sites::*;
pub(crate) use transfer::*;
pub(crate) use control::*;
pub(crate) use apps::*;
pub(crate) use antigravity::*;
pub(crate) use killswitch::*;
pub(crate) use env::*;
pub(crate) use bridge::*;
pub(crate) use autostart::*;
pub(crate) use wizard::*;
pub(crate) use proxies::*;
pub(crate) use windows::*;
pub(crate) use vpn_fallback::*;

#[cfg(test)]
mod tests {
    /// Синхронные команды не трогают settings.json и другие файлы, не
    /// запускают программы и не открывают ссылки: всё это - в
    /// #[tauri::command(async)]. Смотрится только тело команды, не то, что
    /// она вызывает. Команды есть и вне commands/ (shop.rs, restore.rs и
    /// другие) - обходится весь src/.
    #[test]
    fn sync_commands_stay_off_main_thread_work() {
        const HEAVY: &[&str] = &["settings::", "Command::new", "open_url", "std::fs::", "sound::"];
        // Исключения с причиной - в комментарии к модулю.
        const ALLOWED: &[&str] = &["fn ui_log("];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        let mut dirs = vec![src.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).expect("папка исходников") {
                let path = entry.expect("файл").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
        let mut found = Vec::new();
        let mut checked = 0;
        let mut checked_outside = 0;
        for path in files {
            let text = std::fs::read_to_string(&path).expect("читается").replace("\r\n", "\n");
            let outside = !path.starts_with(src.join("commands"));
            let mut lines = text.lines();
            while let Some(line) = lines.next() {
                if line.trim() != "#[tauri::command]" {
                    continue;
                }
                let Some(sig) = lines.by_ref().find(|l| l.contains("fn ")) else { break };
                if sig.contains("async fn") || ALLOWED.iter().any(|a| sig.contains(a)) {
                    continue;
                }
                checked += 1;
                if outside {
                    checked_outside += 1;
                }
                // Тело - до закрывающей скобки функции в начале строки.
                let body: Vec<&str> = lines.by_ref().take_while(|l| *l != "}").collect();
                if let Some(hit) = HEAVY.iter().find(|h| body.iter().any(|l| l.contains(*h))) {
                    found.push(format!("{}: {} ({hit})", path.display(), sig.trim()));
                }
            }
        }
        assert!(checked > 0, "синхронные команды не нашлись - тест сломан");
        assert!(checked_outside > 0, "команды вне commands/ не нашлись - тест сломан");
        assert!(found.is_empty(), "синхронные команды с работой для пула потоков:\n{}", found.join("\n"));
    }
}
