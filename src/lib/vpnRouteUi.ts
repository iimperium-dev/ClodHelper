import type { VpnFallback } from "./types";
import type { ProxyState, RouteLive, RouteUp } from "./status";
import { isAuthReason, isRefusedReason, isStallReason, type CauseAction } from "./proxyCause";
import { isMac } from "./platform";

/*
  Запасной путь к прокси: что показать человеку. Одна чистая функция на
  каждый вопрос (без React): входы - настройка (vpn_fallback_get), ответ моста
  (status.tsx, route) и проверки прокси (ProxyState.viaVpn). Все тексты - здесь.

  Главное правило текстов: VPN только помогает дойти до прокси. Приложения
  выходят в интернет через прокси, как и раньше. Ни одна фраза не должна
  читаться как «трафик идёт через VPN». Адресов прокси здесь нет нигде.
*/

/* ───────────────────────── Тексты ───────────────────────── */

export const ROUTE_TEXT = {
  group: "Запасной путь к прокси",
  rowTitle: "Если прокси не отвечает напрямую",
  summaryOff: "Выключен",
  summaryOn: "Включён",
  summaryVia: (vpn: string) => `Включён, до прокси через ${vpn}`,
  summaryLoading: "Узнаю…",
  summaryWaiting: "Включится, когда мост заработает",
  summaryPaused: "Включён, но сейчас на паузе",
  explain: "Если прокси не отвечает напрямую, программа подключится к нему через VPN, который вы включили.",
  chain: ["Вы", "VPN", "прокси", "Claude"],
  chainLabel: "Вы - VPN - прокси - Claude",
  where: "VPN только помогает дойти до прокси. Приложения, как и раньше, выходят в интернет через прокси.",
  noVpn: "Если VPN отключится, программа снова пойдёт к прокси напрямую.",
  toggle: "Включить запасной путь",
  saveError: "Не получилось сохранить. Попробуйте ещё раз.",
  needTun: (app: string | null) =>
    app
      ? `Сейчас ${app} работает без режима TUN. Запасной путь заработает, когда вы включите в ${app} режим TUN.`
      : "Сейчас VPN работает без режима TUN. Запасной путь заработает, когда вы включите в нём режим TUN.",
  workVpn: "Сейчас включён рабочий VPN. Через него программа к прокси не пойдёт.",
  happNote: (maybe: boolean) => (maybe ? "Возможно, в Happ прокси в исключениях." : "В Happ прокси в исключениях."),
  proxiesRow: "Запасной путь к прокси",
  tipButton: "Что такое запасной путь к прокси",
  tipNow: (vpn: string) => `Сейчас программа подключается к прокси через ${vpn}.`,

  // Подписи у прокси.
  via: (vpn: string) => `до прокси через ${vpn}`,
  trying: (vpn: string) => `Пробую дойти до прокси через ${vpn}…`,
  failed: (vpn: string) => `Через ${vpn} тоже не отвечает`,
  refused: (vpn: string) => `Через ${vpn} прокси не пускает`,
  needTunLabel: (app: string | null) => `В ${app ?? "VPN"} нужен режим TUN`,
  noTun: "VPN в режиме TUN не найден",
  happLabel: "В Happ прокси в исключениях",
  addProxy: "Добавить прокси",
  howTun: "Как включить",
  more: "Подробнее",
  howRemove: "Как убрать",

  // Причина в раскрытой строке («Обзор», «Прокси»).
  causeTryingSilent: "Прокси принимает соединение, но молчит. Пробую дойти до него через VPN.",
  causeTrying: "Напрямую прокси не отвечает. Пробую дойти до него через VPN.",
  causeFailed:
    "Прокси не отвечает ни напрямую, ни через VPN. Похоже, сервер не работает. Уточните у продавца или добавьте другой прокси.",
  causeHapp: "Если в Happ прокси стоит в исключениях, уберите его оттуда.",
  causeRefused:
    "Через VPN прокси не пускает: похоже, он пускает только с вашего адреса. Уточните у продавца или добавьте другой прокси.",
  causeOffline: "Похоже, пропал интернет. Когда он вернётся, программа сама подключится к прокси.",
  causeCaptive: "Похоже, сеть просит войти через браузер, как в кафе или гостинице. Откройте любой сайт и войдите.",

  // Подсказка на «Обзоре», когда запасной путь выключен.
  offerTitle: "Есть запасной путь",
  offerText: (vpn: string) => `Напрямую прокси не отвечает, а через ${vpn} отвечает.`,
  offerOpen: "Открыть настройку",
  offerOpenSr: "Есть запасной путь. Открыть настройку",
  offerHide: "Скрыть",
  offerHideSr: "Скрыть подсказку про запасной путь",

  // Озвучка подписи у прокси.
  announce: (name: string | null, text: string) =>
    name ? `Прокси «${name}»: ${text}` : text.charAt(0).toUpperCase() + text.slice(1),

  // Окно «Режим TUN».
  tunTitle: (name: string | null) => (name ? `Режим TUN в ${name}` : "Запасной путь к прокси"),
  tunNamed: (name: string) => [
    `Без этого режима программа не может дойти через ${name} до прокси.`,
    `В режиме TUN через ${name} пойдут все программы компьютера. Так работает сам ${name}. Приложения из списка по-прежнему выходят через прокси.`,
  ],
  tunUnknown: [
    "Программа не нашла VPN в режиме TUN.",
    "Если VPN включён, включите в нём режим TUN. Без него программа не может дойти через VPN до прокси.",
    "Если VPN нет, запасной путь не поможет. Добавьте другой прокси.",
    "VPN на роутере или телефоне программе не поможет: ей нужен VPN на этом компьютере.",
  ],
  tunStep1: (name: string) => `Откройте ${name}.`,
  tunStep2: (name: string) =>
    TUN_STEP2[name] ??
    `Включите режим TUN. Обычно переключатель на главном экране или в настройках ${name}. Системный прокси в ${name} выключите.`,
  tunAdmin: isMac
    ? "Система может попросить пароль администратора. Введите его."
    : "Windows может попросить разрешение администратора. Согласитесь.",
  tunStep3: (name: string) =>
    `Подключите ${name}. Если он уже был подключён, отключите и подключите снова. Программа заметит это сама.`,
  tunWayOut: "Не хотите менять режим - добавьте другой прокси.",
  ok: "Понятно",

  // Окно «Прокси в исключениях Happ».
  happTitle: "Прокси в исключениях Happ",
  happText: (maybe: boolean) =>
    `${maybe ? "Возможно, раньше" : "Раньше"} программа добавила прокси в исключения Happ. Пока он там, Happ не поможет дойти до прокси.`,
  happSteps: [
    "Откройте Happ.",
    "В маршрутизации уберите правило Clod Helper или верните прежние правила.",
    "Переподключите Happ.",
  ],
  happDone: "Убрал",
  happError: "Не получилось. Попробуйте ещё раз.",

  // Окно «Исключения VPN» и подсказка на «Обзоре», пока запасной путь включён.
  helpOn: "Запасной путь включён: программа сама пойдёт к прокси через VPN. Исключения не нужны.",

  // «Проверка по шагам», шаг VPN.
  stepVia: (vpn: string) => `До прокси через ${vpn}. Приложения выходят через прокси.`,
  stepFailed: "Прокси не отвечает ни напрямую, ни через VPN",
  stepOffer: (vpn: string) =>
    `Есть запасной путь. Напрямую прокси не отвечает, через ${vpn} отвечает. Включите запасной путь в «Настройках».`,
  stepOn: (vpn: string) => `${vpn} включён`,
  causeVpn: "VPN мешает мосту",
  causeFailedShort: "прокси не отвечает ни напрямую, ни через VPN",
  causeRefusedShort: "прокси не пускает через VPN",
  causeHappShort: "прокси в исключениях Happ",
  causeNeedTunShort: (app: string | null) => `${app ?? "VPN"} без режима TUN`,

  // Мастер: проверка не прошла, а через VPN прокси отвечает.
  wizTitle: "Есть запасной путь",
  wizText: (vpn: string) =>
    `Напрямую прокси не отвечает, а через ${vpn} отвечает. Программа может подключаться к нему через VPN. Приложения всё равно выходят в интернет через прокси.`,
  wizOn: "Запасной путь включён",
  wizCause: "Напрямую прокси не отвечает.",
} as const;

