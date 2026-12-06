//! Killswitch через Windows Firewall - единственная НАСТОЯЩАЯ гарантия.
//!
//! Почему не env-переменные: HTTP_PROXY/HTTPS_PROXY - вежливая просьба. curl,
//! git, реальный python её уважают (fail-closed при мёртвом мосте), но Node.js
//! глобальный `fetch` и PowerShell Invoke-WebRequest её ИГНОРИРУЮТ и текут
//! напрямую под настоящим IP. Codex внутри тащит свой node → та же дыра.
//! Файрвол по имени процесса закрывает трафик физически, независимо от того,
//! уважает приложение прокси или нет.
//!
//! Механика fail-closed: вешаем outbound-BLOCK на каждый целевой процесс
//! (Code.exe, ChatGPT.exe, node.exe, git.exe, python.exe, codex-рантайм).
//! Ключевой факт Windows: трафик на loopback (127.0.0.0/8) файрволом НЕ
//! фильтруется - заблокированный процесс всё равно достаёт локальный мост
//! 127.0.0.1:8889, а мост уже сам решает, жив ли upstream. Если мост мёртв -
//! процесс никуда не выйдет (нет обходного пути наружу) = fail-closed.
//!
//! Правила по ИМЕНИ процесса, не по пути: MSIX-приложения (Codex) живут по
//! версионированному пути WindowsApps, который меняется при апдейте Store.
//!
//! Все изменения требуют прав администратора: программа запускает сама себя
//! через окно UAC (elevate.rs, один запрос на операцию) и ставит правила
//! через COM брандмауэра, без PowerShell.

use serde::Serialize;

use crate::fwrule::{FwRule, NewRule};

/// Префикс DisplayName всех наших правил - по нему находим и удаляем свои.
const RULE_PREFIX: &str = "ClodHelper Killswitch";
/// Группа правил (для оптовых операций enable/remove).
const RULE_GROUP: &str = "ClodHelper";

/// Статус killswitch для UI.
#[derive(Debug, Clone, Serialize)]
pub struct KillswitchStatus {
    /// Активны ли наши block-правила прямо сейчас (по факту в файрволе).
    pub active: bool,
    /// Сколько наших правил найдено.
    pub rule_count: usize,
    /// Имена процессов, реально покрытых правилами (для показа в UI).
    pub blocked_processes: Vec<String>,
}

/// Прочитать фактическое состояние killswitch из Windows Firewall.
/// Прав администратора НЕ требует: хранилище правил в реестре, а если оно
/// закрыто - сам брандмауэр через COM.
pub fn status() -> KillswitchStatus {
    let rules = match crate::win::firewall_rules() {
        Ok(all) => all
            .iter()
            .filter(|(_, data)| data.contains(&format!("|EmbedCtxt={RULE_GROUP}|")))
            .map(|(id, data)| store_rule(id, data))
            .collect(),
        Err(_) => crate::wincom::group_rules(RULE_GROUP).unwrap_or_default(),
    };
    summarize(&rules)
}

/// Запись хранилища («v2.33|Action=Block|Active=TRUE|Dir=Out|App=…|EmbedCtxt=…|»).
fn store_rule(id: &str, data: &str) -> FwRule {
    let fields: Vec<&str> = data.split('|').collect();
    let field = |key: &str| fields.iter().find_map(|f| f.strip_prefix(key)).map(str::to_string);
    FwRule {
        id: id.to_string(),
        name: field("Name=").unwrap_or_default(),
        group: field("EmbedCtxt=").unwrap_or_default(),
        active_block: ["Action=Block", "Active=TRUE", "Dir=Out"].iter().all(|f| fields.contains(f)),
        app: field("App="),
    }
}

/// Действующие правила группы и имена их exe (как Get-NetFirewallRule
/// -Group … | Where Enabled/Outbound/Block у прежней версии).
fn summarize(rules: &[FwRule]) -> KillswitchStatus {
    let active: Vec<&FwRule> = rules.iter().filter(|r| r.group == RULE_GROUP && r.active_block).collect();
    let mut blocked = Vec::new();
    for rule in &active {
        let leaf = rule
            .app
            .as_deref()
            .and_then(|a| a.rsplit(['\\', '/']).next())
            .filter(|l| !l.is_empty())
            .map(str::to_string);
        if let Some(leaf) = leaf {
            if !blocked.contains(&leaf) {
                blocked.push(leaf);
            }
        }
    }
    KillswitchStatus { active: !active.is_empty(), rule_count: active.len(), blocked_processes: blocked }
}

