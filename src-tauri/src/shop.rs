//! Купленный на сайте прокси: ссылка `clodhelper://add?key=<key>` со страницы
//! оплаты и запрос прокси у магазина по этому ключу.
//!
//! Ссылка сама ничего не добавляет: программа только запоминает ключ и
//! показывает окно «Добавить купленный прокси?». Добавляет человек кнопкой.
//!
//! Ключ - случайные 32 байта в base64url без `=` (ровно 43 символа). Любая
//! другая ссылка (другой хост, лишние параметры, кривой ключ) молча
//! игнорируется. Ключ и пароли прокси в журнал не пишутся.

use std::sync::Mutex;

use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::settings::{self, ShopMeta, UpsertItem};

/// Сервер магазина.
pub const SHOP_BASE: &str = "https://shop.clodhelper.com";
/// Кабинет покупателя на сайте: продление по ключу (ключ - после «#», на
/// сервер сайта не уходит).
pub const RENEW_BASE: &str = "https://clodhelper.com/buy/account/";
/// Событие главному окну: пришла ссылка, ключ ждёт в `shop_link_take`.
pub const LINK_EVENT: &str = "shop:link";
/// Сколько прокси берём из одного ответа (пул программы - до 5).
const MAX_PROXIES: usize = 5;

/// Ключ из последней ссылки, ещё не забранный окном. Окно может быть ещё не
/// загружено (холодный старт по ссылке), поэтому ключ ждёт здесь.
static PENDING: Mutex<Option<String>> = Mutex::new(None);

// ---------------------------------------------------------------- разбор

/// Ключ магазина: base64url без выравнивания, ровно 32 байта.
pub fn valid_key(key: &str) -> bool {
    key.len() == 43
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        // Строгое декодирование: «хвостовые» биты последнего символа - нули,
        // то есть у одного ключа ровно одна запись.
        && base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(key)
            .is_ok_and(|b| b.len() == 32)
}

/// Ключ из ссылки `clodhelper://add?key=<key>`, иначе None.
pub fn parse_link(link: &str) -> Option<String> {
    let u = url::Url::parse(link.trim()).ok()?;
    if u.scheme() != "clodhelper" {
        return None;
    }
    if !u.host_str().is_some_and(|h| h.eq_ignore_ascii_case("add")) {
        return None;
    }
    // Windows и браузеры иногда дописывают «/» перед «?».
    if !(u.path().is_empty() || u.path() == "/") {
        return None;
    }
    if !u.username().is_empty() || u.password().is_some() || u.port().is_some() || u.fragment().is_some() {
        return None;
    }
    let mut pairs = u.query_pairs();
    let (name, value) = pairs.next()?;
    if name != "key" || pairs.next().is_some() {
        return None;
    }
    let key = value.into_owned();
    valid_key(&key).then_some(key)
}

/// clodhelper://add... - ссылка на покупку, даже если ключ в ней битый.
fn is_add_link(link: &str) -> bool {
    let l = link.trim().to_ascii_lowercase();
    l.starts_with("clodhelper://add")
}

/// Ссылки от системы (холодный старт, вторая копия, macOS open URL):
/// годный ключ запомнить, показать окно и сказать ему об этом.
pub fn on_links<I, S>(app: &AppHandle, links: I)
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let links: Vec<String> = links.into_iter().map(|l| l.as_ref().to_string()).collect();
    let key = match links.iter().find_map(|l| parse_link(l)) {
        Some(k) => k,
        // Ссылка на покупку, но ключ битый (обрезал почтовик, скопировали не
        // целиком): окно скажет об этом, а не откроется молча. Пустой ключ -
        // знак «ссылка повреждена».
        None if links.iter().any(|l| is_add_link(l)) => String::new(),
        None => {
            tracing::info!("shop: ссылка не похожа на покупку, пропускаю");
            return;
        }
    };
    if let Ok(mut g) = PENDING.lock() {
        *g = Some(key);
    }
    tracing::info!("shop: пришла ссылка на купленный прокси");
    crate::show_main_window(app);
    let _ = app.emit_to("main", LINK_EVENT, ());
}

/// Забрать ключ из последней ссылки (один раз).
#[tauri::command]
pub fn shop_link_take() -> Option<String> {
    PENDING.lock().ok().and_then(|mut g| g.take())
}

