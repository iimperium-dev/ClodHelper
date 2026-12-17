use serde::{Deserialize, Serialize};
use url::Url;
#[allow(unused_imports)]
use tracing::warn;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ProxyConfig {
    pub url: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub label: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct ProxyCheckResult {
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub status_code: Option<u16>,
    pub error: Option<String>,
    pub ip: Option<String>,
    pub country_code: Option<String>,
    pub country_name: Option<String>,
    pub isp: Option<String>,
    /// Почему проверка не прошла - для понятной подсказки в мастере:
    /// "auth" - прокси не принял логин или пароль, "refused" - на этом
    /// адресе и порту никто не отвечает, "timeout" - не ответил вовремя,
    /// "protocol" - на порту другой протокол (например, SOCKS5 вместо HTTP),
    /// "denied" - прокси ответил 403: не оплачен или пускает только с
    /// разрешённых IP.
    /// Нет - проверка прошла или причина неизвестна (сервис проверки бывает
    /// недоступен или ограничивает запросы).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<&'static str>,
}

#[derive(Debug, Deserialize)]
struct IpApiResponse {
    status: String,
    query: Option<String>,
    #[serde(rename = "countryCode")]
    country_code: Option<String>,
    country: Option<String>,
    isp: Option<String>,
    message: Option<String>,
}

pub fn parse(input: &str) -> Result<ProxyConfig, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Пустая строка".into());
    }
    // Мост ≥1.8 умеет HTTP, HTTPS (TLS до прокси) и SOCKS5.
    let lower = trimmed.to_ascii_lowercase();
    let with_scheme = if ["http://", "https://", "socks5://", "socks5h://"]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        trimmed.to_string()
    } else if lower.contains("://") {
        return Err("Поддерживаются прокси http://, https:// и socks5://".into());
    } else {
        format!("http://{trimmed}")
    };

    let parsed = Url::parse(&with_scheme).map_err(|e| format!("Не получилось разобрать URL: {e}"))?;

    let host = parsed
        .host_str()
        .ok_or_else(|| "В URL не указан адрес (host)".to_string())?
        .to_string();
    let port = parsed
        .port()
        .ok_or_else(|| "В URL не указан порт (например, :8000)".to_string())?;
    let username = parsed.username().to_string();
    let password = parsed.password().unwrap_or("").to_string();

    if username.is_empty() || password.is_empty() {
        return Err("В URL нет логина или пароля. Формат: http://user:pass@host:port".into());
    }

    Ok(ProxyConfig {
        url: with_scheme,
        host,
        port,
        username,
        password,
        label: "Основной".to_string(),
    })
}

fn fail(error: impl Into<String>) -> ProxyCheckResult {
    ProxyCheckResult {
        reachable: false,
        latency_ms: None,
        status_code: None,
        error: Some(error.into()),
        ip: None,
        country_code: None,
        country_name: None,
        isp: None,
        cause: None,
    }
}

/// Причина сбоя запроса через прокси. reqwest различает таймаут и сбой
/// соединения, а ошибки SOCKS (hyper-util) наружу отдают только текстом,
/// поэтому смотрим и на текст всей цепочки ошибок.
fn cause_of(timeout: bool, connect: bool, chain: &str) -> Option<&'static str> {
    let c = chain.to_ascii_lowercase();
    if c.contains("credentials not accepted") || c.contains("does not support user/pass") {
        return Some("auth");
    }
    if timeout {
        return Some("timeout");
    }
    // Говорим SOCKS5 с HTTP-прокси, HTTP с SOCKS5-прокси или TLS с обычным:
    // ответ не разобрать.
    if c.contains("failed parsing server response")
        || c.contains("socks handshake")
        || c.contains("invalid http version")
        || c.contains("connection closed before message completed")
        || c.contains("corrupt message")
    {
        return Some("protocol");
    }
    // SOCKS5-сервер ответил, но сайт проверки не открыл («general server
    // failure», «connection not allowed», «host unreachable») или не
    // разрешилось имя сайта: сервер-то отвечает. reqwest такие ошибки тоже
    // относит к соединению, поэтому отсекаем их до «refused».
    let socks_tcp = c.contains("failed to create underlying connection");
    if (c.contains("socks error") && !socks_tcp) || c.contains("error resolving for socks proxy") {
        return None;
    }
    if connect {
        return Some("refused");
    }
    None
}

