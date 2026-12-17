//! Снятие проверки региона Antigravity в файлах самой программы.
//!
//! ВЫКЛЮЧЕНО по умолчанию. Включается тумблером в настройках - с явным
//! предупреждением: это правка чужой программы, и Google считает обход региона
//! нарушением правил (аккаунт могут заблокировать).
//!
//! При неподходящей стране аккаунта Antigravity блокирует себя сам - ещё до
//! запроса к модели. Снимаем это прямо в файлах программы:
//!  - Go-помощник `language_server` и CLI `agy`: равнодлинная замена строки
//!    `ineligible` -> `inexigible`. Размер файла и все смещения целы, поэтому
//!    программа запускается как прежде, а откат - точный обратной заменой.
//!  - `main.js` среды IDE: проверку входа `…isGoogleInternal` меняем на `true`,
//!    рядом храним нетронутую копию `.orig` для отката.
//!
//! Запрет по IP (сервер отвечает «регион не поддерживается») патчем не снять -
//! его закрывает прокси: адреса сервиса идут через мост (tasks::SERVICE_GROUPS).
//!
//! Патч накладывается только когда программа закрыта, запись атомарная (через
//! временный файл). Перед запуском Antigravity патч проверяется заново - так он
//! переживает обновление программы, которое заменяет файлы на свежие.

use std::path::{Path, PathBuf};

/// Равнодлинная замена в бинарнике: клиент перестаёт получать поле, по которому
/// блокировал себя. `ineligible_tiers` покрывается тем же (это тот же префикс).
const BIN_FROM: &[u8] = b"ineligible";
const BIN_TO: &[u8] = b"inexigible";

/// Готовый вид проверки входа в main.js среды IDE.
const IDE_DONE: &str = "resetIsTierGCPTos(),true";

/// Проверка входа IDE, которую снимаем: `resetIsTierGCPTos(),this.X.isGoogleInternal`.
fn ide_gate_re() -> regex::Regex {
    // Один раз скомпилировать: вызовов немного, но пусть будет дёшево.
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"(resetIsTierGCPTos\(\),)this\.[A-Za-z_$0-9]+\.isGoogleInternal")
            .expect("статический шаблон")
    })
    .clone()
}

// ─── Чистые преобразования (покрыты тестами) ─────────────────────────

/// Заменить все вхождения `from` на `to` одинаковой длины. Возвращает число замен.
fn replace_all_eq(data: &mut [u8], from: &[u8], to: &[u8]) -> usize {
    debug_assert_eq!(from.len(), to.len());
    if from.is_empty() || data.len() < from.len() {
        return 0;
    }
    let mut n = 0;
    let mut i = 0;
    while i + from.len() <= data.len() {
        if &data[i..i + from.len()] == from {
            data[i..i + from.len()].copy_from_slice(to);
            n += 1;
            i += from.len();
        } else {
            i += 1;
        }
    }
    n
}

/// Пропатчить байты бинарника. Возвращает число замен (0 - строка не найдена,
/// неподдерживаемая сборка).
pub fn patch_binary_bytes(data: &mut [u8]) -> usize {
    replace_all_eq(data, BIN_FROM, BIN_TO)
}

/// Откатить байты бинарника.
pub fn restore_binary_bytes(data: &mut [u8]) -> usize {
    replace_all_eq(data, BIN_TO, BIN_FROM)
}

/// Уже пропатчен ли бинарник.
pub fn binary_is_patched(data: &[u8]) -> bool {
    data.windows(BIN_TO.len()).any(|w| w == BIN_TO)
}

/// Пропатчить текст main.js IDE. None - шаблон не найден (сборку не трогаем).
pub fn patch_main_js(text: &str) -> Option<String> {
    if main_js_is_patched(text) {
        return Some(text.to_string());
    }
    let re = ide_gate_re();
    if !re.is_match(text) {
        return None;
    }
    Some(re.replace_all(text, "${1}true").into_owned())
}

/// Уже пропатчен ли main.js: готовый вид есть, исходной проверки нет.
pub fn main_js_is_patched(text: &str) -> bool {
    text.contains(IDE_DONE) && !ide_gate_re().is_match(text)
}

// ─── Поиск целей на диске ────────────────────────────────────────────

