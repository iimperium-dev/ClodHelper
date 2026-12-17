export interface ProxyCheckResult {
  reachable: boolean;
  latency_ms?: number;
  status_code?: number;
  error?: string;
  ip?: string;
  country_code?: string;
  country_name?: string;
  isp?: string;
  /**
   * Почему не прошла: auth - прокси не принял логин или пароль, refused -
   * на адресе и порту никто не отвечает, timeout - не ответил вовремя,
   * protocol - на порту другой протокол, denied - прокси ответил 403 (не
   * оплачен или пускает только с разрешённых IP). Нет - прошла или причина
   * неизвестна.
   */
  cause?: "auth" | "refused" | "timeout" | "protocol" | "denied";
}

/** Мастер: 3 шага - прокси, что пустить через прокси, готово. */
export type WizardStep = "proxy" | "apps" | "done";

/**
 * Сайты claude.ai и chatgpt.com в браузере (wizard_browser).
 * Мастер браузер сам не включает: только если человек выбрал.
 */
export interface WizardBrowser {
  /** on - уже идут через мост, offer - можно включить, blocked - нельзя (почему - в note). */
  state: "on" | "offer" | "blocked";
  /** Режим из «Сайтов»: all - «Во всех браузерах», selected - только в выбранных (спросит права). */
  mode: "all" | "selected";
  note?: string | null;
  /** «Только в выбранных»: браузеры, запомненные до «Вернуть как было» (домены из «Сайтов»). */
  browsers?: string[];
}

/** Результат wizard_install: честная проверка через мост. */
export interface WizardInstallResult {
  test: ShimTestResult;
  /** Проверка не прошла, а прокси отвечает только через VPN: можно предложить
      запасной путь к прокси (vpnFallbackSet(true)). null - не нужно. */
  fallback_offer?: VpnFallbackOffer | null;
}

/** Мастеру: предложить запасной путь к прокси. */
export interface VpnFallbackOffer {
  /** Имя VPN для текста («через Happ»); null - не узнали. */
  vpn_name: string | null;
  /** Прокси без шифрования (http, socks5): логин увидит и владелец VPN. */
  plain_auth: boolean;
}

// ─── Dashboard / Shim ────────────────────────────────────────────

export interface ShimStatus {
  running: boolean;
  pid?: number;
  uptime_sec?: number;
  listen?: string;
  /** URL с замаскированным паролем: http://user:****@host:port */
  upstream_masked?: string;
  upstream_host?: string;
  upstream_port?: number;
}

export interface ShimTestResult {
  ok: boolean;
  latency_ms?: number;
  error?: string;
  external_ip?: string;
}

// ─── App-level navigation ────────────────────────────────────────

export type AppView = "overview" | "proxies" | "sites" | "apps" | "tools" | "settings" | "wizard";

// ─── Сайты через прокси (mirror of Rust SiteEntry / commands::sites) ──

export interface SiteEntry {
  id: string;
  name: string;
  /** Домены сайта - вместе с поддоменами. */
  domains: string[];
  /** Индекс прокси в пуле; null - «Авто». */
  proxy: number | null;
  enabled: boolean;
}

/** Куда пойдёт адрес (mirror commands::sites::SiteRoute). Решение принимает мост. */
export interface SiteRoute {
  /** Хост после разбора ссылки; пустой, если это не адрес сайта. */
  host: string;
  /** proxy - через прокси; direct - напрямую; off - сайты сейчас не работают. */
  route: "proxy" | "direct" | "off";
  /** listed - сайт из списка; ai - встроенный AI-сервис; all - режим «весь трафик»;
      not_listed - нет в списке; disabled - в списке, но выключен;
      invalid - не адрес; sites_off - сайты не работают (нет подключённого браузера). */
  reason: "listed" | "ai" | "all" | "not_listed" | "disabled" | "invalid" | "sites_off" | "local";
  /** Сайт списка, под который попал адрес (listed, disabled). */
  site_id?: string | null;
  site_name?: string | null;
  /** Прокси, которым пойдёт адрес (его url из пула; «Авто» уже раскрыто мостом). */
  proxy?: string | null;
}

export interface SitesBrowser {
  id: string;
  name: string;
  installed: boolean;
  /** "sites" - только AI и сайты; "all" - весь трафик; "ai" - старый мост. */
  mode: "sites" | "all" | "ai";
}

