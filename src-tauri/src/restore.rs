//! «Отключить Clod Helper и вернуть как было» (раздел «Настройки»).
//!
//! Снимает всё, что программа поставила в систему, - каждую часть её
//! обычной функцией выключения:
//!   - с правами администратора, одним окном (Windows - UAC, macOS - пароль):
//!     защита от утечек, прежний killswitch, политика Claude Desktop и
//!     политика браузеров;
//!   - без прав: системная автонастройка прокси («Сайты во всех браузерах»),
//!     переменные прокси, открытие программы при входе, мост и задача его
//!     автозапуска.
//!
//! Порядок важен. Сначала - то, что требует прав. Если человек отказал в
//! окне или часть не снялась, остальное не трогаем: политика Claude и
//! браузеров ведёт в мост, защита закрывает прямой выход, и без моста эти
//! программы остались бы совсем без сети. Внутри окна сначала снимаются
//! защита и старая блокировка, политики - только если они снялись: иначе
//! Claude Desktop без политики пошёл бы напрямую и упёрся в защиту (см.
//! `admin_steps`). Так же с переменными прокси: не
//! снялись - мост не останавливаем, иначе терминал и редактор кода остались
//! бы без сети. «Сайты во всех браузерах» мост не держат: без моста браузеры
//! не получают сценарий настройки и идут напрямую.
//!
//! Отметка «отключено» (файл `switched-off.json` рядом с настройками) держит
//! мост остановленным и после перезапуска программы: watchdog его не
//! поднимает (как после «Остановить»), пауза моста и автообновление моста
//! при старте не запускаются, а сама задача снята. В отметке - что снято и
//! что осталось: полоса сверху и «Настройки» говорят правду и после
//! перезапуска. Отметку снимает любой запуск моста человеком - мастер,
//! «Запустить», смена прокси (`bridge_started` в `shim::start`): значит,
//! программу включили снова.
//!
//! Правило проверки - как у каждой части: выводу не верим, после действий
//! состояние перечитывается.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

/// Что программа ставит в систему. Имена - те же в окне и в итоге
/// elevated-процесса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    ClaudePolicy,
    LeakGuard,
    Browsers,
    /// Прокси программ из магазина (webview2_route.rs).
    StoreApps,
    Killswitch,
    SystemPac,
    Env,
    Autostart,
    Bridge,
    Task,
}

impl Part {
    /// С правами администратора, одним окном, по порядку: сначала то, что
    /// закрывает прямой выход, потом политики, которые ведут в мост.
    const ADMIN: [Part; 5] = [Part::LeakGuard, Part::Killswitch, Part::ClaudePolicy, Part::Browsers, Part::StoreApps];
    /// Закрывают прямой выход: пока они на месте, политики не снимаются.
    const BLOCKERS: [Part; 2] = [Part::LeakGuard, Part::Killswitch];
    /// Без прав, до остановки моста.
    const BEFORE_STOP: [Part; 2] = [Part::SystemPac, Part::Env];
    /// Без прав, после проверки переменных, по порядку: мост
    /// останавливается до снятия задачи (тогда задача уже не поднимет его
    /// снова).
    const STOP: [Part; 3] = [Part::Autostart, Part::Bridge, Part::Task];
    /// Все без прав, по порядку.
    const USER: [Part; 5] = [Part::SystemPac, Part::Env, Part::Autostart, Part::Bridge, Part::Task];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Part::ClaudePolicy => "claude_policy",
            Part::LeakGuard => "leak_guard",
            Part::Browsers => "browsers",
            Part::StoreApps => "store_apps",
            Part::Killswitch => "killswitch",
            Part::SystemPac => "system_pac",
            Part::Env => "env",
            Part::Autostart => "autostart",
            Part::Bridge => "bridge",
            Part::Task => "task",
        }
    }

    fn from_name(name: &str) -> Option<Part> {
        Part::ADMIN.into_iter().chain(Part::USER).find(|p| p.name() == name)
    }
}

/// Итог одной части.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// Было включено - выключено (проверено перечитыванием).
    Done,
    /// Было включено и осталось.
    Failed,
    /// Не трогали: сначала должно сняться то, что требует прав.
    Kept,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub part: Part,
    pub state: StepState,
    /// Почему не вышло (текст функции выключения), если известно.
    pub error: Option<String>,
}

/// Ответ `restore_run`. В списке - только то, что было включено.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Report {
    pub steps: Vec<Step>,
    /// Человек отказал в окне разрешения: ничего не изменено.
    pub cancelled: bool,
    /// Отключено: мост остановлен и сам больше не поднимается.
    pub off: bool,
    /// Claude Desktop открыт: прежнюю настройку он держит до перезапуска.
    pub claude_running: bool,
    /// В самом Telegram мог остаться прокси моста - подсказать выключить.
    pub telegram: bool,
    /// Есть ярлыки «<приложение> (proxy)»: без программы они не работают.
    pub shortcuts: bool,
    /// Не сохранилась отметка «отключено» (после перезапуска программы
    /// мост может подняться снова).
    pub error: Option<String>,
}

/// Что сейчас включено.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Found {
    pub on: Vec<Part>,
    /// Браузеры с политикой Clod Helper (домены управляемых настроек).
    pub browsers: Vec<String>,
    /// Программы из магазина с настройкой прокси Clod Helper (AppID).
    pub store_apps: Vec<String>,
    /// Состояние не прочиталось: часть считается включённой, текст - в отчёт.
    pub errors: Vec<(Part, String)>,
    pub claude_running: bool,
    pub telegram: bool,
    pub shortcuts: bool,
}

impl Found {
    fn has(&self, part: Part) -> bool {
        self.on.contains(&part)
    }

    fn error(&self, part: Part) -> Option<String> {
        self.errors.iter().find(|(p, _)| *p == part).map(|(_, e)| e.clone())
    }

    /// Записать часть по результату чтения её состояния.
    fn note(&mut self, part: Part, state: Result<bool, String>) {
        match state {
            Ok(false) => {}
            Ok(true) => self.on.push(part),
            Err(e) => {
                self.on.push(part);
                self.errors.push((part, e));
            }
        }
    }
}

/// Что снять с правами администратора.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AdminPlan {
    pub parts: Vec<Part>,
    pub browsers: Vec<String>,
    pub store_apps: Vec<String>,
}

/// Итог операции с правами администратора.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Admin {
    /// Выполнена; по частям - текст ошибки, если была.
    Ran(Vec<(Part, String)>),
    /// Человек отказал в окне.
    Cancelled,
    /// Не запустилась или не вернула итог. На Linux не бывает (там
    /// права администратора не нужны).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Failed(String),
}

/// Политика оставлена: сначала должна сняться блокировка прямого выхода.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const KEPT_BEHIND_BLOCKER: &str =
    "Оставлено: не снялась защита от утечек, без этой настройки приложение осталось бы без сети";

/// Части окна прав по порядку (`Part::ADMIN`): защита от утечек и старая
/// блокировка, потом политики Claude Desktop и браузеров. Блокировка не
/// снялась - политики не трогаем: без них Claude Desktop и браузеры пошли бы
/// напрямую и упёрлись в неё, а так ходят через мост, который остаётся
/// работать. Итог по частям: None - без ошибки. Чистая логика для
/// elevated-процесса (elevate.rs), сами выключения - в `off`. На macOS
/// окно - одна команда оболочки с тем же порядком (`mac::shell`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn admin_steps(parts: &[Part], mut off: impl FnMut(Part) -> Result<(), String>) -> Vec<(Part, Option<String>)> {
    let mut blocked = false;
    let mut out = Vec::new();
    for part in Part::ADMIN.into_iter().filter(|p| parts.contains(p)) {
        let blocker = Part::BLOCKERS.contains(&part);
        let result = if blocker || !blocked { off(part) } else { Err(KEPT_BEHIND_BLOCKER.into()) };
        blocked |= blocker && result.is_err();
        out.push((part, result.err()));
    }
    out
}

