//! Персистентные настройки Clod Helper в `%APPDATA%\Clod Helper\settings.json`.
//!
//! Зачем: после установки шим запоминает прокси в .vbs (в Startup-папке), но
//! сам Dashboard должен знать его чтобы показывать в UI и предлагать смену.
//! Также хранится флаг autostart-окна (отдельно от autostart-шима).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::apps::AppProfile;

/// Все мутации настроек - под одной блокировкой: tauri-команды конкурентны,
/// а load-modify-save без неё теряет чужие изменения (второй писатель молча
/// откатывает, например, только что сохранённый пул прокси).
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

/// Прочитать-изменить-записать под общей блокировкой. Если файл настроек есть,
/// но не читается или не разбирается, запись отменяется: иначе настройки по
/// умолчанию затёрли бы прокси человека. Нет файла - не ошибка.
pub fn with_settings<F>(f: F) -> Result<Settings, String>
where
    F: FnOnce(&mut Settings) -> Result<(), String>,
{
    with_settings_mode(false, f)
}

/// Для фоновых записей без действия человека (телеметрия, рассылки): при
/// любой ошибке чтения файла запись отменяется, битый файл не трогаем.
pub fn with_settings_strict<F>(f: F) -> Result<Settings, String>
where
    F: FnOnce(&mut Settings) -> Result<(), String>,
{
    with_settings_mode(true, f)
}

fn with_settings_mode<F>(strict: bool, f: F) -> Result<Settings, String>
where
    F: FnOnce(&mut Settings) -> Result<(), String>,
{
    let _g = SETTINGS_LOCK
        .lock()
        .map_err(|_| "settings lock poisoned".to_string())?;
    let path = settings_path()?;
    // Что сейчас в файле - как значение JSON: порядок ключей (HashMap) и
    // отступы не важны. Нет файла или он битый - None, тогда пишем всегда.
    let before = fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let mut s = if strict { load_checked()? } else { load_recovering(&path)? };
    f(&mut s)?;
    // Ничего не поменялось - файл не переписываем. Фоновые проверки
    // (обновления, рассылки, телеметрия) зовут with_settings каждые
    // несколько минут, и каждый раз файл менялся, а за ним сбрасывался
    // кэш пула в мониторе (метка файла).
    if !unchanged(before.as_ref(), &s) {
        save(&s)?;
    }
    Ok(s)
}

/// Записанное в файл совпало бы с тем, что там уже лежит.
fn unchanged(before: Option<&serde_json::Value>, s: &Settings) -> bool {
    match (before, serde_json::to_value(s)) {
        (Some(b), Ok(after)) => *b == after,
        _ => false,
    }
}

const SETTINGS_FILE: &str = "settings.json";
const APP_DIR: &str = "Clod Helper";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    /// URL купленного upstream-прокси `http://login:pass@ip:port`.
    /// Хранится в открытом виде - это локальный файл пользователя.
    #[serde(default)]
    pub proxy_url: Option<String>,
    /// Запускать Dashboard в трее при логине Windows.
    #[serde(default)]
    pub autostart_dashboard: bool,
    /// Профили приложений (какие проксируем). Сеются пресетами при первом
    /// запуске; пользователь включает/выключает и добавляет свои.
    #[serde(default)]
    pub app_profiles: Vec<AppProfile>,
    /// Включён ли killswitch (firewall fail-closed). Отражает НАМЕРЕНИЕ
    /// пользователя; фактические правила проверяются отдельно в firewall.rs.
    #[serde(default)]
    pub killswitch_enabled: bool,
    /// Окно «Добавить прокси» в Telegram уже показывали (мастер, кнопка или
    /// автоподсказка) - сами больше не открываем, решает пользователь.
    #[serde(default)]
    pub telegram_prompted: bool,
    /// Версия перехода на выбор программ (`APPS_CHOICE_V`). Меньше - один раз
    /// при чтении настроек встроенные строки, которыми человек не
    /// пользовался, уходят из списка «Приложений» в «Есть на компьютере».
    #[serde(default)]
    pub apps_choice_v: u8,
    /// Переход на выбор программ отложил Telegram (`apps::UseFacts::telegram_later`):
    /// окно прокси в нём когда-то показывали, а подключил ли его человек, не
    /// видно. Решается при первом его запуске (`apps::settle_telegram_choice`).
    #[serde(default)]
    pub apps_choice_tg_pending: bool,
    /// Раскладка «Приложений»: вид и папки с порядком (UI хранит как есть,
    /// бэкенд не интерпретирует). None - умная раскладка по умолчанию.
    #[serde(default)]
    pub apps_layout: Option<serde_json::Value>,
    /// Режим маршрутизации моста: "all" (всё через upstream, как раньше) |
    /// "smart" (через upstream только AI-домены, остальное напрямую).
    /// None = "smart" (см. `route_mode`): игры и прочие программы, читающие
    /// HTTP(S)_PROXY, не должны уходить в прокси, если человек не просил.
    #[serde(default)]
    pub route_mode: Option<String>,
    /// Прокси-пул (до 5). [0] - основной; proxy_url держится с ним в синхроне
    /// для обратной совместимости (vbs/старый код читают proxy_url).
    /// Пустой список = легаси-установка, пул из одного proxy_url.
    #[serde(default)]
    pub proxies: Vec<String>,
    /// Назначения «сервис → индекс прокси в пуле»: ключи - группы из
    /// tasks::SERVICE_GROUPS ("anthropic", "openai", …). Отсутствие ключа =
    /// авто (основной + failover).
    #[serde(default)]
    pub proxy_assignments: std::collections::HashMap<String, usize>,
    /// Пользовательские имена (тэги) прокси: URL → имя («Немецкий», «Резерв»).
    #[serde(default)]
    pub proxy_labels: std::collections::HashMap<String, String>,
    /// Прокси из магазина: URL → ключ покупки и срок. Ключ - доступ к
    /// кабинету покупателя: в журнал, отчёты и интерфейс не выводится.
    #[serde(default)]
    pub shop_proxies: std::collections::HashMap<String, ShopMeta>,
    /// Не выпускать телеметрию Claude (отчёты об ошибках в Sentry, Datadog):
    /// в них имя компьютера и железо. None - включено (по умолчанию).
    #[serde(default)]
    pub block_claude_telemetry: Option<bool>,
    /// Не пускать рекламу и счётчики Google (doubleclick и т.п.) в браузерах
    /// с «Сайтами». None - включено (по умолчанию).
    #[serde(default)]
    pub block_google_ads: Option<bool>,
    /// Снимать ли проверку региона в файлах Antigravity. None/false - выключено
    /// (по умолчанию): правка чужой программы, включается тумблером вручную.
    #[serde(default)]
    pub antigravity_patch: Option<bool>,
    /// Резервы прокси: URL прокси пула → его резервы по порядку (до 5).
    /// Ключ - URL, а не индекс: при перестановке пула резервы едут вместе
    /// со своим прокси.
    #[serde(default)]
    pub proxy_backups: std::collections::HashMap<String, Vec<String>>,
    /// Прокси, о поломке которых человек попросил не предупреждать (например,
    /// не оплачен, оплатит позже): адреса host:port (proxy_addr_key), чтобы
    /// новый логин и пароль не сбрасывали выбор. Прокси остаётся в пуле и
    /// проверяется как раньше; заработал - метка снимается сама (proxies_ping).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub muted_proxy_alerts: Vec<String>,
    /// Версия, о которой уже показали уведомление «Доступно обновление»:
    /// фоновая проверка не повторяет его каждые несколько часов.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_notified: Option<String>,
    /// «Напомнить завтра» в уведомлении об обновлении: до какого момента
    /// (unix, с) всплывающее уведомление молчит. Прошло - показываем снова.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_snooze_until: Option<u64>,
    /// Последняя запущенная версия приложения: запуск более новой = окно
    /// «Что нового». None - сборки до этого поля (или первый запуск).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_version_seen: Option<String>,
    /// Случайный номер установки 0-99 для поэтапной раскатки обновлений
    /// (auto_update.rs). Создаётся один раз и никуда не отправляется.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_rollout: Option<u8>,
    /// Последний принятый `seq` подписанного манифеста: меньший отвергается.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_seq: Option<u64>,
    /// С какого времени тихая установка ждёт эту версию (для запасного пути:
    /// ждём больше 48 часов - обычное уведомление с кнопкой).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_seen: Option<UpdateSeen>,
    /// Отметка «запустил установку версии X»: на следующем запуске по ней
    /// видно, получилось ли.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_attempt: Option<UpdateAttempt>,
    /// Неудачные установки подряд (для одной версии).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_failures: Option<UpdateFailures>,
    /// Последнее событие установки для колокольчика («Обновлено до X» или
    /// «Обновление до X не установилось»).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_notice: Option<UpdateNotice>,
    /// Автообновление: новые версии ставятся сами. None - человека ещё не
    /// спрашивали (установка до этой функции): после «Что нового» ему
    /// один раз предлагают включить. Мастер первого запуска пишет явно.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    /// Отчёты о сбоях (без личных данных). None - включено: так и для
    /// старых установок, они включаются с выпуском этой функции.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash_reports: Option<bool>,
    /// Анонимная статистика запусков (раз в сутки). None - включено.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_stats: Option<bool>,
    /// Человек увидел переключатели или строку про отчёты (мастер, окно
    /// предложения или плашка). Пока false, ничего автоматически не уходит.
    #[serde(default)]
    pub privacy_notice_seen: bool,
    /// Запасной путь к прокси через VPN (vpn_fallback.rs). None - человек не
    /// выбирал: действует VPN_FALLBACK_DEFAULT. Остаётся на этом компьютере
    /// (в перенос настроек не входит).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn_fallback: Option<bool>,
    /// Хосты прокси, для которых человек подтвердил правило Happ «напрямую»:
    /// через Happ к ним не пройти, мост такой путь не пробует.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub happ_direct_hosts: Vec<String>,
    /// Сколько раз человек нажал «Убрал» в окне про исключения Happ. Растёт -
    /// мост забывает прошлые неудачи через VPN и снова пробует (поле
    /// vpn_reset в правилах моста). Остаётся на этом компьютере.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub vpn_reset: u64,
    /// Что уже отправлено в статистику (см. telemetry.rs).
    #[serde(default)]
    pub telemetry: TelemetryState,
    /// Рассылки разработчика (последний скачанный notices.json) - колокольчик
    /// виден и без сети.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices_cache: Vec<crate::notices::Notice>,
    /// Рассылки с сервера статистики: свой кэш, чтобы падение одного
    /// источника не стирало записи другого.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices_cache_server: Vec<crate::notices::Notice>,
    /// Прочитанные уведомления (id рассылок и «update-X.Y.Z»).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices_read: Vec<String>,
    /// Рассылки, уже всплывавшие в углу экрана (повторно не всплывают).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices_toasted: Vec<String>,
    /// Убранные из колокольчика кнопкой «Очистить» (прочитанные).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices_cleared: Vec<String>,
    /// «Не беспокоить»: до какого момента (unix, с) не всплывать в углу
    /// экрана. u64::MAX - навсегда. В колокольчике всё копится как обычно.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notices_quiet_until: Option<u64>,
    /// «Сайты» только в выбранных браузерах (PAC их политикой), а не во всех
    /// (системная автонастройка). Какие выбраны - видно по их политикам.
    #[serde(default)]
    pub sites_scope_selected: bool,
    /// Браузеры режима «только в выбранных» (домены их политик), когда сами
    /// политики сняты кнопкой «Вернуть как было». «Включить» на «Готово»
    /// мастера возвращает именно их; новый выбор в «Сайтах» это забывает.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sites_scope_saved: Vec<String>,
    /// Программы, которые «Сайты» не трогают (антидетект-браузеры и т.п.).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sites_bypass: Vec<crate::browser_ext::BypassApp>,
    /// «Сайты во всех браузерах»: системная автонастройка прокси (PAC моста).
    #[serde(default)]
    pub system_pac: bool,
    /// Системные настройки прокси до включения - вернуть при выключении.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_pac_saved: Option<crate::system_pac::ProxyConf>,
    /// Чужие прокси-переменные (корпоративный прокси, свой VPN-тул), которые
    /// мы перезаписали при включении системного проксирования. «Выключить»
    /// возвращает их, а не стирает настройку пользователя насовсем.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_proxy_env: Option<std::collections::HashMap<String, String>>,
    /// Прокси-переменные поставили мы: от включения до выключения. Так наши
    /// NO_PROXY и NODE_USE_ENV_PROXY не сходят за чужие, даже если другая
    /// программа стёрла HTTP(S)_PROXY (env_proxy::foreign_values).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub proxy_env_ours: bool,
    /// Переменные прокси сняты кнопкой «Остановить мост»: вернуть их, когда
    /// мост снова запустится (кнопкой, автозапуском или после перезагрузки).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub env_paused: bool,
    /// Сайты, которые ходят через прокси (раздел «Сайты»): мост читает их из
    /// bridge-sites.json на лету, без перезапуска.
    #[serde(default)]
    pub sites: Vec<SiteEntry>,
}

