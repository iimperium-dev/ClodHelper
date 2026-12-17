import { invoke } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import type { ProxyIntent } from "./proxyCause";
import type {
  SettingsExportResult,
  SettingsImportMode,
  SettingsImportPreview,
  SettingsImportResult,
  AppProfileStatus,
  AppSettings,
  BridgeFileIssue,
  ChatsArchive,
  ChatsExportProgress,
  WipeResult,
  WipeRunning,
  WipeScan,
  BridgeHealth,
  BridgeVersions,
  TelegramStatus,
  AppTraffic,
  FoundApp,
  PrivacyReport,
  UpdateInfo,
  AutoUpdateState,
  PrivacyKey,
  PrivacyState,
  BrowserPolicyStatus,
  LeakGuardStatus,
  AutostartState,
  BridgeTaskStatus,
  ClaudeProxyStatus,
  GlobalProxyEnv,
  ProxyCheckResult,
  ProxyPing,
  ReachResult,
  VpnStatus,
  VpnFallback,
  ProxyUsage,
  ProxySpeed,
  ShimStatus,
  ShimTestResult,
  ShortcutTarget,
  WizardInstallResult,
  WizardBrowser,
  SiteEntry,
  SitesStatus,
  SiteRoute,
  SeenHosts,
  SystemPacStatus,
  BrowserProxyExtensions,
  BypassApp,
  ConnectionEvent,
  NoticeItem,
  BannerView,
  SitesScope,
  StoreOrphan,
} from "./types";

export async function checkProxy(url: string): Promise<ProxyCheckResult> {
  return invoke<ProxyCheckResult>("check_proxy", { url });
}

/** Установка нового мастера одним вызовом: мост, автозапуск и честная проверка. */
export async function wizardInstall(proxyUrl: string): Promise<WizardInstallResult> {
  return invoke<WizardInstallResult>("wizard_install", { proxyUrl });
}

/** Мастер: подключить Claude Desktop (без переменных терминала). ok false - не вышло, error - почему. */
export function wizardConnectClaude(): Promise<{ ok: boolean; running: boolean; error?: string | null }> {
  return invoke<{ ok: boolean; running: boolean; error?: string | null }>("wizard_connect_claude");
}

/** Сайты claude.ai и chatgpt.com в браузере - через мост, можно включить или нельзя. */
export function wizardBrowser(): Promise<WizardBrowser> {
  return invoke<WizardBrowser>("wizard_browser");
}

/**
 * Включить сайты в браузере. mode - выбор на шаге мастера: all - во всех
 * браузерах, selected - только в browsers (домены из «Сайтов»); без него -
 * режим из «Сайтов». Ошибка - текст для человека.
 */
export function wizardBrowserEnable(mode?: "all" | "selected", browsers?: string[]): Promise<WizardBrowser> {
  return invoke<WizardBrowser>("wizard_browser_enable", { mode: mode ?? null, browsers: browsers ?? null });
}

/** macOS: открыть «Объекты входа» в Системных настройках. */
export function openLoginItems(): Promise<void> {
  return invoke<void>("open_login_items");
}

// ─── Shim control ────────────────────────────────────────────────

export async function shimStatus(): Promise<ShimStatus> {
  return invoke<ShimStatus>("shim_status");
}

export async function shimStart(): Promise<void> {
  return invoke<void>("shim_start");
}

export async function shimStop(): Promise<number> {
  return invoke<number>("shim_stop");
}

/** Остановить мост на время: minutes - через сколько включить сам, null - без таймера.
 *  Таймер живёт в программе (работает и при закрытом окне). Повторный вызов при уже
 *  идущей паузе просто переставляет таймер (так делается «+15 мин»). */
export async function bridgePauseFor(minutes: number | null): Promise<{ resume_at: number | null }> {
  return invoke<{ resume_at: number | null }>("bridge_pause", { minutes });
}

/** Текущая пауза (resume_at - мс эпохи, null - без таймера) или null, если паузы нет. */
export async function bridgePauseGet(): Promise<{ resume_at: number | null } | null> {
  return invoke<{ resume_at: number | null } | null>("bridge_pause_get");
}

export async function shimRestart(): Promise<void> {
  return invoke<void>("shim_restart");
}

export async function shimTest(): Promise<ShimTestResult> {
  return invoke<ShimTestResult>("shim_test");
}

export async function shimScriptPath(): Promise<string | null> {
  return invoke<string | null>("shim_script_path");
}

// ─── Settings ────────────────────────────────────────────────────

export async function settingsGet(): Promise<AppSettings> {
  return invoke<AppSettings>("settings_get");
}

// ─── App profiles ────────────────────────────────────────────────

export async function appsList(): Promise<AppProfileStatus[]> {
  return invoke<AppProfileStatus[]>("apps_list");
}