// ---------------------------------------------------------------- магазин

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClaimProxy {
    /// `http://login:pass@ip:port` - то, что попадает в пул.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socks_url: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    /// Срок действия, ISO 8601.
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Claim {
    pub proxies: Vec<ClaimProxy>,
    #[serde(default)]
    pub email_masked: Option<String>,
}

fn base() -> String {
    #[cfg(debug_assertions)]
    if let Some(u) = std::env::var("CLOD_SHOP_URL").ok().filter(|s| !s.trim().is_empty()) {
        return u.trim().trim_end_matches('/').to_string();
    }
    SHOP_BASE.to_string()
}

/// Разобрать ответ магазина: оставить только прокси, которые программа
/// умеет добавить. Ни одного - ошибка.
pub fn parse_claim(body: &str) -> Result<Claim, String> {
    let mut c: Claim =
        serde_json::from_str(body).map_err(|_| "Магазин ответил непонятно. Попробуйте позже".to_string())?;
    c.proxies.retain(|p| crate::proxy::parse(&p.url).is_ok());
    c.proxies.truncate(MAX_PROXIES);
    for p in &mut c.proxies {
        p.url = p.url.trim().to_string();
        // Неправильный SOCKS не мешает добавить основной адрес.
        if p.socks_url.as_deref().is_some_and(|s| crate::proxy::parse(s).is_err()) {
            p.socks_url = None;
        }
    }
    if c.proxies.is_empty() {
        return Err("В ответе магазина нет прокси, которые можно добавить".into());
    }
    Ok(c)
}

fn status_error(code: u16) -> String {
    match code {
        404 => "Покупка по этой ссылке не найдена. Откройте ссылку из письма или со страницы оплаты ещё раз".into(),
        410 => "Срок этого прокси уже закончился".into(),
        429 => "Слишком много попыток. Подождите минуту и попробуйте ещё раз".into(),
        _ => format!("Магазин сейчас не отвечает (код {code}). Попробуйте позже"),
    }
}

/// Подставной ответ для отладки без сервера: `CLOD_SHOP_FAKE=1`.
#[cfg(debug_assertions)]
fn fake_claim() -> Option<Claim> {
    std::env::var("CLOD_SHOP_FAKE").ok().filter(|v| v == "1")?;
    Some(Claim {
        proxies: vec![ClaimProxy {
            url: "http://buyer:secret@203.0.113.10:8000".into(),
            socks_url: Some("socks5://buyer:secret@203.0.113.10:1080".into()),
            country: Some("FI".into()),
            label: Some("Финляндия".into()),
            expires_at: Some("2026-12-22T00:00:00Z".into()),
        }],
        email_masked: Some("b***@example.com".into()),
    })
}

/// Купленные прокси по ключу из ссылки. Напрямую, а если соединиться не
/// удалось - через мост (как статистика).
#[tauri::command]
pub async fn shop_claim(key: String) -> Result<Claim, String> {
    if !valid_key(&key) {
        return Err("Ссылка повреждена. Откройте её ещё раз со страницы оплаты".into());
    }
    #[cfg(debug_assertions)]
    if let Some(c) = fake_claim() {
        return Ok(c);
    }
    let (status, body) = fetch(&key).await?;
    if status != 200 {
        tracing::warn!("shop: ответ магазина {status}");
        return Err(status_error(status));
    }
    parse_claim(&body)
}

/// GET /v1/claim/<key>: код ответа и тело. Ошибка - только «нет связи».
async fn fetch(key: &str) -> Result<(u16, String), String> {
    let url = format!("{}/v1/claim/{key}", base());
    crate::telemetry::with_fallback(|c| {
        let url = url.clone();
        async move {
            let r = c.get(url).header("Accept", "application/json").send().await?;
            let status = r.status().as_u16();
            Ok((status, r.text().await?))
        }
    })
    .await
    .map_err(|_| {
        // Текст ошибки reqwest содержит адрес с ключом - его не показываем.
        tracing::warn!("shop: магазин недоступен");
        "Нет связи с магазином. Проверьте интернет и попробуйте ещё раз".to_string()
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddItem {
    pub url: String,
    #[serde(default)]
    pub label: Option<String>,
    /// Ключ покупки: хранится у прокси для сверки срока и «Продлить».
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
}

fn meta_of(it: &AddItem) -> Option<ShopMeta> {
    let key = it.key.as_deref().filter(|k| valid_key(k))?;
    Some(ShopMeta {
        key: key.to_string(),
        expires_at: it.expires_at.clone(),
        expired: false,
        checked_at: Some(unix_now()),
        reminded: None,
    })
}

/// «Добавить» в окне покупки: прокси в пул (тот же адрес - обновить на
/// месте, см. `settings::upsert_pool`), затем мост с новым пулом.
/// `make_primary` - первый купленный становится основным. Ответ - пул после
/// записи.
#[tauri::command]
pub async fn shop_add(items: Vec<AddItem>, make_primary: bool) -> Result<Vec<String>, String> {
    if items.is_empty() {
        return Err("Нечего добавлять".into());
    }
    for it in &items {
        crate::proxy::parse(&it.url)?;
    }
    let list: Vec<UpsertItem> = items
        .iter()
        .map(|i| UpsertItem { url: i.url.trim().to_string(), label: i.label.clone(), meta: meta_of(i) })
        .collect();
    let saved = settings::with_settings(|s| settings::upsert_pool(s, &list, make_primary).map(|_| ()))?;
    crate::commands::restart_with_pool(saved.proxy_url.clone().unwrap_or_default()).await?;
    Ok(settings::effective_proxies(&settings::load()))
}

/// Мастер: купленный прокси подставлен в поле. Ключ и срок запоминаются
/// заранее - мастер сам запишет прокси в пул; не дойдёт - запись уберётся
/// при следующей смене пула.
#[tauri::command(async)]
pub fn shop_remember(item: AddItem) -> Result<(), String> {
    crate::proxy::parse(&item.url)?;
    let Some(meta) = meta_of(&item) else { return Ok(()) };
    let url = item.url.trim().to_string();
    settings::with_settings(|s| {
        if let Some(l) = item.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            s.proxy_labels.entry(url.clone()).or_insert_with(|| l.to_string());
        }
        s.shop_proxies.insert(url, meta);
        Ok(())
    })
    .map(|_| ())
}

/// Что окну знать о прокси из магазина (без ключа).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ShopInfo {
    pub expires_at: Option<String>,
    pub expired: bool,
}

/// Прокси из магазина: URL → срок. Ключ сюда не попадает.
#[tauri::command(async)]
pub fn shop_meta_get() -> std::collections::HashMap<String, ShopInfo> {
    settings::load()
        .shop_proxies
        .into_iter()
        .map(|(u, m)| (u, ShopInfo { expires_at: m.expires_at, expired: m.expired }))
        .collect()
}

/// Страница продления в кабинете покупателя.
pub fn renew_url(key: &str) -> String {
    format!("{RENEW_BASE}#key={key}")
}

/// Данные магазина для прокси: по адресу из пула, а для уведомления в углу -
/// по host:port (логин и пароль в адрес окна уведомления не попадают).
fn meta_for<'a>(s: &'a settings::Settings, url: &str) -> Option<&'a ShopMeta> {
    s.shop_proxies.get(url).or_else(|| {
        let addr = settings::proxy_addr_key(url)?;
        s.shop_proxies
            .iter()
            .find(|(u, _)| settings::proxy_addr_key(u).as_deref() == Some(addr.as_str()))
            .map(|(_, m)| m)
    })
}

/// «Продлить»: кабинет покупателя в браузере. Ключ берётся из настроек и
/// окну не отдаётся.
#[tauri::command(async)]
pub fn shop_renew(app: AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let s = settings::load();
    let meta = meta_for(&s, &url).ok_or("Этот прокси куплен не в магазине Clod Helper")?;
    app.opener()
        .open_url(renew_url(&meta.key), None::<&str>)
        .map_err(|_| "Не получилось открыть браузер".to_string())
}

// ---------------------------------------------------------------- сверка срока

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Раз в сутки на ключ.
const CHECK_EVERY: u64 = 24 * 3600;
/// Перед напоминанием о сроке сверяем его заново, если сверяли дольше часа
/// назад: человек мог уже продлить, а программа узнала бы об этом только
/// через сутки и напомнила зря.
const REMIND_FRESH: u64 = 3600;

/// Напоминания о сроке сейчас не показываем: «Не беспокоить» или программа
/// отключена («Вернуть как было», `off`). Отключённая программа ничего не
/// просит - напоминание придёт после «Включить снова», если срок ещё близко.
fn reminders_silent(s: &settings::Settings, now: u64, off: bool) -> bool {
    off || settings::notices_quiet(s, now)
}