/** Шаг 2 окна «Режим TUN» для программ, где надписи сверены по их исходникам. */
const TUN_STEP2: Record<string, string> = {
  v2rayN: "В главном окне v2rayN включите «Включить TUN». Для системного прокси выберите «Очистить системный прокси».",
  Hiddify: "В настройках Hiddify откройте «Режим службы» и выберите «VPN».",
  "Clash Verge": "Сначала нажмите «Установить службу», потом включите «Режим TUN». Системный прокси выключите.",
  FlClash: "Включите TUN. Он работает только с правами администратора. Системный прокси выключите.",
};

/* ───────────────────────── Что известно ───────────────────────── */

/** Всё, из чего складывается картина (см. useRouteWorld). */
export interface RouteWorld {
  /** Настройка (vpnRoute.ts): fb.enabled - как стоит тумблер. */
  fb: VpnFallback | null;
  fbState: "loading" | "ready" | "none";
  offerOff: string | null;
  /** Ответ моста. */
  route: RouteLive;
  /** Мост работает; null - ещё не знаем. */
  running: boolean | null;
  proxies: ProxyState[];
}

/** none - функции нет (Linux, старый мост); loading - ещё не знаем;
    waiting - включено, а мост стоит; paused - включено, но рабочий VPN;
    via - мост сейчас идёт к какому-то прокси через VPN. */