/** Иконки программ: путь .app → data-URL PNG (macOS; кэшируются в бэкенде). */
export function appsIcons(paths: string[]): Promise<Record<string, string>> {
  return invoke<Record<string, string>>("apps_icons", { paths });
}

/** Настройки приложения: свой прокси (null - «Авто») и «весь трафик». */
export function appsSettingsSet(
  id: string,
  proxy: number | null,
  fullProxy: boolean | null,
): Promise<AppProfileStatus[]> {
  return invoke<AppProfileStatus[]>("apps_settings_set", { id, proxy, fullProxy });
}

/** Раскладка «Приложений» (вид, папки, порядок). */
export function appsLayoutGet(): Promise<unknown> {
  return invoke<unknown>("apps_layout_get");
}

export function appsLayoutSet(layout: unknown): Promise<void> {
  return invoke<void>("apps_layout_set", { layout });
}

/** Поиск установленных программ по названию (Spotlight, macOS). */
export function appsSearch(query: string): Promise<FoundApp[]> {
  return invoke<FoundApp[]>("apps_search", { query });
}

/** Через мост ли идёт каждое приложение - по живым соединениям (macOS). */
export function appsTraffic(): Promise<AppTraffic[]> {
  return invoke<AppTraffic[]>("apps_traffic");
}

/** Открыть в браузере страницу расширения, перехватившего прокси. */
export function appsOpenExtension(id: string, extId: string): Promise<void> {
  return invoke<void>("apps_open_extension", { id, extId });
}

/** Закрыть приложение, открытое мимо моста, и открыть через мост. */
export function appsRelaunch(id: string): Promise<void> {
  return invoke<void>("apps_relaunch", { id });
}

export function telegramStatus(): Promise<TelegramStatus> {
  return invoke<TelegramStatus>("telegram_status");
}

/** Открыть в Telegram окно «Добавить прокси» с SOCKS-входом моста. */
export function telegramSetup(): Promise<TelegramStatus> {
  return invoke<TelegramStatus>("telegram_setup");
}

export function claudeProxyStatus(): Promise<ClaudeProxyStatus> {
  return invoke<ClaudeProxyStatus>("claude_proxy_status");
}

export function claudeProxyEnable(): Promise<ClaudeProxyStatus> {
  return invoke<ClaudeProxyStatus>("claude_proxy_enable");
}

export function claudeProxyDisable(): Promise<ClaudeProxyStatus> {
  return invoke<ClaudeProxyStatus>("claude_proxy_disable");
}

export async function appsAddCustom(
  name: string,
  exePath: string,
): Promise<AppProfileStatus[]> {
  return invoke<AppProfileStatus[]>("apps_add_custom", { name, exePath });
}

/**
 * Добавить найденную программу в список: строка мастера и «Добавить» в «Есть
 * на компьютере» - один путь. Подключение (окно прокси Telegram, Claude
 * Desktop, перезапуск через мост) - следом своими командами (lib/addApp.ts).
 */
export function appsAddBuiltin(id: string): Promise<AppProfileStatus[]> {
  return invoke<AppProfileStatus[]>("apps_add_builtin", { id });
}

/**
 * Программа из магазина с окном на движке Edge (WhatsApp): одно окно прав
 * Windows - настройка ведёт её в мост. Отказ - ошибка «Разрешение не дано».
 */
export function appsStoreRouteApply(id: string): Promise<AppProfileStatus[]> {
  return invoke<AppProfileStatus[]>("apps_store_route_apply", { id });
}

/**
 * Проверить, какие прокси пускают программу из магазина (после смены прокси
 * в её настройках). Выбор не меняется - только пометки «не пускает».
 */
export function appsStoreProbe(id: string): Promise<AppProfileStatus[]> {
  return invoke<AppProfileStatus[]>("apps_store_probe", { id });
}

/** Наши настройки Windows без своей строки в «Приложениях» (или без моста). */
export function appsStoreOrphans(): Promise<StoreOrphan[]> {
  return invoke<StoreOrphan[]>("apps_store_orphans");
}

/** Снять такие настройки: одно окно прав Windows. */
export function appsStoreOrphansClear(ids: string[]): Promise<StoreOrphan[]> {
  return invoke<StoreOrphan[]>("apps_store_orphans_clear", { ids });
}

/** Программы, у которых без моста нет связи (для подписей паузы). */
export function appsStoreBridgeOnly(): Promise<string[]> {
  return invoke<string[]>("apps_store_bridge_only");
}

export async function appsRemove(id: string): Promise<AppProfileStatus[]> {
  return invoke<AppProfileStatus[]>("apps_remove", { id });
}

export async function appsLaunch(id: string): Promise<void> {
  return invoke<void>("apps_launch", { id });
}

export async function appsCreateShortcut(
  id: string,
  target: ShortcutTarget,
): Promise<string> {
  return invoke<string>("apps_create_shortcut", { id, target });
}

