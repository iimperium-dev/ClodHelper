//! Программы из магазина приложений Windows: находятся в «Добавить», а
//! способ пустить их через прокси выбирается по манифесту пакета.
//!
//! - Electron/Chromium - exe пакета с `--proxy-server`, как Codex;
//! - окно на движке Edge (WhatsApp) - настройка Windows для этой программы
//!   (webview2_route.rs), один запрос прав администратора;
//! - псевдоним запуска - переменные прокси;
//! - песочница Windows (AppContainer) - пока никак: строка видна, но тихая.
//!
//! Разбор манифеста и выбор способа - чистые функции (тесты на любой ОС).
//! Перебор пакетов - только Windows (репозиторий пакетов в реестре).
//! Clod Helper ничего не добавляет сам: только находит.

// Перебор пакетов и запись настройки - только Windows: на macOS часть
// функций нужна лишь тестам.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

/// Полное имя пакета «Имя_Версия_Арх_Ресурс_Издатель».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageId {
    pub name: String,
    pub version: Vec<u32>,
    /// Пусто у обычного пакета; у языковых и «~» наборов - не пусто.
    pub resource: String,
    pub publisher: String,
}

impl PackageId {
    pub fn parse(full: &str) -> Option<Self> {
        let parts: Vec<&str> = full.split('_').collect();
        let [name, version, _arch, resource, publisher] = parts.as_slice() else {
            return None;
        };
        if name.is_empty() || publisher.is_empty() {
            return None;
        }
        Some(Self {
            name: name.to_string(),
            version: version.split('.').map(|p| p.parse().unwrap_or(0)).collect(),
            resource: resource.to_string(),
            publisher: publisher.to_string(),
        })
    }

    pub fn family(&self) -> String {
        format!("{}_{}", self.name, self.publisher)
    }
}

/// Системные пакеты Windows (поиск, «Пуск», настройки) - не программы.
const SYSTEM_PUBLISHER: &str = "cw5n1h2txyewy";

/// Пакеты встроенных строк: их находит своя строка (Claude Desktop, Codex,
/// Telegram), второй строкой из магазина они не показываются.
const BUILTIN_PACKAGES: [(&str, &str); 3] = [
    ("AnthropicPBC.Claude", "claude-desktop"),
    ("OpenAI.Codex", "codex"),
    ("TelegramMessengerLLP.TelegramDesktop", "telegram"),
];

/// Встроенная строка для пакета (по имени пакета или AppID «Семейство!Id»).
pub fn builtin_for(name_or_aumid: &str) -> Option<&'static str> {
    let name = name_or_aumid.split(['_', '!']).next()?;
    BUILTIN_PACKAGES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, id)| *id)
}

/// Группы адресов программ из магазина (как tasks::SERVICE_GROUPS): их
/// прокси выбирается в настройках программы, без нового окна прав.
pub const STORE_SERVICE_GROUPS: &[(&str, &[&str])] =
    &[("whatsapp", &["whatsapp.com", "whatsapp.net", "wa.me", "whatsapp.biz"])];

/// Пакеты с группой адресов.
const STORE_GROUP_OF: [(&str, &str); 1] = [("5319275A.WhatsAppDesktop", "whatsapp")];

/// Группа адресов программы по AppID («Семейство!Id») или имени пакета.
pub fn group_for(name_or_aumid: &str) -> Option<&'static str> {
    let name = name_or_aumid.split(['_', '!']).next()?;
    STORE_GROUP_OF.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, g)| *g)
}

/// Домены группы.
pub fn group_domains(group: &str) -> &'static [&'static str] {
    STORE_SERVICE_GROUPS.iter().find(|(g, _)| *g == group).map_or(&[], |(_, d)| *d)
}

/// Как пишут названия по-русски: «вацап» находит WhatsApp.
const ALIASES: [(&str, &str); 6] = [
    ("вацап", "whatsapp"),
    ("ватсап", "whatsapp"),
    ("вотсап", "whatsapp"),
    ("ватцап", "whatsapp"),
    ("вотсапп", "whatsapp"),
    ("ватсапп", "whatsapp"),
];

/// Дополнительные строки поиска для русских названий программ: начало
/// названия от трёх букв или название целиком (с хвостом).
pub fn alias_needles(query: &str) -> Vec<String> {
    let q = query.trim().to_lowercase();
    if q.chars().count() < 3 {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for (ru, en) in ALIASES {
        if (ru.starts_with(q.as_str()) || q.starts_with(ru)) && !out.iter().any(|o| o == en) {
            out.push(en.to_string());
        }
    }
    out
}

// ─── Манифест ────────────────────────────────────────────────────

/// Что нужно из AppxManifest.xml.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Manifest {
    pub framework: bool,
    pub resource: bool,
    /// Объявлена зависимость от движка Edge (Microsoft.WebView2).
    pub webview2_dep: bool,
    pub display_name: String,
    pub apps: Vec<ManifestApp>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ManifestApp {
    pub id: String,
    /// Путь exe внутри пакета; пусто - нет.
    pub executable: String,
    pub entry_point: String,
    pub trust_level: String,
    pub display_name: String,
    /// AppListEntry="none": в «Пуске» не показывается.
    pub hidden: bool,
    /// Псевдоним запуска (%LOCALAPPDATA%\Microsoft\WindowsApps\имя.exe).
    pub alias: Option<String>,
}

/// Открывающие теги с этим именем без префикса пространства имён:
/// (позиция «<», текст атрибутов).
fn start_tags<'a>(xml: &'a str, local: &str) -> Vec<(usize, &'a str)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(off) = xml[i..].find('<') {
        let start = i + off;
        let rest = &xml[start + 1..];
        let name_len = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        let name = &rest[..name_len];
        if name_len > 0 && !name.starts_with(['?', '!']) && name.rsplit(':').next() == Some(local) {
            let end = rest.find('>').map_or(xml.len(), |e| start + 1 + e);
            out.push((start, &xml[start + 1 + name_len..end]));
        }
        i = start + 1;
    }
    out
}