export interface SitesStatus {
  /** Мост понимает сайты (≥1.9). */
  supported: boolean;
  browsers: SitesBrowser[];
}

/** Браузер в режиме «Только в выбранных» (mirror commands::sites::ScopeBrowser). */
export interface ScopeBrowser {
  domain: string;
  name: string;
  /** pac - сайты в этом браузере; bridge - весь трафик через мост; off; conflict. */
  state: "pac" | "bridge" | "off" | "conflict";
  conflict: string | null;
  /** Файл браузера (exe или .app) - для иконки. */
  exe?: string;
}

export interface SitesScope {
  supported: boolean;
  /** true - «Только в выбранных», false - «Во всех браузерах». */
  selected: boolean;
  browsers: ScopeBrowser[];
}

/** Программа, которую «Сайты» не трогают (mirror browser_ext::BypassApp). */
export interface BypassApp {
  name: string;
  /** Папка программы - правило действует на все её exe и профили. */
  dir: string;
  running: boolean;
  /** Файл программы - для иконки (у старых записей нет). */
  exe?: string;
}

/** Браузер, в котором расширения перехватывают прокси (сайты в нём не работают). */
export interface BrowserProxyExtensions {
  name: string;
  /** Путь к exe/.app - для «Открыть расширение». */
  path: string;
  extensions: { id: string; name: string }[];
}

/** «Сайты во всех браузерах» - системная автонастройка прокси (mirror system_pac.rs). */
export interface SystemPacStatus {
  /** Есть в этой ОС (пока только Windows). */
  supported: boolean;
  /** Включено пользователем. */
  enabled: boolean;
  /** В системе сейчас стоит наш PAC (enabled && !active - сбросила другая программа). */
  active: boolean;
  /** Чужая настройка прокси в системе. */
  foreign: string | null;
}

export interface SeenHost {
  host: string;
  count: number;
  first_ms: number;
  last_ms: number;
  via: "proxy" | "direct";
  site: string | null;
}

export interface SeenHosts {
  now_ms: number;
  hosts: SeenHost[];
}

// ─── Persistent settings (mirror of Rust Settings) ───────────────

export interface AppSettings {
  proxy_url?: string;
  autostart_dashboard: boolean;
  app_profiles?: AppProfile[];
  killswitch_enabled?: boolean;
  /** "all" | "smart" (None = "all"). */
  route_mode?: string;
}

// ─── App profiles (проксируемые приложения) ──────────────────────

export type LaunchKind = "exe_flag" | "msix" | "custom";

export interface AppProfile {
  id: string;
  name: string;
  kind: LaunchKind;
  exe_path?: string;
  app_id?: string;
  process_names: string[];
  enabled: boolean;
  builtin: boolean;
  /** Убрано пользователем из списка. */
  hidden?: boolean;
}

/** Runtime-статус профиля (mirror of Rust AppProfileStatus). */
export interface AppProfileStatus {
  id: string;
  name: string;
  kind: LaunchKind;
  enabled: boolean;
  builtin: boolean;
  /** Убрано из списка (встроенные прячутся, а не удаляются). */
  hidden: boolean;
  /** Свой прокси из пула (индекс); null - «Авто». */
  proxy: number | null;
  /** Весь трафик через прокси (иначе только AI-сайты). */
  full_proxy: boolean;
  installed: boolean;
  location?: string;
  desktop_shortcut: boolean;
  /** «Без прокси»: открывается без переменных прокси, мимо моста. */
  no_proxy: boolean;
  /** Есть ярлык «<имя> (без прокси)» на рабочем столе. */
  no_proxy_shortcut: boolean;
  process_names: string[];
  /** Своя программа из магазина Windows: как идёт через прокси. */
  store?: StoreRow;
}

/** Строка программы из магазина Windows (mirror store_apps::StoreRow). */
export interface StoreRow {
  /** exe - Electron, webview - окно на движке Edge (настройка Windows), env - переменные, none - нельзя. */
  route: "exe" | "webview" | "env" | "none";
  state: "ready" | "needs_apply" | "stale" | "conflict" | "unsupported" | "missing";
  /** env - задана переменная движка, foreign - чужая настройка. */
  conflict?: "env" | "foreign";
  /** Звонки могут идти напрямую. */
  calls_direct: boolean;
  /** Группа адресов: прокси - назначением, как у сервисов. */
  group?: string;
  /** Прокси (номера в пуле), что не пускают программу. */
  blocked: number[];
  /** Выбранный сейчас прокси не пускает программу. */
  forbidden: boolean;
  /** Наша настройка Windows стоит (снять её - окно прав). */
  ours: boolean;
  why?: "container" | "no_method";
}