/// Включить killswitch: создать outbound-block правила для указанных программ.
///
/// `program_paths` - уже РАЗРЕШЁННЫЕ полные пути к exe (Windows Firewall
/// требует путь программы, имя процесса не принимает). Резолв имён процессов
/// в пути делает `apps::resolve_process_paths` до вызова этой функции - включая
/// версионированный путь MSIX (Codex в WindowsApps), который пересобирается при
/// каждом включении, поэтому апдейт Store не ломает killswitch.
///
/// Требует прав администратора (одно окно UAC).
pub fn enable(program_paths: &[String]) -> Result<(), String> {
    if program_paths.is_empty() {
        return Err("Нет процессов для блокировки - включите хотя бы одно приложение".into());
    }
    elevated(program_paths)
}

/// Выключить killswitch: удалить все наши правила. Требует админ-прав (UAC).
pub fn disable() -> Result<(), String> {
    elevated(&[])
}

fn elevated(programs: &[String]) -> Result<(), String> {
    let request = crate::elevate::Request::Killswitch { programs: programs.to_vec() };
    let outcome = crate::elevate::run("killswitch", &request)?;
    if outcome.cancelled {
        return Err("Запрос прав администратора отклонён или не выполнен".into());
    }
    let result: Option<serde_json::Value> = outcome.result.as_deref().and_then(|r| serde_json::from_str(r).ok());
    match result {
        Some(r) if r["ok"] == true && outcome.success => Ok(()),
        Some(r) if r["error"].is_string() => Err(format!("Файрвол: {}", r["error"].as_str().unwrap_or_default())),
        _ if !outcome.success => Err("Запрос прав администратора отклонён или не выполнен".into()),
        _ => Err("Не удалось подтвердить применение правил файрвола".into()),
    }
}

/// Правила killswitch для путей (одно на exe).
fn rules_for(programs: &[String]) -> Vec<NewRule> {
    programs
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let leaf = std::path::Path::new(path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| format!("proc{i}"));
            NewRule {
                name: format!("{RULE_PREFIX}: {leaf}"),
                description: String::new(),
                group: RULE_GROUP.into(),
                remote: None,
                udp: false,
                app: Some(path.clone()),
            }
        })
        .collect()
}

/// В elevated-процессе: снять свои старые правила (идемпотентность), затем
/// поставить блок на каждый путь. Сбой отдельного правила не прерывает
/// остальные (как -ErrorAction SilentlyContinue у прежней версии).
pub(crate) fn apply_elevated(programs: &[String]) -> Result<(), String> {
    let _ = crate::wincom::remove_group(RULE_GROUP);
    for rule in rules_for(programs) {
        if let Err(e) = crate::wincom::add_rule(&rule) {
            tracing::warn!("killswitch: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_counts_only_active_rules_of_the_group() {
        let rules = [
            store_rule("{A}", "v2.33|Action=Block|Active=TRUE|Dir=Out|App=C:\\Пётр\\node.exe|Name=ClodHelper Killswitch: node.exe|EmbedCtxt=ClodHelper|"),
            store_rule("{B}", "v2.33|Action=Block|Active=TRUE|Dir=Out|App=D:\\x\\node.exe|Name=ClodHelper Killswitch: node.exe|EmbedCtxt=ClodHelper|"),
            store_rule("{C}", "v2.33|Action=Block|Active=FALSE|Dir=Out|App=C:\\git.exe|EmbedCtxt=ClodHelper|"),
            store_rule("{D}", "v2.33|Action=Block|Active=TRUE|Dir=Out|App=C:\\Claude.exe|EmbedCtxt=ClodHelper LeakGuard|"),
        ];
        let st = summarize(&rules);
        assert!(st.active);
        assert_eq!(st.rule_count, 2);
        assert_eq!(st.blocked_processes, ["node.exe"]);
        assert!(!summarize(&[]).active);
    }

    #[test]
    fn rules_name_each_program() {
        let rules = rules_for(&["C:\\Program Files\\Git\\cmd\\git.exe".into()]);
        assert_eq!(rules[0].name, "ClodHelper Killswitch: git.exe");
        assert_eq!(rules[0].group, "ClodHelper");
        assert_eq!(rules[0].app.as_deref(), Some("C:\\Program Files\\Git\\cmd\\git.exe"));
        assert!(!rules[0].udp && rules[0].remote.is_none());
    }
}
