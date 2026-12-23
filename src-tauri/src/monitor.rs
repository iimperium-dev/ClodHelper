//! Живой статус в трее + системные уведомления.
//!
//! Фоновый поток раз в 5 секунд:
//!   - жив ли мост (лёгкий TCP-чек порта, без скана процессов);
//!   - /healthz нового моста (мини-HTTP-клиент на std::net, без async);
//!     остальные входы моста - каждый тик, пока окно на экране, и раз в ~30с,
//!     когда программа в трее; событие bridge-health - только при окне на экране;
//!   - раз в ~60с - латентность TCP-коннекта до upstream-прокси.
//!
//! Результат: иконка трея меняет цвет (зелёная/жёлтая/красная точка),
//! tooltip и статус-строка меню показывают режим и число соединений,
//! а на ПЕРЕХОДАХ состояний летят системные тосты (мост упал/ожил,
//! upstream не отвечает, высокий пинг) - с дебаунсом, чтобы не спамить.
//!
//! Легаси-мост (python, без /healthz): после двух неудачных парсов healthz
//! перестаём слать GET (он уходил бы в upstream мусором) и минуту проверяем
//! только порт; потом пробуем healthz снова (вдруг мост обновили).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use tauri::tray::TrayIcon;
use tauri::{AppHandle, Emitter};

use crate::conn_log::{self, Kind};
use crate::shim::{self, LISTEN_PORT};

/// Windows: серая «C» для тёмной панели задач и тёмная для светлой.
/// Светлые генерирует scripts/gen-tray-icons-win.mjs.
#[cfg(not(target_os = "macos"))]
const TRAY_WIN: [(&str, &[u8]); 6] = [
    ("tray-ok.png", include_bytes!("../icons/tray-ok.png")),
    ("tray-warn.png", include_bytes!("../icons/tray-warn.png")),
    ("tray-down.png", include_bytes!("../icons/tray-down.png")),
    ("tray-ok-light.png", include_bytes!("../icons/tray-ok-light.png")),
    ("tray-warn-light.png", include_bytes!("../icons/tray-warn-light.png")),
    ("tray-down-light.png", include_bytes!("../icons/tray-down-light.png")),
];

/// Имя файла значка трея Windows: состояние x светлая ли панель задач.
#[allow(dead_code)]
fn win_tray_file(state: BridgeState, light_taskbar: bool) -> &'static str {
    match (state, light_taskbar) {
        (BridgeState::Ok, false) => "tray-ok.png",
        (BridgeState::Warn, false) => "tray-warn.png",
        (BridgeState::Down, false) => "tray-down.png",
        (BridgeState::Ok, true) => "tray-ok-light.png",
        (BridgeState::Warn, true) => "tray-warn-light.png",
        (BridgeState::Down, true) => "tray-down-light.png",
    }
}

#[cfg(target_os = "windows")]
fn taskbar_light() -> bool {
    crate::win::taskbar_is_light()
}
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn taskbar_light() -> bool {
    false
}

/// macOS: «C» в цвет строки меню + цветная точка состояния (зелёная /
/// жёлтая / красная). Template-картинку с цветной точкой сделать нельзя:
/// macOS перекрашивает её целиком - поэтому по два варианта на тему.
/// Template - только первая картинка до первого замера.
/// Генератор: scripts/gen-tray-icons-mac.py.
#[cfg(target_os = "macos")]
pub const MAC_TEMPLATE: &[u8] = include_bytes!("../icons/tray-mac-template.png");
#[cfg(target_os = "macos")]
const MAC_OK: [&[u8]; 2] = [
    include_bytes!("../icons/tray-mac-ok-light.png"),
    include_bytes!("../icons/tray-mac-ok-dark.png"),
];
#[cfg(target_os = "macos")]
const MAC_WARN: [&[u8]; 2] = [
    include_bytes!("../icons/tray-mac-warn-light.png"),
    include_bytes!("../icons/tray-mac-warn-dark.png"),
];
#[cfg(target_os = "macos")]
const MAC_DOWN: [&[u8]; 2] = [
    include_bytes!("../icons/tray-mac-down-light.png"),
    include_bytes!("../icons/tray-mac-down-dark.png"),
];

/// Тёмная ли строка меню (системная тема). Дёшево: чтение NSUserDefaults.
#[cfg(target_os = "macos")]
fn menu_bar_dark() -> bool {
    use objc2_foundation::{NSString, NSUserDefaults};
    let defaults = NSUserDefaults::standardUserDefaults();
    defaults
        .stringForKey(&NSString::from_str("AppleInterfaceStyle"))
        .is_some_and(|s| s.to_string().eq_ignore_ascii_case("dark"))
}