/// Ключи, срок которых пора сверить с магазином: раз в сутки; перед
/// напоминанием, если сверяли дольше часа назад (в тихом режиме и пока
/// программа отключена напоминание всё равно не покажем - магазин зря не
/// дёргаем); и один раз сразу после даты окончания: продлили в последний
/// день - узнаем об этом в течение часа, а не до суток спустя (всё это время
/// сбой прокси звался бы «Срок прокси закончился»).
pub fn keys_due(s: &settings::Settings, now: u64, off: bool) -> Vec<String> {
    let older = |m: &ShopMeta, gap: u64| m.checked_at.is_none_or(|t| now.saturating_sub(t) >= gap);
    let silent = reminders_silent(s, now, off);
    let before_reminder = |m: &ShopMeta| !silent && reminder_days(m, now).is_some() && older(m, REMIND_FRESH);
    let just_ended = |m: &ShopMeta| {
        m.expires_at.as_deref().and_then(iso_secs).is_some_and(|end| end <= now && m.checked_at.is_none_or(|t| t < end))
    };
    let mut keys: Vec<String> = s
        .shop_proxies
        .values()
        .filter(|m| older(m, CHECK_EVERY) || before_reminder(m) || just_ended(m))
        .map(|m| m.key.clone())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// Ответ магазина по ключу - в данные прокси с этим ключом. `None` - нет
/// связи или непонятный ответ: попробуем позже.
pub fn apply_check(s: &mut settings::Settings, key: &str, status: u16, body: &str, now: u64) {
    let claim = (status == 200).then(|| parse_claim(body).ok()).flatten();
    if status == 200 && claim.is_none() {
        return;
    }
    for (url, m) in s.shop_proxies.iter_mut().filter(|(_, m)| m.key == key) {
        m.checked_at = Some(now);
        match status {
            200 => {
                let c = claim.as_ref().expect("200 с разобранным ответом");
                let addr = settings::proxy_addr_key(url);
                if let Some(p) = c.proxies.iter().find(|p| settings::proxy_addr_key(&p.url) == addr) {
                    m.expires_at = p.expires_at.clone();
                    m.expired = false;
                }
            }
            410 => m.expired = true,
            // 404 и прочее: срок не трогаем, спросим через сутки.
            _ => {}
        }
    }
}

/// Сверка срока прокси из магазина: раз в час смотрим, каким ключам пора
/// (раз в сутки на ключ), и напоминаем о сроке, если он близко.
pub fn spawn_expiry_check(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
        loop {
            let due = keys_due(&settings::load(), unix_now(), crate::restore::is_off());
            for key in due {
                let Ok((status, body)) = fetch(&key).await else { continue };
                let _ = settings::with_settings_strict(|s| {
                    apply_check(s, &key, status, &body, unix_now());
                    Ok(())
                });
            }
            remind(&app);
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    });
}

// ---------------------------------------------------------------- напоминания о сроке

/// Уведомления в углу о сроке купленного прокси: «скоро закончится» и сбой
/// прокси, у которого срок уже вышел. Обе с кнопкой «Продлить».
pub const TOAST_EXPIRING: &str = "proxy-expiring";
pub const TOAST_EXPIRED: &str = "proxy-expired";

/// За сколько дней до срока напоминаем.
const REMIND_DAYS: [u8; 2] = [3, 1];
/// Подпись карточки - две строки по 226 px. Имя прокси должно уместиться на
/// первой строке вместе с «Прокси » и « не» (около 60 px): тогда остальное
/// («работает до 22 сентября 2027», «работает. Продлите, и связь вернётся»)
/// целиком на второй, и дата не прячется за обрезкой. Замерено на стенде.
const NAME_PX: u32 = 160;

/// Напоминание о сроке уже показали: о каком сроке и за сколько дней (меньший
/// из показанных порогов). Срок продлили - он другой, и о новом напомним снова.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Reminded {
    pub expires_at: String,
    pub days: u8,
}

/// Срок из магазина (ISO 8601: «2026-12-22T00:00:00Z», с долями секунды, со
/// сдвигом «+03:00» или одна дата) в секунды Unix. Без пояса - UTC.
pub fn iso_secs(s: &str) -> Option<u64> {
    let s = s.trim();
    let num = |t: Option<&str>| -> Option<i64> {
        let t = t?;
        if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        t.parse().ok()
    };
    let (y, mo, d) = (num(s.get(0..4))?, num(s.get(5..7))?, num(s.get(8..10))?);
    if s.get(4..5) != Some("-") || s.get(7..8) != Some("-") || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    let mut secs = crate::claude_chats_export::days_from_civil(y, mo as u32, d as u32) * 86_400;
    let rest = s.get(10..)?;
    if !rest.is_empty() {
        let t = rest.strip_prefix(['T', 't', ' '])?;
        let (h, mi) = (num(t.get(0..2))?, num(t.get(3..5))?);
        if t.get(2..3) != Some(":") || h > 23 || mi > 59 {
            return None;
        }
        let mut tail = t.get(5..)?;
        let mut sec = 0;
        if let Some(r) = tail.strip_prefix(':') {
            sec = num(r.get(0..2))?;
            tail = r.get(2..)?;
        }
        if let Some(r) = tail.strip_prefix('.') {
            let n = r.bytes().take_while(u8::is_ascii_digit).count();
            if n == 0 {
                return None;
            }
            tail = r.get(n..)?;
        }
        let offset = match tail {
            "" | "Z" | "z" => 0,
            z => {
                let sign = match z.get(0..1)? {
                    "+" => 1,
                    "-" => -1,
                    _ => return None,
                };
                let z = z.get(1..)?;
                let (oh, om) = match z.len() {
                    2 => (num(Some(z))?, 0),
                    4 => (num(z.get(0..2))?, num(z.get(2..4))?),
                    5 if z.get(2..3) == Some(":") => (num(z.get(0..2))?, num(z.get(3..5))?),
                    _ => return None,
                };
                sign * (oh * 3600 + om * 60)
            }
        };
        if sec > 60 {
            return None;
        }
        secs += h * 3600 + mi * 60 + sec - offset;
    }
    u64::try_from(secs).ok()
}