/// Система, с которой работает отключение. Настоящая - `System`; в тестах -
/// подмена, без единого системного вызова.
pub(crate) trait Host {
    fn scan(&self) -> Found;
    fn admin(&self, plan: &AdminPlan) -> Admin;
    fn turn_off(&self, part: Part) -> Result<(), String>;
    /// Отметка «отключено»: что снято и что осталось.
    fn mark_off(&self, removed: &[Part], left: &[Part]) -> Result<(), String>;
}

/// Часть включена, а после выключения всё ещё на месте - без текста ошибки.
const STILL_ON: &str = "Не получилось подтвердить: настройка осталась";

/// Итог части без прав по перечитанному состоянию.
fn verdict(part: Part, after: &Found, errors: &[(Part, String)]) -> Step {
    if !after.has(part) {
        return Step { part, state: StepState::Done, error: None };
    }
    let error = errors
        .iter()
        .find(|(p, _)| *p == part)
        .map(|(_, e)| e.clone())
        .or_else(|| after.error(part))
        .unwrap_or_else(|| STILL_ON.into());
    Step { part, state: StepState::Failed, error: Some(error) }
}

/// Выключить части по порядку, перечитать состояние и дописать итог.
fn turn_off_all(host: &dyn Host, parts: &[Part], report: &mut Report) {
    if parts.is_empty() {
        return;
    }
    let mut errors = Vec::new();
    for part in parts {
        if let Err(e) = host.turn_off(*part) {
            errors.push((*part, e));
        }
    }
    let after = host.scan();
    report.steps.extend(parts.iter().map(|p| verdict(*p, &after, &errors)));
}

fn parts_in(report: &Report, state: StepState) -> Vec<Part> {
    report.steps.iter().filter(|s| s.state == state).map(|s| s.part).collect()
}

/// Отключение целиком (блокирующее).
pub(crate) fn run(host: &dyn Host) -> Report {
    let before = host.scan();
    let mut report = Report {
        claude_running: before.claude_running,
        telegram: before.telegram,
        shortcuts: before.shortcuts,
        ..Default::default()
    };

    let admin: Vec<Part> = Part::ADMIN.into_iter().filter(|p| before.has(*p)).collect();
    if !admin.is_empty() {
        let outcome = host.admin(&AdminPlan {
            parts: admin.clone(),
            browsers: before.browsers.clone(),
            store_apps: before.store_apps.clone(),
        });
        report.cancelled = outcome == Admin::Cancelled;
        // Отказ в окне - ничего не менялось, перечитывать нечего.
        let after = (!report.cancelled).then(|| host.scan());
        // Окно отработало, а защита или старая блокировка осталась -
        // политики, которые тоже остались, не «не вышло», а оставлены: без
        // них приложение упёрлось бы в блокировку (`admin_steps`).
        let blocker_left = matches!(outcome, Admin::Ran(_))
            && after.as_ref().is_some_and(|a| Part::BLOCKERS.iter().any(|b| admin.contains(b) && a.has(*b)));
        for part in admin {
            let left = after.as_ref().map_or(true, |a| a.has(part));
            if left && blocker_left && !Part::BLOCKERS.contains(&part) {
                report.steps.push(Step { part, state: StepState::Kept, error: None });
                continue;
            }
            let error = match (&outcome, &after) {
                _ if !left => None,
                (Admin::Cancelled, _) => None,
                (Admin::Ran(errors), Some(a)) => errors
                    .iter()
                    .find(|(p, _)| *p == part)
                    .map(|(_, e)| e.clone())
                    .or_else(|| a.error(part))
                    .or_else(|| Some(STILL_ON.into())),
                (Admin::Failed(e), Some(a)) => a.error(part).or_else(|| Some(e.clone())),
                (_, None) => None,
            };
            let state = if left { StepState::Failed } else { StepState::Done };
            report.steps.push(Step { part, state, error });
        }
        if report.steps.iter().any(|s| s.state == StepState::Failed) {
            for part in Part::USER.into_iter().filter(|p| before.has(*p)) {
                report.steps.push(Step { part, state: StepState::Kept, error: None });
            }
            return report;
        }
    }

    // «Сайты во всех браузерах» и переменные прокси - пока мост работает.
    let first: Vec<Part> = Part::BEFORE_STOP.into_iter().filter(|p| before.has(*p)).collect();
    turn_off_all(host, &first, &mut report);
    let stop: Vec<Part> = Part::STOP.into_iter().filter(|p| before.has(*p)).collect();
    // Переменные остались на мосту: без него терминал и редактор кода
    // остались бы без сети. Мост, задачу и открытие при входе не трогаем,
    // отметки нет - программа работает дальше.
    if report.steps.iter().any(|s| s.part == Part::Env && s.state == StepState::Failed) {
        report.steps.extend(stop.into_iter().map(|part| Step { part, state: StepState::Kept, error: None }));
        return report;
    }

    // Отметка - до остановки моста: watchdog не должен поднять мост (и
    // заново поставить задачу) посреди отключения. В ней мост, задача и
    // открытие при входе - пока как оставшиеся: закроют программу до второй
    // записи - после перезапуска полоса скажет «не всё снято», а не
    // «ничего не меняет». Не сохранилась - отключение всё равно идёт (в
    // этом запуске программы отметка есть), окно скажет.
    report.off = true;
    let mut left = parts_in(&report, StepState::Failed);
    left.extend(stop.iter().copied());
    let mut saved = host.mark_off(&parts_in(&report, StepState::Done), &left);
    if !stop.is_empty() {
        turn_off_all(host, &stop, &mut report);
        // Итог - в отметку. Первая запись уже держит мост остановленным (и
        // честно считает его оставшимся), так что ошибка здесь важна, только
        // если не вышло и тогда.
        let again = host.mark_off(&parts_in(&report, StepState::Done), &parts_in(&report, StepState::Failed));
        if saved.is_err() {
            saved = again;
        }
    }
    report.error = saved.err();
    report
}

// ─── Отметка «отключено» ─────────────────────────────────────────

/// Файл отметки рядом с настройками.
const MARK_FILE: &str = "switched-off.json";

/// Отметка не сохранилась: текст для окна (подробности - в журнал).
const MARK_NOT_SAVED: &str =
    "Не удалось сохранить отметку «отключено». После перезапуска программы мост может запуститься снова";

/// Ответ `restore_state` и событие `restore:changed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RestoreState {
    pub off: bool,
    /// Когда отключили (мс эпохи).
    pub since: Option<i64>,
    /// Что снято (за все запуски «Вернуть как было»).
    pub removed: Vec<Part>,
    /// Что осталось включённым после последнего запуска.
    pub left: Vec<Part>,
    /// Есть ярлыки «<приложение> (proxy)» (только когда отключено).
    pub shortcuts: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    since: i64,
    #[serde(default)]
    removed: Vec<Part>,
    #[serde(default)]
    left: Vec<Part>,
}

/// Отметка «отключено»: файл и его копия в памяти. Путь задаётся один раз
/// при старте программы (`init`), в тестах - временный.
struct Store {
    path: Option<PathBuf>,
    mark: Option<Mark>,
}