/** Наша настройка Windows без своей строки (mirror store_apps::Orphan). */
export interface StoreOrphan {
  /** AppID программы. */
  id: string;
  name: string;
  /** Мост на месте (иначе программа без связи). */
  bridge: boolean;
}

export type ShortcutTarget = "desktop" | "start_menu";

export interface ClaudeProxyStatus {
  policy: {
    configured: boolean;
    managed: boolean;
    conflict: string | null;
    proxy_url: string | null;
    pac_configured: boolean;
    notice: string | null;
    /** macOS: служба возвращает настройку, если система её сотрёт. */
    auto_restore?: boolean;
  };
  bridge_ready: boolean;
  bridge_error: string | null;
  network_enforced: boolean;
}

// ─── Killswitch ──────────────────────────────────────────────────

// ─── Global proxy env (главный выключатель) ──────────────────────

export interface GlobalProxyEnv {
  present: boolean;
  /** Все значения указывают на наш мост (127.0.0.1:8889). */
  points_to_bridge: boolean;
  /** [name, value] пары. */
  values: [string, string][];
}

// ─── Автозапуск моста (Планировщик задач) ────────────────────────

export interface BridgeTaskStatus {
  registered: boolean;
  /** Ready / Running / Disabled. */
  state?: string;
}

// ─── Мост: /healthz и маршрутизация ──────────────────────────────

export interface BridgeUpstreamHealth {
  url: string;
  healthy: boolean;
  ok: number;
  fail: number;
  /** Отказов подряд (мост 1.5.0+). */
  fail_streak?: number;
  /** Резервы этого прокси - индексы в списке моста (мост 1.12.0+). */
  backups?: number[];
  /** Путь к прокси при запасном пути (мост 1.20+); null - система без него. */
  route?: BridgeUpstreamRoute | null;
}

/** Шаг пути к прокси: удалось ли и на чём споткнулось. */
export interface BridgeRouteStep {
  ok: boolean;
  age_sec: number;
  /** ok, tcp, tls, socks, silent, closed, refused, intercepted, vpn_blocks_direct;
      site (с ok: true) - путь до прокси доказан, молчит сайт или выход прокси. */
  stage: string;
}

/** Как мост идёт к прокси (мост 1.20+, upstreams[i].route). */
export interface BridgeUpstreamRoute {
  path: "direct" | "vpn";
  /** Сейчас через VPN из-за сбоя напрямую. */
  switched: boolean;
  /** Сколько раз переходил: растёт только с настоящим переходом (и событием
      в vpn_route.events). Решение, восстановленное после перезапуска моста, - 0. */
  switch_id: number;
  since_sec: number | null;
  /** Путь восстановлен после перезапуска моста. */
  restored: boolean;
  /** Через VPN тоже не вышло. */
  via_failed: boolean;
  /** Через VPN прокси отказал сам (пускает только с домашнего адреса). */
  via_refused: boolean;
  /** Почему напрямую не проверить. fake_ip, cgnat, vpn_blocks_direct - путь
      через VPN единственный; ipv6, local, dns - второго пути нет вовсе. */
  direct_unknown: "fake_ip" | "cgnat" | "vpn_blocks_direct" | "ipv6" | "local" | "dns" | null;
  direct: BridgeRouteStep | null;
  vpn: BridgeRouteStep | null;
  /** Прокси в правиле Happ «напрямую»: через Happ к нему не пройти. */
  excluded_in_happ: boolean;
}

/** Переход пути (последние 16, vpn_route.events). */
export interface BridgeRouteEvent {
  age_sec: number;
  upstream: number;
  from: "direct" | "vpn";
  to: "direct" | "vpn";
  /** Код причины: на VPN - tcp, tls, socks, silent, closed, intercepted,
      vpn_blocks_direct, fake_ip, cgnat; обратно - probe, vpn_gone, network,
      resume, off или сбой через VPN. */
  stage: string;
}