/** Режим «Без прокси»: ярлык на рабочем столе ставится и убирается вместе с ним. */
export async function appsNoProxySet(id: string, on: boolean): Promise<AppProfileStatus[]> {
  return invoke<AppProfileStatus[]>("apps_no_proxy_set", { id, on });
}

// ─── Global proxy env (главный выключатель) ──────────────────────

export async function globalProxyEnv(): Promise<GlobalProxyEnv> {
  return invoke<GlobalProxyEnv>("global_proxy_env");
}

/** Включить системное проксирование: HTTP(S)_PROXY → мост (User scope). */
export async function setGlobalProxyEnv(): Promise<GlobalProxyEnv> {
  return invoke<GlobalProxyEnv>("set_global_proxy_env");
}

export async function clearGlobalProxyEnv(): Promise<GlobalProxyEnv> {
  return invoke<GlobalProxyEnv>("clear_global_proxy_env");
}

// ─── Автозапуск моста (Планировщик задач) ────────────────────────

export async function bridgeTaskStatus(): Promise<BridgeTaskStatus> {
  return invoke<BridgeTaskStatus>("bridge_task_status");
}

export async function bridgeTaskRegister(): Promise<BridgeTaskStatus> {
  return invoke<BridgeTaskStatus>("bridge_task_register");
}

// ─── Мост: /healthz и маршрутизация ──────────────────────────────

/** Живые счётчики моста. Кидает, если мост не отвечает или старый (python). */
export async function bridgeHealth(): Promise<BridgeHealth> {
  return invoke<BridgeHealth>("bridge_health");
}

/** Установленный exe моста - легаси-python (без /healthz)? Кэшируется по mtime. */
export async function bridgeExeLegacy(): Promise<boolean> {
  return invoke<boolean>("bridge_exe_legacy");
}

/** Автозапуск приложения при входе (Windows - реестр, macOS - SMAppService). */
export async function autostartGet(): Promise<AutostartState> {
  return invoke<AutostartState>("autostart_get");
}

export async function autostartSet(enabled: boolean): Promise<AutostartState> {
  return invoke<AutostartState>("autostart_set", { enabled });
}

/** Версии установленного и встроенного моста. */
export async function bridgeVersions(): Promise<BridgeVersions> {
  return invoke<BridgeVersions>("bridge_versions");
}

export async function bridgeSetRouteMode(mode: "smart" | "all"): Promise<void> {
  return invoke<void>("bridge_set_route_mode", { mode });
}

/** Обновить установленный мост из ресурсов приложения (stop → copy → start). */
export async function bridgeUpdate(): Promise<string> {
  return invoke<string>("bridge_update");
}

// ─── Прокси-пул ──────────────────────────────────────────────────

/** Пул прокси (1..5 URL, [0] - основной). */
export async function proxiesGet(): Promise<string[]> {
  return invoke<string[]>("proxies_get");
}

/** Заменить пул: валидация + перерегистрация задачи + рестарт моста. */
export async function proxiesSet(urls: string[]): Promise<string[]> {
  return invoke<string[]>("proxies_set", { urls });
}

export async function proxyAssignmentsGet(): Promise<Record<string, number>> {
  return invoke<Record<string, number>>("proxy_assignments_get");
}

/** Как мост взял новые правила: перечитал сам (открытые соединения живы),
    перезапустился или не работает (правила возьмёт его запуск). */
export type BridgeApply = "nothing" | "reload" | "restart";

export async function proxyAssignmentsSet(
  assignments: Record<string, number>,
): Promise<BridgeApply> {
  return invoke<BridgeApply>("proxy_assignments_set", { assignments });
}

// ─── Сайты через прокси ──────────────────────────────────────────

export function sitesGet(): Promise<SiteEntry[]> {
  return invoke<SiteEntry[]>("sites_get");
}

/** Сохранить сайты: мост подхватит их сам за ~2 с, без перезапуска. */
export function sitesSet(sites: SiteEntry[]): Promise<SiteEntry[]> {
  return invoke<SiteEntry[]>("sites_set", { sites });
}

/** «https://www.x.com/…» → «x.com»; null - не похоже на адрес сайта. */
export function sitesNormalize(input: string): Promise<string | null> {
  return invoke<string | null>("sites_normalize", { input });
}

/** Куда пойдёт адрес или ссылка: решает мост по тому же правилу, что применяет к трафику. */
export function siteRoute(input: string): Promise<SiteRoute> {
  return invoke<SiteRoute>("site_route", { input });
}

export function sitesStatus(): Promise<SitesStatus> {
  return invoke<SitesStatus>("sites_status");
}

/** «Подсмотреть»: хосты со входа сайтов с момента since (часы моста, мс). */
/** reset - начать запись «Подсмотреть» с чистого листа. */
export function sitesHosts(since: number, reset = false): Promise<SeenHosts> {
  return invoke<SeenHosts>("sites_hosts", { since, reset });
}

