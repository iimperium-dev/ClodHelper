//! Windows: быстрые нативные запросы вместо PowerShell.
//!
//! Каждый запуск powershell.exe стоит 1-2 секунды (загрузка, проверка
//! антивирусом), а статусы опрашиваются постоянно - интерфейс «грузился»
//! секундами. Здесь то же самое за микро- и миллисекунды:
//!   - TCP-соединения с PID (GetExtendedTcpTable) - статусы «через мост»;
//!   - реестр (winreg): политики Claude и браузеров, правила брандмауэра,
//!     пакеты Store, обработчик ссылок tg://;
//!   - иконки exe в PNG (SHDefExtractIcon + GDI).
//! Действия с правами администратора - тоже без PowerShell: программа
//! запускает сама себя через окно UAC (elevate.rs), запись - COM и winreg.

use std::path::{Path, PathBuf};

use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
use winreg::RegKey;

// ─── TCP-соединения ─────────────────────────────────────────────

/// Установленные TCP-соединения: (PID, удалённый адрес «ip:порт» или
/// «[ipv6]:порт» - как в netstat).
pub fn established_tcp() -> Vec<(u32, String)> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_TCP_STATE_ESTAB,
        TCP_TABLE_OWNER_PID_ALL,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

    let mut out = Vec::new();
    for family in [AF_INET, AF_INET6] {
        // Таблица может вырасти между вызовами - несколько попыток с запасом.
        let mut buf: Vec<u32> = Vec::new();
        let mut size: u32 = 0;
        let mut ok = false;
        for _ in 0..4 {
            buf.resize(size as usize / 4 + 256, 0);
            let mut cap = (buf.len() * 4) as u32;
            // SAFETY: буфер выровнен по u32 и длиной cap байт.
            let rc = unsafe {
                GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut cap, 0, family as u32, TCP_TABLE_OWNER_PID_ALL, 0)
            };
            if rc == 0 {
                ok = true;
                break;
            }
            size = cap;
        }
        if !ok {
            continue;
        }
        let count = buf[0] as usize;
        let estab = MIB_TCP_STATE_ESTAB as u32;
        if family == AF_INET {
            // SAFETY: после dwNumEntries идут count записей таблицы.
            let rows = unsafe {
                std::slice::from_raw_parts(buf.as_ptr().add(1) as *const MIB_TCPROW_OWNER_PID, count)
            };
            for r in rows.iter().filter(|r| r.dwState == estab) {
                let ip = std::net::Ipv4Addr::from(r.dwRemoteAddr.to_ne_bytes());
                out.push((r.dwOwningPid, format!("{ip}:{}", port(r.dwRemotePort))));
            }
        } else {
            // SAFETY: то же для IPv6.
            let rows = unsafe {
                std::slice::from_raw_parts(buf.as_ptr().add(1) as *const MIB_TCP6ROW_OWNER_PID, count)
            };
            for r in rows.iter().filter(|r| r.dwState == estab) {
                let ip = std::net::Ipv6Addr::from(r.ucRemoteAddr);
                out.push((r.dwOwningPid, format!("[{ip}]:{}", port(r.dwRemotePort))));
            }
        }
    }
    out
}

/// Порт в таблице - в сетевом порядке байт в младших 16 битах.
fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

// ─── Реестр ─────────────────────────────────────────────────────

pub use crate::regval::RegValue;

pub fn hklm() -> RegKey {
    RegKey::predef(HKEY_LOCAL_MACHINE)
}

pub fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

/// 64-битное представление - как у PowerShell-скриптов (Registry64).
pub fn open(root: &RegKey, path: &str) -> std::io::Result<RegKey> {
    root.open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
}

/// Значение без раскрытия переменных окружения (как DoNotExpandEnvironmentNames).
pub fn value(root: &RegKey, path: &str, name: &str) -> RegValue {
    use winreg::enums::RegType;
    let Ok(key) = open(root, path) else { return RegValue::Absent };
    let Ok(raw) = key.get_raw_value(name) else { return RegValue::Absent };
    match raw.vtype {
        RegType::REG_SZ => RegValue::Str(utf16_z(&raw.bytes)),
        other => RegValue::Other(format!("{other:?}")),
    }
}

/// Строковое значение (REG_SZ / REG_EXPAND_SZ - как есть) или None.
pub fn string(root: &RegKey, path: &str, name: &str) -> Option<String> {
    open(root, path).ok()?.get_value::<String, _>(name).ok()
}

