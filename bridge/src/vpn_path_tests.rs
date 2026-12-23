// Запасной путь через VPN на поддельных прокси: у «мимо VPN» и «через VPN»
// свои адреса (bypass::fake), поэтому видно, каким путём пошло соединение.
// Настоящую таблицу маршрутов тесты не смотрят: на машине может быть свой VPN.
// Подключается из main.rs через include! внутри mod tests.

use super::*;
use crate::bypass::fake::{self, Fail, Net};
use std::time::SystemTime;

const OK: &[u8] = b"HTTP/1.1 200 Connection Established\r\n\r\n";
const REQ: &str = "CONNECT claude.ai:443 HTTP/1.1\r\nHost: claude.ai:443\r\n\r\n";
const R407: &[u8] = b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n";

#[derive(Clone, Copy)]
enum Act {
    /// Принял TCP и молчит.
    Silent,
    /// Принял и сразу закрыл.
    Drop,
    /// Дождался запроса, ответил и закрыл.
    Say(&'static [u8]),
    /// Молчит на запросы к этому сайту, остальным отвечает 200.
    SilentFor(&'static str),
    /// Ответил 200 и дальше отвечает тем же, что получил.
    Echo,
    /// Прочитал всё, что пришло, и закрыл, не ответив.
    Swallow,
}

struct Proxy {
    addr: SocketAddr,
    act: Arc<Mutex<Act>>,
    hits: Arc<AtomicU64>,
    /// Всё, что прокси получил.
    seen: Arc<Mutex<Vec<u8>>>,
}

async fn read_into(s: &mut TcpStream, seen: &Mutex<Vec<u8>>) {
    let mut b = [0u8; 4096];
    while let Ok(n) = s.read(&mut b).await {
        if n == 0 {
            break;
        }
        seen.lock().unwrap().extend_from_slice(&b[..n]);
    }
}

impl Proxy {
    async fn start(act: Act) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p = Proxy {
            addr: listener.local_addr().unwrap(),
            act: Arc::new(Mutex::new(act)),
            hits: Arc::default(),
            seen: Arc::default(),
        };
        let (act, hits, seen) = (p.act.clone(), p.hits.clone(), p.seen.clone());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                hits.fetch_add(1, Ordering::Relaxed);
                let act = *act.lock().unwrap();
                let seen = seen.clone();
                tokio::spawn(async move {
                    let head = |h: Result<Vec<u8>, String>| {
                        let h = h.unwrap_or_default();
                        seen.lock().unwrap().extend_from_slice(&h);
                        h
                    };
                    match act {
                        Act::Drop => {}
                        Act::Silent => {
                            let _ = timeout(IO_WAIT, read_into(&mut s, &seen)).await;
                        }
                        Act::Swallow => {
                            let _ = timeout(Duration::from_millis(200), read_into(&mut s, &seen)).await;
                        }
                        Act::Say(r) => {
                            head(read_head_within(&mut s, IO_WAIT).await);
                            let _ = s.write_all(r).await;
                        }
                        Act::SilentFor(site) => {
                            let h = head(read_head_within(&mut s, IO_WAIT).await);
                            if String::from_utf8_lossy(&h).contains(site) {
                                tokio::time::sleep(IO_WAIT).await;
                            } else {
                                let _ = s.write_all(OK).await;
                            }
                        }
                        Act::Echo => {
                            head(read_head_within(&mut s, IO_WAIT).await);
                            let _ = s.write_all(OK).await;
                            let (mut r, mut w) = s.split();
                            let _ = tokio::io::copy(&mut r, &mut w).await;
                        }
                    }
                });
            }
        });
        p
    }

    fn set(&self, act: Act) {
        *self.act.lock().unwrap() = act;
    }

    fn hits(&self) -> u64 {
        self.hits.load(Ordering::Relaxed)
    }

    /// Сколько раз прокси получил эти байты.
    fn count(&self, what: &str) -> usize {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).matches(what).count()
    }
}

fn net(direct: &Proxy, vpn: &Proxy, name: &'static str) -> Net {
    let n = Net::new(direct.addr, vpn.addr, name);
    fake::set(Some(n));
    n
}

/// Туннель подставной сети - одобренный (как его пишет программа: имя, номер
/// и поколение из /healthz).
fn approved() -> Option<TunnelRule> {
    let gen = crate::bypass::observe();
    fake::get().map(|n| TunnelRule { name: n.name.into(), index: Some(n.index), gen: Some(gen) })
}

/// Одобрение туннеля подставной сети текстом rules-файла.
fn approved_json() -> String {
    let t = approved().unwrap();
    format!(r#"{{"name":"{}","index":{},"gen":{}}}"#, t.name, t.index.unwrap(), t.gen.unwrap())
}

/// Включить запасной путь и одобрить туннель подставной сети, как программа.
fn vpn_on(state: &State) {
    let tunnel = approved();
    edit_rules(state, |r| {
        r.vpn.on = true;
        r.vpn.tunnel = tunnel;
    });
}

/// Мост с одним прокси `scheme`, двумя путями до него и включённым запасным путём.
async fn bridge(scheme: &str, direct: Act, vpn: Act) -> (Arc<State>, Proxy, Proxy) {
    let (d, v) = (Proxy::start(direct).await, Proxy::start(vpn).await);
    net(&d, &v, "wg0");
    let up = parse_upstream(&format!("{scheme}://user:secret@proxy.test:8080")).unwrap();
    let st = Arc::new(test_state(RoutingPolicy::Fixed(0), vec![up]));
    vpn_on(&st);
    (st, d, v)
}

async fn ask(state: &Arc<State>, req: &str) -> String {
    String::from_utf8_lossy(&single_request(state.clone(), req.into()).await).to_string()
}

fn health(state: &State) -> serde_json::Value {
    serde_json::from_str(&healthz_json(state)).unwrap()
}

fn route(state: &State) -> serde_json::Value {
    health(state)["upstreams"][0]["route"].clone()
}

async fn tick(state: &Arc<State>, now: Instant, wall: SystemTime) {
    route_tick(state, &state.rules.get(), now, wall).await;
}

/// Перешли на VPN: прямо молчит, через VPN отвечает, два запроса.
async fn switched(st: &Arc<State>) {
    assert!(ask(st, REQ).await.starts_with("HTTP/1.1 200"));
    assert!(ask(st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(route(st)["path"], "vpn");
}

#[tokio::test]
async fn silent_direct_path_is_retried_once_through_vpn_then_switches() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(OK)).await;
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!((d.hits(), v.hits()), (1, 1), "один повтор, тот же прокси");
    assert_eq!(route(&st)["path"], "direct", "одной неудачи мало");
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    let r = route(&st);
    assert_eq!((r["path"].as_str(), r["switched"].as_bool()), (Some("vpn"), Some(true)));
    assert_eq!(r["switch_id"], 1);
    assert_eq!(r["direct"]["ok"], false);
    assert_eq!(r["direct"]["stage"], "silent");
    assert_eq!(r["vpn"]["ok"], true);
    assert!(r["since_sec"].as_u64().is_some());
    assert!(!r.to_string().contains("secret"));
    // Дальше сразу через VPN, прямой путь клиент не ждёт.
    ask(&st, REQ).await;
    assert_eq!((d.hits(), v.hits()), (2, 3));
    assert_eq!(st.upstreams[0].fail.load(Ordering::Relaxed), 0, "прокси жив");
}

#[tokio::test]
async fn broken_handshake_goes_through_vpn() {
    for scheme in ["http", "https", "socks5"] {
        let (st, d, v) = bridge(scheme, Act::Drop, Act::Drop).await;
        assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"), "{scheme}");
        assert_eq!((d.hits(), v.hits()), (1, 1), "{scheme}: оба пути по разу, третьего захода нет");
        assert_eq!(route(&st)["via_failed"], true, "{scheme}");
    }
    let (st, _, v) = bridge("http", Act::Drop, Act::Say(OK)).await;
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(v.hits(), 1);
}

#[tokio::test]
async fn silent_tls_and_socks_go_through_vpn() {
    for (scheme, stage) in [("https", "tls"), ("socks5", "socks")] {
        let (st, _, v) = bridge(scheme, Act::Silent, Act::Silent).await;
        ask(&st, REQ).await;
        assert_eq!(v.hits(), 1, "{scheme}");
        assert_eq!(route(&st)["direct"]["stage"], stage, "{scheme}");
    }
}

#[tokio::test]
async fn proxy_refusals_never_go_through_vpn() {
    for (answer, ok) in [
        (R407, false),
        // 429 - лимит соединений у поставщика: прокси жив, путь доказан.
        (&b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n"[..], true),
        (b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n", false),
        (b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n", true),
    ] {
        let (st, _, v) = bridge("http", Act::Say(answer), Act::Say(OK)).await;
        for _ in 0..3 {
            let got = ask(&st, REQ).await;
            assert_eq!(got.as_bytes(), answer, "ответ прокси - клиенту как есть");
        }
        assert_eq!(v.hits(), 0);
        let r = route(&st);
        assert_eq!((r["path"].as_str(), r["direct"]["ok"].as_bool()), (Some("direct"), Some(ok)));
        assert_eq!(r["via_failed"], false);
    }
}

#[tokio::test]
async fn socks_login_refusal_never_goes_through_vpn() {
    // Прокси просит логин и отклоняет его.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let mut b = [0u8; 64];
            let _ = s.read(&mut b).await;
            let _ = s.write_all(&[5, 2]).await;
            let _ = s.read(&mut b).await;
            let _ = s.write_all(&[1, 1]).await;
        }
    });
    let (st, _, v) = bridge("socks5", Act::Drop, Act::Echo).await;
    fake::set(Some(Net::new(addr, v.addr, "wg0")));
    ask(&st, REQ).await;
    assert_eq!(v.hits(), 0);
    assert_eq!(route(&st)["direct"]["stage"], "refused", "прокси ответил, путь цел");
}

/// M2: отказ прокси через VPN (пускает только с домашнего адреса) - не
/// удача пути. Перехода нет, клиенту - причина прямого пути.
#[tokio::test]
async fn refusal_on_the_vpn_path_is_not_a_path_success() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(R407)).await;
    for _ in 0..2 {
        assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    }
    let r = route(&st);
    assert_eq!(r["path"], "direct");
    assert_eq!((r["via_failed"].as_bool(), r["via_refused"].as_bool()), (Some(true), Some(true)));
    assert_eq!(r["vpn"]["stage"], "refused");
    assert_eq!(v.hits(), 1, "отказ через VPN - пауза запасного пути");
    assert_eq!(d.hits(), 2, "в паузе - одна попытка прямо, без второго захода");
    let errors = health(&st)["last_errors"].to_string();
    assert!(errors.contains("молчит"), "{errors}");
    assert!(!errors.contains("407"), "неправды про пароль нет: {errors}");
    assert_eq!(health(&st)["vpn_route"]["stats"]["switches"], 0);
}

