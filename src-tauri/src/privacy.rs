//! «Проверка приватности» одной кнопкой: то же, что ipleak, но с вердиктом.
//!
//!  - выход: внешний IP через строгий вход моста (что видят AI-сервисы);
//!  - дом: внешний IP напрямую (настоящий, от провайдера) - для сравнения;
//!  - DNS: какие резолверы видит сайт (bash.ws dnsleak через мост): утечка,
//!    если среди них DNS вашего провайдера;
//!  - приложения: кто сейчас идёт мимо моста (статус по соединениям) и
//!    закреплены ли браузеры политикой.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct IpInfo {
    pub ip: String,
    pub country: String,
    pub org: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct PrivacyReport {
    /// IP, который видят сервисы (через мост).
    pub exit: Option<IpInfo>,
    /// Настоящий IP (напрямую). None - прямой выход недоступен.
    pub home: Option<IpInfo>,
    /// DNS-резолверы, видимые сайтом.
    pub dns: Vec<IpInfo>,
    /// Настоящий IP скрыт (выход ≠ дом).
    pub ip_hidden: bool,
    /// Среди DNS есть резолвер вашего провайдера.
    pub dns_leak: bool,
    /// Приложения, которые сейчас идут мимо моста (или чей прокси перехвачен).
    pub leaking_apps: Vec<String>,
    pub error: Option<String>,
}

#[derive(Deserialize)]
struct BashWsEntry {
    ip: String,
    #[serde(default)]
    country_name: String,
    #[serde(default)]
    org: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct IpleakJson {
    ip: String,
    #[serde(default)]
    country_name: Option<String>,
    #[serde(default)]
    isp_name: Option<String>,
}

/// Утечка DNS: резолвер принадлежит вашему провайдеру (совпадает сеть) или
/// это сам ваш IP. Публичные DNS (Google, Cloudflare) провайдера не выдают.
pub fn dns_leaks(dns: &[IpInfo], home: Option<&IpInfo>) -> bool {
    let Some(home) = home else { return false };
    let norm = |s: &str| s.to_lowercase().replace([',', '.'], "");
    let home_org = norm(&home.org);
    dns.iter().any(|d| {
        d.ip == home.ip || (!home_org.is_empty() && !d.org.is_empty() && norm(&d.org) == home_org)
    })
}

pub async fn check(leaking_apps: Vec<String>) -> PrivacyReport {
    let mut r = PrivacyReport { leaking_apps, ..Default::default() };
    let proxied = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(crate::claude_policy::PROXY_URL).expect("valid proxy url"))
        .timeout(std::time::Duration::from_secs(15))
        .build();
    let direct = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(6))
        .build();
    let (Ok(proxied), Ok(direct)) = (proxied, direct) else {
        r.error = Some("Не удалось подготовить проверку".into());
        return r;
    };

    // Настоящий IP - параллельно с DNS-тестом.
    let home_fut = async {
        let j: IpleakJson = direct.get("https://ipleak.net/json/").send().await.ok()?.json().await.ok()?;
        Some(IpInfo {
            ip: j.ip,
            country: j.country_name.unwrap_or_default(),
            org: j.isp_name.unwrap_or_default(),
        })
    };
    let dns_fut = async {
        match bashws_dns(&proxied).await {
            Some(list) => Some(list),
            // bash.ws из части стран отдаёт страницу сайта вместо id теста.
            None => ipleak_dns(&proxied).await,
        }
    };
    let (home, list) = tokio::join!(home_fut, dns_fut);
    r.home = home;
    match list {
        Some(list) => {
            for e in list {
                let info = IpInfo { ip: e.ip, country: e.country_name, org: e.org };
                match e.kind.as_str() {
                    "ip" => r.exit = Some(info),
                    "dns" => r.dns.push(info),
                    _ => {}
                }
            }
        }
        None => r.error = Some("Сервис проверки недоступен через прокси".into()),
    }
    r.ip_hidden = match (&r.exit, &r.home) {
        (Some(e), Some(h)) => e.ip != h.ip,
        (Some(_), None) => true,
        _ => false,
    };
    r.dns_leak = dns_leaks(&r.dns, r.home.as_ref());
    r
}

/// Основной DNS-тест: bash.ws. None - сервис не отдал id теста или список.
async fn bashws_dns(proxied: &reqwest::Client) -> Option<Vec<BashWsEntry>> {
    {
        let id = proxied.get("https://bash.ws/id").send().await.ok()?.text().await.ok()?;
        let id = id.trim().to_string();
        if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        // Имена резолвит сторона прокси - так bash.ws видит её DNS. Все
        // четыре разом: по очереди зависший прокси растягивал проверку на минуту.
        let pings: Vec<_> = (1..=4)
            .map(|i| {
                let req = proxied
                    .get(format!("http://{i}.{id}.bash.ws"))
                    .timeout(std::time::Duration::from_secs(6));
                tokio::spawn(req.send())
            })
            .collect();
        for ping in pings {
            let _ = ping.await;
        }
        let list: Vec<BashWsEntry> = proxied
            .get(format!("https://bash.ws/dnsleak/test/{id}?json"))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        Some(list)
    }
}

/// Случайная метка из 40 шестнадцатеричных знаков для имени теста ipleak.
fn random_label() -> String {
    use std::hash::BuildHasher;
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut out = String::with_capacity(48);
    for i in 0..3u32 {
        let h = std::collections::hash_map::RandomState::new().hash_one((seed, i, std::process::id()));
        out.push_str(&format!("{h:016x}"));
    }
    out.truncate(40);
    out
}

