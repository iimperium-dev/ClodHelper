//! Установка, детект окружения, Claude Desktop/политика, Telegram, поиск и раскладка приложений.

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

// ВАЖНО: синхронные #[tauri::command] выполняются в ГЛАВНОМ потоке окна.
// Любая команда, спавнящая PowerShell/сканирующая процессы, обязана быть
// async + spawn_blocking - иначе UI виснет («не отвечает»), особенно под
// 5-секундным поллингом Dashboard. Проверено вживую: сумма sync-команд
// замораживала окно наглухо.

/// Telegram через SOCKS-вход моста: статус по живым соединениям.
#[tauri::command]
pub async fn telegram_status() -> Result<crate::telegram::TelegramStatus, String> {
    tokio::task::spawn_blocking(crate::telegram::status)
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))
}

/// Открыть в Telegram окно «Добавить прокси» (tg://socks) с входом моста.
#[tauri::command]
pub async fn telegram_setup() -> Result<crate::telegram::TelegramStatus, String> {
    tokio::task::spawn_blocking(crate::telegram::setup)
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}

/// Claude policy is separate from system proxy/environment settings.
#[tauri::command]
pub async fn claude_proxy_status() -> Result<crate::claude_proxy::ClaudeProxyStatus, String> {
    crate::claude_proxy::status().await
}

#[tauri::command]
pub async fn claude_proxy_enable(app: AppHandle) -> Result<crate::claude_proxy::ClaudeProxyStatus, String> {
    enable_claude(app, true).await
}

/// Подключить Claude Desktop к мосту. `with_env` - заодно включить
/// переменные прокси для терминала, если их нет («Приложения»). Мастер
/// включает только выбранное человеком, поэтому зовёт без них.
pub(crate) async fn enable_claude(
    app: AppHandle,
    with_env: bool,
) -> Result<crate::claude_proxy::ClaudeProxyStatus, String> {
    let policy = tokio::task::spawn_blocking(crate::claude_policy::status)
        .await.map_err(|e| e.to_string())??;
    if let Some(conflict) = policy.conflict {
        return Err(conflict);
    }
    // Upgrade only the bridge, preserving its existing shared routing config.
    // Never point Claude at the old Smart listener as a fallback.
    if crate::claude_proxy::check_bridge().await.is_err() {
        bridge_update(app).await?;
        crate::claude_proxy::wait_for_bridge().await?;
    }
    crate::claude_proxy::check_bridge().await?;
    let policy = tokio::task::spawn_blocking(|| {
        // macOS: лаунчер для ярлыка; на Windows и Linux ярлык запускает сам Clod Helper.
        #[cfg(target_os = "macos")]
        crate::claude_desktop::install_launcher()?;
        crate::claude_policy::enable()
    }).await.map_err(|e| e.to_string())??;
    // Claude Code вне приложения (Терминал, VS Code) настройку Claude Desktop
    // не видит - ему нужны системные переменные прокси. Включаем вместе с
    // Claude; чужой прокси не трогаем. Через прокси идёт только AI (умный режим).
    let _ = tokio::task::spawn_blocking(move || {
        if with_env && !crate::env_proxy::read().present {
            crate::env_proxy::set(&format!("http://127.0.0.1:{}", crate::shim::LISTEN_PORT))?;
        }
        Ok::<(), String>(())
    })
    .await;
    let mut status = crate::claude_proxy::status().await?;
    status.policy = policy;
    Ok(status)
}

#[tauri::command]
pub async fn claude_proxy_disable() -> Result<crate::claude_proxy::ClaudeProxyStatus, String> {
    let policy = tokio::task::spawn_blocking(crate::claude_policy::disable)
        .await.map_err(|e| e.to_string())??;
    let mut status = crate::claude_proxy::status().await?;
    status.policy = policy; // retain any ownership/restore notice
    Ok(status)
}

#[tauri::command]
pub async fn check_proxy(url: String) -> ProxyCheckResult {
    let r = proxy::check(&url).await;
    // Для отчёта поддержки: итог и был ли VPN (эта проверка его не обходит).
    let tunnel = tokio::task::spawn_blocking(|| crate::net_bypass::route().is_some()).await.unwrap_or(false);
    crate::diagnostics::note_manual_check(&url, r.reachable, r.error.as_deref(), tunnel);
    r
}

/// Найти путь к bundled-ресурсу `name` (из папки `resources/`).
/// В dev-режиме папка `resources/` лежит не внутри resource_dir (target/debug/),
/// а в src-tauri/resources/ - поэтому делаем fallback на CARGO_MANIFEST_DIR.
pub(crate) fn resolve_resource(app: &AppHandle, name: &str) -> Result<std::path::PathBuf, String> {
    let resources_dir = app
        .path()
        .resource_dir()
        .map_err(|e| format!("Не удалось найти папку ресурсов: {e}"))?;
    let primary = resources_dir.join("resources").join(name);
    if primary.exists() {
        return Ok(primary);
    }
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dev_path = manifest.join("resources").join(name);
    if dev_path.exists() {
        return Ok(dev_path);
    }
    Ok(primary)
}

/// Журнал интерфейса: ошибки JS и случаи самовосстановления окна пишутся в
/// файл (macOS: ~/Library/Logs/ClodHelper/ui.log), чтобы разбирать редкие
/// сбои без скриншотов. Размер ограничен: при 512 КБ файл начинается заново.
#[tauri::command]
pub fn ui_log(level: String, message: String) {
    #[cfg(target_os = "macos")]
    let dir = dirs::home_dir().map(|h| h.join("Library/Logs/ClodHelper"));
    // Windows: %LOCALAPPDATA%\ClodHelper, Linux: ~/.local/share/ClodHelper.
    #[cfg(not(target_os = "macos"))]
    let dir = dirs::data_local_dir().map(|d| d.join("ClodHelper"));
    let Some(dir) = dir else { return };
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("ui.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Ключ магазина - доступ к кабинету покупателя: в журнал не пишем.
    let message = crate::telemetry_scrub::mask_shop_keys(&message);
    let line: String = message.chars().take(2000).collect();
    let level: String = level.chars().take(8).collect();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = writeln!(f, "{ts} [{level}] {}", line.replace('\n', " | "));
    }
}
