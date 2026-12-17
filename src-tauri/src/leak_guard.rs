//! «Защита от утечек»: брандмауэр запрещает прямой выход к сетям Claude
//! (Anthropic) и Telegram. Мост ходит к ним через прокси и не задет;
//! программа, пошедшая мимо моста, получает отказ вместо утечки IP.
//!   - macOS: pf, правила в своём якоре (resources/leak-guard.sh), служба
//!     возвращает их после перезагрузки; одно системное окно пароля.
//!   - Windows: исходящие правила брандмауэра Windows в своей группе -
//!     постоянные сами по себе; одно окно UAC, правила ставит сама программа
//!     с правами администратора через COM брандмауэра (elevate.rs).

use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
pub(crate) const SCRIPT: &str = include_str!("../resources/leak-guard.sh");

/// Сервисы, которые умеет закрывать защита. Codex - только на Windows: у
/// OpenAI нет своих сетей, его защита - запрет UDP для exe (WebRTC), а pf на
/// macOS не различает программы.
#[cfg(target_os = "windows")]
pub const SERVICES: &[&str] = &["claude", "telegram", "codex"];
#[cfg(not(target_os = "windows"))]
pub const SERVICES: &[&str] = &["claude", "telegram"];

/// Сервисы, у которых есть свои сети (одинаковы в pf и брандмауэре Windows).
#[cfg(test)]
const NET_SERVICES: [&str; 2] = ["claude", "telegram"];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LeakGuardStatus {
    pub enabled: bool,
    /// "claude", "telegram" или "claude,telegram".
    #[serde(default)]
    pub services: String,
    #[serde(default)]
    pub auto_restore: bool,
    /// Живая проверка: прямое соединение с Anthropic действительно отклонено.
    #[serde(default)]
    pub verified: Option<bool>,
    /// Windows: у каких сервисов ("claude", "codex" через запятую) запрет UDP
    /// (WebRTC) стоит на прежний exe - приложение обновилось из Store.
    #[serde(default)]
    pub stale: String,
}

#[derive(Deserialize)]
#[cfg_attr(target_os = "linux", allow(dead_code))]
struct ScriptResult {
    ok: bool,
    status: Option<LeakGuardStatus>,
    error: Option<String>,
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn parse(payload: &str) -> Result<LeakGuardStatus, String> {
    let r: ScriptResult = serde_json::from_str(payload.trim())
        .map_err(|e| format!("Некорректный ответ защиты от утечек: {e}"))?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "Защита от утечек: ошибка".into()));
    }
    r.status.ok_or_else(|| "Защита от утечек: нет состояния".into())
}

/// Список сервисов в каноничном виде ("claude,telegram"); пустой - снять защиту.
pub fn normalize(services: &[String]) -> Result<String, String> {
    let mut out = Vec::new();
    for &s in SERVICES {
        if services.iter().any(|x| x == s) {
            out.push(s);
        }
    }
    if services.iter().any(|x| !SERVICES.contains(&x.as_str())) {
        return Err("Неизвестный сервис".into());
    }
    Ok(out.join(","))
}

/// Текущий список с добавленным (on) или убранным сервисом - для «Подключить»
/// у Claude/Telegram и переключателя в окне приложения.
pub fn with_service(current: &LeakGuardStatus, service: &str, on: bool) -> Result<String, String> {
    let mut list: Vec<String> = if current.enabled {
        current.services.split(',').filter(|x| !x.is_empty()).map(String::from).collect()
    } else {
        Vec::new()
    };
    list.retain(|x| x != service);
    if on {
        list.push(service.to_string());
    }
    normalize(&list)
}

/// Фрагмент shell для root: включить защиту для `services` (проверенного
/// normalize). Вывод глушится - его вставляют в чужую root-команду (окно
/// пароля Claude), где stdout занят своим JSON.
#[cfg(target_os = "macos")]
pub fn shell_enable(services: &str) -> String {
    use base64::Engine;
    let enc = base64::engine::general_purpose::STANDARD.encode(SCRIPT);
    format!(
        "/bin/mkdir -p '{dir}' && /usr/sbin/chown root:wheel '{dir}' && /bin/chmod 755 '{dir}' && \
         /bin/echo {enc} | /usr/bin/base64 -D > '{dir}/leak-guard.sh'; \
         /bin/echo {enc} | /usr/bin/base64 -D | /bin/sh -s -- Enable {services} >/dev/null 2>&1",
        dir = "/Library/Application Support/ClodHelper",
    )
}