/// Запущенная установка обновления: версия, время (unix, с) и способ
/// ("auto" | "manual").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateAttempt {
    pub version: String,
    pub at: u64,
    pub how: String,
    /// Папка запуска установщика: туда тихая установка пишет код выхода.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
}

/// Сколько установок версии `version` подряд не завершилось и когда была
/// последняя неудача (unix, с).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateFailures {
    pub version: String,
    pub count: u32,
    pub last_at: u64,
}

/// Когда тихая установка впервые взялась за версию.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateSeen {
    pub version: String,
    pub at: u64,
}

/// Итог установки для колокольчика: `ok` - обновились (тихо), иначе - не
/// получилось.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateNotice {
    pub ok: bool,
    pub version: String,
    pub at: u64,
}

/// Состояние пинга статистики: что уже отправлено. Флаги пишутся только
/// после ответа сервера 2xx.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryState {
    pub first_sent: bool,
    /// "YYYY-MM-DD" (UTC) последней отправки.
    pub last_day: Option<String>,
    /// День последнего пинга с w=1 ("YYYY-MM-DD"). Старые значения других
    /// форматов при разборе отбрасываются.
    pub last_w_day: Option<String>,
    /// День последнего пинга с m=1.
    pub last_m_day: Option<String>,
    /// ISO-неделя первой отметки (ставится один раз).
    pub install_week: Option<String>,
    /// День, когда прокси реально работал.
    pub used_day: Option<String>,
    /// День (UTC), когда ни один прокси не отвечал в сумме час и больше за
    /// сутки. Уходит в ближайший пинг (флаг `out`) и стирается после ответа 2xx.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outage_day: Option<String>,
    /// Счёт сбоя за сутки: день (UTC) и сколько миллисекунд ни один прокси не
    /// отвечал. Пишется по ходу сбоя, чтобы перезапуск программы не обнулял
    /// счёт и не отмечал тот же день второй раз.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outage_acc: Option<(String, u64)>,
    /// "auto" | "manual": как запущено обновление (пишет установщик).
    pub pending_how: Option<String>,
    /// Версия, для которой "how" уже отправлен.
    pub how_version: Option<String>,
    /// Обновились со старой версии (до статистики): не новая установка,
    /// первый пинг идёт без first/iw/how.
    pub legacy: bool,
    /// Мост ходил к прокси через VPN (запасной путь) с прошлой принятой
    /// отметки. Уходит флагом `vu` и стирается после ответа 2xx.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub vpn_used: bool,
    /// Сколько раз мост перешёл на путь через VPN с прошлой отметки. Уходит
    /// корзиной `vs` (0-3).
    #[serde(skip_serializing_if = "is_zero")]
    pub vpn_switches: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// Запасной путь к прокси, пока человек сам не выбрал. Одна константа: если
/// её когда-нибудь поменять, включится у всех, кто не выбирал, - поэтому
/// выбор человека хранится отдельно (Some).
pub const VPN_FALLBACK_DEFAULT: bool = false;

/// Включён ли запасной путь в настройках (без учёта системы и моста).
pub fn vpn_fallback_on(s: &Settings) -> bool {
    s.vpn_fallback.unwrap_or(VPN_FALLBACK_DEFAULT)
}

pub fn crash_reports_on(s: &Settings) -> bool {
    s.crash_reports != Some(false)
}

pub fn usage_stats_on(s: &Settings) -> bool {
    s.usage_stats != Some(false)
}

pub fn set_crash_reports(on: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.crash_reports = Some(on);
        Ok(())
    })
}

pub fn set_usage_stats(on: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.usage_stats = Some(on);
        Ok(())
    })
}

/// Отметить, что человек увидел переключатели. Строгая запись: при битом
/// файле флаг не ставится, и ничего не уходит.
pub fn set_privacy_notice_seen() -> Result<Settings, String> {
    with_settings_strict(|s| {
        s.privacy_notice_seen = true;
        Ok(())
    })
}

/// Запасной путь к прокси через VPN: выбор человека.
pub fn set_vpn_fallback(on: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.vpn_fallback = Some(on);
        Ok(())
    })
}

/// Человек подтвердил, что добавил правило Happ «к этим прокси - напрямую»:
/// запомнить хосты (без схемы, логина и порта). Пустой список - забыть.
pub fn set_happ_direct_hosts(hosts: Vec<String>) -> Result<Settings, String> {
    with_settings(|s| {
        let mut clean: Vec<String> =
            hosts.iter().map(|h| crate::vpn_fallback::host_key(h)).filter(|h| !h.is_empty()).collect();
        clean.sort();
        clean.dedup();
        s.happ_direct_hosts = clean;
        Ok(())
    })
}

/// «Убрал» в окне про исключения Happ: забыть правило Happ «напрямую» и
/// попросить мост забыть прошлые неудачи через VPN (vpn_reset растёт).
pub fn forget_happ_rule() -> Result<Settings, String> {
    with_settings(|s| {
        s.happ_direct_hosts.clear();
        s.vpn_reset = s.vpn_reset.wrapping_add(1).max(1);
        Ok(())
    })
}

/// Изменить состояние пинга под общей блокировкой.
pub fn update_telemetry<F: FnOnce(&mut TelemetryState)>(f: F) -> Result<Settings, String> {
    with_settings_strict(|s| {
        f(&mut s.telemetry);
        Ok(())
    })
}

/// Переключатели приватности для интерфейса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PrivacyState {
    pub auto_update: bool,
    pub crash_reports: bool,
    pub usage_stats: bool,
    /// Предложить автообновление (как в AutoUpdateState).
    pub offer: bool,
    /// Переключатели или строка про отчёты уже были показаны.
    pub notice_seen: bool,
    /// Установка с версии до статистики: для неё плашка говорит «С этой версии».
    pub legacy: bool,
}

pub fn privacy_state(s: &Settings) -> PrivacyState {
    let a = auto_update_state(s);
    PrivacyState {
        auto_update: a.enabled,
        crash_reports: crash_reports_on(s),
        usage_stats: usage_stats_on(s),
        offer: a.offer,
        notice_seen: s.privacy_notice_seen,
        legacy: s.telemetry.legacy,
    }
}

/// Папка данных программы (рядом с settings.json).
pub fn data_dir() -> Option<PathBuf> {
    settings_path().ok()?.parent().map(|p| p.to_path_buf())
}

/// Сайт пользователя: имя, его домены (с поддоменами) и прокси.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SiteEntry {
    pub id: String,
    pub name: String,
    pub domains: Vec<String>,
    /// Индекс прокси в пуле; None - «Авто» (основной + failover).
    #[serde(default)]
    pub proxy: Option<usize>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// Полный пул прокси: proxies, а для легаси-установок - единственный proxy_url.
pub fn effective_proxies(s: &Settings) -> Vec<String> {
    if !s.proxies.is_empty() {
        s.proxies.clone()
    } else {
        s.proxy_url.clone().into_iter().collect()
    }
}

/// Сколько резервов можно привязать к одному прокси.
pub const MAX_BACKUPS: usize = 5;

/// Прокси для моста: пул (индексы 0..n - как в назначениях и закреплённых
/// входах), затем резервы всех прокси по порядку пула. Резервы - в конце,
/// чтобы индексы пула не сдвигались. Один и тот же URL - один раз.
pub fn bridge_upstreams(s: &Settings) -> Vec<String> {
    let mut list = effective_proxies(s);
    let pool = list.clone();
    for parent in &pool {
        for b in s.proxy_backups.get(parent).into_iter().flatten() {
            if !list.contains(b) {
                list.push(b.clone());
            }
        }
    }
    list
}

/// Резервы для rules-файла моста: индекс прокси пула → индексы его
/// резервов в списке bridge_upstreams.
pub fn bridge_fallbacks(s: &Settings) -> std::collections::BTreeMap<String, Vec<usize>> {
    let all = bridge_upstreams(s);
    effective_proxies(s)
        .iter()
        .enumerate()
        .filter_map(|(i, parent)| {
            let idx: Vec<usize> = s
                .proxy_backups
                .get(parent)?
                .iter()
                .filter_map(|b| all.iter().position(|u| u == b))
                .filter(|&j| j != i)
                .collect();
            (!idx.is_empty()).then(|| (i.to_string(), idx))
        })
        .collect()
}

/// Задать резервы прокси пула (пустой список - убрать все).
pub fn set_proxy_backups(parent: String, backups: Vec<String>) -> Result<Settings, String> {
    if backups.len() > MAX_BACKUPS {
        return Err(format!("У прокси может быть до {MAX_BACKUPS} резервов"));
    }
    with_settings(|s| {
        let pool = effective_proxies(s);
        if !pool.contains(&parent) {
            return Err("Этого прокси уже нет в списке".into());
        }
        let mut clean: Vec<String> = Vec::new();
        for b in backups {
            if b == parent || pool.contains(&b) {
                return Err("Этот прокси уже есть в списке - резервом его сделать нельзя".into());
            }
            if !clean.contains(&b) {
                clean.push(b);
            }
        }
        if clean.is_empty() {
            s.proxy_backups.remove(&parent);
        } else {
            s.proxy_backups.insert(parent, clean);
        }
        retain_labels(s);
        Ok(())
    })
}

/// Заменить прокси (пула или резерв) на новый на том же месте: новый
/// логин или пароль не должен терять имя, резервы и назначения.
pub fn replace_proxy(old: &str, new: String) -> Result<Settings, String> {
    with_settings(|s| swap_proxy(s, old, new))
}

fn swap_proxy(s: &mut Settings, old: &str, new: String) -> Result<(), String> {
    if old == new {
        return Ok(());
    }
    if bridge_upstreams(s).contains(&new) {
        return Err("Этот прокси уже есть в списке".into());
    }
    let mut pool = effective_proxies(s);
    if let Some(i) = pool.iter().position(|u| u == old) {
        pool[i] = new.clone();
        s.proxy_url = pool.first().cloned();
        s.proxies = pool;
        if let Some(list) = s.proxy_backups.remove(old) {
            s.proxy_backups.insert(new.clone(), list);
        }
    } else {
        if !s.proxy_backups.values().any(|l| l.iter().any(|b| b == old)) {
            return Err("Этого прокси уже нет в списке".into());
        }
        // Общий резерв у нескольких прокси - меняем везде.
        for l in s.proxy_backups.values_mut() {
            for b in l.iter_mut().filter(|b| *b == old) {
                *b = new.clone();
            }
        }
    }
    // Ключ и срок купленного прокси едут за записью.
    if let Some(meta) = s.shop_proxies.remove(old) {
        s.shop_proxies.insert(new.clone(), meta);
    }
    if let Some(label) = s.proxy_labels.remove(old) {
        s.proxy_labels.insert(new, label);
    }
    Ok(())
}

/// Имена и данные магазина - только у прокси пула и их резервов.
pub(crate) fn retain_labels(s: &mut Settings) {
    let keep = bridge_upstreams(s);
    s.proxy_labels.retain(|u, _| keep.contains(u));
    s.shop_proxies.retain(|u, _| keep.contains(u));
    let addrs: Vec<String> = keep.iter().filter_map(|u| proxy_addr_key(u)).collect();
    s.muted_proxy_alerts.retain(|k| addrs.contains(k));
}

/// URL прокси (пула и резервов), о поломке которых не предупреждаем.
pub fn muted_alert_urls(s: &Settings) -> Vec<String> {
    bridge_upstreams(s)
        .into_iter()
        .filter(|u| proxy_addr_key(u).is_some_and(|k| s.muted_proxy_alerts.contains(&k)))
        .collect()
}