/// Запись политик в реестр (64-битное представление, как у прежних
/// скриптов): HKLM в программе, `HKCU\<prefix>\…` в тестах.
pub struct HiveStore {
    root: RegKey,
    prefix: String,
}

impl HiveStore {
    pub fn machine() -> Self {
        Self { root: hklm(), prefix: String::new() }
    }

    /// Тесты: все ключи - внутри `prefix` ветки `root`.
    #[cfg(test)]
    pub fn under(root: RegKey, prefix: &str) -> Self {
        Self { root, prefix: prefix.trim_end_matches('\\').to_string() }
    }

    fn path(&self, key: &str) -> String {
        if self.prefix.is_empty() {
            key.to_string()
        } else {
            format!("{}\\{key}", self.prefix)
        }
    }
}

impl crate::regval::RegStore for HiveStore {
    fn read(&self, key: &str, name: &str) -> RegValue {
        value(&self.root, &self.path(key), name)
    }

    fn write_str(&self, key: &str, name: &str, data: &str) -> Result<(), String> {
        use winreg::enums::KEY_ALL_ACCESS;
        let path = self.path(key);
        let (handle, _) = self
            .root
            .create_subkey_with_flags(&path, KEY_ALL_ACCESS | KEY_WOW64_64KEY)
            .map_err(|e| format!("Не удалось открыть ключ реестра {path}: {e}"))?;
        handle
            .set_value(name, &data.to_string())
            .map_err(|e| format!("Не удалось записать значение реестра {path}\\{name}: {e}"))
    }

    fn remove(&self, key: &str, name: &str) -> Result<(), String> {
        use winreg::enums::KEY_SET_VALUE;
        let path = self.path(key);
        let handle = match self.root.open_subkey_with_flags(&path, KEY_SET_VALUE | KEY_WOW64_64KEY) {
            Ok(h) => h,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("Не удалось открыть ключ реестра {path}: {e}")),
        };
        match handle.delete_value(name) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("Не удалось удалить значение реестра {path}\\{name}: {e}"))
            }
            _ => Ok(()),
        }
    }

    fn remove_key_if_empty(&self, key: &str) -> Result<(), String> {
        let path = self.path(key);
        let Ok(handle) = open(&self.root, &path) else { return Ok(()) };
        let info = handle.query_info().map_err(|e| format!("Не удалось прочитать ключ реестра {path}: {e}"))?;
        drop(handle);
        if info.values == 0 && info.sub_keys == 0 {
            match self.root.delete_subkey_with_flags(&path, KEY_WOW64_64KEY) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("Не удалось удалить ключ реестра {path}: {e}"));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn utf16_z(bytes: &[u8]) -> String {
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&w| w != 0)
        .collect();
    String::from_utf16_lossy(&words)
}

// ─── Переменные окружения пользователя ──────────────────────────

/// Хранилище User-переменных окружения (то, что пишут setx и
/// [Environment]::SetEnvironmentVariable(…, 'User')).
const USER_ENV: &str = "Environment";

/// User-переменная как есть: REG_EXPAND_SZ не раскрываем, чтобы при
/// возврате записать то же самое, что было.
pub fn user_env(name: &str) -> Option<String> {
    string(&hkcu(), USER_ENV, name)
}

/// Записать User-переменную (Some) или удалить её (None или пустая строка -
/// как у SetEnvironmentVariable). Тип значения сохраняем: было REG_EXPAND_SZ -
/// так и остаётся, иначе REG_SZ. Новые процессы увидят значение только после
/// broadcast_environment_change().
pub fn set_user_env(name: &str, value: Option<&str>) -> std::io::Result<()> {
    use winreg::enums::{RegType, KEY_SET_VALUE};
    let (key, _) = hkcu().create_subkey_with_flags(USER_ENV, KEY_READ | KEY_SET_VALUE)?;
    let Some(value) = value.filter(|v| !v.is_empty()) else {
        return match key.delete_value(name) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    };
    let vtype = match key.get_raw_value(name) {
        Ok(old) if old.vtype == RegType::REG_EXPAND_SZ => RegType::REG_EXPAND_SZ,
        _ => RegType::REG_SZ,
    };
    let bytes: Vec<u8> = value
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    key.set_raw_value(name, &winreg::RegValue { bytes: bytes.into(), vtype })
}

