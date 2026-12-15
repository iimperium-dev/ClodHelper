//! Окна программы поднимаются сами после сбоя движка WebView2 (Windows).
//!
//! Все окна (главное, меню значка, уведомление) рисует один процесс браузера
//! WebView2. 15.12.2026 при нехватке памяти он завершился, и главное окно
//! осталось пустым, пока человек не перезапустил программу (мост работал).
//! Теперь каждое окно при создании подписано на ProcessFailed:
//! - упал процесс страницы или она не отвечает - перезагрузить это окно;
//! - упал процесс браузера - мертвы все окна: закрыть их и создать заново.
//!   Новый webview создаёт новое окружение, а с ним новый процесс браузера.
//!   Видимость сохраняется: окно в трее остаётся в трее, открытое появляется
//!   на прежнем месте и не забирает фокус. Страница - стартовая: раздел
//!   интерфейса в адресе не хранится. Главное окно не создалось - запасной
//!   путь: перезапуск программы целиком (не чаще раза в 10 минут);
//! - упали процессы видеокарты, служебные, вложенных страниц - WebView2
//!   поднимает их сам, только запись в журнал.
//!
//! Больше 3 восстановлений за 10 минут - не пытаемся: что-то сломано
//! всерьёз, пишем в журнал. Окна, оставшиеся пустыми, оживит показ главного
//! окна или меню значка (это уже действие человека, мимо предела).
//!
//! Проверка вживую - переменная CLOD_WEBVIEW_CRASH_TEST (см. `spawn_crash_test`).
//! Заставка обновления (update_splash.rs) - отдельный короткоживущий процесс
//! со своим профилем WebView2, её не трогаем.

use std::time::{Duration, Instant};

/// Значения COREWEBVIEW2_PROCESS_FAILED_KIND.
const KIND_BROWSER_EXITED: i32 = 0;
const KIND_RENDER_EXITED: i32 = 1;
const KIND_RENDER_UNRESPONSIVE: i32 = 2;

/// Не больше 3 восстановлений за 10 минут.
const MAX_RECOVERIES: usize = 3;
const LIMIT_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Одно и то же окно перезагружаем не чаще раза в 30 секунд: «не отвечает»
/// приходит каждые несколько секунд, пока страница висит.
const RELOAD_COOLDOWN: Duration = Duration::from_secs(30);

/// Флаг перезапуска после сбоя: `--webview-restart=<unix-секунды>`.
pub const RESTART_FLAG: &str = "--webview-restart";

/// Что делать с просьбой о выходе.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStep {
    /// Окна пересоздаются, и на миг их не осталось ни одного (Tauri просит
    /// выйти с `code: None`) - это не выход.
    Prevent,
    /// Программа выходит: больше ничего не восстанавливать.
    Exiting,
}

pub fn exit_step(code: Option<i32>, recovering: bool) -> ExitStep {
    if code.is_none() && recovering {
        ExitStep::Prevent
    } else {
        ExitStep::Exiting
    }
}

/// Что делать со сбоем.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Мертвы все окна: пересоздать.
    RecoverAll,
    /// Перезагрузить одно окно.
    Reload,
    /// WebView2 справится сам: только журнал.
    LogOnly,
}

pub fn action_for(kind: i32) -> Action {
    match kind {
        KIND_BROWSER_EXITED => Action::RecoverAll,
        KIND_RENDER_EXITED | KIND_RENDER_UNRESPONSIVE => Action::Reload,
        _ => Action::LogOnly,
    }
}

/// Сбой из ProcessFailed: вид, причина и код выхода (если WebView2 их дал).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure {
    pub kind: i32,
    pub reason: Option<i32>,
    pub exit_code: Option<i32>,
}

pub fn kind_text(kind: i32) -> &'static str {
    match kind {
        0 => "процесс браузера завершился",
        1 => "процесс страницы завершился",
        2 => "страница не отвечает",
        3 => "процесс вложенной страницы завершился",
        4 => "служебный процесс завершился",
        5 => "процесс песочницы завершился",
        6 => "процесс видеокарты завершился",
        7 | 8 => "процесс плагина завершился",
        _ => "неизвестный процесс завершился",
    }
}

/// COREWEBVIEW2_PROCESS_FAILED_REASON.
pub fn reason_text(reason: i32) -> &'static str {
    match reason {
        0 => "неожиданно",
        1 => "не отвечал",
        2 => "завершён извне",
        3 => "сбой",
        4 => "не запустился",
        5 => "не хватило памяти",
        6 => "удалён профиль",
        _ => "причина неизвестна",
    }
}

/// Место для отчёта о сбое (sig и loc): по виду.
pub fn kind_place(kind: i32) -> &'static str {
    match kind {
        KIND_BROWSER_EXITED => "webview2:browser_exited",
        KIND_RENDER_EXITED => "webview2:render_exited",
        KIND_RENDER_UNRESPONSIVE => "webview2:unresponsive",
        _ => "webview2:other",
    }
}