/// M3: молчание на CONNECT из-за одного сайта не закрывает запасной путь
/// для всего прокси.
#[tokio::test]
async fn silent_site_does_not_close_the_spare_path() {
    let (st, _, v) = bridge("http", Act::Silent, Act::SilentFor("dead.site")).await;
    let dead = "CONNECT dead.site:443 HTTP/1.1\r\nHost: dead.site:443\r\n\r\n";
    assert!(ask(&st, dead).await.starts_with("HTTP/1.1 502"));
    assert_eq!(route(&st)["via_failed"], false, "один сайт - не путь");
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"), "другой сайт идёт через VPN");
    assert_eq!(route(&st)["path"], "vpn");
    assert_eq!(v.hits(), 2);
}

/// M4: мёртвый закреплённый прокси - по разу каждым путём, без третьего
/// таймаута.
#[tokio::test]
async fn dead_pinned_proxy_has_no_third_timeout() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Silent).await;
    let t0 = Instant::now();
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits(), v.hits()), (1, 1));
    // Два пути по UPSTREAM_REPLY_TIMEOUT (в тестах 300 мс), не три.
    assert!(t0.elapsed() < UPSTREAM_REPLY_TIMEOUT * 3 + Duration::from_millis(500), "{:?}", t0.elapsed());
}

#[tokio::test]
async fn dead_on_both_paths_is_an_error_and_never_goes_around_the_proxy() {
    // Цель доступна напрямую: если бы мост пошёл мимо прокси, он бы попал сюда.
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    let (st, d, v) = bridge("http", Act::Silent, Act::Drop).await;
    let got = ask(&st, &format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n")).await;
    assert!(got.starts_with("HTTP/1.1 502"), "{got}");
    assert_no_connection(&target).await;
    assert_eq!((d.hits(), v.hits()), (1, 1), "через VPN - один раз, потом пауза");
    ask(&st, REQ).await;
    assert_eq!(v.hits(), 1, "пауза ещё идёт");
    let r = route(&st);
    assert_eq!((r["path"].as_str(), r["via_failed"].as_bool()), (Some("direct"), Some(true)));
}

/// Обещание: мимо прокси мост не ходит ни при каком сочетании путей.
#[tokio::test]
async fn never_goes_around_the_proxy_on_any_path() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = origin.local_addr().unwrap().port();
    let acts = [Act::Silent, Act::Drop, Act::Say(R407), Act::Say(OK)];
    let connect = format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    let plain = format!("POST http://127.0.0.1:{port}/x HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 2\r\n\r\nhi");
    for (scheme, reqs) in [("http", vec![&connect, &plain]), ("socks5", vec![&connect, &plain]), ("https", vec![&connect])] {
        for direct in acts {
            for vpn in acts {
                for req in &reqs {
                    let (st, _, _) = bridge(scheme, direct, vpn).await;
                    let _ = timeout(Duration::from_secs(5), single_request(st.clone(), (*req).clone())).await;
                    assert_no_connection(&origin).await;
                }
            }
        }
    }
}

/// Обещание: обычный HTTP, байты которого дошли до прокси, другим путём не
/// повторяется (POST сделал бы действие дважды).
#[tokio::test]
async fn plain_request_that_reached_the_proxy_is_never_sent_twice() {
    let (st, d, v) = bridge("http", Act::Swallow, Act::Echo).await;
    let post = "POST http://example.org/pay HTTP/1.1\r\nHost: example.org\r\nContent-Length: 11\r\n\r\npayload-123";
    let _ = ask(&st, post).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(d.count("payload-123") + v.count("payload-123"), 1, "тело ушло ровно один раз");
    assert_eq!(v.hits(), 0);
    let _ = ask(&st, post).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(v.hits(), 0, "и во второй раз тоже");
}

/// Обычный HTTP, когда прямой TCP не открылся: ровно один запрос через VPN.
#[tokio::test]
async fn plain_http_goes_through_vpn_exactly_once() {
    let page = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(page)).await;
    fake::set(Some(Net { fail: Some(Fail::Refused), ..Net::new(d.addr, v.addr, "wg0") }));
    let got = ask(&st, "GET http://example.org/a HTTP/1.1\r\nHost: example.org\r\n\r\n").await;
    assert!(got.starts_with("HTTP/1.1 200 OK"), "{got}");
    assert_eq!((d.hits(), v.hits()), (0, 1));
    assert_eq!(v.count("GET http://example.org/a"), 1);
}

/// 20 соединений разом: один переход, ни одной двойной отправки.
#[tokio::test]
async fn many_connections_at_once_switch_once() {
    let (st, _, v) = bridge("http", Act::Silent, Act::Say(OK)).await;
    for wave in 0..2 {
        let tasks: Vec<_> = (0..20).map(|_| tokio::spawn(single_request(st.clone(), REQ.into()))).collect();
        for t in tasks {
            assert!(t.await.unwrap().starts_with(b"HTTP/1.1 200"), "волна {wave}");
        }
    }
    assert_eq!(route(&st)["switch_id"], 1);
    assert_eq!(health(&st)["vpn_route"]["events"].as_array().unwrap().len(), 1);
    assert_eq!(v.hits(), 40);

    // Обычный HTTP: прямой TCP не открывается, каждый GET - через VPN ровно раз.
    let page = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(page)).await;
    fake::set(Some(Net { fail: Some(Fail::Refused), ..Net::new(d.addr, v.addr, "wg0") }));
    let tasks: Vec<_> = (0..20)
        .map(|n| tokio::spawn(single_request(st.clone(), format!("GET http://example.org/{n} HTTP/1.1\r\nHost: example.org\r\n\r\n"))))
        .collect();
    for t in tasks {
        t.await.unwrap();
    }
    assert_eq!(v.hits(), 20);
    for n in 0..20 {
        assert_eq!(v.count(&format!("GET http://example.org/{n} ")), 1, "GET {n}");
    }
}