/// Папка установки Antigravity (на Windows - папка с Antigravity.exe, на macOS -
/// бандл .app). None - программа не найдена.
fn app_root() -> Option<PathBuf> {
    let exe = crate::apps::find_antigravity_exe()?;
    // Linux: как на Windows - папка с файлом программы (/usr/share/antigravity).
    #[cfg(not(target_os = "macos"))]
    {
        exe.parent().map(|p| p.to_path_buf())
    }
    #[cfg(target_os = "macos")]
    {
        // find_app возвращает путь к .app
        Some(exe)
    }
}

/// Go-помощник `language_server` внутри установки Antigravity: он и ходит к
/// модели. Нужен и патчу, и защите от утечек (правило брандмауэра по пути).
pub fn language_server_path() -> Option<PathBuf> {
    let root = app_root()?;
    #[cfg(target_os = "windows")]
    let ls = root.join("resources").join("bin").join("language_server.exe");
    #[cfg(target_os = "linux")]
    let ls = root.join("resources").join("bin").join("language_server");
    #[cfg(target_os = "macos")]
    let ls = root.join("Contents").join("Resources").join("bin").join("language_server");
    ls.is_file().then_some(ls)
}

/// Go-бинарники клиента внутри установки + отдельный CLI agy.
fn binary_targets() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = language_server_path().into_iter().collect();
    // Отдельный CLI agy (ставится в домашние каталоги инструментом Antigravity).
    // В общих папках берём только agy: имя language_server бывает у чужих
    // программ, их файлы трогать нельзя.
    if let Some(home) = dirs::home_dir() {
        let mut dirs_to_check = vec![home.join(".gemini").join("bin"), home.join(".local").join("bin")];
        #[cfg(target_os = "windows")]
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs_to_check.push(PathBuf::from(local).join("agy").join("bin"));
        }
        #[cfg(not(target_os = "windows"))]
        {
            dirs_to_check.push(PathBuf::from("/usr/local/bin"));
            dirs_to_check.push(PathBuf::from("/opt/homebrew/bin"));
        }
        for d in dirs_to_check {
            for name in ["agy", "agy.exe"] {
                let p = d.join(name);
                if p.is_file() && !out.iter().any(|o| o == &p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// main.js среды IDE внутри установки (если это сборка IDE).
fn main_js_target() -> Option<PathBuf> {
    let root = app_root()?;
    #[cfg(not(target_os = "macos"))]
    let p = root.join("resources").join("app").join("out").join("main.js");
    #[cfg(target_os = "macos")]
    let p = root
        .join("Contents")
        .join("Resources")
        .join("app")
        .join("out")
        .join("main.js");
    p.is_file().then_some(p)
}

// ─── Состояние ───────────────────────────────────────────────────────

/// Снимок для интерфейса.
#[derive(serde::Serialize, Clone, Default)]
pub struct PatchStatus {
    /// Antigravity установлен на этом ПК.
    pub installed: bool,
    /// Патч включён в настройках.
    pub enabled: bool,
    /// Найдены ли файлы, которые можно пропатчить (бинарник или main.js).
    pub has_targets: bool,
    /// Хотя бы одну цель эта версия программы позволяет поправить (нашлась
    /// проверка или правка уже стоит). false при has_targets - сборка новая,
    /// патч к ней не подходит.
    pub supported: bool,
    /// Патч стоит: хотя бы одна цель поправлена и ни одна не ждёт правки.
    pub patched: bool,
    /// Программа сейчас запущена (патч нельзя наложить, пока она открыта).
    pub running: bool,
}

/// Состояние одной цели патча.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TargetState {
    /// Правка уже стоит.
    Patched,
    /// Проверка найдена, правки ещё нет.
    Unpatched,
    /// Ни проверки, ни правки: сборка, которую патч не знает.
    Unsupported,
}

fn binary_state(data: &[u8]) -> TargetState {
    if binary_is_patched(data) {
        TargetState::Patched
    } else if data.windows(BIN_FROM.len()).any(|w| w == BIN_FROM) {
        TargetState::Unpatched
    } else {
        TargetState::Unsupported
    }
}

fn main_js_state(text: &str) -> TargetState {
    if main_js_is_patched(text) {
        TargetState::Patched
    } else if ide_gate_re().is_match(text) {
        TargetState::Unpatched
    } else {
        TargetState::Unsupported
    }
}

/// Размер и время изменения файла: если не поменялись, состояние бинарника
/// берём из кэша, а не читаем заново сотни мегабайт.
type FileSig = (u64, Option<std::time::SystemTime>);

fn file_sig(path: &Path) -> Option<FileSig> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()))
}