/// Для отчёта: вид и причина, без кода выхода.
pub fn summary(f: &Failure) -> String {
    match f.reason {
        Some(r) => format!("WebView2: {} ({})", kind_text(f.kind), reason_text(r)),
        None => format!("WebView2: {}", kind_text(f.kind)),
    }
}

/// Для журнала: ещё и код выхода процесса.
pub fn describe(f: &Failure) -> String {
    let mut s = summary(f);
    if let Some(code) = f.exit_code.filter(|c| *c != 0) {
        s.push_str(&format!(", код {:#X}", code as u32));
    }
    s
}

/// Скользящее окно: не больше `max` разрешений за `window`.
pub struct Limiter {
    max: usize,
    window: Duration,
    hits: Vec<Instant>,
}

impl Limiter {
    pub const fn new(max: usize, window: Duration) -> Self {
        Self { max, window, hits: Vec::new() }
    }

    /// Можно ли восстановить сейчас; да - запоминает попытку.
    pub fn allow(&mut self, now: Instant) -> bool {
        let window = self.window;
        self.hits.retain(|t| now.saturating_duration_since(*t) < window);
        if self.hits.len() >= self.max {
            return false;
        }
        self.hits.push(now);
        true
    }
}

/// Пора ли снова перезагружать окно, которое перезагружали в `last`.
pub fn reload_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= RELOAD_COOLDOWN)
}

/// Каким было главное окно до сбоя.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainShow {
    /// В трее.
    Hidden,
    /// Свёрнуто в панель задач.
    Minimized,
    /// На экране.
    Shown { maximized: bool },
}

pub fn main_show(visible: bool, minimized: bool, maximized: bool) -> MainShow {
    if !visible {
        MainShow::Hidden
    } else if minimized {
        MainShow::Minimized
    } else {
        MainShow::Shown { maximized }
    }
}

/// Каким создать главное окно: как было или (`want_shown`, человек сам
/// открывает окно) - на экране.
pub fn target_show(was: MainShow, want_shown: bool) -> MainShow {
    match was {
        MainShow::Hidden | MainShow::Minimized if want_shown => MainShow::Shown { maximized: false },
        other => other,
    }
}

/// Место и размер окна в логических точках.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geom {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Место окна (physical px) в логических точках; у свёрнутого окна
/// координаты -32000 - такого места нет.
pub fn logical_geom(pos: (i32, i32), size: (u32, u32), scale: f64) -> Option<Geom> {
    if size.0 == 0 || size.1 == 0 || !(scale > 0.0) || pos.0 <= -32000 || pos.1 <= -32000 {
        return None;
    }
    Some(Geom {
        x: pos.0 as f64 / scale,
        y: pos.1 as f64 / scale,
        w: size.0 as f64 / scale,
        h: size.1 as f64 / scale,
    })
}

/// Описание нового главного окна: из tauri.conf.json, с прежними видимостью
/// и местом. Фокус не забираем: человек может печатать в другой программе.
pub fn main_config(
    base: &tauri::utils::config::WindowConfig,
    show: MainShow,
    geom: Option<Geom>,
) -> tauri::utils::config::WindowConfig {
    let mut c = base.clone();
    c.visible = show != MainShow::Hidden;
    c.focus = false;
    c.maximized = show == MainShow::Shown { maximized: true };
    if let Some(g) = geom {
        c.center = false;
        c.x = Some(g.x);
        c.y = Some(g.y);
        c.width = g.w;
        c.height = g.h;
    }
    c
}

/// Аргументы перезапуска: окно было в трее - туда же (`--tray`).
pub fn restart_args(main_visible: bool, now_secs: u64) -> Vec<String> {
    let mut args = vec![format!("{RESTART_FLAG}={now_secs}")];
    if !main_visible {
        args.push("--tray".to_string());
    }
    args
}

/// Перезапуск можно, если эту копию не перезапускали из-за сбоя последние
/// 10 минут: иначе программа перезапускалась бы по кругу.
pub fn restart_allowed(args: &[String], now_secs: u64) -> bool {
    !args
        .iter()
        .filter_map(|a| a.strip_prefix(RESTART_FLAG)?.strip_prefix('=')?.parse::<u64>().ok())
        .any(|at| now_secs.saturating_sub(at) < LIMIT_WINDOW.as_secs())
}

/// Чем ронять движок при проверке вживую.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashTest {
    /// Завершить процесс браузера (как при нехватке памяти).
    Browser,
    /// Уронить процесс страницы (DevTools Protocol, Page.crash).
    Render,
    /// Повесить страницу бесконечным циклом.
    Hang,
}

/// «browser», «render» или «hang», через двоеточие - период в секундах
/// (5-3600, по умолчанию 30).
pub fn parse_crash_test(v: &str) -> Option<(CrashTest, Duration)> {
    let (what, secs) = match v.trim().split_once(':') {
        Some((w, s)) => (w.trim(), s.trim().parse::<u64>().ok()?),
        None => (v.trim(), 30),
    };
    let test = match what {
        "browser" => CrashTest::Browser,
        "render" => CrashTest::Render,
        "hang" => CrashTest::Hang,
        _ => return None,
    };
    (5..=3600).contains(&secs).then(|| (test, Duration::from_secs(secs)))
}