/** Запасной путь в /healthz (мост 1.20+); null - система без него. */
export interface BridgeVpnRoute {
  enabled: boolean;
  tunnel: string | null;
  /** Номер интерфейса туннеля. */
  tunnel_index?: number | null;
  /** Поколение туннеля у моста: растёт, когда туннель пропадал, и с каждым
      запуском моста. Программа одобряет туннель вместе с ним. */
  tunnel_gen?: number | null;
  tunnels: number;
  /** Через туннель сейчас можно идти: он есть и программа его одобрила (не рабочий VPN). */
  usable?: boolean;
  events: BridgeRouteEvent[];
  stats: {
    switches: number;
    to_vpn: number;
    to_direct: number;
    via_failed: number;
    tunnel_ok: number;
    tunnel_fail: number;
  };
}

/** Автозапуск приложения при входе в систему. */
export interface AutostartState {
  enabled: boolean;
  /** macOS: объект входа ждёт разрешения в Системных настройках. */
  needs_approval: boolean;
}

/** Найденная установленная программа (поиск при добавлении). */
export interface FoundApp {
  name: string;
  path: string;
  /** Иконка (data-URL PNG) сразу с ответом - Windows. */
  icon?: string;
  /** Программа из магазина: ok - добавится сразу, ask - спросит разрешение Windows, no - пока нельзя. */
  store?: "ok" | "ask" | "no";
  /** Почему нельзя: песочница Windows, нет способа, Mac. */
  why?: "container" | "no_method" | "mac";
}

/** Живые соединения приложения: через мост / мимо моста. */
export interface AppTraffic {
  id: string;
  running: boolean;
  via_bridge: number;
  /** Мимо моста: настоящие утечки, по ним «Частично мимо моста». */
  direct: number;
  /** Известные прямые соединения, статус не портят: сам WhatsApp к сетям
      Meta (фото профилей для панелей Windows). */
  known_direct?: number;
  /** Браузер: включённое расширение, перехватившее прокси. */
  /** Расширение-перехватчик; webrtc_only - прокси не трогает, но снимает
      защиту WebRTC (настоящий IP виден сайтам). */
  proxy_extension: { id: string; name: string; webrtc_only?: boolean } | null;
  /** Telegram: чужой локальный прокси («127.0.0.1:1442»), мимо моста. */
  other_proxy?: string | null;
}

/** Telegram через SOCKS-вход моста. */
export interface TelegramStatus {
  supported: boolean;
  app_path: string | null;
  running: boolean;
  /** Мост слушает SOCKS 127.0.0.1:8891 (мост ≥1.6). */
  socks_ready: boolean;
  /** Соединений Telegram через мост сейчас. */
  via_bridge: number;
  /** Соединений Telegram наружу мимо моста. */
  direct: number;
  /** Защита от утечек закрывает Telegram прямой выход. */
  guarded: boolean;
}

/** Версии моста: установленного и встроенного в приложение. */
export interface BridgeVersions {
  installed: string | null;
  bundled: string | null;
  /** Встроенный новее установленного - пора «Обновить мост». */
  outdated: boolean;
}

/** Ошибка из кольцевого буфера моста: секунды-от-старта + текст. */
export interface BridgeErrorEntry {
  t: number;
  msg: string;
}

export interface BridgeHealth {
  status: string;
  version: string;
  uptime_sec: number;
  listen: string;
  /** "smart" - через upstream только AI-домены; "all" - весь трафик. */
  mode: string;
  active: number;
  total: number;
  via_upstream: number;
  via_direct: number;
  errors: number;
  upstreams: BridgeUpstreamHealth[];
  /** «Весь трафик»: прокси, через который идёт всё (без failover). */
  strict_upstream_index?: number | null;
  /** Последние ошибки (мост 1.1.0+; у старых может отсутствовать). */
  last_errors?: BridgeErrorEntry[];
  /** Обход VPN (мост 1.17+): null - VPN не забирает трафик. */
  vpn_bypass?: BridgeVpnBypass | null;
  /** Запасной путь к прокси (мост 1.20+). Поля нет - мост старый;
      null - система без запасного пути. */
  vpn_route?: BridgeVpnRoute | null;
}