/// Сообщить, что переменные окружения поменялись (WM_SETTINGCHANGE
/// «Environment»), как это делает SetEnvironmentVariable.
///
/// Сначала рабочему столу Проводника, с ожиданием до секунды: он
/// перечитывает переменные, и всё, что запущено из Пуска, с панели задач и
/// ярлыков после возврата, получает новые значения. Затем всем окнам с
/// коротким ожиданием: сообщение медленное окно получит и так, мы просто не
/// ждём его ответа. SetEnvironmentVariable ждёт каждое окно до секунды и без
/// пропуска зависших - из-за этого стоил 15-20 секунд на переменную.
pub fn broadcast_environment_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, HWND_BROADCAST};
    let class: Vec<u16> = "Progman".encode_utf16().chain(Some(0)).collect();
    // SAFETY: имя класса с нулём на конце; заголовок не важен.
    let desktop = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    if !desktop.is_null() {
        send_environment_change(desktop, 1000);
    }
    send_environment_change(HWND_BROADCAST, 200);
}

/// WM_SETTINGCHANGE «Environment» окну (или всем - HWND_BROADCAST).
/// Зависшие окна пропускаем, остальные ждём не дольше `timeout_ms` на окно.
fn send_environment_change(window: windows_sys::Win32::Foundation::HWND, timeout_ms: u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let area: Vec<u16> = "Environment".encode_utf16().chain(Some(0)).collect();
    let mut answer: usize = 0;
    // SAFETY: lParam - строка с нулём на конце, живая на время вызова.
    unsafe {
        SendMessageTimeoutW(
            window,
            WM_SETTINGCHANGE,
            0,
            area.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            timeout_ms,
            &mut answer,
        )
    };
}

/// Хранилище правил брандмауэра Windows: записи вида
/// «v2.33|Action=Block|Active=TRUE|Dir=Out|…», читаются без прав администратора.
const FIREWALL_RULES: &str =
    r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";

/// Все правила из хранилища брандмауэра: (InstanceID, запись). Правила,
/// поставленные через COM, хранятся под GUID, поэтому свои ищем по группе
/// (EmbedCtxt) и имени в записи. Err - нет доступа к хранилищу.
pub fn firewall_rules() -> Result<Vec<(String, String)>, std::io::Error> {
    use winreg::enums::RegType;
    let key = open(&hklm(), FIREWALL_RULES)?;
    Ok(key
        .enum_values()
        .flatten()
        .filter(|(_, v)| v.vtype == RegType::REG_SZ)
        .map(|(id, v)| (id, utf16_z(&v.bytes)))
        .collect())
}

/// Окно с предупреждением (для режимов без интерфейса, например ярлыка
/// Claude Desktop): заголовок и текст.
pub fn message_box(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (title, text) = (wide(title), wide(text));
    // SAFETY: строки с нулём живут до конца вызова; окна-владельца нет.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND) };
}

/// Официальная ссылка Microsoft на установщик WebView2 Runtime (Evergreen).
pub const WEBVIEW2_DOWNLOAD: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// Ошибка старта - про WebView2: его нет на ПК или он не создал окно.
pub fn is_webview_startup_error(text: &str) -> bool {
    text.to_ascii_lowercase().contains("webview")
}

/// Текст окна, когда WebView2 нет или он сломан.
pub fn webview_missing_text() -> &'static str {
    "Для окна Clod Helper нужен компонент Microsoft Edge WebView2. \
     На этом компьютере его нет или он повреждён.\n\n\
     Установите WebView2 с сайта Microsoft и запустите Clod Helper снова. \
     Если он уже установлен, установка его починит.\n\n\
     Скачать установщик WebView2?"
}

/// Окно вместо молчаливого падения при старте без WebView2: объяснение и
/// кнопка «Да» - открыть официальную загрузку в браузере.
pub fn webview_missing_box() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (title, text) = (wide("Clod Helper"), wide(webview_missing_text()));
    // SAFETY: строки с нулём живут до конца вызова; окна-владельца нет.
    let answer = unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND) };
    if answer == IDYES {
        // explorer открывает ссылку в браузере по умолчанию, без консоли.
        let _ = std::process::Command::new("explorer").arg(WEBVIEW2_DOWNLOAD).spawn();
    }
}

