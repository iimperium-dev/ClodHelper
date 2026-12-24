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
/// Столько без новых данных посреди страницы - соединение встало.
const BODY_IDLE: Duration = Duration::from_secs(5);
/// Потолок чтения начала страницы: медленно, но идёт - ответ есть.
const BODY_MAX: Duration = Duration::from_secs(10);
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
    /// Сам прокси не пустил мост к сайту: код ответа прокси (мост отдаёт его
    /// как есть). Сайт Claude тут ни при чём.
    Refused(u16),
    /// Мост не открыл туннель: прокси не отвечает или отказал.
    Tunnel,
    Timeout,
    /// Страница начала приходить, и данные встали.
    Stalled,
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
        Outcome::Refused(407) => (
            false,
            Some("Прокси не пустил мост к сайту Claude: не подошли логин и пароль или ваш IP. Проверьте их в кабинете продавца прокси".into()),
        ),
        Outcome::Refused(_) => (
            false,
            Some("Прокси не пустил мост к сайту Claude. Сам Claude тут ни при чём: проверьте оплату и доступ в кабинете продавца прокси".into()),
        ),
        Outcome::Tunnel => (
            false,
            Some("Мост не смог открыть сайт Claude через прокси: прокси не отвечает или не пускает".into()),
        ),
        Outcome::Timeout => (false, Some("Сайт Claude не ответил через прокси за 10 секунд".into())),
        Outcome::Stalled => (
            false,
            Some("Страница Claude начала открываться через прокси и замерла. Так бывает, когда сеть хостинга прокси ограничена: нужен сервер в другой сети или стране".into()),
        ),
        Outcome::Broken => (
            false,
            Some("Соединение с сайтом Claude через прокси оборвалось - попробуйте ещё раз".into()),
        ),
    }
}

/// Строгий вход Claude у моста (claude_policy::PROXY_URL).
const CLAUDE_ENTRY: u16 = 8890;

/// Порт моста для проверки: строгий вход Claude (8890), у старого моста -
/// общий (8889). None - мост не слушает ни один.
fn bridge_port() -> Option<u16> {
    let alive = |port: u16| {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok()
    };
    [CLAUDE_ENTRY, crate::shim::LISTEN_PORT].into_iter().find(|&p| alive(p))
}

/// Ошибка запроса через мост → исход. Туннель - по тексту reqwest
/// («unsuccessful tunnel»): своего вида ошибки для него нет.
fn outcome_of_error(e: &reqwest::Error) -> Outcome {
    if e.is_timeout() {
        return Outcome::Timeout;
    }
    let text = format!("{e:?}").to_ascii_lowercase();
    if text.contains("proxyauthrequired") || text.contains("authorization required") {
        Outcome::Refused(407)
    } else if text.contains("tunnel") || e.is_connect() {
        Outcome::Tunnel
    } else {
        Outcome::Broken
    }
}

/// Код из первой строки ответа («HTTP/1.1 403 Forbidden» - 403).
fn status_code(head: &[u8]) -> Option<u16> {
    let head = String::from_utf8_lossy(head);
    let mut parts = head.lines().next()?.split_whitespace();
    parts.next().filter(|v| v.starts_with("HTTP/"))?;
    parts.next()?.parse().ok()
}

/// Каким кодом мост ответил на CONNECT к сайту Claude. Мост отдаёт ответ
/// прокси как есть - так видно, отказал ли сам прокси. reqwest код не отдаёт.
fn connect_code(port: u16) -> Option<u16> {
    use std::io::{Read, Write};
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(b"CONNECT claude.ai:443 HTTP/1.1\r\nHost: claude.ai:443\r\n\r\n").ok()?;
    let mut buf = [0u8; 512];
    let n = s.read(&mut buf).ok()?;
    status_code(&buf[..n])
}

/// Открывается ли claude.ai через мост: TLS и ответ самого сайта.
pub async fn claude_reach() -> ReachResult {
    let port = tokio::task::spawn_blocking(bridge_port).await.ok().flatten();
    let Some(port) = port else {
        let (_, error) = classify_claude(&Outcome::BridgeDown);
        return ReachResult { ok: false, ms: None, error };
    };
    let client = match reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).and_then(|p| {
        reqwest::Client::builder()
            .proxy(p)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(BROWSER_UA)
            .build()
    }) {
        Ok(c) => c,
        Err(e) => return fail(format!("Не получилось начать проверку: {e}")),
    };
    // Тайм-аут повторяем один раз: прокси, на миг замерший под нагрузкой,
    // иначе давал «Claude не открывается», хотя Claude в ту же минуту
    // работал через этот же прокси (обращение 31).
    let (mut outcome, mut ms) = reach_once(&client, port).await;
    if matches!(outcome, Outcome::Timeout) {
        (outcome, ms) = reach_once(&client, port).await;
    }
    let (ok, error) = classify_claude(&outcome);
    ReachResult { ok, ms, error }
}