/** Мост ходит к прокси мимо VPN-туннеля. */
export interface BridgeVpnBypass {
  /** Туннель VPN («utun4»). */
  tunnel: string;
  /** Через какой интерфейс идём мимо. */
  via: string;
  /** true - обошли, false - VPN не пускает, null - ещё не пробовали. */
  ok: boolean | null;
  ok_age_sec: number | null;
}

// ─── Прокси-пул ──────────────────────────────────────────────────

/** Что сейчас идёт через мост (для строки «ничего не идёт» на Обзоре). */
export interface ProxyUsage {
  claude_desktop: boolean;
  claude_desktop_installed: boolean;
  apps: string[];
  browsers: string[];
  all_browsers: boolean;
  sites: number;
  env: boolean;
  /** Через прокси не идёт ничего (правило считает Rust). */
  nothing: boolean;
}

/** VPN рядом с мостом. */
export interface VpnStatus {
  /** Включён туннель, который забирает весь трафик. */
  active: boolean;
  /** Как называется VPN («WireGuard»); null - не узнали. */
  name: string | null;
  /** Запущен SOTA VPN: он временами стирает настройки прокси. */
  sota: boolean;
  /** Туннель - рабочий VPN: запасной путь через него не идёт. */
  work?: boolean;
  /** Туннеля нет, а VPN-программа работает как системный прокси: нужен режим TUN. */
  need_tun?: boolean;
  need_tun_app?: string | null;
}

/** Запасной путь к прокси через VPN (vpn_fallback_get/set, событие "vpn-fallback"). */
export interface VpnFallback {
  enabled: boolean;
  /** Человек выбирал сам. */
  chosen: boolean;
  /** Показывать настройку: система поддерживается и мост умеет. */
  supported: boolean;
  platform: boolean;
  bridge: boolean;
  /** Установленный мост умеет запасной путь (1.20.0+), даже если сейчас стоит. */
  bridge_installed?: boolean;
  /** Мост применяет запасной путь сейчас. */
  active: boolean;
  /** Номер прокси Claude в списке моста. */
  upstream: number;
  /** Весь трафик забирает VPN. */
  tunnel: boolean;
  vpn_name: string | null;
  happ: boolean;
  excluded_in_happ: boolean;
  happ_hosts: number;
  /** Через Happ тоже не отвечает, а правило «напрямую» могло остаться с 0.9.5-1.0.0. */
  happ_rule_maybe: boolean;
  need_tun: boolean;
  need_tun_app: string | null;
  work_vpn: boolean;
  /** Включено, но на паузе: "work_vpn". */
  paused: "work_vpn" | null;
  /** У прокси Claude нет шифрования. */
  plain_auth: boolean;
  /** Прокси не отвечает ни напрямую, ни через VPN: есть ли интернет. */
  internet: "ok" | "captive" | "offline" | null;
}

/** Проверка одного прокси из пула: TCP-пинг и настоящий запрос через него. */
export interface ProxyPing {
  url: string;
  host: string;
  port: number;
  /** TCP-connect, мс; null - порт не ответил. */
  ms: number | null;
  /** Запрос через прокси прошёл; null/нет - не проверяли. */
  alive?: boolean | null;
  /** Почему не работает. */
  error?: string | null;
  /** Резерв какого прокси пула (индекс); нет - сам прокси пула. */
  backup_of?: number | null;
  /** Соединение через прокси замирает на первых килобайтах (полная проверка).
      Мост такой прокси считает живым - верим проверке. */
  stalled?: boolean;
  /** Прокси отвечает только через VPN: предложить запасной путь, а не «выключите VPN». */
  via_vpn?: boolean;
}

/** Замер скорости скачивания через прокси. */
export interface ProxySpeed {
  /** Мегабит в секунду. */
  mbps: number;
  bytes: number;
  secs: number;
  /** Сколько соединений сравнили; из них медленных; не открылись или оборвались. */
  conns: number;
  slow: number;
  dropped: number;
}

/** Группы сервисов для назначений (mirror tasks::SERVICE_GROUPS). */
export type ServiceGroup = "anthropic" | "openai" | "google" | "antigravity" | "other_ai" | "telegram" | "whatsapp";

/** Внешний IP с подписью (страна, сеть). */
export interface IpInfo {
  ip: string;
  country: string;
  org: string;
}