export type RouteMode = "none" | "loading" | "off" | "waiting" | "paused" | "on" | "via";

/** Имя VPN для текста: программа, которую знает человек; не узнали - «VPN». */
export const vpnName = (fb: VpnFallback | null) => fb?.vpn_name || "VPN";

/** Показывать ли запасной путь вообще (раздел в «Настройках»). На Linux и со
    старым мостом - нет. Мост стоит - показываем сохранённое значение. */
export function routeVisible(w: RouteWorld): boolean {
  if (w.fbState === "none") return false;
  if (!w.fb) return w.route.bridge === true;
  if (!w.fb.platform) return false;
  return w.fb.supported || w.route.bridge === true || w.running === false;
}

export function routeMode(w: RouteWorld): RouteMode {
  if (!routeVisible(w)) return "none";
  const fb = w.fb;
  if (!fb) return "loading";
  if (!fb.enabled) return "off";
  if (w.running === false) return "waiting";
  if (fb.paused) return "paused";
  if (w.route.enabled && w.route.ups.some((u) => u.path === "vpn")) return "via";
  return "on";
}

/** Мост применяет запасной путь прямо сейчас. */
const applied = (w: RouteWorld) => {
  const m = routeMode(w);
  return (m === "on" || m === "via") && w.route.bridge === true && w.route.enabled;
};

/** Свёрнутая строка в «Настройках». */
export function routeSummary(w: RouteWorld): string {
  switch (routeMode(w)) {
    case "loading":
      return ROUTE_TEXT.summaryLoading;
    case "off":
      return ROUTE_TEXT.summaryOff;
    case "waiting":
      return ROUTE_TEXT.summaryWaiting;
    case "paused":
      return ROUTE_TEXT.summaryPaused;
    case "via":
      return ROUTE_TEXT.summaryVia(vpnName(w.fb));
    case "on":
      return ROUTE_TEXT.summaryOn;
    default:
      return "";
  }
}

/** Тихие строки в раскрытом разделе «Настроек»: что мешает запасному пути. */
export interface RouteNote {
  kind: "work" | "needTun" | "happ";
  text: string;
  /** Ссылка рядом: окно «Режим TUN» или «Прокси в исключениях Happ». */
  link?: { text: string; does: "tun" | "happ" };
}