/// Значение атрибута по имени без префикса («uap10:TrustLevel» - TrustLevel).
fn attr(tag: &str, local: &str) -> Option<String> {
    let mut s = tag;
    loop {
        s = s.trim_start();
        let eq = s.find('=')?;
        let key = s[..eq].trim();
        let after = s[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let len = after[1..].find(quote)?;
        if key.rsplit(':').next() == Some(local) {
            return Some(unescape(&after[1..1 + len]));
        }
        s = &after[len + 2..];
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Текст первого элемента с этим именем внутри `xml`.
fn element_text(xml: &str, local: &str) -> Option<String> {
    let (pos, tag) = *start_tags(xml, local).first()?;
    if tag.trim_end().ends_with('/') {
        return None;
    }
    let body = &xml[pos..];
    let text = &body[body.find('>')? + 1..];
    Some(unescape(text[..text.find('<')?].trim()))
}

/// Разобрать манифест пакета. None - это не манифест.
pub fn parse_manifest(xml: &str) -> Option<Manifest> {
    start_tags(xml, "Package").first()?;
    let props = xml
        .find("<Properties")
        .map(|s| {
            let rest = &xml[s..];
            &rest[..rest.find("</Properties>").unwrap_or(rest.len())]
        })
        .unwrap_or("");
    let flag = |name: &str| element_text(props, name).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let webview2_dep = start_tags(xml, "ExternalDependency")
        .iter()
        .any(|(_, t)| attr(t, "Name").is_some_and(|n| n.eq_ignore_ascii_case("Microsoft.WebView2")));

    let starts = start_tags(xml, "Application");
    let apps_end = xml.find("</Applications>").unwrap_or(xml.len());
    let mut apps = Vec::new();
    for (k, (pos, tag)) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(apps_end, |(next, _)| *next).max(*pos);
        let body = &xml[*pos..end];
        let Some(id) = attr(tag, "Id") else { continue };
        let executable = attr(tag, "Executable").unwrap_or_default();
        let visual = start_tags(body, "VisualElements").first().map(|(_, t)| *t);
        apps.push(ManifestApp {
            id,
            entry_point: attr(tag, "EntryPoint").unwrap_or_default(),
            trust_level: attr(tag, "TrustLevel").unwrap_or_default(),
            display_name: visual.and_then(|t| attr(t, "DisplayName")).unwrap_or_default(),
            hidden: visual
                .and_then(|t| attr(t, "AppListEntry"))
                .is_some_and(|v| v.eq_ignore_ascii_case("none")),
            alias: app_alias(body, &executable),
            executable,
        });
    }
    Some(Manifest {
        framework: flag("Framework"),
        resource: flag("ResourcePackage"),
        webview2_dep,
        display_name: element_text(props, "DisplayName").unwrap_or_default(),
        apps,
    })
}

/// Псевдоним запуска приложения: расширение без своего Executable или с
/// тем же, что у приложения.
fn app_alias(body: &str, executable: &str) -> Option<String> {
    let norm = |s: &str| s.replace('/', "\\").trim_start_matches('\\').to_lowercase();
    let aliases = start_tags(body, "ExecutionAlias");
    start_tags(body, "Extension").into_iter().find_map(|(pos, tag)| {
        if !attr(tag, "Category").is_some_and(|c| c.eq_ignore_ascii_case("windows.appExecutionAlias")) {
            return None;
        }
        if attr(tag, "Executable").is_some_and(|e| norm(&e) != norm(executable)) {
            return None;
        }
        aliases.iter().find(|(p, _)| *p > pos).and_then(|(_, t)| attr(t, "Alias"))
    })
}

/// Строка ресурса для SHLoadIndirectString: «ms-resource:Ключ» манифеста →
/// «@{ПолноеИмя?ms-resource://Имя/Resources/Ключ}». None - не ресурс.
pub fn indirect_ref(full_name: &str, package_name: &str, value: &str) -> Option<String> {
    let key = value.strip_prefix("ms-resource:")?;
    let uri = if key.starts_with("//") {
        format!("ms-resource:{key}")
    } else if key.starts_with('/') {
        format!("ms-resource://{package_name}{key}")
    } else {
        format!("ms-resource://{package_name}/Resources/{key}")
    };
    Some(format!("@{{{full_name}?{uri}}}"))
}

// ─── Как пустить через прокси ────────────────────────────────────

/// Почему программу из магазина пока нельзя пустить через прокси.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Песочница Windows (AppContainer): прокси моста ей недоступен.
    Container,
    /// Не знаем способа.
    NoMethod,
}

/// Способ пустить программу из магазина через прокси.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Electron/Chromium: exe пакета с `--proxy-server`.
    ExeFlag,
    /// Окно на движке Edge: настройка Windows для программы. `calls_direct` -
    /// в пакете свой модуль звонков (они могут идти напрямую).
    WebView { calls_direct: bool },
    /// Псевдоним запуска: переменные прокси.
    Env,
    Unsupported(Why),
}

impl Route {
    /// Для окна поиска: "ok" - добавится сразу, "ask" - спросит разрешение
    /// Windows, "no" - пока нельзя.
    pub fn store(self) -> &'static str {
        match self {
            Route::ExeFlag | Route::Env => "ok",
            Route::WebView { .. } => "ask",
            Route::Unsupported(_) => "no",
        }
    }

    pub fn why(self) -> Option<&'static str> {
        match self {
            Route::Unsupported(Why::Container) => Some("container"),
            Route::Unsupported(Why::NoMethod) => Some("no_method"),
            _ => None,
        }
    }

    /// Для строки «Приложений».
    pub fn name(self) -> &'static str {
        match self {
            Route::ExeFlag => "exe",
            Route::WebView { .. } => "webview",
            Route::Env => "env",
            Route::Unsupported(_) => "none",
        }
    }
}

/// Полное доверие (обычная программа Windows), а не песочница.
pub fn full_trust(app: &ManifestApp) -> bool {
    if app.trust_level.eq_ignore_ascii_case("appContainer") {
        return false;
    }
    app.entry_point.eq_ignore_ascii_case("Windows.FullTrustApplication")
        || app.trust_level.eq_ignore_ascii_case("mediumIL")
}

/// Файлы Electron/Chromium рядом с exe.
const CHROMIUM_FILES: [&str; 4] = ["resources.pak", "chrome_100_percent.pak", "v8_context_snapshot.bin", "resources\\app.asar"];
/// Библиотеки движка Edge в пакете.
const WEBVIEW2_FILES: [&str; 2] = ["Microsoft.Web.WebView2.Core.dll", "WebView2Loader.dll"];

/// Выбрать способ. `has` - есть ли файл по пути внутри пакета;
/// `root_names` - имена файлов в корне пакета (для модуля звонков).
pub fn classify(m: &Manifest, app: &ManifestApp, has: &dyn Fn(&str) -> bool, root_names: &[String]) -> Route {
    if !full_trust(app) {
        return Route::Unsupported(Why::Container);
    }
    if app.executable.is_empty() {
        return Route::Unsupported(Why::NoMethod);
    }
    let exe = app.executable.replace('/', "\\");
    let dir = exe.rsplit_once('\\').map_or("", |(d, _)| d);
    let at = |f: &str| if dir.is_empty() { f.to_string() } else { format!("{dir}\\{f}") };
    if CHROMIUM_FILES.iter().any(|f| has(&at(f))) {
        return Route::ExeFlag;
    }
    if m.webview2_dep || WEBVIEW2_FILES.iter().any(|f| has(f) || (!dir.is_empty() && has(&at(f)))) {
        let calls_direct = root_names.iter().any(|n| {
            let n = n.to_ascii_lowercase();
            n.contains("voip") && n.ends_with(".dll")
        });
        return Route::WebView { calls_direct };
    }
    if app.alias.is_some() {
        return Route::Env;
    }
    Route::Unsupported(Why::NoMethod)
}