/** Запись «Подсмотреть»: на её время весь трафик браузеров - через мост. */
export function sitesPeek(active: boolean): Promise<void> {
  return invoke<void>("sites_peek", { active });
}

/** Где работают сайты: во всех браузерах или только в выбранных. */
export function sitesScopeGet(): Promise<SitesScope> {
  return invoke<SitesScope>("sites_scope_get");
}

/** selected=false - во всех; true - только в browsers (домены политик). Одно окно UAC. */
export function sitesScopeSet(selected: boolean, browsers: string[]): Promise<SitesScope> {
  return invoke<SitesScope>("sites_scope_set", { selected, browsers });
}

/** «Не трогать эти браузеры»: список, кандидаты, добавление по exe, сохранение. */
export function sitesBypassGet(): Promise<BypassApp[]> {
  return invoke<BypassApp[]>("sites_bypass_get");
}

export function sitesBypassCandidates(): Promise<BypassApp[]> {
  return invoke<BypassApp[]>("sites_bypass_candidates");
}

export function sitesBypassFromExe(path: string): Promise<BypassApp> {
  return invoke<BypassApp>("sites_bypass_from_exe", { path });
}

export function sitesBypassSet(apps: BypassApp[]): Promise<BypassApp[]> {
  return invoke<BypassApp[]>("sites_bypass_set", { apps });
}

/** Расширения-перехватчики прокси во всех установленных Chromium-браузерах. */
export function sitesProxyExtensions(): Promise<BrowserProxyExtensions[]> {
  return invoke<BrowserProxyExtensions[]>("sites_proxy_extensions");
}

export function sitesOpenExtension(path: string, extId: string): Promise<void> {
  return invoke<void>("sites_open_extension", { path, extId });
}

export function systemPacStatus(): Promise<SystemPacStatus> {
  return invoke<SystemPacStatus>("system_pac_status");
}

export function systemPacSet(enable: boolean): Promise<SystemPacStatus> {
  return invoke<SystemPacStatus>("system_pac_set", { enable });
}

/** Замер скорости одного прокси (4 загрузки разом, вместе до 25 МБ, до 8 с). */
export function proxySpeedtest(url: string): Promise<ProxySpeed> {
  return invoke<ProxySpeed>("proxy_speedtest", { url });
}

/** Проверка всего пула (параллельно): пинг и маленький запрос через каждый
    прокси. deep - ещё и не замирает ли соединение (128 КБ через прокси):
    только по действию человека, в фоне это лишний трафик. */
export async function proxiesPing(deep = false): Promise<ProxyPing[]> {
  return invoke<ProxyPing[]>("proxies_ping", { deep });
}

/** Заменить прокси на новый (новый логин или пароль) на том же месте. */
export async function proxyReplace(old: string, next: string): Promise<string[]> {
  return invoke<string[]>("proxy_replace", { old, new: next });
}

/** Что идёт через мост: Claude Desktop, приложения, браузеры, сайты, переменные. */
export async function proxyUsage(): Promise<ProxyUsage> {
  return invoke<ProxyUsage>("proxy_usage");
}

/** Включён ли VPN рядом с мостом. */
export async function vpnStatus(): Promise<VpnStatus> {
  return invoke<VpnStatus>("vpn_status");
}

/** Открыть Happ ссылкой с правилом «к этим прокси - напрямую». Хосты не
    запоминаются: после подтверждения человека - vpnHappAdded. */
export async function vpnHappAdd(hosts: string[]): Promise<void> {
  return invoke("vpn_happ_add", { hosts });
}

/** Человек подтвердил, что правило в Happ добавлено: запомнить хосты.
    В 1.1.0 окно её не зовёт (кнопки «Добавил» в «Как добавить в Happ» нет):
    оставлена на потом. Только она ведёт к точному состоянию excluded_in_happ
    («прокси в исключениях Happ»); без неё есть лишь догадка happ_rule_maybe. */
export function vpnHappAdded(hosts: string[]): Promise<VpnFallback> {
  return invoke<VpnFallback>("vpn_happ_added", { hosts });
}

/** Запасной путь к прокси через VPN: состояние. */
export function vpnFallbackGet(): Promise<VpnFallback> {
  return invoke<VpnFallback>("vpn_fallback_get");
}

/** Включить или выключить запасной путь (мост берёт без перезапуска). */
export function vpnFallbackSet(enabled: boolean): Promise<VpnFallback> {
  return invoke<VpnFallback>("vpn_fallback_set", { enabled });
}

/** Забыть правило Happ «напрямую» и прошлые неудачи через VPN (vpn_reset):
    мост снова пробует прокси через Happ. */
export function vpnFallbackHappForget(): Promise<VpnFallback> {
  return invoke<VpnFallback>("vpn_fallback_happ_forget");
}

/** «Проверка по шагам»: есть ли выход в интернет напрямую, мимо моста и прокси. */
export function internetCheck(): Promise<ReachResult> {
  return invoke<ReachResult>("internet_check");
}

