//! Программы из магазина приложений Windows: находятся в «Добавить», а
//! способ пустить их через прокси выбирается по манифесту пакета.
//!
//! - Electron/Chromium - exe пакета с `--proxy-server`, как Codex;
//! - окно на движке Edge (WhatsApp) - настройка Windows для этой программы
//!   (webview2_route.rs), один запрос прав администратора;
//! - .NET с псевдонимом запуска - переменные прокси;
//! - песочница Windows (AppContainer) и всё остальное - пока никак: строка
//!   видна, но тихая.
//!
//! Разбор манифеста и выбор способа - чистые функции (тесты на любой ОС).
//! Перебор пакетов - только Windows (репозиторий пакетов в реестре).
//! Clod Helper ничего не добавляет сам: только находит.

// Перебор пакетов и запись настройки - только Windows: на macOS часть
// функций нужна лишь тестам.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::path::PathBuf;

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
/// Telegram), второй строкой из магазина они не показываются. Третье -
/// приложение пакета, которое и есть встроенная строка: остальные
/// приложения такого пакета (Skydive в пакете ChatGPT) ищутся как обычные.
/// None - весь пакет.
const BUILTIN_PACKAGES: [(&str, &str, Option<&str>); 4] = [
    ("AnthropicPBC.Claude", "claude-desktop", None),
    // Старые сборки Claude Desktop из магазина (claude_desktop::detect_fresh).
    ("Claude", "claude-desktop", None),
    ("OpenAI.Codex", "codex", Some("App")),
    ("TelegramMessengerLLP.TelegramDesktop", "telegram", None),
];

/// Встроенная строка для пакета (по имени пакета или AppID «Семейство!Id»).
/// По AppID другого приложения того же пакета - None.
pub fn builtin_for(name_or_aumid: &str) -> Option<&'static str> {
    let name = name_or_aumid.split(['_', '!']).next()?;
    let app = name_or_aumid.split_once('!').map(|(_, a)| a);
    BUILTIN_PACKAGES
        .iter()
        .find(|(n, _, main)| {
            n.eq_ignore_ascii_case(name)
                && match (main, app) {
                    (Some(main), Some(app)) => main.eq_ignore_ascii_case(app),
                    _ => true,
                }
        })
        .map(|(_, id, _)| *id)
}