impl Store {
    const fn empty() -> Self {
        Store { path: None, mark: None }
    }

    /// Прочитать отметку из файла (битый файл - не отметка).
    fn load(path: Option<PathBuf>) -> Self {
        let mark = path.as_deref().and_then(read_mark);
        Store { path, mark }
    }

    fn is_off(&self) -> bool {
        self.mark.is_some()
    }

    /// Отключено. Повторный запуск («снять остатки») сохраняет дату и
    /// дополняет список снятого; оставшееся - по последнему запуску.
    fn switch_off(&mut self, now: i64, removed: &[Part], left: &[Part]) -> Result<(), String> {
        let mut mark = self.mark.take().unwrap_or(Mark { since: now, removed: Vec::new(), left: Vec::new() });
        for part in removed {
            if !mark.removed.contains(part) {
                mark.removed.push(*part);
            }
        }
        mark.removed.retain(|p| !left.contains(p));
        mark.left = left.to_vec();
        let saved = match &self.path {
            Some(path) => write_mark(path, &mark),
            None => Err(MARK_NOT_SAVED.into()),
        };
        self.mark = Some(mark);
        saved
    }

    /// Мост запущен: отметки больше нет. true - она была.
    fn started(&mut self) -> bool {
        if self.mark.take().is_none() {
            return false;
        }
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(path);
        }
        true
    }

    fn state(&self) -> RestoreState {
        match &self.mark {
            Some(m) => RestoreState {
                off: true,
                since: Some(m.since),
                removed: m.removed.clone(),
                left: m.left.clone(),
                shortcuts: false,
            },
            None => RestoreState::default(),
        }
    }
}

static STORE: Mutex<Store> = Mutex::new(Store::empty());
static APP: OnceLock<AppHandle> = OnceLock::new();

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}

fn mark_path() -> Option<PathBuf> {
    crate::settings::data_dir().map(|d| d.join(MARK_FILE))
}

fn read_mark(path: &Path) -> Option<Mark> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write_mark(path: &Path, mark: &Mark) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(mark).unwrap_or_default())?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        tracing::warn!("отметка «отключено» не сохранилась: {e}");
        MARK_NOT_SAVED.to_string()
    })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Отключено ли сейчас (в памяти: дёшево для `restore_state` и проверок
/// при старте программы).
pub fn is_off() -> bool {
    store().is_off()
}

fn state() -> RestoreState {
    let mut state = store().state();
    if state.off {
        state.shortcuts = proxy_shortcuts();
        // Отметка помнит итог последнего отключения, а система могла
        // измениться и без нас: переменные включили в «Приложениях», задачу
        // поставила старая версия программы, программу закрыли посреди
        // отключения. Что видно дёшево - в оставшееся (только для показа, в
        // файл не пишется): полоса не скажет «ничего не меняет», когда это
        // неправда, а «Снять остатки» это снимет.
        for part in still_on() {
            if !state.left.contains(&part) {
                state.left.push(part);
                state.removed.retain(|p| *p != part);
            }
        }
    }
    state
}

/// Что из частей без прав сейчас включено (дешёвые признаки, без окна прав
/// и без перечитывания политик).
fn still_on() -> Vec<Part> {
    let settings = crate::settings::load();
    let mut on = Vec::new();
    // «Во всех браузерах» включили в «Сайтах», пока программа отключена
    // (режим «только в выбранных» после «Вернуть как было» остаётся, и выбор
    // «Во всех браузерах» сразу включает системную настройку): полоса не
    // должна говорить «ничего не меняет в системе».
    if settings.system_pac {
        on.push(Part::SystemPac);
    }
    if env_on_bridge() || settings.env_paused || settings.proxy_env_ours {
        on.push(Part::Env);
    }
    if APP.get().is_some_and(|app| crate::autostart::get(app).is_ok_and(|s| s.enabled)) {
        on.push(Part::Autostart);
    }
    if crate::shim::port_alive() {
        on.push(Part::Bridge);
    }
    if crate::tasks::is_registered() || legacy_autostart().is_some() {
        on.push(Part::Task);
    }
    on
}

fn emit() {
    if let Some(app) = APP.get() {
        let _ = app.emit("restore:changed", state());
    }
}

/// Поставить отметку: мост держится остановленным (как после «Остановить»).
fn set_off(removed: &[Part], left: &[Part]) -> Result<(), String> {
    let saved = {
        let mut store = store();
        if store.path.is_none() {
            store.path = mark_path();
        }
        store.switch_off(now_ms(), removed, left)
    };
    crate::shim::hold_stopped();
    emit();
    saved
}

/// Мост запускает человек (`shim::start`): программа снова включена.
/// Без отметки - ничего.
pub fn bridge_started() {
    let was_off = store().started();
    if !was_off {
        return;
    }
    tracing::info!("отметка «отключено» снята: мост запущен");
    emit();
}

/// При старте программы - до паузы моста и watchdog'а: отключённую не
/// включать обратно.
pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let off = {
        let mut store = store();
        *store = Store::load(mark_path());
        store.is_off()
    };
    if off {
        crate::shim::hold_stopped();
        tracing::info!("Clod Helper отключён кнопкой «Вернуть как было»: мост не поднимаем");
    }
}

// ─── Ярлыки «<приложение> (proxy)» ──────────────────────────────────────────

/// Папки, куда программа кладёт ярлыки: рабочий стол и меню «Пуск»
/// (macOS - «Программы» в домашней папке).
fn shortcut_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = crate::apps::desktop_dir().into_iter().collect();
    #[cfg(target_os = "windows")]
    out.extend(dirs::config_dir().map(|d| d.join("Microsoft\\Windows\\Start Menu\\Programs")));
    #[cfg(target_os = "macos")]
    out.extend(dirs::home_dir().map(|h| h.join("Applications")));
    // Linux: ярлыки меню - clod-helper-<id>.desktop, их ищет proxy_shortcuts.
    #[cfg(target_os = "linux")]
    out.extend(crate::linux::user_applications_dir());
    out
}

/// Есть ли в папке ярлык «<имя> (proxy).<расширение>».
fn has_proxy_shortcut(dir: &Path, ext: &str) -> bool {
    let suffix = format!(" (proxy).{ext}");
    std::fs::read_dir(dir)
        .map(|entries| entries.flatten().any(|e| e.file_name().to_string_lossy().ends_with(&suffix)))
        .unwrap_or(false)
}

/// Ярлыки «<приложение> (proxy)»: без программы и моста они не работают.
fn proxy_shortcuts() -> bool {
    shortcut_dirs().iter().any(|d| has_proxy_shortcut(d, crate::apps::SHORTCUT_EXT) || has_menu_shortcut(d))
}

/// Linux: ярлык в меню программ - clod-helper-<id>.desktop.
fn has_menu_shortcut(dir: &Path) -> bool {
    cfg!(target_os = "linux")
        && std::fs::read_dir(dir)
            .map(|entries| {
                entries.flatten().any(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    n.starts_with("clod-helper-") && n.ends_with(".desktop")
                })
            })
            .unwrap_or(false)
}

// ─── Настоящая система ───────────────────────────────────────────

/// Браузеры, которым программа ставит политику (домены управляемых настроек
/// macOS, они же ключи браузеров на Windows).
const BROWSERS: [&str; 5] = [
    "com.google.Chrome",
    "com.brave.Browser",
    "com.microsoft.Edge",
    "org.chromium.Chromium",
    crate::browser_policy::FIREFOX,
];