#[test]
fn plain_http_that_may_have_been_sent_never_changes_path() {
    use vpn_route::stage;
    let sent = AttemptErr::path(stage::CLOSED, "обрыв").sent();
    assert!(!sent.other_path_ok(false), "POST мог дойти");
    assert!(sent.other_path_ok(true), "CONNECT повторять можно");
    assert!(AttemptErr::path(stage::TCP, "нет ответа").other_path_ok(false), "ещё ничего не ушло");
    assert!(!AttemptErr::refused("отказ").other_path_ok(true), "отказ прокси");
    assert!(!AttemptErr::own("наше").other_path_ok(true), "наша ошибка");
}

/// Выключено - как 1.19: те же пути (гонка 1.0 в bypass), ни поиска двух
/// путей, ни фонового круга, ни следа в route.
#[tokio::test]
async fn disabled_setting_behaves_as_before() {
    let (d, v) = (Proxy::start(Act::Silent).await, Proxy::start(Act::Say(OK)).await);
    net(&d, &v, "wg0");
    let up = parse_upstream("http://user:secret@proxy.test:8080").unwrap();
    let st = Arc::new(test_state(RoutingPolicy::Fixed(0), vec![up]));
    let calls = fake::PATHS_CALLS.with(|c| c.get());
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits(), v.hits()), (2, 0), "как раньше: две попытки мимо VPN");
    assert_eq!(fake::PATHS_CALLS.with(|c| c.get()), calls, "два пути не искали");
    tick(&st, Instant::now(), SystemTime::now()).await;
    assert!(!st.vpn.looping.load(Ordering::SeqCst), "фонового круга нет");
    let r = route(&st);
    assert_eq!((r["path"].as_str(), r["switch_id"].as_u64()), (Some("direct"), Some(0)));
    assert!(r["direct"].is_null() && r["vpn"].is_null());
    assert!(!st.upstreams[0].route.active());
    assert_eq!(health(&st)["vpn_route"]["enabled"], false);
    assert_eq!(health(&st)["vpn_route"]["usable"], false);
    // Решений прошлого запуска при выключенной настройке не восстанавливаем.
    restore_routes(&st).await;
    assert!(!st.upstreams[0].route.active());
    assert_eq!(fake::PATHS_CALLS.with(|c| c.get()), calls);
}

/// Выключено: гонка 1.0 на уровне TCP остаётся как была - мимо VPN не
/// открылось, обычный путь (через VPN) открылся.
#[tokio::test]
async fn disabled_setting_keeps_the_old_tcp_race() {
    let (d, v) = (Proxy::start(Act::Say(OK)).await, Proxy::start(Act::Say(OK)).await);
    fake::set(Some(Net { fail: Some(Fail::Refused), ..Net::new(d.addr, v.addr, "wg0") }));
    let up = parse_upstream("http://proxy.test:8080").unwrap();
    let st = Arc::new(test_state(RoutingPolicy::Fixed(0), vec![up]));
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(v.hits(), 1);
    assert_eq!(health(&st)["vpn_bypass"]["ok"], false, "как в 1.0: мимо VPN не пускает");
    assert_eq!(route(&st)["path"], "direct", "запасной путь ни при чём");
}

/// M5: VPN пропал на пару секунд (переподключение) - решение остаётся;
/// пропал надолго - забыто. /healthz всё это время показывает само решение,
/// а что туннеля нет - отдельно (vpn_route.tunnel, usable): короткое
/// переподключение для программы не переход (D1).
#[tokio::test]
async fn short_vpn_reconnect_keeps_the_switch() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(OK)).await;
    switched(&st).await;
    let n = fake::get().unwrap();
    let (t, w) = (Instant::now(), SystemTime::now());
    fake::set(None);
    let h = health(&st);
    assert_eq!(h["upstreams"][0]["route"]["path"], "vpn", "решение то же, VPN нет на миг");
    assert_eq!(h["upstreams"][0]["route"]["switch_id"], 1);
    assert!(h["vpn_route"]["tunnel"].is_null());
    assert_eq!(h["vpn_route"]["usable"], false);
    tick(&st, t, w).await;
    assert_eq!(route(&st)["path"], "vpn");
    fake::set(Some(n));
    crate::bypass::observe();
    assert_eq!(health(&st)["vpn_route"]["usable"], false, "после перерыва - новое поколение, ждём одобрения");
    // Программа заметила новое поколение (TunnelSig) и одобрила туннель заново.
    vpn_on(&st);
    tick(&st, t + Duration::from_secs(10), w).await;
    let before = d.hits();
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(d.hits(), before, "сразу через VPN, без волн");
    let h = health(&st);
    assert_eq!(h["upstreams"][0]["route"]["switch_id"], 1, "смены не было");
    assert_eq!(h["vpn_route"]["events"].as_array().unwrap().len(), 1, "событий нет, кроме перехода");
    assert_eq!(h["vpn_route"]["usable"], true);

    fake::set(None);
    tick(&st, t + Duration::from_secs(20), w).await;
    assert_eq!(route(&st)["path"], "vpn", "ещё ждём");
    tick(&st, t + Duration::from_secs(60), w).await;
    let h = health(&st);
    let events = h["vpn_route"]["events"].as_array().unwrap();
    assert_eq!(events.last().unwrap()["stage"], "vpn_gone");
    assert_eq!(h["upstreams"][0]["route"]["path"], "direct", "забыли - решение прямое");
    assert_eq!(h["upstreams"][0]["route"]["switch_id"], 2);
    // Включили другой: опыт прежнего не в счёт, снова сначала прямо.
    let d2 = Proxy::start(Act::Say(OK)).await;
    let via = v.hits();
    net(&d2, &v, "tun-other");
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!((d2.hits(), v.hits()), (1, via));
    assert_eq!(route(&st)["switch_id"], 2);
}

/// Другая сеть (другой шлюз) на том же адаптере: решение не переносится.
#[tokio::test]
async fn new_network_starts_with_direct_again() {
    let (st, d, _) = bridge("http", Act::Silent, Act::Say(OK)).await;
    switched(&st).await;
    let n = fake::get().unwrap();
    fake::set(Some(Net { gateway: "gw-cafe", ..n }));
    let before = d.hits();
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(d.hits(), before + 1, "сначала прямо");
    let h = health(&st);
    let last = h["vpn_route"]["events"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((last["to"].as_str(), last["stage"].as_str()), (Some("direct"), Some("network")));
}

/// Компьютер проснулся: решение «через VPN» сброшено, сначала прямо.
#[tokio::test]
async fn resume_starts_with_direct_again() {
    let (st, d, _) = bridge("http", Act::Silent, Act::Say(OK)).await;
    switched(&st).await;
    let (t, w) = (Instant::now(), SystemTime::now());
    tick(&st, t, w).await;
    tick(&st, t + Duration::from_secs(10), w + Duration::from_secs(8 * 3600)).await;
    assert_eq!(route(&st)["path"], "direct");
    let before = d.hits();
    ask(&st, REQ).await;
    assert_eq!(d.hits(), before + 1);
    let h = health(&st);
    assert!(h["vpn_route"]["events"].as_array().unwrap().iter().any(|e| e["stage"] == "resume"));
}

#[tokio::test]
async fn vpn_path_dies_and_direct_is_used() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(OK)).await;
    switched(&st).await;
    d.set(Act::Say(OK));
    v.set(Act::Drop);
    for path in ["vpn", "direct"] {
        assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"), "клиент обрыва не видит");
        assert_eq!(route(&st)["path"], path);
    }
}