/// Действительно ли прямой выход к Anthropic закрыт: pf отвечает отказом
/// (block return) мгновенно, брандмауэр Windows - запретом доступа (WSAEACCES),
/// без защиты - соединение устанавливается.
pub fn probe_claude_blocked() -> Option<bool> {
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;
    let addr: SocketAddr = "160.79.104.10:443".parse().ok()?;
    probe_verdict(TcpStream::connect_timeout(&addr, Duration::from_secs(4)).map(|_| ()))
}

fn probe_verdict(connect: std::io::Result<()>) -> Option<bool> {
    use std::io::ErrorKind;
    match connect {
        Ok(()) => Some(false),
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::PermissionDenied) => Some(true),
        // Таймаут/нет сети - по этой проверке не понять.
        Err(_) => None,
    }
}

/// Живая проверка - только когда защита закрывает Claude.
fn probed(mut st: LeakGuardStatus) -> LeakGuardStatus {
    if st.enabled && st.services.split(',').any(|s| s == "claude") {
        st.verified = probe_claude_blocked();
    }
    st
}

/// Не верим выводу привилегированного процесса: состояние перечитано, а для
/// Claude ещё и проверено вживую.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn confirm(services: &str, real: LeakGuardStatus) -> Result<LeakGuardStatus, String> {
    if services.is_empty() {
        return if real.enabled {
            Err("Не удалось снять защиту от утечек".into())
        } else {
            Ok(real)
        };
    }
    if !real.enabled || real.services != services {
        return Err("Не удалось подтвердить правила брандмауэра".into());
    }
    if real.verified == Some(false) {
        return Err(if cfg!(target_os = "windows") {
            "Правила добавлены, но прямое соединение с Claude не блокируется - проверьте, что брандмауэр Windows включён".into()
        } else {
            "Не удалось подтвердить правила брандмауэра".into()
        });
    }
    Ok(real)
}

/// Состояние защиты с живой проверкой для Claude (и, на Windows, с
/// проверкой, что запрет UDP стоит на нынешние exe).
pub fn status() -> Result<LeakGuardStatus, String> {
    let st = status_raw()?;
    #[cfg(target_os = "windows")]
    let st = with_stale(st);
    Ok(probed(st))
}

/// Закрыт ли прямой выход для сервиса - по правилам, без живой проверки
/// (для частых опросов статуса приложений).
pub fn guards(service: &str) -> bool {
    status_raw().is_ok_and(|st| covers(&st, service))
}

/// Сервисы, которым защита закрывает прямой выход, - по правилам, без живой
/// проверки. Err - правила не прочитались (тогда не знаем, закрыт ли кто).
pub fn guarded_services() -> Result<Vec<String>, String> {
    let st = status_raw()?;
    Ok(if st.enabled {
        st.services.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()
    } else {
        Vec::new()
    })
}

fn covers(st: &LeakGuardStatus, service: &str) -> bool {
    st.enabled && st.services.split(',').any(|s| s == service)
}

/// Включить защиту для сервиса, не трогая остальные. Уже включена - прав не
/// просит.
pub fn add(service: &str) -> Result<(), String> {
    let cur = status_raw()?;
    if covers(&cur, service) {
        return Ok(());
    }
    set(&with_service(&cur, service, true)?).map(|_| ())
}

/// Снять защиту с одного сервиса, оставив остальные (приложение убрали из
/// списка). Не закрыт - прав не просит.
pub fn release(service: &str) -> Result<(), String> {
    let cur = status_raw()?;
    if !covers(&cur, service) {
        return Ok(());
    }
    set(&with_service(&cur, service, false)?).map(|_| ())
}

/// Linux: защиты пока нет (правила nftables требуют root и своей службы) -
/// интерфейс её не показывает, состояние - «выключена».
#[cfg(target_os = "linux")]
fn status_raw() -> Result<LeakGuardStatus, String> {
    Ok(LeakGuardStatus::default())
}

#[cfg(target_os = "linux")]
pub fn set(services: &str) -> Result<LeakGuardStatus, String> {
    if services.is_empty() {
        return Ok(LeakGuardStatus::default());
    }
    Err("Защита от утечек на Linux пока недоступна".into())
}