/// Весь пакет - встроенная строка: в поиске из него нечего показывать.
fn builtin_whole(package_name: &str) -> bool {
    BUILTIN_PACKAGES
        .iter()
        .any(|(n, _, main)| main.is_none() && n.eq_ignore_ascii_case(package_name))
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
    /// Открывается сам при входе в Windows (windows.startupTask).
    pub startup_task: bool,
    /// Открывается кликом по своему уведомлению (активатор уведомлений).
    pub toast_activation: bool,
    /// Аргументы запуска из манифеста (uap10:Parameters): Skydive - это
    /// ChatGPT.exe с `--open-skydive`.
    pub parameters: String,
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

/// Есть расширение этой категории (windows.startupTask и т.п.).
fn has_extension(body: &str, category: &str) -> bool {
    start_tags(body, "Extension")
        .iter()
        .any(|(_, t)| attr(t, "Category").is_some_and(|c| c.eq_ignore_ascii_case(category)))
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
        let parameters = attr(tag, "Parameters").unwrap_or_default();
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
            startup_task: has_extension(body, "windows.startupTask"),
            toast_activation: !start_tags(body, "ToastNotificationActivation").is_empty()
                || has_extension(body, "windows.toastNotificationActivation"),
            executable,
            parameters,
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

/// Строки ресурса для SHLoadIndirectString по порядку попыток:
/// «ms-resource:Ключ» манифеста - «@{ПолноеИмя?ms-resource://Имя/Resources/Ключ}».
/// Ключ уже с путём («Resources/AppDisplayName», «LensSDK/Resources/X») так
/// не находится - тогда ещё «//Имя/Ключ» и «///Ключ» (так ищет «Пуск»).
/// Пусто - не ресурс.
pub fn indirect_refs(full_name: &str, package_name: &str, value: &str) -> Vec<String> {
    let Some(key) = value.strip_prefix("ms-resource:") else {
        return Vec::new();
    };
    let wrap = |uri: String| format!("@{{{full_name}?{uri}}}");
    if key.starts_with("//") {
        return vec![wrap(format!("ms-resource:{key}"))];
    }
    if key.starts_with('/') {
        return vec![wrap(format!("ms-resource://{package_name}{key}"))];
    }
    let mut out = vec![wrap(format!("ms-resource://{package_name}/Resources/{key}"))];
    if key.contains('/') {
        out.push(wrap(format!("ms-resource://{package_name}/{key}")));
        out.push(wrap(format!("ms-resource:///{key}")));
    }
    out
}

/// Имя, если ресурс имени не прочитался: хвост имени пакета
/// («Microsoft.WindowsNotepad» - «WindowsNotepad»). Лучше так, чем потерять
/// программу из поиска.
pub fn fallback_name(package_name: &str) -> String {
    package_name.rsplit('.').next().unwrap_or(package_name).to_string()
}

/// exe без папки и без «.exe».
fn exe_stem(executable: &str) -> String {
    let leaf = executable.replace('/', "\\").rsplit('\\').next().unwrap_or_default().to_string();
    match leaf.len().checked_sub(4) {
        Some(n) if leaf.is_char_boundary(n) && leaf[n..].eq_ignore_ascii_case(".exe") => leaf[..n].to_string(),
        _ => leaf,
    }
}

/// Запасные ключи поиска: имя exe и хвост имени пакета. На русской Windows
/// «Блокнот» так находится и по «notepad», «Связь с телефоном» - по «phone».
pub fn search_keys(package_name: &str, executable: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let stem = exe_stem(executable);
    if !stem.is_empty() {
        keys.push(stem);
    }
    let tail = fallback_name(package_name);
    if !tail.is_empty() && !keys.iter().any(|k| k.eq_ignore_ascii_case(&tail)) {
        keys.push(tail);
    }
    keys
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
    /// .NET с псевдонимом запуска: переменные прокси.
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
/// Среда .NET рядом с exe (своя или общая через runtimeconfig.json).
const DOTNET_FILES: [&str; 2] = ["hostfxr.dll", "coreclr.dll"];

/// Что видно о программе на диске.
pub struct Disk<'a> {
    /// Есть ли файл по пути внутри пакета.
    pub has: &'a dyn Fn(&str) -> bool,
    /// Имена файлов в корне пакета (для модуля звонков).
    pub root_names: &'a [String],
    /// У программы есть данные движка Edge (папка EBWebView) - спрашивается,
    /// только когда в пакете одна библиотека движка без зависимости.
    pub engine_data: &'a dyn Fn() -> bool,
}

/// Выбрать способ.
pub fn classify(m: &Manifest, app: &ManifestApp, disk: &Disk) -> Route {
    if !full_trust(app) {
        return Route::Unsupported(Why::Container);
    }
    if app.executable.is_empty() {
        return Route::Unsupported(Why::NoMethod);
    }
    let has = disk.has;
    let exe = app.executable.replace('/', "\\");
    let dir = exe.rsplit_once('\\').map_or("", |(d, _)| d);
    let at = |f: &str| if dir.is_empty() { f.to_string() } else { format!("{dir}\\{f}") };
    if CHROMIUM_FILES.iter().any(|f| has(&at(f))) {
        return Route::ExeFlag;
    }
    // Окно на движке Edge: зависимость в манифесте. Одна библиотека движка
    // ещё ничего не значит - она приходит с WinAppSDK и .NET WinUI (Xbox,
    // палитра команд); тогда нужны и данные движка у самой программы.
    let engine_dll = WEBVIEW2_FILES.iter().any(|f| has(f) || (!dir.is_empty() && has(&at(f))));
    if m.webview2_dep || (engine_dll && (disk.engine_data)()) {
        let calls_direct = disk.root_names.iter().any(|n| {
            let n = n.to_ascii_lowercase();
            n.contains("voip") && n.ends_with(".dll")
        });
        return Route::WebView { calls_direct };
    }
    // Переменные прокси читает .NET (HttpClient), а не любая программа
    // (Paint, Блокнот их не читают). И только если открывает её Clod Helper:
    // автозапуск и клик по уведомлению открыли бы её мимо прокси.
    let dotnet = DOTNET_FILES.iter().any(|f| has(&at(f)))
        || has(&at(&format!("{}.runtimeconfig.json", exe_stem(&exe))));
    if app.alias.is_some() && dotnet && !app.startup_task && !app.toast_activation {
        return Route::Env;
    }
    Route::Unsupported(Why::NoMethod)
}

/// Пакет годится для поиска: обычный (не ресурсы, не библиотека, не часть
/// Windows) и не целиком встроенная строка.
pub fn package_listable(id: &PackageId, m: &Manifest) -> bool {
    id.resource.is_empty()
        && !m.framework
        && !m.resource
        && !id.publisher.eq_ignore_ascii_case(SYSTEM_PUBLISHER)
        && !builtin_whole(&id.name)
}

/// Приложение пакета видно человеку в «Пуске», у него есть exe и это не
/// встроенная строка (ChatGPT в пакете Codex).
pub fn app_listable(id: &PackageId, app: &ManifestApp) -> bool {
    !app.hidden && !app.executable.is_empty() && builtin_for(&format!("{}!{}", id.family(), app.id)).is_none()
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
    /// Папка пакета этой версии.
    pub root: PathBuf,
    /// exe внутри пакета.
    pub executable: String,
    /// Запасные ключи поиска (search_keys).
    pub keys: Vec<String>,
    /// Аргументы запуска из манифеста (`--open-skydive`).
    pub args: Vec<String>,
}

impl StoreItem {
    pub fn new(name: &str, aumid: &str, route: Route, executable: &str) -> Self {
        let package = aumid.split(['_', '!']).next().unwrap_or_default();
        Self {
            name: name.to_string(),
            aumid: aumid.to_string(),
            route,
            exe: executable.replace('/', "\\").rsplit('\\').next().unwrap_or_default().to_string(),
            alias: None,
            root: PathBuf::new(),
            executable: executable.to_string(),
            keys: search_keys(package, executable),
            args: Vec::new(),
        }
    }
}

// ─── Windows: пакеты пользователя ────────────────────────────────

#[cfg(target_os = "windows")]
mod os {
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// Разобранные пакеты по FullName (манифест версии не меняется). Только
    /// удачные разборы: сбой (манифест в момент обновления, ресурс имени не
    /// прочитался) повторяется при следующем обновлении списка.
    static PACKAGES: Mutex<Option<HashMap<String, Arc<Vec<StoreItem>>>>> = Mutex::new(None);
    static ITEMS: Mutex<Option<(Instant, Arc<Vec<StoreItem>>)>> = Mutex::new(None);
    /// Список пересчитывает один поток: прогрев и первый поиск не делают
    /// одну работу дважды.
    static REFRESH: Mutex<()> = Mutex::new(());
    const TTL: Duration = Duration::from_secs(30);

    fn fresh() -> Option<Arc<Vec<StoreItem>>> {
        ITEMS
            .lock()
            .ok()
            .and_then(|c| c.as_ref().filter(|(t, _)| t.elapsed() < TTL).map(|(_, v)| v.clone()))
    }

    /// Уже собранный список, без пересчёта (иконки).
    pub fn cached_items() -> Option<Arc<Vec<StoreItem>>> {
        ITEMS.lock().ok().and_then(|c| c.as_ref().map(|(_, v)| v.clone()))
    }

    /// Все программы из магазина для поиска (кэш 30 с, манифесты - по
    /// FullName).
    pub fn items() -> Arc<Vec<StoreItem>> {
        if let Some(v) = fresh() {
            return v;
        }
        let _one = REFRESH.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = fresh() {
            return v;
        }
        let started = Instant::now();
        let all = crate::win::all_store_packages();
        let mut parsed: Vec<(PackageId, Arc<Vec<StoreItem>>)> = Vec::new();
        for p in all {
            let Some(id) = PackageId::parse(&p.full_name) else { continue };
            if !id.resource.is_empty()
                || id.publisher.eq_ignore_ascii_case(SYSTEM_PUBLISHER)
                || builtin_whole(&id.name)
            {
                continue;
            }
            let cached = PACKAGES.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&p.full_name).cloned()));
            let entry = match cached {
                Some(e) => e,
                None => match package_items(&id, &p.full_name, &p.root) {
                    Parsed::Done(items) => {
                        let e = Arc::new(items);
                        if let Ok(mut c) = PACKAGES.lock() {
                            c.get_or_insert_with(HashMap::new).insert(p.full_name.clone(), e.clone());
                        }
                        e
                    }
                    Parsed::Retry(items) => Arc::new(items),
                    Parsed::Skip => continue,
                },
            };
            // Пакет без программ для «Пуска» не заслоняет другие версии.
            if !entry.is_empty() {
                parsed.push((id, entry));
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

    enum Parsed {
        /// Разобран (пусто - пакет не для поиска): запомнить навсегда.
        Done(Vec<StoreItem>),
        /// Разобран не до конца (имя не прочиталось): не запоминать.
        Retry(Vec<StoreItem>),
        /// Манифест не прочитался: пропустить, в следующий раз - снова.
        Skip,
    }

    fn package_items(id: &PackageId, full_name: &str, root: &Path) -> Parsed {
        let Ok(xml) = std::fs::read_to_string(root.join("AppxManifest.xml")) else {
            return Parsed::Skip;
        };
        let Some(m) = parse_manifest(&xml) else { return Parsed::Done(Vec::new()) };
        if !package_listable(id, &m) {
            return Parsed::Done(Vec::new());
        }
        let root_names = root_names(root);
        let has = |rel: &str| root.join(rel).is_file();
        let family = id.family();
        let engine = || engine_data(&family);
        let disk = Disk { has: &has, root_names: &root_names, engine_data: &engine };
        let mut complete = true;
        let mut out = Vec::new();
        for app in m.apps.iter().filter(|a| app_listable(id, a)) {
            let (name, sure) = display_name(id, full_name, &m, app);
            complete &= sure;
            out.push(item(id, root, &m, app, name, &disk));
        }
        if complete {
            Parsed::Done(out)
        } else {
            Parsed::Retry(out)
        }
    }

    fn item(id: &PackageId, root: &Path, m: &Manifest, app: &ManifestApp, name: String, disk: &Disk) -> StoreItem {
        let aumid = format!("{}!{}", id.family(), app.id);
        let mut item = StoreItem::new(&name, &aumid, classify(m, app, disk), &app.executable);
        item.alias = app.alias.clone();
        item.args = app.parameters.split_whitespace().map(str::to_string).collect();
        item.root = root.to_path_buf();
        item
    }

    fn root_names(root: &Path) -> Vec<String> {
        std::fs::read_dir(root)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect())
            .unwrap_or_default()
    }

    /// Данные движка Edge у программы: папка EBWebView в LocalCache или
    /// LocalState её папки данных (не глубже 4 уровней).
    fn engine_data(family: &str) -> bool {
        let Some(base) = dirs::data_local_dir().map(|d| d.join("Packages").join(family)) else {
            return false;
        };
        let mut budget = 2000usize;
        ["LocalCache", "LocalState"].iter().any(|sub| has_dir(&base.join(sub), "EBWebView", 4, &mut budget))
    }

    fn has_dir(dir: &Path, name: &str, depth: u32, budget: &mut usize) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        for e in rd.flatten() {
            if *budget == 0 {
                return false;
            }
            *budget -= 1;
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
                return true;
            }
            if depth > 1 && has_dir(&e.path(), name, depth - 1, budget) {
                return true;
            }
        }
        false
    }

    /// Имя как в «Пуске»: из ресурсов пакета на языке Windows. Второе -
    /// прочиталось ли (иначе - хвост имени пакета, и разбор не запоминается).
    fn display_name(id: &PackageId, full_name: &str, m: &Manifest, app: &ManifestApp) -> (String, bool) {
        let resolve = |v: &str| -> Option<String> {
            if v.is_empty() {
                return None;
            }
            let refs = indirect_refs(full_name, &id.name, v);
            if refs.is_empty() {
                return Some(v.to_string());
            }
            refs.iter().find_map(|r| crate::win::indirect_string(r))
        };
        match resolve(&app.display_name).or_else(|| resolve(&m.display_name)) {
            Some(name) => (name, true),
            None => (fallback_name(&id.name), false),
        }
    }

    /// Новейший установленный пакет семейства, у которого есть манифест:
    /// запись без папки или манифеста пропускаем и смотрим следующую.
    fn installed(family: &str) -> Option<(crate::win::StorePackage, PackageId, Manifest)> {
        let name = family.split('_').next()?;
        crate::win::store_packages(name)
            .into_iter()
            .filter(|p| p.family().eq_ignore_ascii_case(family))
            .find_map(|p| {
                let xml = std::fs::read_to_string(p.root.join("AppxManifest.xml")).ok()?;
                let m = parse_manifest(&xml)?;
                let id = PackageId::parse(&p.full_name)?;
                Some((p, id, m))
            })
    }

    /// Прямо из пакета, без имени из ресурсов (программы, которых нет в
    /// списке поиска, или список устарел).
    fn read_item(aumid: &str) -> Option<StoreItem> {
        let (family, app_id) = aumid.split_once('!')?;
        let (pkg, id, m) = installed(family)?;
        let app = m.apps.iter().find(|a| a.id.eq_ignore_ascii_case(app_id))?;
        let names = root_names(&pkg.root);
        let root = pkg.root.clone();
        let has = |rel: &str| root.join(rel).is_file();
        let fam = id.family();
        let engine = || engine_data(&fam);
        let disk = Disk { has: &has, root_names: &names, engine_data: &engine };
        let name = [&app.display_name, &m.display_name]
            .into_iter()
            .find(|v| !v.is_empty() && !v.starts_with("ms-resource:"))
            .cloned()
            .unwrap_or_else(|| fallback_name(&id.name));
        Some(item(&id, &pkg.root, &m, app, name, &disk))
    }

    /// Способ для установленной программы по AppID: из списка поиска (кэш),
    /// иначе - прямо из пакета.
    pub fn route_of(aumid: &str) -> Option<StoreItem> {
        if let Some(i) = items().iter().find(|i| i.aumid.eq_ignore_ascii_case(aumid)) {
            return Some(i.clone());
        }
        read_item(aumid)
    }

    /// exe приложения в установленном пакете.
    pub fn main_exe(aumid: &str) -> Option<std::path::PathBuf> {
        let exe = |i: &StoreItem| Some(i.root.join(i.executable.replace('/', "\\"))).filter(|e| e.is_file());
        if let Some(e) = route_of(aumid).as_ref().and_then(exe) {
            return Some(e);
        }
        // Список устарел (программа обновилась, папка новая) - из пакета.
        read_item(aumid).as_ref().and_then(exe)
    }

    /// Папка пакета из уже собранного списка (иконки: без прохода по реестру).
    pub fn cached_root(aumid: &str) -> Option<std::path::PathBuf> {
        cached_items()?
            .iter()
            .find(|i| i.aumid.eq_ignore_ascii_case(aumid))
            .map(|i| i.root.clone())
            .filter(|r| r.join("AppxManifest.xml").is_file())
    }
}

