//! Окна (трей-попап).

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

// ─── Окна (для трей-попапа) ──────────────────────────────────────

/// Показать главное окно (кнопка «Открыть приложение» в трей-попапе).
#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    crate::show_main_window(&app);
}

/// Полный выход из GUI. Мост - отдельный процесс, он продолжает работать.
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}
