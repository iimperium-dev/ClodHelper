//! Что сейчас идёт через прокси: приложения, браузеры, сайты, переменные.
//!
//! Нужно в двух местах: строка в отчёте для поддержки и предупреждение на
//! «Обзоре», когда не включено ничего (люди думали, что прокси сломан, а
//! через него просто ничего не шло). Считается по настройкам, а не по
//! трафику: включённое, но ещё не запущенное приложение тоже считается.

use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct ProxyUsage {
    /// Claude Desktop настроен на мост (политика прокси стоит).
    pub claude_desktop: bool,
    /// Claude Desktop найден на этом компьютере.
    pub claude_desktop_installed: bool,
    /// Включённые приложения (кроме Claude Desktop и браузеров).
    pub apps: Vec<String>,
    /// Браузеры, включённые в «Приложениях» или с политикой «Всегда через мост».
    pub browsers: Vec<String>,
    /// «Сайты во всех браузерах» (системная автонастройка).
    pub all_browsers: bool,
    /// Сколько сайтов включено в «Сайтах».
    pub sites: usize,
    /// Переменные HTTP(S)_PROXY смотрят на мост (Claude Code в терминале).
    pub env: bool,
    /// Через прокси не идёт ничего (то же, что `nothing()`; для интерфейса,
    /// чтобы правило жило в одном месте).
    pub nothing: bool,
}

impl ProxyUsage {
    /// Проставить `nothing` по остальным полям.
    pub fn finish(mut self) -> Self {
        self.nothing = self.nothing();
        self
    }

    /// Через прокси не идёт ничего.
    pub fn nothing(&self) -> bool {
        !self.claude_desktop
            && self.apps.is_empty()
            && self.browsers.is_empty()
            && !self.all_browsers
            && self.sites == 0
            && !self.env
    }

    /// Строка для отчёта. Имена сайтов не называем: они личные.
    pub fn describe(&self) -> String {
        if self.nothing() {
            return "ничего".into();
        }
        let mut parts: Vec<String> = Vec::new();
        if self.claude_desktop {
            parts.push("Claude Desktop".into());
        }
        if !self.apps.is_empty() {
            parts.push(format!("приложения: {}", self.apps.join(", ")));
        }
        if !self.browsers.is_empty() {
            parts.push(format!("браузеры: {}", self.browsers.join(", ")));
        }
        if self.all_browsers {
            parts.push("сайты во всех браузерах".into());
        }
        if self.sites > 0 {
            parts.push(format!("сайтов: {}", self.sites));
        }
        if self.env {
            parts.push("переменные прокси (Claude Code в терминале)".into());
        }
        parts.join("; ")
    }
}

/// Собрать сейчас. Блокирующий: читает политики (на Mac - через sh) и
/// живые соединения программ. Как часто спрашивать, решает «Обзор».
pub fn collect() -> ProxyUsage {
    let s = crate::settings::load_with_presets();
    let claude_desktop = crate::claude_policy::status().is_ok_and(|p| p.configured);
    let claude_desktop_installed = crate::claude_desktop::detect().is_some();
    // Встроенная строка программы, которой нет на компьютере, не в счёт:
    // через прокси она ничего не ведёт (apps::shown_profiles).
    let profiles: Vec<_> = crate::apps::shown_profiles(s.app_profiles.clone())
        .into_iter()
        .filter(|p| !p.hidden && p.id != crate::claude_desktop::PROFILE_ID)
        .collect();
    // Флаг «включено» ставят не все пути: Codex открывают ярлыком «(proxy)»,
    // Telegram настраивают в нём самом. Поэтому считаем и ярлык, и живые
    // соединения через мост, и защиту от утечек для Telegram.
    let live = crate::traffic::snapshot(&profiles);
    let via_bridge = |id: &str| live.iter().any(|t| t.id == id && t.via_bridge > 0);
    let mut apps = Vec::new();
    let mut browsers = Vec::new();
    for p in &profiles {
        let shortcut = crate::apps::desktop_shortcut_path(&p.name).is_some_and(|x| x.exists());
        let on = p.enabled || shortcut || via_bridge(&p.id);
        let firefox = p.exe_path.as_deref().and_then(crate::browser_policy::policy_domain) == Some(crate::browser_policy::FIREFOX);
        if crate::apps::is_chromium_browser(p) || firefox {
            let policy = p
                .exe_path
                .as_deref()
                .and_then(crate::browser_policy::policy_domain)
                .and_then(|d| crate::browser_policy::status(d).ok())
                .is_some_and(|st| st.configured);
            if on || policy {
                browsers.push(p.name.clone());
            }
        } else if on || (p.id == crate::apps::TELEGRAM_ID && crate::leak_guard::guards("telegram")) {
            apps.push(p.name.clone());
        }
    }
    ProxyUsage {
        claude_desktop,
        claude_desktop_installed,
        apps,
        browsers,
        all_browsers: s.system_pac,
        sites: s.sites.iter().filter(|x| x.enabled && !x.domains.is_empty()).count(),
        env: crate::env_proxy::read().points_to_bridge,
        nothing: false,
    }
    .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_only_when_all_off() {
        let none = ProxyUsage { claude_desktop_installed: true, ..Default::default() };
        assert!(none.nothing());
        assert!(none.clone().finish().nothing, "поле для интерфейса - то же правило");
        assert_eq!(none.describe(), "ничего");
        for u in [
            ProxyUsage { claude_desktop: true, ..Default::default() },
            ProxyUsage { apps: vec!["VS Code".into()], ..Default::default() },
            ProxyUsage { browsers: vec!["Chrome".into()], ..Default::default() },
            ProxyUsage { all_browsers: true, ..Default::default() },
            ProxyUsage { sites: 1, ..Default::default() },
            ProxyUsage { env: true, ..Default::default() },
        ] {
            assert!(!u.nothing(), "{u:?}");
            assert!(!u.clone().finish().nothing, "{u:?}");
            assert_ne!(u.describe(), "ничего");
        }
    }

    #[test]
    fn describe_lists_everything() {
        let u = ProxyUsage {
            claude_desktop: true,
            claude_desktop_installed: true,
            apps: vec!["VS Code".into(), "Telegram".into()],
            browsers: vec!["Google Chrome".into()],
            all_browsers: false,
            sites: 2,
            env: true,
            nothing: false,
        };
        assert_eq!(
            u.describe(),
            "Claude Desktop; приложения: VS Code, Telegram; браузеры: Google Chrome; сайтов: 2; переменные прокси (Claude Code в терминале)"
        );
    }
}