#[tokio::test]
async fn returns_to_direct_by_probes_and_keeps_open_connections() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Echo).await;
    switched(&st).await;
    // Открытое соединение через VPN.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let s2 = st.clone();
    tokio::spawn(async move {
        let (c, _) = listener.accept().await.unwrap();
        handle(c, s2, Arc::new(Semaphore::new(MAX_CONNECTIONS))).await;
    });
    let mut live = TcpStream::connect(addr).await.unwrap();
    live.write_all(REQ.as_bytes()).await.unwrap();
    read_head_within(&mut live, IO_WAIT).await.unwrap();

    // Отказ прокси на прямом пути - не возврат (M2).
    d.set(Act::Say(R407));
    let w = SystemTime::now();
    let mut at = Instant::now();
    for _ in 0..3 {
        at += Duration::from_secs(70);
        let before = d.hits();
        tick(&st, at, w).await;
        wait_until(|| d.hits() > before).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(route(&st)["path"], "vpn", "407 мимо VPN - не повод возвращаться");

    d.set(Act::Say(OK));
    let via = v.hits();
    for n in 1..=3u64 {
        at += Duration::from_secs(70);
        let before = d.hits();
        tick(&st, at, w).await;
        wait_until(|| d.hits() > before && (n < 3 || route(&st)["path"] == "direct")).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(route(&st)["path"], if n < 3 { "vpn" } else { "direct" }, "проверка {n}");
    }
    assert_eq!(v.hits(), via, "проверка идёт только прямо");
    live.write_all(b"ping").await.unwrap();
    let mut b = [0u8; 4];
    timeout(IO_WAIT, live.read_exact(&mut b)).await.unwrap().unwrap();
    assert_eq!(&b, b"ping", "открытое соединение живо");
    let h = health(&st);
    let last = h["vpn_route"]["events"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((last["to"].as_str(), last["stage"].as_str()), (Some("direct"), Some("probe")));
}

async fn wait_until(mut done: impl FnMut() -> bool) {
    for _ in 0..300 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn proxy_excluded_in_happ_is_not_tried_through_it() {
    let (d, v) = (Proxy::start(Act::Silent).await, Proxy::start(Act::Say(OK)).await);
    net(&d, &v, "happ-tun");
    let up = parse_upstream("http://Excluded.Test:8080").unwrap();
    let st = Arc::new(test_state(RoutingPolicy::Fixed(0), vec![up]));
    let tunnel = approved();
    edit_rules(&st, |r| r.vpn = VpnRules { tunnel, ..VpnRules::of(Some(true), Some(vec![" excluded.test. ".into()])) });
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits(), v.hits()), (2, 0), "как без запасного пути");
    assert_eq!(route(&st)["excluded_in_happ"], true);
    // Исключения сняли (или включили не Happ) - запасной путь работает.
    edit_rules(&st, |r| r.vpn.direct_hosts.clear());
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(route(&st)["excluded_in_happ"], false);
}

/// M6: адрес из fake-ip VPN - прямого пути нет, идём через VPN сразу и
/// честно говорим почему.
#[tokio::test]
async fn fake_ip_address_goes_through_vpn_and_says_why() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(OK)).await;
    fake::set(Some(Net { class: Some("fake_ip"), ..fake::get().unwrap() }));
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!((d.hits(), v.hits()), (0, 1), "прямо не пробуем");
    let r = route(&st);
    assert_eq!((r["path"].as_str(), r["direct_unknown"].as_str()), (Some("vpn"), Some("fake_ip")));
    let (t, w) = (Instant::now(), SystemTime::now());
    tick(&st, t, w).await;
    tick(&st, t + Duration::from_secs(3600), w).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(d.hits(), 0, "проверять прямой путь нечем");
    assert_eq!(health(&st)["vpn_route"]["events"][0]["stage"], "fake_ip");
}

/// Прокси только с IPv6: запасной путь не применим, мост идёт как раньше и говорит почему.
#[tokio::test]
async fn ipv6_only_proxy_is_outside_the_feature() {
    let (st, d, v) = bridge("http", Act::Say(OK), Act::Say(OK)).await;
    fake::set(Some(Net { class: Some("ipv6"), ..fake::get().unwrap() }));
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!((d.hits(), v.hits()), (1, 0));
    let r = route(&st);
    assert_eq!((r["path"].as_str(), r["direct_unknown"].as_str()), (Some("direct"), Some("ipv6")));
}

/// VPN с kill switch: привязанный к Wi-Fi сокет отказан сразу. Это не
/// беда прокси: сразу через VPN, причина - vpn_blocks_direct.
#[tokio::test]
async fn vpn_kill_switch_goes_through_vpn_at_once() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(OK)).await;
    fake::set(Some(Net { fail: Some(Fail::Vpn), ..fake::get().unwrap() }));
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    let r = route(&st);
    assert_eq!((r["path"].as_str(), r["direct_unknown"].as_str()), (Some("vpn"), Some("vpn_blocks_direct")));
    assert_eq!(r["direct"]["stage"], "vpn_blocks_direct");
    assert_eq!((d.hits(), v.hits()), (0, 1));
    assert_eq!(health(&st)["vpn_route"]["events"][0]["stage"], "vpn_blocks_direct");
}

/// M7: события и счётчики в /healthz - коды, без адресов и текста ОС.
#[tokio::test]
async fn healthz_has_events_and_codes_without_addresses() {
    let (st, _, _) = bridge("http", Act::Silent, Act::Say(OK)).await;
    switched(&st).await;
    let h = health(&st);
    let vr = &h["vpn_route"];
    assert_eq!(vr["enabled"], true);
    assert_eq!(vr["tunnel"], "wg0");
    assert_eq!(vr["tunnels"], 1);
    let e = &vr["events"][0];
    assert_eq!((e["upstream"].as_u64(), e["from"].as_str(), e["to"].as_str()), (Some(0), Some("direct"), Some("vpn")));
    assert_eq!(e["stage"], "silent");
    assert!(e["age_sec"].as_u64().is_some());
    assert_eq!(vr["stats"]["switches"], 1);
    assert_eq!(vr["stats"]["to_vpn"], 1);
    assert_eq!(vr["stats"]["tunnel_ok"], 2);
    let r = route(&st).to_string();
    for bad in ["127.0.0.1", "proxy.test", "reason", "secret"] {
        assert!(!r.contains(bad) && !vr.to_string().contains(bad), "{bad}: {r}");
    }
    // Нет поддержки на системе (Linux) - поля нет по смыслу: null.
    assert!(vpn_route_json(&st, &st.rules.get(), None, false).is_null());
}