#[cfg(test)]
mod webview_box_tests {
    #[test]
    fn webview_errors_are_recognized_and_text_is_plain() {
        assert!(super::is_webview_startup_error(
            "runtime error: Could not find the webview runtime, make sure it is installed"
        ));
        assert!(super::is_webview_startup_error("failed to create webview: WebView2 error: WindowsError"));
        assert!(!super::is_webview_startup_error("failed to bind tray icon"));
        let t = super::webview_missing_text();
        assert!(!t.contains('\u{2014}') && !t.contains('\u{2013}') && !t.contains('\u{2192}'));
        assert!(super::WEBVIEW2_DOWNLOAD.starts_with("https://go.microsoft.com/"));
    }
}

/// Установленные программы из «Приложений и возможностей» (ключи Uninstall
/// пользователя и машины, включая 32-битные): (имя, DisplayIcon). Системные
/// компоненты и обновления пропускаем.
pub fn uninstall_entries() -> Vec<(String, String)> {
    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    const UNINSTALL_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut out = Vec::new();
    for (root, path) in [(hkcu(), UNINSTALL), (hklm(), UNINSTALL), (hklm(), UNINSTALL_32)] {
        let Ok(list) = open(&root, path) else { continue };
        for sub in list.enum_keys().flatten() {
            let Ok(app) = list.open_subkey(&sub) else { continue };
            if app.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1
                || app.get_value::<String, _>("ParentKeyName").is_ok()
            {
                continue;
            }
            if let (Ok(name), Ok(icon)) = (
                app.get_value::<String, _>("DisplayName"),
                app.get_value::<String, _>("DisplayIcon"),
            ) {
                out.push((name, icon));
            }
        }
    }
    out
}

/// Пакет Store текущего пользователя.
#[derive(Debug, Clone)]
pub struct StorePackage {
    /// PackageFullName: Имя_Версия_Архитектура_Ресурс_Издатель.
    pub full_name: String,
    pub root: PathBuf,
}

impl StorePackage {
    /// PackageFamilyName: Имя_Издатель.
    pub fn family(&self) -> String {
        let parts: Vec<&str> = self.full_name.split('_').collect();
        format!("{}_{}", parts.first().unwrap_or(&""), parts.last().unwrap_or(&""))
    }
}

/// Репозиторий пакетов пользователя в реестре.
const PACKAGE_REPOSITORY: &str =
    r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

/// Установленные пакеты Store с этим именем (новые версии первыми) - из
/// репозитория пакетов пользователя в реестре, без Get-AppxPackage.
/// Пакеты ресурсов (языковые «split», «~» набора) пропускаем: программы в
/// них нет, а при той же версии такой пакет шёл первым по алфавиту.
pub fn store_packages(name: &str) -> Vec<StorePackage> {
    let prefix = format!("{name}_");
    // Отбор по имени - до чтения ключа: открывается только ключ этой
    // программы, а не все сотни пакетов (запуск, иконки, статусы).
    let mut found: Vec<(Vec<u32>, StorePackage)> = packages_where(|full| full.starts_with(&prefix))
        .into_iter()
        .filter_map(|p| {
            let id = crate::store_apps::PackageId::parse(&p.full_name)?;
            id.resource.is_empty().then_some((id.version, p))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Все пакеты из репозитория пользователя (имя и папка), без отбора.
pub fn all_store_packages() -> Vec<StorePackage> {
    packages_where(|_| true)
}

/// Пакеты репозитория пользователя, чьё полное имя подходит.
fn packages_where(keep: impl Fn(&str) -> bool) -> Vec<StorePackage> {
    let Ok(repo) = open(&hkcu(), PACKAGE_REPOSITORY) else {
        return Vec::new();
    };
    repo.enum_keys()
        .flatten()
        .filter(|full_name| keep(full_name))
        .filter_map(|full_name| {
            let root: String = repo.open_subkey(&full_name).ok()?.get_value("PackageRootFolder").ok()?;
            Some(StorePackage { full_name, root: PathBuf::from(root) })
        })
        .collect()
}

/// Строка ресурса пакета («@{Пакет?ms-resource://…}») - как её показывает
/// «Пуск»: на языке Windows. None - ресурса нет.
pub fn indirect_string(source: &str) -> Option<String> {
    use windows_sys::Win32::UI::Shell::SHLoadIndirectString;
    let wide: Vec<u16> = source.encode_utf16().chain(Some(0)).collect();
    let mut buf = vec![0u16; 512];
    // SAFETY: строка с нулём на конце, буфер своей длины; зарезервированный - null.
    let hr = unsafe { SHLoadIndirectString(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, std::ptr::null()) };
    if hr != 0 {
        return None;
    }
    let len = buf.iter().position(|&w| w == 0).unwrap_or(buf.len());
    let text = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Приложение пакета из AppxManifest.xml: (Executable, Id) первого
/// Application, чей exe называется `exe_name`.
pub fn manifest_app(root: &Path, exe_name: &str) -> Option<(String, String)> {
    let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).ok()?;
    manifest_app_in(&xml, exe_name)
}

pub(crate) fn manifest_app_in(xml: &str, exe_name: &str) -> Option<(String, String)> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[start..].split('"').next()?.to_string())
    };
    xml.split("<Application ").skip(1).find_map(|rest| {
        // Пробел впереди - чтобы и первый атрибут искался как « Имя="».
        let tag = format!(" {}", rest.split('>').next()?);
        let tag = tag.as_str();
        let exe = attr(tag, "Executable")?;
        let leaf = exe.rsplit(['\\', '/']).next()?;
        if !leaf.eq_ignore_ascii_case(exe_name) {
            return None;
        }
        Some((exe.clone(), attr(tag, "Id")?))
    })
}