#[cfg(target_os = "macos")]
fn status_raw() -> Result<LeakGuardStatus, String> {
    use std::io::Write;
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-s", "--", "Status"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Защита от утечек: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(SCRIPT.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| format!("Защита от утечек: {e}"))?;
    parse(&String::from_utf8_lossy(&out.stdout))
}

/// Включить для `services` ("claude,telegram") или снять (пустая строка).
/// Enable кладёт копию скрипта в root-папку - её запускает служба после
/// перезагрузки; пользовательский процесс подменить её не может.
#[cfg(target_os = "macos")]
pub fn set(services: &str) -> Result<LeakGuardStatus, String> {
    use base64::Engine;
    let enc = base64::engine::general_purpose::STANDARD.encode(SCRIPT);
    let shell = if services.is_empty() {
        format!("/bin/echo {enc} | /usr/bin/base64 -D | /bin/sh -s -- Disable; exit 0")
    } else {
        // services уже проверен normalize(): только claude/telegram и запятая.
        format!("{}; /bin/sh '/Library/Application Support/ClodHelper/leak-guard.sh' Status; exit 0", shell_enable(services))
    };
    let apple = format!(
        "do shell script \"{shell}\" with prompt \"Clod Helper меняет защиту от утечек в брандмауэре.\" with administrator privileges"
    );
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &apple])
        .output()
        .map_err(|e| format!("Не удалось запросить права администратора: {e}"))?;
    if String::from_utf8_lossy(&out.stderr).contains("-128") {
        return Err("Запрос пароля отменён".into());
    }
    parse(&String::from_utf8_lossy(&out.stdout))?;
    confirm(services, status()?)
}

/// Группа правил защиты в брандмауэре Windows. Группу «ClodHelper» целиком
/// снимает прежний killswitch, смешивать их нельзя.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const GROUP: &str = "ClodHelper LeakGuard";

/// Сети сервисов (официальные диапазоны; IPv4 и IPv6) - те же, что в
/// leak-guard.sh для pf на macOS. У OpenAI нет своих сетей (общие облачные
/// адреса) - у Codex только запрет UDP.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn nets(service: &str) -> &'static [&'static str] {
    match service {
        "claude" => &["160.79.104.0/21", "2607:6bc0::/48"],
        "telegram" => &[
            "149.154.160.0/20",
            "91.108.0.0/16",
            "91.105.192.0/23",
            "95.161.64.0/20",
            "185.76.151.0/24",
            "2001:b28:f23d::/48",
            "2001:b28:f23f::/48",
            "2001:67c:4e8::/48",
            "2a0a:f280::/32",
        ],
        _ => &[],
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn label(service: &str) -> &'static str {
    match service {
        "claude" => "Claude",
        "telegram" => "Telegram",
        "codex" => "Codex",
        _ => "",
    }
}

/// Отображаемые имена правил - те же, что ставил прежний leak-guard.ps1.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn net_title(service: &str) -> String {
    format!("Clod Helper: защита от утечек ({})", label(service))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn udp_title(service: &str) -> String {
    format!("Clod Helper: защита от утечек ({}, WebRTC)", label(service))
}

/// Имя (InstanceID) правила у прежнего скрипта PowerShell
/// (New-NetFirewallRule -Name). Правила из COM хранятся под GUID.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn rule_name(service: &str) -> String {
    format!("ClodHelper-LeakGuard-{service}")
}

/// Правило из хранилища брандмауэра («v2.33|Action=Block|Active=TRUE|Dir=Out|…»)
/// действует: включено, исходящее, «Блокировать».
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn rule_blocks(rule: &str) -> bool {
    let fields: Vec<&str> = rule.split('|').collect();
    ["Action=Block", "Active=TRUE", "Dir=Out"].iter().all(|f| fields.contains(f))
}

/// Сколько exe одного сервиса закрываем (текущая версия и ещё запущенная старая).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MAX_PROGRAMS: usize = 4;

/// Правило из записи хранилища брандмауэра (поля Name, EmbedCtxt, App).
#[cfg(any(target_os = "windows", test))]
fn store_rule(id: &str, data: &str) -> crate::fwrule::FwRule {
    let field = |key: &str| data.split('|').find_map(|f| f.strip_prefix(key)).map(str::to_string);
    crate::fwrule::FwRule {
        id: id.to_string(),
        name: field("Name=").unwrap_or_default(),
        group: field("EmbedCtxt=").unwrap_or_default(),
        active_block: rule_blocks(data),
        app: field("App="),
    }
}