/// Решение «через VPN» переживает перезапуск моста (файл без адресов).
#[tokio::test]
async fn route_decision_survives_bridge_restart() {
    let dir = std::env::temp_dir().join(format!("clod-vpn-store-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(ROUTE_STORE);
    let (d, v) = (Proxy::start(Act::Silent).await, Proxy::start(Act::Say(OK)).await);
    net(&d, &v, "wg0");
    let make = || {
        let up = parse_upstream("http://user:secret@proxy.test:8080").unwrap();
        let mut s = test_state(RoutingPolicy::Fixed(0), vec![up]);
        s.vpn = Arc::new(vpn_route::Shared::new(Some(file.clone())));
        let s = Arc::new(s);
        vpn_on(&s);
        s
    };
    let st = make();
    switched(&st).await;
    assert!(!file.exists(), "соединения файл не пишут");
    tick(&st, Instant::now(), SystemTime::now()).await;
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("proxy.test") && !text.contains("127.0.0.1"), "{text}");

    // Перезапуск: тот же прокси, та же сеть. Одобрение прошлого запуска к
    // новому не подходит (поколение туннеля новое): решение ждёт, соединения
    // идут как в 1.0, файл не трогаем.
    let stale = approved();
    crate::bypass::restart();
    let st2 = make();
    for u in st2.upstreams.iter() {
        u.route.seed(&u.ident, &st2.vpn.load());
    }
    let fresh = st2.rules.get();
    assert_ne!(fresh.vpn.tunnel, stale);
    edit_rules(&st2, |r| r.vpn.tunnel = stale.clone());
    restore_routes(&st2).await;
    tick(&st2, Instant::now(), SystemTime::now()).await;
    let r = route(&st2);
    assert_eq!((r["path"].as_str(), r["restored"].as_bool()), (Some("direct"), Some(false)), "чужое поколение");
    // Программа одобрила туннель этого запуска: решение применяется сразу,
    // до первого соединения. Первый же взгляд программы видит restored, а не
    // переход, и переходом это не считает (D1).
    let before = st2.rules.get();
    st2.rules.set((*fresh).clone());
    vpn_setting_changed(&st2, &before, &st2.rules.get());
    for _ in 0..50 {
        if route(&st2)["restored"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let r = route(&st2);
    assert_eq!((r["path"].as_str(), r["restored"].as_bool(), r["switch_id"].as_u64()), (Some("vpn"), Some(true), Some(0)));
    assert!(r["since_sec"].as_u64().is_some_and(|s| s < 60), "программа видит, что переход был недавно");
    assert_eq!(health(&st2)["vpn_route"]["events"].as_array().unwrap().len(), 0, "восстановление - не переход");
    let before = d.hits();
    assert!(ask(&st2, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(d.hits(), before, "сразу через VPN");
    assert_eq!(route(&st2)["switch_id"], 0);

    // VPN при старте ещё нет: решение ждёт и применяется фоновым кругом, как
    // только VPN появился, - тоже без соединения.
    let st3 = make();
    for u in st3.upstreams.iter() {
        u.route.seed(&u.ident, &st3.vpn.load());
    }
    let n = fake::get().unwrap();
    fake::set(None);
    restore_routes(&st3).await;
    assert_eq!(route(&st3)["path"], "direct");
    fake::set(Some(n));
    vpn_on(&st3);
    tick(&st3, Instant::now(), SystemTime::now()).await;
    let r = route(&st3);
    assert_eq!((r["path"].as_str(), r["restored"].as_bool()), (Some("vpn"), Some(true)));

    // Туннель не тот, что одобрила программа, - решение не восстанавливается.
    let st4 = make();
    for u in st4.upstreams.iter() {
        u.route.seed(&u.ident, &st4.vpn.load());
    }
    fake::set(Some(Net { index: 21, ..n }));
    restore_routes(&st4).await;
    tick(&st4, Instant::now(), SystemTime::now()).await;
    assert_eq!((route(&st4)["path"].as_str(), route(&st4)["restored"].as_bool()), (Some("direct"), Some(false)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Один адрес с разными логинами - разные прокси (D3): решение одного не
/// достаётся другому ни сейчас, ни после перезапуска моста, и порядок в
/// списке ему не мешает. В файле решений нет ни адреса, ни логина.
#[tokio::test]
async fn same_address_with_another_login_is_another_proxy() {
    let dir = std::env::temp_dir().join(format!("clod-vpn-ident-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(ROUTE_STORE);
    let (d, v) = (Proxy::start(Act::Silent).await, Proxy::start(Act::Say(OK)).await);
    net(&d, &v, "wg0");
    let (a, b) = ("http://alice:pa@proxy.test:8080", "http://bob:pb@proxy.test:8080");
    let make = |list: [&str; 2]| {
        let ups = list.iter().map(|u| parse_upstream(u).unwrap()).collect();
        let mut s = test_state(RoutingPolicy::Fixed(0), ups);
        s.vpn = Arc::new(vpn_route::Shared::new(Some(file.clone())));
        let s = Arc::new(s);
        vpn_on(&s);
        s
    };
    let st = make([a, b]);
    assert_ne!(st.upstreams[0].ident, st.upstreams[1].ident);
    assert_eq!(st.upstreams[0].masked, st.upstreams[1].masked, "в /healthz адрес один");
    switched(&st).await;
    let h = health(&st);
    assert_eq!((h["upstreams"][0]["route"]["path"].as_str(), h["upstreams"][1]["route"]["path"].as_str()), (Some("vpn"), Some("direct")));
    tick(&st, Instant::now(), SystemTime::now()).await;
    let text = std::fs::read_to_string(&file).unwrap();
    for bad in ["proxy.test", "alice", "bob", "127.0.0.1"] {
        assert!(!text.contains(bad), "{bad}: {text}");
    }
    for (list, vpn_at) in [([a, b], 0), ([b, a], 1)] {
        let st2 = make(list);
        for u in st2.upstreams.iter() {
            u.route.seed(&u.ident, &st2.vpn.load());
        }
        restore_routes(&st2).await;
        let h = health(&st2);
        for i in 0..2 {
            let want = if i == vpn_at { "vpn" } else { "direct" };
            assert_eq!(h["upstreams"][i]["route"]["path"], want, "{list:?}: прокси №{i}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Рабочий VPN (D5): запасной путь идёт только через туннель, который
/// одобрила программа. Happ сменился рабочим VPN с тем же именем utun, пока
/// решение «через VPN» ещё живо (GONE_GRACE), - через VPN не идём: как в 1.0.
#[tokio::test]
async fn only_the_approved_tunnel_carries_the_spare_path() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(OK)).await;
    switched(&st).await;
    let happ = fake::get().unwrap();
    // Рабочий VPN с тем же именем, другой интерфейс.
    fake::set(Some(Net { index: 21, ..happ }));
    let before = (d.hits(), v.hits());
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits() - before.0, v.hits() - before.1), (2, 0), "через рабочий VPN - ни разу, мимо него - как в 1.0");
    let h = health(&st);
    assert_eq!((h["vpn_route"]["tunnel"].as_str(), h["vpn_route"]["usable"].as_bool()), (Some("wg0"), Some(false)));
    assert_eq!(h["vpn_route"]["tunnel_index"], 21);
    assert_eq!(h["upstreams"][0]["route"]["switch_id"], 1, "решение ждёт, как при пропаже VPN");
    let (t, w) = (Instant::now(), SystemTime::now());
    tick(&st, t, w).await;
    tick(&st, t + Duration::from_secs(60), w).await;
    let h = health(&st);
    assert_eq!(h["vpn_route"]["events"].as_array().unwrap().last().unwrap()["stage"], "vpn_gone");
    assert_eq!(h["upstreams"][0]["route"]["path"], "direct");

    // Одобренный туннель вернулся, программа проверила его заново (после
    // перерыва - новое поколение): всё как раньше.
    fake::set(Some(happ));
    crate::bypass::observe();
    assert_eq!(health(&st)["vpn_route"]["usable"], false, "без нового одобрения - нет");
    vpn_on(&st);
    switched(&st).await;
    assert_eq!(health(&st)["vpn_route"]["usable"], true);
    // Программа увидела рабочий VPN и сняла одобрение - через VPN не идём сразу.
    edit_rules(&st, |r| r.vpn.tunnel = None);
    let before = (d.hits(), v.hits());
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits() - before.0, v.hits() - before.1), (2, 0));
    assert_eq!(health(&st)["vpn_route"]["usable"], false);
    // Одобрение только по имени (без номера) тоже годится - с поколением.
    let gen = crate::bypass::observe();
    edit_rules(&st, |r| r.vpn.tunnel = Some(TunnelRule { name: "wg0".into(), index: None, gen: Some(gen) }));
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
}

/// Mac (V1): следующий VPN часто получает тот же utunN с тем же номером
/// интерфейса. Одобрение - на одно поколение туннеля: мост увидел перерыв
/// (туннеля не было) - тот же «utun4 №20» уже не одобрен, пока программа не
/// проверит его заново. Перезапуск моста - тоже новое поколение.
#[tokio::test]
async fn approval_is_for_one_unbroken_tunnel() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Say(OK)).await;
    let gen0 = health(&st)["vpn_route"]["tunnel_gen"].as_u64();
    switched(&st).await;
    let h = health(&st);
    assert_eq!(h["vpn_route"]["tunnel_gen"].as_u64(), gen0, "тот же туннель - то же поколение");
    assert!(gen0.is_some_and(|g| g < 1 << 52), "число без потерь в окне");
    let happ = fake::get().unwrap();
    // Happ выключили - мост это увидел; рабочий VPN взял тот же utun и номер.
    fake::set(None);
    tick(&st, Instant::now(), SystemTime::now()).await;
    fake::set(Some(happ));
    let before = (d.hits(), v.hits());
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits() - before.0, v.hits() - before.1), (2, 0), "через VPN - ни разу, мимо него - как в 1.0");
    let h = health(&st);
    assert_eq!((h["vpn_route"]["tunnel"].as_str(), h["vpn_route"]["tunnel_index"].as_u64()), (Some("wg0"), Some(20)));
    assert_eq!(h["vpn_route"]["usable"], false, "тот же utun и номер после перерыва - не одобрен");
    let gen1 = h["vpn_route"]["tunnel_gen"].as_u64();
    assert_ne!(gen1, gen0);
    assert_eq!(h["upstreams"][0]["route"]["path"], "vpn", "решение ждёт GONE_GRACE");
    // Программа проверила VPN (не рабочий) и одобрила новое поколение.
    vpn_on(&st);
    assert_eq!(health(&st)["vpn_route"]["usable"], true);
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(route(&st)["switch_id"], 1, "решение пережило короткий перерыв");

    // Перезапуск моста: одобрение прошлого запуска не подходит.
    let stale = approved();
    crate::bypass::restart();
    edit_rules(&st, |r| r.vpn.tunnel = stale.clone());
    let gen2 = crate::bypass::observe();
    assert_ne!(Some(gen2), stale.as_ref().and_then(|t| t.gen));
    assert_eq!(health(&st)["vpn_route"]["usable"], false);
    assert_eq!(health(&st)["vpn_route"]["tunnel_gen"].as_u64(), Some(gen2));
}

/// «Убрал» в окне про исключения Happ (D4): новый vpn_reset в правилах -
/// мост забывает неудачи через VPN и паузу и сразу пробует через VPN снова.
/// Без перезапуска: открытое соединение живо.
#[tokio::test]
async fn vpn_reset_forgets_failures_through_the_vpn() {
    let (st, d, v) = bridge("http", Act::Echo, Act::Drop).await;
    let tunnel = approved_json();
    let text = |reset: u64| format!(r#"{{"mode":"smart","vpn_fallback":true,"vpn_tunnel":{tunnel},"vpn_reset":{reset}}}"#);
    st.rules.set(parse_rules(&text(0), 1).unwrap());
    // Открытое соединение (прямо): сброс его не трогает.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let s2 = st.clone();
    tokio::spawn(async move {
        let (c, _) = listener.accept().await.unwrap();
        handle(c, s2, Arc::new(Semaphore::new(MAX_CONNECTIONS))).await;
    });
    let mut live = TcpStream::connect(addr).await.unwrap();
    live.write_all(REQ.as_bytes()).await.unwrap();
    read_head_within(&mut live, IO_WAIT).await.unwrap();

    d.set(Act::Silent);
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    let r = route(&st);
    assert_eq!((r["via_failed"].as_bool(), r["vpn"]["ok"].as_bool()), (Some(true), Some(false)));
    // Правило Happ убрали: через VPN прокси теперь отвечает, но мост на паузе.
    v.set(Act::Echo);
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!(v.hits(), 1, "пауза запасного пути");
    // Правила переписали по другой причине (новый домен), счётчик тот же:
    // неудача через VPN и пауза остаются.
    let other = format!(r#"{{"mode":"smart","vpn_fallback":true,"vpn_tunnel":{tunnel},"vpn_reset":0,"block_domains":["x.example"]}}"#);
    let same = st.rules.get();
    assert_eq!(reload_rules(&other, &pool(1), &st.rules), Ok(true));
    assert_eq!(st.rules.get().vpn.reset, same.vpn.reset);
    vpn_setting_changed(&st, &same, &st.rules.get());
    let r = route(&st);
    assert_eq!((r["via_failed"].as_bool(), r["vpn"]["ok"].as_bool()), (Some(true), Some(false)), "неудачи не забыты");
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!(v.hits(), 1, "пауза запасного пути на месте");

    let before = st.rules.get();
    assert_eq!(reload_rules(&text(1), &pool(1), &st.rules), Ok(true), "на ходу, без перезапуска");
    assert_eq!(st.rules.get().vpn.gen, before.vpn.gen, "поколение то же: это не выключение");
    vpn_setting_changed(&st, &before, &st.rules.get());
    let r = route(&st);
    assert_eq!(r["via_failed"], false);
    assert!(r["vpn"].is_null(), "прошлой неудачи через VPN нет");
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"), "сразу пробует через VPN");
    assert_eq!(v.hits(), 2);
    live.write_all(b"ping").await.unwrap();
    let mut b = [0u8; 4];
    timeout(IO_WAIT, live.read_exact(&mut b)).await.unwrap().unwrap();
    assert_eq!(&b, b"ping", "открытое соединение живо");
    // Тот же счётчик ещё раз - ничего не меняет.
    let same = st.rules.get();
    let r0 = route(&st);
    assert_eq!(reload_rules(&text(1), &pool(1), &st.rules), Ok(false));
    vpn_setting_changed(&st, &same, &st.rules.get());
    let r = route(&st);
    assert_eq!((r["path"].clone(), r["switch_id"].clone(), r["vpn"]["ok"].clone()), (r0["path"].clone(), r0["switch_id"].clone(), r0["vpn"]["ok"].clone()));
}

/// SOCKS5-прокси, который пускает (вход проходит) и молчит на CONNECT.
async fn socks_silent_after_login() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut b = [0u8; 512];
                let _ = s.read(&mut b).await;
                let _ = s.write_all(&[5, 2]).await;
                let _ = s.read(&mut b).await;
                let _ = s.write_all(&[1, 0]).await;
                let _ = timeout(IO_WAIT, s.read(&mut b)).await;
            });
        }
    });
    addr
}