/** «Проверка приватности»: что видят сервисы и есть ли утечки. */
export interface PrivacyReport {
  exit: IpInfo | null;
  home: IpInfo | null;
  dns: IpInfo[];
  ip_hidden: boolean;
  dns_leak: boolean;
  leaking_apps: string[];
  error: string | null;
}

/** «Всегда через мост» у Chromium-браузера (политика macOS / Windows). */
export interface BrowserPolicyStatus {
  configured: boolean;
  managed: boolean;
  conflict: string | null;
  auto_restore: boolean;
  server: string;
  notice: string | null;
}

/** Файл моста пропал (антивирус): восстановлен / удаляется снова / нет копии. */
export type BridgeFileIssueKind = "restored" | "removed_again" | "no_copy";

export interface BridgeFileIssue {
  kind: BridgeFileIssueKind;
  /** Папки для исключений антивируса. */
  dirs: string[];
}

/** Новая версия Clod Helper на GitHub. */
export interface UpdateInfo {
  version: string;
  notes: string;
  /** Установщик для этой ОС (.dmg или -setup.exe). */
  url: string;
  /** SHA-256 установщика из подписанного манифеста. */
  sha256: string;
  /** Пункты «Что нового» этой версии. */
  highlights?: string[];
  /** Срочное исправление. */
  force?: boolean;
  /** Слишком старая установка: обновить можно только вручную со страницы релиза. */
  manual_only?: boolean;
  /** Страница релиза на GitHub. */
  page?: string;
  /** Доля установок, которым предложена версия. */
  rollout?: number;
  /** Бэкенд: обновление поставится само (автообновление включено и условия позволяют). */
  handles_silently?: boolean;
}

/** Автообновление (settings.auto_update). */
export interface AutoUpdateState {
  enabled: boolean;
  /** Один раз предложить включить (установка до этой функции). */
  offer: boolean;
}

/** Приватность: три переключателя и «предложить автообновление» (privacy_get). */
export interface PrivacyState {
  auto_update: boolean;
  crash_reports: boolean;
  usage_stats: boolean;
  offer: boolean;
  /** Переключатели или строка про отчёты уже были показаны. */
  notice_seen: boolean;
  /** Установка со старой версии (до статистики). */
  legacy: boolean;
}

export type PrivacyKey = "auto_update" | "crash_reports" | "usage_stats";

/** Элемент колокольчика: обновление или рассылка разработчика (notices.rs). */
/** Баннер на «Обзоре» (объявление из админки с оформлением). */
export interface BannerView {
  id: string;
  title: string;
  body: string;
  accent: "emerald" | "blue" | "violet" | "amber" | "rose" | "neutral";
  eyebrow?: string | null;
  buttons: { label: string; url: string }[];
  dismissible: boolean;
  /** Фото и видео: первое - обложка, все - в окне просмотра. */
  media: BannerMedia[];
  /** Первое медиа - обложкой в самом баннере. */
  cover: boolean;
  /** Когда показывать: всегда, пока не работает ни один прокси, или в мастере. */
  when: "always" | "proxy_down" | "setup";
  /** Для proxy_down: через сколько минут после отказа прокси. */
  after_min: number;
}

export interface BannerMedia {
  key: string;
  kind: "image" | "video";
  w: number;
  h: number;
  /** Кадр-заставка видео. */
  poster?: string;
}

export interface NoticeItem {
  id: string;
  kind: "update" | "news";
  /** YYYY-MM-DD; у обновления пусто. */
  date: string;
  title: string;
  body: string;
  link: string | null;
  /** Подпись кнопки со ссылкой; нет - «Подробнее». */
  link_label?: string | null;
  read: boolean;
}

/** Событие связи из журнала монитора (команда connection_events). */
/*
  Журнал связи (команда connection_events). Итог дня и «Сейчас нет связи» считаются
  только по событиям уровня «вся связь»: net_down/net_up (не работает ни один
  прокси, приложения без связи) и bridge_down/bridge_up (мост остановлен).
  proxy_down/proxy_up одного прокси идут только в ленту и в итог не входят.
*/
export type ConnectionEventKind =
  | "net_down"
  | "net_up"
  | "proxy_down"
  | "proxy_up"
  | "proxy_slow"
  | "bridge_down"
  | "bridge_up"
  | "bridge_restart"
  | "vpn_on"
  | "vpn_off"
  | "route_vpn"
  | "route_direct"
  | "route_refused"
  | "vpn_gone_proxy_down";