/// Картинка трея для состояния: (байты PNG, template?) + «вариант» для
/// сравнения (на macOS тревожная иконка зависит ещё и от темы).
fn tray_icon_for(state: BridgeState) -> (&'static [u8], bool, u8) {
    #[cfg(target_os = "macos")]
    {
        let dark = usize::from(menu_bar_dark());
        match state {
            BridgeState::Ok => (MAC_OK[dark], false, 5 + dark as u8),
            BridgeState::Warn => (MAC_WARN[dark], false, 1 + dark as u8),
            BridgeState::Down => (MAC_DOWN[dark], false, 3 + dark as u8),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        // Тема панели может смениться на ходу: читаем на каждом тике, это дёшево.
        let name = win_tray_file(state, taskbar_light());
        let i = TRAY_WIN.iter().position(|(n, _)| *n == name).unwrap_or(0);
        (TRAY_WIN[i].1, false, i as u8)
    }
}

const TICK: Duration = Duration::from_secs(5);
/// Все окна скрыты: остальные входы моста (Claude, сайты, закреплённые)
/// опрашиваем раз в столько тиков (~30с). Общий вход - каждый тик: от него
/// зависят значок трея, оповещения и перезапуск моста.
const HIDDEN_EXTRA_EVERY_TICKS: u32 = 6;
/// Пинг до upstream: раз в 12 тиков (~60с); «высоким» считаем > 1500 мс.
const LATENCY_EVERY_TICKS: u32 = 12;
const LATENCY_WARN_MS: u128 = 1500;
/// Проверка «подключённое приложение идёт мимо моста»: раз в 6 тиков (~30с).
const BYPASS_EVERY_TICKS: u32 = 6;
/// Высокий пинг должен повториться столько замеров подряд (~2 мин).
const PING_ALERT_STREAK: u32 = 2;
/// Прокси нездоров столько тиков подряд (~30с), прежде чем тревожить.
const UPSTREAM_ALERT_TICKS: u32 = 6;

/// Ручки трея, которые монитор обновляет на лету (иконка + tooltip;
/// нативного меню нет - статус живёт в попапе и tooltip'е).
pub struct TrayHandles {
    pub tray: TrayIcon<tauri::Wry>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum BridgeState {
    Ok,
    Warn,
    Down,
}

/// Минимальное зеркало /healthz (только нужные монитору поля).
#[derive(Deserialize)]
struct Health {
    mode: String,
    active: u64,
    upstreams: Vec<UpHealth>,
}

/// Обход VPN мостом (healthz «vpn_bypass», мост ≥1.17).
#[derive(Deserialize, Debug, Clone)]
struct BypassHealth {
    tunnel: String,
    /// None - к прокси через VPN ещё не подключались.
    ok: Option<bool>,
}

/// Пора ли сказать про VPN: Some(true) - обошли, Some(false) - не пускает.
/// Говорим один раз на туннель и итог; VPN выключили - забываем.
fn vpn_toast_due(last: &mut Option<(String, bool)>, now: Option<BypassHealth>) -> Option<bool> {
    let Some(s) = now else {
        *last = None;
        return None;
    };
    let ok = s.ok?;
    let key = (s.tunnel, ok);
    if last.as_ref() == Some(&key) {
        return None;
    }
    *last = Some(key);
    Some(ok)
}

/// Тексты уведомлений про VPN: заголовок и строка под ним.
fn vpn_toast_text(ok: bool, name: Option<&str>) -> (String, &'static str) {
    let vpn = name.map_or("VPN".to_string(), |n| format!("VPN {n}"));
    if ok {
        (format!("{vpn} не мешает прокси"), "Clod Helper обошёл его, всё работает как обычно")
    } else {
        (format!("{vpn} не пускает мимо себя"), "Нажмите, покажем, что делать")
    }
}

#[derive(Deserialize)]
struct UpHealth {
    url: String,
    /// Мост ≥1.5: false только после серии отказов подряд, а не после
    /// единичного сбоя - уведомление больше не дёргается от каждого флапа.
    healthy: bool,
    /// Отказов 429 с запуска моста (мост ≥1.20.1; у старых - 0).
    #[serde(default)]
    busy: u64,
}

/// Дебаунс уведомлений: не чаще чем раз в min на каждый тип события.
struct Debounce {
    last: Option<Instant>,
    min: Duration,
}

impl Debounce {
    fn new(min: Duration) -> Self {
        Self { last: None, min }
    }
    fn ready(&mut self) -> bool {
        let ok = self.last.map(|t| t.elapsed() >= self.min).unwrap_or(true);
        if ok {
            self.last = Some(Instant::now());
        }
        ok
    }
}

pub fn spawn(app: AppHandle, handles: TrayHandles) {
    std::thread::spawn(move || run(app, handles));
}

fn run(app: AppHandle, h: TrayHandles) {
    conn_log::set_app(app.clone());
    let mut prev_state: Option<BridgeState> = None;
    let mut prev_upstream_ok = true;
    let mut healthz_fail_streak: u32 = 0;
    let mut skip_healthz_until: Option<Instant> = None;
    let mut last_latency_ms: Option<u128> = None;
    let mut tick: u32 = 0;

    let mut nf_down = Debounce::new(Duration::from_secs(60));
    let mut nf_up = Debounce::new(Duration::from_secs(60));
    let mut nf_upstream = Debounce::new(Duration::from_secs(300));
    let mut nf_upstream_back = Debounce::new(Duration::from_secs(300));
    let mut upstream_alerted = false;
    let mut prev_tooltip = String::new();
    let mut prev_icon: Option<u8> = None;
    let mut nf_ping = Debounce::new(Duration::from_secs(600));
    // Лимит соединений у поставщика: не чаще раза в час, иначе уведомление
    // будет мелькать, пока человек закрывает лишние программы.
    let mut nf_busy = Debounce::new(Duration::from_secs(3600));
    let mut busy = BusyTracker::default();
    // Сколько замеров подряд пинг высокий / тиков подряд прокси нездоров.
    // Тревожим только затяжные проблемы: единичный потерянный пакет при
    // TCP-коннекте - это повтор SYN через 1-2с, а не «медленный прокси».
    let mut ping_high_streak: u32 = 0;
    let mut upstream_bad_ticks: u32 = 0;
    // Последние ответы остальных входов моста (см. other_health_ports) и
    // относятся ли они к живому мосту. Пока окна скрыты, входы опрашиваются
    // реже, а между опросами в счётчики идут эти ответы.
    let mut extra: Vec<serde_json::Value> = Vec::new();
    let mut extra_fresh = false;
    // Время работы основного входа на прошлом тике: уменьшилось - мост
    // перезапустился, прежние ответы остальных входов к нему не относятся.
    let mut last_uptime: Option<u64> = None;
    // О каком туннеле и итоге обхода VPN уже сказали (vpn_toast_due).
    let mut vpn_told: Option<(String, bool)> = None;
    let mut nf_vpn = Debounce::new(Duration::from_secs(600));
    let mut bypass = crate::bypass_watch::Watch::default();
    // Журнал связи (conn_log): что уже записали, чтобы писать только переходы.
    // Начальные значения - из журнала: перезапуск посреди сбоя не должен
    // оставить его «открытым» навсегда (парный up допишется на здоровом тике).
    let open = conn_log::open_state(&conn_log::read(conn_log::KEEP_SECS_DAYS));
    let mut vpn_present = open.vpn_on;
    let mut all_down_ticks: u32 = 0;
    let mut net_logged_down = open.net_down;
    // Статистика долгого сбоя: когда и с каким итогом проверяли интернет.
    let mut outage_inet: Option<(Instant, bool)> = None;
    let mut bridge_logged_down = open.bridge_down;
    // Сколько тиков подряд не отвечает каждый прокси (ключ - адрес из healthz).
    let mut proxy_bad_ticks: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    // Имена (как в журнале) прокси, о сбое которых уже записали.
    let mut proxy_logged_down: std::collections::HashSet<String> = open.proxies_down;
    let mut bridge_restarted = false;
    // Запасной путь к прокси: переходы путей и за каким туннелем следим.
    let mut route = RouteWatch::default();

    loop {
        let listening = port_listening();
        let on_screen = any_window_on_screen(&app);
        // Настройки на этот тик: имена прокси для журнала и уведомлений,
        // срок купленного прокси. Читаются не больше раза и только если нужны.
        let mut tick_settings = TickSettings::new(crate::settings::load);

        // healthz - только если порт жив и мы не в «легаси-паузе».
        let health: Option<Health> = if listening
            && skip_healthz_until.map(|t| Instant::now() > t).unwrap_or(true)
        {
            let poll_extra = extra_poll_due(on_screen, extra_fresh, tick);
            match fetch_healthz(&mut extra, poll_extra) {
                Some((x, raw)) => {
                    healthz_fail_streak = 0;
                    skip_healthz_until = None;
                    let bypass = raw.get("vpn_bypass").and_then(|v| serde_json::from_value::<BypassHealth>(v.clone()).ok());
                    // Журнал: VPN появился / пропал (по ответу моста о туннеле).
                    if bypass.is_some() != vpn_present {
                        vpn_present = bypass.is_some();
                        conn_log::record(if vpn_present { Kind::VpnOn } else { Kind::VpnOff }, None, None);
                    }
                    // Запасной путь включён: «не пускает мимо себя» - не беда,
                    // мост сам пойдёт к прокси через VPN. Совет «выключите VPN»
                    // тут лишний.
                    // Итог «не пускает» при включённом не запоминаем: выключат
                    // запасной путь - совет понадобится, и он прозвучит.
                    let fallback_on = crate::vpn_fallback::bridge_enabled(&raw);
                    let quiet = fallback_on && bypass.as_ref().is_some_and(|b| b.ok == Some(false));
                    if let Some(ok) = if quiet { None } else { vpn_toast_due(&mut vpn_told, bypass) } {
                        // Чаще раза в 10 минут не говорим: VPN, который то
                        // пускает, то нет, иначе сыпал бы уведомлениями.
                        if nf_vpn.ready() {
                            let name = crate::vpn::status().name;
                            let (title, sub) = vpn_toast_text(ok, name.as_deref());
                            let id = if ok { "vpn-ok" } else { "vpn-blocked" };
                            crate::update_notify::show_toast_text(&app, id, &title, sub);
                        }
                    }
                    let uptime = raw.get("uptime_sec").and_then(|v| v.as_u64());
                    let restarted = matches!((last_uptime, uptime), (Some(a), Some(b)) if b < a);
                    route.tick(&app, &raw, &mut tick_settings, tick, restarted);
                    last_uptime = uptime;
                    bridge_restarted = restarted;
                    if restarted && !poll_extra {
                        // Остальные входы опросим на следующем тике, а пока не
                        // прибавляем ответы прежнего процесса.
                        extra.clear();
                        extra_fresh = false;
                    } else {
                        extra_fresh = true;
                    }
                    // Один опрос моста на всё приложение: окна получают
                    // свежий /healthz событием и сами мост не опрашивают.
                    // Скрытым окнам событие не нужно: при показе окно само
                    // берёт полный статус (visibilitychange в StatusProvider),
                    // а перерисовка спрятанного интерфейса - пустая работа.
                    if on_screen {
                        let _ = app.emit("bridge-health", raw);
                    }
                    Some(x)
                }
                None => {
                    extra_fresh = false;
                    healthz_fail_streak += 1;
                    if healthz_fail_streak >= 2 {
                        // Легаси-мост: не мусорить GET'ами через upstream.
                        skip_healthz_until = Some(Instant::now() + Duration::from_secs(60));
                    }
                    None
                }
            }
        } else {
            // Мост перезапустится со счётчиками с нуля: прежние ответы
            // входов к нему уже не относятся.
            extra_fresh = false;
            None
        };

        // Статистика: через мост идут соединения и прокси здоров - сегодня
        // прокси реально пропускал трафик.
        if health.as_ref().is_some_and(|hh| hh.active > 0 && hh.upstreams.iter().any(|u| u.healthy)) {
            crate::telemetry::note_used();
        }

        // Поставщик прокси упёрся в лимит одновременных соединений (429).
        // Счётчики прокси общие для всех входов моста.
        if let Some(hh) = &health {
            let counts: Vec<(&str, u64)> = hh.upstreams.iter().map(|u| (u.url.as_str(), u.busy)).collect();
            if let Some(url) = busy.tick(&counts) {
                if nf_busy.ready() {
                    let name = health_proxy_name(tick_settings.get(), Some(url));
                    let (title, sub) = busy_toast_text(name.as_deref());
                    corner_toast(&app, "proxy-busy", &title, &sub);
                }
            }
        }

        // Латентность до upstream - раз в LATENCY_EVERY_TICKS. Сам замер идёт
        // в отдельном потоке (мёртвый прокси блокировал бы монитор до 12 с);
        // здесь оцениваем результат прошлого замера - он уже готов - и тут же
        // запускаем следующий в фоне.
        if tick % LATENCY_EVERY_TICKS == 0 {
            if let Some(hh) = &health {
                if let Some(addr) = hh.upstreams.first().and_then(|u| upstream_addr(&u.url)) {
                    last_latency_ms = latency_ms(&addr);
                    let high = last_latency_ms.is_some_and(|ms| ms > LATENCY_WARN_MS);
                    ping_high_streak = if high { ping_high_streak + 1 } else { 0 };
                    if ping_high_streak == PING_ALERT_STREAK && internet_ok() {
                        let ms = last_latency_ms.unwrap_or_default();
                        let name = health_proxy_name(tick_settings.get(), hh.upstreams.first().map(|u| u.url.as_str()));
                        conn_log::record(Kind::ProxySlow, name.as_deref(), Some(ms.min(u128::from(u32::MAX)) as u32));
                        if nf_ping.ready() {
                            corner_toast(&app, "proxy-slow", "Прокси отвечает медленно", &format!("{ms} мс уже пару минут - соединения могут тормозить"));
                        }
                    }
                    // Запасной путь: путь у моста - у прокси №1 по его отпечатку
                    // (на одном адресе бывают прокси с разными логинами и путями).
                    let ident = crate::vpn_fallback::enabled()
                        .then(|| crate::settings::bridge_upstreams(tick_settings.get()).first().map(|u| crate::bridge_rules::proxy_ident(u)))
                        .flatten();
                    spawn_latency_probe(addr, ident);
                }
            }
        }

        // Программу отключили («Вернуть как было»), а мост всё же поднялся
        // (задачу автозапуска снять не вышло): сами ничего не подключаем.
        let switched_off = (tick % LATENCY_EVERY_TICKS == 6 || tick % BYPASS_EVERY_TICKS == 4)
            && crate::restore::is_off();

        // Окно прокси Telegram сами не открываем: только когда человек
        // выбрал Telegram в мастере или в «Приложениях». Раз в минуту при
        // живом мосте - только решение перехода 1.1.0 об отложенном Telegram
        // (его строка остаётся, если он идёт через мост).
        if tick % LATENCY_EVERY_TICKS == 6 && listening && !switched_off {
            crate::apps::settle_telegram_choice();
        }

        // Подключённое приложение открылось мимо прокси (например, система
        // сама открыла его после перезагрузки) - уведомление с перезапуском.
        // Первая проверка через ~20 с после старта, дальше раз в ~30 с; только
        // при живом мосте: перезапускать через неготовый мост бессмысленно.
        if tick % BYPASS_EVERY_TICKS == 4 && health.is_some() && !switched_off {
            crate::bypass_watch::check(&app, &mut bypass);
        }

        let upstream_ok = health
            .as_ref()
            .map(|hh| hh.upstreams.iter().all(|u| u.healthy))
            .unwrap_or(true);
        let high_ping = ping_high_streak >= PING_ALERT_STREAK;
        // Жёлтая иконка - только когда не отвечает ни один прокси. Если упал
        // один из нескольких, трафик идёт через остальные: иконка зелёная,
        // о проблеме говорит подсказка (и мигание орба в окне).
        let all_down = health
            .as_ref()
            .is_some_and(|hh| !hh.upstreams.is_empty() && hh.upstreams.iter().all(|u| !u.healthy));

        let state = if !listening {
            BridgeState::Down
        } else if all_down || high_ping {
            BridgeState::Warn
        } else {
            BridgeState::Ok
        };

        // ── Иконка: меняем только на переходе (без мерцания) ──
        // (на macOS ещё и при смене темы, пока иконка тревожная)
        let (bytes, template, variant) = tray_icon_for(state);
        if prev_icon != Some(variant) {
            // Порядок важен: set_icon создаёт новую картинку БЕЗ флага template
            // (tray-icon), флаг ставится уже на неё. Наоборот - чёрная «C»
            // на тёмной строке меню, то есть невидимая иконка.
            if let Ok(img) = tauri::image::Image::from_bytes(bytes) {
                let _ = h.tray.set_icon(Some(img));
            }
            let _ = h.tray.set_icon_as_template(template);
            prev_icon = Some(variant);
        }

        // ── Tooltip ──
        // set_tooltip - вызов в UI-поток; дёргаем только когда текст поменялся.
        let tooltip = describe(state, &health, last_latency_ms);
        if tooltip != prev_tooltip {
            let _ = h.tray.set_tooltip(Some(&tooltip));
            prev_tooltip = tooltip;
        }

        // ── Уведомления на переходах ──
        match (prev_state, state) {
            (Some(BridgeState::Ok | BridgeState::Warn), BridgeState::Down) => {
                if !shim::manually_stopped() {
                    conn_log::record(Kind::BridgeDown, None, None);
                    bridge_logged_down = true;
                    if nf_down.ready() {
                        corner_toast(&app, "bridge-down", "Мост остановился", "Перезапустится автоматически за ~5 секунд");
                    }
                }
            }
            // None - первый тик после запуска программы (сбой мог остаться с прошлого раза).
            (None | Some(BridgeState::Down), BridgeState::Ok | BridgeState::Warn) => {
                if bridge_logged_down {
                    conn_log::record(Kind::BridgeUp, None, None);
                    bridge_logged_down = false;
                }
                if prev_state.is_some() && nf_up.ready() {
                    corner_toast(&app, "bridge-up", "Мост снова работает", "Соединения идут как обычно");
                }
            }
            _ => {}
        }
        // Мост перезапустился между двумя тиками (время работы сбросилось), а
        // остановку мы не успели увидеть.
        if bridge_restarted && state != BridgeState::Down && prev_state != Some(BridgeState::Down) {
            conn_log::record(Kind::BridgeRestart, None, None);
        }
        bridge_restarted = false;
        // Журнал: «ни один прокси не отвечает» и отдельные прокси пула. Пишем,
        // когда сбой держится UPSTREAM_ALERT_TICKS тиков (как и тревога) и
        // интернет есть; возвращение - сразу, как только ответ пошёл.
        // Нет ответа healthz (мост перезапускается, запрос не удался) - счётчики
        // и записанные сбои не трогаем.
        if health.is_some() {
            all_down_ticks = if all_down { all_down_ticks + 1 } else { 0 };
        }
        let mut inet: Option<bool> = None;
        let mut internet = || *inet.get_or_insert_with(internet_ok);
        let pool_names: Vec<(String, bool)> = health
            .as_ref()
            .map(|hh| hh.upstreams.iter().map(|u| (u.url.clone(), u.healthy)).collect())
            .unwrap_or_default();
        if all_down_ticks == UPSTREAM_ALERT_TICKS && internet() {
            let name = if pool_names.len() == 1 { health_proxy_name(tick_settings.get(), Some(&pool_names[0].0)) } else { None };
            conn_log::record(Kind::NetDown, name.as_deref(), None);
            net_logged_down = true;
        }
        if net_logged_down && !all_down && health.is_some() {
            conn_log::record(Kind::NetUp, None, None);
            net_logged_down = false;
        }
        // Статистика: подтверждённый сбой (как в журнале) копится за сутки -
        // флаг «долгий сбой». Только пока есть интернет (проверка раз в
        // минуту): без сети прокси ни при чём. Сбой мог остаться открытым с
        // прошлого запуска - первая проверка сразу.
        if net_logged_down && all_down {
            if outage_inet.is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(60)) {
                outage_inet = Some((Instant::now(), internet()));
            }
            if outage_inet.is_some_and(|(_, ok)| ok) {
                crate::telemetry::note_outage(TICK);
            }
        } else if !net_logged_down {
            outage_inet = None;
        }
        if pool_names.len() > 1 {
            // Метки прокси - только когда есть что записать в журнал.
            let name = |url: &str| conn_log::display_name(&tick_settings.get().proxy_labels, url);
            for (kind, name) in pool_log_events(&pool_names, &mut proxy_bad_ticks, &mut proxy_logged_down, &mut internet, name) {
                conn_log::record(kind, Some(&name), None);
            }
        } else if health.is_some() {
            // Пул реально стал из одного прокси (или пуст).
            proxy_bad_ticks.clear();
            proxy_logged_down.clear();
        }
        upstream_bad_ticks = if upstream_ok { 0 } else { upstream_bad_ticks + 1 };
        // Тревога - только если сбой держится UPSTREAM_ALERT_TICKS тиков (~30с)
        // и интернет у самого Mac есть: при отвалившемся Wi‑Fi прокси ни при чём.
        // Интернет - тот же замер, что для журнала на этом тике.
        if upstream_bad_ticks == UPSTREAM_ALERT_TICKS && internet() && nf_upstream.ready() {
            let pool = health.as_ref().map(|hh| hh.upstreams.len()).unwrap_or(1);
            let bad: Vec<&str> = health
                .as_ref()
                .map(|hh| hh.upstreams.iter().filter(|u| !u.healthy).map(|u| u.url.as_str()).collect())
                .unwrap_or_default();
            let t = down_toast(tick_settings.get(), &bad, pool, crate::auto_update::now_secs());
            match t.renew.as_deref() {
                Some(addr) => {
                    let _ = crate::update_notify::show_toast_renew(&app, t.id, &t.title, &t.sub, addr);
                }
                None => corner_toast(&app, t.id, &t.title, &t.sub),
            }
            upstream_alerted = true;
        }
        // Парное «отбой тревоги» - иначе пользователь не знает, кончилось ли.
        if upstream_alerted && !prev_upstream_ok && upstream_ok && nf_upstream_back.ready() {
            let (title, sub) = proxy_toast_text(true, 1, None);
            corner_toast(&app, "proxy-back", &title, &sub);
            upstream_alerted = false;
        }

        prev_state = Some(state);
        prev_upstream_ok = upstream_ok;
        tick = tick.wrapping_add(1);
        std::thread::sleep(TICK);
    }
}

/// Запасной путь к прокси на тиках монитора: переходы путей (журнал,
/// уведомление, статистика) и смена VPN (правила моста зависят от него).
/// Запасной путь выключен - ничего сверх прежнего: ни vpn::status, ни записей.
#[derive(Default)]
struct RouteWatch {
    tracker: crate::vpn_fallback::Tracker,
    /// Туннель из /healthz на прошлом тике (Some - следили).
    tunnel: Option<crate::vpn_fallback::TunnelSig>,
    /// Прокси моста по номерам: адреса из настроек (подписи для журнала) и
    /// их отпечатки (ключи переходов: у одного адреса бывает несколько логинов).
    proxies: Vec<String>,
    idents: Vec<String>,
    /// Адреса из /healthz, к которым относятся `proxies`: сменились - перечитать.
    /// None - ещё не читали.
    heads: Option<Vec<String>>,
}

impl RouteWatch {
    /// `restarted` - мост перезапустился (счётчики переходов у него с нуля).
    fn tick(&mut self, app: &AppHandle, raw: &serde_json::Value, settings: &mut TickSettings, tick: u32, restarted: bool) {
        use crate::vpn_fallback as vf;
        let enabled = vf::bridge_enabled(raw);
        // Настройка включена, а мост её не применяет (пауза под рабочим VPN
        // с прошлого запуска программы): за VPN всё равно следим, иначе пауза
        // не снимется. enabled() - из памяти, с выключенной ничего не стоит.
        if enabled || vf::watching() || vf::enabled() {
            let sig = vf::TunnelSig::of(raw);
            let changed = self.tunnel.as_ref() != Some(&sig);
            self.tunnel = Some(sig);
            // Туннель появился, пропал, сменил имя или номер, туннелей стало
            // больше или меньше - сразу; Happ поверх того же туннеля и рабочий
            // VPN без туннеля видны только по программе - раз в минуту.
            if changed || tick % 12 == 0 {
                vf::recheck_vpn();
            }
        } else {
            self.tunnel = None;
        }
        if !enabled {
            // Выключили или пауза: пути забыть, а когда говорили уведомлением -
            // помнить (иначе после паузы оно прозвучало бы снова сразу).
            self.tracker.forget_paths();
            return;
        }
        if restarted {
            self.tracker.bridge_restarted();
        }
        self.load_proxies(raw, settings, restarted || tick % 12 == 0);
        let now = Instant::now();
        let notes = self.tracker.observe(raw, &self.idents, now);
        let via = vf::any_via_vpn(raw);
        let switches = notes.iter().filter(|n| matches!(n, vf::RouteNote::ToVpn { .. })).count() as u32;
        vf::note_usage(via, switches);
        if notes.is_empty() {
            return;
        }
        let vpn = crate::vpn::status().name;
        for note in notes {
            if !vf::journal_worthy(&note) {
                continue;
            }
            // Подпись человека, если она не адрес; адресов в журнале нет.
            let mut name = |i: usize| self.proxies.get(i).and_then(|u| vf::label_of(settings.get(), u));
            match note {
                vf::RouteNote::ToVpn { index, url, stage } => {
                    let n = name(index);
                    conn_log::record_route(Kind::RouteVpn, n.as_deref(), vpn.as_deref(), stage.as_deref());
                    if self.tracker.toast_due(index, self.idents.get(index), &url, now) {
                        let (title, sub) = vf::toast_text(vpn.as_deref());
                        crate::update_notify::show_toast_text(app, vf::TOAST_ID, &title, &sub);
                    }
                }
                vf::RouteNote::ToDirect { index, stage, .. } => {
                    let n = name(index);
                    conn_log::record_route(Kind::RouteDirect, n.as_deref(), vpn.as_deref(), stage.as_deref());
                }
                vf::RouteNote::Refused { index, .. } => {
                    let n = name(index);
                    conn_log::record_route(Kind::RouteRefused, n.as_deref(), vpn.as_deref(), None);
                }
                vf::RouteNote::VpnGoneDown { index, .. } => {
                    let n = name(index);
                    conn_log::record_route(Kind::VpnGoneProxyDown, n.as_deref(), None, None);
                }
            }
        }
    }

    /// Прокси моста по номерам из настроек (тот же список, что в правилах
    /// моста). Перечитываем, когда сменился список в /healthz, после
    /// перезапуска моста и раз в минуту (сменили логин у того же адреса).
    fn load_proxies(&mut self, raw: &serde_json::Value, settings: &mut TickSettings, force: bool) {
        let heads: Vec<String> = raw["upstreams"]
            .as_array()
            .map(|a| a.iter().map(|u| u["url"].as_str().unwrap_or("").to_string()).collect())
            .unwrap_or_default();
        if !force && self.heads.as_ref() == Some(&heads) {
            return;
        }
        let list = crate::settings::bridge_upstreams(settings.get());
        self.idents = list.iter().map(|u| crate::bridge_rules::proxy_ident(u)).collect();
        self.proxies = list;
        self.heads = Some(heads);
    }
}

/// Имя прокси из ответа моста для журнала и уведомлений: метка человека или
/// host:port. None - адреса нет.
fn health_proxy_name(s: &crate::settings::Settings, url: Option<&str>) -> Option<String> {
    let url = url?;
    Some(conn_log::display_name(&s.proxy_labels, url)).filter(|n| !n.is_empty())
}

/// Настройки на один тик монитора. Журнал (метки прокси), уведомление о
/// сбое (срок купленного прокси) и медленный прокси берут один снимок:
/// файл читается не больше раза за тик и только когда он правда нужен.
struct TickSettings {
    load: fn() -> crate::settings::Settings,
    loaded: Option<crate::settings::Settings>,
}

impl TickSettings {
    fn new(load: fn() -> crate::settings::Settings) -> Self {
        TickSettings { load, loaded: None }
    }

    fn get(&mut self) -> &crate::settings::Settings {
        let load = self.load;
        self.loaded.get_or_insert_with(load)
    }
}

/// Отдельные прокси пула на этом тике: счётчики сбоев и что записать в
/// журнал. Сбой - когда держится UPSTREAM_ALERT_TICKS тиков и интернет есть,
/// возвращение - сразу. `name` - имя прокси для журнала (метка человека или
/// host:port). Зовётся, только когда есть что записать, и не больше раза на
/// прокси: раньше метки читались из настроек на каждый прокси каждые 5 секунд.
fn pool_log_events(
    pool: &[(String, bool)],
    bad_ticks: &mut std::collections::HashMap<String, u32>,
    logged_down: &mut std::collections::HashSet<String>,
    mut internet: impl FnMut() -> bool,
    mut name: impl FnMut(&str) -> String,
) -> Vec<(Kind, String)> {
    let mut names: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    let mut name_of = |url| names.entry(url).or_insert_with(|| name(url)).clone();
    let mut out = Vec::new();
    for (url, healthy) in pool {
        let n = bad_ticks.entry(url.clone()).or_insert(0);
        *n = if *healthy { 0 } else { *n + 1 };
        if *n == UPSTREAM_ALERT_TICKS && internet() {
            let name = name_of(url.as_str());
            logged_down.insert(name.clone());
            out.push((Kind::ProxyDown, name));
        }
        // Записанный сбой (в том числе из журнала прошлого запуска) ищется
        // по имени, поэтому имя нужно, пока хоть один сбой открыт.
        if *healthy && !logged_down.is_empty() {
            let name = name_of(url.as_str());
            if logged_down.remove(&name) {
                out.push((Kind::ProxyUp, name));
            }
        }
    }
    // Сбой прокси, которого под этим именем в пуле больше нет (убрали или
    // переименовали, пока не работал), не закрылся бы никогда, а имена
    // искались бы на каждом тике. Забываем молча, как при пуле из одного.
    if !logged_down.is_empty() {
        let current: std::collections::HashSet<String> = pool.iter().map(|(u, _)| name_of(u.as_str())).collect();
        logged_down.retain(|n| current.contains(n));
    }
    out
}

/// Сколько тиков подряд должны расти отказы 429, чтобы сказать человеку:
/// 3 тика = 15 секунд. Пара отказов на всплеске - не повод для уведомления.
const BUSY_ALERT_TICKS: u32 = 3;

/// Следит за счётчиками 429 у прокси моста (`busy`): рост несколько тиков
/// подряд - поставщик держит лимит одновременных соединений.
#[derive(Default)]
struct BusyTracker {
    last: std::collections::HashMap<String, u64>,
    streak: std::collections::HashMap<String, u32>,
}

impl BusyTracker {
    /// Прокси, о котором пора сказать (ровно на пороге, не каждый тик).
    /// Первый взгляд на счётчик только запоминает его: после запуска
    /// программы старые отказы моста - не новость. Счётчик меньше прежнего -
    /// мост перезапустился, считаем заново.
    fn tick<'a>(&mut self, counts: &[(&'a str, u64)]) -> Option<&'a str> {
        let mut due = None;
        for (url, n) in counts {
            let grew = self.last.insert(url.to_string(), *n).is_some_and(|prev| *n > prev);
            let s = self.streak.entry(url.to_string()).or_insert(0);
            *s = if grew { *s + 1 } else { 0 };
            if *s == BUSY_ALERT_TICKS && due.is_none() {
                due = Some(*url);
            }
        }
        due
    }
}