/// Пакет годится для поиска: обычный (не ресурсы, не библиотека, не часть
/// Windows) и не встроенная строка.
pub fn package_listable(id: &PackageId, m: &Manifest) -> bool {
    id.resource.is_empty()
        && !m.framework
        && !m.resource
        && !id.publisher.eq_ignore_ascii_case(SYSTEM_PUBLISHER)
        && builtin_for(&id.name).is_none()
}

/// Приложение пакета видно человеку в «Пуске» и у него есть exe.
pub fn app_listable(app: &ManifestApp) -> bool {
    !app.hidden && !app.executable.is_empty()
}

/// Новейший пакет каждого семейства среди годных (отбор - до выбора
/// версии: у языкового пакета или пакета без манифеста версия бывает выше).
pub fn newest_per_family<T>(packages: Vec<(PackageId, T)>) -> Vec<(PackageId, T)> {
    let mut best: Vec<(PackageId, T)> = Vec::new();
    for (id, item) in packages {
        match best.iter().position(|(b, _)| b.family().eq_ignore_ascii_case(&id.family())) {
            Some(i) if best[i].0.version >= id.version => {}
            Some(i) => best[i] = (id, item),
            None => best.push((id, item)),
        }
    }
    best
}

/// AppID «Семейство!Id» в том виде, что пишет программа: только буквы,
/// цифры, точки, дефисы; семейство - «Имя_Издатель».
pub fn valid_aumid(s: &str) -> bool {
    let Some((family, app)) = s.split_once('!') else { return false };
    let ok = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    let Some((name, publisher)) = family.split_once('_') else { return false };
    ok(name) && ok(app) && publisher.len() == 13 && publisher.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Найденная программа из магазина.
#[derive(Debug, Clone, PartialEq)]
pub struct StoreItem {
    pub name: String,
    pub aumid: String,
    pub route: Route,
    /// Имя главного процесса (exe без папки).
    pub exe: String,
    /// Псевдоним запуска (для способа Env).
    pub alias: Option<String>,
}

// ─── Windows: пакеты пользователя ────────────────────────────────

#[cfg(target_os = "windows")]
mod os {
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// Разобранный пакет: его строки поиска (по FullName - не меняется
    /// без обновления пакета).
    type Entry = Option<Arc<Vec<StoreItem>>>;

    static PACKAGES: Mutex<Option<HashMap<String, Entry>>> = Mutex::new(None);
    static ITEMS: Mutex<Option<(Instant, Arc<Vec<StoreItem>>)>> = Mutex::new(None);
    const TTL: Duration = Duration::from_secs(30);

    /// Все программы из магазина для поиска (кэш 30 с, манифесты - по
    /// FullName).
    pub fn items() -> Arc<Vec<StoreItem>> {
        if let Some((t, v)) = ITEMS.lock().ok().and_then(|c| c.clone()) {
            if t.elapsed() < TTL {
                return v;
            }
        }
        let started = Instant::now();
        let all = crate::win::all_store_packages();
        let mut parsed: Vec<(PackageId, Arc<Vec<StoreItem>>)> = Vec::new();
        for p in all {
            let Some(id) = PackageId::parse(&p.full_name) else { continue };
            if !id.resource.is_empty() || id.publisher.eq_ignore_ascii_case(SYSTEM_PUBLISHER) {
                continue;
            }
            let cached = PACKAGES.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&p.full_name).cloned()));
            let entry = match cached {
                Some(e) => e,
                None => {
                    let e = package_items(&id, &p.full_name, &p.root).map(Arc::new);
                    if let Ok(mut c) = PACKAGES.lock() {
                        c.get_or_insert_with(HashMap::new).insert(p.full_name.clone(), e.clone());
                    }
                    e
                }
            };
            if let Some(items) = entry {
                parsed.push((id, items));
            }
        }
        let list: Vec<StoreItem> = newest_per_family(parsed)
            .into_iter()
            .flat_map(|(_, items)| items.iter().cloned().collect::<Vec<_>>())
            .collect();
        tracing::debug!("программы из магазина: {} за {:?}", list.len(), started.elapsed());
        let list = Arc::new(list);
        if let Ok(mut c) = ITEMS.lock() {
            *c = Some((Instant::now(), list.clone()));
        }
        list
    }

    /// Строки пакета; None - пакет не годится (нет манифеста, библиотека…).
    fn package_items(id: &PackageId, full_name: &str, root: &Path) -> Option<Vec<StoreItem>> {
        let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).ok()?;
        let m = parse_manifest(&xml)?;
        if !package_listable(id, &m) {
            return None;
        }
        let root_names: Vec<String> = std::fs::read_dir(root)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect())
            .unwrap_or_default();
        let has = |rel: &str| root.join(rel).is_file();
        let family = id.family();
        let mut out = Vec::new();
        for app in m.apps.iter().filter(|a| app_listable(a)) {
            let Some(name) = display_name(id, full_name, &m, app) else { continue };
            out.push(StoreItem {
                name,
                aumid: format!("{family}!{}", app.id),
                route: classify(&m, app, &has, &root_names),
                exe: app.executable.replace('/', "\\").rsplit('\\').next().unwrap_or_default().to_string(),
                alias: app.alias.clone(),
            });
        }
        Some(out)
    }

    /// Имя как в «Пуске»: из ресурсов пакета на языке Windows.
    fn display_name(id: &PackageId, full_name: &str, m: &Manifest, app: &ManifestApp) -> Option<String> {
        let resolve = |v: &str| -> Option<String> {
            if v.is_empty() {
                return None;
            }
            match indirect_ref(full_name, &id.name, v) {
                Some(src) => crate::win::indirect_string(&src),
                None => Some(v.to_string()),
            }
        };
        resolve(&app.display_name).or_else(|| resolve(&m.display_name))
    }

    /// Способ для установленной программы по AppID (новейший пакет).
    pub fn route_of(aumid: &str) -> Option<StoreItem> {
        let (family, app_id) = aumid.split_once('!')?;
        let name = family.split('_').next()?;
        let pkg = crate::win::store_packages(name)
            .into_iter()
            .find(|p| p.family().eq_ignore_ascii_case(family))?;
        let id = PackageId::parse(&pkg.full_name)?;
        let xml = std::fs::read_to_string(pkg.root.join("AppxManifest.xml")).ok()?;
        let m = parse_manifest(&xml)?;
        let app = m.apps.iter().find(|a| a.id.eq_ignore_ascii_case(app_id))?;
        let root_names: Vec<String> = std::fs::read_dir(&pkg.root)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect())
            .unwrap_or_default();
        let has = |rel: &str| pkg.root.join(rel).is_file();
        Some(StoreItem {
            name: display_name(&id, &pkg.full_name, &m, app).unwrap_or_else(|| app.id.clone()),
            aumid: format!("{}!{}", id.family(), app.id),
            route: classify(&m, app, &has, &root_names),
            exe: app.executable.replace('/', "\\").rsplit('\\').next().unwrap_or_default().to_string(),
            alias: app.alias.clone(),
        })
    }

    /// exe приложения в установленном пакете.
    pub fn main_exe(aumid: &str) -> Option<std::path::PathBuf> {
        let (family, app_id) = aumid.split_once('!')?;
        let name = family.split('_').next()?;
        let pkg = crate::win::store_packages(name)
            .into_iter()
            .find(|p| p.family().eq_ignore_ascii_case(family))?;
        let xml = std::fs::read_to_string(pkg.root.join("AppxManifest.xml")).ok()?;
        let m = parse_manifest(&xml)?;
        let app = m.apps.iter().find(|a| a.id.eq_ignore_ascii_case(app_id))?;
        let exe = pkg.root.join(app.executable.replace('/', "\\"));
        exe.is_file().then_some(exe)
    }
}