fn env_on_bridge() -> bool {
    let needle = format!("127.0.0.1:{}", crate::shim::LISTEN_PORT);
    crate::env_proxy::read().values.iter().any(|(_, v)| v.contains(&needle))
}

/// Прежний автозапуск моста (.vbs в папке «Автозагрузка»).
#[cfg(target_os = "windows")]
fn legacy_autostart() -> Option<PathBuf> {
    crate::shim::startup_vbs_path().filter(|p| p.exists())
}

#[cfg(not(target_os = "windows"))]
fn legacy_autostart() -> Option<PathBuf> {
    None
}

struct System {
    app: AppHandle,
}

impl Host for System {
    fn scan(&self) -> Found {
        let mut f = Found::default();
        f.note(Part::ClaudePolicy, crate::claude_policy::status().map(|s| s.managed));
        let guard = crate::leak_guard::status();
        let guard_telegram = guard
            .as_ref()
            .is_ok_and(|g| g.enabled && g.services.split(',').any(|s| s == "telegram"));
        f.note(Part::LeakGuard, guard.map(|g| g.enabled));
        let mut browser_error = None;
        for domain in BROWSERS {
            match crate::browser_policy::status(domain) {
                Ok(st) if !st.managed => {}
                other => {
                    f.browsers.push(domain.to_string());
                    if let Err(e) = other {
                        browser_error = Some(e);
                    }
                }
            }
        }
        if !f.browsers.is_empty() {
            f.note(Part::Browsers, browser_error.map_or(Ok(true), Err));
        }
        f.store_apps = crate::webview2_route::our_names();
        if !f.store_apps.is_empty() {
            f.note(Part::StoreApps, Ok(true));
        }
        f.note(Part::Killswitch, Ok(crate::firewall::status().active));
        let pac = crate::system_pac::status();
        f.note(Part::SystemPac, Ok(pac.supported && (pac.enabled || pac.active)));
        let settings = crate::settings::load();
        // proxy_env_ours: переменные ставили мы, даже если другая программа
        // стёрла HTTP(S)_PROXY, а наши NO_PROXY и NODE_USE_ENV_PROXY остались.
        f.note(Part::Env, Ok(env_on_bridge() || settings.env_paused || settings.proxy_env_ours));
        f.note(Part::Autostart, crate::autostart::get(&self.app).map(|s| s.enabled));
        f.note(Part::Bridge, Ok(crate::bridge_pause::active() || crate::shim::port_alive() || crate::shim::status().running));
        f.note(Part::Task, Ok(crate::tasks::is_registered() || legacy_autostart().is_some()));
        f.claude_running = crate::claude_desktop::running();
        f.telegram = guard_telegram || settings.telegram_prompted;
        f.shortcuts = proxy_shortcuts();
        f
    }

    fn admin(&self, plan: &AdminPlan) -> Admin {
        // Режим «Сайты только в выбранных браузерах» держится на их политиках:
        // какие браузеры выбраны - запомнить до снятия. Сам режим в настройках
        // остаётся, и «Включить» на «Готово» мастера («Включить снова»)
        // вернёт его с теми же браузерами.
        if plan.parts.contains(&Part::Browsers) && crate::settings::load().sites_scope_selected {
            let chosen: Vec<String> = BROWSERS
                .iter()
                .filter(|d| {
                    crate::browser_policy::status(d)
                        .is_ok_and(|st| st.configured && st.server == crate::browser_policy::PAC_SERVER)
                })
                .map(|d| d.to_string())
                .collect();
            if !chosen.is_empty() {
                let _ = crate::settings::set_sites_scope_saved(chosen);
            }
        }
        let outcome = admin_os(plan);
        if plan.parts.contains(&Part::Killswitch) && !crate::firewall::status().active {
            // Намерение в настройках - вслед за фактом.
            let _ = crate::settings::set_killswitch(false);
        }
        outcome
    }

    fn turn_off(&self, part: Part) -> Result<(), String> {
        match part {
            Part::SystemPac => crate::system_pac::disable().map(|_| ()),
            Part::Env => {
                if env_on_bridge() || crate::settings::load().proxy_env_ours {
                    crate::env_proxy::clear()?;
                }
                // Прокси в настройках VS Code от старых версий - молча, как
                // при обычном выключении переменных.
                let _ = crate::vscode_config::disable();
                // Сняты «Остановить мост» - не возвращать их при запуске.
                if crate::settings::load().env_paused {
                    crate::settings::set_env_paused(false)?;
                }
                Ok(())
            }
            Part::Autostart => crate::autostart::set(&self.app, false).map(|_| ()),
            Part::Bridge => {
                // Таймер паузы иначе запустил бы мост сам.
                crate::bridge_pause::clear();
                crate::shim::stop().map(|_| ())
            }
            Part::Task => {
                crate::tasks::unregister();
                if let Some(vbs) = legacy_autostart() {
                    std::fs::remove_file(&vbs).map_err(|e| {
                        tracing::warn!("вернуть как было: не удалён {}: {e}", vbs.display());
                        "Не удалось удалить прежний файл автозапуска моста из папки «Автозагрузка»".to_string()
                    })?;
                }
                Ok(())
            }
            Part::ClaudePolicy | Part::LeakGuard | Part::Browsers | Part::StoreApps | Part::Killswitch => Ok(()),
        }
    }

    fn mark_off(&self, removed: &[Part], left: &[Part]) -> Result<(), String> {
        set_off(removed, left)
    }
}

/// Linux: прав администратора не нужно - из «админских» частей на Linux
/// есть только отметка подключения Claude (claude_policy), она снимается
/// обычным выключением. Защиты от утечек, killswitch и политик браузеров
/// там нет - снимать нечего.
#[cfg(target_os = "linux")]
fn admin_os(plan: &AdminPlan) -> Admin {
    let mut errors = Vec::new();
    for part in &plan.parts {
        if *part == Part::ClaudePolicy {
            if let Err(e) = crate::claude_policy::disable() {
                errors.push((Part::ClaudePolicy, e));
            }
        }
    }
    Admin::Ran(errors)
}

/// Windows: одно окно UAC - программа запускает сама себя (elevate.rs), и
/// там каждая часть снимается своей обычной операцией выключения.
#[cfg(target_os = "windows")]
fn admin_os(plan: &AdminPlan) -> Admin {
    let has = |p: Part| plan.parts.contains(&p);
    let request = crate::elevate::Request::Restore {
        claude_policy: has(Part::ClaudePolicy),
        leak_guard: has(Part::LeakGuard),
        browsers: if has(Part::Browsers) { plan.browsers.clone() } else { Vec::new() },
        killswitch: has(Part::Killswitch),
        store_apps: if has(Part::StoreApps) { plan.store_apps.clone() } else { Vec::new() },
    };
    match crate::elevate::run("restore", &request) {
        Err(e) => Admin::Failed(e),
        Ok(o) if o.cancelled => Admin::Cancelled,
        Ok(o) => match o.result.as_deref().map(parse_elevated) {
            Some(Ok(errors)) => Admin::Ran(errors),
            Some(Err(e)) => Admin::Failed(e),
            None => Admin::Failed(format!("Не удалось выполнить с правами администратора ({})", o.detail)),
        },
    }
}