static BIN_CACHE: std::sync::Mutex<Vec<(PathBuf, FileSig, TargetState)>> = std::sync::Mutex::new(Vec::new());

fn remember_binary(path: &Path, state: TargetState) {
    let Some(sig) = file_sig(path) else { return };
    if let Ok(mut c) = BIN_CACHE.lock() {
        c.retain(|(p, _, _)| p != path);
        c.push((path.to_path_buf(), sig, state));
    }
}

/// Состояние бинарника: из кэша, если файл не менялся, иначе читаем.
fn binary_state_of(path: &Path) -> Result<TargetState, String> {
    let sig = file_sig(path);
    if let (Some(sig), Ok(c)) = (sig, BIN_CACHE.lock()) {
        if let Some((_, _, st)) = c.iter().find(|(p, s, _)| p == path && *s == sig) {
            return Ok(*st);
        }
    }
    let data = std::fs::read(path).map_err(|e| format!("чтение {}: {e}", path.display()))?;
    let st = binary_state(&data);
    remember_binary(path, st);
    Ok(st)
}

/// Antigravity сейчас запущен (главный процесс, его Go-помощник или CLI agy)?
/// Запущенный exe на Windows не заменить, поэтому agy тоже считается.
pub fn app_running() -> bool {
    let want = ["antigravity", "language_server", "agy"];
    crate::apps::running_processes().iter().any(|p| {
        let n = p.name.to_ascii_lowercase();
        want.iter().any(|w| n == *w || n == format!("{w}.exe"))
    })
}

/// Текущее состояние патча.
pub fn status() -> PatchStatus {
    let enabled = crate::settings::antigravity_patch_on(&crate::settings::load());
    let bins = binary_targets();
    let js = main_js_target();
    let has_targets = !bins.is_empty() || js.is_some();
    // Нечитаемую цель считаем ждущей правки: «патч стоит» не обещаем.
    let mut states: Vec<TargetState> =
        bins.iter().map(|b| binary_state_of(b).unwrap_or(TargetState::Unpatched)).collect();
    if let Some(ref j) = js {
        states.push(std::fs::read_to_string(j).map(|t| main_js_state(&t)).unwrap_or(TargetState::Unpatched));
    }
    PatchStatus {
        installed: crate::apps::find_antigravity_exe().is_some(),
        enabled,
        has_targets,
        supported: states.iter().any(|s| *s != TargetState::Unsupported),
        patched: states.contains(&TargetState::Patched) && !states.contains(&TargetState::Unpatched),
        running: app_running(),
    }
}

// ─── Запись файлов ───────────────────────────────────────────────────

/// Атомарная запись: во временный файл рядом, затем переименование.
fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("нет родительской папки")?;
    let tmp = dir.join(format!(
        ".clodhelper-ag-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::write(&tmp, data).map_err(|e| format!("запись {}: {e}", tmp.display()))?;
    // Права - как у исходного файла: новый файл создаётся без бита
    // исполнения, и на macOS помощник и agy перестали бы запускаться.
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(format!("замена {}: {e}", path.display()))
        }
    }
}

/// macOS: переподписать бинарник и его бандл ad-hoc, снять карантин. На Windows
/// подпись не трогаем (её там нет у этих файлов).
#[cfg(target_os = "macos")]
fn resign_macos(path: &Path) {
    let _ = std::process::Command::new("codesign").args(["-f", "-s", "-"]).arg(path).status();
    // Бандл .app, если файл внутри него.
    if let Some(s) = path.to_str() {
        if let Some(idx) = s.find("/Contents/") {
            let bundle = &s[..idx];
            let _ = std::process::Command::new("codesign").args(["-f", "-s", "-"]).arg(bundle).status();
            let _ = std::process::Command::new("xattr").args(["-cr"]).arg(bundle).status();
        }
    }
}

/// Пропатчить один бинарник (если ещё не пропатчен). Возвращает true - изменили.
fn apply_binary(path: &Path) -> Result<bool, String> {
    // Уже поправлен или сборка неизвестна - не читаем файл заново (кэш).
    if binary_state_of(path)? != TargetState::Unpatched {
        return Ok(false);
    }
    let mut data = std::fs::read(path).map_err(|e| format!("чтение {}: {e}", path.display()))?;
    if patch_binary_bytes(&mut data) == 0 {
        // Строки нет - сборка неизвестна, молча не трогаем.
        remember_binary(path, TargetState::Unsupported);
        return Ok(false);
    }
    atomic_write(path, &data)?;
    #[cfg(target_os = "macos")]
    resign_macos(path);
    // После переподписи: она тоже меняет файл.
    remember_binary(path, TargetState::Patched);
    Ok(true)
}