/// Как запустить программу из пакета Store, когда Windows не даёт открыть
/// её exe напрямую («Отказано в доступе», os error 5: у папки пакета в
/// WindowsApps нет общего права на запуск, только для самого пакета).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreLaunch {
    /// Псевдоним запуска (%LOCALAPPDATA%\Microsoft\WindowsApps\имя.exe):
    /// запускает программу пакета и передаёт ей аргументы и переменные.
    pub alias: Option<PathBuf>,
    /// AppUserModelID (Семейство!Id) для активации через shell:AppsFolder -
    /// без аргументов.
    pub aumid: String,
}

/// Пакет Store, в котором лежит `exe`, и как запустить его программу.
pub fn store_launch_for(exe: &Path) -> Option<StoreLaunch> {
    // Корень пакета - ближайшая папка с AppxManifest.xml (exe бывает в app\).
    let root = exe.ancestors().skip(1).take(6).find(|d| d.join("AppxManifest.xml").is_file())?;
    let rel = exe.strip_prefix(root).ok()?.to_string_lossy().to_string();
    let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).ok()?;
    let (id, alias) = manifest_app_by_path(&xml, &rel)?;
    let package = StorePackage { full_name: root.file_name()?.to_string_lossy().to_string(), root: root.to_path_buf() };
    let alias = alias
        .and_then(|a| dirs::data_local_dir().map(|d| d.join("Microsoft").join("WindowsApps").join(a)))
        // Псевдоним - точка повторной обработки, exists() её не открывает.
        .filter(|p| std::fs::symlink_metadata(p).is_ok());
    Some(StoreLaunch { alias, aumid: format!("{}!{id}", package.family()) })
}

/// Приложение манифеста, чей Executable - этот путь внутри пакета: (Id,
/// псевдоним запуска, если объявлен). Слэши и регистр не важны.
pub(crate) fn manifest_app_by_path(xml: &str, rel: &str) -> Option<(String, Option<String>)> {
    let norm = |s: &str| s.replace('/', "\\").trim_start_matches('\\').to_lowercase();
    let want = norm(rel);
    let attr = |tag: &str, name: &str| -> Option<String> {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[start..].split('"').next()?.to_string())
    };
    xml.split("<Application ").skip(1).find_map(|rest| {
        let tag = format!(" {}", rest.split('>').next()?);
        let exe = attr(&tag, "Executable")?;
        if norm(&exe) != want {
            return None;
        }
        let id = attr(&tag, "Id")?;
        let body = rest.split("</Application>").next().unwrap_or(rest);
        // Расширение псевдонима без своего Executable относится к самому
        // приложению; с чужим Executable - не к нему.
        let alias = body.split("windows.appExecutionAlias").skip(1).find_map(|ext| {
            let ext_tag = format!(" {}", ext.split('>').next().unwrap_or(""));
            if attr(&ext_tag, "Executable").is_some_and(|e| norm(&e) != want) {
                return None;
            }
            let after = ext.split("ExecutionAlias ").nth(1)?;
            attr(&format!(" {}", after.split('>').next()?), "Alias")
        });
        Some((id, alias))
    })
}

