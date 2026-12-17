//! Правило сайтов: что получает мост и куда пойдёт конкретный адрес.
//!
//! Одно место на оба вопроса: `bridge_sites` - ровно те сайты, что
//! записываются в bridge-sites.json (tasks::write_sites_file), а `decide`
//! отвечает «через прокси или напрямую и почему» по ним же, в порядке моста
//! (bridge route_plan на входе сайтов): назначения сервисов → сайты
//! пользователя → встроенные AI-домены → остальное напрямую.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::settings::{self, Settings, SiteEntry};

/// Сайт в том виде, в каком его получает мост.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeSite<'a> {
    /// Номер в settings.sites.
    pub index: usize,
    pub site: &'a SiteEntry,
    /// Прокси пула; None - «Авто». Индекс вне пула - «Авто».
    pub proxy: Option<usize>,
}

/// Сайты для моста: только включённые и с адресами.
pub fn bridge_sites(s: &Settings) -> Vec<BridgeSite<'_>> {
    let pool_len = settings::effective_proxies(s).len();
    s.sites
        .iter()
        .enumerate()
        .filter(|(_, x)| x.enabled && !x.domains.is_empty())
        .map(|(index, site)| BridgeSite { index, site, proxy: site.proxy.filter(|i| *i < pool_len) })
        .collect()
}

/// Встроенные AI-домены (через прокси в любом режиме): домены сервисов.
pub fn ai_domains() -> Vec<&'static str> {
    let mut v: Vec<&str> = crate::tasks::SERVICE_GROUPS.iter().flat_map(|(_, d)| d.iter().copied()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Домены программ из магазина в списке «Приложений» (WhatsApp): через
/// прокси, как домены AI-сервисов, пока программа в списке.
pub fn store_domains(s: &Settings) -> Vec<&'static str> {
    let mut v: Vec<&str> = s
        .app_profiles
        .iter()
        .filter(|p| !p.builtin && !p.hidden && p.kind == crate::apps::LaunchKind::Msix)
        .filter_map(|p| crate::store_apps::group_for(p.app_id.as_deref()?))
        .flat_map(|g| crate::store_apps::group_domains(g).iter().copied())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Назначения «сервис → прокси» доменами: домен → индекс пула. Группа
/// программы из магазина - только пока её строка в списке: иначе её адреса
/// мост не трогает.
pub fn assignment_domains(s: &Settings) -> BTreeMap<String, usize> {
    let pool_len = settings::effective_proxies(s).len();
    let listed = store_domains(s);
    let mut out = BTreeMap::new();
    for (group, idx) in &s.proxy_assignments {
        if *idx >= pool_len {
            continue;
        }
        let domains: &[&str] = match crate::tasks::SERVICE_GROUPS.iter().find(|(g, _)| g == group) {
            Some((_, d)) => d,
            None => {
                let d = crate::store_apps::group_domains(group);
                if d.iter().any(|x| listed.contains(x)) {
                    d
                } else {
                    &[]
                }
            }
        };
        for d in domains {
            out.insert((*d).to_string(), *idx);
        }
    }
    out
}

/// Хост попадает под домен (сам домен или его поддомен) - как host_matches моста.
pub fn host_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

/// Почему адрес идёт так.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Включённый сайт списка (номер в settings.sites).
    Listed(usize),
    /// Встроенный AI-сервис.
    Ai,
    /// Сайт списка, но выключен.
    Disabled(usize),
    /// Режим «весь трафик».
    All,
    NotListed,
}

/// Каким прокси пойдёт.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Direct,
    /// Конкретный прокси пула.
    Pinned(usize),
    /// «Авто»: мост выберет живой (см. auto_pick).
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub why: Why,
    pub via: Via,
}

/// Самый длинный подходящий домен (как у моста: точнее - главнее).
fn longest<'a, T: Copy>(host: &str, items: impl Iterator<Item = (&'a str, T)>) -> Option<T> {
    let mut best: Option<(usize, T)> = None;
    for (d, v) in items {
        if host_matches(host, d) && best.as_ref().map_or(true, |(l, _)| d.len() > *l) {
            best = Some((d.len(), v));
        }
    }
    best.map(|(_, v)| v)
}