/// Текст уведомления о лимите соединений: заголовок и строка (до ~70 знаков).
fn busy_toast_text(name: Option<&str>) -> (String, String) {
    const MAX: usize = 70;
    let base = "Лимит соединений у поставщика - закройте лишние программы";
    let sub = match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => {
            let with = format!("{n}. {base}");
            if with.chars().count() <= MAX { with } else { base.to_string() }
        }
        None => base.to_string(),
    };
    ("Прокси перегружен".to_string(), sub)
}

/// Наше уведомление в углу экрана (прокси, мост, медленная связь). «Не
/// беспокоить» - молчим. Системным тостом не дублируем и не заменяем: он
/// выглядел убого, а состояние и так видно в окне программы.
fn corner_toast(app: &AppHandle, id: &str, title: &str, sub: &str) {
    let _ = crate::update_notify::show_toast_text(app, id, title, sub);
}

/// Уведомление о сбое прокси.
struct DownToast {
    id: &'static str,
    title: String,
    sub: String,
    /// host:port для кнопки «Продлить» (срок купленного прокси вышел).
    renew: Option<String>,
}

/// Какое уведомление показать о сбое прокси. `bad` - неработающие прокси
/// (адреса из ответа моста). Если у купленного прокси из них вышел срок, дело
/// не в связи: «Срок прокси закончился» с кнопкой «Продлить», а не «не отвечает».
fn down_toast(s: &crate::settings::Settings, bad: &[&str], pool: usize, now: u64) -> DownToast {
    let name = |u: &str| Some(conn_log::display_name(&s.proxy_labels, u)).filter(|n| !n.is_empty());
    if let Some((url, addr)) = bad.iter().find_map(|u| crate::shop::expired_addr(s, u, now).map(|a| (*u, a))) {
        let (title, sub) = crate::shop::expired_text(name(url).as_deref());
        return DownToast { id: crate::shop::TOAST_EXPIRED, title, sub, renew: Some(addr) };
    }
    let (title, sub) = proxy_toast_text(false, pool, bad.first().and_then(|u| name(u)).as_deref());
    DownToast { id: "proxy-down", title, sub, renew: None }
}