#[cfg(target_os = "windows")]
pub use os::{cached_root, items, main_exe, route_of};

#[cfg(not(target_os = "windows"))]
pub fn route_of(_aumid: &str) -> Option<StoreItem> {
    None
}

#[cfg(not(target_os = "windows"))]
pub fn main_exe(_aumid: &str) -> Option<std::path::PathBuf> {
    None
}

#[cfg(not(target_os = "windows"))]
pub fn cached_root(_aumid: &str) -> Option<std::path::PathBuf> {
    None
}

// ─── Строка в «Приложениях» ──────────────────────────────────────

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
    /// Наша настройка Windows стоит (снять её - окно прав).
    pub ours: bool,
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

/// Вход моста для своей программы из магазина без своего прокси, которую
/// Clod Helper запускает сам (Electron, .NET): основной прокси целиком -
/// закреплённый вход №0. Не строгий вход 8890: он ходит прокси Claude, а
/// тот может не пускать чужие адреса. None - общий вход 8889.
pub fn launch_port(pool: usize, pinned: bool) -> Option<u16> {
    (pinned && pool > 0).then_some(crate::tasks::PIN_PORT_BASE)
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
        ours: false,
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
    let (setting, ours) = match item.as_ref().map(|i| i.route) {
        Some(Route::WebView { .. }) => {
            let port = policy_port(p, s, crate::apps::pinned_listeners_available());
            (Some(crate::webview2_route::status(aumid, port)), crate::webview2_route::has_ours(aumid))
        }
        _ => (None, false),
    };
    let blocked = group.map(|g| blocked_proxies(s, g)).unwrap_or_default();
    let mut r = row_from(item.map(|i| i.route), setting, group, blocked, current_proxy(p, s));
    r.ours = ours;
    Some(r)
}