/// Скрыть (`mute`) или вернуть предупреждение о неработающем прокси.
pub fn set_alert_muted(s: &mut Settings, url: &str, mute: bool) -> Result<(), String> {
    let key = proxy_addr_key(url).ok_or("Не получилось разобрать адрес прокси")?;
    s.muted_proxy_alerts.retain(|k| *k != key);
    if mute {
        s.muted_proxy_alerts.push(key);
    }
    Ok(())
}

/// Прокси снова заработал: предупреждение о нём возвращается (сломается
/// ещё раз - человек об этом узнает). true - что-то сняли.
pub fn unmute_alive(s: &mut Settings, alive_urls: &[String]) -> bool {
    let alive: Vec<String> = alive_urls.iter().filter_map(|u| proxy_addr_key(u)).collect();
    let before = s.muted_proxy_alerts.len();
    s.muted_proxy_alerts.retain(|k| !alive.contains(k));
    s.muted_proxy_alerts.len() != before
}

/// Купленный в магазине прокси: ключ покупки и срок действия.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ShopMeta {
    pub key: String,
    /// Срок действия, ISO 8601 (как прислал магазин).
    #[serde(default)]
    pub expires_at: Option<String>,
    /// Магазин ответил «срок закончился» (410).
    #[serde(default)]
    pub expired: bool,
    /// Когда срок последний раз сверяли с магазином (секунды Unix).
    #[serde(default)]
    pub checked_at: Option<u64>,
    /// Напоминание о сроке уже показали (см. shop::reminder_days).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminded: Option<crate::shop::Reminded>,
}

/// Купленный прокси для пула.
#[derive(Debug, Clone, Default)]
pub struct UpsertItem {
    pub url: String,
    pub label: Option<String>,
    pub meta: Option<ShopMeta>,
}

fn settings_path() -> Result<PathBuf, String> {
    let base = dirs::config_dir()
        .ok_or_else(|| "Не нашёл папку %APPDATA%".to_string())?;
    Ok(base.join(APP_DIR).join(SETTINGS_FILE))
}

pub fn load() -> Settings {
    load_checked().unwrap_or_default()
}

/// Прочитать настройки, не скрывая сбоев. Нет файла - настройки по умолчанию
/// (первый запуск); файл есть, но не читается или не разбирается - ошибка.
pub fn load_checked() -> Result<Settings, String> {
    let path = settings_path()?;
    parse_checked(fs::read_to_string(&path), &path)
}

/// Для записи по действию человека: файл не разобрался - переименовать в
/// settings.json.bad-<время> (резервная копия), предупредить и продолжить с
/// умолчаний. Ошибка ввода-вывода (не читается) - запись отклоняется.
fn load_recovering(path: &std::path::Path) -> Result<Settings, String> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(format!("Не смог прочитать {}: {e}", path.display())),
    };
    match serde_json::from_str(&text) {
        Ok(s) => Ok(s),
        Err(e) => {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let bad = path.with_extension(format!("json.bad-{ts}"));
            fs::rename(path, &bad)
                .map_err(|re| format!("Настройки повреждены ({e}), а сохранить копию не вышло: {re}"))?;
            tracing::warn!("settings.json не разобрался ({e}): сохранён как {}, продолжаю с умолчаний", bad.display());
            Ok(Settings::default())
        }
    }
}

fn parse_checked(read: std::io::Result<String>, path: &std::path::Path) -> Result<Settings, String> {
    let text = match read {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(format!("Не смог прочитать {}: {e}", path.display())),
    };
    serde_json::from_str(&text).map_err(|e| format!("Не смог разобрать {}: {e}", path.display()))
}

pub fn save(settings: &Settings) -> Result<(), String> {
    let path = settings_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Не смог создать {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("serialize: {e}"))?;
    // Атомарно (tmp + rename): параллельный читатель не должен увидеть
    // обрезанный JSON и молча откатиться к Settings::default().
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)
        .map_err(|e| format!("Не смог записать {}: {e}", tmp.display()))?;
    fs::rename(&tmp, &path)
        .map_err(|e| format!("Не смог заменить {}: {e}", path.display()))?;
    Ok(())
}

/// Перемапить индексы назначений на новый порядок пула ПО URL: назначение
/// обязано продолжать указывать на ТОТ ЖЕ прокси (тот же выходной IP), как бы
/// пул ни переставляли/укорачивали. Съехавший индекс = закреплённый Claude
/// молча уезжает на другой IP. Назначения на исчезнувший URL снимаются
/// (сервис возвращается в «Авто»).
fn remap_assignments(s: &mut Settings, old_pool: &[String], new_pool: &[String]) {
    s.proxy_assignments = std::mem::take(&mut s.proxy_assignments)
        .into_iter()
        .filter_map(|(svc, idx)| {
            let url = old_pool.get(idx)?;
            let new_idx = new_pool.iter().position(|u| u == url)?;
            Some((svc, new_idx))
        })
        .collect();
    // Прокси сайтов - так же по URL; исчезнувший → «Авто».
    for site in &mut s.sites {
        site.proxy = site
            .proxy
            .and_then(|idx| old_pool.get(idx))
            .and_then(|url| new_pool.iter().position(|u| u == url));
    }
}

pub fn set_sites(sites: Vec<SiteEntry>) -> Result<Settings, String> {
    with_settings(|s| {
        let pool_len = effective_proxies(s).len();
        s.sites = sites
            .into_iter()
            .map(|mut site| {
                site.proxy = site.proxy.filter(|i| *i < pool_len);
                site
            })
            .collect();
        Ok(())
    })
}

pub fn set_proxy_url(url: String) -> Result<Settings, String> {
    with_settings(|s| {
        // Основной прокси и пул держим в синхроне: [0] всегда = proxy_url.
        let old_pool = effective_proxies(s);
        let mut new_pool = old_pool.clone();
        if let Some(pos) = new_pool.iter().position(|u| *u == url) {
            // URL уже в пуле - «сделать основным» перестановкой, не дублируя.
            new_pool.remove(pos);
            new_pool.insert(0, url.clone());
        } else if new_pool.is_empty() {
            new_pool.push(url.clone());
        } else {
            new_pool[0] = url.clone();
        }
        remap_assignments(s, &old_pool, &new_pool);
        s.proxy_backups.retain(|u, _| new_pool.contains(u));
        s.proxy_url = Some(url);
        s.proxies = new_pool;
        retain_labels(s);
        Ok(())
    })
}

/// Заменить пул целиком (1..=5, [0] - основной). Индексы назначений
/// перемапливаются по URL; назначения на удалённые прокси снимаются.
pub fn set_proxies(urls: Vec<String>) -> Result<Settings, String> {
    // Пустой - можно: человек убрал все прокси (мост тогда останавливается).
    if urls.len() > 5 {
        return Err("Пул прокси: до 5 адресов".into());
    }
    with_settings(|s| {
        replace_pool(s, urls);
        Ok(())
    })
}

/// Новый пул в настройках: назначения и сайты - по URL, резервы едут со
/// своим прокси (ключ - URL); удалённый прокси уносит свои резервы, а
/// прокси, ставший обычным, резервом больше не числится.
fn replace_pool(s: &mut Settings, urls: Vec<String>) {
    let old_pool = effective_proxies(s);
    remap_assignments(s, &old_pool, &urls);
    s.proxy_backups.retain(|u, _| urls.contains(u));
    for list in s.proxy_backups.values_mut() {
        list.retain(|b| !urls.contains(b));
    }
    s.proxy_backups.retain(|_, list| !list.is_empty());
    s.proxy_url = urls.first().cloned();
    s.proxies = urls;
    retain_labels(s);
}

/// Адрес прокси без логина и пароля (`host:port`, хост в нижнем регистре):
/// по нему купленный прокси узнаёт уже добавленный.
pub fn proxy_addr_key(url: &str) -> Option<String> {
    let t = url.trim();
    let full = if t.contains("://") { t.to_string() } else { format!("http://{t}") };
    let u = url::Url::parse(&full).ok()?;
    // Порт по умолчанию (:80 у http) url не хранит - берём известный.
    Some(format!("{}:{}", u.host_str()?.to_ascii_lowercase(), u.port_or_known_default()?))
}

/// Добавить купленные прокси. Тот же адрес уже в пуле - запись меняется на
/// месте: логин и пароль новые, а имя, резервы, назначения и сайты остаются
/// за ней. Новый адрес - в конец пула. Имя из магазина ставится, только если
/// своего у прокси нет; ключ и срок магазина - всегда.
///
/// `make_primary`: первый купленный становится основным, и всё, что было
/// закреплено за основным (Claude, сайты), переходит на него - иначе покупка
/// во время сбоя основного ничего бы не починила.
///
/// Номера записей в пуле - в ответе (по одному на прокси).
pub fn upsert_pool(s: &mut Settings, items: &[UpsertItem], make_primary: bool) -> Result<Vec<usize>, String> {
    let mut pool = effective_proxies(s);
    let mut at = Vec::with_capacity(items.len());
    for UpsertItem { url, label, meta } in items {
        let key = proxy_addr_key(url).ok_or("Магазин прислал прокси, который не получилось разобрать")?;
        let i = match pool.iter().position(|u| proxy_addr_key(u).as_deref() == Some(key.as_str())) {
            Some(i) => {
                let old = std::mem::replace(&mut pool[i], url.clone());
                if old != *url {
                    if let Some(b) = s.proxy_backups.remove(&old) {
                        s.proxy_backups.insert(url.clone(), b);
                    }
                    if let Some(l) = s.proxy_labels.remove(&old) {
                        s.proxy_labels.insert(url.clone(), l);
                    }
                    if let Some(m) = s.shop_proxies.remove(&old) {
                        s.shop_proxies.insert(url.clone(), m);
                    }
                }
                i
            }
            None => {
                pool.push(url.clone());
                pool.len() - 1
            }
        };
        if let Some(l) = label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            s.proxy_labels.entry(url.clone()).or_insert_with(|| l.to_string());
        }
        if let Some(m) = meta {
            s.shop_proxies.insert(url.clone(), m.clone());
        }
        at.push(i);
    }
    if pool.len() > 5 {
        return Err(format!(
            "В программе помещается 5 прокси, а их уже {}. Удалите лишний на странице «Прокси» и откройте ссылку ещё раз",
            effective_proxies(s).len()
        ));
    }
    if make_primary {
        if let Some(&first) = at.first().filter(|&&i| i != 0) {
            // Купленный - на место 0, записи между ними сдвигаются на одну.
            let shift = |i: usize| if i == first { 0 } else if i < first { i + 1 } else { i };
            let url = pool.remove(first);
            pool.insert(0, url);
            // Закреплённое за основным остаётся за основным (уже новым).
            for idx in s.proxy_assignments.values_mut() {
                if *idx != 0 {
                    *idx = shift(*idx);
                }
            }
            for site in &mut s.sites {
                site.proxy = site.proxy.map(|i| if i == 0 { 0 } else { shift(i) });
            }
            for i in &mut at {
                *i = shift(*i);
            }
        }
    }
    // Прокси пула резервом больше не числится (купленный был чьим-то резервом).
    for list in s.proxy_backups.values_mut() {
        list.retain(|b| !pool.contains(b));
    }
    s.proxy_backups.retain(|_, list| !list.is_empty());
    s.proxy_url = pool.first().cloned();
    s.proxies = pool;
    retain_labels(s);
    Ok(at)
}

/// Задать/убрать имя (тэг) прокси. Пустое имя = убрать.
/// Блокировать ли телеметрию Claude (по умолчанию - да).
pub fn claude_telemetry_blocked(s: &Settings) -> bool {
    s.block_claude_telemetry.unwrap_or(true)
}

pub fn set_claude_telemetry_blocked(on: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.block_claude_telemetry = Some(on);
        Ok(())
    })
}

/// Блокировать ли рекламу Google (по умолчанию - да).
pub fn google_ads_blocked(s: &Settings) -> bool {
    s.block_google_ads.unwrap_or(true)
}

pub fn set_google_ads_blocked(on: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.block_google_ads = Some(on);
        Ok(())
    })
}

/// Включён ли патч региона Antigravity (по умолчанию - нет).
pub fn antigravity_patch_on(s: &Settings) -> bool {
    s.antigravity_patch.unwrap_or(false)
}

pub fn set_antigravity_patch(on: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.antigravity_patch = Some(on);
        Ok(())
    })
}

pub fn set_proxy_label(url: String, label: String) -> Result<Settings, String> {
    with_settings(|s| {
        let label = label.trim().to_string();
        if label.is_empty() {
            s.proxy_labels.remove(&url);
        } else {
            s.proxy_labels.insert(url, label);
        }
        Ok(())
    })
}