/// Тексты окна о прокси: заголовок и строка под ним (до ~70 знаков).
/// `pool` - сколько прокси в пуле: при нескольких остальные сервисы идут на
/// резервный, закреплённый Claude ждёт свой (IP не меняется).
fn proxy_toast_text(back: bool, pool: usize, name: Option<&str>) -> (String, String) {
    const MAX: usize = 70;
    let (title, base) = if back {
        ("Прокси снова работает", "Соединения идут как обычно")
    } else if pool > 1 {
        ("Прокси не отвечает", "Claude ждёт свой прокси, остальные идут на резервный")
    } else {
        ("Прокси не отвечает", "Мост повторяет подключение, IP не меняется")
    };
    let sub = match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => {
            let with = format!("{n}. {base}");
            if with.chars().count() <= MAX { with } else { base.to_string() }
        }
        None => base.to_string(),
    };
    (title.to_string(), sub)
}

/// Подсказка значка, когда мост не слушает. `off` - программа отключена
/// («Вернуть как было»): мост держится остановленным тем же флагом, что
/// после «Остановить», но человек отключал программу, а не мост.
fn down_tooltip(off: bool, manually_stopped: bool) -> &'static str {
    if off {
        "Clod Helper отключён"
    } else if manually_stopped {
        "Clod Helper - мост остановлен вручную"
    } else {
        "Clod Helper - мост не работает!"
    }
}

