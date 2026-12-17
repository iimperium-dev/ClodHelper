//! Перенос настроек на другой компьютер одним файлом `.clodhelper`.
//!
//! Формат: JSON UTF-8 `{ format: "clodhelper-settings", version: 1, saved_at,
//! computer, app_version, with_secrets, data, sig }`. `sig` - SHA-256 (hex)
//! канонического `data` (ключи по алфавиту, без пробелов): защита от порчи,
//! не от подделки. Ссылки на прокси внутри `data` - адресом «хост:порт», а
//! не номером в пуле: на другом компьютере номера другие.
//!
//! Входит: пул прокси (без логина и пароля, если так выбрано), резервы,
//! имена прокси, сайты, закрепления сервисов, свои приложения и настройки
//! встроенных, браузеры «не трогать». Не входит: ключи и сроки магазина,
//! приватность, автозапуск, системные политики, счётчики, запасной путь к
//! прокси через VPN (он про VPN этого компьютера). Замена списка прокси
//! забывает правило Happ «напрямую»: оно было для прежних прокси.
//!
//! Решения - в чистых функциях над `Settings` (тесты без диска); файлы и
//! мост - в командах (commands::transfer).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::apps::{AppProfile, LaunchKind};
use crate::browser_ext::BypassApp;
use crate::settings::{self, proxy_addr_key, Settings, SiteEntry};

pub const FORMAT: &str = "clodhelper-settings";
pub const VERSION: u64 = 1;
/// Ошибка «не наш файл» - ровно эта строка (окно знает её).
pub const BAD_FILE: &str = "bad_file";
/// Сколько прокси помещается в пул (как settings::set_proxies).
const MAX_POOL: usize = 5;
/// Больше этого - точно не наш файл.
pub const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TransferCounts {
    pub proxies: usize,
    pub sites: usize,
    pub apps: usize,
}

/// Что внутри файла (mirror SettingsImportPreview).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    pub version: u64,
    pub saved_at: String,
    pub computer: String,
    pub counts: TransferCounts,
    pub newer: bool,
    pub has_secrets: bool,
}

/// Итог загрузки (mirror SettingsImportResult).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ImportResult {
    pub added: TransferCounts,
    pub skipped_apps: Vec<String>,
    /// Полный путь копии прежних настроек (перед заменой); None - копии не было.
    pub backup_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Merge,
    Replace,
}