/// Срок прокси уже вышел: магазин так ответил или дата позади.
pub fn is_expired(m: &ShopMeta, now: u64) -> bool {
    m.expired || m.expires_at.as_deref().and_then(iso_secs).is_some_and(|end| end <= now)
}

/// Прокси с этим адресом (как его отдаёт мост, пароль скрыт) куплен в
/// магазине, и срок у него вышел. Ответ - host:port для «Продлить».
pub fn expired_addr(s: &settings::Settings, url: &str, now: u64) -> Option<String> {
    let addr = settings::proxy_addr_key(url)?;
    s.shop_proxies
        .iter()
        .any(|(u, m)| settings::proxy_addr_key(u).as_deref() == Some(addr.as_str()) && is_expired(m, now))
        .then_some(addr)
}

/// За сколько дней напомнить об этом сроке сейчас (3 или 1) и когда он
/// кончается. None - ещё рано, срок уже вышел или об этом пороге уже напоминали.
pub fn reminder_days(m: &ShopMeta, now: u64) -> Option<(u8, u64)> {
    if m.expired {
        return None;
    }
    let exp = m.expires_at.as_deref()?;
    let end = iso_secs(exp)?;
    let left = end.checked_sub(now).filter(|&l| l > 0)?;
    let days = REMIND_DAYS.into_iter().filter(|&d| left <= u64::from(d) * 86_400).min()?;
    let told = m.reminded.as_ref().is_some_and(|r| r.expires_at == exp && r.days <= days);
    (!told).then_some((days, end))
}

/// Напоминание, которое пора показать.
#[derive(Debug, Clone, PartialEq)]
pub struct Reminder {
    /// Прокси одной покупки с этим сроком (адреса из настроек).
    pub urls: Vec<String>,
    pub expires_at: String,
    pub end: u64,
    pub days: u8,
}

/// Самое срочное напоминание. Прокси одной покупки с одним сроком - одним
/// уведомлением: несколько подряд перебивали бы друг друга в углу.
pub fn next_reminder(s: &settings::Settings, now: u64) -> Option<Reminder> {
    let mut due: Vec<(&String, &ShopMeta, u8, u64)> = s
        .shop_proxies
        .iter()
        .filter_map(|(u, m)| reminder_days(m, now).map(|(d, end)| (u, m, d, end)))
        .collect();
    due.sort_by(|a, b| a.3.cmp(&b.3).then_with(|| a.0.cmp(b.0)));
    let &(_, first, days, end) = due.first()?;
    let urls = due
        .iter()
        .filter(|(_, m, ..)| m.key == first.key && m.expires_at == first.expires_at)
        .map(|(u, ..)| (*u).clone())
        .collect();
    Some(Reminder { urls, expires_at: first.expires_at.clone()?, end, days })
}

/// Напоминание показали: об этом пороге этого срока больше не напоминать.
pub fn mark_reminded(s: &mut settings::Settings, r: &Reminder) {
    for u in &r.urls {
        if let Some(m) = s.shop_proxies.get_mut(u).filter(|m| m.expires_at.as_deref() == Some(r.expires_at.as_str())) {
            m.reminded = Some(Reminded { expires_at: r.expires_at.clone(), days: r.days });
        }
    }
}

const MONTHS: [&str; 12] =
    ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];

/// «22 декабря» по местному времени (`offset` - сдвиг от UTC, с), год - только
/// если не текущий. Как срок в списке прокси. Пробелы неразрывные: дата не
/// рвётся между строками подписи.
pub fn date_ru(end: u64, now: u64, offset: i64) -> String {
    let local = |t: u64| u64::try_from(t as i64 + offset).unwrap_or(0);
    let (y, m, d, ..) = crate::claude_chats_export::civil(local(end));
    let (ny, ..) = crate::claude_chats_export::civil(local(now));
    let month = MONTHS[(m as usize).clamp(1, 12) - 1];
    if y == ny {
        format!("{d}\u{a0}{month}")
    } else {
        format!("{d}\u{a0}{month}\u{a0}{y}")
    }
}

/// Ширина имени в подписи (шрифт 12 px) с запасом. Шрифт системный, поэтому
/// не точно, а по группам знаков: узкие, обычные, широкие (заглавные, «ш»,
/// «ж», «m» и т.п.). Ширина группы - по самым широким её буквам и цифрам.
fn name_px(name: &str) -> u32 {
    name.chars()
        .map(|c| match c {
            ' ' | '\u{a0}' | '.' | ',' | ':' | ';' | '!' | '\'' | '|' | '/' | '(' | ')' | '[' | ']' | 'i' | 'j' | 'l'
            | 'I' | 'f' | 't' | 'r' | '1' | 'г' | 'т' => 5,
            'ж' | 'м' | 'ш' | 'щ' | 'ю' | 'ы' | 'ф' | 'm' | 'w' => 11,
            c if c.is_uppercase() || c == '@' || c == '%' => 12,
            c if c.is_ascii() || ('\u{400}'..='\u{4ff}').contains(&c) => 8,
            // Значки, иероглифы и прочее.
            _ => 16,
        })
        .sum()
}

/// Имя прокси в подпись: пустое или слишком широкое (подпись не влезет в две
/// строки, и дата спрячется) - без имени.
fn sub_with_name(name: Option<&str>, with: impl Fn(&str) -> String, without: String) -> String {
    match name.map(str::trim).filter(|n| !n.is_empty() && name_px(n) <= NAME_PX) {
        Some(n) => with(n),
        None => without,
    }
}

/// Напоминание о сроке: заголовок и строка под ним. `names` - прокси одной
/// покупки с этим сроком.
pub fn reminder_text(days: u8, date: &str, names: &[String]) -> (String, String) {
    let title = if days <= 1 { "Последний день прокси" } else { "Пора продлить прокси" };
    let sub = match names {
        [one] => sub_with_name(Some(one), |n| format!("Прокси {n} работает до {date}"), format!("Прокси работает до {date}")),
        [] => format!("Прокси работает до {date}"),
        many => format!("{} прокси работают до {date}", many.len()),
    };
    (title.to_string(), sub)
}

/// Сбой прокси, у которого вышел срок: заголовок и строка под ним.
pub fn expired_text(name: Option<&str>) -> (String, String) {
    const TAIL: &str = "не работает. Продлите, и связь вернётся";
    let sub = sub_with_name(name, |n| format!("Прокси {n} {TAIL}"), format!("Прокси {TAIL}"));
    ("Срок прокси закончился".to_string(), sub)
}