/// Итог elevated-процесса: `{"ok":true,"status":{"claude_policy":null,…}}`,
/// у части - null или текст ошибки.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_elevated(payload: &str) -> Result<Vec<(Part, String)>, String> {
    let v: serde_json::Value = serde_json::from_str(payload.trim()).map_err(|e| {
        tracing::warn!("вернуть как было: итог операции с правами не разобран: {e}");
        "Операция не вернула итог. Нажмите «Отключить» ещё раз: программа проверит, что снято".to_string()
    })?;
    if v["ok"] != true {
        return Err(v["error"].as_str().unwrap_or("Не удалось выполнить с правами администратора").to_string());
    }
    let mut out = Vec::new();
    if let Some(map) = v["status"].as_object() {
        for (name, error) in map {
            if let (Some(part), Some(e)) = (Part::from_name(name), error.as_str()) {
                out.push((part, e.to_string()));
            }
        }
    }
    Ok(out)
}

/// macOS: одно окно пароля. Каждая часть - тот же вызов скрипта, что делает
/// её обычное выключение (`… | /bin/sh -s -- Disable`); строки итога
/// помечены именем части.
#[cfg(target_os = "macos")]
fn admin_os(plan: &AdminPlan) -> Admin {
    let apple = format!(
        "do shell script \"{}\" with prompt \"Clod Helper снимает свои настройки и возвращает всё как было.\" with administrator privileges",
        mac::shell(plan)
    );
    let out = match std::process::Command::new("/usr/bin/osascript").args(["-e", &apple]).output() {
        Ok(out) => out,
        Err(e) => return Admin::Failed(format!("Не удалось запросить права администратора: {e}")),
    };
    if String::from_utf8_lossy(&out.stderr).contains("-128") {
        return Admin::Cancelled;
    }
    if !out.status.success() {
        return Admin::Failed(format!(
            "Не удалось выполнить с правами администратора: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Admin::Ran(mac::parse(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(any(target_os = "macos", test))]
mod mac {
    use super::{AdminPlan, Part, BROWSERS};
    use base64::Engine;

    const POLICY: &str = include_str!("../resources/claude-proxy-policy.sh");
    const GUARD: &str = include_str!("../resources/leak-guard.sh");
    const BROWSER: &str = include_str!("../resources/browser-proxy-policy.sh");

    /// Команда для root. Внутри строки AppleScript - без двойных кавычек;
    /// домены - только из своего списка. Всегда `exit 0`: osascript теряет
    /// вывод команды, завершившейся с ошибкой.
    pub(super) fn shell(plan: &AdminPlan) -> String {
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        let disable = |tag: &str, script: &str, arg: &str| {
            format!("/usr/bin/printf '{tag} '; /bin/echo {} | /usr/bin/base64 -D | /bin/sh -s -- Disable{arg}; /bin/echo; ", b64(script))
        };
        // Порядок - как `Part::ADMIN`: сначала защита, потом политики.
        let mut shell = String::new();
        if plan.parts.contains(&Part::LeakGuard) {
            shell.push_str(&disable(Part::LeakGuard.name(), GUARD, ""));
        }
        if plan.parts.contains(&Part::ClaudePolicy) {
            shell.push_str(&disable(Part::ClaudePolicy.name(), POLICY, ""));
        }
        if plan.parts.contains(&Part::Browsers) {
            for domain in plan.browsers.iter().filter(|d| BROWSERS.contains(&d.as_str())) {
                shell.push_str(&disable(Part::Browsers.name(), BROWSER, &format!(" {domain}")));
            }
        }
        shell.push_str("exit 0");
        shell
    }

    /// Строки «<часть> {json}»; do shell script меняет переводы строк на \r.
    /// Строка без метки относится к последней метке (скрипт мог что-то
    /// напечатать до своего итога).
    pub(super) fn parse(stdout: &str) -> Vec<(Part, String)> {
        let mut out: Vec<(Part, String)> = Vec::new();
        let mut current = None;
        for line in stdout.split(['\r', '\n']) {
            let line = line.trim();
            let tagged = line.split_once(' ').and_then(|(tag, rest)| Some((Part::from_name(tag)?, rest)));
            let (part, json) = match tagged {
                Some((part, rest)) => {
                    current = Some(part);
                    (part, rest)
                }
                None => match current {
                    Some(part) => (part, line),
                    None => continue,
                },
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(json.trim()) else { continue };
            if v["ok"] == true {
                continue;
            }
            let error = v["error"].as_str().unwrap_or("ошибка").to_string();
            match out.iter_mut().find(|(p, _)| *p == part) {
                Some((_, e)) if !e.contains(&error) => e.push_str(&format!("; {error}")),
                Some(_) => {}
                None => out.push((part, error)),
            }
        }
        out
    }
}

// ─── Команды ─────────────────────────────────────────────────────

/// Отключено ли (для полосы в окне и раздела «Настройки»). В пуле потоков:
/// пока отключено, ищутся ярлыки «(proxy)» на диске.
#[tauri::command(async)]
pub fn restore_state() -> RestoreState {
    state()
}

/// «Отключить и вернуть как было». Окно UAC (macOS - пароль), если
/// включено то, что требует прав.
#[tauri::command]
pub async fn restore_run(app: AppHandle) -> Result<Report, String> {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("Отключение уже идёт".into());
    }
    let running = Running;
    // Пока идёт отключение, тихая установка обновления ждёт.
    let busy = crate::auto_update::busy_guard();
    let report = tokio::task::spawn_blocking(move || {
        let _busy = busy;
        run(&System { app })
    })
    .await
    .map_err(|e| format!("Внутренняя ошибка: {e}"))?;
    drop(running);
    tracing::info!(
        "вернуть как было: off={} cancelled={} шаги={:?}",
        report.off,
        report.cancelled,
        report.steps.iter().map(|s| (s.part.name(), s.state)).collect::<Vec<_>>()
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Подменная система: что включено, что делают выключения и окно прав.
    #[derive(Default)]
    struct Fake {
        on: RefCell<Vec<Part>>,
        browsers: Vec<String>,
        store_apps: Vec<String>,
        /// Ошибки чтения состояния (часть считается включённой).
        read_errors: Vec<(Part, String)>,
        /// Что ответит окно прав.
        admin: Option<Admin>,
        /// Части, которые окно прав не сняло.
        admin_keeps: Vec<Part>,
        /// Ошибки выключения без прав.
        off_errors: Vec<(Part, String)>,
        /// Выключение «прошло», а часть осталась.
        sticky: Vec<Part>,
        mark_error: Option<String>,
        log: RefCell<Vec<String>>,
        plans: RefCell<Vec<AdminPlan>>,
        /// Что записано в отметку: (снято, осталось) на каждую запись.
        marks: RefCell<Vec<(Vec<Part>, Vec<Part>)>>,
    }

    impl Fake {
        fn with(on: &[Part]) -> Self {
            Fake { on: RefCell::new(on.to_vec()), ..Default::default() }
        }
        fn log(&self) -> Vec<String> {
            self.log.borrow().clone()
        }
    }

    impl Host for Fake {
        fn scan(&self) -> Found {
            self.log.borrow_mut().push("scan".into());
            let mut f = Found {
                browsers: self.browsers.clone(),
                store_apps: self.store_apps.clone(),
                claude_running: true,
                ..Default::default()
            };
            for p in self.on.borrow().iter() {
                f.note(*p, Ok(true));
            }
            for (p, e) in &self.read_errors {
                if self.on.borrow().contains(p) {
                    f.errors.push((*p, e.clone()));
                }
            }
            f
        }
        fn admin(&self, plan: &AdminPlan) -> Admin {
            self.log.borrow_mut().push("admin".into());
            self.plans.borrow_mut().push(plan.clone());
            let outcome = self.admin.clone().unwrap_or(Admin::Ran(Vec::new()));
            if matches!(outcome, Admin::Ran(_)) {
                self.on.borrow_mut().retain(|p| !plan.parts.contains(p) || self.admin_keeps.contains(p));
            }
            outcome
        }
        fn turn_off(&self, part: Part) -> Result<(), String> {
            self.log.borrow_mut().push(format!("off:{}", part.name()));
            if let Some((_, e)) = self.off_errors.iter().find(|(p, _)| *p == part) {
                return Err(e.clone());
            }
            if !self.sticky.contains(&part) {
                self.on.borrow_mut().retain(|p| *p != part);
            }
            Ok(())
        }
        fn mark_off(&self, removed: &[Part], left: &[Part]) -> Result<(), String> {
            self.log.borrow_mut().push("mark".into());
            self.marks.borrow_mut().push((removed.to_vec(), left.to_vec()));
            self.mark_error.clone().map_or(Ok(()), Err)
        }
    }

    const ALL: [Part; 10] = [
        Part::LeakGuard,
        Part::Killswitch,
        Part::ClaudePolicy,
        Part::Browsers,
        Part::StoreApps,
        Part::SystemPac,
        Part::Env,
        Part::Autostart,
        Part::Bridge,
        Part::Task,
    ];

    fn states(r: &Report) -> Vec<(Part, StepState)> {
        r.steps.iter().map(|s| (s.part, s.state)).collect()
    }

    #[test]
    fn everything_off_admin_first_one_window_then_the_rest_in_order() {
        let mut fake = Fake::with(&ALL);
        fake.browsers = vec!["com.google.Chrome".into()];
        fake.store_apps = vec!["5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into()];
        let r = run(&fake);
        assert!(r.off && !r.cancelled && r.error.is_none());
        assert!(r.steps.iter().all(|s| s.state == StepState::Done && s.error.is_none()), "{r:?}");
        assert_eq!(r.steps.iter().map(|s| s.part).collect::<Vec<_>>(), ALL);
        assert_eq!(
            fake.log(),
            [
                "scan", "admin", "scan", "off:system_pac", "off:env", "scan", "mark", "off:autostart", "off:bridge",
                "off:task", "scan", "mark"
            ],
            "одно окно прав, переменные проверены до отметки, отметка до остановки моста, мост - до задачи"
        );
        let plans = fake.plans.borrow();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].parts, Part::ADMIN);
        assert_eq!(plans[0].browsers, ["com.google.Chrome"]);
        assert_eq!(plans[0].store_apps, ["5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"], "настройка WhatsApp - в том же окне");
        assert!(r.claude_running);
        let marks = fake.marks.borrow();
        assert_eq!(
            marks[0].0,
            [Part::LeakGuard, Part::Killswitch, Part::ClaudePolicy, Part::Browsers, Part::StoreApps, Part::SystemPac, Part::Env]
        );
        assert_eq!(
            marks[0].1,
            [Part::Autostart, Part::Bridge, Part::Task],
            "до остановки моста он, задача и открытие при входе в отметке - как оставшиеся"
        );
        assert_eq!(marks.last().unwrap(), &(ALL.to_vec(), Vec::new()), "в отметке итог: снято всё");
    }

    #[test]
    fn refused_window_changes_nothing_and_keeps_the_bridge() {
        let mut fake = Fake::with(&[Part::ClaudePolicy, Part::LeakGuard, Part::Env, Part::Bridge, Part::Task]);
        fake.admin = Some(Admin::Cancelled);
        let r = run(&fake);
        assert!(r.cancelled && !r.off);
        assert_eq!(
            states(&r),
            [
                (Part::LeakGuard, StepState::Failed),
                (Part::ClaudePolicy, StepState::Failed),
                (Part::Env, StepState::Kept),
                (Part::Bridge, StepState::Kept),
                (Part::Task, StepState::Kept),
            ]
        );
        assert!(r.steps.iter().all(|s| s.error.is_none()));
        assert_eq!(fake.log(), ["scan", "admin"], "без отметки и без единого выключения");
    }

    #[test]
    fn part_left_after_the_window_blocks_the_rest_with_its_reason() {
        // Защита не снялась - окно не трогает политику Claude (admin_steps):
        // она оставлена, а не «не вышло», мост работает дальше.
        let mut fake = Fake::with(&[Part::ClaudePolicy, Part::LeakGuard, Part::Bridge]);
        fake.admin = Some(Admin::Ran(vec![
            (Part::LeakGuard, "Не удалось снять правила брандмауэра.".into()),
            (Part::ClaudePolicy, KEPT_BEHIND_BLOCKER.into()),
        ]));
        fake.admin_keeps = vec![Part::LeakGuard, Part::ClaudePolicy];
        let r = run(&fake);
        assert!(!r.cancelled && !r.off);
        assert_eq!(
            states(&r),
            [
                (Part::LeakGuard, StepState::Failed),
                (Part::ClaudePolicy, StepState::Kept),
                (Part::Bridge, StepState::Kept),
            ]
        );
        assert_eq!(r.steps[0].error.as_deref(), Some("Не удалось снять правила брандмауэра."));
        assert_eq!(r.steps[1].error, None);
        assert!(!fake.log().contains(&"mark".to_string()));

        // Политика всё же снялась (macOS: скрипты не ждут друг друга) - так и
        // сказано, остальное всё равно стоит.
        let mut fake = Fake::with(&[Part::ClaudePolicy, Part::LeakGuard, Part::Bridge]);
        fake.admin = Some(Admin::Ran(vec![(Part::LeakGuard, "x".into())]));
        fake.admin_keeps = vec![Part::LeakGuard];
        let r = run(&fake);
        assert!(!r.off);
        assert_eq!(
            states(&r),
            [(Part::LeakGuard, StepState::Failed), (Part::ClaudePolicy, StepState::Done), (Part::Bridge, StepState::Kept)]
        );
    }

    #[test]
    fn one_window_removes_blockers_first_and_keeps_policies_behind_them() {
        let all = [Part::ClaudePolicy, Part::Browsers, Part::LeakGuard, Part::Killswitch];
        let mut calls = Vec::new();
        let steps = admin_steps(&all, |p| {
            calls.push(p);
            Ok(())
        });
        assert_eq!(calls, [Part::LeakGuard, Part::Killswitch, Part::ClaudePolicy, Part::Browsers]);
        assert!(steps.iter().all(|(_, e)| e.is_none()));

        // Защита не снялась: политики не трогаются, по ним - почему.
        let mut calls = Vec::new();
        let steps = admin_steps(&all, |p| {
            calls.push(p);
            if p == Part::LeakGuard { Err("брандмауэр".into()) } else { Ok(()) }
        });
        assert_eq!(calls, [Part::LeakGuard, Part::Killswitch], "старую блокировку всё равно снимаем");
        assert_eq!(
            steps,
            [
                (Part::LeakGuard, Some("брандмауэр".to_string())),
                (Part::Killswitch, None),
                (Part::ClaudePolicy, Some(KEPT_BEHIND_BLOCKER.to_string())),
                (Part::Browsers, Some(KEPT_BEHIND_BLOCKER.to_string())),
            ]
        );

        // Старая блокировка не снялась - то же. Без блокировок - сразу политики.
        let steps = admin_steps(&[Part::Killswitch, Part::ClaudePolicy], |p| {
            if p == Part::Killswitch { Err("x".into()) } else { Ok(()) }
        });
        assert_eq!(steps[1], (Part::ClaudePolicy, Some(KEPT_BEHIND_BLOCKER.to_string())));
        let mut calls = Vec::new();
        admin_steps(&[Part::Browsers, Part::ClaudePolicy], |p| {
            calls.push(p);
            Ok(())
        });
        assert_eq!(calls, [Part::ClaudePolicy, Part::Browsers]);
    }

    #[test]
    fn window_that_did_not_start_reports_its_error_or_the_read_error() {
        let mut fake = Fake::with(&[Part::ClaudePolicy, Part::LeakGuard]);
        fake.admin = Some(Admin::Failed("Не удалось запросить права администратора: нет файла".into()));
        fake.read_errors = vec![(Part::ClaudePolicy, "Запись владения политикой Claude повреждена".into())];
        let r = run(&fake);
        assert!(!r.off && !r.cancelled);
        assert_eq!(states(&r), [(Part::LeakGuard, StepState::Failed), (Part::ClaudePolicy, StepState::Failed)]);
        assert_eq!(r.steps[0].error.as_deref(), Some("Не удалось запросить права администратора: нет файла"));
        assert_eq!(r.steps[1].error.as_deref(), Some("Запись владения политикой Claude повреждена"));

        // Окно отработало без ошибки, а часть осталась - общий текст.
        let mut fake = Fake::with(&[Part::LeakGuard]);
        fake.admin_keeps = vec![Part::LeakGuard];
        let r = run(&fake);
        assert_eq!(r.steps[0].error.as_deref(), Some(STILL_ON));
    }

    #[test]
    fn without_admin_parts_there_is_no_window() {
        let fake = Fake::with(&[Part::Env, Part::Bridge, Part::Task]);
        let r = run(&fake);
        assert!(r.off);
        assert_eq!(fake.log(), ["scan", "off:env", "scan", "mark", "off:bridge", "off:task", "scan", "mark"]);
        assert!(fake.plans.borrow().is_empty());
    }

    #[test]
    fn proxy_variables_left_keep_the_bridge_running() {
        // Не снялись с ошибкой или «снялись», а остались - одно и то же:
        // терминал смотрит на мост, останавливать его нельзя.
        for sticky in [false, true] {
            let mut fake = Fake::with(&[Part::SystemPac, Part::Env, Part::Autostart, Part::Bridge, Part::Task]);
            if sticky {
                fake.sticky = vec![Part::Env];
            } else {
                fake.off_errors = vec![(Part::Env, "Нет доступа к переменным среды".into())];
            }
            let r = run(&fake);
            assert!(!r.off && !r.cancelled && r.error.is_none(), "{r:?}");
            assert_eq!(
                states(&r),
                [
                    (Part::SystemPac, StepState::Done),
                    (Part::Env, StepState::Failed),
                    (Part::Autostart, StepState::Kept),
                    (Part::Bridge, StepState::Kept),
                    (Part::Task, StepState::Kept),
                ]
            );
            let reason = if sticky { STILL_ON } else { "Нет доступа к переменным среды" };
            assert_eq!(r.steps[1].error.as_deref(), Some(reason));
            assert_eq!(fake.log(), ["scan", "off:system_pac", "off:env", "scan"], "без отметки, мост и задача не тронуты");
        }
    }

    #[test]
    fn after_the_variables_parts_fail_one_by_one_without_stopping_the_rest() {
        let mut fake = Fake::with(&[Part::SystemPac, Part::Env, Part::Bridge, Part::Task]);
        fake.off_errors = vec![(Part::SystemPac, "Не удалось вернуть прежние настройки прокси".into())];
        fake.sticky = vec![Part::Task];
        let r = run(&fake);
        assert!(r.off, "отключено: мост остановлен, осталось - в списке");
        assert_eq!(
            states(&r),
            [
                (Part::SystemPac, StepState::Failed),
                (Part::Env, StepState::Done),
                (Part::Bridge, StepState::Done),
                (Part::Task, StepState::Failed),
            ]
        );
        assert_eq!(r.steps[0].error.as_deref(), Some("Не удалось вернуть прежние настройки прокси"));
        assert_eq!(r.steps[3].error.as_deref(), Some(STILL_ON), "выключение «прошло», а задача на месте");
        assert_eq!(
            *fake.marks.borrow(),
            [
                (vec![Part::Env], vec![Part::SystemPac, Part::Bridge, Part::Task]),
                (vec![Part::Env, Part::Bridge], vec![Part::SystemPac, Part::Task]),
            ],
            "в отметке - что осталось: полоса и «Настройки» скажут после перезапуска"
        );
    }

    #[test]
    fn nothing_on_just_marks_off() {
        let fake = Fake::with(&[]);
        let r = run(&fake);
        assert!(r.off && r.steps.is_empty());
        assert_eq!(fake.log(), ["scan", "mark"]);

        let mut fake = Fake::with(&[Part::Bridge]);
        fake.mark_error = Some(MARK_NOT_SAVED.into());
        let r = run(&fake);
        assert!(r.off, "в этом запуске отключено");
        assert_eq!(r.error.as_deref(), Some(MARK_NOT_SAVED));
        assert!(!MARK_NOT_SAVED.contains("os error"));
        assert_eq!(states(&r), [(Part::Bridge, StepState::Done)], "мост всё равно остановлен");
    }

    #[test]
    fn report_uses_the_names_the_window_knows() {
        let r = Report {
            steps: vec![Step { part: Part::ClaudePolicy, state: StepState::Kept, error: None }],
            ..Default::default()
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["steps"][0]["part"], "claude_policy");
        assert_eq!(v["steps"][0]["state"], "kept");
        for p in ALL {
            assert_eq!(serde_json::to_value(p).unwrap(), p.name());
            assert_eq!(Part::from_name(p.name()), Some(p));
        }
        assert_eq!(Part::from_name("evil"), None);
    }

    /// Своя временная папка на тест (тесты идут параллельно).
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("clod-helper-restore-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn mark_file_round_trip() {
        let dir = temp_dir("round-trip");
        let path = dir.join(MARK_FILE);
        assert_eq!(read_mark(&path), None);
        let mark = Mark { since: 42, removed: vec![Part::SystemPac], left: vec![Part::Task] };
        write_mark(&path, &mark).unwrap();
        assert_eq!(read_mark(&path), Some(mark));
        std::fs::write(&path, r#"{"since":7}"#).unwrap();
        assert_eq!(
            read_mark(&path),
            Some(Mark { since: 7, removed: Vec::new(), left: Vec::new() }),
            "отметка без списков тоже отметка"
        );
        std::fs::write(&path, "{broken").unwrap();
        assert_eq!(read_mark(&path), None, "битый файл - не отметка");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mark_on_disk_means_off_and_bridge_start_removes_it() {
        let dir = temp_dir("started");
        let path = dir.join(MARK_FILE);
        write_mark(&path, &Mark { since: 42, removed: vec![Part::Env], left: vec![Part::Task] }).unwrap();

        // Запуск программы: отметка из файла - отключено (init держит мост).
        let mut store = Store::load(Some(path.clone()));
        assert!(store.is_off());
        assert_eq!(
            store.state(),
            RestoreState {
                off: true,
                since: Some(42),
                removed: vec![Part::Env],
                left: vec![Part::Task],
                shortcuts: false
            }
        );

        // Мост запустили - отметки нет ни в памяти, ни на диске.
        assert!(store.started());
        assert!(!store.is_off() && !path.exists());
        assert_eq!(store.state(), RestoreState::default());
        assert!(!Store::load(Some(path.clone())).is_off(), "и после следующего запуска программы");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_mark_bridge_start_changes_nothing() {
        let dir = temp_dir("no-mark");
        let path = dir.join(MARK_FILE);
        let mut store = Store::load(Some(path.clone()));
        assert!(!store.is_off());
        assert!(!store.started());
        assert!(!dir.exists(), "ни файла, ни папки");
        assert!(!Store::empty().is_off());
    }

    #[test]
    fn switching_off_again_keeps_the_date_and_adds_what_was_removed() {
        let dir = temp_dir("again");
        let path = dir.join(MARK_FILE);
        let mut store = Store::load(Some(path.clone()));
        store.switch_off(100, &[Part::ClaudePolicy, Part::Env], &[Part::Task]).unwrap();
        assert_eq!(
            read_mark(&path),
            Some(Mark { since: 100, removed: vec![Part::ClaudePolicy, Part::Env], left: vec![Part::Task] })
        );

        // «Проверить и снять остатки»: задача снялась.
        store.switch_off(200, &[Part::Task], &[]).unwrap();
        let mark = read_mark(&path).unwrap();
        assert_eq!(mark, Mark { since: 100, removed: vec![Part::ClaudePolicy, Part::Env, Part::Task], left: Vec::new() });

        // Что-то включили снова и оно не снялось - уже не «снято».
        store.switch_off(300, &[], &[Part::Env]).unwrap();
        let mark = read_mark(&path).unwrap();
        assert_eq!(mark.removed, [Part::ClaudePolicy, Part::Task]);
        assert_eq!(mark.left, [Part::Env]);
        let _ = std::fs::remove_dir_all(&dir);

        // Папки настроек нет: в этом запуске отключено, а окно скажет про отметку.
        let mut store = Store::empty();
        assert_eq!(store.switch_off(1, &[], &[]), Err(MARK_NOT_SAVED.to_string()));
        assert!(store.is_off());
    }

    #[test]
    fn state_uses_the_names_the_window_knows() {
        let state = RestoreState { off: true, since: Some(1), removed: vec![Part::SystemPac], left: vec![Part::Task], shortcuts: true };
        let v = serde_json::to_value(&state).unwrap();
        assert_eq!(v["removed"][0], "system_pac");
        assert_eq!(v["left"][0], "task");
        assert_eq!(v["shortcuts"], true);
    }

    #[test]
    fn proxy_shortcuts_are_found_by_name() {
        let dir = temp_dir("shortcuts");
        assert!(!has_proxy_shortcut(&dir, "lnk"), "нет папки - нет ярлыков");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Claude.lnk"), "").unwrap();
        std::fs::write(dir.join("Telegram (proxy).app"), "").unwrap();
        assert!(!has_proxy_shortcut(&dir, "lnk"));
        std::fs::write(dir.join("Codex (proxy).lnk"), "").unwrap();
        assert!(has_proxy_shortcut(&dir, "lnk"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn elevated_result_per_part() {
        let ok = r#"{"ok":true,"status":{"claude_policy":null,"leak_guard":"Не удалось снять правила брандмауэра.","unknown":"x"},"error":null}"#;
        assert_eq!(parse_elevated(ok).unwrap(), [(Part::LeakGuard, "Не удалось снять правила брандмауэра.".to_string())]);
        assert!(parse_elevated(r#"{"ok":true,"status":{},"error":null}"#).unwrap().is_empty());
        assert_eq!(
            parse_elevated(r#"{"ok":false,"status":null,"error":"Нужны права администратора."}"#).unwrap_err(),
            "Нужны права администратора."
        );
        let broken = parse_elevated("not json").unwrap_err();
        assert!(broken.starts_with("Операция не вернула итог"), "{broken}");
        assert!(!broken.is_ascii() && !broken.contains("line"), "без английского текста разбора: {broken}");
    }

    #[test]
    fn mac_shell_disables_each_part_in_one_command() {
        let plan = AdminPlan {
            parts: vec![Part::ClaudePolicy, Part::LeakGuard, Part::Browsers],
            browsers: vec!["com.google.Chrome".into(), "evil; rm -rf /".into(), "com.brave.Browser".into()],
            store_apps: Vec::new(),
        };
        let shell = mac::shell(&plan);
        assert!(!shell.contains('"'), "команда живёт внутри строки AppleScript");
        assert!(shell.ends_with("exit 0"));
        assert_eq!(shell.matches("/bin/sh -s -- Disable").count(), 4, "{shell}");
        assert!(shell.contains("Disable com.google.Chrome;") && shell.contains("Disable com.brave.Browser;"));
        assert!(!shell.contains("evil"), "чужой домен не попадает в команду");
        for tag in ["'claude_policy '", "'leak_guard '", "'browsers '"] {
            assert!(shell.contains(tag), "{tag}");
        }
        let at = |tag: &str| shell.find(tag).unwrap();
        assert!(at("'leak_guard '") < at("'claude_policy '"), "сначала защита, потом политика");
        assert!(at("'claude_policy '") < at("'browsers '"));
        let only_guard = mac::shell(&AdminPlan { parts: vec![Part::LeakGuard], browsers: Vec::new(), store_apps: Vec::new() });
        assert_eq!(only_guard.matches("Disable").count(), 1);
    }

    #[test]
    fn mac_output_lines_give_errors_per_part() {
        let out = "junk {\"ok\":false,\"error\":\"x\"}\rclaude_policy {\"ok\":true,\"status\":{},\"error\":null}\r\rleak_guard launchctl: not loaded\r{\"ok\":false,\"status\":null,\"error\":\"Нужны права администратора.\"}\rbrowsers {\"ok\":false,\"error\":\"A\"}\nbrowsers {\"ok\":false,\"error\":\"B\"}\rbrowsers {\"ok\":false,\"error\":\"A\"}\rjunk";
        assert_eq!(
            mac::parse(out),
            [(Part::LeakGuard, "Нужны права администратора.".to_string()), (Part::Browsers, "A; B".to_string())]
        );
    }

    /// Разовые дела при старте программы, которые сами что-то включают в
    /// системе (задача и мост, переменные прокси, автозапуск), в lib.rs стоят
    /// под проверкой отметки: отключённую программу включает только человек.
    #[test]
    fn startup_switch_ons_wait_for_the_person_when_off() {
        let lib = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs");
        let text = std::fs::read_to_string(lib).unwrap().replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let indent = |l: &str| l.len() - l.trim_start().len();
        for job in [
            "tasks::migrate_from_startup_vbs",
            "commands::auto_update_bridge",
            "env_proxy::migrate_legacy_agent",
            "env_proxy::ensure_node_flag",
            "autostart::migrate_legacy",
        ] {
            let at = lines.iter().position(|l| l.contains(job)).unwrap_or_else(|| panic!("{job}: нет в lib.rs"));
            // Блоки, внутри которых стоит вызов, - снизу вверх.
            let mut level = indent(lines[at]);
            let guarded = lines[..at].iter().rev().any(|l| {
                if l.trim().is_empty() || indent(l) >= level || !l.trim_end().ends_with('{') {
                    return false;
                }
                level = indent(l);
                l.contains("restore::is_off()")
            });
            assert!(guarded, "{job}: в lib.rs без проверки restore::is_off()");
        }
    }

    /// Linux: политик браузеров нет (policy_domain всегда None).
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn browsers_are_the_ones_policies_know() {
        for app in ["Google Chrome.app", "brave.exe", "msedge.exe", "Chromium.app", "Firefox.app", "firefox.exe"] {
            let domain = crate::browser_policy::policy_domain(app).unwrap();
            assert!(BROWSERS.contains(&domain), "{domain}");
        }
    }
}
