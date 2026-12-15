//! Перенос настроек на другой компьютер (файл .clodhelper).

use serde::Serialize;

use crate::settings;
use crate::settings_transfer::{self as transfer, ImportResult, Mode, Preview, TransferCounts};

/// Файл сохранён (mirror SettingsExportResult).
#[derive(Debug, Serialize)]
pub struct ExportResult {
    pub path: String,
    pub counts: TransferCounts,
    pub with_secrets: bool,
}

const TOO_NEW: &str = "Файл сохранён более новой версией программы, обновите Clod Helper";

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Прочитать файл переноса. Слишком большой или не текст - не наш файл.
fn read_file(path: &str) -> Result<String, String> {
    let unreadable = || "Не получилось прочитать файл - проверьте, что он на месте".to_string();
    let meta = std::fs::metadata(path).map_err(|_| unreadable())?;
    if !meta.is_file() || meta.len() > transfer::MAX_FILE_BYTES {
        return Err(transfer::BAD_FILE.into());
    }
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Err(transfer::BAD_FILE.into()),
        Err(_) => Err(unreadable()),
    }
}

/// Записать атомарно: рядом временный файл, потом замена.
fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Сохранить прокси, сайты и приложения в файл.
#[tauri::command]
pub async fn settings_export(path: String, with_secrets: bool) -> Result<ExportResult, String> {
    tokio::task::spawn_blocking(move || {
        let s = settings::load_checked().map_err(|_| "Настройки программы не читаются - сохранить их не получилось".to_string())?;
        let data = transfer::collect(&s, with_secrets);
        let computer = sysinfo::System::host_name().unwrap_or_default();
        let file = transfer::envelope(&data, with_secrets, &transfer::iso_utc(now_secs()), &computer);
        let text = serde_json::to_string_pretty(&file).map_err(|_| "Не получилось собрать файл настроек".to_string())?;
        write_atomic(std::path::Path::new(&path), &text)
            .map_err(|_| "Не получилось сохранить файл - проверьте, что папка доступна для записи".to_string())?;
        Ok(ExportResult { path, counts: transfer::counts(&data), with_secrets })
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}

/// Что внутри файла; ничего не меняет. Не наш файл - ошибка "bad_file".
#[tauri::command]
pub async fn settings_import_preview(path: String) -> Result<Preview, String> {
    tokio::task::spawn_blocking(move || {
        let parsed = transfer::parse(&read_file(&path)?)?;
        Ok(transfer::preview(&parsed))
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?
}

/// Резервная копия текущих настроек перед заменой: <папка данных>/backups.
fn backup_settings(s: &settings::Settings) -> Result<std::path::PathBuf, String> {
    let dir = settings::data_dir().ok_or_else(backup_failed)?.join("backups");
    backup_into(&dir, s, now_secs())
}

fn backup_failed() -> String {
    "Не получилось сохранить резервную копию текущих настроек - загрузка отменена".to_string()
}

/// Копия настроек в папку dir: settings-ГГГГММДД-ЧЧММСС.json. Путь - в ответе.
fn backup_into(dir: &std::path::Path, s: &settings::Settings, now: u64) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|_| backup_failed())?;
    let stamp = transfer::iso_utc(now).replace([':', '-'], "").replace('T', "-").replace('Z', "");
    let text = serde_json::to_string_pretty(s).map_err(|_| backup_failed())?;
    let path = dir.join(format!("settings-{stamp}.json"));
    write_atomic(&path, &text).map_err(|_| backup_failed())?;
    Ok(path)
}

/// Новый список прокси моста (пул и резервы) - перерегистрация задачи и
/// перезапуск. Остальное (закрепления, режим, программы из магазина) - через
/// решение bridge_rules: прокси WhatsApp мост берёт на ходу, прокси Claude -
/// перезапуском.
fn import_needs_new_pool(before: &settings::Settings, after: &settings::Settings) -> bool {
    settings::bridge_upstreams(before) != settings::bridge_upstreams(after)
}

/// Загрузить файл: «merge» добавляет новое, «replace» заменяет текущие
/// (с резервной копией). Мост перечитывает сайты и правила сам, при новом
/// списке прокси перезапускается с ним.
#[tauri::command]
pub async fn settings_import(path: String, mode: Mode) -> Result<ImportResult, String> {
    let (result, pool_changed, primary) = tokio::task::spawn_blocking(move || {
        let parsed = transfer::parse(&read_file(&path)?)?;
        let data = parsed.data.ok_or_else(|| TOO_NEW.to_string())?;
        let exists = |p: &str| std::path::Path::new(p).exists();
        let mut result = None;
        let mut before = None;
        let mut backup = None;
        let saved = settings::with_settings(|s| {
            if mode == Mode::Replace {
                backup = Some(backup_settings(s)?);
            }
            before = Some(s.clone());
            result = Some(transfer::apply(s, &data, mode, &exists)?);
            Ok(())
        })?;
        let pool_changed = before.is_none_or(|b| import_needs_new_pool(&b, &saved));
        let mut result = result.unwrap_or_default();
        result.backup_path = backup.map(|p| p.to_string_lossy().into_owned());
        Ok::<_, String>((result, pool_changed, saved.proxy_url.clone()))
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))??;

    // Мост: сайты и «не трогать» - файлом на лету. Новый список прокси -
    // правила, перерегистрация задачи и перезапуск, как при правке на
    // странице «Прокси». Иначе правила - через bridge_rules:
    // смена прокси WhatsApp не рвёт ответы Claude и звонки.
    let sites = tokio::task::spawn_blocking(crate::tasks::write_sites_file)
        .await
        .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    if let Err(e) = sites {
        tracing::warn!("перенос настроек: файл сайтов: {e}");
    }
    match primary.filter(|_| pool_changed) {
        Some(primary) => {
            // Правила - до перерегистрации: она не фатальна, а перезапуск
            // должен взять уже новые правила.
            match tokio::task::spawn_blocking(crate::tasks::write_rules_file).await {
                Ok(Ok(_)) => {}
                other => tracing::warn!("перенос настроек: файл правил: {other:?}"),
            }
            if let Err(e) = super::restart_with_pool(primary).await {
                tracing::warn!("перенос настроек: перезапуск моста: {e}");
            }
        }
        None => match tokio::task::spawn_blocking(crate::bridge_rules::refresh).await {
            Ok(Ok(how)) => tracing::info!("перенос настроек: правила моста - {how:?}"),
            other => tracing::warn!("перенос настроек: правила моста: {other:?}"),
        },
    }
    std::thread::spawn(|| {
        // Мост перечитывает сайты раз в 2 с - системный PAC после этого.
        std::thread::sleep(std::time::Duration::from_millis(2500));
        if let Err(e) = crate::system_pac::refresh() {
            tracing::warn!("обновление системного PAC: {e}");
        }
    });
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Перезапуск с новым списком - только если список прокси моста другой.
    /// Смена прокси WhatsApp или Claude при том же списке идёт через
    /// bridge_rules::refresh: WhatsApp - на ходу, Claude - перезапуском.
    #[test]
    fn import_restarts_with_new_pool_only_for_new_proxy_list() {
        let base = settings::Settings {
            proxies: vec!["http://u:p@1.1.1.1:80".into(), "http://u:p@2.2.2.2:80".into()],
            proxy_assignments: [("anthropic".to_string(), 0)].into(),
            ..Default::default()
        };
        let mut wa = base.clone();
        wa.proxy_assignments.insert("whatsapp".into(), 1);
        assert!(!import_needs_new_pool(&base, &wa), "прокси WhatsApp - без нового списка");
        let mut claude = base.clone();
        claude.proxy_assignments.insert("anthropic".into(), 1);
        assert!(!import_needs_new_pool(&base, &claude));
        let mut more = base.clone();
        more.proxies.push("http://u:p@3.3.3.3:80".into());
        assert!(import_needs_new_pool(&base, &more));
        let mut backup = base.clone();
        backup.proxy_backups.insert(base.proxies[0].clone(), vec!["http://u:p@4.4.4.4:80".into()]);
        assert!(import_needs_new_pool(&base, &backup), "новый резерв - тоже новый список");
    }

    #[test]
    fn replace_backup_lands_in_folder_and_path_is_reported() {
        let dir = std::env::temp_dir().join(format!("clod-transfer-test-{}", std::process::id()));
        let s = settings::Settings { proxies: vec!["http://u:p@1.1.1.1:80".into()], ..Default::default() };
        let path = backup_into(&dir.join("backups"), &s, 1_795_000_000).unwrap();
        assert_eq!(path.file_name().unwrap().to_string_lossy(), "settings-20261118-110640.json");
        let back: settings::Settings = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back.proxies, s.proxies);
        // Поле в ответе: путь при замене, null при слиянии.
        let r = ImportResult { backup_path: Some(path.to_string_lossy().into_owned()), ..Default::default() };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["backup_path"].as_str(), Some(path.to_string_lossy().as_ref()));
        assert!(serde_json::to_value(ImportResult::default()).unwrap()["backup_path"].is_null());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