export function routeNotes(w: RouteWorld): RouteNote[] {
  const fb = w.fb;
  if (!fb || !routeVisible(w)) return [];
  const out: RouteNote[] = [];
  if (fb.work_vpn) out.push({ kind: "work", text: ROUTE_TEXT.workVpn });
  else if (fb.need_tun && !fb.tunnel) {
    out.push({ kind: "needTun", text: ROUTE_TEXT.needTun(fb.need_tun_app), link: { text: ROUTE_TEXT.howTun, does: "tun" } });
  }
  if (fb.enabled && (fb.excluded_in_happ || fb.happ_rule_maybe)) {
    out.push({
      kind: "happ",
      text: ROUTE_TEXT.happNote(!fb.excluded_in_happ),
      link: { text: ROUTE_TEXT.howRemove, does: "happ" },
    });
  }
  return out;
}

/* ───────────────────────── Подпись у прокси ───────────────────────── */

export type RouteDoes = "add" | "tun" | "happ";

export interface RouteLabel {
  kind: "via" | "trying" | "failed" | "refused" | "needTun" | "noTun" | "happ";
  text: string;
  tone: "muted" | "warn";
  /** Кнопка рядом (только у прокси Claude). */
  action?: { text: string; does: RouteDoes };
  /** «i» с пояснением рядом (только у прокси Claude). */
  tip?: boolean;
}

/** Вид причины, при которой VPN может помочь дойти до прокси. Замирание,
    отказ (403), неверный пароль и ошибка самого прокси сюда не входят: VPN
    им не поможет, у них свой совет из 1.1.0. */
export function routeCauseKind(reason?: string): "silent" | "closed" | "timeout" | "bridge" | null {
  const r = reason ?? "";
  if (isStallReason(r) || isRefusedReason(r) || isAuthReason(r)) return null;
  if (/молчит|блокирует/i.test(r)) return "silent";
  if (/порт закрыт|сервер выключен|не удалось подключиться|^Прокси не отвечает$/i.test(r)) return "closed";
  if (/не ответил за/i.test(r)) return "timeout";
  if (/Мост не может/.test(r)) return "bridge";
  return null;
}

/** Прокси не работает, и VPN мог бы помочь до него дойти. */
function eligible(p: ProxyState, u: RouteUp): boolean {
  const failing = p.state === "down" || (p.state === "unstable" && u.failing);
  if (!failing || p.muted || p.coveredBy !== undefined || p.stalled) return false;
  if (isStallReason(p.reason) || isRefusedReason(p.reason) || isAuthReason(p.reason)) return false;
  return p.viaVpn === true || routeCauseKind(p.reason) !== null;
}

/** Нет интернета или страница входа: про «сервер не работает» молчим. */
const netDown = (fb: VpnFallback) => fb.internet === "offline" || fb.internet === "captive";

/** VPN, который забирает весь трафик, видят и мост, и программа. Видит
    только один - это на миг (VPN включают или выключают): молчим. */
const tunnelSeen = (w: RouteWorld) => w.route.tunnel && !!w.fb?.tunnel;
const tunnelGone = (w: RouteWorld) => !w.route.tunnel && !w.fb?.tunnel;

/** Подпись второй строкой у прокси №i (индекс как в мосте); null - ничего. */
export function routeLabelAt(w: RouteWorld, i: number): RouteLabel | null {
  const fb = w.fb;
  if (!fb || !applied(w)) return null;
  const p = w.proxies[i];
  const u = w.route.ups[i];
  if (!p || !u) return null;
  const primary = i === fb.upstream;
  const vpn = vpnName(fb);
  if (u.path === "vpn" && (p.state === "ok" || p.state === "slow")) {
    return { kind: "via", text: ROUTE_TEXT.via(vpn), tone: "muted", tip: primary };
  }
  if (!eligible(p, u)) return null;
  if (u.excludedInHapp || (primary && fb.excluded_in_happ)) {
    return primary
      ? { kind: "happ", text: ROUTE_TEXT.happLabel, tone: "warn", action: { text: ROUTE_TEXT.howRemove, does: "happ" } }
      : null;
  }
  if (tunnelGone(w)) {
    if (!primary) return null;
    return fb.need_tun
      ? { kind: "needTun", text: ROUTE_TEXT.needTunLabel(fb.need_tun_app), tone: "warn", action: { text: ROUTE_TEXT.howTun, does: "tun" } }
      : { kind: "noTun", text: ROUTE_TEXT.noTun, tone: "warn", action: { text: ROUTE_TEXT.more, does: "tun" } };
  }
  if (!tunnelSeen(w)) return null;
  const add = primary ? { text: ROUTE_TEXT.addProxy, does: "add" as const } : undefined;
  if (u.viaFailed || u.viaRefused) {
    if (netDown(fb)) return null;
    return u.viaRefused
      ? { kind: "refused", text: ROUTE_TEXT.refused(vpn), tone: "warn", action: add, tip: primary }
      : { kind: "failed", text: ROUTE_TEXT.failed(vpn), tone: "warn", action: add, tip: primary };
  }
  return { kind: "trying", text: ROUTE_TEXT.trying(vpn), tone: "muted", tip: primary };
}

