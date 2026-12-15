//! Окна программы поднимаются сами после сбоя движка WebView2 (Windows).
//!
//! Все окна (главное, меню значка, уведомление) рисует один процесс браузера
//! WebView2. 15.12.2026 при нехватке памяти он завершился, и главное окно
//! осталось пустым, пока человек не перезапустил программу (мост работал).
//! Теперь каждое окно при создании подписано на ProcessFailed:
//! - упал процесс страницы - перезагрузить это окно (повторный сбой в первые
//!   30 секунд - перезагрузить, когда пауза пройдёт, а не забыть);
//! - страница не отвечает дольше 15 секунд - перезагрузить; не помогло -
//!   закрыть это окно и создать заново (процесс страницы уходит вместе с ним);
//! - упал процесс браузера - мертвы все окна: закрыть их и создать заново.
//!   Новый webview создаёт новое окружение, а с ним новый процесс браузера.
//!   Видимость сохраняется: окно в трее остаётся в трее, открытое появляется
//!   на прежнем месте и не забирает фокус, если человек работал в другой
//!   программе. Страница - стартовая: раздел интерфейса в адресе не хранится;
//! - упали процессы видеокарты, служебные, вложенных страниц - WebView2
//!   поднимает их сам, только запись в журнал.
//!
//! Перезапуска программы нет: новая копия создаёт окна в setup и при той же
//! нехватке памяти упала бы целиком, вместе со значком в трее. Окна не
//! создались - программа ждёт (значок и мост работают) и пробует снова через
//! 1, 5 и 15 минут; раньше их поднимет двойной щелчок по значку.
//!
//! Больше 3 восстановлений за 10 минут - не пытаемся: что-то сломано
//! всерьёз, пишем в журнал. Предел свой у пересоздания всех окон и у каждого
//! окна (перезагрузки страницы не съедают места для сбоя браузера). Окна,
//! оставшиеся пустыми, оживит показ главного окна или меню значка (это уже
//! действие человека, мимо предела).
//!
//! Проверка вживую - переменная CLOD_WEBVIEW_CRASH_TEST в отладочной сборке
//! (см. `spawn_crash_test`). Заставка обновления (update_splash.rs) -
//! отдельный короткоживущий процесс со своим профилем WebView2, её не трогаем.

// Логика - для всех ОС (тесты), работа с WebView2 - только на Windows.
#![cfg_attr(not(windows), allow(dead_code))]

use std::time::{Duration, Instant};

/// Значения COREWEBVIEW2_PROCESS_FAILED_KIND.
const KIND_BROWSER_EXITED: i32 = 0;
const KIND_RENDER_EXITED: i32 = 1;
const KIND_RENDER_UNRESPONSIVE: i32 = 2;

/// Не больше 3 восстановлений за 10 минут: отдельно у пересоздания всех окон
/// и у каждого окна.
const MAX_RECOVERIES: usize = 3;
const LIMIT_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Перезагрузка - не сразу: WebView2 сначала сам показывает страницу ошибки.
const RELOAD_DELAY: Duration = Duration::from_millis(500);
/// Одно и то же окно перезагружаем не чаще раза в 30 секунд. Сбой в паузе
/// не теряется: перезагрузка просто ждёт её конца.
const RELOAD_COOLDOWN: Duration = Duration::from_secs(30);
/// «Не отвечает» приходит каждые несколько секунд, пока страница висит.
/// Короткая заминка (система занята, подкачка) - не повод стирать то, что
/// человек ввёл: действуем, только если страница висит дольше 15 секунд.
const HANG_CONFIRM: Duration = Duration::from_secs(15);
/// Между событиями дольше 30 секунд - это уже новое зависание.
const HANG_GAP: Duration = Duration::from_secs(30);
/// Страница снова висит в первые 2 минуты после перезагрузки - перезагрузка
/// не помогла, окно создаём заново.
const HANG_RETRY: Duration = Duration::from_secs(2 * 60);
/// Окна не создались: следующие попытки через 1, 5 и 15 минут.
const SLOW_RETRIES: [Duration; 3] =
    [Duration::from_secs(60), Duration::from_secs(5 * 60), Duration::from_secs(15 * 60)];

/// Что делать с просьбой о выходе.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStep {
    /// Не выходить.
    Prevent,
    /// Программа выходит: больше ничего не восстанавливать.
    Exiting,
}

/// Tauri просит выйти с `code: None`, когда закрылось последнее окно. Здесь
/// окна штатно не закрываются (крестик прячет в трей), а выход - только
/// `app.exit` с кодом. Значит, окон нет из-за сбоя движка: пока их
/// пересоздаём или ждём следующей попытки, значок в трее и мост должны жить.
pub fn exit_step(code: Option<i32>) -> ExitStep {
    match code {
        None => ExitStep::Prevent,
        Some(_) => ExitStep::Exiting,
    }
}

/// Что делать со сбоем.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Мертвы все окна: пересоздать.
    RecoverAll,
    /// Сбой страницы одного окна.
    Page,
    /// WebView2 справится сам: только журнал.
    LogOnly,
}

pub fn action_for(kind: i32) -> Action {
    match kind {
        KIND_BROWSER_EXITED => Action::RecoverAll,
        KIND_RENDER_EXITED | KIND_RENDER_UNRESPONSIVE => Action::Page,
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

/// Сколько ещё ждать до перезагрузки окна, которое перезагружали в `last`.
pub fn cooldown_left(last: Option<Instant>, now: Instant) -> Duration {
    last.map_or(Duration::ZERO, |t| RELOAD_COOLDOWN.saturating_sub(now.saturating_duration_since(t)))
}

/// Чем чинить окно со сбоем страницы.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    Reload,
    /// Закрыть окно и создать заново.
    Recreate,
}

/// Решение по событию страницы.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Пока ничего (почему - для журнала).
    Wait(&'static str),
    /// Починить через `after`.
    Fix { fix: Fix, after: Duration },
}

/// Можно ли чинить сейчас, когда пауза прошла.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admit {
    Go,
    /// Окно уже другое, или его пересоздают вместе со всеми.
    Gone,
    /// Предел: окно сломано, чинить по действию человека.
    Refused,
    /// Система завершает работу: починить, когда окно откроют.
    Postponed,
}

/// Окно (по метке): сбои его страницы и что с ними делали.
pub struct WinState {
    pub label: String,
    /// Экземпляр окна: растёт с каждым новым webview этой метки.
    inst: u64,
    last_reload: Option<Instant>,
    /// Серия «не отвечает»: первое и последнее событие.
    hang_first: Option<Instant>,
    hang_last: Option<Instant>,
    /// Когда перезагружали из-за зависания.
    hang_reload: Option<Instant>,
    /// Починка назначена и ждёт паузу: новые события её не дублируют.
    scheduled: bool,
    /// Починить не дал предел или выход из Windows.
    stale: Option<Fix>,
    budget: Limiter,
}

impl WinState {
    pub fn new(label: &str) -> Self {
        Self {
            label: label.to_string(),
            inst: 0,
            last_reload: None,
            hang_first: None,
            hang_last: None,
            hang_reload: None,
            scheduled: false,
            stale: None,
            budget: Limiter::new(MAX_RECOVERIES, LIMIT_WINDOW),
        }
    }

    /// Окно создано заново: прежние события к нему не относятся. Предел и
    /// пауза перезагрузки остаются - они от круга сбоев.
    pub fn reset(&mut self) {
        self.hang_first = None;
        self.hang_last = None;
        self.hang_reload = None;
        self.scheduled = false;
        self.stale = None;
    }

