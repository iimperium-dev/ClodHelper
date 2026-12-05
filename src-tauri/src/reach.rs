//! «Проверка по шагам»: есть ли интернет напрямую и открывается ли сайт
//! Claude через мост. Решение по ответу - в чистых функциях (тесты без сети).

use std::time::{Duration, Instant};

use serde::Serialize;

/// Итог шага проверки (mirror ReachResult в types.ts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReachResult {
    pub ok: bool,
    /// Время до ответа, мс; None - ответа не было.
    pub ms: Option<u64>,
    /// Причина по-русски, если не вышло.
    pub error: Option<String>,
}

/// Адреса проверки связи: хватает любого ответа (даже 404 - сеть есть).
/// Разные владельцы: один заблокированный или лежащий сервис не даёт
/// ложного «нет интернета».
const INTERNET_URLS: &[&str] = &[
    "http://www.msftconnecttest.com/connecttest.txt",
    "http://connectivitycheck.gstatic.com/generate_204",
    "http://captive.apple.com/hotspot-detect.html",
    "https://ya.ru/",
];
const INTERNET_REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
const INTERNET_TOTAL_TIMEOUT: Duration = Duration::from_secs(5);

const CLAUDE_URL: &str = "https://claude.ai/";
const CLAUDE_TIMEOUT: Duration = Duration::from_secs(10);
/// Сколько тела страницы смотреть в поисках отказа по региону.
const BODY_PEEK: usize = 64 * 1024;
/// Обычный браузерный User-Agent: на «чужой» клиент Cloudflare отвечает
/// проверкой, а не страницей сайта.
const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

/// Есть ли выход в интернет напрямую: мимо моста, системного прокси и
/// переменных окружения. Запросы ко всем адресам сразу, первый ответ - успех.
pub async fn internet_check() -> ReachResult {
    let client = match reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(INTERNET_REQUEST_TIMEOUT)
        .build()
    {
        Ok(c) => c,
        Err(e) => return fail(format!("Не получилось начать проверку: {e}")),
    };
    let started = Instant::now();
    let mut set = tokio::task::JoinSet::new();
    for url in INTERNET_URLS {
        let c = client.clone();
        set.spawn(async move { c.get(*url).send().await.map(|_| ()) });
    }
    let first_answer = async {
        while let Some(r) = set.join_next().await {
            if matches!(r, Ok(Ok(()))) {
                return true;
            }
        }
        false
    };
    let answered = tokio::time::timeout(INTERNET_TOTAL_TIMEOUT, first_answer).await.unwrap_or(false);
    set.abort_all();
    if answered {
        ReachResult { ok: true, ms: Some(started.elapsed().as_millis() as u64), error: None }
    } else {
        fail("Нет выхода в интернет: ни один сайт проверки не ответил напрямую".into())
    }
}

fn fail(error: String) -> ReachResult {
    ReachResult { ok: false, ms: None, error: Some(error) }
}

/// Чем закончился запрос к сайту Claude через мост.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Мост не слушает свой вход.
    BridgeDown,
    /// Сайт ответил (TLS прошёл, есть HTTP-ответ от самого сайта).
    Response { status: u16, location: Option<String>, body: String },
    /// Мост не открыл туннель: прокси не отвечает или отказал.
    Tunnel,
    Timeout,
    /// Соединение оборвалось (TLS, сброс).
    Broken,
}

/// Страница «Claude недоступен в вашей стране»: claude.ai уводит на
/// /app-unavailable-in-region или показывает такой текст.
fn region_blocked(location: Option<&str>, body: &str) -> bool {
    let marks = ["unavailable-in-region", "unavailable_in_region", "not available in your region"];
    let hit = |s: &str| {
        let s = s.to_ascii_lowercase();
        marks.iter().any(|m| s.contains(m))
    };
    location.is_some_and(hit) || hit(body)
}

/// Решение по ответу: (дошли ли, русская причина отказа).
pub(crate) fn classify_claude(o: &Outcome) -> (bool, Option<String>) {
    match o {
        Outcome::BridgeDown => (false, Some("Мост остановлен - запустите его, и проверка пройдёт через прокси".into())),
        Outcome::Response { status, location, body } => {
            if region_blocked(location.as_deref(), body) {
                return (
                    false,
                    Some("Claude недоступен в стране этого прокси: сайт показал отказ по региону. Нужен прокси в другой стране".into()),
                );
            }
            match status {
                200..=399 | 401 | 403 | 404 | 429 => (true, None),
                500..=599 => (
                    false,
                    Some(format!("Сайт Claude ответил ошибкой {status} - похоже на сбой у самого Claude, попробуйте позже")),
                ),
                _ => (false, Some(format!("Сайт Claude ответил необычно (код {status}) - попробуйте позже"))),
            }
        }
        Outcome::Tunnel => (
            false,
            Some("Мост не смог открыть сайт Claude через прокси: прокси не отвечает или не пускает".into()),
        ),
        Outcome::Timeout => (false, Some("Сайт Claude не ответил через прокси за 10 секунд".into())),
        Outcome::Broken => (
            false,
            Some("Соединение с сайтом Claude через прокси оборвалось - попробуйте ещё раз".into()),
        ),
    }
}