/** Причина в раскрытой строке вместо совета 1.1.0; null - совет 1.1.0.
    happ - рядом ссылка «Как убрать» (окно про исключения Happ). */
export interface RouteCause {
  text: string;
  action: CauseAction;
  happ?: boolean;
}

export function routeCauseAt(w: RouteWorld, i: number): RouteCause | null {
  const fb = w.fb;
  if (!fb || !applied(w)) return null;
  const p = w.proxies[i];
  const u = w.route.ups[i];
  if (!p || !u || !eligible(p, u)) return null;
  const primary = i === fb.upstream;
  if (u.excludedInHapp || (primary && fb.excluded_in_happ) || !tunnelSeen(w)) return null;
  if (u.viaFailed || u.viaRefused) {
    if (fb.internet === "offline") return { text: ROUTE_TEXT.causeOffline, action: "recheck" };
    if (fb.internet === "captive") return { text: ROUTE_TEXT.causeCaptive, action: "recheck" };
    const action: CauseAction = primary ? "addPrimary" : "recheck";
    if (u.viaRefused) return { text: ROUTE_TEXT.causeRefused, action };
    return fb.happ
      ? { text: `${ROUTE_TEXT.causeFailed} ${ROUTE_TEXT.causeHapp}`, action, happ: primary }
      : { text: ROUTE_TEXT.causeFailed, action };
  }
  const silent = routeCauseKind(p.reason) === "silent";
  return { text: silent ? ROUTE_TEXT.causeTryingSilent : ROUTE_TEXT.causeTrying, action: "recheck" };
}

/** Строка под выходом на «Обзоре», пока мост идёт к нему через VPN. */
export function routeExitLine(w: RouteWorld, exit: number | null): string | null {
  if (exit === null) return null;
  return routeLabelAt(w, exit)?.kind === "via" ? ROUTE_TEXT.via(vpnName(w.fb)) : null;
}

/** «Есть запасной путь» на «Обзоре»: выключено, а прокси Claude отвечает
    только через VPN (проверка программы прошла через VPN, мост напрямую не
    дошёл несколько раз подряд). Скрытую - до нового обрыва не показываем. */
export interface RouteOffer {
  index: number;
  host: string;
  vpn: string;
}

export function routeOffer(w: RouteWorld): RouteOffer | null {
  const fb = w.fb;
  if (!fb || routeMode(w) !== "off" || w.route.bridge !== true || w.running !== true) return null;
  if (!fb.tunnel || fb.work_vpn || fb.excluded_in_happ || netDown(fb)) return null;
  const i = fb.upstream;
  const p = w.proxies[i];
  const u = w.route.ups[i];
  // Проверка через VPN прошла (прокси не «не работает»), а мост напрямую - нет.
  if (!p || !u || p.backupOf !== undefined || !p.viaVpn || !u.failing) return null;
  if (p.state === "down" || p.state === "unknown") return null;
  if (p.muted || p.coveredBy !== undefined || p.stalled) return null;
  if (isStallReason(p.reason) || isRefusedReason(p.reason) || isAuthReason(p.reason)) return null;
  if (w.offerOff === p.host) return null;
  return { index: i, host: p.host, vpn: vpnName(fb) };
}