/// Откатить один бинарник. Возвращает true - изменили.
fn restore_binary(path: &Path) -> Result<bool, String> {
    if binary_state_of(path)? != TargetState::Patched {
        return Ok(false);
    }
    let mut data = std::fs::read(path).map_err(|e| format!("чтение {}: {e}", path.display()))?;
    restore_binary_bytes(&mut data);
    atomic_write(path, &data)?;
    #[cfg(target_os = "macos")]
    resign_macos(path);
    remember_binary(path, TargetState::Unpatched);
    Ok(true)
}

/// Пропатчить main.js IDE с сохранением копии `.orig`.
fn apply_main_js(path: &Path) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("чтение {}: {e}", path.display()))?;
    match patch_main_js(&text) {
        None => Ok(false), // шаблон не найден - сборку не трогаем
        Some(new) if new == text => Ok(false),
        Some(new) => {
            // Копия - всегда с текущего, ещё не поправленного файла: после
            // обновления программы старая копия от прошлой версии вернула бы
            // при откате чужой main.js.
            let bak = path.with_extension("js.orig");
            std::fs::write(&bak, text.as_bytes()).map_err(|e| format!("копия {}: {e}", bak.display()))?;
            atomic_write(path, new.as_bytes())?;
            clear_ide_caches();
            #[cfg(target_os = "macos")]
            resign_macos(path);
            Ok(true)
        }
    }
}

/// Откатить main.js из копии `.orig`.
fn restore_main_js(path: &Path) -> Result<bool, String> {
    let bak = path.with_extension("js.orig");
    if !bak.exists() {
        return Ok(false);
    }
    let orig = std::fs::read(&bak).map_err(|e| format!("чтение {}: {e}", bak.display()))?;
    atomic_write(path, &orig)?;
    let _ = std::fs::remove_file(&bak);
    clear_ide_caches();
    #[cfg(target_os = "macos")]
    resign_macos(path);
    Ok(true)
}

/// Кэш скомпилированного JS у Electron хранит старую версию main.js - чистим,
/// чтобы заработала пропатченная. Отсутствие папок - не ошибка.
fn clear_ide_caches() {
    let mut bases: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        bases.push(PathBuf::from(appdata).join("Antigravity IDE"));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        bases.push(home.join("Library").join("Application Support").join("Antigravity IDE"));
    }
    #[cfg(target_os = "linux")]
    if let Some(config) = dirs::config_dir() {
        bases.push(config.join("Antigravity IDE"));
    }
    for base in bases {
        let _ = std::fs::remove_dir_all(base.join("CachedData"));
        let _ = std::fs::remove_dir_all(base.join("Code Cache").join("js"));
    }
}

// ─── Оркестрация ─────────────────────────────────────────────────────

/// Наложить патч на все найденные цели. Пока программа запущена - не трогаем.
pub fn apply_all() -> Result<(), String> {
    if app_running() {
        return Err("Antigravity сейчас запущен - закройте его и повторите".into());
    }
    let bins = binary_targets();
    let js = main_js_target();
    if bins.is_empty() && js.is_none() {
        return Err("Файлы Antigravity для патча не найдены".into());
    }
    // Патч идемпотентен: уже наложенный - не ошибка.
    for b in &bins {
        apply_binary(b)?;
    }
    if let Some(js) = js {
        apply_main_js(&js)?;
    }
    Ok(())
}

/// Откатить патч со всех целей.
pub fn restore_all() -> Result<(), String> {
    if app_running() {
        return Err("Antigravity сейчас запущен - закройте его и повторите".into());
    }
    for b in binary_targets() {
        restore_binary(&b)?;
    }
    if let Some(js) = main_js_target() {
        restore_main_js(&js)?;
    }
    Ok(())
}