/// Куда пойдёт хост (уже нормализованный: sites::normalize_domain).
/// `all_traffic` - вход в режиме «весь трафик» (у входа сайтов его нет).
pub fn decide(s: &Settings, host: &str, all_traffic: bool) -> Decision {
    let pins = assignment_domains(s);
    let pin = longest(host, pins.iter().map(|(d, i)| (d.as_str(), *i)));
    let via_or = |fallback: Via| pin.map_or(fallback, Via::Pinned);

    let sites = bridge_sites(s);
    let listed = longest(
        host,
        sites.iter().flat_map(|b| b.site.domains.iter().map(move |d| (d.as_str(), (b.index, b.proxy)))),
    );
    if let Some((index, proxy)) = listed {
        return Decision { why: Why::Listed(index), via: via_or(proxy.map_or(Via::Auto, Via::Pinned)) };
    }
    if pin.is_some()
        || ai_domains().iter().chain(store_domains(s).iter()).any(|d| host_matches(host, d))
    {
        return Decision { why: Why::Ai, via: via_or(Via::Auto) };
    }
    let disabled = longest(
        host,
        s.sites
            .iter()
            .enumerate()
            .filter(|(_, x)| !x.enabled)
            .flat_map(|(i, x)| x.domains.iter().map(move |d| (d.as_str(), i))),
    );
    if let Some(index) = disabled {
        return Decision { why: Why::Disabled(index), via: Via::Direct };
    }
    if all_traffic {
        return Decision { why: Why::All, via: Via::Auto };
    }
    Decision { why: Why::NotListed, via: Via::Direct }
}

/// Прокси моста из /healthz (только то, что нужно для выбора «Авто»).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpstreamHealth {
    #[serde(default)]
    pub cooling: bool,
    #[serde(default)]
    pub fail_streak: u64,
    #[serde(default)]
    pub latency_ms: u64,
    /// Индексы резервов этого прокси.
    #[serde(default)]
    pub backups: Vec<usize>,
}

/// Отказов подряд, после которых мост считает прокси нездоровым.
const UNHEALTHY_STREAK: u64 = 3;