/// Текст ошибки со всеми вложенными причинами - для cause_of.
fn error_chain(e: &reqwest::Error) -> String {
    let mut out = format!("{e} | {e:?}");
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        out.push_str(" | ");
        out.push_str(&s.to_string());
        src = s.source();
    }
    out
}

/// ip-api.com отдаёт IP, страну и провайдера за один запрос - и заодно
/// проверяет, что прокси вообще работает (ходим на внешний хост).
const CHECK_URL: &str = "http://ip-api.com/json/?fields=status,message,query,countryCode,country,isp";

pub async fn check(url: &str) -> ProxyCheckResult {
    check_at(url, CHECK_URL, std::time::Duration::from_secs(10)).await
}

async fn check_at(url: &str, target: &str, timeout: std::time::Duration) -> ProxyCheckResult {
    let proxy = match reqwest::Proxy::all(url) {
        Ok(p) => p,
        Err(e) => return fail(format!("Неверный URL прокси: {e}")),
    };

    let client = match reqwest::Client::builder()
        .proxy(proxy)
        .timeout(timeout)
        .build()
    {
        Ok(c) => c,
        Err(e) => return fail(format!("Не удалось собрать клиент: {e}")),
    };

    let start = std::time::Instant::now();
    let resp = match client.get(target).send().await {
        Ok(r) => r,
        Err(e) => {
            let cause = cause_of(e.is_timeout(), e.is_connect(), &error_chain(&e));
            let msg = match cause {
                Some("auth") => "Прокси не принял логин или пароль".to_string(),
                Some("timeout") => format!("Прокси не ответил за {} секунд", timeout.as_secs()),
                Some("refused") => "Не удалось подключиться к прокси (проверьте адрес и порт)".to_string(),
                _ => format!("Ошибка: {e}"),
            };
            return ProxyCheckResult { cause, ..fail(msg) };
        }
    };

    let elapsed = start.elapsed().as_millis() as u64;
    let status_code = resp.status().as_u16();

    if !resp.status().is_success() {
        return ProxyCheckResult {
            reachable: false,
            latency_ms: Some(elapsed),
            status_code: Some(status_code),
            error: Some(format!("ip-api.com вернул код {status_code}")),
            ip: None,
            country_code: None,
            country_name: None,
            isp: None,
            // 407 - HTTP-прокси сам ответил, что логин или пароль не те;
            // 403 - не пустил (оплата, доступ по IP), как «Прокси отказал в
            // доступе» в проверке пула.
            cause: match status_code {
                407 => Some("auth"),
                403 => Some("denied"),
                _ => None,
            },
        };
    }

    let parsed: IpApiResponse = match resp.json().await {
        Ok(j) => j,
        Err(e) => return fail(format!("Не получилось разобрать ответ: {e}")),
    };

    if parsed.status != "success" {
        return fail(parsed.message.unwrap_or_else(|| "ip-api.com не смог определить IP".into()));
    }

    ProxyCheckResult {
        reachable: true,
        latency_ms: Some(elapsed),
        status_code: Some(status_code),
        error: None,
        ip: parsed.query,
        country_code: parsed.country_code.map(|c| c.to_lowercase()),
        country_name: parsed.country,
        isp: parsed.isp,
        cause: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    /// Цель проверки - IP-адрес: SOCKS5 без «h» резолвит имя сам, а в тестах
    /// сети нет. До неё запрос не доходит - отвечает подставной прокси.
    const TARGET: &str = "http://192.0.2.1/json";
    const IP_API_OK: &str = r#"{"status":"success","query":"203.0.113.7","countryCode":"FI","country":"Finland","isp":"Test"}"#;

    /// Подставной сервер на 127.0.0.1: каждое соединение - в handle.
    fn serve(handle: fn(TcpStream)) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || handle(s));
            }
        });
        port
    }

    /// Дочитать HTTP-запрос до пустой строки.
    fn read_request(s: &mut TcpStream) {
        let mut got = Vec::new();
        let mut b = [0u8; 1024];
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut b) {
                Ok(0) | Err(_) => return,
                Ok(n) => got.extend_from_slice(&b[..n]),
            }
        }
    }

    /// SOCKS5 с логином: приветствие, логин-пароль, CONNECT - до запроса.
    fn socks_handshake(s: &mut TcpStream, accept: bool) -> bool {
        socks_handshake_reply(s, accept, 0)
    }

    /// То же, а на CONNECT - ответ rep (0 - успех, 1 - «general server failure»).
    fn socks_handshake_reply(s: &mut TcpStream, accept: bool, rep: u8) -> bool {
        let mut b = [0u8; 512];
        if s.read(&mut b).unwrap_or(0) < 2 || b[0] != 5 {
            return false;
        }
        let _ = s.write_all(&[5, 2]);
        let _ = s.read(&mut b);
        if !accept {
            let _ = s.write_all(&[1, 1]);
            return false;
        }
        let _ = s.write_all(&[1, 0]);
        let _ = s.read(&mut b);
        let _ = s.write_all(&[5, rep, 0, 1, 127, 0, 0, 1, 0, 80]);
        rep == 0
    }

    fn reply_json(s: &mut TcpStream) {
        read_request(s);
        let _ = s.write_all(
            format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{IP_API_OK}", IP_API_OK.len()).as_bytes(),
        );
    }

    async fn check_local(url: String) -> ProxyCheckResult {
        check_at(&url, TARGET, Duration::from_secs(5)).await
    }

    #[test]
    fn cause_from_error_text() {
        assert_eq!(cause_of(false, true, "SOCKS error: credentials not accepted"), Some("auth"));
        assert_eq!(cause_of(true, false, "operation timed out"), Some("timeout"));
        assert_eq!(cause_of(false, false, "hyper: connection closed before message completed"), Some("protocol"));
        assert_eq!(cause_of(false, true, "SOCKS error: failed parsing server response"), Some("protocol"));
        assert_eq!(cause_of(false, true, "tcp connect error: No connection could be made (os error 10061)"), Some("refused"));
        assert_eq!(
            cause_of(false, true, "error connecting to socks proxy | SOCKS error: failed to create underlying connection | tcp connect error"),
            Some("refused")
        );
        // SOCKS5-сервер ответил, но сайт не открыл - это не «сервер не отвечает».
        assert_eq!(cause_of(false, true, "error connecting to socks proxy | SOCKS error: general server failure"), None);
        assert_eq!(cause_of(false, true, "error connecting to socks proxy | SOCKS error: host unreachable"), None);
        assert_eq!(cause_of(false, true, "error resolving for socks proxy | dns error"), None);
        assert_eq!(cause_of(false, false, "что-то другое"), None);
    }

    /// SOCKS5 принял логин, а на CONNECT ответил «general server failure» -
    /// сервер отвечает, причина неизвестна (не «проверьте адрес и порт»).
    #[tokio::test]
    async fn socks_server_failure_is_not_refused() {
        let port = serve(|mut s| {
            socks_handshake_reply(&mut s, true, 1);
        });
        let r = check_local(format!("socks5://u:p@127.0.0.1:{port}")).await;
        assert!(!r.reachable);
        assert_eq!(r.cause, None, "{r:?}");
    }

    /// HTTP-прокси ответил 407 - «не принял логин или пароль».
    #[tokio::test]
    async fn http_407_is_auth() {
        let port = serve(|mut s| {
            read_request(&mut s);
            let _ = s.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
        });
        let r = check_local(format!("http://u:bad@127.0.0.1:{port}")).await;
        assert!(!r.reachable);
        assert_eq!((r.status_code, r.cause), (Some(407), Some("auth")), "{r:?}");
    }

    /// HTTP-прокси ответил 403 - «отказал в доступе» (оплата, доступ по IP),
    /// а не «быстрая проверка не ответила».
    #[tokio::test]
    async fn http_403_is_denied() {
        let port = serve(|mut s| {
            read_request(&mut s);
            let _ = s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        });
        let r = check_local(format!("http://u:p@127.0.0.1:{port}")).await;
        assert!(!r.reachable);
        assert_eq!((r.status_code, r.cause), (Some(403), Some("denied")), "{r:?}");
    }

    /// На порту никого нет - «сервер не отвечает, проверьте адрес и порт».
    #[tokio::test]
    async fn closed_port_is_refused() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let r = check_local(format!("http://u:p@127.0.0.1:{port}")).await;
        assert_eq!(r.cause, Some("refused"), "{r:?}");
        let r = check_local(format!("socks5://u:p@127.0.0.1:{port}")).await;
        assert_eq!(r.cause, Some("refused"), "{r:?}");
    }

    /// Принял соединение и молчит - таймаут, а не «неизвестно».
    #[tokio::test]
    async fn silent_proxy_is_timeout() {
        let port = serve(|mut s| {
            read_request(&mut s);
            std::thread::sleep(Duration::from_secs(4));
        });
        let r = check_at(&format!("http://u:p@127.0.0.1:{port}"), TARGET, Duration::from_secs(1)).await;
        assert_eq!(r.cause, Some("timeout"), "{r:?}");
    }

    /// SOCKS5-прокси, а строка без схемы (значит, http): по HTTP он не
    /// отвечает - это не «неверный пароль» и не «закрытый порт». Мастер в
    /// таком случае тихо пробует socks5 - и тот проходит.
    #[tokio::test]
    async fn socks_server_spoken_http_then_socks() {
        let port = serve(|mut s| {
            let mut first = [0u8; 1];
            if s.peek(&mut first).is_ok() && first[0] != 5 {
                // Не SOCKS: дочитать и закрыть, как делают SOCKS-серверы.
                read_request(&mut s);
                return;
            }
            if socks_handshake(&mut s, true) {
                reply_json(&mut s);
            }
        });
        let r = check_local(format!("http://u:p@127.0.0.1:{port}")).await;
        assert!(!r.reachable);
        assert_eq!(r.cause, Some("protocol"), "{r:?}");
        let r = check_local(format!("socks5://u:p@127.0.0.1:{port}")).await;
        assert!(r.reachable, "{r:?}");
        assert_eq!((r.country_code.as_deref(), r.cause), (Some("fi"), None));
    }

    /// SOCKS5 не принял логин или пароль - тоже «auth».
    #[tokio::test]
    async fn socks_bad_password_is_auth() {
        let port = serve(|mut s| {
            socks_handshake(&mut s, false);
        });
        let r = check_local(format!("socks5://u:bad@127.0.0.1:{port}")).await;
        assert_eq!(r.cause, Some("auth"), "{r:?}");
        assert_eq!(r.error.as_deref(), Some("Прокси не принял логин или пароль"));
    }

    /// Указан socks5://, а на порту HTTP-прокси - «другой протокол».
    #[tokio::test]
    async fn socks_to_http_proxy_is_protocol() {
        let port = serve(|mut s| {
            let mut b = [0u8; 64];
            let _ = s.read(&mut b);
            let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        });
        let r = check_local(format!("socks5://u:p@127.0.0.1:{port}")).await;
        assert_eq!(r.cause, Some("protocol"), "{r:?}");
    }

    /// Рабочий HTTP-прокси - страна, без причины.
    #[tokio::test]
    async fn working_http_proxy() {
        let port = serve(|mut s| reply_json(&mut s));
        let r = check_local(format!("http://u:p@127.0.0.1:{port}")).await;
        assert!(r.reachable, "{r:?}");
        assert_eq!((r.ip.as_deref(), r.cause), (Some("203.0.113.7"), None));
    }
}