pub fn set_proxy_assignments(
    map: std::collections::HashMap<String, usize>,
) -> Result<Settings, String> {
    with_settings(|s| {
        let pool_len = effective_proxies(s).len();
        s.proxy_assignments = map.into_iter().filter(|(_, idx)| *idx < pool_len).collect();
        Ok(())
    })
}

/// Загрузить настройки, гарантируя что встроенные пресеты присутствуют.
///
/// При первом запуске (или после апдейта, добавившего новый пресет) сеет
/// недостающие builtin-профили, сохраняя пользовательский `enabled` у уже
/// существующих. Кастомные профили не трогает.
pub fn load_with_presets() -> Settings {
    // Поиск установленных приложений - до блокировки: остальные чтения
    // настроек (опрос статусов, окна) не должны ждать детекта.
    let presets = crate::apps::builtin_presets();
    // Переход на выбор программ: следы использования (соединения, политика,
    // ярлыки) - тоже до блокировки и только пока переход не сделан. Сделан -
    // второго чтения файла нет (настройки читают часто: опрос соединений,
    // монитор).
    let pending = !APPS_CHOICE_DONE.load(Ordering::Relaxed);
    let facts = if pending {
        load_checked()
            .ok()
            .filter(|s| s.apps_choice_v < APPS_CHOICE_V && s.app_profiles.iter().any(|p| p.builtin && !p.hidden))
            .map(|s| crate::apps::UseFacts::collect(&s))
    } else {
        None
    };
    let _g = SETTINGS_LOCK.lock().ok();
    // Нечитаемый файл: отдаём умолчания, но на диск ничего не пишем.
    let Ok(mut s) = load_checked() else { return Settings::default() };
    let mut changed = false;
    let mut migrated = false;
    if s.apps_choice_v < APPS_CHOICE_V {
        match &facts {
            Some(f) => migrated = migrate_apps_choice(&mut s, f),
            // Прятать нечего (новый человек) - только флаг.
            None if !s.app_profiles.iter().any(|p| p.builtin && !p.hidden) => {
                migrated = migrate_apps_choice(&mut s, &crate::apps::UseFacts::default())
            }
            // Следы не собраны (файл поменялся между чтениями) - в другой раз.
            None => {}
        }
        changed |= migrated;
    } else if pending {
        APPS_CHOICE_DONE.store(true, Ordering::Relaxed);
    }
    changed |= merge_presets(&mut s.app_profiles, presets);
    if changed && save(&s).is_ok() && migrated {
        APPS_CHOICE_DONE.store(true, Ordering::Relaxed);
    }
    s
}

/// Переход на выбор программ уже записан в настройки (флаг прочитан или
/// сохранён): `load_with_presets` больше не читает файл дважды.
static APPS_CHOICE_DONE: AtomicBool = AtomicBool::new(false);

/// Текущая версия перехода на выбор программ (`Settings::apps_choice_v`).
pub const APPS_CHOICE_V: u8 = 1;

/// Один раз: до 1.1.0 найденные встроенные программы сами ложились в список
/// «Приложений». Те, которыми человек не пользовался (apps::UseFacts),
/// становятся невыбранными: уходят в «Есть на компьютере». Свои приложения,
/// убранные и использованные строки - как были. Telegram, которому окно
/// прокси когда-то показывали, остаётся до его запуска (`apps_choice_tg_pending`).
/// Флаг ставится и при пустом списке: новые люди перехода не ждут.
fn migrate_apps_choice(s: &mut Settings, facts: &crate::apps::UseFacts) -> bool {
    crate::apps::hide_unchosen(&mut s.app_profiles, &|p| facts.used(p));
    s.apps_choice_tg_pending = s.app_profiles.iter().any(|p| p.builtin && !p.hidden && facts.telegram_later(p));
    s.apps_choice_v = APPS_CHOICE_V;
    true
}

/// Merge detected presets without filesystem access so migrations can be checked
/// independently of the installed apps and the user's saved proxy settings.
/// Единственный вопрос к диску - цел ли сохранённый путь встроенной (`exists`).
fn merge_presets(profiles: &mut Vec<AppProfile>, presets: Vec<AppProfile>) -> bool {
    merge_presets_with(profiles, presets, &|p| std::path::Path::new(p).exists())
}

/// `merge_presets` с подставной проверкой «есть ли файл» (для тестов).
fn merge_presets_with(
    profiles: &mut Vec<AppProfile>,
    presets: Vec<AppProfile>,
    exists: &dyn Fn(&str) -> bool,
) -> bool {
    let mut changed = false;
    let before = profiles.len();
    profiles.retain(|p| !crate::apps::OBSOLETE_IDS.contains(&p.id.as_str()));
    changed |= profiles.len() != before;

    for preset in presets {
        if let Some(existing) = profiles.iter_mut().find(|p| p.id == preset.id) {
            // Claude can move between a Store package and a legacy installer.
            // Refresh detection fields, preserving the user's enabled choice.
            if preset.id == crate::claude_desktop::PROFILE_ID {
                if existing.kind != preset.kind || existing.exe_path != preset.exe_path
                    || existing.app_id != preset.app_id
                {
                    existing.kind = preset.kind;
                    existing.exe_path = preset.exe_path;
                    existing.app_id = preset.app_id;
                    changed = true;
                }
                continue;
            }
            // Windsurf обновлением стал Devin Desktop (вместо Windsurf.exe - Devin.exe):
            // имя строки и путь - по найденной программе, иначе строка так и
            // звалась бы «Windsurf» и вела бы к пропавшему файлу. Путь у
            // встроенных только из поиска, имя человек не меняет.
            if preset.id == crate::apps::WINDSURF_ID && preset.exe_path.is_some()
                && (existing.exe_path != preset.exe_path || existing.name != preset.name)
            {
                existing.exe_path = preset.exe_path;
                existing.name = preset.name;
                changed = true;
                continue;
            }
            // Строка пришла переносом настроек с другой системы (Codex на
            // Windows - пакет Store, на Mac - обычная программа): запуск и
            // имена процессов - как у этой системы. Иначе поставленная
            // программа так и не находилась бы, и строка не появилась бы.
            if existing.kind != preset.kind {
                existing.kind = preset.kind.clone();
                existing.process_names = preset.process_names.clone();
                changed = true;
            }
            // Профиль уже есть - обновим только автодетект-поля (путь/AppID могли
            // появиться если приложение поставили позже), сохранив enabled.
            if existing.exe_path.is_none() && preset.exe_path.is_some() {
                existing.exe_path = preset.exe_path.clone();
                changed = true;
            }
            // Сохранённого файла больше нет, а поиск нашёл программу в другом
            // месте: Telegram из Microsoft Store после обновления живёт в папке
            // новой версии, программу могли переставить. Путь у встроенных
            // только из поиска - берём найденный, выбор человека остаётся.
            if let (Some(saved), Some(found)) = (&existing.exe_path, &preset.exe_path) {
                if saved != found && !exists(saved) {
                    existing.exe_path = Some(found.clone());
                    changed = true;
                }
            }
            if existing.app_id.is_none() && preset.app_id.is_some() {
                existing.app_id = preset.app_id.clone();
                changed = true;
            }
        } else {
            // Встроенные (кроме Claude Desktop) - только когда программа
            // стоит на компьютере. Уже сохранённые строки выше не удаляются:
            // их прячет от интерфейса apps::shown_profiles.
            if preset.exe_path.is_none() && preset.app_id.is_none()
                && crate::apps::only_when_found(&preset)
            {
                continue;
            }
            // Найденная программа в список «Приложений» сама не попадает:
            // ложится невыбранной, её предлагают мастер и «Есть на
            // компьютере». В список - по выбору человека (apps::choose).
            // Claude Desktop - так же. Если человек уже добавил эту программу
            // как свою, его строка и её настройки остаются как были.
            let mut preset = preset;
            preset.hidden = true;
            preset.enabled = false;
            profiles.push(preset);
            changed = true;
        }
    }
    changed
}

/// Заменить список профилей целиком (UI прислал новое состояние enabled/добавил своё).
/// UI шлёт runtime-снимок, где exe_path/app_id пустеют, если приложение в
/// момент опроса недоступно (отключённый диск, «не найдено») - надёжные
/// сохранённые автодетект-поля пустотой не затираем.
pub fn set_profiles(profiles: Vec<AppProfile>) -> Result<Settings, String> {
    with_settings(|s| {
        let old = std::mem::take(&mut s.app_profiles);
        s.app_profiles = profiles
            .into_iter()
            .map(|mut p| {
                if let Some(prev) = old.iter().find(|o| o.id == p.id) {
                    if p.exe_path.is_none() {
                        p.exe_path = prev.exe_path.clone();
                    }
                    if p.app_id.is_none() {
                        p.app_id = prev.app_id.clone();
                    }
                }
                p
            })
            .collect();
        Ok(())
    })
}

pub fn set_env_paused(v: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.env_paused = v;
        Ok(())
    })
}

/// Снимок чужих env-переменных до перезаписи (None = снять снимок).
pub fn set_saved_proxy_env(
    value: Option<std::collections::HashMap<String, String>>,
) -> Result<Settings, String> {
    with_settings(|s| {
        s.saved_proxy_env = value;
        Ok(())
    })
}

/// Добавить чужие env-переменные к снимку, не перезаписывая уже сохранённые.
pub fn add_saved_proxy_env(
    foreign: std::collections::HashMap<String, String>,
) -> Result<Settings, String> {
    with_settings(|s| {
        crate::env_proxy::merge_saved(&mut s.saved_proxy_env, foreign);
        Ok(())
    })
}

pub fn set_proxy_env_ours(v: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.proxy_env_ours = v;
        Ok(())
    })
}

pub fn set_sites_scope_selected(selected: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.sites_scope_selected = selected;
        Ok(())
    })
}

pub fn set_sites_scope_saved(browsers: Vec<String>) -> Result<Settings, String> {
    with_settings(|s| {
        s.sites_scope_saved = browsers;
        Ok(())
    })
}

pub fn set_sites_bypass(apps: Vec<crate::browser_ext::BypassApp>) -> Result<Settings, String> {
    with_settings(|s| {
        s.sites_bypass = apps;
        Ok(())
    })
}

pub fn set_notices_cache(list: Vec<crate::notices::Notice>) -> Result<Settings, String> {
    update_notices_caches(|_| (list, Vec::new()))
}

/// Пересчитать оба кэша рассылок (GitHub, сервер) под общей блокировкой:
/// `f` видит прежние настройки и возвращает новые списки.
pub fn update_notices_caches<F>(f: F) -> Result<Settings, String>
where
    F: FnOnce(&Settings) -> (Vec<crate::notices::Notice>, Vec<crate::notices::Notice>),
{
    with_settings_strict(|s| {
        let (github, server) = f(s);
        // Отметки о прочтении - только для живых id: файл рассылок может
        // похудеть, а список прочитанного не должен расти вечно.
        let alive: Vec<String> = github.iter().chain(server.iter()).map(|n| n.id.clone()).collect();
        // «banner:<id>» - закрытый баннер: живёт, пока жива запись.
        s.notices_read
            .retain(|id| id.starts_with("update-") || alive.contains(id) || id.strip_prefix("banner:").is_some_and(|b| alive.iter().any(|a| a == b)));
        s.notices_toasted.retain(|id| alive.contains(id));
        s.notices_cleared.retain(|id| id.starts_with("update-") || alive.contains(id));
        s.notices_cache = github;
        s.notices_cache_server = server;
        Ok(())
    })
}

pub fn mark_notices_read(ids: &[String]) -> Result<Settings, String> {
    with_settings_strict(|s| {
        for id in ids {
            if !s.notices_read.contains(id) {
                s.notices_read.push(id.clone());
            }
        }
        // Обновления: держим отметки только о последних версиях.
        let updates: Vec<usize> = s.notices_read.iter().enumerate().filter(|(_, i)| i.starts_with("update-")).map(|(n, _)| n).collect();
        if updates.len() > 5 {
            let drop: Vec<String> = updates[..updates.len() - 5].iter().map(|&n| s.notices_read[n].clone()).collect();
            s.notices_read.retain(|i| !drop.contains(i));
        }
        Ok(())
    })
}