fn describe(
    state: BridgeState,
    health: &Option<Health>,
    latency: Option<u128>,
) -> String {
    match state {
        BridgeState::Down => down_tooltip(crate::restore::is_off(), shim::manually_stopped()).into(),
        _ => match health {
            Some(hh) => {
                let mode = if hh.mode == "smart" { "smart" } else { "весь трафик" };
                let ping = latency.map(|ms| format!(" · пинг {ms} мс")).unwrap_or_default();
                let bad = hh.upstreams.iter().filter(|u| !u.healthy).count();
                let warn = match bad {
                    0 => String::new(),
                    n if n == hh.upstreams.len() => " · прокси не отвечают".into(),
                    1 => " · 1 прокси не отвечает".into(),
                    n => format!(" · {n} прокси не отвечают"),
                };
                format!("Clod Helper - мост активен · {mode} · соединений: {}{ping}{warn}", hh.active)
            }
            None => "Clod Helper - мост активен (легаси, без телеметрии)".into(),
        },
    }
}

/// Порт моста слушается? Лёгкий connect - без скана процессов.
fn port_listening() -> bool {
    let addr: SocketAddr = format!("127.0.0.1:{LISTEN_PORT}").parse().unwrap();
    TcpStream::connect_timeout(&addr, Duration::from_millis(600)).is_ok()
}

/// Хоть одно окно программы на экране: видно и не свёрнуто. Главное окно в
/// трее и спрятанный трей-попап не в счёт.
fn any_window_on_screen(app: &AppHandle) -> bool {
    use tauri::Manager;
    app.webview_windows()
        .values()
        .any(|w| w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false))
}