/// Описание файла из ресурса версии (FileDescription): у Telegram и его
/// копий под другим именем (второй аккаунт) - «Telegram Desktop».
pub fn file_description(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: строка с нулём на конце; буфер нужного размера.
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), std::ptr::null_mut()) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(wide.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    // Значение из блока версии: указатель внутрь `data` и длина.
    let query = |sub: &str| -> Option<(*const u16, usize)> {
        let key: Vec<u16> = sub.encode_utf16().chain(Some(0)).collect();
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len: u32 = 0;
        // SAFETY: data - блок версии от GetFileVersionInfoW, ключ с нулём на конце.
        let ok = unsafe { VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut ptr, &mut len) };
        (ok != 0 && !ptr.is_null() && len > 0).then_some((ptr as *const u16, len as usize))
    };
    // Языки строк файла (пары «язык, кодовая страница»), плюс обычные запасные.
    let mut languages: Vec<(u16, u16)> = Vec::new();
    if let Some((ptr, bytes)) = query(r"\VarFileInfo\Translation") {
        // SAFETY: bytes байт внутри data, по два u16 на пару.
        let words = unsafe { std::slice::from_raw_parts(ptr, bytes / 2) };
        languages.extend(words.chunks_exact(2).map(|w| (w[0], w[1])));
    }
    languages.extend([(0x0409, 0x04B0), (0x0409, 0x04E4), (0x0000, 0x04B0)]);
    languages.into_iter().find_map(|(lang, cp)| {
        let (ptr, chars) = query(&format!(r"\StringFileInfo\{lang:04x}{cp:04x}\FileDescription"))?;
        // SAFETY: chars символов UTF-16 внутри data.
        let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, chars) });
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_string())
    })
}

// ─── Окна ───────────────────────────────────────────────────────

/// Разрешить запускаемой программе вывести своё окно вперёд. Окно, которое
/// пользователь только что нажал, - наше, и право на передний план есть у
/// нас; без передачи Windows может не пустить вперёд уже запущенную
/// программу (только мигнёт её кнопкой на панели задач).
pub fn allow_foreground() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
    // SAFETY: без указателей; отказ (мы не на переднем плане) безвреден.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// Окна верхнего уровня этих процессов, и скрытые тоже: у программы,
/// свёрнутой в трей, главное окно спрятано.
fn top_windows(pids: &[u32]) -> Vec<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};
    struct Ctx<'a> {
        pids: &'a [u32],
        found: Vec<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: lparam - указатель на Ctx, живой на время EnumWindows.
        let ctx = unsafe { &mut *(lparam as *mut Ctx) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if ctx.pids.contains(&pid) {
            ctx.found.push(hwnd);
        }
        1
    }
    let mut ctx = Ctx { pids, found: Vec::new() };
    // SAFETY: колбэк не переживает вызов, Ctx живёт до его конца.
    unsafe { EnumWindows(Some(each), &mut ctx as *mut Ctx as LPARAM) };
    ctx.found
}

/// Попросить программу закрыться так же, как это делает Windows, когда
/// закрывает программы для обновления (Restart Manager): WM_QUERYENDSESSION,
/// затем WM_ENDSESSION с ENDSESSION_CLOSEAPP - всем её окнам, и скрытым.
/// В ответ программа сохраняет состояние целиком: Chrome - сессию со всеми
/// окнами (WM_CLOSE по окнам оставлял в ней только последнее закрытое),
/// Telegram выходит, а не прячется в трей. false - программа отказалась
/// закрываться: ответила FALSE, зависла или не ответила за 3 секунды
/// (спрашивает человека о несохранённом).
pub fn end_session(pids: &[u32]) -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_TIMEOUT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, ENDSESSION_CLOSEAPP, SMTO_ABORTIFHUNG, WM_ENDSESSION, WM_QUERYENDSESSION,
    };
    let windows = top_windows(pids);
    for &window in &windows {
        let mut answer: usize = 1;
        // SAFETY: сообщение без указателей; зависшее окно - отказ без ожидания.
        let sent = unsafe {
            SendMessageTimeoutW(
                window,
                WM_QUERYENDSESSION,
                0,
                ENDSESSION_CLOSEAPP as isize,
                SMTO_ABORTIFHUNG,
                3000,
                &mut answer,
            )
        };
        // Окно, исчезнувшее после перечисления, - не отказ.
        let refused = if sent == 0 {
            // SAFETY: просто код ошибки этого потока.
            let error = unsafe { GetLastError() };
            error == ERROR_TIMEOUT
        } else {
            answer == 0
        };
        if refused {
            return false;
        }
    }
    for &window in &windows {
        let mut answer: usize = 0;
        // SAFETY: как выше; окно, чей процесс уже вышел, - просто ошибка.
        unsafe {
            SendMessageTimeoutW(
                window,
                WM_ENDSESSION,
                1,
                ENDSESSION_CLOSEAPP as isize,
                SMTO_ABORTIFHUNG,
                5000,
                &mut answer,
            )
        };
    }
    true
}