#[cfg(windows)]
pub use imp::{plugin, revive_if_dead};

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
    use std::sync::Mutex;

    use tauri::{AppHandle, Manager, RunEvent, Webview};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Controller, ICoreWebView2ProcessFailedEventArgs, ICoreWebView2ProcessFailedEventArgs2,
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_REASON,
    };
    use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, ProcessFailedEventHandler};
    use windows::core::{w, Interface};

    const MAIN: &str = "main";
    const TRAY: &str = "tray";
    /// Перезагрузка - не сразу: WebView2 сначала сам показывает страницу ошибки.
    const RELOAD_DELAY: Duration = Duration::from_millis(500);
    /// Сколько ждать, пока старые окна закроются.
    const WAIT_GONE: Duration = Duration::from_secs(5);
    /// Паузы перед попытками создать главное окно: первая - чтобы остатки
    /// упавшего браузера отпустили профиль, дальше - на случай, когда памяти
    /// всё ещё мало.
    const RETRY_PAUSES: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(10)];
    const CRASH_TEST_VAR: &str = "CLOD_WEBVIEW_CRASH_TEST";

    /// Поколение окон: растёт с каждым восстановлением. Процесс браузера
    /// умирает для всех окон сразу, событие приходит от каждого - окна
    /// пересоздаёт первое, остальные видят, что поколение уже сменилось.
    static EPOCH: AtomicU32 = AtomicU32::new(0);
    /// Окна пересоздаются: на миг их нет ни одного, и Tauri решил бы, что
    /// пора выходить.
    static RECOVERING: AtomicBool = AtomicBool::new(false);
    /// Программа выходит: ничего не восстанавливать.
    static EXITING: AtomicBool = AtomicBool::new(false);
    /// Окна мертвы, а восстановить их не вышло или не разрешил предел.
    static DEAD: AtomicBool = AtomicBool::new(false);
    /// Одно восстановление за раз.
    static SERIAL: Mutex<()> = Mutex::new(());
    static LIMITER: Mutex<Limiter> = Mutex::new(Limiter::new(MAX_RECOVERIES, LIMIT_WINDOW));
    /// Когда какое окно перезагружали.
    static RELOADED: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
    /// Аргументы перезапуска (запасной путь): новая копия стартует при выходе.
    static RESTART: Mutex<Option<Vec<String>>> = Mutex::new(None);

    /// Плагин: подписка каждого нового окна на сбои, выход и перезапуск.
    /// Регистрируется после single-instance: при выходе тот раньше отпускает
    /// свой мьютекс, и перезапущенная копия не примет себя за вторую.
    pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
        tauri::plugin::Builder::new("webview-guard")
            .setup(|app, _api| {
                spawn_crash_test(app.clone());
                Ok(())
            })
            .on_webview_ready(subscribe)
            .on_event(on_event)
            .build()
    }

    fn on_event(_app: &AppHandle, event: &RunEvent) {
        match event {
            RunEvent::ExitRequested { code, api, .. } => match exit_step(*code, RECOVERING.load(SeqCst)) {
                ExitStep::Prevent => api.prevent_exit(),
                ExitStep::Exiting => EXITING.store(true, SeqCst),
            },
            RunEvent::Exit => {
                EXITING.store(true, SeqCst);
                let args = RESTART.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(args) = args {
                    spawn_restart(&args);
                }
            }
            _ => {}
        }
    }

    /// Новое окно: подписать его webview на ProcessFailed. Зовётся Tauri в
    /// главном потоке для каждого webview (окна из tauri.conf.json, меню
    /// значка, уведомление, пересозданные после сбоя).
    fn subscribe(webview: Webview) {
        let app = webview.app_handle().clone();
        let label = webview.label().to_string();
        let epoch = EPOCH.load(SeqCst);
        let res = webview.with_webview(move |pw| {
            if let Err(e) = attach(&pw.controller(), app, label.clone(), epoch) {
                tracing::warn!("WebView2, окно «{label}»: не удалось подписаться на сбои: {e}");
            }
        });
        if let Err(e) = res {
            tracing::warn!("WebView2: не удалось подписаться на сбои окна: {e}");
        }
    }

    fn attach(
        controller: &ICoreWebView2Controller,
        app: AppHandle,
        label: String,
        epoch: u32,
    ) -> windows::core::Result<()> {
        // SAFETY: with_webview исполняется в главном потоке, где живёт этот
        // WebView2; контроллер принадлежит окну и жив, пока оно открыто.
        let core = unsafe { controller.CoreWebView2()? };
        // Обработчик вызывается в главном потоке: здесь только решение,
        // работа (файлы, отчёт, пересоздание окон) - в отдельном потоке.
        let handler = ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
            if let Some(f) = args.as_ref().and_then(read_failure) {
                on_failed(&app, &label, epoch, f);
            }
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: тот же поток; обработчик живёт, пока его держит WebView2.
        unsafe { core.add_ProcessFailed(&handler, &mut token) }
    }

    fn read_failure(args: &ICoreWebView2ProcessFailedEventArgs) -> Option<Failure> {
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        // SAFETY: аргументы события живы на время обработчика, out-параметры локальные.
        unsafe { args.ProcessFailedKind(&mut kind) }.ok()?;
        let mut f = Failure { kind: kind.0, reason: None, exit_code: None };
        if let Ok(args2) = args.cast::<ICoreWebView2ProcessFailedEventArgs2>() {
            let mut reason = COREWEBVIEW2_PROCESS_FAILED_REASON::default();
            let mut code = 0i32;
            // SAFETY: то же.
            unsafe {
                f.reason = args2.Reason(&mut reason).ok().map(|_| reason.0);
                f.exit_code = args2.ExitCode(&mut code).ok().map(|_| code);
            }
        }
        Some(f)
    }

    fn on_failed(app: &AppHandle, label: &str, epoch: u32, f: Failure) {
        if EXITING.load(SeqCst) {
            return;
        }
        let what = describe(&f);
        match action_for(f.kind) {
            Action::LogOnly => {
                let msg = format!("окно «{label}»: {what} - движок поднимет процесс сам");
                tracing::info!("{msg}");
                spawn("webview-journal", move || journal("info", &msg));
            }
            Action::Reload => {
                tracing::warn!("WebView2, окно «{label}»: {what} - перезагружаю окно");
                let (app, label) = (app.clone(), label.to_string());
                spawn("webview-reload", move || reload_one(&app, &label, &f, &what));
            }
            Action::RecoverAll => {
                if EPOCH.compare_exchange(epoch, epoch.wrapping_add(1), SeqCst, SeqCst).is_err() {
                    return;
                }
                tracing::error!("{what} - окна программы пустые, создаю их заново");
                let app = app.clone();
                spawn("webview-recover", move || {
                    journal("error", &format!("{what} - окна программы пустые, создаю их заново"));
                    crate::telemetry::report_webview(&summary(&f), kind_place(f.kind));
                    recover_all(&app, false, false);
                });
            }
        }
    }

    fn reload_one(app: &AppHandle, label: &str, f: &Failure, what: &str) {
        std::thread::sleep(RELOAD_DELAY);
        if EXITING.load(SeqCst) || RECOVERING.load(SeqCst) {
            return;
        }
        let now = Instant::now();
        {
            let mut reloaded = RELOADED.lock().unwrap_or_else(|e| e.into_inner());
            let last = reloaded.iter().find(|(l, _)| l == label).map(|(_, t)| *t);
            if !reload_due(last, now) {
                tracing::info!("окно «{label}» уже перезагружалось меньше 30 секунд назад - жду");
                return;
            }
            // Отметка и при отказе предела: иначе зависшая страница писала бы
            // «остановлено» в журнал каждые несколько секунд.
            reloaded.retain(|(l, _)| l != label);
            reloaded.push((label.to_string(), now));
        }
        journal("warn", &format!("окно «{label}»: {what}"));
        crate::telemetry::report_webview(&summary(f), kind_place(f.kind));
        if !limiter_allows(now) {
            gave_up(what);
            return;
        }
        match app.get_webview_window(label) {
            Some(w) => match w.reload() {
                Ok(()) => journal("info", &format!("окно «{label}» перезагружено")),
                Err(e) => tracing::warn!("окно «{label}» не перезагрузилось: {e}"),
            },
            None => tracing::info!("окна «{label}» уже нет - перезагружать нечего"),
        }
    }

    fn limiter_allows(now: Instant) -> bool {
        LIMITER.lock().unwrap_or_else(|e| e.into_inner()).allow(now)
    }

    fn gave_up(what: &str) {
        let msg = format!("восстановление окон остановлено: больше {MAX_RECOVERIES} сбоев за 10 минут (последний: {what})");
        tracing::error!("{msg}");
        journal("error", &msg);
        crate::telemetry::report_webview("WebView2: восстановление окон остановлено, слишком много сбоев", "webview2:gave_up");
    }

    /// Пересоздать все окна. `forced` - просьба человека (показ окна), мимо
    /// предела; `show_main` - главное окно показать, даже если было в трее.
    fn recover_all(app: &AppHandle, forced: bool, show_main: bool) {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if EXITING.load(SeqCst) || shutting_down() {
            tracing::info!("программа или система завершает работу - окна не восстанавливаю");
            return;
        }
        if !forced && !limiter_allows(Instant::now()) {
            DEAD.store(true, SeqCst);
            gave_up("процесс браузера завершился");
            return;
        }
        RECOVERING.store(true, SeqCst);
        let (was, geom) = capture_main(app);
        let show = target_show(was, show_main);
        let ok = rebuild(app, show, geom);
        RECOVERING.store(false, SeqCst);
        if ok {
            DEAD.store(false, SeqCst);
            tracing::info!("окна программы восстановлены");
            journal("info", "окна программы восстановлены");
            // Окно открывает сам человек - ему и фокус.
            if show_main {
                crate::show_main_window(app);
            }
        } else if !EXITING.load(SeqCst) {
            restart_or_wait(app, show);
        }
    }

    /// Состояние главного окна до сбоя: окно (рамка) живо, мёртв только webview.
    fn capture_main(app: &AppHandle) -> (MainShow, Option<Geom>) {
        let Some(w) = app.get_webview_window(MAIN) else {
            return (MainShow::Hidden, None);
        };
        let minimized = w.is_minimized().unwrap_or(false);
        let maximized = w.is_maximized().unwrap_or(false);
        let show = main_show(w.is_visible().unwrap_or(false), minimized, maximized);
        // У развёрнутого окна место - весь экран, у свёрнутого его нет.
        let geom = if minimized || maximized {
            None
        } else {
            match (w.outer_position(), w.inner_size(), w.scale_factor()) {
                (Ok(p), Ok(s), Ok(f)) => logical_geom((p.x, p.y), (s.width, s.height), f),
                _ => None,
            }
        };
        (show, geom)
    }

    fn rebuild(app: &AppHandle, show: MainShow, geom: Option<Geom>) -> bool {
        let old = app.webview_windows();
        let labels: Vec<String> = old.keys().cloned().collect();
        for w in old.values() {
            let _ = w.destroy();
        }
        drop(old);
        if !wait_gone(app, &labels) {
            tracing::warn!("старые окна не закрылись за {} с", WAIT_GONE.as_secs());
        }
        for label in &labels {
            crate::webview_vis::forget(label);
        }
        for (i, pause) in RETRY_PAUSES.iter().enumerate() {
            std::thread::sleep(*pause);
            if EXITING.load(SeqCst) {
                return false;
            }
            match create_main(app, show, geom) {
                Ok(()) => {
                    // Меню значка: заранее и спрятанным, как при запуске. Не
                    // вышло - клик по значку создаст его сам (show_tray_popup).
                    if let Err(e) = create_tray(app) {
                        tracing::warn!("меню значка не создалось: {e}");
                    }
                    return true;
                }
                Err(e) => {
                    let msg = format!("главное окно не создалось (попытка {}): {e}", i + 1);
                    tracing::warn!("{msg}");
                    journal("warn", &msg);
                }
            }
        }
        false
    }

    fn wait_gone(app: &AppHandle, labels: &[String]) -> bool {
        let started = Instant::now();
        loop {
            if labels.iter().all(|l| app.get_webview_window(l).is_none()) {
                return true;
            }
            if started.elapsed() > WAIT_GONE {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn window_config(app: &AppHandle, label: &str) -> Result<tauri::utils::config::WindowConfig, String> {
        app.config()
            .app
            .windows
            .iter()
            .find(|w| w.label == label)
            .cloned()
            .ok_or_else(|| format!("нет описания окна «{label}»"))
    }

    fn create_main(app: &AppHandle, show: MainShow, geom: Option<Geom>) -> Result<(), String> {
        if app.get_webview_window(MAIN).is_some() {
            return Err("окно с той же меткой ещё не закрылось".into());
        }
        let cfg = main_config(&window_config(app, MAIN)?, show, geom);
        let w = tauri::WebviewWindowBuilder::from_config(app, &cfg)
            .and_then(|b| b.build())
            .map_err(|e| e.to_string())?;
        match show {
            // Как при запуске с --tray: окно скрыто, страница тоже.
            MainShow::Hidden => crate::webview_vis::hide(&w),
            // Свёрнутое: страницу спрячет обработчик Resized.
            MainShow::Minimized => {
                let _ = w.minimize();
            }
            MainShow::Shown { .. } => {}
        }
        Ok(())
    }

    fn create_tray(app: &AppHandle) -> Result<(), String> {
        if app.get_webview_window(TRAY).is_some() {
            return Ok(());
        }
        let cfg = window_config(app, TRAY)?;
        let w = tauri::WebviewWindowBuilder::from_config(app, &cfg)
            .and_then(|b| b.build())
            .map_err(|e| e.to_string())?;
        crate::webview_vis::park(&w);
        Ok(())
    }

    /// Окна не создаются: перезапустить программу целиком. Новая копия - с
    /// той же видимостью окна; запускается при выходе (`on_event`), когда
    /// single-instance уже отпустил свой мьютекс.
    fn restart_or_wait(app: &AppHandle, show: MainShow) {
        let args: Vec<String> = std::env::args().collect();
        let now = crate::auto_update::now_secs();
        if restart_allowed(&args, now) {
            let msg = "окна не создаются - перезапускаю программу";
            tracing::error!("{msg}");
            journal("error", msg);
            crate::telemetry::report_webview("WebView2: окна не создаются, перезапуск программы", "webview2:restart");
            *RESTART.lock().unwrap_or_else(|e| e.into_inner()) = Some(restart_args(show != MainShow::Hidden, now));
            app.exit(0);
        } else {
            DEAD.store(true, SeqCst);
            let msg = "окна не создаются, а перезапуск из-за сбоя уже был меньше 10 минут назад - жду, пока окно откроют";
            tracing::error!("{msg}");
            journal("error", msg);
        }
    }

    fn spawn_restart(args: &[String]) {
        let res = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(args).spawn());
        if let Err(e) = res {
            tracing::error!("не удалось перезапустить программу: {e}");
        }
    }

    /// Окна мертвы и сами не поднялись (предел, ошибка): показ главного окна
    /// (`show_main`) или меню значка поднимает их заново. true - окна
    /// пересоздаются, показывать пока нечего.
    pub fn revive_if_dead(app: &AppHandle, show_main: bool) -> bool {
        if !DEAD.swap(false, SeqCst) {
            return false;
        }
        EPOCH.fetch_add(1, SeqCst);
        tracing::info!("окна программы были пустыми - создаю их заново по просьбе");
        let app = app.clone();
        spawn("webview-revive", move || recover_all(&app, true, show_main));
        true
    }

    /// Выход из Windows: браузер WebView2 закрывается вместе с системой, это не сбой.
    fn shutting_down() -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};
        // SAFETY: простой вызов без указателей.
        unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
    }

    fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
        if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
            tracing::error!("поток {name}: {e}");
        }
    }

    /// Журнал интерфейса (ui.log): разбирать редкие сбои потом. Только из
    /// фоновых потоков - это запись в файл.
    fn journal(level: &str, msg: &str) {
        crate::commands::ui_log(level.into(), format!("webview: {msg}"));
    }

    /// Проверка восстановления вживую, только для разработчика: без
    /// переменной окружения ничего не делает ни в какой сборке.
    ///
    /// Установленную программу закрыть (меню значка - «Выход»; мост
    /// работает дальше): у сборки та же метка, single-instance иначе
    /// просто покажет её окно. Потом в папке проекта:
    ///   $env:CLOD_WEBVIEW_CRASH_TEST = "browser:40"; npm run tauri dev
    /// Каждые 40 секунд (по умолчанию 30, от 5 до 3600) главное окно падает:
    /// - browser - завершается процесс браузера WebView2 (как 15.12.2026):
    ///   все окна пересоздаются, видимость прежняя;
    /// - render - падает процесс страницы (Page.crash): окно перезагружается;
    /// - hang - страница виснет; WebView2 замечает это, когда по окну
    ///   щёлкнуть, и через несколько секунд окно перезагружается.
    ///
    /// Четвёртый сбой за 10 минут уже не восстанавливается (предел); окно
    /// поднимет двойной щелчок по значку. Журнал - в консоли и в
    /// %LOCALAPPDATA%\ClodHelper\ui.log (строки «webview:»).
    fn spawn_crash_test(app: AppHandle) {
        let Ok(v) = std::env::var(CRASH_TEST_VAR) else { return };
        let Some((test, every)) = parse_crash_test(&v) else {
            tracing::warn!("{CRASH_TEST_VAR}={v}: ожидалось browser, render или hang и период через двоеточие");
            return;
        };
        tracing::warn!("проверка восстановления окон: {test:?} каждые {} с", every.as_secs());
        spawn("webview-crash-test", move || loop {
            std::thread::sleep(every);
            if EXITING.load(SeqCst) {
                return;
            }
            if RECOVERING.load(SeqCst) {
                continue;
            }
            let Some(w) = app.get_webview_window(MAIN) else { continue };
            tracing::warn!("проверка восстановления окон: роняю ({test:?})");
            let _ = match test {
                CrashTest::Hang => w.eval("setTimeout(() => { for (;;) {} }, 0)"),
                _ => w.with_webview(move |pw| crash(&pw.controller(), test)),
            };
        });
    }

    fn crash(controller: &ICoreWebView2Controller, test: CrashTest) {
        // SAFETY: главный поток (with_webview), контроллер живого окна.
        let Ok(core) = (unsafe { controller.CoreWebView2() }) else { return };
        match test {
            CrashTest::Browser => {
                let mut pid = 0u32;
                // SAFETY: out-параметр локальный.
                if unsafe { core.BrowserProcessId(&mut pid) }.is_ok() && pid != 0 {
                    terminate(pid);
                }
            }
            CrashTest::Render => {
                let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
                // SAFETY: строки - статические, обработчик держит WebView2.
                if let Err(e) = unsafe { core.CallDevToolsProtocolMethod(w!("Page.crash"), w!("{}"), &done) } {
                    tracing::warn!("Page.crash: {e}");
                }
            }
            CrashTest::Hang => {}
        }
    }

    fn terminate(pid: u32) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        // SAFETY: обычные вызовы Win32 с проверкой описателя; описатель закрываем.
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_BROKER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_PLUGIN_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
            COREWEBVIEW2_PROCESS_FAILED_KIND_SANDBOX_HELPER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY,
            COREWEBVIEW2_PROCESS_FAILED_REASON_PROFILE_DELETED, COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED,
        };

        #[test]
        fn kinds_match_webview2() {
            assert_eq!(COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED.0, KIND_BROWSER_EXITED);
            assert_eq!(COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED.0, KIND_RENDER_EXITED);
            assert_eq!(COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE.0, KIND_RENDER_UNRESPONSIVE);
            for k in [
                COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_SANDBOX_HELPER_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_PLUGIN_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_BROKER_PROCESS_EXITED,
                COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED,
            ] {
                assert_eq!(action_for(k.0), Action::LogOnly, "{}", k.0);
            }
            assert_eq!(reason_text(COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY.0), "не хватило памяти");
            assert_eq!(reason_text(COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED.0), "завершён извне");
            assert_eq!(reason_text(COREWEBVIEW2_PROCESS_FAILED_REASON_PROFILE_DELETED.0), "удалён профиль");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_map_to_actions() {
        assert_eq!(action_for(0), Action::RecoverAll);
        assert_eq!(action_for(1), Action::Reload);
        assert_eq!(action_for(2), Action::Reload);
        for k in 3..=9 {
            assert_eq!(action_for(k), Action::LogOnly, "{k}");
        }
        assert_eq!(action_for(42), Action::LogOnly);
        assert_eq!(action_for(-1), Action::LogOnly);
    }

    #[test]
    fn exit_prevented_only_while_windows_are_rebuilt() {
        assert_eq!(exit_step(None, true), ExitStep::Prevent);
        assert_eq!(exit_step(None, false), ExitStep::Exiting, "закрыли последнее окно - обычный выход");
        assert_eq!(exit_step(Some(0), true), ExitStep::Exiting, "«Выход» в меню значка - выходим и посреди восстановления");
        assert_eq!(exit_step(Some(0), false), ExitStep::Exiting);
    }

    #[test]
    fn limiter_allows_three_per_ten_minutes() {
        let t0 = Instant::now();
        let mut l = Limiter::new(MAX_RECOVERIES, LIMIT_WINDOW);
        assert!(l.allow(t0));
        assert!(l.allow(t0 + Duration::from_secs(60)));
        assert!(l.allow(t0 + Duration::from_secs(120)));
        assert!(!l.allow(t0 + Duration::from_secs(180)), "четвёртый за 10 минут");
        assert!(!l.allow(t0 + Duration::from_secs(599)), "первый ещё в окне");
        // Первый вышел из окна - место освободилось ровно на одну попытку.
        assert!(l.allow(t0 + Duration::from_secs(600)));
        assert!(!l.allow(t0 + Duration::from_secs(601)));
        // Через 10 минут после последних - снова три.
        let later = t0 + Duration::from_secs(1300);
        assert!(l.allow(later));
        assert!(l.allow(later));
        assert!(l.allow(later));
        assert!(!l.allow(later));
    }

    #[test]
    fn refused_attempts_do_not_extend_the_block() {
        let t0 = Instant::now();
        let mut l = Limiter::new(3, Duration::from_secs(600));
        for _ in 0..3 {
            assert!(l.allow(t0));
        }
        for s in [10, 200, 500] {
            assert!(!l.allow(t0 + Duration::from_secs(s)));
        }
        assert!(l.allow(t0 + Duration::from_secs(600)), "отказы не считаются попытками");
    }

    #[test]
    fn reload_cooldown() {
        let t0 = Instant::now();
        assert!(reload_due(None, t0));
        assert!(!reload_due(Some(t0), t0 + Duration::from_secs(5)));
        assert!(!reload_due(Some(t0), t0 + Duration::from_secs(29)));
        assert!(reload_due(Some(t0), t0 + Duration::from_secs(30)));
    }

    #[test]
    fn main_window_state() {
        assert_eq!(main_show(false, false, false), MainShow::Hidden);
        assert_eq!(main_show(false, true, true), MainShow::Hidden, "скрытое в трей - скрыто, что бы ни говорили флаги");
        assert_eq!(main_show(true, true, false), MainShow::Minimized);
        assert_eq!(main_show(true, false, false), MainShow::Shown { maximized: false });
        assert_eq!(main_show(true, false, true), MainShow::Shown { maximized: true });

        assert_eq!(target_show(MainShow::Hidden, false), MainShow::Hidden);
        assert_eq!(target_show(MainShow::Minimized, false), MainShow::Minimized);
        assert_eq!(target_show(MainShow::Hidden, true), MainShow::Shown { maximized: false });
        assert_eq!(target_show(MainShow::Minimized, true), MainShow::Shown { maximized: false });
        assert_eq!(target_show(MainShow::Shown { maximized: true }, true), MainShow::Shown { maximized: true });
    }

    #[test]
    fn geometry_in_logical_points() {
        assert_eq!(
            logical_geom((150, 300), (1050, 870), 1.5),
            Some(Geom { x: 100.0, y: 200.0, w: 700.0, h: 580.0 })
        );
        assert_eq!(logical_geom((-200, 10), (700, 580), 1.0).map(|g| g.x), Some(-200.0), "окно на левом мониторе");
        assert_eq!(logical_geom((-32000, -32000), (160, 28), 1.0), None, "свёрнутое");
        assert_eq!(logical_geom((10, 10), (0, 580), 1.0), None);
        assert_eq!(logical_geom((10, 10), (700, 580), 0.0), None);
        assert_eq!(logical_geom((10, 10), (700, 580), f64::NAN), None);
    }

    #[test]
    fn main_config_keeps_visibility_and_place() {
        let base = tauri::utils::config::WindowConfig {
            label: "main".into(),
            width: 700.0,
            height: 580.0,
            center: true,
            focus: true,
            ..Default::default()
        };
        let hidden = main_config(&base, MainShow::Hidden, None);
        assert!(!hidden.visible && !hidden.focus && !hidden.maximized);
        assert!(hidden.center, "места нет - по центру, как при запуске");
        assert_eq!((hidden.width, hidden.height), (700.0, 580.0));

        let g = Geom { x: 40.0, y: 50.0, w: 800.0, h: 600.0 };
        let shown = main_config(&base, MainShow::Shown { maximized: false }, Some(g));
        assert!(shown.visible && !shown.focus && !shown.maximized && !shown.center);
        assert_eq!((shown.x, shown.y, shown.width, shown.height), (Some(40.0), Some(50.0), 800.0, 600.0));

        assert!(main_config(&base, MainShow::Shown { maximized: true }, None).maximized);
        let min = main_config(&base, MainShow::Minimized, None);
        assert!(min.visible && !min.maximized && !min.focus);
        assert_eq!(min.label, "main");
    }

    #[test]
    fn restart_keeps_tray_state_and_does_not_loop() {
        assert_eq!(restart_args(true, 1000), vec!["--webview-restart=1000".to_string()]);
        assert_eq!(restart_args(false, 1000), vec!["--webview-restart=1000".to_string(), "--tray".to_string()]);

        let plain: Vec<String> = vec!["clod-helper.exe".into(), "--tray".into()];
        assert!(restart_allowed(&plain, 5000));
        let restarted: Vec<String> = vec!["clod-helper.exe".into(), "--webview-restart=5000".into()];
        assert!(!restart_allowed(&restarted, 5000));
        assert!(!restart_allowed(&restarted, 5000 + 599));
        assert!(restart_allowed(&restarted, 5000 + 600));
        // Чужое и битое не мешает.
        let junk: Vec<String> = vec!["--webview-restart".into(), "--webview-restart=x".into(), "--webview-restarted=1".into()];
        assert!(restart_allowed(&junk, 5000));
    }

    #[test]
    fn crash_test_variable() {
        assert_eq!(parse_crash_test("browser"), Some((CrashTest::Browser, Duration::from_secs(30))));
        assert_eq!(parse_crash_test(" render:45 "), Some((CrashTest::Render, Duration::from_secs(45))));
        assert_eq!(parse_crash_test("hang:5"), Some((CrashTest::Hang, Duration::from_secs(5))));
        assert_eq!(parse_crash_test("hang:4"), None);
        assert_eq!(parse_crash_test("browser:3601"), None);
        assert_eq!(parse_crash_test("browser:x"), None);
        assert_eq!(parse_crash_test("gpu"), None);
        assert_eq!(parse_crash_test(""), None);
        assert_eq!(parse_crash_test("1"), None);
    }

    #[test]
    fn texts_for_journal_and_report() {
        let oom = Failure { kind: 0, reason: Some(5), exit_code: Some(-536_870_904) };
        assert_eq!(summary(&oom), "WebView2: процесс браузера завершился (не хватило памяти)");
        assert_eq!(describe(&oom), "WebView2: процесс браузера завершился (не хватило памяти), код 0xE0000008");
        let plain = Failure { kind: 2, reason: None, exit_code: Some(0) };
        assert_eq!(describe(&plain), "WebView2: страница не отвечает");
        assert_eq!(kind_place(0), "webview2:browser_exited");
        assert_eq!(kind_place(1), "webview2:render_exited");
        assert_eq!(kind_place(2), "webview2:unresponsive");
        assert_eq!(kind_place(6), "webview2:other");
        // Тексты - для людей: без длинных тире.
        for k in 0..=10 {
            assert!(!kind_text(k).contains('\u{2014}') && !kind_text(k).contains('\u{2013}'));
        }
        for r in 0..=7 {
            assert!(!reason_text(r).contains('\u{2014}') && !reason_text(r).contains('\u{2013}'));
        }
    }
}