/// Почему окно на движке Edge сейчас нельзя перезапускать «через прокси»:
/// без готовой настройки Windows программа после перезапуска пошла бы мимо
/// моста или не открылась бы вовсе - закрывать её нельзя.
pub fn not_ready_text(
    name: &str,
    state: crate::webview2_route::State,
    conflict: Option<crate::webview2_route::Conflict>,
) -> Option<String> {
    use crate::webview2_route::State;
    match state {
        State::Ready => None,
        State::Conflict => Some(crate::webview2_route::conflict_text(name, conflict)),
        State::NeedsApply | State::Stale => Some(format!("Нужно разрешение Windows: нажмите «Разрешить» в строке {name}")),
    }
}

/// Своя программа из магазина, которую сейчас нельзя закрыть ради
/// перезапуска: окно на движке Edge без готовой настройки, пакета нет.
/// None - можно.
pub fn relaunch_refusal(p: &crate::apps::AppProfile) -> Option<String> {
    if !is_store_row(p) {
        return None;
    }
    let aumid = p.app_id.as_deref()?;
    let Some(item) = route_of(aumid) else {
        return Some(format!("{} не найден на этом ПК", p.name));
    };
    if !matches!(item.route, Route::WebView { .. }) {
        return None;
    }
    let s = crate::settings::load();
    let port = policy_port(p, &s, crate::apps::pinned_listeners_available());
    let (state, conflict) = crate::webview2_route::status(aumid, port);
    not_ready_text(&p.name, state, conflict)
}

/// Уведомление «открыт мимо прокси» у такой строки только открывает Clod
/// Helper, без перезапуска: окно на движке Edge (WhatsApp) закрывать молча
/// нельзя - в нём может идти звонок, а без настройки Windows перезапуск и
/// не поможет. Программы на Electron и .NET перезапускаются как свои.
pub fn opens_window_instead(p: &crate::apps::AppProfile) -> bool {
    is_store_row(p)
        && !matches!(
            p.app_id.as_deref().and_then(route_of).map(|i| i.route),
            Some(Route::ExeFlag | Route::Env)
        )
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

/// Какой прокси записать группе. Всегда явно: без назначения мост ведёт
/// адреса группы через «Авто», а «Авто» берёт самый быстрый прокси - и это
/// может оказаться тот, что не пускает. Выбранный пускает (или не знаем) -
/// он; не пускает - первый, кто пускает; никто не пустил наверняка -
/// выбранный остаётся (строка скажет «не пускает»), без выбора - первый,
/// кто не отказал, иначе основной. None - пул пуст.
pub fn group_assignment(saved: Option<usize>, verdicts: &[Verdict], pool: usize) -> Option<usize> {
    if pool == 0 {
        return None;
    }
    let saved = saved.filter(|i| *i < pool);
    let v = |i: usize| verdicts.get(i).copied().unwrap_or(Verdict::Failed);
    if let Some(i) = saved.filter(|i| v(*i) != Verdict::Forbidden) {
        return Some(i);
    }
    if let Some(i) = (0..pool).find(|i| v(*i) == Verdict::Ok) {
        return Some(i);
    }
    saved.or_else(|| (0..pool).find(|i| v(*i) != Verdict::Forbidden)).or(Some(0))
}

/// Адрес, по которому проверяем группу.
fn probe_host(group: &str) -> Option<&'static str> {
    (group == "whatsapp").then_some("web.whatsapp.com")
}

/// FNV-1a: короткий устойчивый отпечаток (не меняется между версиями Rust).
fn fnv32(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

/// Ключ прокси в памяти проверок: хост:порт и отпечаток логина (у одного
/// провайдера страна бывает в логине - это разные выходы). Ни логин, ни
/// пароль в файл не попадают.
fn proxy_key(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r).trim_end_matches('/');
    match rest.rsplit_once('@') {
        Some((user, host)) => {
            let login = user.split(':').next().unwrap_or_default();
            format!("{}#{:08x}", host.to_ascii_lowercase(), fnv32(login))
        }
        None => rest.to_ascii_lowercase(),
    }
}

/// Сколько верить прошлой проверке, прежде чем проверить пул снова (при
/// «Добавить» и «Разрешить»). Каждая проверка - запрос через каждый прокси,
/// а отказ (403) мост записывает прокси в сбои: часто проверять нельзя.
const VERDICT_TTL_SECS: u64 = 24 * 3600;
const VERDICTS_FILE: &str = "store-proxy-checks.json";

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
struct Known {
    ok: bool,
    /// Когда проверили (секунды Unix).
    at: u64,
}

type Verdicts = std::collections::HashMap<String, Known>;
static VERDICTS: std::sync::Mutex<Option<Verdicts>> = std::sync::Mutex::new(None);

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn verdicts_path() -> Option<PathBuf> {
    crate::settings::data_dir().map(|d| d.join(VERDICTS_FILE))
}

/// Что помним о проверках (файл рядом с настройками: переживает перезапуск).
fn remembered() -> Verdicts {
    let mut g = VERDICTS.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(|| {
        verdicts_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    })
    .clone()
}

fn remember(update: impl FnOnce(&mut Verdicts)) {
    let mut g = VERDICTS.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(Default::default);
    update(map);
    if let (Some(path), Ok(text)) = (verdicts_path(), serde_json::to_string(map)) {
        let _ = std::fs::write(path, text);
    }
}