/// Вход моста для проверки: строгий вход Claude (8890), у старого моста -
/// общий (8889). None - мост не слушает ни один.
fn bridge_entry() -> Option<String> {
    let alive = |port: u16| {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok()
    };
    if alive(8890) {
        Some(crate::claude_policy::PROXY_URL.to_string())
    } else if alive(crate::shim::LISTEN_PORT) {
        Some(format!("http://127.0.0.1:{}", crate::shim::LISTEN_PORT))
    } else {
        None
    }
}

/// Ошибка запроса через мост → исход. Туннель - по тексту reqwest
/// («unsuccessful tunnel»): своего вида ошибки для него нет.
fn outcome_of_error(e: &reqwest::Error) -> Outcome {
    if e.is_timeout() {
        return Outcome::Timeout;
    }
    let text = format!("{e:?}").to_ascii_lowercase();
    if text.contains("tunnel") || e.is_connect() {
        Outcome::Tunnel
    } else {
        Outcome::Broken
    }
}

/// Открывается ли claude.ai через мост: TLS и любой ответ самого сайта.
pub async fn claude_reach() -> ReachResult {
    let entry = tokio::task::spawn_blocking(bridge_entry).await.ok().flatten();
    let Some(entry) = entry else {
        let (_, error) = classify_claude(&Outcome::BridgeDown);
        return ReachResult { ok: false, ms: None, error };
    };
    let client = match reqwest::Proxy::all(&entry).and_then(|p| {
        reqwest::Client::builder()
            .proxy(p)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(CLAUDE_TIMEOUT)
            .user_agent(BROWSER_UA)
            .build()
    }) {
        Ok(c) => c,
        Err(e) => return fail(format!("Не получилось начать проверку: {e}")),
    };
    let started = Instant::now();
    let (outcome, ms) = match client.get(CLAUDE_URL).send().await {
        Ok(resp) => {
            let ms = started.elapsed().as_millis() as u64;
            let status = resp.status().as_u16();
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let body = read_head(resp).await;
            (Outcome::Response { status, location, body }, Some(ms))
        }
        Err(e) => (outcome_of_error(&e), None),
    };
    let (ok, error) = classify_claude(&outcome);
    ReachResult { ok, ms, error }
}

/// Начало тела страницы (не больше BODY_PEEK): отказ по региону виден сразу.
async fn read_head(mut resp: reqwest::Response) -> String {
    let mut buf: Vec<u8> = Vec::new();
    while buf.len() < BODY_PEEK {
        match resp.chunk().await {
            Ok(Some(chunk)) => buf.extend_from_slice(&chunk),
            _ => break,
        }
    }
    buf.truncate(BODY_PEEK);
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(status: u16, location: Option<&str>, body: &str) -> Outcome {
        Outcome::Response { status, location: location.map(str::to_string), body: body.into() }
    }

    #[test]
    fn site_answers_count_as_reached() {
        for status in [200, 301, 302, 307, 401, 403, 404, 429] {
            assert_eq!(classify_claude(&resp(status, None, "<html>Claude</html>")), (true, None), "{status}");
        }
        // Редирект на вход - тоже ответ сайта.
        assert!(classify_claude(&resp(302, Some("https://claude.ai/login"), "")).0);
    }

    #[test]
    fn region_page_is_refusal() {
        let (ok, err) = classify_claude(&resp(302, Some("https://claude.ai/app-unavailable-in-region"), ""));
        assert!(!ok);
        assert!(err.unwrap().contains("стране"));
        let (ok, _) = classify_claude(&resp(403, None, "<h1>App unavailable</h1> Claude is not available in your region"));
        assert!(!ok);
        let (ok, _) = classify_claude(&resp(200, None, r#"<a href="/app-unavailable-in-region">"#));
        assert!(!ok);
    }

    #[test]
    fn server_errors_and_transport_failures() {
        let (ok, err) = classify_claude(&resp(503, None, ""));
        assert!(!ok && err.unwrap().contains("503"));
        for o in [Outcome::Tunnel, Outcome::Timeout, Outcome::Broken, Outcome::BridgeDown] {
            let (ok, err) = classify_claude(&o);
            assert!(!ok, "{o:?}");
            let err = err.unwrap();
            assert!(!err.is_empty() && err.chars().any(|c| ('а'..='я').contains(&c)), "{o:?}: {err}");
        }
        assert!(classify_claude(&Outcome::BridgeDown).1.unwrap().contains("Мост остановлен"));
    }

    #[test]
    fn region_marks_ignore_case() {
        assert!(region_blocked(Some("/App-Unavailable-In-Region"), ""));
        assert!(!region_blocked(Some("/login"), "welcome"));
    }

    /// Живая проверка (сеть): cargo test live_reach -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_reach() {
        println!("{:?}", internet_check().await);
        println!("{:?}", claude_reach().await);
    }
}