// ─── Иконки ─────────────────────────────────────────────────────

/// Иконка exe размером `size`×`size` в PNG (RGBA) - из ресурсов файла, без
/// PowerShell. None - у файла нет своей иконки.
pub fn exe_icon_png(path: &str, size: u32) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::Shell::SHDefExtractIconW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let mut icon: HICON = std::ptr::null_mut();
    // SAFETY: строка с нулём на конце; нужна только большая иконка.
    let hr = unsafe { SHDefExtractIconW(wide.as_ptr(), 0, 0, &mut icon, std::ptr::null_mut(), size) };
    if hr != 0 || icon.is_null() {
        return None;
    }
    let mut info = ICONINFO::default();
    // SAFETY: icon - действительная иконка; битмапы освобождаются ниже.
    let pixels = unsafe {
        let got = if GetIconInfo(icon, &mut info) != 0 && !info.hbmColor.is_null() {
            let mut bm: BITMAP = std::mem::zeroed();
            GetObjectW(info.hbmColor, std::mem::size_of::<BITMAP>() as i32, (&mut bm as *mut BITMAP).cast());
            let (w, h) = (bm.bmWidth, bm.bmHeight);
            let read = |hbm, buf: &mut Vec<u8>| {
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // сверху вниз
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                };
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                let lines = GetDIBits(dc, hbm, 0, h as u32, buf.as_mut_ptr().cast(), &mut bmi, DIB_RGB_COLORS);
                DeleteDC(dc);
                lines == h
            };
            let mut color = vec![0u8; (w * h * 4).max(0) as usize];
            if w > 0 && h > 0 && read(info.hbmColor, &mut color) {
                // Старые иконки без альфа-канала: прозрачность - из маски.
                if color.chunks_exact(4).all(|p| p[3] == 0) {
                    let mut mask = vec![0u8; color.len()];
                    if !info.hbmMask.is_null() && read(info.hbmMask, &mut mask) {
                        for (c, m) in color.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                            c[3] = if m[0] == 0 { 255 } else { 0 };
                        }
                    } else {
                        color.chunks_exact_mut(4).for_each(|c| c[3] = 255);
                    }
                }
                Some((w as u32, h as u32, color))
            } else {
                None
            }
        } else {
            None
        };
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask);
        }
        DestroyIcon(icon);
        got
    };
    let (w, h, mut bgra) = pixels?;
    bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2)); // BGRA → RGBA
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&bgra).ok()?;
    }
    Some(png_bytes)
}

// ─── Текст ──────────────────────────────────────────────────────