/** «Проверка по шагам»: открывается ли сайт Claude через мост (через прокси Claude). */
export function claudeReach(): Promise<ReachResult> {
  return invoke<ReachResult>("claude_reach");
}

/** Блокируется ли телеметрия Claude (Sentry, Datadog). */
export async function claudeTelemetryGet(): Promise<boolean> {
  return invoke<boolean>("claude_telemetry_get");
}

/** Блокируется ли реклама и счётчики Google в браузерах с «Сайтами». */
export async function googleAdsGet(): Promise<boolean> {
  return invoke<boolean>("google_ads_get");
}

/** Включить/выключить блокировку рекламы Google (без перезапуска моста). */
export async function googleAdsSet(on: boolean): Promise<boolean> {
  return invoke<boolean>("google_ads_set", { on });
}

/** Включить/выключить блокировку телеметрии Claude (без перезапуска моста). */
export async function claudeTelemetrySet(on: boolean): Promise<boolean> {
  return invoke<boolean>("claude_telemetry_set", { on });
}

/** Состояние патча региона Antigravity. */
export interface AntigravityStatus {
  installed: boolean;
  enabled: boolean;
  has_targets: boolean;
  /** Эта версия программы поддаётся патчу (нашлась проверка или правка уже стоит). */
  supported: boolean;
  patched: boolean;
  running: boolean;
}

/** Состояние патча региона Antigravity (установлен, включён, наложен, запущен). */
export async function antigravityStatus(): Promise<AntigravityStatus> {
  return invoke<AntigravityStatus>("antigravity_status");
}

/** Включён ли патч региона Antigravity. */
export async function antigravityPatchGet(): Promise<boolean> {
  return invoke<boolean>("antigravity_patch_get");
}

/** Включить/выключить патч региона Antigravity (накладывает или откатывает файлы). */
export async function antigravityPatchSet(on: boolean): Promise<AntigravityStatus> {
  return invoke<AntigravityStatus>("antigravity_patch_set", { on });
}

/** Имена (тэги) прокси: URL → имя. */
export async function proxyLabelsGet(): Promise<Record<string, string>> {
  return invoke<Record<string, string>>("proxy_labels_get");
}

/** URL прокси, о поломке которых не предупреждаем (человек скрыл). */
export async function proxyAlertsMutedGet(): Promise<string[]> {
  return invoke<string[]>("proxy_alerts_muted_get");
}

/** Скрыть (mute) или вернуть предупреждение «не отвечает» о прокси. */
export async function proxyAlertMute(url: string, mute: boolean): Promise<string[]> {
  return invoke<string[]>("proxy_alert_mute", { url, mute });
}

/** Проблема с файлом моста (удалён антивирусом); null - всё в порядке. */
export async function bridgeFileIssue(): Promise<BridgeFileIssue | null> {
  return invoke<BridgeFileIssue | null>("bridge_file_issue");
}

/** «Понятно» на сообщении «мост восстановлен». */
export async function bridgeFileDismiss(): Promise<void> {
  return invoke<void>("bridge_file_dismiss");
}

/** «Проверить снова»: восстановить мост и запустить. */
export async function bridgeFileRetry(): Promise<BridgeFileIssue | null> {
  return invoke<BridgeFileIssue | null>("bridge_file_retry");
}

/** Открыть «Безопасность Windows» → «Защита от вирусов и угроз». */
export async function openWindowsSecurity(): Promise<void> {
  return invoke<void>("open_windows_security");
}

/** Резервы прокси пула: URL прокси → его резервы по порядку. */
export async function proxyBackupsGet(): Promise<Record<string, string[]>> {
  return invoke<Record<string, string[]>>("proxy_backups_get");
}

/** Задать резервы прокси (пустой список - убрать). Перезапускает мост. */
export async function proxyBackupsSet(parent: string, backups: string[]): Promise<Record<string, string[]>> {
  return invoke<Record<string, string[]>>("proxy_backups_set", { parent, backups });
}

/** Задать/убрать имя прокси (пустое = убрать). */
export async function proxyLabelSet(
  url: string,
  label: string,
): Promise<Record<string, string>> {
  return invoke<Record<string, string>>("proxy_label_set", { url, label });
}

// ─── Окна (для трей-попапа) ──────────────────────────────────────

/** Показать главное окно (из трей-попапа). */
export async function showMainWindow(): Promise<void> {
  return invoke<void>("show_main_window");
}

/** Спрятать своё окно вместе со страницей (трей-попап). Обычный
    `getCurrentWindow().hide()` на Windows прятал только рамку, и страница
    продолжала рисовать кадры. */
export async function hideSelf(): Promise<void> {
  return invoke<void>("window_hide_self");
}

/** Событие трея: открыть в главном окне «Прокси» с готовым действием. */
export const TRAY_PROXY_INTENT = "tray:proxy-intent";