#[cfg(target_os = "windows")]
pub use os::{items, main_exe, route_of};

#[cfg(not(target_os = "windows"))]
pub fn route_of(_aumid: &str) -> Option<StoreItem> {
    None
}

#[cfg(not(target_os = "windows"))]
pub fn main_exe(_aumid: &str) -> Option<std::path::PathBuf> {
    None
}

/// ─── Строка в «Приложениях» ──────────────────────────────────────

/// Состояние строки программы из магазина для интерфейса.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct StoreRow {
    /// "exe" | "webview" | "env" | "none".
    pub route: &'static str,
    /// "ready" | "needs_apply" | "stale" | "conflict" | "unsupported" | "missing".
    pub state: &'static str,
    /// Для "conflict": "env" | "foreign".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict: Option<&'static str>,
    /// Звонки могут идти напрямую (свой модуль звонков в пакете).
    pub calls_direct: bool,
    /// Группа адресов (прокси выбирается назначением, как у сервисов).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<&'static str>,
    /// Прокси пула (номера), которые не пускают программу.
    pub blocked: Vec<usize>,
    /// Выбранный сейчас прокси не пускает программу.
    pub forbidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<&'static str>,
}

/// Строка своей программы из магазина: не встроенная, тип Msix, с AppID.
pub fn is_store_row(p: &crate::apps::AppProfile) -> bool {
    !p.builtin && p.kind == crate::apps::LaunchKind::Msix && p.app_id.is_some()
}

/// Прокси (номер в пуле), через который сейчас идёт программа: у группы -
/// назначение (нет - основной), иначе - выбранный в строке.
pub fn current_proxy(p: &crate::apps::AppProfile, s: &crate::settings::Settings) -> usize {
    match p.app_id.as_deref().and_then(group_for) {
        Some(g) => s.proxy_assignments.get(g).copied().unwrap_or(0),
        None => p.proxy.unwrap_or(0),
    }
}

/// Вход моста для настройки окна программы. Программа с группой адресов
/// (WhatsApp) - всегда общий вход 8889: смена прокси - только правила моста,
/// без нового окна прав. Строгий вход 8890 не годится: он ходит прокси
/// Claude, а тот может не пускать программу. Остальные - закреплённый вход
/// выбранного прокси (весь трафик через него), без закреплённых входов -
/// общий.
pub fn policy_port(p: &crate::apps::AppProfile, s: &crate::settings::Settings, pinned: bool) -> u16 {
    if p.app_id.as_deref().and_then(group_for).is_some() {
        return crate::shim::LISTEN_PORT;
    }
    let pool = crate::settings::effective_proxies(s).len();
    let i = p.proxy.unwrap_or(0);
    if pinned && i < pool {
        crate::tasks::PIN_PORT_BASE + i as u16
    } else {
        crate::shim::LISTEN_PORT
    }
}

/// Собрать строку из способа и состояния настройки (чистая часть).
pub fn row_from(
    route: Option<Route>,
    setting: Option<(crate::webview2_route::State, Option<crate::webview2_route::Conflict>)>,
    group: Option<&'static str>,
    blocked: Vec<usize>,
    current: usize,
) -> StoreRow {
    use crate::webview2_route::{Conflict, State};
    let forbidden = group.is_some() && blocked.contains(&current);
    let base = StoreRow {
        route: "none",
        state: "missing",
        conflict: None,
        calls_direct: false,
        group,
        blocked,
        forbidden,
        why: None,
    };
    let Some(route) = route else { return base };
    let (state, conflict) = match (route, setting) {
        (Route::Unsupported(_), _) => ("unsupported", None),
        (Route::WebView { .. }, Some((s, c))) => (
            match s {
                State::Ready => "ready",
                State::NeedsApply => "needs_apply",
                State::Stale => "stale",
                State::Conflict => "conflict",
            },
            c.map(|c| match c {
                Conflict::Env => "env",
                Conflict::Foreign => "foreign",
            }),
        ),
        (Route::WebView { .. }, None) => ("needs_apply", None),
        _ => ("ready", None),
    };
    StoreRow {
        route: route.name(),
        state,
        conflict,
        calls_direct: matches!(route, Route::WebView { calls_direct: true }),
        why: route.why(),
        ..base
    }
}

/// Строка для `apps::statuses`: способ по установленному пакету,
/// настройка Windows, прокси, что не пускают программу.
pub fn row(p: &crate::apps::AppProfile, s: &crate::settings::Settings) -> Option<StoreRow> {
    if !is_store_row(p) {
        return None;
    }
    let aumid = p.app_id.as_deref()?;
    let group = group_for(aumid);
    let item = route_of(aumid);
    let setting = match item.as_ref().map(|i| i.route) {
        Some(Route::WebView { .. }) => {
            let port = policy_port(p, s, crate::apps::pinned_listeners_available());
            Some(crate::webview2_route::status(aumid, port))
        }
        _ => None,
    };
    let blocked = group.map(|g| blocked_proxies(s, g)).unwrap_or_default();
    Some(row_from(item.map(|i| i.route), setting, group, blocked, current_proxy(p, s)))
}

// ─── Пускает ли прокси программу ─────────────────────────────────

/// Ответ прокси на CONNECT к адресу программы.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    /// Прокси не пускает к этому адресу (403, PROXY_TARGET_FORBIDDEN).
    Forbidden,
    /// Не ответил или ошибка - неизвестно.
    Failed,
}

/// Разобрать начало ответа на CONNECT.
pub fn connect_verdict(head: &[u8]) -> Verdict {
    let text = String::from_utf8_lossy(head);
    let mut parts = text.lines().next().unwrap_or_default().split_whitespace();
    let code: Option<u16> = parts.next().filter(|v| v.starts_with("HTTP/")).and_then(|_| parts.next()?.parse().ok());
    if code == Some(403) || text.contains("PROXY_TARGET_FORBIDDEN") {
        Verdict::Forbidden
    } else if code.is_some_and(|c| (200..300).contains(&c)) {
        Verdict::Ok
    } else {
        Verdict::Failed
    }
}