/// Опрашивать ли на этом тике остальные входы моста. Окно на экране - каждый
/// тик: «Обзор» показывает живые счётчики. Все окна скрыты - раз в
/// HIDDEN_EXTRA_EVERY_TICKS: эти счётчики нужны только подсказке трея и
/// статистике. Прежних ответов нет или мост перезапускался - сразу.
fn extra_poll_due(on_screen: bool, extra_fresh: bool, tick: u32) -> bool {
    on_screen || !extra_fresh || tick % HIDDEN_EXTRA_EVERY_TICKS == 0
}

/// GET /healthz мини-клиентом на std::net (монитор - обычный поток, не tokio).
/// Счётчики соединений - по всему мосту (см. merge_listener). `poll_extra` -
/// заново опросить остальные входы; иначе к общему входу добавляются их
/// прошлые ответы из `extra`.
fn fetch_healthz(
    extra: &mut Vec<serde_json::Value>,
    poll_extra: bool,
) -> Option<(Health, serde_json::Value)> {
    let mut raw = fetch_healthz_port(LISTEN_PORT, Duration::from_millis(800))?;
    if poll_extra {
        *extra = other_health_ports()
            .into_iter()
            .filter_map(|port| fetch_healthz_port(port, Duration::from_millis(300)))
            .collect();
    }
    for other in extra.iter() {
        merge_listener(&mut raw, other);
    }
    let h = serde_json::from_value::<Health>(raw.clone()).ok()?;
    Some((h, raw))
}

pub(crate) fn fetch_healthz_port(port: u16, connect: Duration) -> Option<serde_json::Value> {
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().ok()?;
    let mut s = TcpStream::connect_timeout(&addr, connect).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    s.write_all(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .ok()?;
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    let body = text.split("\r\n\r\n").nth(1)?;
    serde_json::from_str(body.trim()).ok()
}

/// Остальные HTTP-входы моста со своими счётчиками: строгий вход Claude и
/// закреплённые за прокси пула (по одному на прокси). SOCKS-вход Telegram
/// (8891) не HTTP - его статистики в /healthz нет.
pub(crate) fn other_health_ports() -> Vec<u16> {
    let pool = pool_len() as u16;
    [crate::claude_desktop::PROXY_PORT, crate::tasks::SITES_PORT]
        .into_iter()
        .chain((0..pool.min(5)).map(|i| crate::tasks::PIN_PORT_BASE + i))
        .collect()
}

/// Метка файла настроек (время изменения, размер): меняется при каждой записи
/// (save пишет новый файл и подменяет им старый). None - файла нет.
type SettingsStamp = Option<(std::time::SystemTime, u64)>;

fn settings_stamp() -> SettingsStamp {
    // Тот же путь, что у settings::load (settings_path).
    let path = dirs::config_dir()?.join("Clod Helper").join("settings.json");
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Длина пула прокси. Раньше на каждом тике монитора (и каждом запросе
/// здоровья из окна) settings.json читался и разбирался целиком ради одного
/// числа. Теперь - одно чтение метки файла, разбор только после записи.
fn pool_len() -> usize {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(SettingsStamp, usize)>> = Mutex::new(None);
    let stamp = settings_stamp();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, n)) = cache.as_ref() {
        if *s == stamp {
            return *n;
        }
    }
    let n = crate::settings::effective_proxies(&crate::settings::load()).len();
    *cache = Some((stamp, n));
    n
}

/// Общий HTTP-клиент для запросов к самому мосту на 127.0.0.1 («Подсмотреть»
/// раз в 1,5 с, проверка входа Claude раз в 200 мс при запуске). Сборка
/// клиента reqwest (TLS-настройки, корневые сертификаты) не бесплатная, а
/// раньше шла на каждый запрос. Без системного прокси и редиректов; простаивающие
/// соединения не держим (мост всё равно закрывает их после ответа). Таймаут -
/// у каждого запроса свой.
pub(crate) fn loopback_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c);
    }
    let c = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .pool_max_idle_per_host(0)
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("client: {e}"))?;
    Ok(CLIENT.get_or_init(|| c))
}

/// Добавить к /healthz общего входа счётчики другого входа моста: у каждого
/// входа они свои (upstream'ы - общие), а «Обзор» и трей показывают трафик
/// всего моста - Claude Desktop, например, ходит только через свой вход
/// 8890, и по общему его трафика не было видно вовсе.
pub(crate) fn merge_listener(main: &mut serde_json::Value, other: &serde_json::Value) {
    if other["service"] != "clod-bridge" {
        return;
    }
    for key in ["total", "active", "via_upstream", "via_direct", "errors"] {
        let sum = main[key].as_u64().unwrap_or(0) + other[key].as_u64().unwrap_or(0);
        main[key] = sum.into();
    }
    // Журналы сбоев - на общей шкале времени (все входы в одном процессе).
    if let Some(theirs) = other["last_errors"].as_array().filter(|a| !a.is_empty()) {
        let mut all: Vec<serde_json::Value> = main["last_errors"].as_array().cloned().unwrap_or_default();
        all.extend(theirs.iter().cloned());
        all.sort_by_key(|e| e["t"].as_u64().unwrap_or(0));
        let keep = all.split_off(all.len().saturating_sub(20));
        main["last_errors"] = keep.into();
    }
}

/// host:port из masked-URL upstream'а ("http://user:****@host:port" | "http://host:port").
fn upstream_addr(url_masked: &str) -> Option<String> {
    let rest = url_masked.split("://").nth(1)?;
    Some(rest.rsplit('@').next()?.trim_end_matches('/').to_string())
}

/// Медиана трёх TCP-коннектов до upstream, мс. Один замер врёт: потерянный
/// SYN даёт «2-3 секунды» при живом прокси. Неудачные попытки не считаются;
/// None - не подключились ни разу.
fn measure_latency_median(addr: &str, ident: Option<&str>) -> Option<u128> {
    let mut v: Vec<u128> = (0..3).filter_map(|_| measure_connect_ms(addr, ident)).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    Some(v[v.len() / 2])
}

/// Пинг до upstream меряем в отдельном коротком потоке, а не в потоке
/// монитора: мёртвый или медленный прокси давал до 12 секунд блокировки
/// (3 коннекта по 4 с), и на это время замирали иконка трея, tooltip и
/// уведомления. Монитор запускает замер и читает прошлый результат, не
/// блокируясь.
/// Последний замер: адрес прокси и пинг до него. Адрес нужен, чтобы после
/// смены основного прокси не оценивать новый по пингу старого.
static LATENCY_MS: Mutex<Option<(String, Option<u128>)>> = Mutex::new(None);
static LATENCY_PROBING: AtomicBool = AtomicBool::new(false);

/// Отметить начало замера; false - прошлый ещё идёт, второй не запускаем.
fn begin_latency_probe() -> bool {
    !LATENCY_PROBING.swap(true, Ordering::SeqCst)
}

/// Замер закончился - можно запускать следующий.
fn end_latency_probe() {
    LATENCY_PROBING.store(false, Ordering::SeqCst);
}

/// Запустить замер пинга в фоне (если прошлый уже закончился). Результат
/// попадёт в LATENCY_MS к следующему тику латентности. `ident` - отпечаток
/// прокси (bridge_rules::proxy_ident), если путь к нему решает мост.
fn spawn_latency_probe(addr: String, ident: Option<String>) {
    if !begin_latency_probe() {
        return;
    }
    std::thread::spawn(move || {
        let ms = measure_latency_median(&addr, ident.as_deref());
        if let Ok(mut g) = LATENCY_MS.lock() {
            *g = Some((addr, ms));
        }
        end_latency_probe();
    });
}

/// Последний измеренный пинг до этого прокси (из фонового замера), не
/// блокируя. Замер другого адреса не считается.
fn latency_ms(addr: &str) -> Option<u128> {
    let g = LATENCY_MS.lock().ok()?;
    g.as_ref().filter(|(a, _)| a == addr).and_then(|(_, ms)| *ms)
}

/// Есть ли интернет у самого Mac (мимо прокси)? Если нет - проблема в Wi‑Fi,
/// а не в прокси, и тревожить «прокси не отвечает» нельзя. Два независимых
/// адреса: Cloudflare и Яндекс DNS.
fn internet_ok() -> bool {
    ["1.1.1.1:443", "77.88.8.8:53"].iter().any(|a| {
        a.parse::<SocketAddr>()
            .is_ok_and(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(1500)).is_ok())
    })
}