/// Своё ли правило защиты: (сервис, запрет UDP). Правила прежнего скрипта
/// узнаём по InstanceID, новые (COM) - по группе и имени.
#[cfg(any(target_os = "windows", test))]
fn classify(rule: &crate::fwrule::FwRule) -> Option<(&'static str, bool)> {
    for &service in ALL_SERVICES {
        let id = rule_name(service);
        if rule.id == id {
            return Some((service, false));
        }
        let udp = rule.id.strip_prefix(&id).and_then(|rest| rest.strip_prefix("-udp-"));
        if udp.is_some_and(|i| !i.is_empty() && i.chars().all(|c| c.is_ascii_digit())) {
            return Some((service, true));
        }
    }
    if rule.group != GROUP {
        return None;
    }
    ALL_SERVICES.iter().find_map(|&service| {
        if rule.name == net_title(service) {
            Some((service, false))
        } else if rule.name == udp_title(service) {
            Some((service, true))
        } else {
            None
        }
    })
}

/// Все сервисы, которые знает защита на Windows (тесты - на любой ОС).
#[cfg(any(target_os = "windows", test))]
const ALL_SERVICES: &[&str] = &["claude", "telegram", "codex"];

/// Сервисы под защитой (в каноничном порядке): сервис с сетями - по
/// действующему правилу сетей, Codex - по действующему правилу «без UDP».
#[cfg(any(target_os = "windows", test))]
fn services_on(rules: &[crate::fwrule::FwRule]) -> String {
    let mut on = Vec::new();
    for &service in ALL_SERVICES {
        let udp = nets(service).is_empty();
        if rules.iter().any(|r| r.active_block && classify(r) == Some((service, udp))) {
            on.push(service);
        }
    }
    on.join(",")
}

/// Устарел ли запрет UDP: сервис защищён, его exe известен, но ни одно
/// действующее правило «без UDP» не стоит на этот exe (обновился из Store
/// или защиту включили, когда приложения ещё не было).
#[cfg(any(target_os = "windows", test))]
fn udp_stale(on: &[&str], programs: &[(&str, String)], rules: &[crate::fwrule::FwRule]) -> String {
    let mut out: Vec<&str> = Vec::new();
    for (service, exe) in programs {
        let covered = rules.iter().any(|r| {
            r.active_block
                && classify(r) == Some((*service, true))
                && r.app.as_deref().is_some_and(|app| app.eq_ignore_ascii_case(exe))
        });
        if on.contains(service) && !covered && !out.contains(service) {
            out.push(service);
        }
    }
    out.join(",")
}

/// Пути exe сервиса для запрета UDP: только существующие .exe с полным
/// путём, без повторов (регистр не важен), не больше MAX_PROGRAMS.
#[cfg(any(target_os = "windows", test))]
fn service_programs(service: &str, programs: &[(String, String)], exists: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (s, path) in programs {
        let p = std::path::Path::new(path);
        let exe = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if s != service || !p.has_root() || !exe || !exists(path) {
            continue;
        }
        if !out.iter().any(|o| o.eq_ignore_ascii_case(path)) {
            out.push(path.clone());
        }
    }
    out.truncate(MAX_PROGRAMS);
    out
}

/// Какие правила поставить для `list` ("claude,telegram") и какой набор
/// сервисов должен получиться - как Enable-LeakGuard прежнего скрипта.
#[cfg(any(target_os = "windows", test))]
fn plan(
    list: &str,
    programs: &[(String, String)],
    exists: &dyn Fn(&str) -> bool,
) -> Result<(Vec<crate::fwrule::NewRule>, String), String> {
    let wanted: Vec<&str> = list.split(',').filter(|s| !s.is_empty()).collect();
    if wanted.is_empty() || wanted.iter().any(|w| !ALL_SERVICES.contains(w)) {
        return Err("Не выбраны сервисы для защиты.".into());
    }
    // Сервису без сетей (Codex) нужен exe - проверяем до того, как снять правила.
    for service in &wanted {
        if nets(service).is_empty() && service_programs(service, programs, exists).is_empty() {
            return Err(format!("{} не найден на этом компьютере.", label(service)));
        }
    }
    let mut rules = Vec::new();
    let mut expected = Vec::new();
    for &service in ALL_SERVICES.iter().filter(|s| wanted.contains(s)) {
        if !nets(service).is_empty() {
            rules.push(crate::fwrule::NewRule {
                name: net_title(service),
                description: "Запрещает прямой выход к сетям сервиса мимо прокси Clod Helper.".into(),
                group: GROUP.into(),
                remote: Some(nets(service).join(",")),
                udp: false,
                app: None,
            });
        }
        for program in service_programs(service, programs, exists) {
            rules.push(crate::fwrule::NewRule {
                name: udp_title(service),
                description: "Запрещает приложению UDP мимо прокси Clod Helper: WebRTC не раскроет настоящий IP."
                    .into(),
                group: GROUP.into(),
                remote: None,
                udp: true,
                app: Some(program),
            });
        }
        expected.push(service);
    }
    Ok((rules, expected.join(",")))
}