/** Запасной путь включён и работает (не пауза, мост запущен): советы
    «добавьте исключения» и «выключите VPN» ему противоречат. */
export function routeOn(w: RouteWorld): boolean {
  const m = routeMode(w);
  return m === "on" || m === "via";
}

/** Старое предупреждение «Включён VPN… выключите VPN или добавьте исключение»
    спорит с запасным путём: пока он включён или предложен - его нет.
    Спокойная строка «мост ходит мимо VPN» - неправда, пока путь через VPN.
    on - вместо предупреждения одна строка: исключения не нужны. */
export function vpnNoticeQuiet(w: RouteWorld): { warning: boolean; calm: boolean; on: boolean } {
  const m = routeMode(w);
  return {
    warning: m === "loading" || m === "on" || m === "via" || routeOffer(w) !== null,
    calm: m === "loading" || m === "via",
    on: routeOn(w),
  };
}

/* ───────────────────────── «Проверка по шагам» ───────────────────────── */

/** Шаг «VPN», когда запасной путь включён или его можно предложить.
    does - действие: добавить прокси (основным), окна «Режим TUN» и
    «Исключения Happ», раздел в «Настройках». root - это и есть причина, по
    которой прокси или Claude не отвечают: итог проверки - по шагу VPN. */
export interface RouteCheck {
  bad: boolean;
  summary: string;
  cause?: string;
  detail?: string;
  does?: { text: string; kind: "add" | "tun" | "happ" | "settings" };
  root?: boolean;
}

/** null - шаг как в 1.1.0 (запасного пути нет, он выключен и предлагать нечего,
    на паузе или мост его ещё не применил). i - прокси Claude (индекс в мосте). */
export function routeCheck(w: RouteWorld, i: number, vpnActive: boolean): RouteCheck | null {
  const fb = w.fb;
  if (!fb) return null;
  const T = ROUTE_TEXT;
  const vpn = vpnName(fb);
  if (routeMode(w) === "off") {
    // Скрытая на «Обзоре» подсказка здесь не скрыта: человек сам ищет причину.
    if (!vpnActive || !routeOffer({ ...w, offerOff: null })) return null;
    return {
      bad: true,
      summary: T.stepOn(fb.vpn_name ? `VPN ${fb.vpn_name}` : "VPN"),
      cause: T.causeVpn,
      detail: T.stepOffer(vpn),
      does: { text: T.offerOpen, kind: "settings" },
      root: true,
    };
  }
  if (!routeOn(w)) return null;
  const label = routeLabelAt(w, i);
  switch (label?.kind) {
    case "via":
      return { bad: false, summary: T.stepVia(vpn) };
    case "trying":
      return { bad: false, summary: T.trying(vpn) };
    case "failed":
      return {
        bad: true,
        summary: T.stepFailed,
        cause: T.causeFailedShort,
        detail: fb.happ ? `${T.causeFailed} ${T.causeHapp}` : T.causeFailed,
        does: { text: T.addProxy, kind: "add" },
        root: true,
      };
    case "refused":
      return {
        bad: true,
        summary: T.refused(vpn),
        cause: T.causeRefusedShort,
        detail: T.causeRefused,
        does: { text: T.addProxy, kind: "add" },
        root: true,
      };
    case "happ":
      return {
        bad: true,
        summary: T.happLabel,
        cause: T.causeHappShort,
        detail: T.happText(false),
        does: { text: T.howRemove, kind: "happ" },
        root: true,
      };
    case "needTun":
      return {
        bad: true,
        summary: T.needTunLabel(fb.need_tun_app),
        cause: T.causeNeedTunShort(fb.need_tun_app),
        detail: T.needTun(fb.need_tun_app),
        does: { text: T.howTun, kind: "tun" },
        root: true,
      };
    default:
      // VPN нет совсем («не найден») или прокси не про VPN: шаг как в 1.1.0,
      // но без совета про исключения (его отсекает checkSteps по routeOn).
      return null;
  }
}