/// Перед запуском Antigravity: если патч включён в настройках, доложить его на
/// (возможно обновлённые) файлы. Best-effort: ошибки не мешают запуску.
pub fn patch_before_launch_if_enabled() {
    if !crate::settings::antigravity_patch_on(&crate::settings::load()) {
        return;
    }
    if app_running() {
        return; // уже открыт - на лету не патчим
    }
    for b in binary_targets() {
        let _ = apply_binary(&b);
    }
    if let Some(js) = main_js_target() {
        let _ = apply_main_js(&js);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_rename_is_equal_length_and_reversible() {
        assert_eq!(BIN_FROM.len(), BIN_TO.len());
        let mut data = b"xx ineligible yy ineligible_tiers zz".to_vec();
        let orig = data.clone();
        let n = patch_binary_bytes(&mut data);
        assert_eq!(n, 2, "обе строки (вторая - тот же префикс)");
        assert_eq!(data.len(), orig.len(), "длина не меняется");
        assert!(binary_is_patched(&data));
        assert!(!data.windows(BIN_FROM.len()).any(|w| w == BIN_FROM));
        // Откат возвращает байт в байт.
        restore_binary_bytes(&mut data);
        assert_eq!(data, orig);
        assert!(!binary_is_patched(&data));
    }

    #[test]
    fn binary_patch_noop_on_unknown_build() {
        let mut data = b"no gate string here".to_vec();
        assert_eq!(patch_binary_bytes(&mut data), 0);
        assert!(!binary_is_patched(&data));
    }

    #[test]
    fn main_js_gate_patched_and_detected() {
        let src = "a();resetIsTierGCPTos(),this.Ab3$x.isGoogleInternal?block():ok();b();";
        assert!(!main_js_is_patched(src));
        let patched = patch_main_js(src).expect("шаблон найден");
        assert!(patched.contains("resetIsTierGCPTos(),true?block():ok()"));
        assert!(main_js_is_patched(&patched));
        // Повторный патч идемпотентен.
        assert_eq!(patch_main_js(&patched).as_deref(), Some(patched.as_str()));
    }

    #[test]
    fn target_states_tell_patched_waiting_and_unknown_builds() {
        assert_eq!(binary_state(b"x ineligible y"), TargetState::Unpatched);
        assert_eq!(binary_state(b"x inexigible y"), TargetState::Patched);
        assert_eq!(binary_state(b"no gate"), TargetState::Unsupported);
        assert_eq!(main_js_state("resetIsTierGCPTos(),this.a.isGoogleInternal"), TargetState::Unpatched);
        assert_eq!(main_js_state("resetIsTierGCPTos(),true"), TargetState::Patched);
        assert_eq!(main_js_state("function main(){}"), TargetState::Unsupported);
    }

    /// Правка и откат на настоящем файле: кэш состояния идёт за файлом, права
    /// (бит исполнения на macOS) сохраняются.
    #[test]
    fn binary_patch_on_disk_keeps_permissions_and_cache_follows() {
        let dir = std::env::temp_dir().join(format!("clodhelper-ag-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("language_server");
        std::fs::write(&bin, b"head ineligible tail").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(binary_state_of(&bin).unwrap(), TargetState::Unpatched);
        assert!(apply_binary(&bin).unwrap());
        assert_eq!(std::fs::read(&bin).unwrap(), b"head inexigible tail");
        assert_eq!(binary_state_of(&bin).unwrap(), TargetState::Patched);
        assert!(!apply_binary(&bin).unwrap(), "второй раз не трогаем");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&bin).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755, "бит исполнения на месте");
        }
        assert!(restore_binary(&bin).unwrap());
        assert_eq!(std::fs::read(&bin).unwrap(), b"head ineligible tail");
        assert_eq!(binary_state_of(&bin).unwrap(), TargetState::Unpatched);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Копия .orig всегда с текущего файла: после обновления программы откат
    /// возвращает свежий main.js, а не от прошлой версии.
    #[test]
    fn main_js_backup_is_refreshed_from_current_file() {
        let dir = std::env::temp_dir().join(format!("clodhelper-ag-js-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let js = dir.join("main.js");
        let bak = js.with_extension("js.orig");
        std::fs::write(&bak, "старая версия").unwrap();
        let fresh = "v2;resetIsTierGCPTos(),this.q.isGoogleInternal?a():b();";
        std::fs::write(&js, fresh).unwrap();
        assert!(apply_main_js(&js).unwrap());
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), fresh);
        assert!(restore_main_js(&js).unwrap());
        assert_eq!(std::fs::read_to_string(&js).unwrap(), fresh);
        assert!(!bak.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn main_js_noop_when_pattern_absent() {
        assert_eq!(patch_main_js("function main(){ return 1; }"), None);
    }
}