/// Ответы пула по памяти: прокси без ответа (или старше `max_age`) - Failed.
fn known_verdicts(s: &crate::settings::Settings, group: &str, max_age: Option<u64>) -> Vec<Verdict> {
    let known = remembered();
    let now = now_secs();
    crate::settings::effective_proxies(s)
        .iter()
        .map(|url| match known.get(&format!("{}|{group}", proxy_key(url))) {
            Some(k) if max_age.is_none_or(|m| now.saturating_sub(k.at) <= m) => {
                if k.ok {
                    Verdict::Ok
                } else {
                    Verdict::Forbidden
                }
            }
            _ => Verdict::Failed,
        })
        .collect()
}

/// Прокси пула, которые (по последней проверке) не пускают группу.
pub fn blocked_proxies(s: &crate::settings::Settings, group: &'static str) -> Vec<usize> {
    known_verdicts(s, group, None)
        .iter()
        .enumerate()
        .filter(|(_, v)| **v == Verdict::Forbidden)
        .map(|(i, _)| i)
        .collect()
}

/// Проверить весь пул: CONNECT к адресу группы через закреплённые входы
/// моста (8892+N - каждый идёт своим прокси, ответ прокси мост отдаёт как
/// есть). Параллельно, до 6 с. Мост только что перезапустился - ждём его
/// входа до 3 с. Без закреплённых входов или моста - пусто. Ответы
/// запоминаются; «не ответил» прежний ответ не стирает.
pub fn probe_pool(s: &crate::settings::Settings, group: &'static str) -> Vec<Verdict> {
    let Some(host) = probe_host(group) else { return Vec::new() };
    if !crate::apps::pinned_listeners_available() {
        return Vec::new();
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !crate::shim::port_alive() {
        if std::time::Instant::now() >= deadline {
            return Vec::new();
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let pool: Vec<String> = crate::settings::effective_proxies(s).into_iter().take(5).collect();
    let handles: Vec<_> = (0..pool.len())
        .map(|i| {
            let port = crate::tasks::PIN_PORT_BASE + i as u16;
            std::thread::spawn(move || probe_port(port, host))
        })
        .collect();
    let verdicts: Vec<Verdict> = handles.into_iter().map(|h| h.join().unwrap_or(Verdict::Failed)).collect();
    let at = now_secs();
    remember(|map| {
        for (url, verdict) in pool.iter().zip(&verdicts) {
            if *verdict != Verdict::Failed {
                map.insert(format!("{}|{group}", proxy_key(url)), Known { ok: *verdict == Verdict::Ok, at });
            }
        }
    });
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

/// Записать группе прокси, который её пускает (group_assignment). Пул
/// проверяется, если прошлой проверки нет или она старше суток (`force` -
/// всегда). Выбор человека, сделанный за время проверки, не затирается.
/// Some - назначение поменялось (правила моста - вслед, `refresh_rules`).
pub fn ensure_group_proxy(group: &'static str, force: bool) -> Option<usize> {
    let s = crate::settings::load();
    let pool = crate::settings::effective_proxies(&s).len();
    if pool == 0 {
        return None;
    }
    let saved = s.proxy_assignments.get(group).copied();
    let fresh = known_verdicts(&s, group, Some(VERDICT_TTL_SECS));
    let verdicts = if force || fresh.contains(&Verdict::Failed) {
        probe_pool(&s, group);
        known_verdicts(&s, group, None)
    } else {
        fresh
    };
    let want = group_assignment(saved, &verdicts, pool)?;
    if saved == Some(want) {
        return None;
    }
    let mut changed = false;
    let r = crate::settings::with_settings(|s| {
        if s.proxy_assignments.get(group).copied() == saved {
            s.proxy_assignments.insert(group.to_string(), want);
            changed = true;
        }
        Ok(())
    });
    match r {
        Ok(_) if changed => {
            tracing::info!("{group}: назначен прокси №{want} (был {saved:?})");
            Some(want)
        }
        Ok(_) => None,
        Err(e) => {
            tracing::warn!("{group}: не сохранить прокси: {e}");
            None
        }
    }
}

/// Проверить пул, если прошлой проверки нет или она старше суток. Выбор
/// человека не трогает: только пометки «не пускает».
pub fn probe_if_stale(group: &'static str) {
    let s = crate::settings::load();
    if known_verdicts(&s, group, Some(VERDICT_TTL_SECS)).contains(&Verdict::Failed) {
        probe_pool(&s, group);
    }
}

/// Правила моста по настройкам (домены программ из магазина, назначения).
/// Мост перечитывает их сам, без перезапуска: звонки и загрузки других
/// программ не обрываются. Старый мост - перезапуск, только если он
/// работает: перезапуск снял бы паузу. На паузе правила возьмёт запуск.
pub fn refresh_rules() {
    if let Err(e) = crate::bridge_rules::refresh() {
        tracing::warn!("правила программ из магазина: {e}");
    }
}

// ─── Настройка без строки ────────────────────────────────────────

/// Наша настройка Windows, у которой нет строки в «Приложениях» (убрали,
/// заменили настройки из файла) или нет моста: такая программа ходит в
/// мост, а снять настройку из её строки уже нельзя.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Orphan {
    /// AppID (имя значения).
    pub id: String,
    pub name: String,
    /// Мост на месте (иначе программа без связи).
    pub bridge: bool,
}

/// Чистая часть: наши значения без своей строки в списке (или все, если
/// моста нет).
pub fn orphans_of(ours: &[String], profiles: &[crate::apps::AppProfile], bridge: bool) -> Vec<String> {
    ours.iter()
        .filter(|name| {
            !bridge
                || !profiles.iter().any(|p| {
                    is_store_row(p) && !p.hidden && p.app_id.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(name))
                })
        })
        .cloned()
        .collect()
}

pub fn orphans() -> Vec<Orphan> {
    let ours = crate::webview2_route::our_names();
    if ours.is_empty() {
        return Vec::new();
    }
    let s = crate::settings::load();
    let bridge = crate::shim::bridge_exe_path().is_some_and(|p| p.exists());
    orphans_of(&ours, &s.app_profiles, bridge)
        .into_iter()
        .map(|id| Orphan { name: route_of(&id).map(|i| i.name).unwrap_or_else(|| orphan_name(&id)), id, bridge })
        .collect()
}

/// Имя для настройки, чьей программы уже нет: без «.exe» или хвост имени
/// пакета.
fn orphan_name(id: &str) -> String {
    match id.len().checked_sub(4) {
        Some(n) if id.is_char_boundary(n) && id[n..].eq_ignore_ascii_case(".exe") => id[..n].to_string(),
        _ => fallback_name(id.split(['_', '!']).next().unwrap_or(id)),
    }
}

/// Программы, у которых без моста нет связи (наша настройка стоит): для
/// подписей паузы.
pub fn bridge_only_names() -> Vec<String> {
    let ours = crate::webview2_route::our_names();
    if ours.is_empty() {
        return Vec::new();
    }
    crate::settings::load()
        .app_profiles
        .iter()
        .filter(|p| is_store_row(p) && !p.hidden)
        .filter(|p| p.app_id.as_deref().is_some_and(|a| ours.iter().any(|n| n.eq_ignore_ascii_case(a))))
        .map(|p| p.name.clone())
        .collect()
}

/// Проверка при запуске: наша настройка осталась без строки или без моста -
/// в журнал (интерфейс покажет её на «Приложениях» с кнопкой «Снять»).
pub fn startup_check() {
    for o in orphans() {
        if o.bridge {
            tracing::warn!("настройка прокси программы {} осталась, а в «Приложениях» её нет", o.id);
        } else {
            tracing::warn!("настройка прокси программы {} указывает на мост, а моста нет", o.id);
        }
    }
}

/// Удаление Clod Helper (хук установщика): снять все наши настройки
/// программ из магазина одним окном прав. Иначе WhatsApp так и ходил бы в
/// мост, а когда мост умрёт - остался бы без связи. Код выхода: 0 - снято
/// или нечего, 1 - не снято (отказ в окне прав).
pub fn uninstall_cleanup() -> i32 {
    let ours = crate::webview2_route::our_names();
    if ours.is_empty() {
        return 0;
    }
    match crate::webview2_route::set(Vec::new(), ours) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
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
        <desktop:Extension Category="windows.toastNotificationActivation">
          <desktop:ToastNotificationActivation ToastActivatorCLSID="082f" />
        </desktop:Extension>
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

    fn disk<'a>(has: &'a dyn Fn(&str) -> bool, root: &'a [String], engine: &'a dyn Fn() -> bool) -> Disk<'a> {
        Disk { has, root_names: root, engine_data: engine }
    }
    fn no_data() -> bool {
        false
    }
    fn data() -> bool {
        true
    }
    const NO_DATA: &dyn Fn() -> bool = &no_data;
    const DATA: &dyn Fn() -> bool = &data;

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
        assert!(app.startup_task && app.toast_activation, "автозапуск и уведомления открывают его сами");
        // Модуль звонков в корне - звонки могут идти напрямую.
        let root = vec!["WhatsApp.Root.exe".to_string(), "WhatsAppNative.Voip.dll".into(), "WebView2Loader.dll".into()];
        let has = |f: &str| root.iter().any(|n| n.eq_ignore_ascii_case(f));
        assert_eq!(classify(&m, app, &disk(&has, &root, NO_DATA)), Route::WebView { calls_direct: true });
        assert_eq!(Route::WebView { calls_direct: true }.store(), "ask");
        // Без зависимости в манифесте одной библиотеки мало - нужны данные движка.
        let mut bare = m.clone();
        bare.webview2_dep = false;
        let root2 = vec!["WebView2Loader.dll".to_string()];
        let has2 = |f: &str| f == "WebView2Loader.dll";
        assert_eq!(classify(&bare, app, &disk(&has2, &root2, DATA)), Route::WebView { calls_direct: false });
        assert_eq!(
            classify(&bare, app, &disk(&has2, &root2, NO_DATA)),
            Route::Unsupported(Why::NoMethod),
            "библиотека движка приходит с WinAppSDK - это ещё не окно на движке"
        );
        assert_eq!(classify(&bare, app, &disk(&|_| false, &[], DATA)), Route::Unsupported(Why::NoMethod));
    }

    #[test]
    fn container_apps_are_not_supported() {
        let m = parse_manifest(CALCULATOR).unwrap();
        let app = &m.apps[0];
        assert!(!full_trust(app));
        assert_eq!(classify(&m, app, &disk(&|_| true, &[], DATA)), Route::Unsupported(Why::Container));
        assert_eq!(Route::Unsupported(Why::Container).store(), "no");
        assert_eq!(Route::Unsupported(Why::Container).why(), Some("container"));
        let mut explicit = app.clone();
        explicit.entry_point = "Windows.FullTrustApplication".into();
        explicit.trust_level = "appContainer".into();
        assert!(!full_trust(&explicit), "TrustLevel=appContainer главнее");
        assert_eq!(
            indirect_refs("Microsoft.WindowsCalculator_11.2502.2.0_x64__8wekyb3d8bbwe", "Microsoft.WindowsCalculator", &app.display_name),
            ["@{Microsoft.WindowsCalculator_11.2502.2.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.WindowsCalculator/Resources/AppName}"]
        );
    }

    #[test]
    fn indirect_refs_follow_the_three_forms() {
        let r = |v: &str| indirect_refs("P_1.0.0.0_x64__abc", "P", v);
        assert_eq!(r("ms-resource:Name"), ["@{P_1.0.0.0_x64__abc?ms-resource://P/Resources/Name}"]);
        assert_eq!(r("ms-resource:/Strings/Name"), ["@{P_1.0.0.0_x64__abc?ms-resource://P/Strings/Name}"]);
        assert_eq!(r("ms-resource://Other/R/Name"), ["@{P_1.0.0.0_x64__abc?ms-resource://Other/R/Name}"]);
        assert!(r("WhatsApp").is_empty(), "обычное имя - как есть");
    }

    /// Блокнот и Камера: ключ уже с путём. Первая форма даёт «Resources/
    /// Resources/…» и не находится - есть запасные.
    #[test]
    fn keys_with_a_path_have_fallbacks() {
        let r = |v: &str| indirect_refs("Microsoft.WindowsNotepad_11.0.0.0_x64__8wekyb3d8bbwe", "Microsoft.WindowsNotepad", v);
        assert_eq!(
            r("ms-resource:Resources/AppDisplayName"),
            [
                "@{Microsoft.WindowsNotepad_11.0.0.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.WindowsNotepad/Resources/Resources/AppDisplayName}",
                "@{Microsoft.WindowsNotepad_11.0.0.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.WindowsNotepad/Resources/AppDisplayName}",
                "@{Microsoft.WindowsNotepad_11.0.0.0_x64__8wekyb3d8bbwe?ms-resource:///Resources/AppDisplayName}",
            ]
        );
        let camera = indirect_refs("C_1_x64__p", "Microsoft.WindowsCamera", "ms-resource:LensSDK/Resources/AppTitle");
        assert_eq!(camera.len(), 3);
        assert_eq!(camera[1], "@{C_1_x64__p?ms-resource://Microsoft.WindowsCamera/LensSDK/Resources/AppTitle}");
        // Совсем не прочиталось - хвост имени пакета, программа не теряется.
        assert_eq!(fallback_name("Microsoft.WindowsNotepad"), "WindowsNotepad");
        assert_eq!(fallback_name("Notepad"), "Notepad");
    }

    #[test]
    fn electron_and_alias_routes() {
        let m = parse_manifest(ELECTRON).unwrap();
        assert_eq!(m.apps.len(), 2);
        let main = &m.apps[0];
        assert_eq!(main.display_name, "Notion & Co");
        assert_eq!(main.alias.as_deref(), Some("notion.exe"));
        assert!(!main.startup_task && !main.toast_activation);
        let helper = &m.apps[1];
        assert!(helper.hidden && full_trust(helper), "mediumIL - полное доверие");
        let notion = PackageId::parse("Notion.Notion_1.0.0.0_x64__abcdefghijklm").unwrap();
        assert!(app_listable(&notion, main) && !app_listable(&notion, helper));
        // Файлы Chromium рядом с exe (в app\), не в корне.
        let has = |f: &str| f == "app\\resources\\app.asar";
        assert_eq!(classify(&m, main, &disk(&has, &[], NO_DATA)), Route::ExeFlag);
        assert_eq!(
            classify(&m, main, &disk(&|f| f == "resources.pak", &[], NO_DATA)),
            Route::Unsupported(Why::NoMethod),
            "pak в корне - не рядом с exe; псевдоним без .NET - тоже не способ"
        );
    }

    /// Переменные прокси - только .NET с псевдонимом, который не открывается
    /// сам (автозапуск, уведомления). Paint и Блокнот их не читают.
    #[test]
    fn env_only_for_dotnet_launched_by_us() {
        let m = parse_manifest(ELECTRON).unwrap();
        let main = &m.apps[0];
        let dotnet = |f: &str| f == "app\\hostfxr.dll";
        assert_eq!(classify(&m, main, &disk(&dotnet, &[], NO_DATA)), Route::Env);
        assert_eq!(Route::Env.store(), "ok");
        let shared = |f: &str| f == "app\\Notion.runtimeconfig.json";
        assert_eq!(classify(&m, main, &disk(&shared, &[], NO_DATA)), Route::Env, "общая .NET: runtimeconfig.json");
        let native = |_: &str| false;
        assert_eq!(classify(&m, main, &disk(&native, &[], NO_DATA)), Route::Unsupported(Why::NoMethod), "Paint, Блокнот");
        let mut starts = main.clone();
        starts.startup_task = true;
        assert_eq!(classify(&m, &starts, &disk(&dotnet, &[], NO_DATA)), Route::Unsupported(Why::NoMethod));
        let mut toast = main.clone();
        toast.toast_activation = true;
        assert_eq!(classify(&m, &toast, &disk(&dotnet, &[], NO_DATA)), Route::Unsupported(Why::NoMethod));
        let mut no_alias = main.clone();
        no_alias.alias = None;
        assert_eq!(classify(&m, &no_alias, &disk(&dotnet, &[], NO_DATA)), Route::Unsupported(Why::NoMethod));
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
    fn latin_keys_find_localized_names() {
        assert_eq!(search_keys("Microsoft.WindowsNotepad", "Notepad\\Notepad.exe"), ["Notepad", "WindowsNotepad"]);
        assert_eq!(search_keys("Microsoft.YourPhone", "PhoneExperienceHost.exe"), ["PhoneExperienceHost", "YourPhone"]);
        assert_eq!(search_keys("Microsoft.WindowsTerminal", "WindowsTerminal.exe"), ["WindowsTerminal"], "без повтора");
        let i = StoreItem::new("Блокнот", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", Route::ExeFlag, "Notepad\\Notepad.exe");
        assert_eq!(i.exe, "Notepad.exe");
        assert_eq!(i.keys, ["Notepad", "WindowsNotepad"]);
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
        assert!(package_listable(&pkg("OpenAI.Codex_26.1.0.0_x64__2p2nqsd0c76g0"), &normal), "в пакете есть Skydive");
        assert!(!package_listable(&pkg("AnthropicPBC.Claude_1.0.0.0_x64__fnn82j28hfe8t"), &normal));
        assert!(!package_listable(&pkg("Claude_0.9.0.0_x64__pzs8sxrjxfjjc"), &normal), "старая сборка Claude Desktop");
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

    /// Пакет ChatGPT (Codex): ChatGPT - встроенная строка, Skydive из того
    /// же пакета ищется как обычная программа и запускается с аргументом.
    #[test]
    fn skydive_in_codex_package() {
        let xml = r#"<Package xmlns:uap10="x"><Properties><DisplayName>ChatGPT</DisplayName></Properties><Applications>
<Application Id="App" Executable="app/ChatGPT.exe" EntryPoint="Windows.FullTrustApplication"><uap:VisualElements DisplayName="ChatGPT"/></Application>
<Application Id="Skydive" Executable="app/ChatGPT.exe" EntryPoint="Windows.FullTrustApplication" uap10:Parameters="--open-skydive"><uap:VisualElements DisplayName="Skydive"/></Application>
<Application Id="CodexChromeNativeHost" Executable="app\host.exe" EntryPoint="Windows.FullTrustApplication"><uap:VisualElements DisplayName="host" AppListEntry="none"/></Application>
</Applications></Package>"#;
        let m = parse_manifest(xml).unwrap();
        let id = PackageId::parse("OpenAI.Codex_26.1215.8310.0_x64__2p2nqsd0c76g0").unwrap();
        assert!(package_listable(&id, &m));
        let listed: Vec<&str> = m.apps.iter().filter(|a| app_listable(&id, a)).map(|a| a.id.as_str()).collect();
        assert_eq!(listed, ["Skydive"]);
        assert_eq!(m.apps[1].parameters, "--open-skydive");
        assert!(m.apps[0].parameters.is_empty());
    }

    #[test]
    fn builtin_packages_and_groups() {
        assert_eq!(builtin_for("OpenAI.Codex_2p2nqsd0c76g0!App"), Some("codex"));
        assert_eq!(builtin_for("AnthropicPBC.Claude_fnn82j28hfe8t!Claude"), Some("claude-desktop"));
        assert_eq!(builtin_for("Claude_pzs8sxrjxfjjc!Claude"), Some("claude-desktop"), "старое имя пакета");
        assert_eq!(builtin_for("TelegramMessengerLLP.TelegramDesktop"), Some("telegram"));
        assert_eq!(builtin_for("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"), None);
        assert_eq!(builtin_for("OpenAI.Codex_2p2nqsd0c76g0!Skydive"), None, "Skydive - своя строка");
        assert_eq!(builtin_for("OpenAI.Codex"), Some("codex"));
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

    /// Назначение группы пишется всегда явно: без него мост ведёт WhatsApp
    /// через «Авто», а «Авто» берёт самый быстрый прокси - у владельца это
    /// №2, который WhatsApp не пускает.
    #[test]
    fn group_always_gets_an_explicit_proxy_that_lets_it_through() {
        use Verdict::*;
        assert_eq!(group_assignment(None, &[Ok, Ok, Forbidden], 3), Some(0), "№0 пускает - записан явно");
        assert_eq!(group_assignment(Some(2), &[Ok, Ok, Forbidden], 3), Some(0), "выбранный не пускает - первый, кто пускает");
        assert_eq!(group_assignment(Some(1), &[Ok, Ok, Forbidden], 3), Some(1), "выбранный пускает - не трогаем");
        assert_eq!(group_assignment(None, &[Forbidden, Failed, Ok], 3), Some(2));
        assert_eq!(group_assignment(None, &[Forbidden, Failed, Failed], 3), Some(1), "не отказал - лучше, чем отказал");
        assert_eq!(group_assignment(Some(0), &[Forbidden, Forbidden], 2), Some(0), "некуда - остаётся, строка скажет");
        assert_eq!(group_assignment(None, &[], 3), Some(0), "проверки не было - основной, но явно");
        assert_eq!(group_assignment(Some(7), &[], 3), Some(0), "прокси с таким номером больше нет");
        assert_eq!(group_assignment(None, &[], 0), None, "пул пуст");
    }

    #[test]
    fn proxy_keys_keep_the_login_apart_without_storing_it() {
        assert_eq!(proxy_key("socks5://1.2.3.4:1080/"), "1.2.3.4:1080");
        let de = proxy_key("http://user-country-de:p%40ss@Host.example:8080");
        let us = proxy_key("http://user-country-us:p%40ss@Host.example:8080");
        assert!(de.starts_with("host.example:8080#") && us.starts_with("host.example:8080#"));
        assert_ne!(de, us, "страна в логине - разные выходы");
        assert!(!de.contains("user") && !de.contains("ss"), "ни логина, ни пароля");
        assert_eq!(de, proxy_key("http://user-country-de:other@host.example:8080"), "пароль не важен");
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
            no_proxy: false,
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
        // Программы, которые запускает сам Clod Helper: основной прокси, не 8890.
        assert_eq!(launch_port(3, true), Some(crate::tasks::PIN_PORT_BASE));
        assert_eq!(launch_port(3, false), None, "старый мост - общий вход");
        assert_eq!(launch_port(0, true), None);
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
        assert_eq!(json["ours"], false);
        assert!(json.get("conflict").is_none() && json.get("why").is_none());
    }

    /// Перезапуск (кнопка, уведомление) не закрывает окно на движке Edge без
    /// готовой настройки: после перезапуска оно пошло бы мимо моста.
    #[test]
    fn webview_without_setting_is_never_closed_for_relaunch() {
        use crate::webview2_route::{Conflict, State};
        assert_eq!(not_ready_text("WhatsApp", State::Ready, None), None);
        assert_eq!(
            not_ready_text("WhatsApp", State::NeedsApply, None).unwrap(),
            "Нужно разрешение Windows: нажмите «Разрешить» в строке WhatsApp"
        );
        assert!(not_ready_text("WhatsApp", State::Stale, None).is_some());
        assert!(not_ready_text("WhatsApp", State::Conflict, Some(Conflict::Env)).unwrap().contains("Clod Helper её не трогает"));
        assert!(not_ready_text("WhatsApp", State::Conflict, Some(Conflict::Foreign))
            .unwrap()
            .starts_with("Другая программа уже задала WhatsApp свою настройку"));
        // Пакета нет на компьютере - тоже не перезапускаем; встроенные и
        // обычные свои строки - не наше дело.
        let gone = store_profile("Nope.Gone_abcdefghijklm!App", None);
        assert_eq!(relaunch_refusal(&gone).unwrap(), "x не найден на этом ПК");
        assert!(opens_window_instead(&gone), "уведомление - только открыть Clod Helper");
        let mut own = gone.clone();
        own.kind = crate::apps::LaunchKind::Custom;
        own.app_id = None;
        assert_eq!(relaunch_refusal(&own), None);
        assert!(!opens_window_instead(&own));
    }

    #[test]
    fn leftover_settings_without_a_row_are_found() {
        let wa = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".to_string();
        let ours = vec![wa.clone(), "WhatsApp.Root.exe".to_string()];
        let mut row = store_profile(&wa, None);
        assert_eq!(orphans_of(&ours, std::slice::from_ref(&row), true), ["WhatsApp.Root.exe"]);
        assert_eq!(orphans_of(&ours, std::slice::from_ref(&row), false), ours, "моста нет - без связи все");
        row.hidden = true;
        assert_eq!(orphans_of(&ours, std::slice::from_ref(&row), true), ours, "строку убрали (замена настроек из файла)");
        assert!(orphans_of(&[], &[row], true).is_empty());
    }

    #[test]
    fn whatsapp_domains_go_to_the_bridge_while_listed() {
        let mut s = crate::settings::Settings::default();
        s.proxies = vec!["http://a:1".into(), "http://b:2".into()];
        assert!(crate::site_rule::store_domains(&s).is_empty());
        // Назначение без строки (окно прав отклонили) - домены не трогает.
        s.proxy_assignments.insert("whatsapp".into(), 1);
        assert!(crate::site_rule::assignment_domains(&s).get("whatsapp.net").is_none());
        s.app_profiles.push(store_profile("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", None));
        assert_eq!(crate::site_rule::store_domains(&s), ["wa.me", "whatsapp.biz", "whatsapp.com", "whatsapp.net"]);
        // Назначение группы - как у сервисов: домены на свой прокси.
        let pins = crate::site_rule::assignment_domains(&s);
        assert_eq!(pins.get("whatsapp.net"), Some(&1));
        assert_eq!(pins.get("wa.me"), Some(&1));
        // Убрали строку - домены уходят.
        s.app_profiles[0].hidden = true;
        assert!(crate::site_rule::store_domains(&s).is_empty());
        assert!(crate::site_rule::assignment_domains(&s).get("wa.me").is_none());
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
            println!("{:?} {} {} {} {:?}", i.route, i.name, i.aumid, i.exe, i.keys);
        }
        for q in ["Whats", "вацап", "ватс", "калькул", "Calc", "notepad", "ка", "re", "win"] {
            let t = std::time::Instant::now();
            let found = crate::apps::search_installed(q);
            println!(
                "{q} ({:?}) → {:?}",
                t.elapsed(),
                found.iter().map(|f| (&f.name, &f.store, f.icon.as_ref().map(|i| i.len()))).collect::<Vec<_>>()
            );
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