    fn sync(&mut self, inst: u64) -> bool {
        if inst < self.inst {
            return false;
        }
        if inst > self.inst {
            self.inst = inst;
            self.reset();
        }
        true
    }

    /// Событие страницы экземпляра `inst`: что делать.
    pub fn plan(&mut self, inst: u64, kind: i32, now: Instant) -> Step {
        if !self.sync(inst) {
            return Step::Wait("событие от прежнего окна");
        }
        if self.scheduled {
            return Step::Wait("починка уже назначена");
        }
        let fix = match kind {
            KIND_RENDER_EXITED => {
                self.hang_first = None;
                self.hang_last = None;
                Fix::Reload
            }
            KIND_RENDER_UNRESPONSIVE => {
                if self.hang_last.is_none_or(|t| now.saturating_duration_since(t) > HANG_GAP) {
                    self.hang_first = Some(now);
                }
                self.hang_last = Some(now);
                let hanging = self.hang_first.map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
                if hanging < HANG_CONFIRM {
                    return Step::Wait("жду: может, страница отвиснет сама");
                }
                self.hang_first = None;
                self.hang_last = None;
                if self.hang_reload.is_some_and(|t| now.saturating_duration_since(t) < HANG_RETRY) {
                    self.hang_reload = None;
                    Fix::Recreate
                } else {
                    self.hang_reload = Some(now);
                    Fix::Reload
                }
            }
            _ => return Step::Wait("движок поднимет процесс сам"),
        };
        self.scheduled = true;
        let after = match fix {
            Fix::Reload => cooldown_left(self.last_reload, now).max(RELOAD_DELAY),
            Fix::Recreate => Duration::ZERO,
        };
        Step::Fix { fix, after }
    }

    /// Пауза прошла: чинить ли. `busy` - окна пересоздаются вместе со всеми.
    pub fn admit(&mut self, inst: u64, fix: Fix, now: Instant, busy: bool, shutdown: bool) -> Admit {
        if inst != self.inst || !self.scheduled {
            return Admit::Gone;
        }
        self.scheduled = false;
        if busy {
            return Admit::Gone;
        }
        if shutdown {
            self.stale = Some(fix);
            return Admit::Postponed;
        }
        if !self.budget.allow(now) {
            self.stale = Some(fix);
            return Admit::Refused;
        }
        if fix == Fix::Reload {
            self.last_reload = Some(now);
        }
        Admit::Go
    }

    /// Починить потом, по действию человека.
    pub fn mark_stale(&mut self, inst: u64, fix: Fix) {
        if self.sync(inst) {
            self.stale = Some(fix);
        }
    }

    /// Сломанные окна: что с ними сделать (и забыть отметку).
    pub fn take_stale(&mut self) -> Option<Fix> {
        self.stale.take()
    }
}

/// Процесс браузера один на все окна, и событие о его смерти приходит от
/// каждого. Восстановление - одно на один умерший процесс (`pid`, запомнен
/// при подписке). Номер процесса не узнали - по экземплярам: окна, созданные
/// до начала прошлого восстановления (`mark`), уже пересоздаются.
pub fn duplicate_browser_exit(pid: u32, inst: u64, last_pid: u32, mark: u64) -> bool {
    if pid != 0 {
        pid == last_pid
    } else {
        inst <= mark
    }
}

/// Пауза перед `n`-й медленной попыткой создать окна; `None` - попыток больше
/// нет, ждём человека.
pub fn slow_retry_pause(n: usize) -> Option<Duration> {
    SLOW_RETRIES.get(n).copied()
}

/// Человек открывает окно (`show_main`) или меню значка.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revive {
    /// Окна пересоздаются: показывать пока нечего, открыть - когда будут.
    Wait,
    /// Окна мертвы: создать заново сейчас.
    Rebuild,
    /// Окна живы: показывать (сломанные - починить).
    Proceed,
}

pub fn revive_step(recovering: bool, main_busy: bool, dead: bool, show_main: bool) -> Revive {
    if recovering || (show_main && main_busy) {
        Revive::Wait
    } else if dead {
        Revive::Rebuild
    } else {
        Revive::Proceed
    }
}

/// Каким было главное окно до сбоя.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainShow {
    /// В трее (`maximized` - откроется развёрнутым).
    Hidden { maximized: bool },
    /// Свёрнуто в панель задач (`maximized` - развернётся при открытии).
    Minimized { maximized: bool },
    /// На экране.
    Shown { maximized: bool },
}

/// По состоянию окна: видимо, свёрнуто, развёрнуто (IsZoomed) и «свёрнуто
/// из развёрнутого» (WPF_RESTORETOMAXIMIZED).
pub fn main_show(visible: bool, minimized: bool, zoomed: bool, restore_max: bool) -> MainShow {
    let maximized = if minimized { restore_max } else { zoomed };
    if !visible {
        MainShow::Hidden { maximized }
    } else if minimized {
        MainShow::Minimized { maximized }
    } else {
        MainShow::Shown { maximized }
    }
}

/// Каким создать главное окно: как было или (`want_shown`, человек сам
/// открывает окно) - на экране.
pub fn target_show(was: MainShow, want_shown: bool) -> MainShow {
    match was {
        MainShow::Hidden { maximized } | MainShow::Minimized { maximized } if want_shown => {
            MainShow::Shown { maximized }
        }
        other => other,
    }
}

/// Что сделать с только что созданным главным окном. Создаётся оно всегда
/// «обычным»: место обычного окна - то, куда оно вернётся из развёрнутого.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AfterCreate {
    /// Поставить точное место обычного окна (оно было свёрнуто или развёрнуто,
    /// и при создании место известно лишь примерно).
    pub place: bool,
    pub maximize: bool,
    pub minimize: bool,
    /// Свёрнутое развернётся при открытии.
    pub restore_max: bool,
    /// Скрытое откроется развёрнутым (развернуть при показе).
    pub maximize_on_show: bool,
}