// ─── Содержимое файла ────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Data {
    /// Пул по порядку ([0] - основной).
    #[serde(default)]
    pub proxies: Vec<ProxyItem>,
    /// Закрепления: группа сервисов → адрес прокси «хост:порт».
    #[serde(default)]
    pub assignments: BTreeMap<String, String>,
    #[serde(default)]
    pub sites: Vec<SiteItem>,
    #[serde(default)]
    pub apps: Vec<AppItem>,
    /// Браузеры и программы, которые «Сайты» не трогают.
    #[serde(default)]
    pub sites_bypass: Vec<BypassApp>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProxyItem {
    pub url: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub backups: Vec<BackupItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BackupItem {
    pub url: String,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SiteItem {
    pub id: String,
    pub name: String,
    pub domains: Vec<String>,
    /// Адрес прокси «хост:порт»; None - «Авто».
    #[serde(default)]
    pub proxy: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppItem {
    pub id: String,
    pub name: String,
    pub kind: LaunchKind,
    /// Путь - только у своих приложений (у встроенных он свой на каждом ПК).
    #[serde(default)]
    pub exe_path: Option<String>,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub process_names: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub hidden: bool,
    /// Адрес прокси «хост:порт»; None - «Авто».
    #[serde(default)]
    pub proxy: Option<String>,
    #[serde(default)]
    pub full_proxy: Option<bool>,
}

// ─── Подпись и разбор ────────────────────────────────────────────

/// Канонический JSON: ключи объектов по алфавиту, без пробелов.
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let body: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::String(k.clone()), canonical(&map[k])))
                .collect();
            format!("{{{}}}", body.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

pub fn sign(data: &Value) -> String {
    Sha256::digest(canonical(data).as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Разобранный файл.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub version: u64,
    pub saved_at: String,
    pub computer: String,
    pub with_secrets: bool,
    /// None - формат новее, `data` не разбиралось.
    pub data: Option<Data>,
}

/// Разобрать содержимое файла. Не наш формат, мусор, битая подпись -
/// `bad_file`; версия формата новее - без разбора `data`.
pub fn parse(text: &str) -> Result<Parsed, String> {
    let bad = || BAD_FILE.to_string();
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| bad())?;
    let obj = v.as_object().ok_or_else(bad)?;
    if obj.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(bad());
    }
    let version = obj.get("version").and_then(Value::as_u64).filter(|v| *v >= 1).ok_or_else(bad)?;
    let text_of = |k: &str| obj.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let mut parsed = Parsed {
        version,
        saved_at: text_of("saved_at"),
        computer: text_of("computer"),
        with_secrets: obj.get("with_secrets").and_then(Value::as_bool).unwrap_or(false),
        data: None,
    };
    if version > VERSION {
        return Ok(parsed);
    }
    let data = obj.get("data").filter(|d| d.is_object()).ok_or_else(bad)?;
    if obj.get("sig").and_then(Value::as_str) != Some(sign(data).as_str()) {
        return Err(bad());
    }
    parsed.data = Some(serde_json::from_value(data.clone()).map_err(|_| bad())?);
    Ok(parsed)
}

pub fn counts(d: &Data) -> TransferCounts {
    TransferCounts { proxies: d.proxies.len(), sites: d.sites.len(), apps: d.apps.len() }
}

/// Есть ли в URL логин или пароль.
pub fn has_credentials(url: &str) -> bool {
    authority(url).contains('@')
}

fn authority(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or("")
}

/// URL без логина и пароля, в остальном как был.
pub fn strip_credentials(url: &str) -> String {
    let auth = authority(url);
    let Some((_, host)) = auth.rsplit_once('@') else { return url.to_string() };
    let start = url.len() - url.split_once("://").map_or(url, |(_, r)| r).len();
    format!("{}{}{}", &url[..start], host, &url[start + auth.len()..])
}

pub fn preview(p: &Parsed) -> Preview {
    let (counts, has_secrets) = match &p.data {
        Some(d) => (
            counts(d),
            d.proxies
                .iter()
                .any(|x| has_credentials(&x.url) || x.backups.iter().any(|b| has_credentials(&b.url))),
        ),
        None => (TransferCounts::default(), p.with_secrets),
    };
    Preview {
        version: p.version,
        saved_at: p.saved_at.clone(),
        computer: p.computer.clone(),
        counts,
        newer: p.data.is_none(),
        has_secrets,
    }
}

// ─── Сохранение ──────────────────────────────────────────────────

/// Адрес прокси пула по номеру.
fn addr_of(pool: &[String], idx: Option<usize>) -> Option<String> {
    idx.and_then(|i| pool.get(i)).and_then(|u| proxy_addr_key(u))
}

/// Что из настроек уходит в файл.
pub fn collect(s: &Settings, with_secrets: bool) -> Data {
    let pool = settings::effective_proxies(s);
    let url_out = |u: &str| if with_secrets { u.to_string() } else { strip_credentials(u) };
    let label_of = |u: &str| s.proxy_labels.get(u).cloned();
    let proxies = pool
        .iter()
        .map(|u| ProxyItem {
            url: url_out(u),
            label: label_of(u),
            backups: s
                .proxy_backups
                .get(u)
                .into_iter()
                .flatten()
                .map(|b| BackupItem { url: url_out(b), label: label_of(b) })
                .collect(),
        })
        .collect();
    let assignments = s
        .proxy_assignments
        .iter()
        .filter_map(|(g, i)| Some((g.clone(), addr_of(&pool, Some(*i))?)))
        .collect();
    let sites = s
        .sites
        .iter()
        .map(|x| SiteItem {
            id: x.id.clone(),
            name: x.name.clone(),
            domains: x.domains.clone(),
            proxy: addr_of(&pool, x.proxy),
            enabled: x.enabled,
        })
        .collect();
    let apps = s
        .app_profiles
        .iter()
        .filter(|p| !p.builtin || builtin_changed(p))
        .map(|p| AppItem {
            id: p.id.clone(),
            name: p.name.clone(),
            kind: p.kind.clone(),
            exe_path: if p.builtin { None } else { p.exe_path.clone() },
            app_id: p.app_id.clone(),
            process_names: p.process_names.clone(),
            enabled: p.enabled,
            builtin: p.builtin,
            hidden: p.hidden,
            proxy: addr_of(&pool, p.proxy),
            full_proxy: p.full_proxy,
        })
        .collect();
    let sites_bypass = s
        .sites_bypass
        .iter()
        .map(|a| BypassApp { running: false, ..a.clone() })
        .collect();
    Data { proxies, assignments, sites, apps, sites_bypass }
}

/// Встроенное приложение выбрано или настроено человеком (иначе в файл не
/// нужно: найденные программы ложатся невыбранными сами).
fn builtin_changed(p: &AppProfile) -> bool {
    p.enabled || !p.hidden || p.proxy.is_some() || p.full_proxy.is_some()
}

/// Файл целиком: заголовок, данные и подпись.
pub fn envelope(data: &Data, with_secrets: bool, saved_at: &str, computer: &str) -> Value {
    let data = serde_json::to_value(data).unwrap_or(Value::Null);
    serde_json::json!({
        "format": FORMAT,
        "version": VERSION,
        "saved_at": saved_at,
        "computer": computer,
        "app_version": env!("CARGO_PKG_VERSION"),
        "with_secrets": with_secrets,
        "sig": sign(&data),
        "data": data,
    })
}

/// Время UTC в ISO 8601: «2026-11-20T09:14:00Z».
pub fn iso_utc(secs: u64) -> String {
    let (y, m, d, hh, mm, ss) = crate::claude_chats_export::civil(secs);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

// ─── Загрузка ────────────────────────────────────────────────────

/// Прокси, адрес которого уже есть (пул или резервы): номер в списке.
fn find_addr(list: &[String], addr: &str) -> Option<usize> {
    list.iter().position(|u| proxy_addr_key(u).as_deref() == Some(addr))
}

/// Номер прокси пула по адресу из файла.
fn pool_index(pool: &[String], addr: Option<&String>) -> Option<usize> {
    addr.and_then(|a| find_addr(pool, a))
}

fn check_urls(d: &Data) -> Result<(), String> {
    for u in d.proxies.iter().flat_map(|p| std::iter::once(&p.url).chain(p.backups.iter().map(|b| &b.url))) {
        // Без пароля (сохранили без секретов) proxy::parse его не примет -
        // там достаточно разборчивого адреса и знакомой схемы.
        let scheme_ok = u.split_once("://").map_or(true, |(sch, _)| {
            ["http", "https", "socks5", "socks5h"].contains(&sch.to_ascii_lowercase().as_str())
        });
        let ok = if has_credentials(u) { crate::proxy::parse(u).is_ok() } else { scheme_ok };
        if !ok || proxy_addr_key(u).is_none() {
            return Err("В файле есть прокси с ошибкой в адресе - сохраните файл заново".into());
        }
    }
    Ok(())
}

/// Свой номер для нового приложения: custom-<N>, не занятый.
fn free_custom_id(profiles: &[AppProfile]) -> String {
    (1..)
        .map(|n| format!("custom-{n}"))
        .find(|id| !profiles.iter().any(|p| &p.id == id))
        .unwrap_or_default()
}

/// Применить файл к настройкам. `exists` - есть ли путь на этом компьютере.
/// Ошибка - настройки не трогаются (вызывающий не сохраняет).
pub fn apply(s: &mut Settings, d: &Data, mode: Mode, exists: &dyn Fn(&str) -> bool) -> Result<ImportResult, String> {
    check_urls(d)?;
    let mut res = ImportResult::default();

    // ─ Прокси ─
    // Прокси этого компьютера (с паролями): файл без паролей их не затирает.
    let local = settings::bridge_upstreams(s);
    let url_for = |file_url: &str| -> String {
        if has_credentials(file_url) {
            return file_url.to_string();
        }
        let addr = proxy_addr_key(file_url);
        local
            .iter()
            .find(|u| proxy_addr_key(u) == addr && has_credentials(u))
            .cloned()
            .unwrap_or_else(|| file_url.to_string())
    };
    let mut pool: Vec<String> = if mode == Mode::Replace { Vec::new() } else { settings::effective_proxies(s) };
    if mode == Mode::Replace {
        if d.proxies.is_empty() {
            return Err("В файле нет прокси - заменять нечем. Выберите «Добавить к текущим»".into());
        }
        s.proxy_backups.clear();
        s.proxy_labels.clear();
        s.proxy_assignments.clear();
        // Правило Happ «напрямую» было для прежних прокси.
        s.happ_direct_hosts.clear();
    }
    let known = |s: &Settings, pool: &[String], addr: &str| {
        find_addr(pool, addr).is_some()
            || s.proxy_backups.values().flatten().any(|b| proxy_addr_key(b).as_deref() == Some(addr))
    };
    let mut new_count = 0usize;
    for p in &d.proxies {
        if !known(s, &pool, &proxy_addr_key(&p.url).unwrap_or_default()) {
            pool.push(url_for(&p.url));
            new_count += 1;
        }
    }
    if pool.len() > MAX_POOL {
        let now = pool.len() - new_count;
        return Err(format!(
            "Не хватает места для прокси: в программе помещается {MAX_POOL}, сейчас {now}, из файла добавилось бы {new_count}. Удалите лишние на странице «Прокси» или выберите «Заменить текущие»"
        ));
    }
    s.proxy_url = pool.first().cloned();
    s.proxies = pool.clone();
    // Резервы - к своему прокси (найденному по адресу), до MAX_BACKUPS.
    for p in &d.proxies {
        let Some(parent) = pool_index(&pool, proxy_addr_key(&p.url).as_ref()).map(|i| pool[i].clone()) else {
            continue;
        };
        for b in &p.backups {
            if known(s, &pool, &proxy_addr_key(&b.url).unwrap_or_default()) {
                continue;
            }
            let list = s.proxy_backups.entry(parent.clone()).or_default();
            if list.len() >= settings::MAX_BACKUPS {
                break;
            }
            list.push(url_for(&b.url));
        }
    }
    // Имена: у нового прокси - из файла, у своего - только если своего нет.
    let upstreams = settings::bridge_upstreams(s);
    for (url, label) in d
        .proxies
        .iter()
        .flat_map(|p| std::iter::once((&p.url, &p.label)).chain(p.backups.iter().map(|b| (&b.url, &b.label))))
    {
        let Some(label) = label.as_deref().map(str::trim).filter(|l| !l.is_empty()) else { continue };
        if let Some(i) = find_addr(&upstreams, &proxy_addr_key(url).unwrap_or_default()) {
            s.proxy_labels.entry(upstreams[i].clone()).or_insert_with(|| label.to_string());
        }
    }
    res.added.proxies = if mode == Mode::Replace { pool.len() } else { new_count };

    // ─ Закрепления: существующие не перетираем ─
    for (group, addr) in &d.assignments {
        if let Some(i) = pool_index(&pool, Some(addr)) {
            s.proxy_assignments.entry(group.clone()).or_insert(i);
        }
    }

    // ─ Сайты ─
    if mode == Mode::Replace {
        s.sites.clear();
    }
    for x in &d.sites {
        if s.sites.iter().any(|e| e.domains.iter().any(|dm| x.domains.contains(dm))) {
            continue;
        }
        let mut id = x.id.clone();
        if id.is_empty() || s.sites.iter().any(|e| e.id == id) {
            id = format!("{}-{}", if id.is_empty() { "site" } else { &id }, s.sites.len() + 1);
        }
        s.sites.push(SiteEntry {
            id,
            name: x.name.clone(),
            domains: x.domains.clone(),
            proxy: pool_index(&pool, x.proxy.as_ref()),
            enabled: x.enabled,
        });
        res.added.sites += 1;
    }

    // ─ Приложения ─
    if mode == Mode::Replace {
        s.app_profiles.retain(|p| p.builtin);
        // Встроенных, которых нет в файле, человек там не выбирал: как у
        // нового - найдены, но не выбраны, без своего прокси (номера прокси
        // прежнего пула всё равно не про новый).
        for p in s.app_profiles.iter_mut().filter(|p| !d.apps.iter().any(|a| a.builtin && a.id == p.id)) {
            p.hidden = true;
            p.enabled = false;
            p.proxy = None;
            p.full_proxy = None;
        }
    }
    for a in &d.apps {
        let proxy = pool_index(&pool, a.proxy.as_ref());
        if a.builtin {
            match s.app_profiles.iter_mut().find(|p| p.id == a.id) {
                Some(p) => {
                    let before = (p.enabled, p.hidden, p.proxy, p.full_proxy);
                    if mode == Mode::Replace {
                        p.enabled = a.enabled;
                        p.hidden = a.hidden;
                        p.proxy = proxy;
                        p.full_proxy = a.full_proxy;
                    } else {
                        p.enabled |= a.enabled;
                        // Выбрана в файле - выбрана и здесь.
                        p.hidden &= a.hidden;
                        p.proxy = p.proxy.or(proxy);
                        p.full_proxy = p.full_proxy.or(a.full_proxy);
                    }
                    if before != (p.enabled, p.hidden, p.proxy, p.full_proxy) || mode == Mode::Replace {
                        res.added.apps += 1;
                    }
                }
                // Встроенного ещё нет в настройках: путь найдёт сама программа.
                None => {
                    s.app_profiles.push(AppProfile {
                        id: a.id.clone(),
                        name: a.name.clone(),
                        kind: a.kind.clone(),
                        exe_path: None,
                        app_id: a.app_id.clone(),
                        process_names: a.process_names.clone(),
                        enabled: a.enabled,
                        builtin: true,
                        hidden: a.hidden,
                        proxy,
                        full_proxy: a.full_proxy,
                        no_proxy: false,
                    });
                    res.added.apps += 1;
                }
            }
            continue;
        }
        // Своё приложение: файла нет на этом компьютере - пропустить.
        let present = match a.exe_path.as_deref() {
            Some(path) => exists(path),
            None => a.app_id.is_some(),
        };
        if !present {
            res.skipped_apps.push(a.name.clone());
            continue;
        }
        let same = |p: &AppProfile| match (&p.exe_path, &a.exe_path) {
            (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
            _ => p.app_id.is_some() && p.app_id == a.app_id,
        };
        if s.app_profiles.iter().any(same) {
            continue;
        }
        let id = if s.app_profiles.iter().any(|p| p.id == a.id) || a.id.is_empty() {
            free_custom_id(&s.app_profiles)
        } else {
            a.id.clone()
        };
        s.app_profiles.push(AppProfile {
            id,
            name: a.name.clone(),
            kind: a.kind.clone(),
            exe_path: a.exe_path.clone(),
            app_id: a.app_id.clone(),
            process_names: a.process_names.clone(),
            enabled: a.enabled,
            builtin: false,
            hidden: a.hidden,
            proxy,
            full_proxy: a.full_proxy,
            no_proxy: false,
        });
        res.added.apps += 1;
    }

    // ─ Браузеры «не трогать» ─
    if mode == Mode::Replace {
        s.sites_bypass.clear();
    }
    for b in &d.sites_bypass {
        if s.sites_bypass.iter().any(|x| x.dir.eq_ignore_ascii_case(&b.dir)) {
            continue;
        }
        if !exists(&b.dir) {
            res.skipped_apps.push(b.name.clone());
            continue;
        }
        s.sites_bypass.push(BypassApp { running: false, ..b.clone() });
    }

    // Имена, магазин и метки «не предупреждать» - только у живых прокси.
    settings::retain_labels(s);
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "http://alice:pw1@1.1.1.1:8000";
    const B: &str = "socks5://bob:pw2@2.2.2.2:1080";
    const C: &str = "http://carol:pw3@3.3.3.3:3128";

    fn app(id: &str, path: Option<&str>, builtin: bool) -> AppProfile {
        AppProfile {
            id: id.into(),
            name: format!("App {id}"),
            kind: if builtin { LaunchKind::ExeFlag } else { LaunchKind::Custom },
            exe_path: path.map(str::to_string),
            app_id: None,
            process_names: vec![],
            enabled: true,
            builtin,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        }
    }

    fn source() -> Settings {
        let mut s = Settings {
            proxies: vec![A.into(), B.into()],
            proxy_url: Some(A.into()),
            proxy_backups: [(A.to_string(), vec![C.to_string()])].into(),
            proxy_labels: [(A.to_string(), "Главный".to_string()), (C.to_string(), "Запас".to_string())].into(),
            proxy_assignments: [("anthropic".to_string(), 1)].into(),
            sites: vec![SiteEntry {
                id: "yt".into(),
                name: "YouTube".into(),
                domains: vec!["youtube.com".into(), "googlevideo.com".into()],
                proxy: Some(1),
                enabled: true,
            }],
            app_profiles: vec![app("custom-1", Some("C:\\Apps\\tool.exe"), false), app("custom-2", Some("C:\\Gone\\x.exe"), false), app("vscode", Some("C:\\VS\\Code.exe"), true)],
            sites_bypass: vec![BypassApp { name: "Dolphin".into(), dir: "C:\\Dolphin".into(), running: true, exe: None }],
            ..Default::default()
        };
        s.shop_proxies.insert(A.into(), settings::ShopMeta { key: "SECRET".into(), ..Default::default() });
        s
    }

    fn exists(p: &str) -> bool {
        !p.contains("Gone")
    }

    fn round_trip(s: &Settings, with_secrets: bool) -> Data {
        let file = envelope(&collect(s, with_secrets), with_secrets, "2026-11-20T09:14:00Z", "DESKTOP");
        let text = serde_json::to_string_pretty(&file).unwrap();
        let p = parse(&text).unwrap();
        assert_eq!((p.version, p.computer.as_str()), (1, "DESKTOP"));
        p.data.unwrap()
    }

    #[test]
    fn export_import_round_trip() {
        let src = source();
        let data = round_trip(&src, true);
        assert!(!serde_json::to_string(&data).unwrap().contains("SECRET"), "ключи магазина не уходят");
        let mut dst = Settings { app_profiles: vec![app("vscode", Some("D:\\Code.exe"), true)], ..Default::default() };
        let r = apply(&mut dst, &data, Mode::Merge, &exists).unwrap();
        assert_eq!(dst.proxies, vec![A.to_string(), B.to_string()]);
        assert_eq!(dst.proxy_url.as_deref(), Some(A));
        assert_eq!(dst.proxy_backups.get(A), Some(&vec![C.to_string()]));
        assert_eq!(dst.proxy_labels.get(C).map(String::as_str), Some("Запас"));
        assert_eq!(dst.proxy_assignments.get("anthropic"), Some(&1));
        assert_eq!(dst.sites[0].proxy, Some(1));
        assert_eq!(dst.sites[0].domains, src.sites[0].domains);
        assert_eq!(dst.sites_bypass.len(), 1);
        assert!(!dst.sites_bypass[0].running);
        assert!(dst.shop_proxies.is_empty());
        // Путь встроенного - свой на этом компьютере.
        assert_eq!(dst.app_profiles.iter().find(|p| p.id == "vscode").unwrap().exe_path.as_deref(), Some("D:\\Code.exe"));
        assert!(dst.app_profiles.iter().any(|p| p.exe_path.as_deref() == Some("C:\\Apps\\tool.exe")));
        assert_eq!(r.added.proxies, 2);
        assert_eq!(r.added.sites, 1);
        assert_eq!(r.skipped_apps, vec!["App custom-2".to_string()]);
    }

    #[test]
    fn export_without_secrets() {
        let data = round_trip(&source(), false);
        let text = serde_json::to_string(&data).unwrap();
        for secret in ["alice", "pw1", "bob", "pw2", "carol", "pw3"] {
            assert!(!text.contains(secret), "{secret}");
        }
        assert_eq!(data.proxies[0].url, "http://1.1.1.1:8000");
        assert_eq!(data.proxies[1].url, "socks5://2.2.2.2:1080");
        assert_eq!(data.proxies[0].label.as_deref(), Some("Главный"));
        // Ссылки на прокси - адресом, не номером.
        assert_eq!(data.assignments.get("anthropic").map(String::as_str), Some("2.2.2.2:1080"));
        assert_eq!(data.sites[0].proxy.as_deref(), Some("2.2.2.2:1080"));
        let file = envelope(&data, false, "t", "pc");
        assert!(!preview(&parse(&file.to_string()).unwrap()).has_secrets);
    }

    #[test]
    fn merge_has_no_duplicates() {
        let data = round_trip(&source(), false);
        // Тот же прокси уже есть - с паролем; сайт пересекается по домену.
        let mut dst = Settings {
            proxies: vec![A.into()],
            proxy_url: Some(A.into()),
            proxy_assignments: [("anthropic".to_string(), 0)].into(),
            sites: vec![SiteEntry { id: "mine".into(), name: "YT".into(), domains: vec!["youtube.com".into()], proxy: None, enabled: false }],
            app_profiles: vec![app("custom-1", Some("c:\\apps\\TOOL.exe"), false), app("vscode", None, true)],
            ..Default::default()
        };
        let r = apply(&mut dst, &data, Mode::Merge, &exists).unwrap();
        assert_eq!(dst.proxies, vec![A.to_string(), "socks5://2.2.2.2:1080".to_string()], "пароль у своего прокси остался");
        assert_eq!(dst.proxy_assignments.get("anthropic"), Some(&0), "закрепление не перетёрто");
        assert_eq!(dst.sites.len(), 1);
        assert_eq!(dst.app_profiles.len(), 2, "то же приложение второй раз не добавлено");
        assert_eq!(r.added, TransferCounts { proxies: 1, sites: 0, apps: 0 });
        // Второй раз - ничего нового.
        let again = apply(&mut dst, &data, Mode::Merge, &exists).unwrap();
        assert_eq!(again.added, TransferCounts::default());
        assert_eq!(dst.proxies.len(), 2);
    }

    #[test]
    fn merge_over_pool_limit_writes_nothing() {
        let data = round_trip(&source(), true);
        let full: Vec<String> = (1..=4).map(|i| format!("http://9.9.9.{i}:80")).collect();
        let dst = Settings { proxies: full.clone(), proxy_url: full.first().cloned(), ..Default::default() };
        let before = serde_json::to_string(&dst).unwrap();
        let mut work = dst.clone();
        let err = apply(&mut work, &data, Mode::Merge, &exists).unwrap_err();
        assert!(err.contains("помещается 5"), "{err}");
        assert!(!err.contains("pw1") && !err.contains('@'), "{err}");
        // Вызывающий не сохраняет при ошибке - исходные настройки целы.
        assert_eq!(serde_json::to_string(&dst).unwrap(), before);
    }

    #[test]
    fn replace_swaps_everything_listed() {
        let data = round_trip(&source(), true);
        let mut dst = Settings {
            proxies: vec!["http://8.8.8.8:80".into()],
            proxy_url: Some("http://8.8.8.8:80".into()),
            proxy_labels: [("http://8.8.8.8:80".to_string(), "Старый".to_string())].into(),
            sites: vec![SiteEntry { id: "old".into(), name: "Old".into(), domains: vec!["old.com".into()], proxy: None, enabled: true }],
            app_profiles: vec![app("custom-9", Some("C:\\Apps\\old.exe"), false), app("vscode", None, true)],
            privacy_notice_seen: true,
            ..Default::default()
        };
        let r = apply(&mut dst, &data, Mode::Replace, &exists).unwrap();
        assert_eq!(dst.proxies, vec![A.to_string(), B.to_string()]);
        assert!(!dst.proxy_labels.contains_key("http://8.8.8.8:80"));
        assert_eq!(dst.sites.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["yt"]);
        assert!(!dst.app_profiles.iter().any(|p| p.id == "custom-9"));
        assert!(dst.privacy_notice_seen, "приватность не трогается");
        assert_eq!(r.added.proxies, 2);
        assert_eq!(r.skipped_apps, vec!["App custom-2".to_string()]);
    }

    /// В файл попадают только выбранные или настроенные встроенные: найденные,
    /// но не выбранные, ложатся невыбранными сами. Выбранная в файле -
    /// выбрана и здесь; «Заменить текущие» снимает выбор с тех, кого в файле нет.
    #[test]
    fn builtin_choice_travels_with_the_file() {
        let mut src = source();
        let mut found = app("antigravity", None, true);
        (found.enabled, found.hidden) = (false, true);
        let mut chosen = app("telegram", None, true);
        chosen.enabled = false;
        src.app_profiles.extend([found, chosen]);
        let data = round_trip(&src, false);
        let ids: Vec<&str> = data.apps.iter().filter(|a| a.builtin).map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["vscode", "telegram"], "найденная, но не выбранная - не в файле");

        // «Добавить к текущим»: выбранная в файле становится выбранной, свой выбор остаётся.
        let hidden = |id: &str| {
            let mut p = app(id, None, true);
            (p.enabled, p.hidden) = (false, true);
            p
        };
        let mut mine = app("codex", None, true);
        mine.enabled = false;
        let mut dst = Settings { app_profiles: vec![hidden("telegram"), hidden("vscode"), mine.clone()], ..Default::default() };
        apply(&mut dst, &data, Mode::Merge, &exists).unwrap();
        let get = |s: &Settings, id: &str| s.app_profiles.iter().find(|p| p.id == id).cloned().unwrap();
        assert!(!get(&dst, "telegram").hidden && !get(&dst, "vscode").hidden);
        assert!(!get(&dst, "codex").hidden, "выбор на этом компьютере не снимается");

        // «Заменить текущие»: кого нет в файле - не выбран, без своего прокси.
        mine.proxy = Some(0);
        let mut dst = Settings { app_profiles: vec![hidden("telegram"), mine], ..Default::default() };
        apply(&mut dst, &data, Mode::Replace, &exists).unwrap();
        let codex = get(&dst, "codex");
        assert!(codex.hidden && !codex.enabled && codex.proxy.is_none());
        assert!(!get(&dst, "telegram").hidden);
    }

    #[test]
    fn replace_keeps_local_passwords() {
        let data = round_trip(&source(), false);
        let mut dst = Settings {
            proxies: vec![B.into()],
            proxy_url: Some(B.into()),
            happ_direct_hosts: vec!["9.9.9.9".into()],
            vpn_fallback: Some(true),
            ..Default::default()
        };
        apply(&mut dst, &data, Mode::Replace, &exists).unwrap();
        assert_eq!(dst.proxies, vec!["http://1.1.1.1:8000".to_string(), B.to_string()]);
        assert_eq!(dst.proxy_assignments.get("anthropic"), Some(&1));
        // Правило Happ было для прежних прокси; запасной путь - про этот компьютер.
        assert!(dst.happ_direct_hosts.is_empty());
        assert_eq!(dst.vpn_fallback, Some(true));
    }

    #[test]
    fn bad_files() {
        let good = envelope(&collect(&source(), true), true, "t", "pc");
        for text in [
            "".to_string(),
            "garbage".to_string(),
            "[]".to_string(),
            r#"{"format":"other","version":1}"#.to_string(),
            r#"{"format":"clodhelper-settings","version":1,"data":{},"sig":"00"}"#.to_string(),
        ] {
            assert_eq!(parse(&text).unwrap_err(), BAD_FILE, "{text}");
        }
        // Испорченные данные - подпись не сходится.
        let mut broken = good.clone();
        broken["data"]["proxies"][0]["url"] = Value::String("http://6.6.6.6:1".into());
        assert_eq!(parse(&broken.to_string()).unwrap_err(), BAD_FILE);
        // BOM и порядок ключей подписи не мешают.
        let text = format!("\u{feff}{}", serde_json::to_string_pretty(&good).unwrap());
        assert!(parse(&text).is_ok());
    }

    #[test]
    fn newer_format_is_not_parsed() {
        let text = r#"{"format":"clodhelper-settings","version":9,"saved_at":"2027-01-01T00:00:00Z","computer":"PC","with_secrets":true,"data":"новое"}"#;
        let p = parse(text).unwrap();
        assert!(p.data.is_none());
        let pv = preview(&p);
        assert!(pv.newer && pv.has_secrets);
        assert_eq!((pv.version, pv.computer.as_str()), (9, "PC"));
        assert_eq!(pv.counts, TransferCounts::default());
    }

    #[test]
    fn credentials_are_stripped_in_place() {
        assert_eq!(strip_credentials("http://u:p@h.com:80"), "http://h.com:80");
        assert_eq!(strip_credentials("u:p@1.2.3.4:80"), "1.2.3.4:80");
        assert_eq!(strip_credentials("http://1.2.3.4:80"), "http://1.2.3.4:80");
        assert_eq!(strip_credentials("http://u:p%40x@h:1/path"), "http://h:1/path");
        assert!(has_credentials("socks5://a:b@h:1"));
        assert!(!has_credentials("socks5://h:1"));
    }

    #[test]
    fn iso_time() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_795_000_000), "2026-11-18T11:06:40Z");
    }

    #[test]
    fn signature_ignores_key_order() {
        let a: Value = serde_json::from_str(r#"{"b":1,"a":{"y":[1,{"q":2,"p":3}],"x":"т"}}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":{"x":"т","y":[1,{"p":3,"q":2}]},"b":1}"#).unwrap();
        assert_eq!(sign(&a), sign(&b));
    }
}