/// Убрать из колокольчика: id попадают в notices_cleared. Записи об
/// обновлениях («update-…») держим только о последних версиях, как прочтения.
pub fn clear_notices(ids: &[String]) -> Result<Settings, String> {
    with_settings_strict(|s| {
        for id in ids {
            if !s.notices_cleared.contains(id) {
                s.notices_cleared.push(id.clone());
            }
        }
        let updates: Vec<usize> = s.notices_cleared.iter().enumerate().filter(|(_, i)| i.starts_with("update-")).map(|(n, _)| n).collect();
        if updates.len() > 10 {
            let drop: Vec<String> = updates[..updates.len() - 10].iter().map(|&n| s.notices_cleared[n].clone()).collect();
            s.notices_cleared.retain(|i| !drop.contains(i));
        }
        Ok(())
    })
}

/// «Не беспокоить»: None - выключить, Some(u64::MAX) - навсегда.
pub fn set_notices_quiet(until: Option<u64>) -> Result<Settings, String> {
    with_settings_strict(|s| {
        s.notices_quiet_until = until;
        Ok(())
    })
}

/// Сейчас действует «Не беспокоить»?
pub fn notices_quiet(s: &Settings, now: u64) -> bool {
    s.notices_quiet_until.is_some_and(|t| t > now)
}

pub fn mark_notices_toasted(ids: &[String]) -> Result<Settings, String> {
    with_settings_strict(|s| {
        for id in ids {
            if !s.notices_toasted.contains(id) {
                s.notices_toasted.push(id.clone());
            }
        }
        Ok(())
    })
}

pub fn set_system_pac(enabled: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.system_pac = enabled;
        Ok(())
    })
}

pub fn set_system_pac_saved(conf: Option<crate::system_pac::ProxyConf>) -> Result<Settings, String> {
    with_settings(|s| {
        s.system_pac_saved = conf;
        Ok(())
    })
}

/// Запомнить `seq` принятого манифеста (только вперёд).
pub fn set_update_seq(seq: u64) -> Result<Settings, String> {
    with_settings_strict(|s| {
        if s.update_seq.is_none_or(|old| seq > old) {
            s.update_seq = Some(seq);
        }
        Ok(())
    })
}

/// Отсрочка уведомления об обновлении ещё действует?
pub fn update_snoozed(s: &Settings, now: u64) -> bool {
    s.update_snooze_until.is_some_and(|t| t > now)
}

/// «Напомнить завтра»: молчим `secs` секунд и забываем, о какой версии уже
/// говорили, - после срока уведомление всплывёт снова, а не пропадёт насовсем.
pub fn snooze_update(now: u64, secs: u64) -> Result<Settings, String> {
    with_settings_strict(|s| {
        s.update_snooze_until = Some(now + secs);
        s.update_notified = None;
        Ok(())
    })
}

pub fn set_update_notified(version: &str) -> Result<Settings, String> {
    with_settings_strict(|s| {
        s.update_notified = Some(version.to_string());
        Ok(())
    })
}

/// «Что нового» после обновления: новая версия и та, с которой обновились
/// (`from`; нет - обновление со сборки до поля last_version_seen). Окно
/// показывает пункты всех версий после `from`: обновление могло перешагнуть
/// через несколько выпусков (так Mac шёл с 0.9.4 сразу на 0.9.7).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WhatsNew {
    pub version: String,
    pub from: Option<String>,
}

/// Запомнить текущую версию как увиденную. Возвращает, о чём стоит показать
/// «Что нового», - если приложение только что обновилось.
/// Без записанной версии (обновление со сборки до этого поля) обновлением
/// считается уже настроенная установка; первый запуск - нет.
pub fn take_whats_new(current: &str) -> Result<Option<WhatsNew>, String> {
    let mut news = None;
    with_settings_strict(|s| {
        let configured = s.proxy_url.is_some() || !s.proxies.is_empty();
        if just_updated(s.last_version_seen.as_deref(), configured, current) {
            news = Some(WhatsNew { version: current.to_string(), from: s.last_version_seen.clone() });
        }
        s.last_version_seen = Some(current.to_string());
        Ok(())
    })?;
    Ok(news)
}

/// Состояние автообновления для интерфейса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AutoUpdateState {
    /// Включено ли автообновление сейчас.
    pub enabled: bool,
    /// Предложить включить (окно после «Что нового»): программа уже была
    /// настроена до этой функции, а человека ещё не спрашивали.
    pub offer: bool,
}

pub fn auto_update_state(s: &Settings) -> AutoUpdateState {
    let configured = s.proxy_url.is_some() || !s.proxies.is_empty();
    AutoUpdateState {
        enabled: s.auto_update == Some(true),
        // Linux: пакет ставится только с паролем, тихого обновления нет -
        // и предлагать нечего (auto_update::handles_silently).
        offer: !cfg!(target_os = "linux") && s.auto_update.is_none() && configured,
    }
}

/// Включить/выключить автообновление (мастер, окно-предложение, Настройки).
/// Любой ответ - и «не сейчас» тоже - снимает предложение навсегда.
pub fn set_auto_update(enabled: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.auto_update = Some(enabled);
        Ok(())
    })
}

fn just_updated(seen: Option<&str>, configured: bool, current: &str) -> bool {
    match seen {
        Some(seen) => matches!(
            (crate::updater::parse_ver(seen), crate::updater::parse_ver(current)),
            (Some(a), Some(b)) if b > a
        ),
        None => configured,
    }
}

pub fn set_killswitch(enabled: bool) -> Result<Settings, String> {
    with_settings(|s| {
        s.killswitch_enabled = enabled;
        Ok(())
    })
}

/// Действующий режим общего входа моста. «Всё через прокси» - только по
/// явному выбору: без него переменные HTTP(S)_PROXY уводили в прокси и игры
/// (Unreal Engine читает их), а сервисам хватает умного режима.
pub fn route_mode(s: &Settings) -> &'static str {
    if s.route_mode.as_deref() == Some("all") {
        "all"
    } else {
        "smart"
    }
}