pub fn after_create(show: MainShow, exact: bool) -> AfterCreate {
    let base = AfterCreate { place: !exact, ..Default::default() };
    match show {
        MainShow::Hidden { maximized } => AfterCreate { maximize_on_show: maximized, ..base },
        MainShow::Minimized { maximized } => AfterCreate { minimize: true, restore_max: maximized, ..base },
        MainShow::Shown { maximized } => AfterCreate { maximize: maximized, ..base },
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

/// GetWindowPlacement отдаёт место обычного окна в координатах рабочей
/// области: они сдвинуты на панель задач слева или сверху. `offset` - сдвиг
/// рабочей области от края монитора (rcWork - rcMonitor). Так же считает
/// Chromium.
pub fn workspace_to_screen(r: [i32; 4], offset: (i32, i32)) -> [i32; 4] {
    [r[0] + offset.0, r[1] + offset.1, r[2] + offset.0, r[3] + offset.1]
}

/// Главное окно до сбоя.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MainState {
    pub show: MainShow,
    /// Место для создания окна (логические точки).
    pub geom: Option<Geom>,
    /// `geom` точное: окно было обычным. Иначе точное место обычного окна -
    /// `normal` (координаты рабочей области, для SetWindowPlacement).
    pub exact: bool,
    pub normal: Option<[i32; 4]>,
    /// Окно было активным: человек работал в нём, фокус можно вернуть.
    pub had_focus: bool,
}

impl MainState {
    /// Окна нет и прежнее состояние неизвестно: в трей, как при запуске.
    pub const UNKNOWN: Self =
        Self { show: MainShow::Hidden { maximized: false }, geom: None, exact: true, normal: None, had_focus: false };
}

/// Описание нового главного окна: из tauri.conf.json, с прежними видимостью
/// и местом. Фокус - только если человек работал в этом окне (`focus`):
/// иначе он печатает в другой программе. Развёрнутым окно делается после
/// создания (`AfterCreate`), чтобы осталось место обычного окна.
pub fn main_config(
    base: &tauri::utils::config::WindowConfig,
    show: MainShow,
    geom: Option<Geom>,
    focus: bool,
) -> tauri::utils::config::WindowConfig {
    let mut c = base.clone();
    c.visible = !matches!(show, MainShow::Hidden { .. });
    c.focus = focus;
    c.maximized = false;
    if let Some(g) = geom {
        c.center = false;
        c.x = Some(g.x);
        c.y = Some(g.y);
        c.width = g.w;
        c.height = g.h;
    }
    c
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
pub use imp::{plugin, revive, take_maximize_on_show};

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
    use std::sync::Mutex;

    use tauri::{AppHandle, Manager, RunEvent, Webview, WebviewWindow};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Controller, ICoreWebView2ProcessFailedEventArgs, ICoreWebView2ProcessFailedEventArgs2,
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_REASON,
    };
    use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, ProcessFailedEventHandler};
    use windows::core::{w, Interface};

    const MAIN: &str = "main";
    const TRAY: &str = "tray";
    /// Сколько ждать, пока старые окна закроются.
    const WAIT_GONE: Duration = Duration::from_secs(5);
    /// Паузы перед попытками создать главное окно: первая - чтобы остатки
    /// упавшего браузера отпустили профиль, дальше - на случай, когда памяти
    /// всё ещё мало.
    const RETRY_PAUSES: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(10)];
    const CRASH_TEST_VAR: &str = "CLOD_WEBVIEW_CRASH_TEST";

    /// Номер экземпляра для каждого нового webview.
    static INSTANCE: AtomicU64 = AtomicU64::new(0);
    /// Процесс браузера, после смерти которого окна уже пересоздаются.
    static LAST_DEAD_PID: AtomicU32 = AtomicU32::new(0);
    /// Окна с номером до этого - старые, их пересоздаёт прошлое восстановление.
    static REBUILD_MARK: AtomicU64 = AtomicU64::new(0);
    /// Все окна пересоздаются: на миг их нет ни одного.
    static RECOVERING: AtomicBool = AtomicBool::new(false);
    /// Пересоздаётся одно главное окно (его страница зависла).
    static MAIN_BUSY: AtomicBool = AtomicBool::new(false);
    /// Программа выходит: ничего не восстанавливать.
    static EXITING: AtomicBool = AtomicBool::new(false);
    /// Окна мертвы, а восстановить их не вышло или не разрешил предел.
    static DEAD: AtomicBool = AtomicBool::new(false);
    /// Человек открыл окно, пока окна пересоздавались: показать, когда будут.
    static SHOW_REQUESTED: AtomicBool = AtomicBool::new(false);
    /// Главное окно в трее было развёрнутым: развернуть при показе.
    static MAXIMIZE_ON_SHOW: AtomicBool = AtomicBool::new(false);
    /// Цепочка медленных попыток: новая отменяет прежнюю.
    static RETRY_CHAIN: AtomicU32 = AtomicU32::new(0);
    /// Одно пересоздание окон за раз.
    static SERIAL: Mutex<()> = Mutex::new(());
    /// Предел пересоздания всех окон.
    static LIMITER: Mutex<Limiter> = Mutex::new(Limiter::new(MAX_RECOVERIES, LIMIT_WINDOW));
    /// Окна по меткам: сбои страниц, паузы, свои пределы.
    static WINS: Mutex<Vec<WinState>> = Mutex::new(Vec::new());
    /// Последнее снятое состояние главного окна: если окно не создалось,
    /// следующая попытка вернёт его таким же, а не спрятанным.
    static LAST_MAIN: Mutex<Option<MainState>> = Mutex::new(None);

    /// Плагин: подписка каждого нового окна на сбои и выход.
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
            RunEvent::ExitRequested { code, api, .. } => match exit_step(*code) {
                ExitStep::Prevent => api.prevent_exit(),
                ExitStep::Exiting => EXITING.store(true, SeqCst),
            },
            RunEvent::Exit => EXITING.store(true, SeqCst),
            _ => {}
        }
    }

    /// Окно со своей меткой: изменить его состояние (коротко, без ожиданий).
    fn with_win<R>(label: &str, f: impl FnOnce(&mut WinState) -> R) -> R {
        let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
        let i = match wins.iter().position(|w| w.label == label) {
            Some(i) => i,
            None => {
                wins.push(WinState::new(label));
                wins.len() - 1
            }
        };
        f(&mut wins[i])
    }

    /// Окна созданы заново: отметки старых окон больше ни к чему.
    fn reset_wins(only: Option<&str>) {
        let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
        for w in wins.iter_mut().filter(|w| only.is_none_or(|l| w.label == l)) {
            w.reset();
        }
    }

    /// Новое окно: подписать его webview на ProcessFailed. Зовётся Tauri в
    /// главном потоке для каждого webview (окна из tauri.conf.json, меню
    /// значка, уведомление, пересозданные после сбоя).
    fn subscribe(webview: Webview) {
        let app = webview.app_handle().clone();
        let label = webview.label().to_string();
        let inst = INSTANCE.fetch_add(1, SeqCst) + 1;
        let res = webview.with_webview(move |pw| {
            if let Err(e) = attach(&pw.controller(), app, label.clone(), inst) {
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
        inst: u64,
    ) -> windows::core::Result<()> {
        // SAFETY: with_webview исполняется в главном потоке, где живёт этот
        // WebView2; контроллер принадлежит окну и жив, пока оно открыто.
        let core = unsafe { controller.CoreWebView2()? };
        let mut pid = 0u32;
        // SAFETY: тот же поток, out-параметр локальный. Не вышло - 0, тогда
        // повторы отсеиваются по экземплярам окон.
        let _ = unsafe { core.BrowserProcessId(&mut pid) };
        // Обработчик вызывается в главном потоке: здесь только решение,
        // работа (файлы, отчёт, пересоздание окон) - в отдельном потоке.
        let handler = ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
            if let Some(f) = args.as_ref().and_then(read_failure) {
                on_failed(&app, &label, inst, pid, f);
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

    /// Главный поток: решить и отдать работу фоновому потоку.
    fn on_failed(app: &AppHandle, label: &str, inst: u64, pid: u32, f: Failure) {
        if EXITING.load(SeqCst) {
            return;
        }
        let what = describe(&f);
        let action = action_for(f.kind);
        if action == Action::LogOnly {
            let msg = format!("окно «{label}»: {what} - движок поднимет процесс сам");
            tracing::info!("{msg}");
            spawn("webview-journal", move || journal("info", &msg));
            return;
        }
        if action == Action::RecoverAll {
            if duplicate_browser_exit(pid, inst, LAST_DEAD_PID.load(SeqCst), REBUILD_MARK.load(SeqCst)) {
                return;
            }
            if pid != 0 {
                LAST_DEAD_PID.store(pid, SeqCst);
            }
            REBUILD_MARK.store(INSTANCE.load(SeqCst), SeqCst);
        }
        // Выход из Windows: браузер закрывается вместе с системой, это не
        // сбой - ни журнала, ни отчёта. Выход отменили - окна оживит щелчок.
        if shutting_down() {
            tracing::info!("окно «{label}»: {what} - система завершает работу, окна не трогаю");
            let label = label.to_string();
            spawn("webview-later", move || match action {
                Action::RecoverAll => DEAD.store(true, SeqCst),
                _ => with_win(&label, |w| w.mark_stale(inst, Fix::Reload)),
            });
            return;
        }
        let app = app.clone();
        if action == Action::Page {
            let label = label.to_string();
            spawn("webview-page", move || on_page_failed(&app, &label, inst, &f, &what));
            return;
        }
        tracing::error!("{what} - окна программы пустые, создаю их заново");
        spawn("webview-recover", move || {
            journal("error", &format!("{what} - окна программы пустые, создаю их заново"));
            crate::telemetry::report_webview(&summary(&f), kind_place(f.kind));
            recover_all(&app, How::Crash, false);
        });
    }

    /// Сбой страницы одного окна: перезагрузить или пересоздать его.
    fn on_page_failed(app: &AppHandle, label: &str, inst: u64, f: &Failure, what: &str) {
        let step = with_win(label, |w| w.plan(inst, f.kind, Instant::now()));
        let (fix, after) = match step {
            Step::Wait(why) => {
                tracing::info!("окно «{label}»: {what} - {why}");
                return;
            }
            Step::Fix { fix, after } => (fix, after),
        };
        let doing = match fix {
            Fix::Reload if after > RELOAD_DELAY => {
                format!("перезагружу окно через {} с (недавно уже перезагружал)", after.as_secs().max(1))
            }
            Fix::Reload => "перезагружаю окно".to_string(),
            Fix::Recreate => "перезагрузка не помогла - создаю окно заново".to_string(),
        };
        let msg = format!("окно «{label}»: {what} - {doing}");
        tracing::warn!("{msg}");
        journal("warn", &msg);
        crate::telemetry::report_webview(&summary(f), kind_place(f.kind));
        std::thread::sleep(after);
        if EXITING.load(SeqCst) {
            return;
        }
        let busy = RECOVERING.load(SeqCst) || DEAD.load(SeqCst) || (label == MAIN && MAIN_BUSY.load(SeqCst));
        match with_win(label, |w| w.admit(inst, fix, Instant::now(), busy, shutting_down())) {
            Admit::Go => apply_fix(app, label, fix),
            Admit::Refused => gave_up(&format!("окно «{label}»"), what),
            Admit::Postponed => {
                tracing::info!("окно «{label}»: система завершает работу - починю, когда окно откроют");
            }
            Admit::Gone => {}
        }
    }

    fn apply_fix(app: &AppHandle, label: &str, fix: Fix) {
        match fix {
            Fix::Reload => match app.get_webview_window(label) {
                Some(w) => match w.reload() {
                    Ok(()) => journal("info", &format!("окно «{label}» перезагружено")),
                    Err(e) => tracing::warn!("окно «{label}» не перезагрузилось: {e}"),
                },
                None => tracing::info!("окна «{label}» уже нет - перезагружать нечего"),
            },
            Fix::Recreate => recreate_one(app, label),
        }
    }

    fn limiter_allows(now: Instant) -> bool {
        LIMITER.lock().unwrap_or_else(|e| e.into_inner()).allow(now)
    }

    fn gave_up(scope: &str, last: &str) {
        let msg = format!(
            "{scope}: восстановление остановлено - больше {MAX_RECOVERIES} сбоев за 10 минут (последний: {last}); \
             окно оживит двойной щелчок по значку"
        );
        tracing::error!("{msg}");
        journal("error", &msg);
        crate::telemetry::report_webview("WebView2: восстановление окон остановлено, слишком много сбоев", "webview2:gave_up");
    }

    /// Кто просит пересоздать окна.
    #[derive(Debug, Clone, Copy)]
    enum How {
        /// Сбой браузера - через предел.
        Crash,
        /// Человек открывает окно - мимо предела.
        Human,
        /// `n`-я медленная попытка после неудачи.
        Retry(usize),
    }

    /// Пересоздать все окна. `show_main` - главное окно показать, даже если
    /// было в трее.
    fn recover_all(app: &AppHandle, how: How, show_main: bool) {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if EXITING.load(SeqCst) {
            return;
        }
        if shutting_down() {
            DEAD.store(true, SeqCst);
            tracing::info!("система завершает работу - окна не восстанавливаю");
            return;
        }
        if matches!(how, How::Crash) && !limiter_allows(Instant::now()) {
            DEAD.store(true, SeqCst);
            gave_up("окна программы", "процесс браузера завершился");
            return;
        }
        RECOVERING.store(true, SeqCst);
        let state = capture_main(app);
        destroy_and_wait(app, None);
        let wanted = show_main || SHOW_REQUESTED.load(SeqCst);
        let ok = create_main_retrying(app, &state, target_show(state.show, wanted), wanted);
        if ok {
            // Меню значка: заранее и спрятанным, как при запуске. Не вышло -
            // клик по значку создаст его сам (show_tray_popup).
            if let Err(e) = create_tray(app) {
                tracing::warn!("меню значка не создалось: {e}");
            }
            reset_wins(None);
        }
        // До снятия RECOVERING: щелчок по значку в этот миг должен увидеть
        // либо «пересоздаются», либо «мертвы».
        DEAD.store(!ok, SeqCst);
        RECOVERING.store(false, SeqCst);
        let show_now = show_main || SHOW_REQUESTED.swap(false, SeqCst);
        if ok {
            tracing::info!("окна программы восстановлены");
            journal("info", "окна программы восстановлены");
            // Окно открывает сам человек - ему и фокус.
            if show_now {
                crate::show_main_window(app);
            }
        } else if !EXITING.load(SeqCst) {
            let msg = "окна не создаются - программа работает дальше, окна попробую создать позже";
            tracing::error!("{msg}");
            journal("error", msg);
            crate::telemetry::report_webview("WebView2: окна не создаются", "webview2:rebuild_failed");
            schedule_slow_retry(app, if let How::Retry(n) = how { n } else { 0 });
        }
    }

    /// Окна не создались: попробовать ещё раз через 1, 5, 15 минут. Раньше
    /// их поднимет человек (`revive`), тогда эта попытка не нужна.
    fn schedule_slow_retry(app: &AppHandle, n: usize) {
        let Some(pause) = slow_retry_pause(n) else {
            let msg = "окна так и не создались - жду, пока их откроют (двойной щелчок по значку)";
            tracing::error!("{msg}");
            journal("error", msg);
            return;
        };
        let chain = RETRY_CHAIN.fetch_add(1, SeqCst).wrapping_add(1);
        tracing::info!("окна попробую создать снова через {} с", pause.as_secs());
        let app = app.clone();
        spawn("webview-retry", move || {
            std::thread::sleep(pause);
            if RETRY_CHAIN.load(SeqCst) != chain || EXITING.load(SeqCst) || !DEAD.swap(false, SeqCst) {
                return;
            }
            recover_all(&app, How::Retry(n + 1), false);
        });
    }

    /// Страница окна висит и после перезагрузки: закрыть только это окно и
    /// создать заново (процесс страницы уходит вместе с ним).
    fn recreate_one(app: &AppHandle, label: &str) {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if EXITING.load(SeqCst) || RECOVERING.load(SeqCst) || DEAD.load(SeqCst) {
            return;
        }
        journal("warn", &format!("окно «{label}» создаю заново"));
        match label {
            MAIN => {
                MAIN_BUSY.store(true, SeqCst);
                let state = capture_main(app);
                destroy_and_wait(app, Some(MAIN));
                let wanted = SHOW_REQUESTED.load(SeqCst);
                let ok = create_main_retrying(app, &state, target_show(state.show, wanted), wanted);
                if ok {
                    reset_wins(Some(MAIN));
                }
                // До снятия MAIN_BUSY, как в recover_all.
                DEAD.store(!ok, SeqCst);
                MAIN_BUSY.store(false, SeqCst);
                let show_now = SHOW_REQUESTED.swap(false, SeqCst);
                if ok {
                    journal("info", "главное окно создано заново");
                    if show_now {
                        crate::show_main_window(app);
                    }
                } else if !EXITING.load(SeqCst) {
                    journal("error", "главное окно не создалось - попробую позже");
                    schedule_slow_retry(app, 0);
                }
            }
            TRAY => {
                destroy_and_wait(app, Some(TRAY));
                reset_wins(Some(TRAY));
                if let Err(e) = create_tray(app) {
                    tracing::warn!("меню значка не создалось (создастся по щелчку): {e}");
                }
            }
            // Уведомление: просто закрыть, следующее создаст новое окно.
            other => {
                destroy_and_wait(app, Some(other));
                reset_wins(Some(other));
            }
        }
    }

    /// Состояние главного окна до сбоя: окно (рамка) живо, мёртв только
    /// webview. Окна нет (прошлая попытка не создала его) - каким было тогда.
    fn capture_main(app: &AppHandle) -> MainState {
        let live = app.get_webview_window(MAIN).and_then(|w| snapshot_main(&w));
        let mut last = LAST_MAIN.lock().unwrap_or_else(|e| e.into_inner());
        match live {
            Some(s) => {
                *last = Some(MainState { had_focus: false, ..s });
                s
            }
            None => last.unwrap_or(MainState::UNKNOWN),
        }
    }

    fn snapshot_main(w: &WebviewWindow) -> Option<MainState> {
        let hwnd = w.hwnd().ok()?.0 as isize;
        let s = win::snapshot(hwnd)?;
        // Окно в трее «развёрнуто до показа» (прошлое восстановление).
        let zoomed = s.zoomed || (!s.visible && MAXIMIZE_ON_SHOW.load(SeqCst));
        let show = main_show(s.visible, s.iconic, zoomed, s.restore_max);
        let scale = w.scale_factor().unwrap_or(1.0);
        // Обычное окно - его настоящее место (у окна, прижатого к краю экрана,
        // место «обычного» в GetWindowPlacement другое). Свёрнутое или
        // развёрнутое - место обычного: точно его поставит SetWindowPlacement.
        let normal_state = !s.iconic && !s.zoomed;
        let geom = if normal_state {
            match (w.outer_position(), w.inner_size()) {
                (Ok(p), Ok(sz)) => logical_geom((p.x, p.y), (sz.width, sz.height), scale),
                _ => None,
            }
        } else {
            let r = workspace_to_screen(s.normal, s.work_offset);
            logical_geom((r[0], r[1]), ((r[2] - r[0]).max(0) as u32, (r[3] - r[1]).max(0) as u32), scale)
        };
        Some(MainState {
            show,
            geom,
            exact: normal_state && geom.is_some(),
            normal: Some(s.normal),
            had_focus: s.focused,
        })
    }

    /// Закрыть окна (все или одно) и дождаться, пока они исчезнут.
    fn destroy_and_wait(app: &AppHandle, only: Option<&str>) {
        let windows = app.webview_windows();
        let labels: Vec<String> =
            windows.keys().filter(|l| only.is_none_or(|o| o == l.as_str())).cloned().collect();
        for label in &labels {
            if let Some(w) = windows.get(label) {
                let _ = w.destroy();
            }
        }
        drop(windows);
        if !wait_gone(app, &labels) {
            tracing::warn!("старые окна не закрылись за {} с", WAIT_GONE.as_secs());
        }
        for label in &labels {
            crate::webview_vis::forget(label);
        }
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

    /// `wanted` - человек сам открывает окно: фокус ему.
    fn create_main_retrying(app: &AppHandle, state: &MainState, show: MainShow, wanted: bool) -> bool {
        for (i, pause) in RETRY_PAUSES.iter().enumerate() {
            std::thread::sleep(*pause);
            if EXITING.load(SeqCst) {
                return false;
            }
            match create_main(app, state, show, wanted) {
                Ok(()) => return true,
                Err(e) => {
                    let msg = format!("главное окно не создалось (попытка {}): {e}", i + 1);
                    tracing::warn!("{msg}");
                    journal("warn", &msg);
                }
            }
        }
        false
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

    fn create_main(app: &AppHandle, state: &MainState, show: MainShow, wanted: bool) -> Result<(), String> {
        if app.get_webview_window(MAIN).is_some() {
            return Err("окно с той же меткой ещё не закрылось".into());
        }
        let visible = !matches!(show, MainShow::Hidden { .. });
        // Фокус - если человек работал в этом окне или сам его открывает;
        // иначе он печатает в другой программе.
        let focus = (state.had_focus || wanted) && matches!(show, MainShow::Shown { .. });
        let cfg = main_config(&window_config(app, MAIN)?, show, state.geom, focus);
        let prev = win::foreground();
        let w = tauri::WebviewWindowBuilder::from_config(app, &cfg)
            .and_then(|b| b.build())
            .map_err(|e| e.to_string())?;
        let after = after_create(show, state.exact);
        MAXIMIZE_ON_SHOW.store(after.maximize_on_show, SeqCst);
        let hwnd = w.hwnd().map(|h| h.0 as isize).unwrap_or(0);
        let normal = state.normal;
        let w2 = w.clone();
        on_main_thread(app, move || {
            if hwnd == 0 {
                return;
            }
            // Окно сейчас обычное (развёрнутым его делаем ниже).
            if let (true, Some(r)) = (after.place, normal) {
                win::place_normal(hwnd, r, visible);
            }
            if after.maximize {
                let _ = w2.maximize();
            }
            if after.minimize {
                let _ = w2.minimize();
                if after.restore_max {
                    win::restore_to_maximized(hwnd);
                }
            }
            if visible && !focus {
                win::give_back_focus(hwnd, prev);
            }
        });
        // Как при запуске с --tray: окно скрыто, страница тоже. Свёрнутое:
        // страницу спрячет обработчик Resized.
        if !visible {
            crate::webview_vis::hide(&w);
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

    /// Выполнить в главном потоке и дождаться (не дольше 2 секунд).
    fn on_main_thread(app: &AppHandle, f: impl FnOnce() + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        let sent = app.run_on_main_thread(move || {
            f();
            let _ = tx.send(());
        });
        if sent.is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(2));
        }
    }

    /// Человек открывает главное окно (`show_main`) или меню значка. true -
    /// окна пересоздаются, показывать пока нечего (главное окно откроется,
    /// когда будет готово).
    pub fn revive(app: &AppHandle, show_main: bool) -> bool {
        match revive_step(RECOVERING.load(SeqCst), MAIN_BUSY.load(SeqCst), DEAD.load(SeqCst), show_main) {
            Revive::Wait => {
                if show_main {
                    SHOW_REQUESTED.store(true, SeqCst);
                }
                true
            }
            Revive::Rebuild => {
                if !DEAD.swap(false, SeqCst) {
                    return false;
                }
                RETRY_CHAIN.fetch_add(1, SeqCst);
                tracing::info!("окна программы были пустыми - создаю их заново по просьбе");
                let app = app.clone();
                spawn("webview-revive", move || recover_all(&app, How::Human, show_main));
                true
            }
            Revive::Proceed => fix_stale(app, show_main),
        }
    }

    /// Окна, которые не дал починить предел (страница ошибки или зависшая
    /// страница): починить сейчас, мимо предела. true - главное окно
    /// создаётся заново и покажется само.
    fn fix_stale(app: &AppHandle, show_main: bool) -> bool {
        let stale: Vec<(String, Fix)> = {
            let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
            wins.iter_mut().filter_map(|w| w.take_stale().map(|f| (w.label.clone(), f))).collect()
        };
        if stale.is_empty() {
            return false;
        }
        let main_recreated = stale.iter().any(|(l, f)| l == MAIN && *f == Fix::Recreate);
        if show_main && main_recreated {
            SHOW_REQUESTED.store(true, SeqCst);
        }
        tracing::info!("окна после сбоя чиню по просьбе: {}", stale.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join(", "));
        let app = app.clone();
        spawn("webview-revive", move || {
            for (label, fix) in stale {
                apply_fix(&app, &label, fix);
            }
        });
        show_main && main_recreated
    }

    /// Главное окно было в трее развёрнутым: развернуть его при показе.
    pub fn take_maximize_on_show() -> bool {
        MAXIMIZE_ON_SHOW.swap(false, SeqCst)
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

    /// Место, вид и фокус главного окна через Win32: Tauri не знает места
    /// «обычного» окна у свёрнутого и развёрнутого.
    mod win {
        use std::mem::size_of;
        use windows_sys::Win32::Foundation::{HWND, RECT};
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FlashWindowEx, GetForegroundWindow, GetWindowPlacement, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
            SetForegroundWindow, SetWindowPlacement, FLASHWINFO, FLASHW_STOP, SW_HIDE, SW_SHOWMINNOACTIVE, SW_SHOWNA,
            WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
        };

        pub struct Snapshot {
            pub visible: bool,
            pub iconic: bool,
            pub zoomed: bool,
            pub restore_max: bool,
            pub focused: bool,
            /// Место обычного окна, координаты рабочей области.
            pub normal: [i32; 4],
            /// rcWork - rcMonitor монитора окна.
            pub work_offset: (i32, i32),
        }

        fn hw(hwnd: isize) -> HWND {
            hwnd as HWND
        }

        fn placement(h: HWND) -> Option<WINDOWPLACEMENT> {
            // SAFETY: структура из чисел, нули допустимы; длину заполняем.
            let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
            wp.length = size_of::<WINDOWPLACEMENT>() as u32;
            // SAFETY: указатель на локальную структуру нужной длины.
            (unsafe { GetWindowPlacement(h, &mut wp) } != 0).then_some(wp)
        }

        pub fn snapshot(hwnd: isize) -> Option<Snapshot> {
            let h = hw(hwnd);
            // SAFETY: только чтение состояния окна; закрытое окно отсеивает IsWindow.
            unsafe {
                if IsWindow(h) == 0 {
                    return None;
                }
                let wp = placement(h)?;
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = size_of::<MONITORINFO>() as u32;
                let work_offset = if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                    (mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top)
                } else {
                    (0, 0)
                };
                let r = wp.rcNormalPosition;
                Some(Snapshot {
                    visible: IsWindowVisible(h) != 0,
                    iconic: IsIconic(h) != 0,
                    zoomed: IsZoomed(h) != 0,
                    restore_max: wp.flags & WPF_RESTORETOMAXIMIZED != 0,
                    focused: GetForegroundWindow() == h,
                    normal: [r.left, r.top, r.right, r.bottom],
                    work_offset,
                })
            }
        }

        /// Только что созданное обычное окно - на прежнее место (координаты
        /// рабочей области, как отдал GetWindowPlacement). Показ не меняется:
        /// у видимого SW_SHOWNA (без активации), у скрытого SW_HIDE. Остальное
        /// (места свёрнутого и развёрнутого) - самого окна.
        pub fn place_normal(hwnd: isize, normal: [i32; 4], visible: bool) {
            let h = hw(hwnd);
            let Some(mut wp) = placement(h) else { return };
            wp.flags = 0;
            wp.showCmd = (if visible { SW_SHOWNA } else { SW_HIDE }) as u32;
            wp.rcNormalPosition = RECT { left: normal[0], top: normal[1], right: normal[2], bottom: normal[3] };
            // SAFETY: главный поток окна, структура заполнена из самого окна.
            unsafe { SetWindowPlacement(h, &wp) };
        }

        /// Свёрнутое окно развернётся при открытии, как было до сбоя. Окно
        /// уже свёрнуто: SW_SHOWMINNOACTIVE его не трогает, меняется только флаг.
        pub fn restore_to_maximized(hwnd: isize) {
            let h = hw(hwnd);
            // SAFETY: проверка состояния окна.
            if unsafe { IsIconic(h) } == 0 {
                return;
            }
            let Some(mut wp) = placement(h) else { return };
            wp.flags = WPF_RESTORETOMAXIMIZED;
            wp.showCmd = SW_SHOWMINNOACTIVE as u32;
            // SAFETY: главный поток окна, структура заполнена из самого окна.
            unsafe { SetWindowPlacement(h, &wp) };
        }

        pub fn foreground() -> isize {
            // SAFETY: простой вызов без указателей.
            unsafe { GetForegroundWindow() as isize }
        }

        /// Человек работал в другой программе (`prev`), а новое окно забрало
        /// фокус при развёртывании - вернуть. Не дал Windows фокус - не мигать
        /// кнопкой в панели задач.
        pub fn give_back_focus(ours: isize, prev: isize) {
            let (o, p) = (hw(ours), hw(prev));
            // SAFETY: описатели проверяются IsWindow; FLASHWINFO заполнена целиком.
            unsafe {
                if GetForegroundWindow() == o && !p.is_null() && p != o && IsWindow(p) != 0 {
                    SetForegroundWindow(p);
                }
                let fi = FLASHWINFO {
                    cbSize: size_of::<FLASHWINFO>() as u32,
                    hwnd: o,
                    dwFlags: FLASHW_STOP,
                    uCount: 0,
                    dwTimeout: 0,
                };
                FlashWindowEx(&fi);
            }
        }
    }

    /// Проверка восстановления вживую, только для разработчика: работает
    /// лишь в отладочной сборке (`npm run tauri dev`) и только с переменной
    /// окружения. В выпуске этого кода не вызвать.
    ///
    /// Установленную программу закрыть (меню значка - «Выход»; мост
    /// работает дальше): у сборки та же метка, single-instance иначе
    /// просто покажет её окно. Потом в папке проекта:
    ///   $env:CLOD_WEBVIEW_CRASH_TEST = "browser:40"; npm run tauri dev
    /// Каждые 40 секунд (по умолчанию 30, от 5 до 3600) главное окно падает:
    /// - browser - завершается процесс браузера WebView2 (как 15.12.2026):
    ///   все окна пересоздаются, видимость и место прежние;
    /// - render - падает процесс страницы (Page.crash): окно перезагружается;
    /// - hang - страница виснет; WebView2 замечает это, когда по окну
    ///   щёлкают. Щёлкать дольше 15 секунд - окно перезагрузится; повиснет
    ///   снова в первые 2 минуты - создастся заново.
    ///
    /// Четвёртый сбой за 10 минут уже не восстанавливается (предел); окно
    /// поднимет двойной щелчок по значку. Журнал - в консоли и в
    /// %LOCALAPPDATA%\ClodHelper\ui.log (строки «webview:»).
    fn spawn_crash_test(app: AppHandle) {
        if !cfg!(debug_assertions) {
            return;
        }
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
            if RECOVERING.load(SeqCst) || MAIN_BUSY.load(SeqCst) {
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

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn kinds_map_to_actions() {
        assert_eq!(action_for(0), Action::RecoverAll);
        assert_eq!(action_for(1), Action::Page);
        assert_eq!(action_for(2), Action::Page);
        for k in 3..=9 {
            assert_eq!(action_for(k), Action::LogOnly, "{k}");
        }
        assert_eq!(action_for(42), Action::LogOnly);
        assert_eq!(action_for(-1), Action::LogOnly);
    }

    #[test]
    fn exit_only_by_explicit_quit() {
        assert_eq!(exit_step(None), ExitStep::Prevent, "окон не осталось из-за сбоя - значок и мост живут");
        assert_eq!(exit_step(Some(0)), ExitStep::Exiting, "«Выход» в меню значка");
        assert_eq!(exit_step(Some(1)), ExitStep::Exiting);
    }

    #[test]
    fn limiter_allows_three_per_ten_minutes() {
        let t0 = Instant::now();
        let mut l = Limiter::new(MAX_RECOVERIES, LIMIT_WINDOW);
        assert!(l.allow(t0));
        assert!(l.allow(t0 + secs(60)));
        assert!(l.allow(t0 + secs(120)));
        assert!(!l.allow(t0 + secs(180)), "четвёртый за 10 минут");
        assert!(!l.allow(t0 + secs(599)), "первый ещё в окне");
        // Первый вышел из окна - место освободилось ровно на одну попытку.
        assert!(l.allow(t0 + secs(600)));
        assert!(!l.allow(t0 + secs(601)));
        // Через 10 минут после последних - снова три.
        let later = t0 + secs(1300);
        assert!(l.allow(later));
        assert!(l.allow(later));
        assert!(l.allow(later));
        assert!(!l.allow(later));
    }

    #[test]
    fn refused_attempts_do_not_extend_the_block() {
        let t0 = Instant::now();
        let mut l = Limiter::new(3, secs(600));
        for _ in 0..3 {
            assert!(l.allow(t0));
        }
        for s in [10, 200, 500] {
            assert!(!l.allow(t0 + secs(s)));
        }
        assert!(l.allow(t0 + secs(600)), "отказы не считаются попытками");
    }

    #[test]
    fn reload_cooldown() {
        let t0 = Instant::now();
        assert_eq!(cooldown_left(None, t0), Duration::ZERO);
        assert_eq!(cooldown_left(Some(t0), t0 + secs(5)), secs(25));
        assert_eq!(cooldown_left(Some(t0), t0 + secs(29)), secs(1));
        assert_eq!(cooldown_left(Some(t0), t0 + secs(30)), Duration::ZERO);
        assert_eq!(cooldown_left(Some(t0), t0 + secs(300)), Duration::ZERO);
    }

    /// Окно: событие и сразу починка (пауза прошла).
    fn fix_now(w: &mut WinState, inst: u64, kind: i32, t: Instant) -> Step {
        let step = w.plan(inst, kind, t);
        if let Step::Fix { fix, .. } = step {
            assert_eq!(w.admit(inst, fix, t, false, false), Admit::Go);
        }
        step
    }

    #[test]
    fn page_crash_in_cooldown_waits_instead_of_being_lost() {
        let t0 = Instant::now();
        let mut w = WinState::new("main");
        assert_eq!(w.plan(1, KIND_RENDER_EXITED, t0), Step::Fix { fix: Fix::Reload, after: RELOAD_DELAY });
        // Пока перезагрузка ждёт паузу, второй сбой её не дублирует.
        assert_eq!(w.plan(1, KIND_RENDER_EXITED, t0), Step::Wait("починка уже назначена"));
        assert_eq!(w.admit(1, Fix::Reload, t0, false, false), Admit::Go);
        // Через 5 секунд страница упала снова: перезагрузка - когда пройдёт
        // пауза в 30 секунд, а не никогда.
        assert_eq!(
            w.plan(1, KIND_RENDER_EXITED, t0 + secs(5)),
            Step::Fix { fix: Fix::Reload, after: secs(25) }
        );
        assert_eq!(w.admit(1, Fix::Reload, t0 + secs(30), false, false), Admit::Go);
        assert_eq!(w.plan(1, KIND_RENDER_EXITED, t0 + secs(90)), Step::Fix { fix: Fix::Reload, after: RELOAD_DELAY });
    }

    #[test]
    fn hang_waits_then_reloads_then_recreates() {
        let t0 = Instant::now();
        let mut w = WinState::new("main");
        // Короткая заминка - не повод стирать введённое.
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0), Step::Wait(_)));
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0 + secs(5)), Step::Wait(_)));
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0 + secs(10)), Step::Wait(_)));
        // Висит дольше 15 секунд - перезагрузить.
        assert!(matches!(
            fix_now(&mut w, 1, KIND_RENDER_UNRESPONSIVE, t0 + secs(16)),
            Step::Fix { fix: Fix::Reload, .. }
        ));
        // Повисла снова в первые 2 минуты - перезагрузка не помогла.
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0 + secs(40)), Step::Wait(_)));
        assert_eq!(
            w.plan(1, KIND_RENDER_UNRESPONSIVE, t0 + secs(56)),
            Step::Fix { fix: Fix::Recreate, after: Duration::ZERO }
        );
    }

    #[test]
    fn separate_hangs_are_not_one_series() {
        let t0 = Instant::now();
        let mut w = WinState::new("tray");
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0), Step::Wait(_)));
        // Следующее событие через 40 секунд - уже новое зависание, отсчёт заново.
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0 + secs(40)), Step::Wait(_)));
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0 + secs(50)), Step::Wait(_)));
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0 + secs(56)), Step::Fix { fix: Fix::Reload, .. }));
        // Сбой процесса страницы обрывает серию зависания.
        let mut w = WinState::new("main");
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0), Step::Wait(_)));
        assert!(matches!(fix_now(&mut w, 1, KIND_RENDER_EXITED, t0 + secs(10)), Step::Fix { fix: Fix::Reload, .. }));
        assert!(matches!(w.plan(1, KIND_RENDER_UNRESPONSIVE, t0 + secs(20)), Step::Wait(_)));
    }

    #[test]
    fn page_budget_and_stale_windows() {
        let t0 = Instant::now();
        let mut w = WinState::new("main");
        for i in 0..3 {
            assert!(matches!(fix_now(&mut w, 1, KIND_RENDER_EXITED, t0 + secs(60 * i)), Step::Fix { .. }));
        }
        let t = t0 + secs(200);
        assert!(matches!(w.plan(1, KIND_RENDER_EXITED, t), Step::Fix { fix: Fix::Reload, .. }));
        // Четвёртый за 10 минут: окно остаётся на странице ошибки, но его
        // починит показ окна человеком.
        assert_eq!(w.admit(1, Fix::Reload, t, false, false), Admit::Refused);
        assert_eq!(w.take_stale(), Some(Fix::Reload));
        assert_eq!(w.take_stale(), None, "отметка снимается один раз");
    }

    #[test]
    fn admit_skips_replaced_windows_and_shutdown() {
        let t0 = Instant::now();
        let mut w = WinState::new("main");
        assert!(matches!(w.plan(1, KIND_RENDER_EXITED, t0), Step::Fix { .. }));
        // Пока ждали паузу, окна пересоздали вместе со всеми.
        assert_eq!(w.admit(1, Fix::Reload, t0, true, false), Admit::Gone);
        assert_eq!(w.admit(1, Fix::Reload, t0, false, false), Admit::Gone, "уже не назначено");
        // Окно другое (новый экземпляр): старая починка ему не нужна.
        assert!(matches!(w.plan(1, KIND_RENDER_EXITED, t0 + secs(60)), Step::Fix { .. }));
        assert!(matches!(w.plan(2, KIND_RENDER_EXITED, t0 + secs(61)), Step::Fix { .. }));
        assert_eq!(w.admit(1, Fix::Reload, t0 + secs(62), false, false), Admit::Gone);
        assert!(matches!(w.plan(1, KIND_RENDER_EXITED, t0 + secs(63)), Step::Wait(_)), "событие от прежнего окна");
        // Выход из Windows: не чинить, но запомнить.
        assert_eq!(w.admit(2, Fix::Reload, t0 + secs(64), false, true), Admit::Postponed);
        assert_eq!(w.take_stale(), Some(Fix::Reload));
        // Окна пересоздали: старые отметки ни к чему.
        w.mark_stale(2, Fix::Recreate);
        w.reset();
        assert_eq!(w.take_stale(), None);
    }

    #[test]
    fn one_recovery_per_dead_browser() {
        // Первое событие от процесса 100 - восстановление.
        assert!(!duplicate_browser_exit(100, 3, 0, 0));
        // То же от других окон с тем же процессом - повтор.
        assert!(duplicate_browser_exit(100, 4, 100, 5));
        // Новые окна - новый процесс браузера: его смерть - новый сбой.
        assert!(!duplicate_browser_exit(200, 7, 100, 5));
        // Номер процесса не узнали: старые окна - повтор, новые - нет.
        assert!(duplicate_browser_exit(0, 5, 100, 5));
        assert!(!duplicate_browser_exit(0, 6, 100, 5));
    }

    #[test]
    fn slow_retries_then_wait_for_human() {
        assert_eq!(slow_retry_pause(0), Some(secs(60)));
        assert_eq!(slow_retry_pause(1), Some(secs(300)));
        assert_eq!(slow_retry_pause(2), Some(secs(900)));
        assert_eq!(slow_retry_pause(3), None);
    }

    #[test]
    fn revive_decisions() {
        assert_eq!(revive_step(true, false, false, true), Revive::Wait, "окна пересоздаются - откроется само");
        assert_eq!(revive_step(true, false, true, false), Revive::Wait);
        assert_eq!(revive_step(false, true, false, true), Revive::Wait, "главное окно создаётся заново");
        assert_eq!(revive_step(false, true, false, false), Revive::Proceed, "меню значка живо");
        assert_eq!(revive_step(false, false, true, false), Revive::Rebuild);
        assert_eq!(revive_step(false, false, false, true), Revive::Proceed);
    }

    #[test]
    fn main_window_state() {
        assert_eq!(main_show(false, false, false, false), MainShow::Hidden { maximized: false });
        assert_eq!(main_show(false, false, true, false), MainShow::Hidden { maximized: true }, "в трей развёрнутым");
        assert_eq!(main_show(false, true, false, true), MainShow::Hidden { maximized: true });
        assert_eq!(main_show(true, true, false, false), MainShow::Minimized { maximized: false });
        assert_eq!(main_show(true, true, false, true), MainShow::Minimized { maximized: true });
        assert_eq!(main_show(true, false, false, false), MainShow::Shown { maximized: false });
        assert_eq!(main_show(true, false, true, false), MainShow::Shown { maximized: true });

        let hid = MainShow::Hidden { maximized: true };
        assert_eq!(target_show(hid, false), hid);
        assert_eq!(target_show(hid, true), MainShow::Shown { maximized: true });
        let min = MainShow::Minimized { maximized: false };
        assert_eq!(target_show(min, false), min);
        assert_eq!(target_show(min, true), MainShow::Shown { maximized: false });
        let max = MainShow::Shown { maximized: true };
        assert_eq!(target_show(max, true), max);
    }

    #[test]
    fn what_to_do_after_create() {
        let a = after_create(MainShow::Shown { maximized: false }, true);
        assert_eq!(a, AfterCreate::default(), "обычное окно: место уже точное");
        let a = after_create(MainShow::Shown { maximized: true }, false);
        assert!(a.place && a.maximize && !a.minimize);
        let a = after_create(MainShow::Minimized { maximized: true }, false);
        assert!(a.place && a.minimize && a.restore_max && !a.maximize);
        let a = after_create(MainShow::Hidden { maximized: true }, false);
        assert!(a.place && a.maximize_on_show && !a.maximize && !a.minimize, "скрытое не разворачиваем до показа");
        let a = after_create(MainShow::Hidden { maximized: false }, true);
        assert_eq!(a, AfterCreate::default());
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
    fn workspace_coordinates_to_screen() {
        // Панель задач снизу: рабочая область начинается с края монитора.
        assert_eq!(workspace_to_screen([100, 50, 800, 630], (0, 0)), [100, 50, 800, 630]);
        // Панель задач слева шириной 48 и сверху высотой 40.
        assert_eq!(workspace_to_screen([100, 50, 800, 630], (48, 0)), [148, 50, 848, 630]);
        assert_eq!(workspace_to_screen([100, 50, 800, 630], (0, 40)), [100, 90, 800, 670]);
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
        let hidden = main_config(&base, MainShow::Hidden { maximized: true }, None, false);
        assert!(!hidden.visible && !hidden.focus && !hidden.maximized);
        assert!(hidden.center, "места нет - по центру, как при запуске");
        assert_eq!((hidden.width, hidden.height), (700.0, 580.0));

        let g = Geom { x: 40.0, y: 50.0, w: 800.0, h: 600.0 };
        let shown = main_config(&base, MainShow::Shown { maximized: false }, Some(g), false);
        assert!(shown.visible && !shown.focus && !shown.maximized && !shown.center);
        assert_eq!((shown.x, shown.y, shown.width, shown.height), (Some(40.0), Some(50.0), 800.0, 600.0));

        let max = main_config(&base, MainShow::Shown { maximized: true }, Some(g), true);
        assert!(max.visible && max.focus, "человек работал в этом окне - фокус ему");
        assert!(!max.maximized, "развернём после создания, чтобы осталось место обычного окна");
        let min = main_config(&base, MainShow::Minimized { maximized: false }, None, false);
        assert!(min.visible && !min.maximized && !min.focus);
        assert_eq!(min.label, "main");
    }

    #[test]
    fn crash_test_variable() {
        assert_eq!(parse_crash_test("browser"), Some((CrashTest::Browser, secs(30))));
        assert_eq!(parse_crash_test(" render:45 "), Some((CrashTest::Render, secs(45))));
        assert_eq!(parse_crash_test("hang:5"), Some((CrashTest::Hang, secs(5))));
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