/// Какой прокси возьмёт мост для «Авто» - в его же порядке (bridge
/// connect_upstream): обычные раньше резервов, стабильные раньше сбойных,
/// быстрые раньше медленных; остывающие (недавно упавшие) - в последнюю
/// очередь. Номер - в списке upstreams моста (пул, затем резервы).
pub fn auto_pick(ups: &[UpstreamHealth]) -> Option<usize> {
    let is_backup = |i: usize| ups.iter().any(|u| u.backups.contains(&i));
    let mut order: Vec<usize> = (0..ups.len()).collect();
    order.sort_by_key(|&i| {
        let u = &ups[i];
        let ms = if u.latency_ms == 0 { u64::MAX / 2 } else { u.latency_ms };
        (is_backup(i), u.fail_streak.min(UNHEALTHY_STREAK), ms, i)
    });
    order.iter().copied().find(|&i| !ups[i].cooling).or_else(|| order.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(id: &str, domains: &[&str], proxy: Option<usize>, enabled: bool) -> SiteEntry {
        SiteEntry {
            id: id.into(),
            name: id.into(),
            domains: domains.iter().map(|d| d.to_string()).collect(),
            proxy,
            enabled,
        }
    }

    fn settings_with(sites: Vec<SiteEntry>) -> Settings {
        Settings {
            proxies: vec!["http://a:1@1.1.1.1:80".into(), "http://b:2@2.2.2.2:80".into()],
            sites,
            ..Default::default()
        }
    }

    #[test]
    fn bridge_gets_only_enabled_sites_with_valid_proxy() {
        let s = settings_with(vec![
            site("yt", &["youtube.com"], Some(1), true),
            site("off", &["x.com"], None, false),
            site("empty", &[], None, true),
            site("far", &["far.com"], Some(7), true),
        ]);
        let b = bridge_sites(&s);
        assert_eq!(b.iter().map(|x| x.site.id.as_str()).collect::<Vec<_>>(), ["yt", "far"]);
        assert_eq!(b[0].proxy, Some(1));
        assert_eq!(b[1].proxy, None, "прокси вне пула - «Авто»");
    }

    #[test]
    fn decision_order() {
        let s = settings_with(vec![
            site("yt", &["youtube.com"], Some(1), true),
            site("tw", &["twitch.tv"], None, false),
            site("gpt", &["chatgpt.com"], None, false),
        ]);
        assert_eq!(decide(&s, "m.youtube.com", false), Decision { why: Why::Listed(0), via: Via::Pinned(1) });
        assert_eq!(decide(&s, "notyoutube.com", false), Decision { why: Why::NotListed, via: Via::Direct });
        assert_eq!(decide(&s, "api.anthropic.com", false), Decision { why: Why::Ai, via: Via::Auto });
        // Выключенный сайт не отменяет AI: встроенные сервисы всегда через прокси.
        assert_eq!(decide(&s, "chatgpt.com", false).why, Why::Ai);
        assert_eq!(decide(&s, "www.twitch.tv", false), Decision { why: Why::Disabled(1), via: Via::Direct });
        assert_eq!(decide(&s, "example.org", true), Decision { why: Why::All, via: Via::Auto });
        assert_eq!(decide(&s, "twitch.tv", true).why, Why::Disabled(1));
    }

    #[test]
    fn longest_domain_wins_and_assignment_pins_proxy() {
        let mut s = settings_with(vec![
            site("google", &["google.com"], Some(0), true),
            site("mail", &["mail.google.com"], Some(1), true),
            site("claude", &["claude.ai"], None, true),
        ]);
        assert_eq!(decide(&s, "a.mail.google.com", false).why, Why::Listed(1));
        assert_eq!(decide(&s, "docs.google.com", false).why, Why::Listed(0));
        // Назначение Claude главнее «Авто» сайта (как в мосте).
        s.proxy_assignments.insert("anthropic".into(), 1);
        assert_eq!(decide(&s, "claude.ai", false), Decision { why: Why::Listed(2), via: Via::Pinned(1) });
        assert_eq!(decide(&s, "api.anthropic.com", false), Decision { why: Why::Ai, via: Via::Pinned(1) });
        // Назначение на прокси вне пула не действует.
        s.proxy_assignments.insert("anthropic".into(), 9);
        assert_eq!(decide(&s, "api.anthropic.com", false).via, Via::Auto);
    }

    #[test]
    fn auto_pick_follows_bridge_order() {
        let up = |streak: u64, ms: u64, cooling: bool| UpstreamHealth {
            cooling,
            fail_streak: streak,
            latency_ms: ms,
            backups: vec![],
        };
        // Основной сбоит - берётся живой второй.
        assert_eq!(auto_pick(&[up(5, 50, false), up(0, 200, false)]), Some(1));
        // Оба живы - быстрее.
        assert_eq!(auto_pick(&[up(0, 300, false), up(0, 100, false)]), Some(1));
        // Ещё не мерянный - после мерянных.
        assert_eq!(auto_pick(&[up(0, 0, false), up(0, 900, false)]), Some(1));
        // Остывающий пропускается.
        assert_eq!(auto_pick(&[up(0, 10, true), up(0, 900, false)]), Some(1));
        // Резерв - после обычных, даже быстрый.
        let mut main = up(1, 500, false);
        main.backups = vec![1];
        assert_eq!(auto_pick(&[main, up(0, 5, false)]), Some(0));
        // Все остывают - первый по порядку.
        assert_eq!(auto_pick(&[up(0, 10, true), up(0, 5, true)]), Some(1));
        assert_eq!(auto_pick(&[]), None);
    }

    #[test]
    fn host_matching_is_suffix_safe() {
        assert!(host_matches("youtube.com", "youtube.com"));
        assert!(host_matches("m.youtube.com", "youtube.com"));
        assert!(!host_matches("notyoutube.com", "youtube.com"));
    }
}
