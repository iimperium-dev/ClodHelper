//! Команды патча региона Antigravity. Чтение файлов и запись - тяжёлые
//! (бинарник помощника большой), поэтому всё через spawn_blocking.

use crate::antigravity;
use crate::settings;

/// Состояние патча: установлен ли Antigravity, включён ли патч, наложен ли,
/// запущена ли программа.
#[tauri::command]
pub async fn antigravity_status() -> Result<antigravity::PatchStatus, String> {
    tokio::task::spawn_blocking(antigravity::status)
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Включён ли патч в настройках.
#[tauri::command]
pub fn antigravity_patch_get() -> bool {
    settings::antigravity_patch_on(&settings::load())
}

/// Включить или выключить патч. При включении сразу накладываем на файлы, при
/// выключении - откатываем. Если программа запущена, вернётся понятная ошибка.
#[tauri::command]
pub async fn antigravity_patch_set(on: bool) -> Result<antigravity::PatchStatus, String> {
    settings::set_antigravity_patch(on)?;
    tokio::task::spawn_blocking(move || {
        if on {
            antigravity::apply_all()
        } else {
            antigravity::restore_all()
        }
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}