/// Какой прокси взять: выбранный не пускает - первый, что пускает. None -
/// менять нечего (выбранный пускает или не знаем, кто пустит).
pub fn pick_proxy(current: usize, verdicts: &[Verdict]) -> Option<usize> {
    if verdicts.get(current) != Some(&Verdict::Forbidden) {
        return None;
    }
    verdicts.iter().position(|v| *v == Verdict::Ok)
}

/// Адрес, по которому проверяем группу.
fn probe_host(group: &str) -> Option<&'static str> {
    (group == "whatsapp").then_some("web.whatsapp.com")
}

/// Ключ прокси в памяти проверок: хост:порт (без логина и пароля).
fn proxy_key(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.rsplit('@').next().unwrap_or(rest).trim_end_matches('/').to_ascii_lowercase()
}

type Verdicts = std::collections::HashMap<(String, &'static str), Verdict>;
static VERDICTS: std::sync::Mutex<Option<Verdicts>> = std::sync::Mutex::new(None);

/// Прокси пула, которые (по последней проверке) не пускают группу.
pub fn blocked_proxies(s: &crate::settings::Settings, group: &'static str) -> Vec<usize> {
    let known = VERDICTS.lock().ok().and_then(|v| v.clone()).unwrap_or_default();
    crate::settings::effective_proxies(s)
        .iter()
        .enumerate()
        .filter(|(_, url)| known.get(&(proxy_key(url), group)) == Some(&Verdict::Forbidden))
        .map(|(i, _)| i)
        .collect()
}

/// Проверить весь пул: CONNECT к адресу группы через закреплённые входы
/// моста (8892+N - каждый идёт своим прокси, ответ прокси мост отдаёт как
/// есть). Параллельно, до 6 с. Без закреплённых входов или моста - пусто.
pub fn probe_pool(s: &crate::settings::Settings, group: &'static str) -> Vec<Verdict> {
    let Some(host) = probe_host(group) else { return Vec::new() };
    if !crate::apps::pinned_listeners_available() || !crate::shim::port_alive() {
        return Vec::new();
    }
    let pool: Vec<String> = crate::settings::effective_proxies(s).into_iter().take(5).collect();
    let handles: Vec<_> = (0..pool.len())
        .map(|i| {
            let port = crate::tasks::PIN_PORT_BASE + i as u16;
            std::thread::spawn(move || probe_port(port, host))
        })
        .collect();
    let verdicts: Vec<Verdict> = handles.into_iter().map(|h| h.join().unwrap_or(Verdict::Failed)).collect();
    if let Ok(mut v) = VERDICTS.lock() {
        let map = v.get_or_insert_with(Default::default);
        for (url, verdict) in pool.iter().zip(&verdicts) {
            match verdict {
                Verdict::Failed => {
                    map.remove(&(proxy_key(url), group));
                }
                other => {
                    map.insert((proxy_key(url), group), *other);
                }
            }
        }
    }
    verdicts
}

fn probe_port(port: u16, host: &str) -> Verdict {
    use std::io::{Read, Write};
    use std::time::Duration;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(800)) else {
        return Verdict::Failed;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(6)));
    let req = format!("CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\n\r\n");
    if s.write_all(req.as_bytes()).is_err() {
        return Verdict::Failed;
    }
    let mut buf = [0u8; 1024];
    match s.read(&mut buf) {
        Ok(n) if n > 0 => connect_verdict(&buf[..n]),
        _ => Verdict::Failed,
    }
}

/// Группа программы на прокси, который её пускает: проверить пул и, если
/// выбранный не пускает, а другой пускает, - назначить другой. Правила
/// моста - вслед (`refresh_rules`). Возвращает новый номер, если поменяли.
pub fn ensure_group_proxy(group: &'static str) -> Option<usize> {
    let s = crate::settings::load();
    let verdicts = probe_pool(&s, group);
    let current = s.proxy_assignments.get(group).copied().unwrap_or(0);
    let pick = pick_proxy(current, &verdicts)?;
    let saved = crate::settings::with_settings(|s| {
        s.proxy_assignments.insert(group.to_string(), pick);
        Ok(())
    });
    match saved {
        Ok(_) => {
            tracing::info!("{group}: прокси №{current} не пускает, назначен №{pick}");
            Some(pick)
        }
        Err(e) => {
            tracing::warn!("{group}: не сохранить прокси: {e}");
            None
        }
    }
}

/// Правила моста по настройкам (домены программ из магазина, назначения).
/// Изменились - перезапуск моста, только если он работает: перезапуск снял
/// бы паузу. На паузе правила возьмёт следующий запуск.
pub fn refresh_rules() {
    match crate::tasks::write_rules_file_if_changed() {
        Ok((_, true)) if crate::shim::port_alive() => {
            if let Err(e) = crate::shim::restart() {
                tracing::warn!("правила программ из магазина: мост не перезапустился: {e}");
            }
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("правила программ из магазина: {e}"),
    }
}

/// Проверка при запуске: наша настройка окна осталась у программы, которой
/// нет в списке, или мост не установлен - такая программа без связи. Снять
/// без окна прав нельзя: пишем в журнал, «Вернуть как было» снимет.
pub fn startup_check() {
    let ours = crate::webview2_route::our_names();
    if ours.is_empty() {
        return;
    }
    let s = crate::settings::load();
    let listed = |name: &str| {
        s.app_profiles
            .iter()
            .any(|p| is_store_row(p) && !p.hidden && p.app_id.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(name)))
    };
    let bridge = crate::shim::bridge_exe_path().is_some_and(|p| p.exists());
    for name in ours {
        if !bridge {
            tracing::warn!("настройка прокси программы {name} указывает на мост, а моста нет");
        } else if !listed(&name) {
            tracing::warn!("настройка прокси программы {name} осталась, а в «Приложениях» её нет");
        }
    }
}

// Прогреть список программ из магазина в фоне: первый поиск - без ожидания.
pub fn warm_up() {
    #[cfg(target_os = "windows")]
    std::thread::spawn(|| {
        let _ = items();
    });
}