/// Резолверы из ответа ipleak dnsdetection. Пока сервер ничего не увидел,
/// приходит `[]`, потом объект `{"session": "...", "ip": {"<адрес>": n}}`.
fn parse_dnsdetection(body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
    let Some(map) = v.get("ip").and_then(|m| m.as_object()) else { return Vec::new() };
    map.keys().filter(|k| k.parse::<std::net::IpAddr>().is_ok()).cloned().collect()
}

/// Запасной DNS-тест: ipleak.net. Имена резолвит сторона прокси, поэтому
/// сайт видит её DNS. Ответ - в том же виде, что у bash.ws.
async fn ipleak_dns(proxied: &reqwest::Client) -> Option<Vec<BashWsEntry>> {
    let label = random_label();
    let lookup = |n: usize| {
        let req = proxied
            .get(format!("https://{label}-{n}.ipleak.net/dnsdetection/"))
            .timeout(std::time::Duration::from_secs(8));
        async move { req.send().await.ok()?.text().await.ok() }
    };
    let exit_fut = async {
        let j: IpleakJson = proxied
            .get("https://ipleak.net/json/")
            .timeout(std::time::Duration::from_secs(8))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        Some(j)
    };
    let (a, b, c, d, exit) = tokio::join!(lookup(1), lookup(2), lookup(3), lookup(4), exit_fut);
    let mut resolvers: Vec<String> = Vec::new();
    for body in [a, b, c, d].into_iter().flatten() {
        for ip in parse_dnsdetection(&body) {
            if !resolvers.contains(&ip) {
                resolvers.push(ip);
            }
        }
    }
    if resolvers.is_empty() && exit.is_none() {
        return None;
    }
    // Чей резолвер: без ответа - просто без провайдера, проверка не падает.
    let infos = resolvers.into_iter().take(8).map(|ip| {
        let client = proxied.clone();
        async move {
        let j: Option<IpleakJson> = async {
            client
                .get(format!("https://ipleak.net/json/{ip}"))
                .timeout(std::time::Duration::from_secs(6))
                .send()
                .await
                .ok()?
                .json()
                .await
                .ok()
        }
        .await;
        BashWsEntry {
            country_name: j.as_ref().and_then(|j| j.country_name.clone()).unwrap_or_default(),
            org: j.and_then(|j| j.isp_name).unwrap_or_default(),
            ip,
            kind: "dns".into(),
        }
        }
    });
    let mut list: Vec<BashWsEntry> = futures_join_all(infos).await;
    if let Some(e) = exit {
        list.push(BashWsEntry {
            ip: e.ip,
            country_name: e.country_name.unwrap_or_default(),
            org: e.isp_name.unwrap_or_default(),
            kind: "ip".into(),
        });
    }
    Some(list)
}

/// Дождаться всех задач по порядку, без отдельной зависимости.
async fn futures_join_all<F: std::future::Future>(futs: impl Iterator<Item = F>) -> Vec<F::Output>
where
    F: Send + 'static,
    F::Output: Send + 'static,
{
    let handles: Vec<_> = futs.map(tokio::spawn).collect();
    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(v) = h.await {
            out.push(v);
        }
    }
    out
}

/// Проверка целиком не дольше `limit`: «Проверить» не должна крутиться
/// бесконечно, даже если прокси принимает соединения и молчит.
pub async fn check_within(leaking_apps: Vec<String>, limit: std::time::Duration) -> PrivacyReport {
    match tokio::time::timeout(limit, check(leaking_apps.clone())).await {
        Ok(report) => report,
        Err(_) => PrivacyReport {
            leaking_apps,
            error: Some(format!(
                "Проверка не уложилась в {} с - прокси отвечает слишком медленно",
                limit.as_secs()
            )),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(ip: &str, org: &str) -> IpInfo {
        IpInfo { ip: ip.into(), country: String::new(), org: org.into() }
    }

    #[test]
    fn ipleak_dnsdetection_parse() {
        assert!(parse_dnsdetection("[]").is_empty());
        assert!(parse_dnsdetection("<html>").is_empty());
        let body = r#"{"session":"f8c6","ip":{"104.23.123.42":1,"2a00:1450::1":2,"bad":1}}"#;
        let mut got = parse_dnsdetection(body);
        got.sort();
        assert_eq!(got, vec!["104.23.123.42".to_string(), "2a00:1450::1".to_string()]);
    }

    #[test]
    fn random_label_is_hex40() {
        let a = random_label();
        assert_eq!(a.len(), 40);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, random_label());
    }

    /// Живая проверка запасного теста: cargo test live_ipleak -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_ipleak() {
        let c = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(crate::claude_policy::PROXY_URL).unwrap())
            .build()
            .unwrap();
        let list = ipleak_dns(&c).await.expect("ipleak ответил");
        for e in &list {
            println!("{} {} {} {}", e.kind, e.ip, e.country_name, e.org);
        }
        assert!(list.iter().any(|e| e.kind == "ip"));
    }

    #[test]
    fn dns_leak_detection() {
        let home = ip("95.174.127.216", "Consumer Internet Cooperative PG-19");
        assert!(!dns_leaks(&[ip("172.253.11.17", "Google LLC")], Some(&home)));
        assert!(dns_leaks(&[ip("95.174.0.1", "Consumer Internet Cooperative PG-19")], Some(&home)));
        assert!(dns_leaks(&[ip("95.174.127.216", "")], Some(&home)));
        assert!(!dns_leaks(&[ip("1.1.1.1", "")], None));
    }

    /// Живая проверка: cargo test live_privacy -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_privacy() {
        println!("{:#?}", check(Vec::new()).await);
    }
}