/// Текущие exe Claude Desktop и Codex, которым нужен запрет UDP.
#[cfg(target_os = "windows")]
fn programs() -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some(i) = crate::claude_desktop::detect() {
        out.push(("claude", i.exe_path));
    }
    if let Some(exe) = crate::apps::codex_main_exe() {
        out.push(("codex", exe.to_string_lossy().to_string()));
    }
    out
}

/// Пути exe для elevated-операции (политика Claude «Подключить» включает
/// защиту в том же окне UAC).
#[cfg(target_os = "windows")]
pub fn program_list() -> Vec<(String, String)> {
    programs().into_iter().map(|(s, p)| (s.to_string(), p)).collect()
}

/// Свои правила: из хранилища брандмауэра в реестре (читается без прав,
/// за миллисекунды); хранилище закрыто - спросим сам брандмауэр (COM).
#[cfg(target_os = "windows")]
fn guard_rules() -> Result<Vec<crate::fwrule::FwRule>, String> {
    match crate::win::firewall_rules() {
        Ok(all) => Ok(all
            .iter()
            .filter(|(id, data)| id.starts_with("ClodHelper-LeakGuard-") || data.contains(&format!("|EmbedCtxt={GROUP}|")))
            .map(|(id, data)| store_rule(id, data))
            .collect()),
        Err(_) => crate::wincom::group_rules(GROUP).map_err(|e| format!("Защита от утечек: {e}")),
    }
}

#[cfg(target_os = "windows")]
fn status_raw() -> Result<LeakGuardStatus, String> {
    let services = services_on(&guard_rules()?);
    Ok(LeakGuardStatus {
        enabled: !services.is_empty(),
        auto_restore: !services.is_empty(),
        services,
        verified: None,
        stale: String::new(),
    })
}

/// Состояние с проверкой, стоит ли запрет UDP на нынешние exe (дороже
/// status_raw: ищет установленные приложения).
#[cfg(target_os = "windows")]
fn with_stale(mut st: LeakGuardStatus) -> LeakGuardStatus {
    let on: Vec<&str> = st.services.split(',').filter(|s| !s.is_empty()).collect();
    let rules = guard_rules().unwrap_or_default();
    st.stale = udp_stale(&on, &programs(), &rules);
    st
}