/** Трей просит главное окно открыть «Прокси» (замена пароля, запасной прокси). */
export async function emitProxyIntent(intent: ProxyIntent): Promise<void> {
  await emit(TRAY_PROXY_INTENT, intent);
}

/** Полный выход из приложения (мост продолжает работать - он отдельный процесс). */
export async function quitApp(): Promise<void> {
  return invoke<void>("quit_app");
}

/** Проверка приватности: IP выхода/настоящий, DNS, кто идёт мимо моста. */
export function privacyCheck(): Promise<PrivacyReport> {
  return invoke<PrivacyReport>("privacy_check");
}

/** «Всегда через мост» у браузера; null - браузер без политик. */
export function browserPolicyStatus(id: string): Promise<BrowserPolicyStatus | null> {
  return invoke<BrowserPolicyStatus | null>("browser_policy_status", { id });
}

export function browserPolicySet(id: string, enable: boolean): Promise<BrowserPolicyStatus> {
  return invoke<BrowserPolicyStatus>("browser_policy_set", { id, enable });
}

/** Новая версия Clod Helper (null - уже последняя). */
export function updateCheck(): Promise<UpdateInfo | null> {
  return invoke<UpdateInfo | null>("update_check");
}

/** Скачать, проверить SHA-256, поставить и перезапуститься. */
export function updateInstall(info: UpdateInfo): Promise<void> {
  return invoke<void>("update_install", { info });
}

/** Последнее найденное обновление (без запроса к GitHub). */
export function updateLatest(): Promise<UpdateInfo | null> {
  return invoke<UpdateInfo | null>("update_latest");
}

/** Клик по уведомлению (id - «update-X» или рассылка): главное окно + что нужно. */
export function updateToastOpen(id?: string): Promise<void> {
  return invoke<void>("update_toast_open", { id: id ?? null });
}

/** Колокольчик: обновление и рассылки. */
export function noticesList(): Promise<NoticeItem[]> {
  return invoke<NoticeItem[]>("notices_list");
}

/** Проверить рассылки сейчас (окно открыли; не чаще раза в минуту). */
export function noticesRefresh(): Promise<void> {
  return invoke<void>("notices_refresh");
}

/** Отметить прочитанными; пустой список - все. */
export function noticesMarkRead(ids: string[]): Promise<NoticeItem[]> {
  return invoke<NoticeItem[]>("notices_mark_read", { ids });
}

/** «Не беспокоить»: until - до какого момента (unix, с), forever - навсегда. */
export interface NoticesQuiet {
  until: number | null;
  forever: boolean;
}

/** История связи за последние дни (журнал монитора). null - команды ещё нет. */
export function connectionEvents(days = 7): Promise<ConnectionEvent[] | null> {
  return invoke<ConnectionEvent[] | null>("connection_events", { days });
}

export function noticesQuietGet(): Promise<NoticesQuiet> {
  return invoke<NoticesQuiet>("notices_quiet_get");
}

/** hours: число часов, 0 - навсегда, null - выключить. */
export function noticesQuietSet(hours: number | null): Promise<NoticesQuiet> {
  return invoke<NoticesQuiet>("notices_quiet_set", { hours });
}

/** Колокольчик, «Очистить»: убрать прочитанные. Возвращает оставшиеся. */
export function noticesClearRead(): Promise<NoticeItem[]> {
  return invoke<NoticeItem[]>("notices_clear_read");
}

/** Событие уведомления для статистики: shown | clicked | dismissed (один раз, только при включённой статистике). */
/** Действующие баннеры, свежие первыми. Какой показать - решает PromoBanner. */
export function noticesBanners(): Promise<BannerView[]> {
  return invoke<BannerView[]>("notices_banners");
}

/** Баннеры мастера: до согласия - один запрос только о них (версия и система). */
export function noticesSetupBanners(): Promise<BannerView[]> {
  return invoke<BannerView[]>("notices_setup_banners");
}

/** Фото и видео баннера: скачать в кэш программы и получить адреса для показа. */
export async function bannerMedia(keys: string[]): Promise<Record<string, string>> {
  const paths = await invoke<Record<string, string>>("banner_media", { keys });
  const { convertFileSrc } = await import("@tauri-apps/api/core");
  return Object.fromEntries(Object.entries(paths).map(([k, p]) => [k, convertFileSrc(p)]));
}

export function noticesBannerDismiss(id: string): Promise<void> {
  return invoke<void>("notices_banner_dismiss", { id });
}

export function noticeEvent(id: string, ev: "shown" | "clicked" | "dismissed"): Promise<void> {
  return invoke<void>("notice_event", { id, ev });
}

/** «Позже» в уведомлении об обновлении: не напоминать до завтра. Команды может не быть - тогда ошибка. */
export function updateSnooze(): Promise<void> {
  return invoke<void>("update_snooze");
}