/// F7 (D12): прокси доказал путь через VPN (вход SOCKS прошёл), а сайты молчат.
/// Прямо путь не проходит - это переход: подпись «до прокси через VPN»,
/// а не бесконечное «пробую». Неудачи запасного пути нет (M3).
#[tokio::test]
async fn proven_vpn_path_with_silent_sites_switches() {
    let (st, d, _) = bridge("socks5", Act::Drop, Act::Drop).await;
    let via = socks_silent_after_login().await;
    fake::set(Some(Net::new(d.addr, via, "wg0")));
    for _ in 0..2 {
        assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    }
    let r = route(&st);
    assert_eq!((r["path"].as_str(), r["via_failed"].as_bool()), (Some("vpn"), Some(false)));
    assert_eq!((r["vpn"]["ok"].as_bool(), r["vpn"]["stage"].as_str()), (Some(true), Some("site")));
    assert_eq!((r["direct"]["ok"].as_bool(), r["direct"]["stage"].as_str()), (Some(false), Some("socks")));
    assert_eq!(health(&st)["vpn_route"]["events"][0]["stage"], "socks");
}

/// F7 (D12): оба пути доказаны, а сайты молчат - беда не пути: прямой путь
/// виден как рабочий (стадия site), «пробую через VPN» программа не скажет.
#[tokio::test]
async fn proven_paths_with_silent_sites_are_not_a_path_problem() {
    let (st, _, _) = bridge("socks5", Act::Drop, Act::Drop).await;
    let (a, b) = (socks_silent_after_login().await, socks_silent_after_login().await);
    fake::set(Some(Net::new(a, b, "wg0")));
    for _ in 0..3 {
        assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    }
    let r = route(&st);
    assert_eq!((r["path"].as_str(), r["via_failed"].as_bool()), (Some("direct"), Some(false)));
    assert_eq!((r["direct"]["ok"].as_bool(), r["direct"]["stage"].as_str()), (Some(true), Some("site")));
    assert_eq!((r["vpn"]["ok"].as_bool(), r["vpn"]["stage"].as_str()), (Some(true), Some("site")));
}