/// Приложение обновилось из Store, а запрет UDP стоит на прежний exe -
/// переставить правила (одно окно UAC). Перед запуском Claude Desktop и
/// Codex; сбой или отказ в UAC запуск не останавливает.
#[cfg(target_os = "windows")]
pub fn refresh_if_stale(service: &str) {
    let Ok(st) = status_raw() else { return };
    if !covers(&st, service) {
        return;
    }
    let st = with_stale(st);
    if st.stale.split(',').any(|s| s == service) {
        match set(&st.services) {
            Ok(_) => tracing::info!("Защита от утечек: запрет UDP переставлен на новую версию {service}"),
            Err(e) => tracing::warn!("Защита от утечек: не удалось обновить запрет UDP: {e}"),
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn refresh_if_stale(_service: &str) {}

/// Windows: включить для `services` ("claude,telegram,codex") или снять
/// (пустая строка) - одно окно UAC. Правила постоянные: служба не нужна.
#[cfg(target_os = "windows")]
pub fn set(services: &str) -> Result<LeakGuardStatus, String> {
    // services уже проверен normalize(): только известные имена и запятая.
    let request = crate::elevate::Request::LeakGuard { services: services.to_string(), programs: program_list() };
    let outcome = crate::elevate::run("leak-guard", &request)?;
    if outcome.cancelled {
        return Err("Запрос прав администратора отменён".into());
    }
    let payload = outcome
        .result
        .ok_or_else(|| "Не удалось изменить правила брандмауэра с правами администратора".to_string())?;
    parse(&payload)?;
    confirm(services, status()?)
}

/// Правила брандмауэра (в elevated-процессе) - перенос Enable-LeakGuard и
/// Disable-LeakGuard прежнего leak-guard.ps1: с чистого листа (и смена набора
/// сервисов, и починка правил, изменённых вручную), затем проверка по самому
/// брандмауэру.
#[cfg(target_os = "windows")]
pub(crate) fn apply_elevated(services: &str, programs: &[(String, String)]) -> Result<LeakGuardStatus, String> {
    let current = || crate::wincom::group_rules(GROUP).map(|rules| services_on(&rules));
    if services.is_empty() {
        let _ = crate::wincom::remove_group(GROUP);
        if !current()?.is_empty() {
            return Err("Не удалось снять правила брандмауэра.".into());
        }
    } else {
        let (rules, expected) = plan(services, programs, &|p| std::path::Path::new(p).is_file())?;
        let _ = crate::wincom::remove_group(GROUP);
        for rule in &rules {
            crate::wincom::add_rule(rule)?;
        }
        if current()? != expected {
            return Err("Не удалось включить правила брандмауэра.".into());
        }
    }
    let services = current()?;
    Ok(LeakGuardStatus {
        enabled: !services.is_empty(),
        auto_restore: !services.is_empty(),
        services,
        verified: None,
        stale: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_normalize() {
        let ok = r#"{"ok":true,"status":{"enabled":true,"services":"claude,telegram","auto_restore":true},"error":null}"#;
        let st = parse(ok).unwrap();
        assert!(st.enabled && st.auto_restore && st.verified.is_none());
        assert!(parse(r#"{"ok":false,"status":null,"error":"x"}"#).is_err());
        let v = |a: &[&str]| normalize(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(v(&["telegram", "claude"]).unwrap(), "claude,telegram");
        assert_eq!(v(&[]).unwrap(), "");
        assert!(v(&["claude; rm -rf /"]).is_err(), "в shell попадают только известные имена");
        let on = LeakGuardStatus { enabled: true, services: "telegram".into(), ..Default::default() };
        assert_eq!(with_service(&on, "claude", true).unwrap(), "claude,telegram");
        assert_eq!(with_service(&on, "telegram", false).unwrap(), "");
        assert_eq!(with_service(&LeakGuardStatus::default(), "claude", true).unwrap(), "claude");
    }

    #[test]
    fn probe_counts_refusal_and_firewall_denial_as_blocked() {
        use std::io::{Error, ErrorKind};
        assert_eq!(probe_verdict(Ok(())), Some(false));
        // pf (block return) - отказ; брандмауэр Windows - WSAEACCES.
        assert_eq!(probe_verdict(Err(Error::from(ErrorKind::ConnectionRefused))), Some(true));
        assert_eq!(probe_verdict(Err(Error::from_raw_os_error(if cfg!(windows) { 10013 } else { 13 }))), Some(true));
        assert_eq!(probe_verdict(Err(Error::from(ErrorKind::TimedOut))), None);
    }

    #[test]
    fn confirm_trusts_only_the_reread_state() {
        let st = |enabled: bool, services: &str, verified| LeakGuardStatus {
            enabled,
            services: services.into(),
            auto_restore: enabled,
            verified,
            stale: String::new(),
        };
        assert!(confirm("claude", st(true, "claude", Some(true))).is_ok());
        assert!(confirm("telegram", st(true, "telegram", None)).is_ok());
        assert!(confirm("claude,telegram", st(true, "claude", Some(true))).is_err(), "Telegram не встал");
        assert!(confirm("claude", st(false, "", None)).is_err());
        assert!(confirm("claude", st(true, "claude", Some(false))).is_err(), "правило есть, но не блокирует");
        assert!(confirm("", st(false, "", None)).is_ok());
        assert!(confirm("", st(true, "telegram", None)).is_err());
    }

    #[test]
    fn firewall_store_rules() {
        assert!(rule_blocks("v2.33|Action=Block|Active=TRUE|Dir=Out|RA4=160.79.104.0/255.255.248.0|Name=x|EmbedCtxt=ClodHelper LeakGuard|"));
        assert!(!rule_blocks("v2.33|Action=Block|Active=FALSE|Dir=Out|"), "выключенное правило не защищает");
        assert!(!rule_blocks("v2.33|Action=Allow|Active=TRUE|Dir=Out|"));
        assert!(!rule_blocks("v2.33|Action=Block|Active=TRUE|Dir=In|"));
        assert_eq!(rule_name("claude"), "ClodHelper-LeakGuard-claude");
    }

    /// Правила прежнего скрипта (InstanceID) и новые из COM (GUID, узнаём по
    /// группе и имени) считаются одинаково.
    #[test]
    fn old_and_new_rules_are_recognized() {
        let net = "v2.33|Action=Block|Active=TRUE|Dir=Out|RA4=160.79.104.0/255.255.248.0|Name=Clod Helper: защита от утечек (Claude)|Desc=x|EmbedCtxt=ClodHelper LeakGuard|";
        let old = store_rule("ClodHelper-LeakGuard-claude", net);
        let new = store_rule("{0A1B2C3D-0000-0000-0000-000000000000}", net);
        assert_eq!(classify(&old), Some(("claude", false)));
        assert_eq!(classify(&new), Some(("claude", false)));
        let udp = "v2.33|Action=Block|Active=TRUE|Dir=Out|Protocol=17|App=C:\\Codex\\ChatGPT.exe|Name=Clod Helper: защита от утечек (Codex, WebRTC)|EmbedCtxt=ClodHelper LeakGuard|";
        assert_eq!(classify(&store_rule("ClodHelper-LeakGuard-codex-udp-2", udp)), Some(("codex", true)));
        assert_eq!(classify(&store_rule("{X}", udp)), Some(("codex", true)));
        assert_eq!(store_rule("{X}", udp).app.as_deref(), Some("C:\\Codex\\ChatGPT.exe"));
        // Чужая группа с похожим именем и правила killswitch - не наши.
        let foreign = "v2.33|Action=Block|Active=TRUE|Dir=Out|Name=Clod Helper: защита от утечек (Claude)|EmbedCtxt=Other|";
        assert_eq!(classify(&store_rule("{Y}", foreign)), None);
        assert_eq!(classify(&store_rule("ClodHelper-LeakGuard-claude-udp-", foreign)), None, "без номера - не имя скрипта");

        assert_eq!(services_on(&[old.clone(), store_rule("{X}", udp)]), "claude,codex");
        let off = store_rule("{Z}", &net.replace("Active=TRUE", "Active=FALSE"));
        assert_eq!(services_on(&[off]), "", "выключенное правило не защищает");
        // Сервис с сетями - только по правилу сетей.
        let claude_udp = udp.replace("(Codex, WebRTC)", "(Claude, WebRTC)");
        assert_eq!(services_on(&[store_rule("{U}", &claude_udp)]), "");
    }

    /// Запрет UDP (WebRTC): «устарело» - когда ни одно правило не стоит на
    /// нынешний exe.
    #[test]
    fn udp_rules_follow_the_current_exe() {
        let new = r"C:\Program Files\WindowsApps\AnthropicPBC.Claude_2.0_x64__x\app\Claude.exe";
        let old = r"C:\Program Files\WindowsApps\AnthropicPBC.Claude_1.0_x64__x\app\Claude.exe";
        let rule = |id: &str, app: &str, active: &str| {
            store_rule(
                id,
                &format!("v2.33|Action=Block|Active={active}|Dir=Out|Protocol=17|App={app}|Name=Clod Helper: защита от утечек (Claude, WebRTC)|EmbedCtxt=ClodHelper LeakGuard|"),
            )
        };
        let programs = vec![("claude", new.to_string())];
        let fresh = [rule("ClodHelper-LeakGuard-claude-udp-0", &new.to_uppercase(), "TRUE")];
        assert_eq!(udp_stale(&["claude"], &programs, &fresh), "", "регистр пути не важен");
        assert_eq!(udp_stale(&["claude"], &programs, &[rule("{G}", new, "TRUE")]), "", "правило из COM");
        assert_eq!(udp_stale(&["claude"], &programs, &[rule("{G}", old, "TRUE")]), "claude", "приложение обновилось из Store");
        assert_eq!(udp_stale(&["claude"], &programs, &[rule("{G}", new, "FALSE")]), "claude", "выключенное правило не защищает");
        assert_eq!(udp_stale(&["claude"], &programs, &[]), "claude", "защиту включили до установки приложения");
        assert_eq!(udp_stale(&["telegram"], &programs, &[]), "", "без защиты сервиса нечего обновлять");
        assert_eq!(udp_stale(&["claude"], &[], &[]), "", "приложение не найдено");
    }

    /// План правил - как Enable-LeakGuard прежнего скрипта. Пути вида
    /// `C:\...` абсолютные только на Windows: на macOS (CI) их не узнать.
    #[cfg(target_os = "windows")]
    #[test]
    fn rules_plan_matches_the_former_script() {
        let exists = |p: &str| !p.contains("missing");
        let programs = vec![
            ("claude".to_string(), "C:\\A\\Claude.exe".to_string()),
            ("claude".to_string(), "c:\\a\\CLAUDE.EXE".to_string()),
            ("claude".to_string(), "relative\\Claude.exe".to_string()),
            ("claude".to_string(), "C:\\A\\claude.txt".to_string()),
            ("claude".to_string(), "C:\\missing\\Claude.exe".to_string()),
            ("codex".to_string(), "C:\\Codex\\ChatGPT.exe".to_string()),
        ];
        let (rules, expected) = plan("telegram,claude,codex", &programs, &exists).unwrap();
        assert_eq!(expected, "claude,telegram,codex", "каноничный порядок");
        let names: Vec<&str> = rules.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Clod Helper: защита от утечек (Claude)",
                "Clod Helper: защита от утечек (Claude, WebRTC)",
                "Clod Helper: защита от утечек (Telegram)",
                "Clod Helper: защита от утечек (Codex, WebRTC)",
            ]
        );
        assert_eq!(rules[0].remote.as_deref(), Some("160.79.104.0/21,2607:6bc0::/48"));
        assert!(!rules[0].udp && rules[0].app.is_none());
        assert!(rules[1].udp && rules[1].remote.is_none());
        assert_eq!(rules[1].app.as_deref(), Some("C:\\A\\Claude.exe"), "один путь без повторов, только .exe");
        assert!(rules.iter().all(|r| r.group == "ClodHelper LeakGuard"));
        // Снова распознаются своими же проверками.
        let back: Vec<_> = rules
            .iter()
            .map(|r| crate::fwrule::FwRule {
                name: r.name.clone(),
                group: r.group.clone(),
                active_block: true,
                app: r.app.clone(),
                ..Default::default()
            })
            .collect();
        assert_eq!(services_on(&back), "claude,telegram,codex");

        let many: Vec<(String, String)> =
            (0..6).map(|i| ("claude".to_string(), format!("C:\\v{i}\\Claude.exe"))).collect();
        assert_eq!(plan("claude", &many, &exists).unwrap().0.len(), 1 + MAX_PROGRAMS);

        assert_eq!(plan("", &[], &exists).unwrap_err(), "Не выбраны сервисы для защиты.");
        assert_eq!(plan("claude,evil", &[], &exists).unwrap_err(), "Не выбраны сервисы для защиты.");
        assert_eq!(plan("codex", &[], &exists).unwrap_err(), "Codex не найден на этом компьютере.");
        assert_eq!(plan("claude", &[], &exists).unwrap().0.len(), 1, "без exe - только правило сетей");
    }

    /// Сети одинаковы в pf-скрипте macOS и в правилах брандмауэра Windows.
    #[test]
    fn mac_and_windows_block_the_same_networks() {
        let sh = include_str!("../resources/leak-guard.sh");
        for service in NET_SERVICES {
            let sh_line = sh
                .lines()
                .find(|l| l.contains(&format!("*,{service},*)")))
                .expect("сети сервиса в leak-guard.sh");
            let mut from_sh: Vec<String> = sh_line
                .split(|c: char| !(c.is_ascii_hexdigit() || matches!(c, '.' | ':' | '/')))
                .filter(|t| t.contains('/') && (t.contains('.') || t.contains(':')))
                .map(String::from)
                .collect();
            from_sh.sort();
            let mut from_rust: Vec<String> = nets(service).iter().map(|s| s.to_string()).collect();
            from_rust.sort();
            assert!(!from_sh.is_empty());
            assert_eq!(from_sh, from_rust, "сети {service}");
        }
        assert!(nets("codex").is_empty());
    }

    /// Живой статус: cargo test live_leak_guard -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_leak_guard() {
        println!("leak guard → {:?}", status());
    }
}