/// Время TCP-коннекта до upstream, мс. None - не подключились (это отдельно
/// подсветит healthz как unhealthy при реальном использовании).
fn measure_connect_ms(addr: &str, ident: Option<&str>) -> Option<u128> {
    let sock = addr.to_socket_addrs().ok()?.next()?;
    let start = Instant::now();
    // Мимо VPN, как ходит мост: иначе замер мерил бы путь через сервер VPN.
    // С запасным путём - тем путём, что мост выбрал для этого прокси.
    crate::net_bypass::connect_timeout_for(&sock, ident, Duration::from_secs(4)).ok()?;
    Some(start.elapsed().as_millis())
}

#[cfg(test)]
mod tests {
    use super::{win_tray_file, begin_latency_probe, end_latency_probe, BridgeState, extra_poll_due, merge_listener, proxy_toast_text, vpn_toast_due, vpn_toast_text, BypassHealth, HIDDEN_EXTRA_EVERY_TICKS};

    #[test]
    fn switched_off_tray_tooltip_says_program_is_off() {
        // Отключили программу: не «мост остановлен вручную», хотя флаг тот же.
        assert_eq!(super::down_tooltip(true, true), "Clod Helper отключён");
        assert_eq!(super::down_tooltip(true, false), "Clod Helper отключён");
        assert_eq!(super::down_tooltip(false, true), "Clod Helper - мост остановлен вручную");
        assert_eq!(super::down_tooltip(false, false), "Clod Helper - мост не работает!");
    }

    #[test]
    fn latency_counts_only_for_the_same_proxy() {
        // После смены основного прокси пинг старого не оценивает новый.
        *super::LATENCY_MS.lock().unwrap() = Some(("1.2.3.4:8000".into(), Some(900)));
        assert_eq!(super::latency_ms("1.2.3.4:8000"), Some(900));
        assert_eq!(super::latency_ms("5.6.7.8:8000"), None);
    }

    #[test]
    fn latency_probe_does_not_overlap() {
        // Гарантия неблокирующего замера: пока один идёт, второй не стартует.
        assert!(begin_latency_probe(), "первый замер стартует");
        assert!(!begin_latency_probe(), "второй не стартует, пока идёт первый");
        end_latency_probe();
        assert!(begin_latency_probe(), "после завершения можно снова");
        end_latency_probe();
    }

    #[test]
    fn win_tray_file_picks_by_state_and_taskbar() {
        assert_eq!(win_tray_file(BridgeState::Ok, false), "tray-ok.png");
        assert_eq!(win_tray_file(BridgeState::Warn, false), "tray-warn.png");
        assert_eq!(win_tray_file(BridgeState::Down, false), "tray-down.png");
        assert_eq!(win_tray_file(BridgeState::Ok, true), "tray-ok-light.png");
        assert_eq!(win_tray_file(BridgeState::Warn, true), "tray-warn-light.png");
        assert_eq!(win_tray_file(BridgeState::Down, true), "tray-down-light.png");
    }

    #[test]
    fn pool_names_only_when_there_is_something_to_log() {
        use super::{pool_log_events, Kind, UPSTREAM_ALERT_TICKS};
        let (a, b) = ("http://a:1".to_string(), "http://b:2".to_string());
        let pool = |b_ok: bool| vec![(a.clone(), true), (b.clone(), b_ok)];
        let mut bad = std::collections::HashMap::new();
        let mut down = std::collections::HashSet::new();
        let mut asked: Vec<String> = Vec::new();
        let mut tick = |p: &[(String, bool)], inet: bool, asked: &mut Vec<String>| {
            pool_log_events(p, &mut bad, &mut down, || inet, |u: &str| {
                asked.push(u.to_string());
                format!("name {u}")
            })
        };
        // Здоровый пул и начало сбоя до порога: имена не нужны.
        for _ in 0..3 {
            assert!(tick(&pool(true), true, &mut asked).is_empty());
        }
        for _ in 1..UPSTREAM_ALERT_TICKS {
            assert!(tick(&pool(false), true, &mut asked).is_empty());
        }
        assert!(asked.is_empty(), "{asked:?}");
        // Порог: сбой записан под именем. Пока он открыт, имена ищутся,
        // но не больше раза на прокси за тик.
        assert_eq!(tick(&pool(false), true, &mut asked), [(Kind::ProxyDown, format!("name {b}"))]);
        assert_eq!(asked, [b.clone(), a.clone()]);
        asked.clear();
        assert!(tick(&pool(false), true, &mut asked).is_empty());
        assert_eq!(asked, [a.clone(), b.clone()]);
        // Вернулся - сразу запись; дальше имена снова не нужны.
        assert_eq!(tick(&pool(true), true, &mut asked), [(Kind::ProxyUp, format!("name {b}"))]);
        asked.clear();
        assert!(tick(&pool(true), true, &mut asked).is_empty());
        assert!(asked.is_empty(), "{asked:?}");
        // Без интернета на пороге сбой не пишется (прокси ни при чём).
        for _ in 0..UPSTREAM_ALERT_TICKS + 2 {
            assert!(tick(&pool(false), false, &mut asked).is_empty());
        }
        assert!(asked.is_empty(), "{asked:?}");
    }

    #[test]
    fn pool_closes_or_forgets_failures_from_before() {
        use super::{pool_log_events, Kind};
        let pool = vec![("http://a:1".to_string(), true), ("http://b:2".to_string(), true)];
        let mut bad = std::collections::HashMap::new();
        let name = |u: &str| format!("name {u}");
        // Сбой из журнала прошлого запуска: прокси здоров - сразу «вернулся».
        let mut down = std::collections::HashSet::from(["name http://a:1".to_string()]);
        let ev = pool_log_events(&pool, &mut bad, &mut down, || true, name);
        assert_eq!(ev, [(Kind::ProxyUp, "name http://a:1".to_string())]);
        assert!(down.is_empty());
        // Прокси под этим именем в пуле нет (убрали или переименовали):
        // записи нет, сбой забыт, и на следующем тике имена не нужны.
        let mut down = std::collections::HashSet::from(["Немецкий".to_string()]);
        assert!(pool_log_events(&pool, &mut bad, &mut down, || true, name).is_empty());
        assert!(down.is_empty());
        let mut asked = 0;
        pool_log_events(&pool, &mut bad, &mut down, || true, |u: &str| {
            asked += 1;
            name(u)
        });
        assert_eq!(asked, 0);
    }

    #[test]
    fn proxy_toast_texts_are_short_and_plain() {
        let (t, s) = proxy_toast_text(false, 1, Some("Немецкий"));
        assert_eq!(t, "Прокси не отвечает");
        assert!(s.starts_with("Немецкий. "), "{s}");
        let (_, s) = proxy_toast_text(false, 3, None);
        assert!(s.contains("Claude ждёт свой прокси"), "{s}");
        // Длинное имя не раздувает строку: остаётся только пояснение.
        let long = "ооооооооооооооооооооооооооооооооооооооооо";
        let (_, s) = proxy_toast_text(false, 1, Some(long));
        assert!(!s.contains(long));
        for (back, pool, name) in [(false, 1, None), (false, 2, Some("1.2.3.4:8000")), (true, 1, Some("Резерв")), (true, 1, None)] {
            let (t, s) = proxy_toast_text(back, pool, name);
            assert!(s.chars().count() <= 70, "{s}");
            for x in [&t, &s] {
                assert!(!x.contains('\u{2014}') && !x.contains('\u{2013}') && !x.contains('\u{2192}'), "{x}");
            }
        }
        let (t, s) = proxy_toast_text(true, 1, None);
        assert_eq!((t.as_str(), s.as_str()), ("Прокси снова работает", "Соединения идут как обычно"));
    }