/// Одна попытка открыть claude.ai через мост: итог и время ответа.
async fn reach_once(client: &reqwest::Client, port: u16) -> (Outcome, Option<u64>) {
    let started = Instant::now();
    // Сроки - свои: ответ ждём CLAUDE_TIMEOUT, а начало страницы читаем с
    // проверкой на замирание (общий тайм-аут клиента их не различил бы).
    match tokio::time::timeout(CLAUDE_TIMEOUT, client.get(CLAUDE_URL).send()).await {
        Err(_) => (Outcome::Timeout, None),
        Ok(Ok(resp)) => {
            let ms = started.elapsed().as_millis() as u64;
            let status = resp.status().as_u16();
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            match read_head(resp, BODY_IDLE).await {
                Ok(body) => (Outcome::Response { status, location, body }, Some(ms)),
                Err(o) => (o, None),
            }
        }
        Ok(Err(e)) => match outcome_of_error(&e) {
            // Туннель не открылся: не отказал ли сам прокси (403 и т.п.).
            Outcome::Tunnel => {
                let code = tokio::task::spawn_blocking(move || connect_code(port)).await.ok().flatten();
                (code.filter(|c| matches!(c, 401 | 403 | 407)).map_or(Outcome::Tunnel, Outcome::Refused), None)
            }
            o => (o, None),
        },
    }
}

/// Начало тела страницы (не больше BODY_PEEK): отказ по региону виден сразу.
/// Заголовки без страницы - ещё не «открывается»: данные встали посреди -
/// Stalled, оборвались - Broken. Так выглядит сеть хостинга, где первые
/// килобайты проходят, а дальше всё замирает.
async fn read_head(mut resp: reqwest::Response, idle: Duration) -> Result<String, Outcome> {
    let start = Instant::now();
    let mut buf: Vec<u8> = Vec::new();
    while buf.len() < BODY_PEEK {
        let left = BODY_MAX.saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        let wait = idle.min(left);
        match tokio::time::timeout(wait, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => buf.extend_from_slice(&chunk),
            Ok(Ok(None)) => break,
            Ok(Err(_)) => return Err(Outcome::Broken),
            // Кончился потолок, а не терпение: страница идёт, хоть и медленно.
            Err(_) if wait < idle => break,
            Err(_) => return Err(Outcome::Stalled),
        }
    }
    buf.truncate(BODY_PEEK);
    Ok(String::from_utf8_lossy(&buf).into_owned())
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

    /// Отказал сам прокси - причина про прокси, а не про сайт Claude.
    #[test]
    fn proxy_refusal_does_not_blame_claude() {
        let (ok, err) = classify_claude(&Outcome::Refused(403));
        let err = err.unwrap();
        assert!(!ok);
        assert!(err.starts_with("Прокси") && err.contains("ни при чём"), "{err}");
        let (ok, err) = classify_claude(&Outcome::Refused(407));
        let err = err.unwrap();
        assert!(!ok && err.starts_with("Прокси") && err.contains("логин и пароль или ваш IP"), "{err}");
        let (ok, err) = classify_claude(&Outcome::Stalled);
        assert!(!ok && err.unwrap().contains("замерла"));
    }

    #[test]
    fn status_line_code() {
        assert_eq!(status_code(b"HTTP/1.1 403 Forbidden\r\n\r\n"), Some(403));
        assert_eq!(status_code(b"HTTP/1.0 200 Connection established\r\n\r\n"), Some(200));
        assert_eq!(status_code(b"garbage"), None);
        assert_eq!(status_code(b""), None);
    }

    #[test]
    fn claude_entry_matches_policy() {
        assert_eq!(crate::claude_policy::PROXY_URL, format!("http://127.0.0.1:{CLAUDE_ENTRY}"));
    }

    /// Мост вернул отказ прокси на CONNECT - код виден.
    #[test]
    fn connect_code_reads_bridge_reply() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Some(Ok(mut s)) = l.incoming().next() {
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
            }
        });
        assert_eq!(connect_code(port), Some(403));
    }

    /// Сайт: заголовки и `sent` байт страницы, потом обрыв или тишина.
    fn page_server(sent: usize, then_close: bool) -> u16 {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Some(Ok(mut s)) = l.incoming().next() {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n");
                let _ = s.write_all(&vec![b'a'; sent]);
                if !then_close {
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        });
        port
    }

    async fn head_of(port: u16) -> Result<String, Outcome> {
        let resp = reqwest::Client::builder().no_proxy().build().unwrap().get(format!("http://127.0.0.1:{port}/")).send().await.unwrap();
        read_head(resp, Duration::from_millis(300)).await
    }

    /// Заголовки пришли, а страница встала - не «открывается» (раньше это
    /// засчитывалось как ответ сайта).
    #[tokio::test]
    async fn stalled_body_is_not_reached() {
        assert_eq!(head_of(page_server(16_000, false)).await, Err(Outcome::Stalled));
        assert_eq!(head_of(page_server(16_000, true)).await, Err(Outcome::Broken));
        let body = head_of(page_server(100_000, true)).await.unwrap();
        assert_eq!(body.len(), BODY_PEEK, "смотрим только начало страницы");
    }

    /// Живая проверка (сеть): cargo test live_reach -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_reach() {
        println!("{:?}", internet_check().await);
        println!("{:?}", claude_reach().await);
    }
}