/// F8 (D13): адрес fake-ip - путь через VPN единственный. Один молчащий сайт
/// его неудачей не делает (M3), а когда молчат разные сайты - это неудача
/// «ни так, ни так» (via_failed), и прямой путь честно неизвестен.
#[tokio::test]
async fn only_path_through_vpn_fails_like_both() {
    let (st, d, v) = bridge("http", Act::Silent, Act::SilentFor("dead.site")).await;
    fake::set(Some(Net { class: Some("fake_ip"), ..fake::get().unwrap() }));
    let dead = "CONNECT dead.site:443 HTTP/1.1\r\nHost: dead.site:443\r\n\r\n";
    assert!(ask(&st, dead).await.starts_with("HTTP/1.1 502"));
    assert_eq!(route(&st)["via_failed"], false, "один сайт - не путь");
    v.set(Act::Silent);
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    let r = route(&st);
    assert_eq!((r["via_failed"].as_bool(), r["direct_unknown"].as_str()), (Some(true), Some("fake_ip")));
    assert!(r["direct"].is_null(), "напрямую не пробовали");
    assert_eq!(d.hits(), 0);
}

/// У прокси без второго пути (адрес в своей сети, не определился) мост
/// говорит почему: программа не обещает «пробую через VPN» (D11).
#[tokio::test]
async fn proxy_without_a_second_path_says_why() {
    for (class, why) in [("local", "local"), ("dns", "dns")] {
        let (st, _, v) = bridge("http", Act::Say(OK), Act::Say(OK)).await;
        fake::set(Some(Net { class: Some(class), ..fake::get().unwrap() }));
        let _ = ask(&st, REQ).await;
        assert_eq!(v.hits(), 0, "{class}");
        let r = route(&st);
        assert_eq!((r["path"].as_str(), r["direct_unknown"].as_str()), (Some("direct"), Some(why)), "{class}");
    }
}