    /// Лимит соединений: говорим, только когда отказы 429 растут
    /// BUSY_ALERT_TICKS тиков подряд, один раз на волну; старые отказы при
    /// первом взгляде и перезапуск моста - не новость.
    #[test]
    fn busy_alert_needs_a_streak_and_fires_once() {
        use super::{BusyTracker, BUSY_ALERT_TICKS};
        let mut b = BusyTracker::default();
        assert_eq!(b.tick(&[("a", 500)]), None, "старые отказы с запуска моста");
        let mut n = 500;
        for _ in 1..BUSY_ALERT_TICKS {
            n += 7;
            assert_eq!(b.tick(&[("a", n)]), None);
        }
        n += 7;
        assert_eq!(b.tick(&[("a", n)]), Some("a"));
        n += 7;
        assert_eq!(b.tick(&[("a", n)]), None, "не на каждом тике");
        // Затишье обнуляет серию.
        assert_eq!(b.tick(&[("a", n)]), None);
        // Мост перезапустился: счётчик с нуля.
        assert_eq!(b.tick(&[("a", 0)]), None);
        assert_eq!(b.tick(&[("a", 2)]), None);
        // Отказы через тик, без серии - молчим.
        let mut c = BusyTracker::default();
        c.tick(&[("x", 0)]);
        for v in [1, 1, 2, 2, 3, 3] {
            assert_eq!(c.tick(&[("x", v)]), None);
        }
    }

    #[test]
    fn busy_toast_text_is_short_and_plain() {
        use super::busy_toast_text;
        let (t, s) = busy_toast_text(Some("CLAUDE"));
        assert_eq!(t, "Прокси перегружен");
        assert_eq!(s, "CLAUDE. Лимит соединений у поставщика - закройте лишние программы");
        let long = "оооооооооооооооооооооооооооооо";
        let (_, s) = busy_toast_text(Some(long));
        assert!(!s.contains(long));
        for x in [busy_toast_text(None).1, s] {
            assert!(x.chars().count() <= 70, "{x}");
            assert!(!x.contains('\u{2014}') && !x.contains('\u{2013}') && !x.contains('\u{2192}'), "{x}");
        }
    }

    /// Сбой на пороге: журнал (общий сбой и отдельные прокси) и уведомление
    /// берут один снимок настроек за тик, без сбоя файл не читается.
    #[test]
    fn tick_reads_settings_once_and_only_when_needed() {
        use super::{down_toast, health_proxy_name, pool_log_events, TickSettings, UPSTREAM_ALERT_TICKS};
        use std::sync::atomic::{AtomicUsize, Ordering};
        static LOADS: AtomicUsize = AtomicUsize::new(0);
        fn load() -> crate::settings::Settings {
            LOADS.fetch_add(1, Ordering::SeqCst);
            let mut s = crate::settings::Settings::default();
            s.proxy_labels.insert("http://u:p@10.0.0.1:8000".into(), "Финляндия".into());
            s
        }
        let mut ts = TickSettings::new(load);
        assert_eq!(LOADS.load(Ordering::SeqCst), 0, "не понадобились - не читаются");

        let pool = vec![("http://u:****@10.0.0.1:8000".to_string(), false), ("http://v:****@10.0.0.2:8000".to_string(), false)];
        let mut bad = std::collections::HashMap::from([(pool[0].0.clone(), UPSTREAM_ALERT_TICKS - 1), (pool[1].0.clone(), UPSTREAM_ALERT_TICKS - 1)]);
        let mut down = std::collections::HashSet::new();
        let net = health_proxy_name(ts.get(), None);
        assert_eq!(net, None);
        let ev = pool_log_events(&pool, &mut bad, &mut down, || true, |u: &str| crate::conn_log::display_name(&ts.get().proxy_labels, u));
        assert_eq!(ev.len(), 2);
        let urls: Vec<&str> = pool.iter().map(|(u, _)| u.as_str()).collect();
        let t = down_toast(ts.get(), &urls, pool.len(), 0);
        assert_eq!(t.id, "proxy-down");
        assert_eq!(health_proxy_name(ts.get(), Some(&pool[0].0)).as_deref(), Some("Финляндия"));
        assert_eq!(LOADS.load(Ordering::SeqCst), 1, "один снимок на тик");
    }

    #[test]
    fn expired_purchase_says_term_ended_not_down() {
        let mut s = crate::settings::Settings::default();
        let url = "http://buyer:pw@45.142.7.19:8000".to_string();
        s.proxy_labels.insert(url.clone(), "Финляндия".into());
        s.shop_proxies.insert(
            url,
            crate::settings::ShopMeta { key: "k".into(), expires_at: Some("2026-12-15T00:00:00Z".into()), ..Default::default() },
        );
        let end = crate::shop::iso_secs("2026-12-15T00:00:00Z").unwrap();
        // Адреса - как их отдаёт мост: пароль скрыт.
        let bad = ["http://u:****@10.0.0.9:8000", "http://buyer:****@45.142.7.19:8000"];
        let t = super::down_toast(&s, &bad, 2, end + 60);
        assert_eq!((t.id, t.title.as_str()), ("proxy-expired", "Срок прокси закончился"));
        assert!(t.sub.starts_with("Прокси Финляндия "), "{}", t.sub);
        assert_eq!(t.renew.as_deref(), Some("45.142.7.19:8000"));
        // До срока - обычное «не отвечает» о первом неработающем.
        let t = super::down_toast(&s, &bad, 2, end - 60);
        assert_eq!((t.id, t.title.as_str(), t.renew), ("proxy-down", "Прокси не отвечает", None));
        assert!(t.sub.starts_with("10.0.0.9:8000. "), "{}", t.sub);
    }

    #[test]
    fn vpn_toast_once_per_tunnel_and_outcome() {
        let st = |t: &str, ok: Option<bool>| Some(BypassHealth { tunnel: t.into(), ok });
        let mut last = None;
        // Ещё не подключались - молчим.
        assert_eq!(vpn_toast_due(&mut last, st("utun4", None)), None);
        assert_eq!(vpn_toast_due(&mut last, st("utun4", Some(true))), Some(true));
        assert_eq!(vpn_toast_due(&mut last, st("utun4", Some(true))), None);
        assert_eq!(vpn_toast_due(&mut last, st("utun4", Some(false))), Some(false));
        assert_eq!(vpn_toast_due(&mut last, st("utun4", Some(false))), None);
        // Выключили и включили снова - скажем снова.
        assert_eq!(vpn_toast_due(&mut last, None), None);
        assert_eq!(vpn_toast_due(&mut last, st("utun4", Some(false))), Some(false));
        // Другой туннель - тоже.
        assert_eq!(vpn_toast_due(&mut last, st("utun7", Some(false))), Some(false));
        assert_eq!(vpn_toast_text(true, Some("Happ")).0, "VPN Happ не мешает прокси");
        assert_eq!(vpn_toast_text(false, None).0, "VPN не пускает мимо себя");
    }
    use serde_json::json;

    #[test]
    fn extra_listeners_polled_rarely_only_in_tray() {
        // Окно на экране - каждый тик.
        assert!((0..20).all(|t| extra_poll_due(true, true, t)));
        // Все окна скрыты - раз в HIDDEN_EXTRA_EVERY_TICKS (~30с).
        let polled = (0..60).filter(|&t| extra_poll_due(false, true, t)).count();
        assert_eq!(polled, 60 / HIDDEN_EXTRA_EVERY_TICKS as usize);
        // Прошлых ответов нет (старт, перезапуск моста) - сразу.
        assert!(extra_poll_due(false, false, 1));
    }

    #[test]
    fn overview_counts_every_bridge_listener() {
        let mut main = json!({"service": "clod-bridge", "total": 2, "active": 0, "via_upstream": 0, "via_direct": 2,
            "errors": 1, "last_errors": [{"t": 50, "msg": "a"}], "upstreams": [{"url": "u", "healthy": true}]});
        let claude = json!({"service": "clod-bridge", "total": 3441, "active": 28, "via_upstream": 3439, "via_direct": 0,
            "errors": 2, "last_errors": [{"t": 10, "msg": "b"}, {"t": 90, "msg": "c"}]});
        merge_listener(&mut main, &claude);
        assert_eq!((main["total"].as_u64(), main["active"].as_u64()), (Some(3443), Some(28)));
        assert_eq!((main["via_upstream"].as_u64(), main["via_direct"].as_u64()), (Some(3439), Some(2)));
        assert_eq!(main["errors"].as_u64(), Some(3));
        let order: Vec<u64> = main["last_errors"].as_array().unwrap().iter().map(|e| e["t"].as_u64().unwrap()).collect();
        assert_eq!(order, vec![10, 50, 90], "журнал сбоев - по времени");
        assert_eq!(main["upstreams"].as_array().unwrap().len(), 1, "upstream-ы общие, не дублируются");
        // Чужой сервис на порту моста не примешиваем.
        merge_listener(&mut main, &json!({"service": "nginx", "total": 100}));
        assert_eq!(main["total"].as_u64(), Some(3443));
    }
}