pub fn set_route_mode(mode: String) -> Result<Settings, String> {
    with_settings(|s| {
        s.route_mode = Some(mode);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::LaunchKind;

    #[test]
    fn unchanged_ignores_key_order_and_spots_changes() {
        let mut s = Settings::default();
        for i in 0..20 {
            s.proxy_labels.insert(format!("http://h{i}:1"), format!("p{i}"));
        }
        // Файл, записанный раньше: тот же HashMap, но в другом порядке ключей.
        let text = serde_json::to_string_pretty(&s).unwrap();
        let mut again: Settings = serde_json::from_str(&text).unwrap();
        let before: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(unchanged(Some(&before), &again));
        again.telegram_prompted = true;
        assert!(!unchanged(Some(&before), &again));
        assert!(!unchanged(None, &s), "нет файла - пишем");
    }

    #[test]
    fn update_snooze_expires() {
        let mut s = Settings::default();
        assert!(!update_snoozed(&s, 1000), "без отсрочки - не молчим");
        s.update_snooze_until = Some(2000);
        assert!(update_snoozed(&s, 1999));
        assert!(!update_snoozed(&s, 2000), "срок вышел - показываем снова");
        assert!(!update_snoozed(&s, 5000));
        // Старые настройки без поля читаются, поле в файл не попадает пустым.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.update_snooze_until, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("update_snooze_until"));
    }

    /// Файл настроек 1.0 читается: новые поля 1.1 (переменные прокси «наши»,
    /// долгий сбой для статистики, напоминание о сроке покупки) получают
    /// значения по умолчанию и пустыми в файл не пишутся. Заполненные -
    /// переживают запись и чтение.
    #[test]
    fn settings_from_1_0_read_and_new_fields_are_optional() {
        let url = "http://u:p@1.2.3.4:8000";
        let old = r#"{
            "proxy_url": "http://u:p@1.2.3.4:8000",
            "saved_proxy_env": {"NO_PROXY": "corp.local"},
            "telemetry": {"last_day": "2026-12-01", "used_day": "2026-12-01"},
            "shop_proxies": {"http://u:p@1.2.3.4:8000": {"key": "k", "expires_at": "2026-12-22T00:00:00Z", "checked_at": 100}}
        }"#;
        let mut s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(s.proxy_url.as_deref(), Some(url));
        assert!(!s.proxy_env_ours);
        assert_eq!((s.telemetry.outage_day.as_deref(), s.telemetry.outage_acc.as_ref()), (None, None));
        assert_eq!(s.telemetry.used_day.as_deref(), Some("2026-12-01"));
        assert_eq!(s.shop_proxies[url].reminded, None);
        assert_eq!(s.shop_proxies[url].checked_at, Some(100));
        let text = serde_json::to_string(&s).unwrap();
        for key in ["proxy_env_ours", "outage_day", "outage_acc", "reminded"] {
            assert!(!text.contains(key), "{key} пустым в файл не пишется: {text}");
        }

        s.proxy_env_ours = true;
        s.telemetry.outage_day = Some("2026-12-13".into());
        s.telemetry.outage_acc = Some(("2026-12-14".into(), 1_200_000));
        let reminded = crate::shop::Reminded { expires_at: "2026-12-22T00:00:00Z".into(), days: 3 };
        s.shop_proxies.get_mut(url).unwrap().reminded = Some(reminded.clone());
        let again: Settings = serde_json::from_str(&serde_json::to_string_pretty(&s).unwrap()).unwrap();
        assert!(again.proxy_env_ours);
        assert_eq!(again.telemetry.outage_day.as_deref(), Some("2026-12-13"));
        assert_eq!(again.telemetry.outage_acc, Some(("2026-12-14".to_string(), 1_200_000)));
        assert_eq!(again.shop_proxies[url].reminded, Some(reminded));
        assert_eq!(again.saved_proxy_env, s.saved_proxy_env);
    }

    #[test]
    fn broken_settings_are_backed_up_for_user_writes() {
        let dir = std::env::temp_dir().join(format!("clod-settings-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        assert!(load_recovering(&p).is_ok(), "нет файла - не ошибка");
        fs::write(&p, "{broken").unwrap();
        let s = load_recovering(&p).unwrap();
        assert!(s.proxy_url.is_none());
        assert!(!p.exists(), "битый файл переименован");
        let bak: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(bak.iter().any(|n| n.starts_with("settings.json.bad-")), "{bak:?}");
        // Не читается из-за ввода-вывода (каталог вместо файла): отказ, ничего не переименовано.
        let d = dir.join("dir-as-file.json");
        fs::create_dir_all(&d).unwrap();
        assert!(load_recovering(&d).is_err());
        assert!(d.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_checked_distinguishes_missing_from_broken() {
        use std::io::{Error, ErrorKind};
        let p = std::path::Path::new("settings.json");
        assert!(parse_checked(Err(Error::from(ErrorKind::NotFound)), p).is_ok(), "нет файла - не ошибка");
        assert!(parse_checked(Err(Error::from(ErrorKind::PermissionDenied)), p).is_err(), "не читается - ошибка");
        assert!(parse_checked(Ok("{broken".into()), p).is_err(), "не разбирается - ошибка");
        assert!(parse_checked(Ok(String::new()), p).is_err());
        let ok = parse_checked(Ok(r#"{"proxy_url":"http://1.2.3.4:80"}"#.into()), p).unwrap();
        assert_eq!(ok.proxy_url.as_deref(), Some("http://1.2.3.4:80"));
    }

    #[test]
    fn backups_go_after_the_pool_and_keep_pool_indexes() {
        let mut s = Settings::default();
        s.proxies = vec!["a".into(), "b".into()];
        s.proxy_backups.insert("b".into(), vec!["b1".into(), "b2".into()]);
        s.proxy_backups.insert("a".into(), vec!["b1".into()]);
        // Пул на своих местах, резервы - после, общий резерв - один раз.
        assert_eq!(bridge_upstreams(&s), vec!["a", "b", "b1", "b2"]);
        let fb = bridge_fallbacks(&s);
        assert_eq!(fb.get("0"), Some(&vec![2]));
        assert_eq!(fb.get("1"), Some(&vec![2, 3]));
    }

    #[test]
    fn removed_proxy_takes_its_backups_and_promoted_backup_stops_being_one() {
        let mut s = Settings::default();
        s.proxies = vec!["a".into(), "b".into()];
        s.proxy_backups.insert("a".into(), vec!["x".into()]);
        s.proxy_backups.insert("b".into(), vec!["y".into(), "a2".into()]);
        s.proxy_labels.insert("y".into(), "Резерв B".into());
        // «b» убрали, его резерв «a2» сделали обычным прокси.
        replace_pool(&mut s, vec!["a".into(), "a2".into()]);
        assert_eq!(bridge_upstreams(&s), vec!["a", "a2", "x"]);
        assert!(!s.proxy_backups.contains_key("b"));
        assert!(!s.proxy_labels.contains_key("y"), "имя ушедшего резерва убрано");
    }

    fn item(url: &str, label: Option<&str>) -> UpsertItem {
        UpsertItem { url: url.into(), label: label.map(Into::into), meta: None }
    }

    #[test]
    fn bought_proxy_keeps_shop_meta_and_can_become_primary() {
        let mut s = Settings::default();
        let (a, b) = ("http://u:p@1.1.1.1:8000".to_string(), "http://u:p@2.2.2.2:8000".to_string());
        s.proxies = vec![a.clone(), b.clone()];
        s.proxy_url = Some(a.clone());
        s.proxy_assignments.insert("anthropic".into(), 0);
        s.proxy_assignments.insert("openai".into(), 1);
        s.sites.push(SiteEntry { proxy: Some(1), ..Default::default() });
        let meta = ShopMeta { key: "k".into(), expires_at: Some("2026-12-15T00:00:00Z".into()), ..Default::default() };
        let new = "http://buyer:pw@3.3.3.3:8000".to_string();
        let it = UpsertItem { url: new.clone(), label: None, meta: Some(meta.clone()) };
        assert_eq!(upsert_pool(&mut s, &[it], true).unwrap(), vec![0]);
        assert_eq!(s.proxies, vec![new.clone(), a.clone(), b.clone()]);
        assert_eq!(s.proxy_url.as_deref(), Some(new.as_str()));
        assert_eq!(s.proxy_assignments.get("anthropic"), Some(&0), "Claude - на новом основном");
        assert_eq!(s.proxy_assignments.get("openai"), Some(&2), "закреплённое за другим едет с ним");
        assert_eq!(s.sites[0].proxy, Some(2));
        assert_eq!(s.shop_proxies.get(&new), Some(&meta));

        // Тот же адрес с новым паролем - ключ и срок едут за записью.
        let newer = "http://buyer:pw2@3.3.3.3:8000".to_string();
        upsert_pool(&mut s, &[item(&newer, None)], false).unwrap();
        assert_eq!(s.shop_proxies.get(&newer).map(|m| m.key.as_str()), Some("k"));
        assert!(!s.shop_proxies.contains_key(&new));
        // Удалили из пула - данные магазина ушли вместе с ним.
        replace_pool(&mut s, vec![a.clone()]);
        assert!(s.shop_proxies.is_empty());
    }

    #[test]
    fn bought_proxy_updates_same_address_in_place() {
        let mut s = Settings::default();
        let old = "http://u:p@185.68.187.138:8000".to_string();
        s.proxies = vec![old.clone(), "socks5://u:p@93.1.2.3:1080".into()];
        s.proxy_url = Some(old.clone());
        s.proxy_labels.insert(old.clone(), "Claude main".into());
        s.proxy_backups.insert(old.clone(), vec!["http://x:y@5.5.5.5:80".into()]);
        s.proxy_assignments.insert("anthropic".into(), 0);
        let new = "http://buyer:pw@185.68.187.138:8000".to_string();
        let at = upsert_pool(&mut s, &[item(&new, Some("Нидерланды"))], false).unwrap();
        assert_eq!(at, vec![0]);
        assert_eq!(s.proxies, vec![new.clone(), "socks5://u:p@93.1.2.3:1080".to_string()]);
        assert_eq!(s.proxy_url.as_deref(), Some(new.as_str()));
        assert_eq!(s.proxy_labels.get(&new).map(String::as_str), Some("Claude main"), "своё имя не перетирается");
        assert!(!s.proxy_labels.contains_key(&old));
        assert_eq!(s.proxy_backups.get(&new).map(Vec::len), Some(1), "резервы едут за записью");
        assert_eq!(s.proxy_assignments.get("anthropic"), Some(&0));
    }

    #[test]
    fn bought_proxy_is_appended_with_shop_label_and_pool_limit_holds() {
        let mut s = Settings::default();
        s.proxies = vec!["http://a:b@1.1.1.1:80".into()];
        s.proxy_backups.insert("http://a:b@1.1.1.1:80".into(), vec!["http://n:m@2.2.2.2:80".into()]);
        let at = upsert_pool(&mut s, &[item("http://n:m@2.2.2.2:80", Some(" Финляндия "))], false).unwrap();
        assert_eq!(at, vec![1]);
        assert_eq!(s.proxy_labels.get("http://n:m@2.2.2.2:80").map(String::as_str), Some("Финляндия"));
        assert!(s.proxy_backups.is_empty(), "бывший резерв стал прокси пула");

        let mut full = Settings::default();
        full.proxies = (1..=5).map(|i| format!("http://u:p@10.0.0.{i}:80")).collect();
        let before = full.proxies.clone();
        assert!(upsert_pool(&mut full.clone(), &[item("http://u:p@10.0.0.9:80", None)], false).is_err());
        // Обновление того же адреса в полном пуле - можно.
        assert_eq!(upsert_pool(&mut full, &[item("http://q:w@10.0.0.3:80", None)], false).unwrap(), vec![2]);
        assert_eq!(full.proxies.len(), before.len());
        assert_eq!(full.proxies[2], "http://q:w@10.0.0.3:80");
    }

    #[test]
    fn replaced_proxy_keeps_its_place_name_backups_and_assignments() {
        let mut s = Settings::default();
        s.proxies = vec!["a".into(), "b".into()];
        s.proxy_url = Some("a".into());
        s.proxy_backups.insert("a".into(), vec!["x".into()]);
        s.proxy_labels.insert("a".into(), "Основной".into());
        s.proxy_assignments.insert("anthropic".into(), 0);
        s.shop_proxies.insert("a".into(), ShopMeta { key: "k".into(), ..Default::default() });
        swap_proxy(&mut s, "a", "a-new".into()).unwrap();
        assert_eq!(s.shop_proxies.get("a-new").map(|m| m.key.as_str()), Some("k"), "ключ магазина едет за записью");
        assert_eq!(s.proxies, vec!["a-new", "b"]);
        assert_eq!(s.proxy_url.as_deref(), Some("a-new"));
        assert_eq!(s.proxy_backups.get("a-new"), Some(&vec!["x".to_string()]));
        assert_eq!(s.proxy_labels.get("a-new").map(String::as_str), Some("Основной"));
        assert_eq!(s.proxy_assignments.get("anthropic"), Some(&0));
        // Резерв меняется в своём списке.
        swap_proxy(&mut s, "x", "x-new".into()).unwrap();
        assert_eq!(s.proxy_backups.get("a-new"), Some(&vec!["x-new".to_string()]));
        // Нельзя заменить на уже существующий, и нельзя заменить чужой.
        assert!(swap_proxy(&mut s, "b", "a-new".into()).is_err());
        assert!(swap_proxy(&mut s, "zzz", "q".into()).is_err());
    }

    #[test]
    fn auto_update_is_offered_once_to_existing_installs() {
        let fresh = Settings::default();
        assert_eq!(auto_update_state(&fresh), AutoUpdateState { enabled: false, offer: false }, "до мастера не предлагаем");
        let old = Settings { proxy_url: Some("http://1.2.3.4:80".into()), ..Settings::default() };
        let offer = !cfg!(target_os = "linux");
        assert_eq!(auto_update_state(&old), AutoUpdateState { enabled: false, offer });
        let declined = Settings { auto_update: Some(false), ..old.clone() };
        assert_eq!(auto_update_state(&declined), AutoUpdateState { enabled: false, offer: false });
        let on = Settings { auto_update: Some(true), ..old };
        assert_eq!(auto_update_state(&on), AutoUpdateState { enabled: true, offer: false });
        // Старый settings.json без поля читается как «не спрашивали».
        let s: Settings = serde_json::from_str(r#"{"proxy_url":"http://1.2.3.4:80"}"#).unwrap();
        assert_eq!(s.auto_update, None);
    }

    #[test]
    fn privacy_switches_default_to_on() {
        let s = Settings::default();
        assert_eq!(s.crash_reports, None);
        assert!(crash_reports_on(&s) && usage_stats_on(&s));
        let old: Settings = serde_json::from_str(r#"{"proxy_url":"http://1.2.3.4:80"}"#).unwrap();
        assert!(crash_reports_on(&old) && usage_stats_on(&old));
        assert_eq!(old.telemetry, TelemetryState::default());
        let off = Settings { crash_reports: Some(false), usage_stats: Some(false), ..old };
        assert!(!crash_reports_on(&off) && !usage_stats_on(&off));
        let p = privacy_state(&off);
        assert!(!p.crash_reports && !p.usage_stats && !p.auto_update);
        assert_eq!(p.offer, !cfg!(target_os = "linux"), "Linux: тихого обновления нет - и предложения");
    }

    #[test]
    fn whats_new_only_after_real_update() {
        assert!(just_updated(Some("0.7.1"), true, "0.8.0"));
        assert!(!just_updated(Some("0.8.0"), true, "0.8.0"), "повторный запуск");
        assert!(!just_updated(Some("0.9.0"), true, "0.8.0"), "откат версии");
        // Сборки до поля: обновлением считается только настроенная установка.
        assert!(just_updated(None, true, "0.8.0"));
        assert!(!just_updated(None, false, "0.8.0"), "первый запуск после установки");
    }

    fn claude_preset(kind: LaunchKind, exe_path: Option<&str>, app_id: Option<&str>) -> AppProfile {
        AppProfile {
            id: crate::claude_desktop::PROFILE_ID.into(),
            name: "Claude Desktop".into(),
            kind,
            exe_path: exe_path.map(str::to_owned),
            app_id: app_id.map(str::to_owned),
            process_names: vec!["Claude.exe".into()],
            enabled: false,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        }
    }

    #[test]
    fn adds_claude_preset_once_preserving_existing_profiles() {
        let custom = AppProfile {
            id: "custom-1".into(),
            name: "My application".into(),
            kind: LaunchKind::Custom,
            exe_path: Some(r"C:\Tools\My application.exe".into()),
            app_id: None,
            process_names: vec!["My application.exe".into()],
            enabled: true,
            builtin: false,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        };
        let codex = AppProfile {
            id: "codex".into(),
            name: "ChatGPT Codex".into(),
            kind: LaunchKind::Msix,
            exe_path: None,
            app_id: Some("OpenAI.Codex_2p2nqsd0c76g0!App".into()),
            process_names: vec!["ChatGPT.exe".into()],
            enabled: true,
            builtin: true,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        };
        let mut profiles = vec![custom, codex.clone()];
        let previous_profiles = serde_json::to_value(&profiles).unwrap();
        let claude = claude_preset(
            LaunchKind::Msix,
            Some(r"C:\WindowsApps\AnthropicPBC.Claude_2\app\Claude.exe"),
            Some("AnthropicPBC.Claude_fnn82j28hfe8t!Claude"),
        );
        let mut codex_preset = codex;
        codex_preset.enabled = false;
        let presets = vec![claude, codex_preset];

        assert!(merge_presets(&mut profiles, presets.clone()));
        assert_eq!(serde_json::to_value(&profiles[..2]).unwrap(), previous_profiles);
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[2].id, crate::claude_desktop::PROFILE_ID);
        assert!(profiles[2].builtin);
        assert!(!profiles[2].enabled);
        assert!(profiles[2].hidden, "Claude Desktop сам в список не попадает");
        assert!(!merge_presets(&mut profiles, presets));
        assert_eq!(profiles.len(), 3);
    }

    fn editor(id: &str, exe_path: Option<&str>, builtin: bool) -> AppProfile {
        AppProfile {
            id: id.into(),
            name: id.into(),
            kind: if builtin { LaunchKind::ExeFlag } else { LaunchKind::Custom },
            exe_path: exe_path.map(str::to_owned),
            app_id: None,
            process_names: vec!["Cursor.exe".into()],
            enabled: !builtin,
            builtin,
            hidden: false,
            proxy: None,
            full_proxy: None,
            no_proxy: false,
        }
    }

    /// Все встроенные, кроме Claude Desktop, ложатся в настройки, только
    /// когда программа найдена (у Codex на Windows - по AppID пакета).
    #[test]
    fn builtins_seed_only_when_installed_claude_always() {
        let mut codex = editor("codex", None, true);
        codex.kind = LaunchKind::Msix;
        let missing = vec![
            claude_preset(LaunchKind::Msix, None, None),
            editor("vscode", None, true),
            codex.clone(),
            editor("antigravity", None, true),
            editor(crate::apps::CURSOR_ID, None, true),
            editor(crate::apps::WINDSURF_ID, None, true),
            editor(crate::apps::TELEGRAM_ID, None, true),
        ];
        let mut profiles = Vec::new();
        assert!(merge_presets(&mut profiles, missing.clone()));
        let ids: Vec<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, [crate::claude_desktop::PROFILE_ID], "строка без программы - только у Claude Desktop");
        assert!(!merge_presets(&mut profiles, missing));

        // Поставили позже - строка появляется при следующем чтении.
        codex.app_id = Some("OpenAI.Codex_2p2nqsd0c76g0!App".into());
        let tg = editor(crate::apps::TELEGRAM_ID, Some(r"D:\Telegram Desktop\Telegram.exe"), true);
        assert!(merge_presets(&mut profiles, vec![codex, tg]));
        let ids: Vec<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, [crate::claude_desktop::PROFILE_ID, "codex", crate::apps::TELEGRAM_ID]);
        // Найденные - невыбранные: в «Есть на компьютере», не в списке.
        assert!(profiles.iter().all(|p| !p.enabled && p.hidden));
    }

    /// У людей с 1.0.0 строка Antigravity уже лежит в настройках, хотя
    /// программы нет. Её не удаляем и не меняем: интерфейс её прячет, а
    /// поставят программу - вернётся со своим выбором.
    #[test]
    fn saved_builtin_without_program_kept_as_is() {
        let mut saved = editor("antigravity", None, true);
        saved.enabled = true;
        saved.proxy = Some(2);
        saved.full_proxy = Some(true);
        let mut profiles = vec![claude_preset(LaunchKind::Msix, None, None), saved.clone()];
        let before = serde_json::to_value(&profiles).unwrap();
        assert!(!merge_presets(&mut profiles, vec![editor("antigravity", None, true)]));
        assert_eq!(serde_json::to_value(&profiles).unwrap(), before, "настройки на диске не трогаются");

        let exe = r"C:\Users\u\AppData\Local\Programs\Antigravity\Antigravity.exe";
        assert!(merge_presets(&mut profiles, vec![editor("antigravity", Some(exe), true)]));
        let ag = &profiles[1];
        assert_eq!(ag.exe_path.as_deref(), Some(exe));
        assert!(ag.enabled && ag.proxy == Some(2) && ag.full_proxy == Some(true), "выбор человека остаётся");
    }

    /// Telegram из Microsoft Store: сохранённый путь ведёт в папку прежней
    /// версии и после обновления пропадает. Строка берёт найденный путь,
    /// выбор человека остаётся. Пока сохранённый файл цел - путь не трогаем.
    #[test]
    fn builtin_path_refreshed_when_saved_file_is_gone() {
        let old = r"C:\Program Files\WindowsApps\TelegramMessengerLLP.TelegramDesktop_6.2.0.0_x64__t4vj0pshhgkwm\Telegram.exe";
        let new = r"C:\Program Files\WindowsApps\TelegramMessengerLLP.TelegramDesktop_6.3.4.0_x64__t4vj0pshhgkwm\Telegram.exe";
        let mut saved = editor(crate::apps::TELEGRAM_ID, Some(old), true);
        saved.enabled = true;
        saved.proxy = Some(2);
        let found = || vec![editor(crate::apps::TELEGRAM_ID, Some(new), true)];

        // Прежний файл на месте (например, второй Telegram) - ничего не меняем.
        let mut profiles = vec![saved.clone()];
        assert!(!merge_presets_with(&mut profiles, found(), &|_| true));
        assert_eq!(profiles[0].exe_path.as_deref(), Some(old));

        // Прежнего файла нет - путь найденный, включение и прокси - как были.
        assert!(merge_presets_with(&mut profiles, found(), &|p| p != old));
        assert_eq!(profiles[0].exe_path.as_deref(), Some(new));
        assert!(profiles[0].enabled && profiles[0].proxy == Some(2));
        assert!(!merge_presets_with(&mut profiles, found(), &|p| p != old), "второй раз менять нечего");

        // Поиск ничего не нашёл - сохранённый путь не стираем.
        let mut profiles = vec![saved];
        assert!(!merge_presets_with(&mut profiles, vec![editor(crate::apps::TELEGRAM_ID, None, true)], &|_| false));
        assert_eq!(profiles[0].exe_path.as_deref(), Some(old));
    }

    /// Перенос настроек с Mac на Windows: строка Codex пришла обычной
    /// программой, а здесь он из Microsoft Store. Когда Codex поставят,
    /// строка берёт способ запуска этой системы - иначе он не нашёлся бы.
    #[test]
    fn imported_builtin_takes_this_system_launch_kind() {
        let mut from_mac = editor("codex", None, true);
        from_mac.process_names = vec!["Codex".into(), "codex".into(), "node".into()];
        from_mac.enabled = true;
        let mut profiles = vec![from_mac];
        let mut here = editor("codex", None, true);
        here.kind = LaunchKind::Msix;
        here.app_id = Some("OpenAI.Codex_2p2nqsd0c76g0!App".into());
        here.process_names = vec!["ChatGPT.exe".into(), "codex.exe".into()];
        assert!(merge_presets(&mut profiles, vec![here.clone()]));
        assert_eq!(profiles[0].kind, LaunchKind::Msix);
        assert_eq!(profiles[0].app_id, here.app_id);
        assert_eq!(profiles[0].process_names, here.process_names);
        assert!(profiles[0].enabled, "выбор человека остаётся");
        assert!(!merge_presets(&mut profiles, vec![here]), "второй раз менять нечего");
    }

    #[test]
    fn cursor_and_windsurf_appear_only_when_installed() {
        let mut profiles = Vec::new();
        let missing = vec![
            editor(crate::apps::CURSOR_ID, None, true),
            editor(crate::apps::WINDSURF_ID, None, true),
        ];
        assert!(!merge_presets(&mut profiles, missing), "не стоят - строк «Не установлен» нет");
        assert!(profiles.is_empty());

        let cursor = r"C:\Users\Иван\AppData\Local\Programs\cursor\Cursor.exe";
        assert!(merge_presets(&mut profiles, vec![editor(crate::apps::CURSOR_ID, Some(cursor), true)]));
        assert_eq!(profiles.len(), 1);
        assert!(profiles[0].hidden && !profiles[0].enabled, "найдена, но не выбрана");
        // Удалили программу: в настройках строка остаётся, прячет её интерфейс.
        assert!(!merge_presets(&mut profiles, vec![editor(crate::apps::CURSOR_ID, None, true)]));
        assert_eq!(profiles.len(), 1);
    }

    #[test]
    fn preset_does_not_duplicate_own_app_with_same_file() {
        let own = editor("custom-1", Some(r"C:\Users\u\AppData\Local\Programs\cursor\Cursor.exe"), false);
        let mut profiles = vec![own.clone()];
        // Регистр важен только на Windows - здесь отличается лишь хвостом.
        let preset = editor(crate::apps::CURSOR_ID, Some(r"C:\Users\u\AppData\Local\Programs\cursor\Cursor.exe\"), true);
        assert!(merge_presets(&mut profiles, vec![preset.clone()]));
        assert_eq!(profiles.len(), 2);
        assert_eq!(serde_json::to_value(&profiles[0]).unwrap(), serde_json::to_value(&own).unwrap());
        assert!(profiles[1].hidden, "встроенная ложится убранной, своя строка остаётся");
        assert!(!merge_presets(&mut profiles, vec![preset]));
    }

    fn tg_row(enabled: bool) -> AppProfile {
        let mut p = editor(crate::apps::TELEGRAM_ID, Some(r"D:\Telegram Desktop\Telegram.exe"), true);
        p.enabled = enabled;
        p
    }

    /// Обновление с 1.0.0: строки, которые легли сами и которых человек не
    /// касался, уходят в «Есть на компьютере». Что включал, настраивал, чем
    /// пользовался - как было. Свои и уже убранные строки не трогаются.
    #[test]
    fn upgrade_hides_only_untouched_builtins() {
        let mut claude = claude_preset(LaunchKind::Msix, Some(r"C:\WindowsApps\Claude\Claude.exe"), None);
        claude.hidden = false;
        let vscode = editor("vscode", Some(r"C:\VS\Code.exe"), true);
        let mut codex = editor("codex", None, true);
        codex.enabled = true;
        let mut antigravity = editor("antigravity", Some(r"C:\AG\Antigravity.exe"), true);
        antigravity.proxy = Some(1);
        let cursor = editor(crate::apps::CURSOR_ID, Some(r"C:\Cursor\Cursor.exe"), true);
        let mut removed = editor(crate::apps::WINDSURF_ID, Some(r"C:\W\Devin.exe"), true);
        removed.hidden = true;
        let own = editor("custom-1", Some(r"C:\Tools\x.exe"), false);
        let mut s = Settings {
            app_profiles: vec![claude, vscode, codex, antigravity, cursor, removed, tg_row(false), own.clone()],
            ..Default::default()
        };
        // Политики Claude нет, через мост сейчас идёт только Cursor.
        let facts = crate::apps::UseFacts { via_bridge: vec![crate::apps::CURSOR_ID.into()], ..Default::default() };
        assert!(migrate_apps_choice(&mut s, &facts));
        assert_eq!(s.apps_choice_v, APPS_CHOICE_V);
        assert!(!s.apps_choice_tg_pending, "окно прокси Telegram не показывали - ждать нечего");
        let chosen: Vec<&str> = s.app_profiles.iter().filter(|p| !p.hidden).map(|p| p.id.as_str()).collect();
        assert_eq!(chosen, ["codex", "antigravity", crate::apps::CURSOR_ID, "custom-1"]);
        // Кроме «убрано» ничего не меняется: включение и прокси на месте.
        let ag = s.app_profiles.iter().find(|p| p.id == "antigravity").unwrap();
        assert_eq!(ag.proxy, Some(1));
        assert!(s.app_profiles.iter().find(|p| p.id == "codex").unwrap().enabled);
        assert_eq!(serde_json::to_value(s.app_profiles.last().unwrap()).unwrap(), serde_json::to_value(&own).unwrap());
    }

    /// Следы использования: политика Claude, ярлык «(proxy)», защита от
    /// утечек (Telegram, Codex, Claude), закреплённый прокси сервиса, патч
    /// Antigravity, телеметрия Claude, своя папка в раскладке.
    #[test]
    fn upgrade_keeps_rows_with_traces_of_use() {
        use crate::apps::UseFacts;
        let claude = {
            let mut c = claude_preset(LaunchKind::Msix, Some(r"C:\WindowsApps\Claude\Claude.exe"), None);
            c.hidden = false;
            c
        };
        let none = UseFacts::default();
        assert!(!none.used(&claude), "Claude Desktop без политики - не выбран");
        assert!(UseFacts { claude_policy: true, ..Default::default() }.used(&claude));
        assert!(UseFacts { assigned_groups: vec!["anthropic".into()], ..Default::default() }.used(&claude));
        let vscode = editor("vscode", Some(r"C:\VS\Code.exe"), true);
        assert!(!none.used(&vscode));
        assert!(UseFacts { shortcuts: vec!["vscode".into()], ..Default::default() }.used(&vscode));
        let ag = editor("antigravity", Some(r"C:\AG\Antigravity.exe"), true);
        assert!(UseFacts { antigravity_patch: true, ..Default::default() }.used(&ag));
        assert!(!UseFacts { antigravity_patch: true, ..Default::default() }.used(&vscode));
        let mut full = vscode.clone();
        full.full_proxy = Some(true);
        assert!(none.used(&full), "«весь трафик» настраивал человек");

        // Защита от утечек: у Codex и Claude - своя; правила не прочитались -
        // не знаем, оставляем всех, кому её ставят.
        let codex = editor("codex", None, true);
        assert!(!none.used(&codex));
        assert!(UseFacts { guards: vec!["codex".into()], ..Default::default() }.used(&codex));
        assert!(UseFacts { guards: vec!["claude".into()], ..Default::default() }.used(&claude));
        assert!(!UseFacts { guards: vec!["claude".into()], ..Default::default() }.used(&codex));
        let unknown = UseFacts { guards_unknown: true, ..Default::default() };
        assert!(unknown.used(&codex) && unknown.used(&claude) && unknown.used(&tg_row(false)));
        assert!(!unknown.used(&vscode), "VS Code защитой не закрывают");
        // «Не отправлять телеметрию» меняли - Claude Desktop настраивали.
        assert!(UseFacts { claude_telemetry_set: true, ..Default::default() }.used(&claude));
        // Своя папка в раскладке - строку раскладывал человек.
        assert!(UseFacts { own_folders: vec!["vscode".into()], ..Default::default() }.used(&vscode));

        // Telegram: защита от утечек - подключён. Открыт и идёт мимо моста -
        // не подключал. Окно прокси показывали, а Telegram закрыт - решим при
        // его запуске (пока строка остаётся).
        let tg = tg_row(false);
        assert!(!none.used(&tg));
        assert!(UseFacts { guards: vec!["telegram".into()], ..Default::default() }.used(&tg));
        let later = UseFacts { telegram_prompted: true, ..Default::default() };
        assert!(later.used(&tg) && later.telegram_later(&tg));
        assert!(!later.telegram_later(&vscode));
        let open = UseFacts { telegram_prompted: true, running: vec![crate::apps::TELEGRAM_ID.into()], ..Default::default() };
        assert!(!open.used(&tg) && !open.telegram_later(&tg));
        let through = UseFacts { via_bridge: vec![crate::apps::TELEGRAM_ID.into()], ..open };
        assert!(through.used(&tg) && !through.telegram_later(&tg), "идёт через мост - решено сразу");
        let guarded = UseFacts { telegram_prompted: true, guards: vec!["telegram".into()], ..Default::default() };
        assert!(guarded.used(&tg) && !guarded.telegram_later(&tg), "«Подключить» включает защиту - решено сразу");
    }

    /// Окно прокси Telegram показывали (в 1.0.0 - обычно автоподсказкой), он
    /// закрыт: строка остаётся с отметкой «решить при запуске». Открыли - идёт
    /// через мост: остаётся; мимо моста или через свой прокси: в «Есть на
    /// компьютере». Пока соединений нет - ждём.
    #[test]
    fn upgrade_defers_prompted_telegram_until_it_runs() {
        use crate::apps::{telegram_verdict, UseFacts};
        use crate::traffic::AppTraffic;
        let mut s = Settings { app_profiles: vec![tg_row(false)], telegram_prompted: true, ..Default::default() };
        assert!(migrate_apps_choice(&mut s, &UseFacts { telegram_prompted: true, ..Default::default() }));
        assert!(!s.app_profiles[0].hidden && s.apps_choice_tg_pending);

        let tg = &s.app_profiles[0];
        let t = |running: bool, via_bridge: u32, direct: u32, other: Option<&str>| AppTraffic {
            id: crate::apps::TELEGRAM_ID.into(),
            running,
            via_bridge,
            direct,
            other_proxy: other.map(str::to_string),
            ..Default::default()
        };
        assert_eq!(telegram_verdict(tg, None, false), None, "не открыт - ждём");
        assert_eq!(telegram_verdict(tg, Some(&t(false, 0, 0, None)), false), None);
        assert_eq!(telegram_verdict(tg, Some(&t(true, 0, 0, None)), false), None, "ещё не вышел в сеть");
        assert_eq!(telegram_verdict(tg, Some(&t(true, 3, 0, None)), false), Some(false), "через мост - наш");
        assert_eq!(telegram_verdict(tg, Some(&t(true, 0, 4, None)), false), Some(true), "напрямую - не выбирал");
        assert_eq!(telegram_verdict(tg, Some(&t(true, 0, 0, Some("127.0.0.1:1442"))), false), Some(true), "свой прокси");
        assert_eq!(telegram_verdict(tg, Some(&t(true, 0, 4, None)), true), Some(false), "защита - подключал");
        let mut removed = tg.clone();
        removed.hidden = true;
        assert_eq!(telegram_verdict(&removed, None, false), Some(false), "убрал сам - решено");
        let mut own_proxy = tg.clone();
        own_proxy.proxy = Some(1);
        assert_eq!(telegram_verdict(&own_proxy, Some(&t(true, 0, 4, None)), false), Some(false), "настраивал прокси строки");

        // Не показывали - отметки нет, решено сразу.
        let mut s = Settings { app_profiles: vec![tg_row(false)], ..Default::default() };
        assert!(migrate_apps_choice(&mut s, &UseFacts::default()));
        assert!(s.app_profiles[0].hidden && !s.apps_choice_tg_pending);
        let old: Settings = serde_json::from_str(r#"{"apps_choice_v": 1}"#).unwrap();
        assert!(!old.apps_choice_tg_pending, "поля нет - ждать нечего");
    }

    /// Своя папка в раскладке «Приложений» - след человека; умные папки
    /// раскладываются сами и следом не считаются.
    #[test]
    fn own_layout_folders_are_traces() {
        let layout = serde_json::json!({
            "view": "grid",
            "folders": [
                { "id": "ai", "name": "AI", "apps": ["claude-desktop", "codex"] },
                { "id": "f-1733", "name": "Работа", "apps": ["vscode", "telegram"] },
                { "id": "other", "name": "Другое", "apps": ["custom-1"] }
            ]
        });
        let s = Settings { apps_layout: Some(layout), ..Default::default() };
        let facts = crate::apps::UseFacts { own_folders: crate::apps::own_folder_apps(s.apps_layout.as_ref()), ..Default::default() };
        assert_eq!(facts.own_folders, ["vscode", "telegram"]);
        assert!(crate::apps::own_folder_apps(None).is_empty());
    }

    /// Переход - один раз: флаг стоит, в настройках 1.0.0 его нет. Новые
    /// люди (пустой список) тоже получают флаг. Новая программа после
    /// перехода ложится невыбранной, выбранные строки остаются.
    #[test]
    fn upgrade_runs_once() {
        let mut s = Settings::default();
        assert!(migrate_apps_choice(&mut s, &crate::apps::UseFacts::default()));
        assert_eq!(s.apps_choice_v, APPS_CHOICE_V);

        let old: Settings = serde_json::from_str(r#"{"telegram_prompted": true}"#).unwrap();
        assert_eq!(old.apps_choice_v, 0, "в настройках 1.0.0 флага нет");
        assert!(old.telegram_prompted, "поле старых версий читается как раньше");

        let mut s = Settings { app_profiles: vec![tg_row(false)], ..Default::default() };
        assert!(migrate_apps_choice(&mut s, &crate::apps::UseFacts::default()));
        assert!(s.app_profiles[0].hidden);
        crate::apps::choose(&mut s.app_profiles, crate::apps::TELEGRAM_ID).unwrap();
        assert!(!s.app_profiles[0].hidden, "выбор человека");
        let cursor = editor(crate::apps::CURSOR_ID, Some(r"C:\Cursor\Cursor.exe"), true);
        assert!(merge_presets(&mut s.app_profiles, vec![cursor]));
        assert!(!s.app_profiles[0].hidden && s.app_profiles[1].hidden);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.apps_choice_v, APPS_CHOICE_V, "флаг сохраняется: второй раз не прячем");
    }

    #[test]
    fn windsurf_row_follows_rename_to_devin() {
        let old = r"C:\Users\u\AppData\Local\Programs\Windsurf\Windsurf.exe";
        let new = r"C:\Users\u\AppData\Local\Programs\Windsurf\Devin.exe";
        let mut saved = editor(crate::apps::WINDSURF_ID, Some(old), true);
        saved.name = "Windsurf".into();
        saved.enabled = true;
        let mut profiles = vec![saved];
        let mut preset = editor(crate::apps::WINDSURF_ID, Some(new), true);
        preset.name = "Devin Desktop".into();
        assert!(merge_presets(&mut profiles, vec![preset.clone()]));
        assert_eq!(profiles[0].name, "Devin Desktop");
        assert_eq!(profiles[0].exe_path.as_deref(), Some(new));
        assert!(profiles[0].enabled, "выбор человека остаётся");
        assert!(!merge_presets(&mut profiles, vec![preset]), "второй раз менять нечего");
        // Программу не нашли - строку не трогаем.
        assert!(!merge_presets(&mut profiles, vec![editor(crate::apps::WINDSURF_ID, None, true)]));
        assert_eq!(profiles[0].name, "Devin Desktop");
    }

    #[test]
    fn site_proxy_follows_url_when_pool_changes() {
        let site = |proxy| SiteEntry { id: "s".into(), name: "s".into(), domains: vec!["x.com".into()], proxy, enabled: true };
        let mut s = Settings { sites: vec![site(Some(1)), site(Some(2)), site(None)], ..Default::default() };
        let old = vec!["a".to_string(), "b".into(), "c".into()];
        let new = vec!["b".to_string(), "a".into()];
        remap_assignments(&mut s, &old, &new);
        let got: Vec<Option<usize>> = s.sites.iter().map(|x| x.proxy).collect();
        assert_eq!(got, vec![Some(0), None, None], "тот же прокси по URL; удалённый - «Авто»");
    }

    #[test]
    fn refreshes_claude_installation_without_losing_enabled_choice() {
        let app_id = Some("AnthropicPBC.Claude_fnn82j28hfe8t!Claude");
        let mut installed = claude_preset(
            LaunchKind::Msix,
            Some(r"C:\WindowsApps\AnthropicPBC.Claude_1\app\Claude.exe"),
            app_id,
        );
        installed.enabled = true;
        let mut profiles = vec![installed];
        let changes = [
            claude_preset(
                LaunchKind::Msix,
                Some(r"C:\WindowsApps\AnthropicPBC.Claude_2\app\Claude.exe"),
                app_id,
            ),
            claude_preset(
                LaunchKind::ExeFlag,
                Some(r"C:\Users\Иван\AppData\Local\Claude\app-3.0\Claude.exe"),
                None,
            ),
            claude_preset(LaunchKind::Msix, None, None),
        ];

        for detected in changes {
            assert!(merge_presets(&mut profiles, vec![detected.clone()]));
            assert_eq!(profiles.len(), 1);
            assert_eq!(profiles[0].kind, detected.kind);
            assert_eq!(profiles[0].exe_path, detected.exe_path);
            assert_eq!(profiles[0].app_id, detected.app_id);
            assert!(profiles[0].enabled);
            assert!(profiles[0].builtin);
            assert_eq!(profiles[0].process_names, ["Claude.exe"]);
            assert!(!merge_presets(&mut profiles, vec![detected]));
        }
    }

    #[test]
    fn muted_alert_by_address_and_unmuted_when_alive() {
        let mut s = Settings::default();
        s.proxies = vec!["http://a:b@1.1.1.1:8000".into(), "http://u:p@193.8.114.42:8080".into()];
        set_alert_muted(&mut s, "http://u:p@193.8.114.42:8080", true).unwrap();
        assert_eq!(s.muted_proxy_alerts, vec!["193.8.114.42:8080".to_string()]);
        // Новый логин и пароль - тот же прокси, метка остаётся.
        s.proxies[1] = "http://x:y@193.8.114.42:8080".into();
        assert_eq!(muted_alert_urls(&s), vec!["http://x:y@193.8.114.42:8080".to_string()]);
        // Повторное скрытие не плодит дубли.
        set_alert_muted(&mut s, "http://x:y@193.8.114.42:8080", true).unwrap();
        assert_eq!(s.muted_proxy_alerts.len(), 1);
        // Живой другой прокси метку не трогает, живой этот - снимает.
        assert!(!unmute_alive(&mut s, &["http://a:b@1.1.1.1:8000".into()]));
        assert!(unmute_alive(&mut s, &["http://x:y@193.8.114.42:8080".into()]));
        assert!(muted_alert_urls(&s).is_empty());
        // Вернуть показ вручную.
        set_alert_muted(&mut s, "http://x:y@193.8.114.42:8080", true).unwrap();
        set_alert_muted(&mut s, "http://x:y@193.8.114.42:8080", false).unwrap();
        assert!(s.muted_proxy_alerts.is_empty());
    }

    #[test]
    fn muted_alert_dropped_with_proxy() {
        let mut s = Settings::default();
        s.proxies = vec!["http://a:b@1.1.1.1:8000".into(), "http://u:p@193.8.114.42:8080".into()];
        set_alert_muted(&mut s, "http://u:p@193.8.114.42:8080", true).unwrap();
        s.proxies.truncate(1);
        retain_labels(&mut s);
        assert!(s.muted_proxy_alerts.is_empty(), "удалённый прокси метку не держит");
    }
}