export function updateToastClose(): Promise<void> {
  return invoke<void>("update_toast_close");
}

/** «Что нового», если приложение только что обновилось: новая версия и та,
    с которой обновились (from: null - обновление со старой сборки). */
export interface WhatsNew {
  version: string;
  from: string | null;
}

export async function whatsNewTake(): Promise<WhatsNew | null> {
  // До 0.9.8 команда возвращала только версию строкой.
  const r = await invoke<WhatsNew | string | null>("whats_new_take");
  return typeof r === "string" ? { version: r, from: null } : r;
}

/** Автообновление: включено ли и надо ли один раз предложить его включить. */
export function autoUpdateGet(): Promise<AutoUpdateState> {
  return invoke<AutoUpdateState>("auto_update_get");
}

/** Включить/выключить автообновление (любой ответ снимает предложение). */
export function autoUpdateSet(enabled: boolean): Promise<AutoUpdateState> {
  return invoke<AutoUpdateState>("auto_update_set", { enabled });
}

/** Три переключателя приватности: автообновление, отчёты об ошибках, статистика. */
export function privacyGet(): Promise<PrivacyState> {
  return invoke<PrivacyState>("privacy_get");
}

export function privacySet(key: PrivacyKey, on: boolean): Promise<PrivacyState> {
  return invoke<PrivacyState>("privacy_set", { key, on });
}

/** Ошибка интерфейса уходит в отчёты о сбоях (если они включены). */
export function telemetryUiError(msg: string, stack: string): Promise<void> {
  return invoke<void>("telemetry_ui_error", { msg, stack });
}

/** Человек увидел переключатели или строку про отчёты: после этого отчёты и статистика могут уходить. */
export function privacyNoticeSeen(): Promise<void> {
  return invoke<void>("privacy_notice_seen");
}

/** Тело ручного отчёта так, как оно уйдёт на сервер: очищенное, JSON с отступами. */
export function telemetryReportPreview(text: string, contact: string | null, nonce: string): Promise<string> {
  return invoke<string>("telemetry_report_preview", { text, contact, nonce });
}

/** Отчёт, который человек отправил сам. Ошибка - готовый текст по-русски. */
export function telemetryReport(text: string, contact: string | null, nonce: string): Promise<void> {
  return invoke<void>("telemetry_report", { text, contact, nonce });
}

export function playChime(): Promise<void> {
  return invoke<void>("play_chime");
}

export function leakGuardStatus(): Promise<LeakGuardStatus> {
  return invoke<LeakGuardStatus>("leak_guard_status");
}

/** Пустой список - снять защиту. Mac попросит пароль. */
export function leakGuardSet(services: string[]): Promise<LeakGuardStatus> {
  return invoke<LeakGuardStatus>("leak_guard_set", { services });
}

/** Инструменты: что найдено из данных аккаунта Claude. */
export async function claudeWipeScan(): Promise<WipeScan> {
  return invoke<WipeScan>("claude_wipe_scan");
}

/** Запущены ли Claude Desktop и отдельный Claude Code (дёшево, для опроса). */
export async function claudeWipeRunning(): Promise<WipeRunning> {
  return invoke<WipeRunning>("claude_wipe_running");
}

/** Закрыть Claude и удалить данные аккаунта. exportChats - сначала архив чатов. */
export async function claudeWipeRun(
  includeDesktop: boolean,
  includeCode: boolean,
  includeChats: boolean,
  exportChats: boolean,
): Promise<WipeResult> {
  return invoke<WipeResult>("claude_wipe_run", { includeDesktop, includeCode, includeChats, exportChats });
}

/** Сохранить все локальные чаты Claude в ZIP в «Загрузки». */
export async function claudeChatsExport(): Promise<ChatsArchive> {
  return invoke<ChatsArchive>("claude_chats_export");
}

export async function claudeChatsExportProgress(): Promise<ChatsExportProgress> {
  return invoke<ChatsExportProgress>("claude_chats_export_progress");
}

/** Показать файл в Проводнике / Finder. */
export async function revealInFolder(path: string): Promise<void> {
  return invoke<void>("reveal_in_folder", { path });
}

// ─── Перенос настроек на другой компьютер ─────────────────────────

/** Сохранить прокси, сайты и приложения в файл. withSecrets=false - без логинов и паролей прокси. */
export async function settingsExport(path: string, withSecrets: boolean): Promise<SettingsExportResult> {
  return invoke<SettingsExportResult>("settings_export", { path, withSecrets });
}

/** Прочитать файл и показать, что в нём; ничего не меняет. Не тот файл - ошибка "bad_file". */
export async function settingsImportPreview(path: string): Promise<SettingsImportPreview> {
  return invoke<SettingsImportPreview>("settings_import_preview", { path });
}

/** Загрузить файл: «merge» добавляет новое, «replace» заменяет текущие. */
export async function settingsImport(path: string, mode: SettingsImportMode): Promise<SettingsImportResult> {
  return invoke<SettingsImportResult>("settings_import", { path, mode });
}

