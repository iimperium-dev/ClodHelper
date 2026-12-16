//! Запасной путь к прокси через VPN: команды окна (суть - в vpn_fallback.rs).
//!
//! Событие "vpn-fallback" (тот же VpnFallback) - после того как мост получил
//! новые правила: окна, которые не меняли настройку, обновляются сами.

use tauri::{AppHandle, Emitter};

use crate::vpn_fallback::{self, VpnFallback};

/// Состояние запасного пути: настройка, VPN, Happ, пауза, есть ли интернет.
#[tauri::command]
pub async fn vpn_fallback_get() -> VpnFallback {
    vpn_fallback::read().await
}

/// Переписать правила моста и сказать окнам. `rollback` - вернуть настройку,
/// если правила не записались.
async fn apply_and_emit(app: &AppHandle, rollback: impl FnOnce() + Send + 'static) -> Result<VpnFallback, String> {
    let written = tokio::task::spawn_blocking(crate::bridge_rules::refresh_parts)
        .await
        .map_err(|e| e.to_string())?;
    match written {
        Err(e) => {
            tokio::task::spawn_blocking(rollback).await.map_err(|e| e.to_string())?;
            crate::net_bypass::forget_bridge_paths();
            return Err(format!("Не получилось записать правила моста: {e}"));
        }
        Ok(Err(e)) => tracing::warn!("запасной путь к прокси: мост не взял правила: {e}"),
        Ok(Ok(how)) => tracing::info!("запасной путь к прокси: правила моста ({how:?})"),
    }
    // Проверки прокси спросят мост заново: путь мог смениться.
    crate::net_bypass::forget_bridge_paths();
    let st = vpn_fallback::read().await;
    let _ = app.emit("vpn-fallback", &st);
    Ok(st)
}

/// Включить или выключить запасной путь. Мост берёт правила на лету, без
/// перезапуска. Правила не записались - настройка возвращается назад.
#[tauri::command]
pub async fn vpn_fallback_set(app: AppHandle, enabled: bool) -> Result<VpnFallback, String> {
    if !vpn_fallback::supported() {
        return Err("На этой системе запасного пути нет".into());
    }
    let before = tokio::task::spawn_blocking(move || {
        let prev = crate::settings::load().vpn_fallback;
        crate::settings::set_vpn_fallback(enabled).map(|_| prev)
    })
    .await
    .map_err(|e| e.to_string())??;
    vpn_fallback::remember_enabled(enabled);
    apply_and_emit(&app, move || {
        let _ = crate::settings::with_settings(|s| {
            s.vpn_fallback = before;
            Ok(())
        });
        vpn_fallback::remember_enabled(crate::settings::vpn_fallback_on(&crate::settings::load()));
    })
    .await
}

/// Человек подтвердил, что добавил в Happ правило «к этим прокси - напрямую»
/// (после vpn_happ_add). Только теперь хосты запоминаются: мост не будет
/// пробовать их через Happ.
///
/// В 1.1.0 окно эту команду не зовёт (в «Как добавить в Happ» нет кнопки
/// «Добавил»): оставлена на потом. Это единственный путь к точному состоянию
/// excluded_in_happ («прокси в правиле Happ напрямую»); без неё окно знает
/// только догадку happ_rule_maybe.
#[tauri::command]
pub async fn vpn_happ_added(app: AppHandle, hosts: Vec<String>) -> Result<VpnFallback, String> {
    let prev = tokio::task::spawn_blocking(move || {
        let prev = crate::settings::load().happ_direct_hosts;
        crate::settings::set_happ_direct_hosts(hosts).map(|_| prev)
    })
    .await
    .map_err(|e| e.to_string())??;
    apply_and_emit(&app, move || {
        let _ = crate::settings::set_happ_direct_hosts(prev);
    })
    .await
}

/// «Правило Happ убрано»: забыть хосты и прошлые неудачи через VPN (поле
/// vpn_reset в правилах растёт) - мост снова пробует прокси через Happ.
#[tauri::command]
pub async fn vpn_fallback_happ_forget(app: AppHandle) -> Result<VpnFallback, String> {
    tokio::task::spawn_blocking(crate::settings::forget_happ_rule)
        .await
        .map_err(|e| e.to_string())??;
    apply_and_emit(&app, || {}).await
}