/// Напоминание, которое пора показать прямо сейчас. Программа отключена -
/// ничего: и не показываем, и не отмечаем показанным.
pub fn reminder_now(s: &settings::Settings, now: u64, off: bool) -> Option<Reminder> {
    if off {
        return None;
    }
    next_reminder(s, now)
}

/// Напомнить о сроке, если пора. Показали - запомнить, чтобы не повторять.
/// «Не беспокоить», программа отключена или окно не создалось - попробуем
/// через час.
fn remind(app: &AppHandle) {
    let now = unix_now();
    let s = settings::load();
    let Some(r) = reminder_now(&s, now, crate::restore::is_off()) else { return };
    let names: Vec<String> = r.urls.iter().map(|u| crate::conn_log::display_name(&s.proxy_labels, u)).collect();
    let date = date_ru(r.end, now, crate::claude_chats_export::utc_offset());
    let (title, sub) = reminder_text(r.days, &date, &names);
    let addr = r.urls.first().and_then(|u| settings::proxy_addr_key(u)).unwrap_or_default();
    let shown = crate::update_notify::show_toast_renew(app, TOAST_EXPIRING, &title, &sub, &addr);
    if shown == crate::update_notify::ToastOutcome::Shown {
        let _ = settings::with_settings_strict(|s| {
            mark_reminded(s, &r);
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA";

    #[test]
    fn key_is_strict_base64url_of_32_bytes() {
        assert_eq!(KEY.len(), 43);
        assert!(valid_key(KEY));
        assert!(valid_key(&"A".repeat(43)));
        assert!(valid_key(&"_-".repeat(21).chars().chain("A".chars()).collect::<String>()));
        // Длина
        assert!(!valid_key(&KEY[..42]));
        assert!(!valid_key(&format!("{KEY}A")));
        assert!(!valid_key(""));
        // Выравнивание и чужие алфавиты
        assert!(!valid_key(&format!("{}=", &KEY[..42])));
        assert!(!valid_key(&format!("+{}", &KEY[1..])));
        assert!(!valid_key(&format!("/{}", &KEY[1..])));
        assert!(!valid_key(&format!("%{}", &KEY[1..])));
        assert!(!valid_key(&format!("ж{}", &KEY[2..])));
        // Последний символ с ненулевыми лишними битами - не каноничная запись
        assert!(!valid_key(&format!("{}B", &KEY[..42])));
    }

    #[test]
    fn parses_good_links() {
        let k = Some(KEY.to_string());
        assert_eq!(parse_link(&format!("clodhelper://add?key={KEY}")), k);
        assert_eq!(parse_link(&format!("clodhelper://add/?key={KEY}")), k);
        assert_eq!(parse_link(&format!("CLODHELPER://ADD?key={KEY}")), k);
        assert_eq!(parse_link(&format!("  clodhelper://add?key={KEY}\n")), k);
    }

    #[test]
    fn ignores_other_links() {
        for l in [
            format!("clodhelper://remove?key={KEY}"),
            format!("clodhelper://add/x?key={KEY}"),
            format!("clodhelper://add?key={KEY}&proxy=http://evil:1"),
            format!("clodhelper://add?proxy=http://evil:1&key={KEY}"),
            format!("clodhelper://add?key={KEY}&key={KEY}"),
            format!("clodhelper://add?Key={KEY}"),
            format!("clodhelper://add?key={KEY}#x"),
            format!("clodhelper://add:80?key={KEY}"),
            format!("clodhelper://u:p@add?key={KEY}"),
            format!("clodhelper://add.evil.com?key={KEY}"),
            format!("https://add?key={KEY}"),
            format!("clodhelperx://add?key={KEY}"),
            "clodhelper://add?key=short".into(),
            "clodhelper://add?key=".into(),
            "clodhelper://add".into(),
            "clodhelper:add?key=x".into(),
            "".into(),
            "--tray".into(),
        ] {
            assert_eq!(parse_link(&l), None, "{l}");
        }
        // Ключ с %-кодированием «+» после декодирования не base64url
        assert_eq!(parse_link(&format!("clodhelper://add?key=%2B{}", &KEY[1..])), None);
    }

    #[test]
    fn take_returns_key_once() {
        *PENDING.lock().unwrap() = Some(KEY.into());
        assert_eq!(shop_link_take(), Some(KEY.to_string()));
        assert_eq!(shop_link_take(), None);
    }

    #[test]
    fn claim_keeps_only_usable_proxies() {
        let body = r#"{
            "proxies": [
                { "url": "http://login:pass@185.68.187.138:8000", "socks_url": "socks5://login:pass@185.68.187.138:1080",
                  "country": "FI", "label": "Финляндия", "expires_at": "2026-12-22T00:00:00Z", "extra": 1 },
                { "url": "ftp://x:y@1.2.3.4:21", "country": "DE" },
                { "url": "http://a:b@5.6.7.8:3128", "socks_url": "not a proxy" }
            ],
            "email_masked": "m***@mail.ru"
        }"#;
        let c = parse_claim(body).unwrap();
        assert_eq!(c.proxies.len(), 2);
        assert_eq!(c.proxies[0].country.as_deref(), Some("FI"));
        assert_eq!(c.proxies[0].expires_at.as_deref(), Some("2026-12-22T00:00:00Z"));
        assert_eq!(c.proxies[1].url, "http://a:b@5.6.7.8:3128");
        assert_eq!(c.proxies[1].socks_url, None);
        assert_eq!(c.proxies[1].country, None);
        assert_eq!(c.email_masked.as_deref(), Some("m***@mail.ru"));
    }

    #[test]
    fn damaged_purchase_link_is_still_recognised() {
        assert!(is_add_link("clodhelper://add?key=short"));
        assert!(is_add_link(" ClodHelper://ADD/?key="));
        assert!(!is_add_link("clodhelper://other"));
        assert!(!is_add_link("https://clodhelper.com/add"));
        assert_eq!(parse_link("clodhelper://add?key=short"), None);
    }

    #[test]
    fn claim_errors() {
        assert!(parse_claim("not json").is_err());
        assert!(parse_claim(r#"{"proxies": []}"#).is_err());
        assert!(parse_claim(r#"{"proxies": [{"url": "nonsense"}]}"#).is_err());
        let many: Vec<String> = (1..=7).map(|i| format!(r#"{{"url":"http://u:p@10.0.0.{i}:8000"}}"#)).collect();
        let c = parse_claim(&format!(r#"{{"proxies":[{}]}}"#, many.join(","))).unwrap();
        assert_eq!(c.proxies.len(), MAX_PROXIES);
    }

    #[test]
    fn status_messages_have_no_dashes() {
        for code in [404, 410, 429, 500] {
            let m = status_error(code);
            assert!(!m.contains('—') && !m.contains('–'), "{m}");
        }
    }

    fn shop_settings() -> settings::Settings {
        let mut s = settings::Settings::default();
        let url = "http://buyer:pw@45.142.7.19:8000".to_string();
        s.proxies = vec![url.clone()];
        s.shop_proxies.insert(
            url,
            ShopMeta { key: KEY.into(), expires_at: Some("2026-12-15T00:00:00Z".into()), checked_at: Some(1_000), ..Default::default() },
        );
        s
    }

    #[test]
    fn expiry_is_checked_once_a_day_per_key() {
        let s = shop_settings();
        assert!(keys_due(&s, 1_000 + 3600, false).is_empty());
        assert_eq!(keys_due(&s, 1_000 + CHECK_EVERY, false), vec![KEY.to_string()]);
        let mut never = s.clone();
        never.shop_proxies.values_mut().for_each(|m| m.checked_at = None);
        assert_eq!(keys_due(&never, 0, false), vec![KEY.to_string()]);
    }

    #[test]
    fn expiry_check_updates_term_and_expired_flag() {
        let url = "http://buyer:pw@45.142.7.19:8000";
        // Продлили: новый срок.
        let mut s = shop_settings();
        let body = r#"{"proxies":[{"url":"http://buyer:pw@45.142.7.19:8000","expires_at":"2027-01-15T00:00:00Z"}]}"#;
        apply_check(&mut s, KEY, 200, body, 5_000);
        let m = &s.shop_proxies[url];
        assert_eq!(m.expires_at.as_deref(), Some("2027-01-15T00:00:00Z"));
        assert_eq!(m.checked_at, Some(5_000));
        // Срок кончился.
        apply_check(&mut s, KEY, 410, "", 6_000);
        assert!(s.shop_proxies[url].expired);
        // Непонятный ответ - ничего не трогаем, спросим через час.
        let mut s = shop_settings();
        apply_check(&mut s, KEY, 200, "not json", 7_000);
        assert_eq!(s.shop_proxies[url].checked_at, Some(1_000));
        // Чужой ключ - не наш прокси.
        apply_check(&mut s, &"A".repeat(43), 410, "", 8_000);
        assert!(!s.shop_proxies[url].expired);
    }

    #[test]
    fn renew_link_carries_key_after_hash() {
        assert_eq!(renew_url(KEY), format!("https://clodhelper.com/buy/account/#key={KEY}"));
    }

    #[test]
    fn meta_only_for_valid_key() {
        let it = |key: Option<&str>| AddItem {
            url: "http://a:b@1.2.3.4:8000".into(),
            label: None,
            key: key.map(Into::into),
            expires_at: Some("2026-12-15T00:00:00Z".into()),
        };
        assert!(meta_of(&it(None)).is_none());
        assert!(meta_of(&it(Some("bad"))).is_none());
        let m = meta_of(&it(Some(KEY))).unwrap();
        assert_eq!(m.key, KEY);
        assert_eq!(m.expires_at.as_deref(), Some("2026-12-15T00:00:00Z"));
    }

    #[tokio::test]
    async fn claim_rejects_bad_key_without_network() {
        assert!(shop_claim("bad".into()).await.is_err());
    }

    const DAY: u64 = 86_400;
    /// 2026-12-22T00:00:00Z
    const END: u64 = 1_797_897_600;

    fn meta(exp: &str) -> ShopMeta {
        ShopMeta { key: KEY.into(), expires_at: Some(exp.into()), checked_at: Some(1_000), ..Default::default() }
    }

    #[test]
    fn shop_dates_parse() {
        assert_eq!(iso_secs("2026-12-22T00:00:00Z"), Some(END));
        assert_eq!(iso_secs("2026-12-22"), Some(END));
        assert_eq!(iso_secs(" 2026-12-22T00:00:00.000Z "), Some(END));
        assert_eq!(iso_secs("2026-12-22T00:00"), Some(END));
        assert_eq!(iso_secs("2026-12-22T03:00:00+03:00"), Some(END));
        assert_eq!(iso_secs("2026-12-21T19:00:00-0500"), Some(END));
        assert_eq!(iso_secs("2026-12-22 01:30:15+01"), Some(END + 30 * 60 + 15));
        for bad in [
            "",
            "скоро",
            "2026-13-01",
            "2026-12-32",
            "22.12.2026",
            "1969-12-31",
            "2026-12-22T25:00:00Z",
            "2026-12-22T00:00:00X",
            "2026-12-22T00:00:00.Z",
            "2026-12-22T00:00:00+3",
            "2026-12-22Tж",
        ] {
            assert_eq!(iso_secs(bad), None, "{bad}");
        }
    }

    #[test]
    fn expiry_date_is_local_and_russian() {
        let now = END - 2 * DAY;
        assert_eq!(date_ru(END, now, 3 * 3600), "22\u{a0}декабря");
        // Последний час 21-го по UTC - уже 22-е по Москве.
        assert_eq!(date_ru(END - 3600, now, 3 * 3600), "22\u{a0}декабря");
        assert_eq!(date_ru(END - 3600, now, 0), "21\u{a0}декабря");
        // Другой год - с годом, как в списке прокси.
        let jan = iso_secs("2027-01-01T12:00:00Z").unwrap();
        assert_eq!(date_ru(jan, now, 3 * 3600), "1\u{a0}января\u{a0}2027");
        assert_eq!(date_ru(jan, jan - 3600, 3 * 3600), "1\u{a0}января");
    }

    #[test]
    fn reminders_come_three_days_and_one_day_before() {
        let m = meta("2026-12-22T00:00:00Z");
        assert_eq!(reminder_days(&m, END - 4 * DAY), None, "рано");
        assert_eq!(reminder_days(&m, END - 3 * DAY), Some((3, END)));
        assert_eq!(reminder_days(&m, END - 2 * DAY), Some((3, END)));
        assert_eq!(reminder_days(&m, END - DAY), Some((1, END)));
        assert_eq!(reminder_days(&m, END - 60), Some((1, END)));
        assert_eq!(reminder_days(&m, END), None, "срок вышел - об этом скажет сбой, не напоминание");
        // За 3 дня уже напомнили: за 3 молчим, за день скажем.
        let mut told = m.clone();
        told.reminded = Some(Reminded { expires_at: "2026-12-22T00:00:00Z".into(), days: 3 });
        assert_eq!(reminder_days(&told, END - 2 * DAY), None);
        assert_eq!(reminder_days(&told, END - DAY + 1), Some((1, END)));
        told.reminded = Some(Reminded { expires_at: "2026-12-22T00:00:00Z".into(), days: 1 });
        assert_eq!(reminder_days(&told, END - 60), None);
        // Продлили: срок другой - о нём напомним снова.
        told.expires_at = Some("2027-01-22T00:00:00Z".into());
        let end2 = iso_secs("2027-01-22T00:00:00Z").unwrap();
        assert_eq!(reminder_days(&told, end2 - 2 * DAY), Some((3, end2)));
        // Магазин сказал «срок закончился», срока нет или он непонятный - молчим.
        let mut gone = m.clone();
        gone.expired = true;
        assert_eq!(reminder_days(&gone, END - DAY), None);
        assert_eq!(reminder_days(&ShopMeta { key: KEY.into(), ..Default::default() }, END - DAY), None);
        assert_eq!(reminder_days(&meta("скоро"), END - DAY), None);
    }

    #[test]
    fn one_reminder_per_purchase_most_urgent_first() {
        let (a, b, c) = ("http://u:p@10.0.0.1:8000", "http://u:p@10.0.0.2:8000", "http://u:p@10.0.0.3:8000");
        let mut s = settings::Settings::default();
        s.shop_proxies.insert(a.into(), meta("2026-12-22T00:00:00Z"));
        s.shop_proxies.insert(b.into(), meta("2026-12-22T00:00:00Z"));
        let mut other = meta("2026-12-23T00:00:00Z");
        other.key = "B".repeat(43);
        s.shop_proxies.insert(c.into(), other);
        let now = END - 2 * DAY;
        // Два прокси одной покупки - одно уведомление.
        let r = next_reminder(&s, now).unwrap();
        assert_eq!(r.urls, vec![a.to_string(), b.to_string()]);
        assert_eq!((r.days, r.end, r.expires_at.as_str()), (3, END, "2026-12-22T00:00:00Z"));
        mark_reminded(&mut s, &r);
        // Дальше - другая покупка, о первой больше не напоминаем.
        let r2 = next_reminder(&s, now).unwrap();
        assert_eq!(r2.urls, vec![c.to_string()]);
        mark_reminded(&mut s, &r2);
        assert_eq!(next_reminder(&s, now), None);
        // За день до срока - ещё раз, обоим прокси первой покупки.
        assert_eq!(next_reminder(&s, END - DAY / 2).map(|r| (r.urls.len(), r.days)), Some((2, 1)));
    }

    #[test]
    fn switched_off_program_does_not_remind() {
        let mut s = settings::Settings::default();
        let mut m = meta("2026-12-22T00:00:00Z");
        let now = END - 2 * DAY;
        m.checked_at = Some(now - 2 * 3600);
        s.shop_proxies.insert("http://u:p@10.0.0.1:8000".into(), m);
        // Программа отключена («Вернуть как было»): напоминания нет и
        // магазин перед ним не спрашиваем.
        assert_eq!(reminder_now(&s, now, true), None);
        assert!(keys_due(&s, now, true).is_empty());
        // Срок сверяется как обычно, раз в сутки.
        s.shop_proxies.values_mut().for_each(|m| m.checked_at = Some(now - CHECK_EVERY));
        assert_eq!(keys_due(&s, now, true), vec![KEY.to_string()]);
        // Показанным не отмечено: включили снова - напоминание придёт.
        assert!(s.shop_proxies.values().all(|m| m.reminded.is_none()));
        let r = reminder_now(&s, now, false).expect("включена - напоминаем");
        assert_eq!((r.days, r.end), (3, END));
    }

    #[test]
    fn term_is_rechecked_right_before_a_reminder() {
        let mut s = settings::Settings::default();
        let mut m = meta("2026-12-22T00:00:00Z");
        let now = END - 2 * DAY;
        m.checked_at = Some(now - 2 * 3600);
        s.shop_proxies.insert("http://u:p@10.0.0.1:8000".into(), m);
        // Пора напоминать, а сверяли два часа назад: вдруг уже продлили.
        assert_eq!(keys_due(&s, now, false), vec![KEY.to_string()]);
        // Сверяли только что - магазин не дёргаем.
        s.shop_proxies.values_mut().for_each(|m| m.checked_at = Some(now - 60));
        assert!(keys_due(&s, now, false).is_empty());
        // «Не беспокоить»: напоминание всё равно не покажем - магазин каждый
        // час не спрашиваем, хватит сверки раз в сутки.
        s.shop_proxies.values_mut().for_each(|m| m.checked_at = Some(now - 2 * 3600));
        s.notices_quiet_until = Some(u64::MAX);
        assert!(keys_due(&s, now, false).is_empty());
        s.shop_proxies.values_mut().for_each(|m| m.checked_at = Some(now - CHECK_EVERY));
        assert_eq!(keys_due(&s, now, false), vec![KEY.to_string()]);
        // Тихий режим закончился - снова сверяем перед напоминанием.
        s.notices_quiet_until = Some(now);
        s.shop_proxies.values_mut().for_each(|m| m.checked_at = Some(now - 2 * 3600));
        assert_eq!(keys_due(&s, now, false), vec![KEY.to_string()]);
        // Уже напомнили - обычная сверка раз в сутки.
        s.shop_proxies.values_mut().for_each(|m| {
            m.reminded = Some(Reminded { expires_at: "2026-12-22T00:00:00Z".into(), days: 3 });
        });
        assert!(keys_due(&s, now, false).is_empty());
    }

    #[test]
    fn term_is_rechecked_once_right_after_it_ends() {
        let mut s = settings::Settings::default();
        let mut m = meta("2026-12-22T00:00:00Z");
        // Напомнили за день и тогда же сверили; человек продлил позже.
        m.checked_at = Some(END - 20 * 3600);
        m.reminded = Some(Reminded { expires_at: "2026-12-22T00:00:00Z".into(), days: 1 });
        s.shop_proxies.insert("http://u:p@10.0.0.1:8000".into(), m);
        assert!(keys_due(&s, END - 60, false).is_empty(), "до даты - ждём обычной сверки");
        // Дата прошла, а сверяли до неё: спросить магазин сразу, не через сутки.
        assert_eq!(keys_due(&s, END, false), vec![KEY.to_string()]);
        assert_eq!(keys_due(&s, END + 3600, false), vec![KEY.to_string()]);
        // Сверили после даты - дальше раз в сутки, даже если магазин срок не сдвинул.
        apply_check(&mut s, KEY, 410, "", END + 3600);
        assert!(keys_due(&s, END + 2 * 3600, false).is_empty());
        // Продлили: новый срок, о старом забыли.
        let body = r#"{"proxies":[{"url":"http://u:p@10.0.0.1:8000","expires_at":"2027-01-22T00:00:00Z"}]}"#;
        s.shop_proxies.values_mut().for_each(|m| m.checked_at = Some(END - 20 * 3600));
        apply_check(&mut s, KEY, 200, body, END + 600);
        assert!(keys_due(&s, END + 2 * 3600, false).is_empty());
        assert!(!is_expired(&s.shop_proxies["http://u:p@10.0.0.1:8000"], END + 2 * 3600));
    }

    #[test]
    fn reminded_mark_survives_settings_file() {
        let old: ShopMeta = serde_json::from_str(r#"{"key":"k","expires_at":"2026-12-22T00:00:00Z"}"#).unwrap();
        assert_eq!(old.reminded, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("reminded"));
        let mut m = meta("2026-12-22T00:00:00Z");
        m.reminded = Some(Reminded { expires_at: "2026-12-22T00:00:00Z".into(), days: 1 });
        let back: ShopMeta = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn expiry_texts_are_short_and_plain() {
        let (t, s) = reminder_text(3, "22 декабря", &["Финляндия".into()]);
        assert_eq!((t.as_str(), s.as_str()), ("Пора продлить прокси", "Прокси Финляндия работает до 22 декабря"));
        assert_eq!(reminder_text(1, "22 декабря", &["Финляндия".into()]).0, "Последний день прокси");
        assert_eq!(reminder_text(3, "22 декабря", &["a".into(), "b".into()]).1, "2 прокси работают до 22 декабря");
        // Длинное имя не раздувает подпись.
        let long = "о".repeat(60);
        assert_eq!(reminder_text(3, "22 декабря", std::slice::from_ref(&long)).1, "Прокси работает до 22 декабря");
        let (t, s) = expired_text(Some("Финляндия"));
        assert_eq!((t.as_str(), s.as_str()), ("Срок прокси закончился", "Прокси Финляндия не работает. Продлите, и связь вернётся"));
        assert!(!expired_text(Some(&long)).1.contains(&long));
        assert_eq!(expired_text(Some("  ")).1, "Прокси не работает. Продлите, и связь вернётся");
        for (t, s) in [
            reminder_text(1, "22 сентября 2027", &["45.142.7.19:8000".into()]),
            expired_text(Some("45.142.7.19:8000")),
            expired_text(None),
        ] {
            for x in [&t, &s] {
                assert!(!x.contains('\u{2014}') && !x.contains('\u{2013}') && !x.contains('\u{2192}'), "{x}");
            }
        }
    }

    /// Самые широкие имена, которые ещё попадают в подпись. Тот же список - в
    /// tests/ui/v110-expiry.spec.ts: там проверяется, что подпись с ними
    /// умещается в две строки и дата видна.
    const WIDEST_NAMES: [&str; 8] = [
        "Финляндия основной",
        "255.255.255.255:65535",
        "[2001:db8::1]:8000",
        "ЖЖЖЖЖЖ ЖЖЖЖЖЖ",
        "ЮЮЮЮЮЮЮЮЮЮЮЮЮ",
        "WWWWWWWWWWWWW",
        "mmmmmmmmmmmmmm",
        "щщщщщщщщщщщщщщ",
    ];

    #[test]
    fn name_is_kept_only_while_the_date_stays_visible() {
        let date = "22\u{a0}сентября\u{a0}2027";
        for n in WIDEST_NAMES {
            assert_eq!(reminder_text(3, date, &[n.into()]).1, format!("Прокси {n} работает до {date}"));
            assert_eq!(expired_text(Some(n)).1, format!("Прокси {n} не работает. Продлите, и связь вернётся"));
        }
        // С этими именами подпись на стенде вылезала за две строки.
        for n in [
            "Финляндия основной для работы и",
            "Финляндия основной для работы и дома",
            "proxy-fi-helsinki-01.example.com:8000",
            "[2001:db8:85a3::8a2e:370:7334]:8000",
            "МОСКВА ОСНОВНОЙ РАБОЧИЙ 1",
            "ЮЮЮЮЮЮЮЮЮЮЮЮЮЮ",
            "mmmmmmmmmmmmmmmmmmmmmmmm",
        ] {
            assert_eq!(reminder_text(3, date, &[n.into()]).1, format!("Прокси работает до {date}"), "{n}");
            assert_eq!(expired_text(Some(n)).1, "Прокси не работает. Продлите, и связь вернётся", "{n}");
        }
    }

    #[test]
    fn expired_proxy_is_found_by_bridge_address() {
        let mut s = shop_settings();
        let end = iso_secs("2026-12-15T00:00:00Z").unwrap();
        // Мост отдаёт адрес со скрытым паролем.
        let masked = "http://buyer:****@45.142.7.19:8000";
        assert_eq!(expired_addr(&s, masked, end - 60), None, "срок ещё не вышел");
        assert_eq!(expired_addr(&s, masked, end).as_deref(), Some("45.142.7.19:8000"));
        assert_eq!(expired_addr(&s, "http://u:****@10.0.0.9:8000", end + DAY), None, "куплен не в магазине");
        // Магазин сказал «срок закончился» - верим и до даты.
        s.shop_proxies.values_mut().for_each(|m| m.expired = true);
        assert_eq!(expired_addr(&s, masked, end - DAY).as_deref(), Some("45.142.7.19:8000"));
    }

    #[test]
    fn renew_finds_purchase_by_url_or_address() {
        let s = shop_settings();
        assert_eq!(meta_for(&s, "http://buyer:pw@45.142.7.19:8000").map(|m| m.key.as_str()), Some(KEY));
        // Из уведомления в углу приходит только host:port.
        assert_eq!(meta_for(&s, "45.142.7.19:8000").map(|m| m.key.as_str()), Some(KEY));
        assert!(meta_for(&s, "45.142.7.19:9000").is_none());
        assert!(meta_for(&s, "").is_none());
    }
}