/// Строка в системной ANSI-кодировке (старые поля ярлыков) → Unicode.
pub fn ansi_to_string(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).to_string();
    }
    let mut wide = vec![0u16; bytes.len() * 2];
    // SAFETY: длины переданы явно, буфер с запасом.
    let n = unsafe {
        MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), bytes.len() as i32, wide.as_mut_ptr(), wide.len() as i32)
    };
    String::from_utf16_lossy(&wide[..n.max(0) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_network_order() {
        // Порт 8890 (0x22BA) лежит в памяти сетевым порядком: байты 0x22, 0xBA.
        assert_eq!(port(u32::from(u16::from_ne_bytes([0x22, 0xBA]))), 8890);
    }

    #[test]
    fn manifest_app_by_path_finds_id_and_own_alias() {
        // Сокращённый манифест ChatGPT Codex из Store (26.1117).
        let xml = r#"<Applications>
  <Application Id="App" Executable="app/ChatGPT.exe" EntryPoint="Windows.FullTrustApplication">
    <Extensions>
      <uap3:Extension Category="windows.appExecutionAlias">
        <uap3:AppExecutionAlias>
          <desktop:ExecutionAlias Alias="chatgpt-desktop.exe" />
        </uap3:AppExecutionAlias>
      </uap3:Extension>
    </Extensions>
  </Application>
  <Application Id="CodexCoreCommandRunner" Executable="app/resources/codex-command-runner.exe" EntryPoint="Windows.FullTrustApplication">
    <Extensions>
      <uap3:Extension Category="windows.appExecutionAlias" Executable="app/resources/codex-command-runner.exe" EntryPoint="Windows.FullTrustApplication">
        <uap3:AppExecutionAlias><desktop:ExecutionAlias Alias="codex-core-command-runner.exe" /></uap3:AppExecutionAlias>
      </uap3:Extension>
    </Extensions>
  </Application>
  <Application Id="Tg" Executable="Telegram.exe" EntryPoint="Windows.FullTrustApplication"></Application>
</Applications>"#;
        assert_eq!(
            manifest_app_by_path(xml, "app\\ChatGPT.exe"),
            Some(("App".into(), Some("chatgpt-desktop.exe".into())))
        );
        assert_eq!(
            manifest_app_by_path(xml, "APP\\resources\\codex-command-runner.exe"),
            Some(("CodexCoreCommandRunner".into(), Some("codex-core-command-runner.exe".into())))
        );
        // Без псевдонима - только Id (запуск активацией пакета).
        assert_eq!(manifest_app_by_path(xml, "Telegram.exe"), Some(("Tg".into(), None)));
        assert_eq!(manifest_app_by_path(xml, "app\\other.exe"), None);
    }

    #[test]
    fn store_launch_for_reads_real_package_folder() {
        let dir = std::env::temp_dir().join(format!("clod-store-launch-{}", std::process::id()));
        let root = dir.join("OpenAI.Codex_26.1117.4957.0_x64__2p2nqsd0c76g0");
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(
            root.join("AppxManifest.xml"),
            r#"<Application Id="App" Executable="app\ChatGPT.exe"></Application>"#,
        )
        .unwrap();
        let exe = root.join("app").join("ChatGPT.exe");
        let got = store_launch_for(&exe).unwrap();
        assert_eq!(got.aumid, "OpenAI.Codex_2p2nqsd0c76g0!App");
        assert_eq!(got.alias, None);
        // Не из пакета - нечего предложить.
        assert_eq!(store_launch_for(&dir.join("x.exe")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_family_and_manifest_app() {
        let p = StorePackage {
            full_name: "AnthropicPBC.Claude_2.42304.0.0_x64__fnn82j28hfe8t".into(),
            root: PathBuf::new(),
        };
        assert_eq!(p.family(), "AnthropicPBC.Claude_fnn82j28hfe8t");
        let xml = r#"<Package><Applications>
            <Application Id="Helper" Executable="app\helper.exe" EntryPoint="x"/>
            <Application Id="Claude" Executable="app\Claude.exe" EntryPoint="Windows.FullTrustApplication">
            </Application></Applications></Package>"#;
        assert_eq!(manifest_app_in(xml, "claude.exe"), Some(("app\\Claude.exe".into(), "Claude".into())));
        assert_eq!(manifest_app_in(xml, "ChatGPT.exe"), None);
    }

    /// Живая проверка: cargo test live_win -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_win() {
        let t = std::time::Instant::now();
        let conns = established_tcp();
        println!("tcp: {} соединений за {:?}", conns.len(), t.elapsed());
        println!("claude: {:?}", store_packages("AnthropicPBC.Claude"));
        let t = std::time::Instant::now();
        let rules = firewall_rules().map(|r| r.len());
        println!("firewall: {rules:?} правил за {:?}", t.elapsed());
        let t = std::time::Instant::now();
        let png = exe_icon_png("C:\\Windows\\explorer.exe", 64);
        println!("icon: {:?} байт за {:?}", png.as_ref().map(Vec::len), t.elapsed());
    }
}

/// Светлая ли панель задач Windows (Параметры - Цвета - режим Windows).
/// SystemUsesLightTheme = 1 - светлая. Нет значения - считаем тёмной.
pub fn taskbar_is_light() -> bool {
    open(&hkcu(), r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .ok()
        .and_then(|k| k.get_value::<u32, _>("SystemUsesLightTheme").ok())
        .is_some_and(|v| v == 1)
}