// ─── Купленный прокси по ссылке clodhelper://add?key=... ─────────

/** Ключ из последней ссылки (один раз; null - ссылок не было). */
export async function shopLinkTake(): Promise<string | null> {
  return invoke<string | null>("shop_link_take");
}

/** Купленные прокси по ключу: напрямую, без связи - через мост. */
export async function shopClaim(key: string): Promise<import("./shopClaim").Claim> {
  return invoke<import("./shopClaim").Claim>("shop_claim", { key });
}

/**
 * «Добавить» в окне покупки: тот же адрес в пуле - запись обновляется на
 * месте (имя, резервы и назначения остаются), иначе прокси в конец пула.
 */
/** Купленный прокси для пула: ключ и срок хранятся у прокси (ключ - только в Rust). */
export interface ShopAddItem {
  url: string;
  label?: string | null;
  key?: string | null;
  expires_at?: string | null;
}

export async function shopAdd(items: ShopAddItem[], makePrimary: boolean): Promise<string[]> {
  return invoke<string[]>("shop_add", { items, makePrimary });
}

/** Мастер: ключ и срок купленного прокси - заранее, до записи пула мастером. */
export async function shopRemember(item: ShopAddItem): Promise<void> {
  return invoke<void>("shop_remember", { item });
}

/** Прокси из магазина: URL - срок (без ключа). */
export async function shopMetaGet(): Promise<Record<string, import("./shopClaim").ShopInfo>> {
  return invoke<Record<string, import("./shopClaim").ShopInfo>>("shop_meta_get");
}

/** «Продлить»: кабинет покупателя в браузере (ключ подставит Rust). */
export async function shopRenew(url: string): Promise<void> {
  return invoke<void>("shop_renew", { url });
}

/**
 * Windows: закрепить значок программы на панели задач (не прятать под «^»).
 * Команды в Rust может не быть или система не даёт - тогда ошибка, а окно
 * покажет ручной способ.
 */
export async function trayPin(): Promise<void> {
  return invoke<void>("tray_pin");
}

/** macOS: версия Claude Desktop у вас и у Anthropic (через мост). */
export interface ClaudeUpdateInfo {
  installed: string | null;
  latest: string;
  available: boolean;
}
export type ClaudeUpdateStage = "download" | "verify" | "close" | "install" | "launch" | "wait";
export interface ClaudeUpdateProgress {
  stage: ClaudeUpdateStage;
  done: number;
  total: number;
}
export interface ClaudeUpdateResult {
  version: string;
  relaunched: boolean;
  launch_error: string | null;
}
/** Что делается в Claude Desktop (по процессам и сети, чаты не читаются). */
export interface ClaudeActivity {
  running: boolean;
  sessions: number;
  working: number;
  chat: boolean;
  busy: boolean;
  window_s: number;
}
export interface ClaudeUpdatePrepared {
  version: string;
  activity: ClaudeActivity;
  /** install - Claude закрыт; countdown - тихо; ask - идёт работа. */
  next: "install" | "countdown" | "ask";
}
export type ClaudeUpdateMode = "closed" | "if_quiet" | "now";
export async function claudeUpdateCheck(): Promise<ClaudeUpdateInfo> {
  return invoke<ClaudeUpdateInfo>("claude_update_check");
}
/** Скачать и проверить подпись; Claude не трогает. Ход - событие claude-update:progress. */
export async function claudeUpdatePrepare(): Promise<ClaudeUpdatePrepared> {
  return invoke<ClaudeUpdatePrepared>("claude_update_prepare");
}
export async function claudeUpdateApply(mode: ClaudeUpdateMode): Promise<ClaudeUpdateResult> {
  return invoke<ClaudeUpdateResult>("claude_update_apply", { mode });
}
/** Поставить, когда в Claude 2 минуты тихо или его закроют. */
export async function claudeUpdateWait(): Promise<ClaudeUpdateResult> {
  return invoke<ClaudeUpdateResult>("claude_update_wait");
}
export async function claudeUpdateCancelWait(): Promise<void> {
  return invoke<void>("claude_update_cancel_wait");
}
/** Windows и Linux: как обновляется Claude Desktop. */
export type ClaudeUpdateKind = "store" | "installer" | "apt" | "none";
export async function claudeUpdateKind(): Promise<ClaudeUpdateKind> {
  return invoke<ClaudeUpdateKind>("claude_update_kind");
}
/** Windows: Store - обновления (store) или поиск Claude (installer). */
export async function claudeUpdateOpenStore(kind: ClaudeUpdateKind): Promise<void> {
  return invoke<void>("claude_update_open_store", { kind });
}
/** Linux: apt через мост, окно пароля. Возвращает новую версию. */
export async function claudeUpdateApt(): Promise<string> {
  return invoke<string>("claude_update_apt");
}