/// macOS: программы, которые пока нельзя пустить через прокси (окно на
/// системном движке, флаги и переменные прокси ему не передаются).
pub fn mac_unsupported(path: &str) -> bool {
    let leaf = path.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    leaf.eq_ignore_ascii_case("WhatsApp.app")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Сокращённый манифест WhatsApp из магазина (2.2648.101.0).
    const WHATSAPP: &str = r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<Package IgnorableNamespaces="uap rescap" xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="x" xmlns:uap5="y" xmlns:win32dependencies="z">
  <Identity Name="5319275A.WhatsAppDesktop" Publisher="CN=24803D75" Version="2.2648.101.0" ProcessorArchitecture="x64" />
  <Properties>
    <DisplayName>WhatsApp</DisplayName>
    <PublisherDisplayName>WhatsApp Inc.</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Dependencies>
    <win32dependencies:ExternalDependency Name="Microsoft.WebView2" Publisher="CN=Microsoft Windows" MinVersion="1.1.1.1" Optional="true" />
    <PackageDependency Name="Microsoft.WindowsAppRuntime.2" MinVersion="2.3.1.0" />
  </Dependencies>
  <Applications>
    <Application Id="App" Executable="WhatsApp.Root.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="WhatsApp" Description="WhatsApp" Square44x44Logo="Assets\AppList.png" />
      <Extensions>
        <com:Extension Category="windows.comServer">
          <com:ComServer><com:ExeServer Executable="WhatsApp.Root.exe" Arguments="-RegisterForBGTaskServer" LaunchAndActivationPermission="O:PSG:BUD:(A;;11;;;IU)"><com:Class Id="082f" /></com:ExeServer></com:ComServer>
        </com:Extension>
        <uap5:Extension Category="windows.startupTask" Executable="WhatsApp.Root.exe" EntryPoint="Windows.FullTrustApplication">
          <uap5:StartupTask TaskId="2def" Enabled="true" DisplayName="WhatsApp" />
        </uap5:Extension>
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="whatsapp"><uap:DisplayName>WhatsApp протокол</uap:DisplayName></uap:Protocol></uap:Extension>
      </Extensions>
    </Application>
  </Applications>
</Package>"#;

    /// Калькулятор: приложение в песочнице, имя из ресурсов.
    const CALCULATOR: &str = r#"<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="Microsoft.WindowsCalculator" Publisher="CN=Microsoft Corporation" Version="11.2502.2.0" />
  <Properties><DisplayName>ms-resource:AppStoreName</DisplayName></Properties>
  <Applications>
    <Application Id="App" Executable="CalculatorApp.exe" EntryPoint="CalculatorApp.App">
      <uap:VisualElements DisplayName="ms-resource:AppName" Square44x44Logo="Assets\CalculatorAppList.png" />
    </Application>
  </Applications>
</Package>"#;

    /// Electron из магазина с псевдонимом и скрытым помощником.
    const ELECTRON: &str = r#"<Package xmlns="f" xmlns:uap10="u10">
  <Identity Name="Notion.Notion" Publisher="CN=N" Version="4.1.0.0" />
  <Properties><DisplayName>Notion</DisplayName><Framework>false</Framework></Properties>
  <Applications>
    <Application Id="Notion" Executable="app\Notion.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Notion &amp; Co" Square44x44Logo="a.png" />
      <Extensions>
        <uap3:Extension Category="windows.appExecutionAlias">
          <uap3:AppExecutionAlias><desktop:ExecutionAlias Alias="notion.exe" /></uap3:AppExecutionAlias>
        </uap3:Extension>
      </Extensions>
    </Application>
    <Application Id="Helper" Executable="app\helper.exe" uap10:TrustLevel="mediumIL" uap10:RuntimeBehavior="win32App">
      <uap:VisualElements DisplayName="Helper" AppListEntry="none" />
    </Application>
  </Applications>
</Package>"#;

    #[test]
    fn full_names_split_into_parts() {
        let id = PackageId::parse("5319275A.WhatsAppDesktop_2.2648.101.0_x64__cv1g1gvanyjgm").unwrap();
        assert_eq!(id.name, "5319275A.WhatsAppDesktop");
        assert_eq!(id.version, [2, 2648, 101, 0]);
        assert_eq!(id.resource, "");
        assert_eq!(id.family(), "5319275A.WhatsAppDesktop_cv1g1gvanyjgm");
        let split = PackageId::parse("Microsoft.WindowsCalculator_11.2502.2.0_neutral_split.scale-125_8wekyb3d8bbwe").unwrap();
        assert_eq!(split.resource, "split.scale-125");
        assert_eq!(PackageId::parse("Microsoft.X_1.0.0.0_neutral_~_8wekyb3d8bbwe").unwrap().resource, "~");
        assert_eq!(PackageId::parse("broken"), None);
        assert_eq!(PackageId::parse("a_b_c_d"), None);
    }

    #[test]
    fn whatsapp_manifest() {
        let m = parse_manifest(WHATSAPP).unwrap();
        assert!(!m.framework && !m.resource && m.webview2_dep);
        assert_eq!(m.display_name, "WhatsApp", "имя из Properties, не из протокола");
        assert_eq!(m.apps.len(), 1);
        let app = &m.apps[0];
        assert_eq!(app.id, "App");
        assert_eq!(app.executable, "WhatsApp.Root.exe");
        assert_eq!(app.display_name, "WhatsApp");
        assert!(full_trust(app) && !app.hidden && app.alias.is_none());
        // Модуль звонков в корне - звонки могут идти напрямую.
        let root = vec!["WhatsApp.Root.exe".to_string(), "WhatsAppNative.Voip.dll".into(), "WebView2Loader.dll".into()];
        let has = |f: &str| root.iter().any(|n| n.eq_ignore_ascii_case(f));
        assert_eq!(classify(&m, app, &has, &root), Route::WebView { calls_direct: true });
        assert_eq!(Route::WebView { calls_direct: true }.store(), "ask");
        // Без зависимости в манифесте - по библиотеке движка.
        let mut bare = m.clone();
        bare.webview2_dep = false;
        let root2 = vec!["WebView2Loader.dll".to_string()];
        let has2 = |f: &str| f == "WebView2Loader.dll";
        assert_eq!(classify(&bare, app, &has2, &root2), Route::WebView { calls_direct: false });
        assert_eq!(classify(&bare, app, &|_| false, &[]), Route::Unsupported(Why::NoMethod));
    }

    #[test]
    fn container_apps_are_not_supported() {
        let m = parse_manifest(CALCULATOR).unwrap();
        let app = &m.apps[0];
        assert!(!full_trust(app));
        assert_eq!(classify(&m, app, &|_| true, &[]), Route::Unsupported(Why::Container));
        assert_eq!(Route::Unsupported(Why::Container).store(), "no");
        assert_eq!(Route::Unsupported(Why::Container).why(), Some("container"));
        let mut explicit = app.clone();
        explicit.entry_point = "Windows.FullTrustApplication".into();
        explicit.trust_level = "appContainer".into();
        assert!(!full_trust(&explicit), "TrustLevel=appContainer главнее");
        assert_eq!(
            indirect_ref("Microsoft.WindowsCalculator_11.2502.2.0_x64__8wekyb3d8bbwe", "Microsoft.WindowsCalculator", &app.display_name)
                .unwrap(),
            "@{Microsoft.WindowsCalculator_11.2502.2.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.WindowsCalculator/Resources/AppName}"
        );
    }

    #[test]
    fn indirect_refs_follow_the_three_forms() {
        let r = |v: &str| indirect_ref("P_1.0.0.0_x64__abc", "P", v);
        assert_eq!(r("ms-resource:Name").unwrap(), "@{P_1.0.0.0_x64__abc?ms-resource://P/Resources/Name}");
        assert_eq!(r("ms-resource:/Strings/Name").unwrap(), "@{P_1.0.0.0_x64__abc?ms-resource://P/Strings/Name}");
        assert_eq!(r("ms-resource://Other/R/Name").unwrap(), "@{P_1.0.0.0_x64__abc?ms-resource://Other/R/Name}");
        assert_eq!(r("WhatsApp"), None, "обычное имя - как есть");
    }

    #[test]
    fn electron_and_alias_routes() {
        let m = parse_manifest(ELECTRON).unwrap();
        assert_eq!(m.apps.len(), 2);
        let main = &m.apps[0];
        assert_eq!(main.display_name, "Notion & Co");
        assert_eq!(main.alias.as_deref(), Some("notion.exe"));
        let helper = &m.apps[1];
        assert!(helper.hidden && full_trust(helper), "mediumIL - полное доверие");
        assert!(app_listable(main) && !app_listable(helper));
        // Файлы Chromium рядом с exe (в app\), не в корне.
        let has = |f: &str| f == "app\\resources\\app.asar";
        assert_eq!(classify(&m, main, &has, &[]), Route::ExeFlag);
        assert_eq!(classify(&m, main, &|f| f == "resources.pak", &[]), Route::Env, "pak в корне - не рядом с exe");
        assert_eq!(Route::Env.store(), "ok");
        let mut no_alias = main.clone();
        no_alias.alias = None;
        assert_eq!(classify(&m, &no_alias, &|_| false, &[]), Route::Unsupported(Why::NoMethod));
    }

    #[test]
    fn alias_of_another_executable_is_not_the_apps() {
        let xml = r#"<Package><Applications>
  <Application Id="App" Executable="app\Main.exe" EntryPoint="Windows.FullTrustApplication">
    <Extensions>
      <uap3:Extension Category="windows.appExecutionAlias" Executable="app\tool.exe">
        <uap3:AppExecutionAlias><desktop:ExecutionAlias Alias="tool.exe" /></uap3:AppExecutionAlias>
      </uap3:Extension>
    </Extensions>
  </Application>
</Applications></Package>"#;
        assert_eq!(parse_manifest(xml).unwrap().apps[0].alias, None);
        assert_eq!(parse_manifest("<NotAPackage/>"), None);
    }

    #[test]
    fn filters_run_before_newest_version() {
        let pkg = |full: &str| PackageId::parse(full).unwrap();
        let normal = parse_manifest(WHATSAPP).unwrap();
        let mut framework = normal.clone();
        framework.framework = true;
        let mut resource = normal.clone();
        resource.resource = true;
        assert!(package_listable(&pkg("5319275A.WhatsAppDesktop_2.2648.101.0_x64__cv1g1gvanyjgm"), &normal));
        assert!(!package_listable(&pkg("5319275A.WhatsAppDesktop_2.2648.101.0_neutral_split.language-ru_cv1g1gvanyjgm"), &normal));
        assert!(!package_listable(&pkg("Microsoft.VCLibs_14.0.0.0_x64__8wekyb3d8bbwe"), &framework));
        assert!(!package_listable(&pkg("A.B_1.0.0.0_x64__8wekyb3d8bbwe"), &resource));
        assert!(!package_listable(&pkg("Microsoft.Windows.Search_1.0.0.0_neutral__cw5n1h2txyewy"), &normal));
        assert!(!package_listable(&pkg("OpenAI.Codex_26.1.0.0_x64__2p2nqsd0c76g0"), &normal), "встроенная строка");
        assert!(!package_listable(&pkg("AnthropicPBC.Claude_1.0.0.0_x64__fnn82j28hfe8t"), &normal));
        assert!(!package_listable(&pkg("TelegramMessengerLLP.TelegramDesktop_6.0.0.0_x64__t4vj0pshhgkwm"), &normal));

        // Годные пакеты разных версий: остаётся новейший на семейство.
        let list = vec![
            (pkg("A.B_1.2.0.0_x64__abcdefghijklm"), "old"),
            (pkg("A.B_1.10.0.0_x64__abcdefghijklm"), "new"),
            (pkg("C.D_3.0.0.0_x64__abcdefghijklm"), "other"),
        ];
        let got: Vec<&str> = newest_per_family(list).into_iter().map(|(_, v)| v).collect();
        assert_eq!(got, ["new", "other"], "1.10 новее 1.2 - по числам, не по строке");
    }

    #[test]
    fn builtin_packages_and_groups() {
        assert_eq!(builtin_for("OpenAI.Codex_2p2nqsd0c76g0!App"), Some("codex"));
        assert_eq!(builtin_for("AnthropicPBC.Claude_fnn82j28hfe8t!Claude"), Some("claude-desktop"));
        assert_eq!(builtin_for("TelegramMessengerLLP.TelegramDesktop"), Some("telegram"));
        assert_eq!(builtin_for("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"), None);
        assert_eq!(group_for("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"), Some("whatsapp"));
        assert_eq!(group_for("Notion.Notion_abc!Notion"), None);
        assert!(group_domains("whatsapp").contains(&"whatsapp.net"));
        assert!(group_domains("nope").is_empty());
    }

    #[test]
    fn russian_names_find_whatsapp() {
        assert_eq!(alias_needles("вацап"), ["whatsapp"]);
        assert_eq!(alias_needles("Ватс"), ["whatsapp"]);
        assert_eq!(alias_needles("вотсапп"), ["whatsapp"]);
        assert!(alias_needles("ва").is_empty(), "две буквы - рано");
        assert!(alias_needles("телег").is_empty());
    }

    #[test]
    fn aumids_are_checked() {
        assert!(valid_aumid("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"));
        assert!(valid_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
        assert!(!valid_aumid("C:\\x.exe"));
        assert!(!valid_aumid("A_short!App"));
        assert!(!valid_aumid("A.B_cv1g1gvanyjgm!App\" & calc"));
        assert!(!valid_aumid("A.B_cv1g1gvanyjgm"));
    }

    #[test]
    fn proxy_answers_to_connect() {
        assert_eq!(connect_verdict(b"HTTP/1.1 200 Connection established\r\n\r\n"), Verdict::Ok);
        assert_eq!(connect_verdict(b"HTTP/1.1 403 Forbidden\r\nProxy-Agent: x\r\n\r\n"), Verdict::Forbidden);
        assert_eq!(
            connect_verdict(b"HTTP/1.1 502 Bad Gateway\r\n\r\n{\"error\":\"PROXY_TARGET_FORBIDDEN\"}"),
            Verdict::Forbidden,
            "отказ по адресу и с другим кодом"
        );
        assert_eq!(connect_verdict(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n"), Verdict::Failed);
        assert_eq!(connect_verdict(b""), Verdict::Failed);
        assert_eq!(connect_verdict(b"garbage"), Verdict::Failed);
    }

    #[test]
    fn forbidden_proxy_is_replaced_by_one_that_lets_through() {
        use Verdict::*;
        // Прокси №2 (как у владельца) не пускает WhatsApp.
        assert_eq!(pick_proxy(2, &[Ok, Ok, Forbidden]), Some(0));
        assert_eq!(pick_proxy(0, &[Forbidden, Failed, Ok]), Some(2));
        assert_eq!(pick_proxy(0, &[Ok, Forbidden]), None, "выбранный пускает - не трогаем");
        assert_eq!(pick_proxy(0, &[Forbidden, Forbidden]), None, "некуда - остаётся, строка скажет");
        assert_eq!(pick_proxy(0, &[]), None, "мост не проверил - не знаем");
        assert_eq!(proxy_key("http://user:p%40ss@Host.example:8080"), "host.example:8080");
        assert_eq!(proxy_key("socks5://1.2.3.4:1080/"), "1.2.3.4:1080");
    }

    fn store_profile(aumid: &str, proxy: Option<usize>) -> crate::apps::AppProfile {
        crate::apps::AppProfile {
            id: "custom-3".into(),
            name: "x".into(),
            kind: crate::apps::LaunchKind::Msix,
            exe_path: None,
            app_id: Some(aumid.into()),
            process_names: vec![],
            enabled: true,
            builtin: false,
            hidden: false,
            proxy,
            full_proxy: None,
        }
    }

    #[test]
    fn whatsapp_never_uses_the_strict_claude_entry() {
        let mut s = crate::settings::Settings::default();
        s.proxies = vec!["http://a:1".into(), "http://b:2".into(), "http://c:3".into()];
        let wa = store_profile("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", Some(2));
        // Группа адресов: общий вход, прокси - назначением, без нового окна прав.
        assert_eq!(policy_port(&wa, &s, true), crate::shim::LISTEN_PORT);
        assert_ne!(policy_port(&wa, &s, true), 8890);
        s.proxy_assignments.insert("whatsapp".into(), 1);
        assert_eq!(current_proxy(&wa, &s), 1);
        // Другая программа с окном движка: закреплённый вход выбранного прокси.
        let other = store_profile("Some.App_abcdefghijklm!App", Some(2));
        assert_eq!(policy_port(&other, &s, true), crate::tasks::PIN_PORT_BASE + 2);
        assert_eq!(policy_port(&other, &s, false), crate::shim::LISTEN_PORT, "старый мост без закреплённых входов");
        assert_eq!(policy_port(&store_profile("Some.App_abcdefghijklm!App", Some(7)), &s, true), crate::shim::LISTEN_PORT);
        assert_eq!(current_proxy(&other, &s), 2);
    }

    #[test]
    fn row_states_for_the_window() {
        use crate::webview2_route::{Conflict, State};
        let wv = Some(Route::WebView { calls_direct: true });
        let r = row_from(wv, Some((State::NeedsApply, None)), Some("whatsapp"), vec![], 0);
        assert_eq!((r.route, r.state, r.calls_direct, r.forbidden), ("webview", "needs_apply", true, false));
        let r = row_from(wv, Some((State::Ready, None)), Some("whatsapp"), vec![2], 2);
        assert_eq!((r.state, r.forbidden, r.blocked.clone()), ("ready", true, vec![2]));
        let r = row_from(wv, Some((State::Ready, None)), Some("whatsapp"), vec![2], 0);
        assert!(!r.forbidden, "не пускает другой, не выбранный");
        let r = row_from(wv, Some((State::Conflict, Some(Conflict::Foreign))), None, vec![], 0);
        assert_eq!((r.state, r.conflict), ("conflict", Some("foreign")));
        let r = row_from(Some(Route::Unsupported(Why::Container)), None, None, vec![], 0);
        assert_eq!((r.route, r.state, r.why), ("none", "unsupported", Some("container")));
        let r = row_from(Some(Route::ExeFlag), None, None, vec![], 0);
        assert_eq!((r.route, r.state), ("exe", "ready"));
        let r = row_from(None, None, Some("whatsapp"), vec![], 0);
        assert_eq!(r.state, "missing", "пакет удалили");
        let json = serde_json::to_value(row_from(wv, Some((State::Stale, None)), Some("whatsapp"), vec![], 0)).unwrap();
        assert_eq!(json["state"], "stale");
        assert_eq!(json["group"], "whatsapp");
        assert!(json.get("conflict").is_none() && json.get("why").is_none());
    }

    #[test]
    fn whatsapp_domains_go_to_the_bridge_while_listed() {
        let mut s = crate::settings::Settings::default();
        s.proxies = vec!["http://a:1".into(), "http://b:2".into()];
        assert!(crate::site_rule::store_domains(&s).is_empty());
        s.app_profiles.push(store_profile("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", None));
        assert_eq!(crate::site_rule::store_domains(&s), ["wa.me", "whatsapp.biz", "whatsapp.com", "whatsapp.net"]);
        // Назначение группы - как у сервисов: домены на свой прокси.
        s.proxy_assignments.insert("whatsapp".into(), 1);
        let pins = crate::site_rule::assignment_domains(&s);
        assert_eq!(pins.get("whatsapp.net"), Some(&1));
        assert_eq!(pins.get("wa.me"), Some(&1));
        // Убрали строку - домены уходят.
        s.app_profiles[0].hidden = true;
        assert!(crate::site_rule::store_domains(&s).is_empty());
    }

    /// Живой список на этой машине (только чтение):
    /// cargo test --lib live_store_items -- --ignored --nocapture
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "читает установленные пакеты"]
    fn live_store_items() {
        let t = std::time::Instant::now();
        let all = items();
        println!("пакетов-программ: {} за {:?}", all.len(), t.elapsed());
        let t = std::time::Instant::now();
        let _ = items();
        println!("повторно: {:?}", t.elapsed());
        for i in all.iter() {
            println!("{:?} {} {} {}", i.route, i.name, i.aumid, i.exe);
        }
        for q in ["Whats", "вацап", "ватс", "калькул", "Calc"] {
            let found = crate::apps::search_installed(q);
            println!("{q} → {:?}", found.iter().map(|f| (&f.name, &f.path, &f.store, &f.why)).collect::<Vec<_>>());
        }
        println!("route_of WhatsApp: {:?}", route_of("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"));
        println!("main_exe WhatsApp: {:?}", main_exe("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"));
        println!("наши настройки: {:?}", crate::webview2_route::our_names());
        println!("состояние: {:?}", crate::webview2_route::status("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", 8889));
    }

    #[test]
    fn mac_whatsapp_is_honest() {
        assert!(mac_unsupported("/Applications/WhatsApp.app"));
        assert!(!mac_unsupported("/Applications/Telegram.app"));
    }
}