/// M1: настройка - часть снимка правил и меняется на лету без перезапуска.
#[test]
fn rules_carry_the_setting() {
    assert_eq!(parse_rules("{}", 1).unwrap().vpn, VpnRules::default(), "нет поля - выключен");
    let r = parse_rules(r#"{"vpn_fallback":true,"vpn_direct_hosts":[" B.example. ","b.example","1.2.3.4",""],"block_domains":["a.b"]}"#, 1).unwrap();
    assert!(r.vpn.on);
    assert_eq!(r.vpn.direct_hosts, ["1.2.3.4", "b.example"]);
    assert_eq!(r.blocked, ["a.b"]);

    let base = r#"{"mode":"smart","assignments":{"claude.ai":0}}"#;
    let live = LiveRules::new(parse_rules(base, 1).unwrap());
    let on = r#"{"mode":"smart","assignments":{"claude.ai":0},"vpn_fallback":true}"#;
    assert_eq!(reload_rules(on, &pool(1), &live), Ok(true), "только запасной путь - на ходу, без перезапуска");
    assert_eq!((live.get().vpn.on, live.get().vpn.gen), (true, 1));
    let hosts = r#"{"mode":"smart","assignments":{"claude.ai":0},"vpn_fallback":true,"vpn_direct_hosts":["x.example"]}"#;
    assert_eq!(reload_rules(hosts, &pool(1), &live), Ok(true));
    assert_eq!(live.get().vpn.gen, 1, "список Happ поколение не меняет");
    assert_eq!(reload_rules(base, &pool(1), &live), Ok(true));
    assert_eq!((live.get().vpn.on, live.get().vpn.gen), (false, 2));
    assert_eq!(live.get().digest.as_deref(), Some(rules_digest(base).as_str()));
    assert!(matches!(reload_rules("{битый", &pool(1), &live), Err(Reject::Broken(_))), "битый файл не меняет настройку");
    assert!(!live.get().vpn.on);

    // Одобренный туннель и счётчик сброса (D4, D5).
    let r = parse_rules(r#"{"vpn_fallback":true,"vpn_tunnel":{"name":"happ-tun","index":12,"gen":7},"vpn_reset":3}"#, 1).unwrap();
    assert_eq!(r.vpn.tunnel, Some(TunnelRule { name: "happ-tun".into(), index: Some(12), gen: Some(7) }));
    assert_eq!(r.vpn.reset, 3);
    let id = |name: &str, index, gen| bypass::TunnelId { name: name.into(), index, gen };
    assert!(r.vpn.approves(&id("happ-tun", 12, 7)));
    assert!(!r.vpn.approves(&id("happ-tun", 13, 7)), "другой интерфейс с тем же именем");
    assert!(!r.vpn.approves(&id("happ-tun", 12, 8)), "тот же после перерыва - другое поколение");
    assert!(!r.vpn.approves(&id("utun4", 12, 7)));
    let by_name = parse_rules(r#"{"vpn_fallback":true,"vpn_tunnel":{"name":"utun4","gen":5}}"#, 1).unwrap();
    assert!(by_name.vpn.approves(&id("utun4", 99, 5)), "номера нет - сверяем имя");
    let no_gen = parse_rules(r#"{"vpn_fallback":true,"vpn_tunnel":{"name":"utun4","index":4}}"#, 1).unwrap();
    assert!(!no_gen.vpn.approves(&id("utun4", 4, 1)), "без поколения одобрения нет");
    let none = parse_rules(r#"{"vpn_fallback":true}"#, 1).unwrap();
    assert!(!none.vpn.approves(&id("utun4", 1, 1)), "ничего не одобрено - через VPN не ходим");
    assert!(!parse_rules(r#"{"vpn_fallback":true,"vpn_tunnel":{"name":" ","gen":1}}"#, 1).unwrap().vpn.approves(&id(" ", 1, 1)));
    assert_eq!(parse_rules(r#"{"vpn_tunnel":{"name":"utun4"},"vpn_reset":1}"#, 1).unwrap().vpn.on, false);
}

/// M1: туннель, открытый через VPN, переживает выключение запасного пути;
/// новые соединения идут как раньше (мимо VPN), отпечаток правил новый.
#[tokio::test]
async fn open_vpn_tunnel_survives_reload_that_turns_fallback_off() {
    let (d, v) = (Proxy::start(Act::Silent).await, Proxy::start(Act::Echo).await);
    net(&d, &v, "wg0");
    let up = parse_upstream("http://user:secret@proxy.test:8080").unwrap();
    let st = Arc::new(test_state(RoutingPolicy::Fixed(0), vec![up]));
    let on = format!(r#"{{"mode":"smart","vpn_fallback":true,"vpn_tunnel":{}}}"#, approved_json());
    let off = r#"{"mode":"smart","vpn_fallback":false}"#;
    st.rules.set(parse_rules(&on, 1).unwrap());
    switched(&st).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let s2 = st.clone();
    tokio::spawn(async move {
        let (c, _) = listener.accept().await.unwrap();
        handle(c, s2, Arc::new(Semaphore::new(MAX_CONNECTIONS))).await;
    });
    let mut live = TcpStream::connect(addr).await.unwrap();
    live.write_all(REQ.as_bytes()).await.unwrap();
    read_head_within(&mut live, IO_WAIT).await.unwrap();

    let before = st.rules.get();
    assert_eq!(reload_rules(off, &pool(1), &st.rules), Ok(true));
    vpn_setting_changed(&st, &before, &st.rules.get());
    let mut b = [0u8; 4];
    live.write_all(b"ping").await.unwrap();
    timeout(IO_WAIT, live.read_exact(&mut b)).await.unwrap().unwrap();
    assert_eq!(&b, b"ping", "открытый туннель через VPN жив");

    let (dh, vh) = (d.hits(), v.hits());
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"), "прямой путь молчит, как без запасного пути");
    assert_eq!((d.hits() - dh, v.hits() - vh), (2, 0), "новое - мимо VPN");
    let h = health(&st);
    assert_eq!(h["rules_digest"], rules_digest(off).as_str());
    assert_eq!(h["upstreams"][0]["route"]["path"], "direct");
    assert_eq!(h["vpn_route"]["enabled"], false);
    assert_eq!(h["vpn_route"]["events"].as_array().unwrap().last().unwrap()["stage"], "off");
}

/// Включили на лету - фоновый круг запустился; выключили - он сам выходит.
#[tokio::test(start_paused = true)]
async fn route_loop_runs_only_while_enabled() {
    let st = Arc::new(test_state(RoutingPolicy::Rules, Vec::new()));
    let off = (*st.rules.get()).clone();
    vpn_on(&st);
    vpn_setting_changed(&st, &off, &st.rules.get());
    assert!(st.vpn.looping.load(Ordering::SeqCst));
    let on = (*st.rules.get()).clone();
    edit_rules(&st, |r| r.vpn.on = false);
    vpn_setting_changed(&st, &on, &st.rules.get());
    // Круг заметит выключение на следующем шаге (ROUTE_TICK) и выйдет сам.
    assert!(st.vpn.looping.load(Ordering::SeqCst));
    tokio::time::sleep(ROUTE_TICK * 2).await;
    assert!(!st.vpn.looping.load(Ordering::SeqCst), "круг вышел");
    // Включили снова - круг снова идёт.
    let off = (*st.rules.get()).clone();
    vpn_on(&st);
    vpn_setting_changed(&st, &off, &st.rules.get());
    tokio::time::sleep(ROUTE_TICK * 2).await;
    assert!(st.vpn.looping.load(Ordering::SeqCst));
}

/// Другой роутер с тем же адресом шлюза (192.168.1.1 у многих): сеть другая,
/// решение не переносится.
#[tokio::test]
async fn same_gateway_address_other_router_starts_with_direct_again() {
    let (st, d, _) = bridge("http", Act::Silent, Act::Say(OK)).await;
    switched(&st).await;
    let n = fake::get().unwrap();
    fake::set(Some(Net { gateway_id: "mac-office", ..n }));
    let before = d.hits();
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 200"));
    assert_eq!(d.hits(), before + 1, "сначала прямо");
    let h = health(&st);
    let last = h["vpn_route"]["events"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((last["to"].as_str(), last["stage"].as_str()), (Some("direct"), Some("network")));
}

/// Путь у плана один (адрес fake-ip): прокси молчит - одна попытка, без
/// второго захода того же пути. Иначе проверка в программе ждала бы вдвое.
#[tokio::test]
async fn single_path_plan_is_not_retried() {
    let (st, d, v) = bridge("http", Act::Silent, Act::Silent).await;
    fake::set(Some(Net { class: Some("fake_ip"), ..fake::get().unwrap() }));
    let t0 = Instant::now();
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits(), v.hits()), (0, 1), "через VPN - один раз");
    assert!(t0.elapsed() < UPSTREAM_REPLY_TIMEOUT * 2, "{:?}", t0.elapsed());
    // Пауза запасного пути после неудачи обоих: тоже одна попытка.
    let (st, d, v) = bridge("http", Act::Silent, Act::Drop).await;
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits(), v.hits()), (1, 1));
    assert!(ask(&st, REQ).await.starts_with("HTTP/1.1 502"));
    assert_eq!((d.hits(), v.hits()), (2, 1), "прямо один раз, через VPN - пауза");
}

/// Вторая попытка того же прокси: с выключенным запасным путём - как в
/// 1.19; со включённым обычный HTTP, который мог уйти, не повторяется
/// никогда, даже когда путь не выбирался.
#[test]
fn second_attempt_rules() {
    let off = Rules::builtin();
    let on = Rules { vpn: VpnRules { on: true, ..Default::default() }, ..Rules::builtin() };
    let tcp = || AttemptErr::path(vpn_route::stage::TCP, "x");
    let sent = || AttemptErr::path(vpn_route::stage::CLOSED, "x").sent();
    let routed = |e: AttemptErr, exhausted: bool| AttemptErr { routed: true, exhausted, ..e };
    // Выключено: как в 1.19 - повтор всегда.
    assert!(!no_second_attempt(&tcp(), &off, false));
    assert!(!no_second_attempt(&sent(), &off, false));
    // Включено, путь не выбирался (адрес не определился, исключение Happ).
    assert!(!no_second_attempt(&tcp(), &on, false));
    assert!(no_second_attempt(&sent(), &on, false), "обычный HTTP мог уйти");
    assert!(!no_second_attempt(&sent(), &on, true), "CONNECT повторять можно");
    // Путь выбирался.
    assert!(no_second_attempt(&routed(tcp(), true), &on, true), "все пути пробовали");
    assert!(!no_second_attempt(&routed(tcp(), false), &on, true));
    assert!(no_second_attempt(&routed(sent(), false), &on, false));
}

/// Запись запроса к HTTP-прокси оборвалась: запрос мог уйти (sent), второй
/// раз его не шлём.
#[tokio::test]
async fn failed_write_to_http_proxy_counts_as_sent() {
    let up = parse_upstream("http://proxy.test:8080").unwrap();
    let (ours, theirs) = tokio::io::duplex(64);
    drop(theirs);
    let post = b"POST http://example.org/pay HTTP/1.1\r\nHost: example.org\r\nContent-Length: 2\r\n\r\nhi";
    let Err(e) = http_upstream(&up, Box::new(ours), post, false, Budget::Each(IO_WAIT), false).await else {
        panic!("запись должна оборваться");
    };
    assert!(e.sent);
    assert!(no_second_attempt(&e, &Rules { vpn: VpnRules { on: true, ..Default::default() }, ..Rules::builtin() }, false));
}

/// Устаревший снимок правил (взят до выключения) решение не оживляет.
#[tokio::test]
async fn stale_rules_snapshot_does_not_revive_the_route_after_off() {
    let (st, d, v) = bridge("http", Act::Say(OK), Act::Say(OK)).await;
    let old = st.rules.get();
    let off = r#"{"mode":"smart","vpn_fallback":false}"#;
    let on = r#"{"mode":"smart","vpn_fallback":true}"#;
    st.rules.set(parse_rules(on, 1).unwrap());
    assert_eq!(reload_rules(off, &pool(1), &st.rules), Ok(true));
    let calls = fake::PATHS_CALLS.with(|c| c.get());
    assert!(attempt_upstream(&st, &old, 0, REQ.as_bytes(), true).await.is_ok());
    assert_eq!(fake::PATHS_CALLS.with(|c| c.get()), calls, "путей не искали");
    assert!(!st.upstreams[0].route.active(), "решения нет");
    assert_eq!((d.hits(), v.hits()), (1, 0));
}

/// «Авто»: прокси, к которому мост идёт через VPN, - после тех, что
/// отвечают напрямую, даже если по прошлым замерам он быстрее.
#[tokio::test]
async fn auto_order_puts_proxies_on_the_vpn_path_last() {
    let (d, v) = (Proxy::start(Act::Say(OK)).await, Proxy::start(Act::Say(OK)).await);
    net(&d, &v, "wg0");
    let ups = vec![parse_upstream("http://a.test:8080").unwrap(), parse_upstream("http://b.test:8080").unwrap()];
    let st = Arc::new(test_state(RoutingPolicy::Rules, ups));
    vpn_on(&st);
    st.upstreams[0].ewma_ms.store(10, Ordering::Relaxed);
    st.upstreams[1].ewma_ms.store(50, Ordering::Relaxed);
    let rules = st.rules.get();
    assert_eq!(connect_upstream(&st, &rules, None, REQ.as_bytes(), true).await.map(|c| c.1), Some(0));
    // Прокси №1 переходит на VPN (метка - как у моста).
    let key = usable_key(&rules, false).await.unwrap();
    let r = &st.upstreams[0].route;
    let t = Instant::now();
    for n in 0..2u64 {
        let at = t + Duration::from_secs(n * 2);
        let (p, _) = r.plan(&key, None, at);
        r.report(p.epoch, vpn_route::Path::Direct, at, vpn_route::Outcome::Blocked(vpn_route::stage::TCP), "a", at);
        r.report(p.epoch, vpn_route::Path::Tunnel, at, vpn_route::Outcome::Ok, "a", at);
    }
    assert!(r.on_tunnel());
    assert_eq!(connect_upstream(&st, &rules, None, REQ.as_bytes(), true).await.map(|c| c.1), Some(1));
    // Выключено - порядок как в 1.19, по замерам.
    st.upstreams[0].ewma_ms.store(10, Ordering::Relaxed);
    st.upstreams[1].ewma_ms.store(50, Ordering::Relaxed);
    let off = Rules::builtin();
    assert_eq!(connect_upstream(&st, &off, None, REQ.as_bytes(), true).await.map(|c| c.1), Some(0));
}