export interface ConnectionEvent {
  /** Unix-секунды. */
  t: number;
  kind: ConnectionEventKind;
  /** Имя прокси (метка или страна) или адрес, если имени нет. */
  proxy?: string;
  /** Ответ прокси в мс (у proxy_slow). */
  ms?: number;
  /** Имя VPN (у route_*). */
  vpn?: string;
  /** Код причины от моста (у route_*). */
  stage?: string;
}

/** Ход установки обновления (событие "update:progress"). */
export interface UpdateProgress {
  stage: "download" | "verify" | "install" | "restart";
  received: number;
  /** 0 - размер неизвестен. */
  total: number;
}

/** «Защита от утечек» (pf на macOS, брандмауэр Windows). */
export interface LeakGuardStatus {
  enabled: boolean;
  /** Через запятую: "claude", "telegram", "codex" (codex - только Windows). */
  services: string;
  auto_restore: boolean;
  /** Живая проверка: прямое соединение с Anthropic отклонено. null - не понять. */
  verified: boolean | null;
  /** Windows: у каких сервисов ("claude", "codex") запрет UDP стоит на прежнюю версию (обновились из Store). */
  stale?: string;
}

// ─── Инструменты → очистка аккаунта Claude (mirror claude_wipe.rs) ──
export type WipeGroup = "login" | "device" | "web" | "account" | "logs" | "cache" | "chats";

export interface WipeGroupInfo {
  id: WipeGroup;
  /** Claude Code, а не Claude Desktop. */
  code: boolean;
  bytes: number;
  items: number;
}

export interface WipeScan {
  desktop_dirs: string[];
  code_found: boolean;
  groups: WipeGroupInfo[];
  desktop_running: boolean;
  cli_running: number;
  kept_sessions: number;
}

export interface WipeRunning {
  desktop_running: boolean;
  cli_running: number;
}

/** Архив локальных чатов в «Загрузках» (mirror claude_chats_export.rs). */
export interface ChatsArchive {
  path: string;
  bytes: number;
  files: number;
  /** Файлы, которые держала другая программа. */
  skipped: number;
}

export interface ChatsExportProgress {
  active: boolean;
  done: number;
  total: number;
}

export interface WipeResult {
  removed_bytes: number;
  removed_items: number;
  failed: string[];
  closed_desktop: boolean;
  /** Архив чатов, сохранённый перед их удалением. */
  archive: ChatsArchive | null;
}

/** «Проверка по шагам»: ответ на «есть ли выход в интернет» или «открывается ли сайт Claude». */
export interface ReachResult {
  ok: boolean;
  /** Время ответа, мс; null - не ответил. */
  ms: number | null;
  /** Понятная причина по-русски, если не вышло. */
  error: string | null;
}

// ─── Перенос настроек на другой компьютер ─────────────────────────

/** Сколько чего в файле переноса (или сколько добавлено при загрузке). */
export interface TransferCounts {
  proxies: number;
  sites: number;
  apps: number;
}

/** Файл сохранён: куда и что в нём. */
export interface SettingsExportResult {
  path: string;
  counts: TransferCounts;
  /** false - логины и пароли прокси в файл не попали. */
  with_secrets: boolean;
}

/** Что внутри файла, до загрузки (ничего не меняет). */
export interface SettingsImportPreview {
  /** Версия формата файла. */
  version: number;
  /** Когда сохранён, ISO 8601. */
  saved_at: string;
  /** Имя компьютера, на котором сохранили. */
  computer: string;
  counts: TransferCounts;
  /** Файл сохранён более новой версией программы: загружать нельзя. */
  newer: boolean;
  /** В файле есть логины и пароли прокси. */
  has_secrets: boolean;
}

export type SettingsImportMode = "merge" | "replace";

/** Итог загрузки. При «replace» added - сколько стало загружено. */
export interface SettingsImportResult {
  added: TransferCounts;
  /** Имена приложений из файла, которых нет на этом компьютере. */
  skipped_apps: string[];
  /** Копия прежних настроек, сделанная перед «Заменить всё»; null - копии нет. */
  backup_path?: string | null;
}
