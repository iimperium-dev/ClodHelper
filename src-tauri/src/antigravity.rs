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
    #[cfg(target_os = "windows")]
    {
        exe.parent().map(|p| p.to_path_buf())
    }
    #[cfg(not(target_os = "windows"))]
    {
        // find_app возвращает путь к .app
        Some(exe)
    }
}

/// Go-бинарники клиента внутри установки + отдельный CLI agy.
fn binary_targets() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(root) = app_root() {
        #[cfg(target_os = "windows")]
        let ls = root.join("resources").join("bin").join("language_server.exe");
        #[cfg(not(target_os = "windows"))]
        let ls = root.join("Contents").join("Resources").join("bin").join("language_server");
        if ls.is_file() {
            out.push(ls);
        }
    }
    // Отдельный CLI agy (ставится в домашние каталоги инструментом Antigravity).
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
            for name in ["agy", "agy.exe", "language_server", "language_server.exe"] {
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
    #[cfg(target_os = "windows")]
    let p = root.join("resources").join("app").join("out").join("main.js");
    #[cfg(not(target_os = "windows"))]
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
    /// Все найденные цели уже пропатчены.
    pub patched: bool,
    /// Программа сейчас запущена (патч нельзя наложить, пока она открыта).
    pub running: bool,
}

/// Antigravity сейчас запущен (главный процесс или его Go-помощник)?
pub fn app_running() -> bool {
    let want = ["antigravity", "language_server"];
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
    let mut all_patched = has_targets;
    for b in &bins {
        match std::fs::read(b) {
            Ok(data) if binary_is_patched(&data) => {}
            _ => all_patched = false,
        }
    }
    if let Some(ref j) = js {
        match std::fs::read_to_string(j) {
            Ok(t) if main_js_is_patched(&t) => {}
            _ => all_patched = false,
        }
    }
    PatchStatus {
        installed: crate::apps::find_antigravity_exe().is_some(),
        enabled,
        has_targets,
        patched: has_targets && all_patched,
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
#[cfg(not(target_os = "windows"))]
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
    let mut data = std::fs::read(path).map_err(|e| format!("чтение {}: {e}", path.display()))?;
    if binary_is_patched(&data) {
        return Ok(false);
    }
    if patch_binary_bytes(&mut data) == 0 {
        // Строки нет - сборка неизвестна, молча не трогаем.
        return Ok(false);
    }
    atomic_write(path, &data)?;
    #[cfg(not(target_os = "windows"))]
    resign_macos(path);
    Ok(true)
}

/// Откатить один бинарник. Возвращает true - изменили.
fn restore_binary(path: &Path) -> Result<bool, String> {
    let mut data = std::fs::read(path).map_err(|e| format!("чтение {}: {e}", path.display()))?;
    if !binary_is_patched(&data) {
        return Ok(false);
    }
    restore_binary_bytes(&mut data);
    atomic_write(path, &data)?;
    #[cfg(not(target_os = "windows"))]
    resign_macos(path);
    Ok(true)
}

/// Пропатчить main.js IDE с сохранением копии `.orig`.
fn apply_main_js(path: &Path) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("чтение {}: {e}", path.display()))?;
    match patch_main_js(&text) {
        None => Ok(false), // шаблон не найден - сборку не трогаем
        Some(new) if new == text => Ok(false),
        Some(new) => {
            let bak = path.with_extension("js.orig");
            if !bak.exists() {
                std::fs::copy(path, &bak).map_err(|e| format!("копия {}: {e}", bak.display()))?;
            }
            atomic_write(path, new.as_bytes())?;
            clear_ide_caches();
            #[cfg(not(target_os = "windows"))]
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
    #[cfg(not(target_os = "windows"))]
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
    #[cfg(not(target_os = "windows"))]
    if let Some(home) = dirs::home_dir() {
        bases.push(home.join("Library").join("Application Support").join("Antigravity IDE"));
    }
    for base in bases {
        let _ = std::fs::remove_dir_all(base.join("CachedData"));
        let _ = std::fs::remove_dir_all(base.join("Code Cache").join("js"));
    }
}

// ─── Оркестрация ─────────────────────────────────────────────────────

/// Наложить патч на все найденные цели. Пока программа запущена - не трогаем.
pub fn apply_all() -> Result<PatchStatus, String> {
    if app_running() {
        return Err("Antigravity сейчас запущен - закройте его и повторите".into());
    }
    let mut touched = 0usize;
    for b in binary_targets() {
        if apply_binary(&b)? {
            touched += 1;
        }
    }
    if let Some(js) = main_js_target() {
        if apply_main_js(&js)? {
            touched += 1;
        }
    }
    let st = status();
    if st.has_targets {
        let _ = touched; // патч идемпотентен: уже наложенный не ошибка
        Ok(st)
    } else {
        Err("Файлы Antigravity для патча не найдены".into())
    }
}

/// Откатить патч со всех целей.
pub fn restore_all() -> Result<PatchStatus, String> {
    if app_running() {
        return Err("Antigravity сейчас запущен - закройте его и повторите".into());
    }
    for b in binary_targets() {
        let _ = restore_binary(&b)?;
    }
    if let Some(js) = main_js_target() {
        let _ = restore_main_js(&js)?;
    }
    Ok(status())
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
    fn main_js_noop_when_pattern_absent() {
        assert_eq!(patch_main_js("function main(){ return 1; }"), None);
    }
}
