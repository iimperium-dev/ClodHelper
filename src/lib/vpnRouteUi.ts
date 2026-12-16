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

/** «В Happ нужен…» - «в Happ нужен…»; «VPN …» остаётся как есть. */
function lowerFirst(t: string): string {
  return /^[А-ЯЁA-Z][а-яёa-z]/.test(t) ? t.charAt(0).toLowerCase() + t.slice(1) : t;
}

export const ROUTE_TEXT = {
  group: "Запасной путь к прокси",
  rowTitle: "Если прокси не отвечает напрямую",
  summaryOff: "Выключен",
  summaryOn: "Включён",
  summaryVia: (vpn: string) => `Включён, до прокси через ${vpn}`,
  summaryLoading: "Узнаю…",
  summaryWaiting: "Включится, когда мост заработает",
  summaryPaused: "Включён, но сейчас на паузе",
  summaryNeedTun: (app: string | null) => `Включён, но в ${app ?? "VPN"} нужен режим TUN`,
  summaryHapp: "Включён, но прокси в исключениях Happ",
  explain: "Если прокси не отвечает напрямую, программа подключится к нему через VPN, который вы включили.",
  /** То же в раскрытом разделе «Настроек»: «Если прокси не отвечает напрямую» - уже в строке над ним. */
  explainThen: "Тогда программа подключится к нему через VPN, который вы включили.",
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
  happLabel: (maybe: boolean) => (maybe ? "Возможно, в Happ прокси в исключениях" : "В Happ прокси в исключениях"),
  addProxy: "Добавить прокси",
  howTun: "Как включить",
  more: "Подробнее",
  howRemove: "Как убрать",

  // Причина в раскрытой строке («Обзор», «Прокси», трей).
  causeTryingSilent: (vpn: string) => `Прокси принимает соединение, но молчит. Пробую дойти до него через ${vpn}.`,
  causeTrying: (vpn: string) => `Напрямую прокси не отвечает. Пробую дойти до него через ${vpn}.`,
  causeFailed: (vpn: string) =>
    `Прокси не отвечает ни напрямую, ни через ${vpn}. Похоже, сервер не работает. Уточните у продавца или добавьте другой прокси.`,
  /** Не вышло и так, а есть ли интернет, программа ещё не знает: о «сервер не работает» молчим. */
  causeFailedUnsure: (vpn: string) => `Прокси не отвечает ни напрямую, ни через ${vpn}. Проверьте ещё раз через минуту.`,
  /** Не вышло и так, а правило Happ «напрямую» могло остаться с прежних версий. */
  causeFailedHapp:
    "Прокси не отвечает ни напрямую, ни через Happ. Возможно, он в исключениях Happ: тогда уберите его оттуда. Если нет, уточните у продавца или добавьте другой прокси.",
  causeHapp: "Если в Happ прокси стоит в исключениях, уберите его оттуда.",
  causeHappEx: "Напрямую прокси не отвечает, а через Happ к нему не дойти: он в исключениях Happ. Уберите его оттуда.",
  causeNeedTun: (app: string | null) => {
    const v = app ?? "VPN";
    return `Напрямую прокси не отвечает, а через ${v} программа к нему не пойдёт: ${v} работает без режима TUN.`;
  },
  causeRefused: (vpn: string) =>
    `Через ${vpn} прокси отказывает: похоже, он принимает подключения только с вашего адреса. Уточните у продавца или добавьте другой прокси.`,
  /** Только что перешли на путь через VPN: перебои - от прежних обрывов. */
  causeVia: (vpn: string) => `Напрямую прокси перестал отвечать. Теперь программа подключается к нему через ${vpn}.`,
  causeOffline: "Похоже, пропал интернет. Когда он вернётся, программа сама подключится к прокси.",
  causeCaptive: "Похоже, сеть просит войти через браузер, как в кафе или гостинице. Откройте любой сайт и войдите.",

  // Подсказка на «Обзоре», когда запасной путь выключен.
  offerTitle: "Есть запасной путь",
  offerText: (vpn: string) => `Напрямую прокси не отвечает, а через ${vpn} отвечает.`,
  offerOpen: "Открыть настройку",
  offerOpenSr: "Есть запасной путь. Открыть настройку",
  offerHide: "Скрыть",
  offerHideSr: "Скрыть подсказку про запасной путь",

  // Озвучка подписи у прокси Claude: что это за строка, без имени и адреса прокси.
  announce: (text: string) => `Запасной путь: ${lowerFirst(text)}`,

  // Окно «Режим TUN».
  tunTitle: (name: string | null) => (name ? `Режим TUN в ${name}` : "Запасной путь к прокси"),
  tunNamed: (name: string) => [
    `Без этого режима программа не может дойти через ${name} до прокси.`,
    `В режиме TUN через ${name} пойдут все программы компьютера. Так работает сам ${name}. Приложения из списка по-прежнему выходят через прокси.`,
  ],
  tunUnknown: [
    "Программа не нашла VPN в режиме TUN.",
    "Если VPN включён, включите в нём режим TUN. Без него программа не может дойти через VPN до прокси.",
    "Запасному пути нужен VPN на этом компьютере: VPN на роутере или телефоне ему не поможет.",
    "Если VPN нет, запасной путь не поможет. Добавьте другой прокси.",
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
  happTitle: (maybe: boolean) => (maybe ? "Возможно, прокси в исключениях Happ" : "Прокси в исключениях Happ"),
  happText: (maybe: boolean) =>
    `${maybe ? "Возможно, раньше" : "Раньше"} программа добавила прокси в исключения Happ. Пока он там, Happ не поможет дойти до прокси.`,
  happSteps: [
    "Откройте Happ.",
    "В маршрутизации уберите правило Clod Helper или верните прежние правила.",
    "Переподключите Happ.",
  ],
  happDone: "Убрал",
  happError: "Не получилось. Попробуйте ещё раз.",

  // Окно «Исключения VPN» и строка на «Обзоре», пока запасной путь включён.
  helpOn: "Запасной путь включён: если напрямую прокси не ответит, программа сама попробует дойти до него через VPN. Исключения не нужны.",

  // «Проверка по шагам».
  stepVia: (vpn: string) => `До прокси через ${vpn}`,
  stepOffer: (vpn: string) =>
    `Есть запасной путь. Напрямую прокси не отвечает, через ${vpn} отвечает. Включите запасной путь в «Настройках».`,
  stepOn: (vpn: string) => `${vpn} включён`,
  /** Шаг «Прокси отвечает», когда причину объясняет шаг VPN. */
  stepProxyDirect: "Напрямую прокси не отвечает.",
  causeVpn: "VPN мешает мосту",
  causeFailedShort: (vpn: string) => `прокси не отвечает ни напрямую, ни через ${vpn}`,
  causeRefusedShort: (vpn: string) => `прокси не пускает через ${vpn}`,
  causeHappShort: "прокси в исключениях Happ",
  causeNeedTunShort: (app: string | null) => `в ${app ?? "VPN"} нужен режим TUN`,

  // Мастер: проверка не прошла, а через VPN прокси отвечает.
  wizTitle: "Есть запасной путь",
  wizText: (vpn: string | null) =>
    vpn
      ? `Напрямую прокси не отвечает, а через ${vpn} отвечает. Программа может подключаться к нему через VPN. Приложения всё равно выходят в интернет через прокси.`
      : "Напрямую прокси не отвечает, а через VPN отвечает. Программа может подключаться к нему так. Приложения всё равно выходят в интернет через прокси.",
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
  /** Мост с запасным путём уже отвечал, пока программа запущена: раздел не
      прячем, если мост на миг не ответил. */
  seen?: boolean;
  /** Нажали «Убрал» (правило Happ), а мост ещё не попробовал заново: прежние
      неудачи через VPN и догадку про Happ не показываем. */
  happHold?: boolean;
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

/** Показывать ли запасной путь вообще (раздел в «Настройках»): система
    поддерживается и мост умеет. На Linux и со старым мостом - нет. Мост на
    миг не ответил - показываем, раз он уже отвечал; мост стоит - по версии
    установленного (старый на паузе программа не обновляет). */
export function routeVisible(w: RouteWorld): boolean {
  if (w.fbState === "none") return false;
  if (!w.fb) return w.route.bridge === true;
  if (!w.fb.platform) return false;
  if (w.fb.supported || w.route.bridge === true || w.seen === true) return true;
  return w.running !== true && w.fb.bridge_installed === true;
}

export function routeMode(w: RouteWorld): RouteMode {
  if (!routeVisible(w)) return "none";
  const fb = w.fb;
  if (!fb) return "loading";
  if (!fb.enabled) return "off";
  if (w.running === false) return "waiting";
  if (fb.paused) return "paused";
  if (w.route.enabled && w.route.ups.some((u) => onVpn(w, u))) return "via";
  return "on";
}

/** Мост сейчас правда идёт к прокси через VPN: его решение «через VPN» и
    туннель, через который можно идти. VPN пропал (решение ещё ждёт 30 с) или
    туннель не одобрен - мост ходит как в 1.0, «через VPN» было бы неправдой. */
const onVpn = (w: RouteWorld, u: RouteUp) => u.path === "vpn" && w.route.usable;

/** Мост применяет запасной путь прямо сейчас. */
const applied = (w: RouteWorld) => {
  const m = routeMode(w);
  return (m === "on" || m === "via") && w.route.bridge === true && w.route.enabled;
};

/** Свёрнутая строка в «Настройках». */
export function routeSummary(w: RouteWorld): string {
  const fb = w.fb;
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
      return ROUTE_TEXT.summaryVia(vpnName(fb));
    case "on":
      // Включён, а работать не может: видно и в свёрнутом виде.
      if (fb?.need_tun && !fb.tunnel) return ROUTE_TEXT.summaryNeedTun(fb.need_tun_app);
      if (fb?.excluded_in_happ) return ROUTE_TEXT.summaryHapp;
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
  // Выключено - «заработает, когда…» было бы неправдой: ничего не советуем.
  else if (fb.enabled && fb.need_tun && !fb.tunnel) {
    out.push({ kind: "needTun", text: ROUTE_TEXT.needTun(fb.need_tun_app), link: { text: ROUTE_TEXT.howTun, does: "tun" } });
  }
  if (fb.enabled && (fb.excluded_in_happ || (fb.happ_rule_maybe && !w.happHold))) {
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

/** Мост сам ходит к прокси и не дошёл напрямую: только тогда он пробует
    через VPN. К прокси без трафика (запасной в пуле, Claude молчит) мост не
    идёт вовсе - «Пробую…» было бы неправдой. */
const bridgeTries = (u: RouteUp) => u.failing || u.directDown;

/** Путь через VPN работает: прокси отвечает (или сбоит от прежних обрывов). */
const viaWorks = (w: RouteWorld, p: ProxyState, u: RouteUp) =>
  onVpn(w, u) && (p.state === "ok" || p.state === "slow" || (p.state === "unstable" && !u.failing));

/** Нет интернета или страница входа: про «сервер не работает» молчим. */
const netDown = (fb: VpnFallback) => fb.internet === "offline" || fb.internet === "captive";

/** Интернет точно есть: программа проверила его (у прокси Claude) или прокси
    Claude отвечает. Пока не знаем - про «сервер не работает» тоже молчим. */
function netOk(w: RouteWorld): boolean {
  const fb = w.fb;
  if (!fb || netDown(fb)) return false;
  if (fb.internet === "ok") return true;
  const p = w.proxies[fb.upstream];
  return !!p && (p.state === "ok" || p.state === "slow");
}

/** Через Happ не вышло, а правило Happ «напрямую» могло остаться. */
const happMaybe = (fb: VpnFallback, u: RouteUp) => fb.happ_rule_maybe && !fb.excluded_in_happ && u.viaFailed && !u.viaRefused;

/** Путь моста к прокси №i. После «Убрал» (правило Happ), пока мост не
    попробовал заново, прежние неудачи через VPN не в счёт. */
function upAt(w: RouteWorld, i: number): RouteUp | undefined {
  const u = w.route.ups[i];
  return u && w.happHold ? { ...u, viaFailed: false, viaRefused: false } : u;
}

/** Мост выбрал путь через VPN и он не провален: если прокси не отвечает,
    молчит не путь, а сайт или выход прокси (stage site) - «Пробую…» неправда. */
const viaChosen = (w: RouteWorld, u: RouteUp) => onVpn(w, u) && !u.viaFailed && !u.viaRefused;

/** VPN, который забирает весь трафик, видят и мост, и программа, и через
    него можно идти (программа одобрила туннель). Видит только один - это на
    миг (VPN включают или выключают): молчим. */
const tunnelSeen = (w: RouteWorld) => w.route.tunnel && w.route.usable && !!w.fb?.tunnel;
const tunnelGone = (w: RouteWorld) => !w.route.tunnel && !w.fb?.tunnel;

/** Подпись второй строкой у прокси №i (индекс как в мосте); null - ничего. */
export function routeLabelAt(w: RouteWorld, i: number): RouteLabel | null {
  const fb = w.fb;
  if (!fb || !applied(w)) return null;
  const p = w.proxies[i];
  const u = upAt(w, i);
  if (!p || !u) return null;
  const primary = i === fb.upstream;
  const vpn = vpnName(fb);
  if (viaWorks(w, p, u)) return { kind: "via", text: ROUTE_TEXT.via(vpn), tone: "muted", tip: primary };
  // Второго пути нет вовсе (IPv6, свой адрес, имя не нашлось): совет 1.1.0.
  if (u.noSecondPath) return null;
  // Путь через VPN доказан, а прокси молчит: подпись пути, причина - из 1.1.0.
  if (viaChosen(w, u)) return { kind: "via", text: ROUTE_TEXT.via(vpn), tone: "muted", tip: primary };
  if (!eligible(p, u)) return null;
  // Прямой путь работает (stage site тоже): беда не в пути, VPN не поможет.
  if (u.directOk) return null;
  const happAction = { text: ROUTE_TEXT.howRemove, does: "happ" as const };
  if (u.excludedInHapp || (primary && fb.excluded_in_happ)) {
    return primary ? { kind: "happ", text: ROUTE_TEXT.happLabel(false), tone: "warn", action: happAction } : null;
  }
  if (tunnelGone(w)) {
    if (!primary) return null;
    return fb.need_tun
      ? { kind: "needTun", text: ROUTE_TEXT.needTunLabel(fb.need_tun_app), tone: "warn", action: { text: ROUTE_TEXT.howTun, does: "tun" } }
      : { kind: "noTun", text: ROUTE_TEXT.noTun, tone: "warn", action: { text: ROUTE_TEXT.more, does: "tun" } };
  }
  if (!tunnelSeen(w)) return null;
  if (u.viaFailed || u.viaRefused) {
    if (netDown(fb)) return null;
    // Правило Happ могло остаться с прежних версий: «Как убрать» - на виду.
    if (primary && !w.happHold && happMaybe(fb, u)) return { kind: "happ", text: ROUTE_TEXT.happLabel(true), tone: "warn", action: happAction };
    // Предлагать новый прокси - только когда ясно, что интернет есть.
    const add = primary && netOk(w) ? { text: ROUTE_TEXT.addProxy, does: "add" as const } : undefined;
    return u.viaRefused
      ? { kind: "refused", text: ROUTE_TEXT.refused(vpn), tone: "warn", action: primary ? { text: ROUTE_TEXT.addProxy, does: "add" } : undefined, tip: primary }
      : { kind: "failed", text: ROUTE_TEXT.failed(vpn), tone: "warn", action: add, tip: primary };
  }
  if (!bridgeTries(u)) return null;
  return { kind: "trying", text: ROUTE_TEXT.trying(vpn), tone: "muted", tip: primary };
}

/** Причина в раскрытой строке вместо совета 1.1.0; null - совет 1.1.0.
    link - ссылка рядом: окно про исключения Happ или про режим TUN.
    net - причина в интернете, а не в прокси (offline или captive). */
export interface RouteCause {
  text: string;
  action: CauseAction;
  link?: { text: string; does: "happ" | "tun"; app?: string | null };
  net?: "offline" | "captive";
}

export function routeCauseAt(w: RouteWorld, i: number): RouteCause | null {
  const fb = w.fb;
  if (!fb || !applied(w)) return null;
  const p = w.proxies[i];
  const u = upAt(w, i);
  if (!p || !u) return null;
  const primary = i === fb.upstream;
  const vpn = vpnName(fb);
  // Только что перешли на VPN: прокси ещё «сбоит» по старым обрывам.
  if (viaWorks(w, p, u) && p.state === "unstable") return { text: ROUTE_TEXT.causeVia(vpn), action: "recheck" };
  // Второго пути нет, путь через VPN уже выбран или прямой путь работает:
  // причина не в пути - совет 1.1.0.
  if (u.noSecondPath || viaChosen(w, u)) return null;
  if (!eligible(p, u)) return null;
  if (u.directOk) return null;
  const happLink = { text: ROUTE_TEXT.howRemove, does: "happ" as const };
  if (u.excludedInHapp || (primary && fb.excluded_in_happ)) return { text: ROUTE_TEXT.causeHappEx, action: "recheck", link: happLink };
  if (tunnelGone(w)) {
    // VPN без режима TUN: через него не пойти. VPN нет вовсе - совет 1.1.0 и так верен.
    if (primary && fb.need_tun) {
      return { text: ROUTE_TEXT.causeNeedTun(fb.need_tun_app), action: "recheck", link: { text: ROUTE_TEXT.howTun, does: "tun", app: fb.need_tun_app } };
    }
    return null;
  }
  if (!tunnelSeen(w)) return null;
  const add: CauseAction = primary ? "addPrimary" : "recheck";
  if (u.viaFailed || u.viaRefused) {
    if (fb.internet === "offline") return { text: ROUTE_TEXT.causeOffline, action: "recheck", net: "offline" };
    if (fb.internet === "captive") return { text: ROUTE_TEXT.causeCaptive, action: "recheck", net: "captive" };
    if (u.viaRefused) return { text: ROUTE_TEXT.causeRefused(vpn), action: add };
    if (primary && !w.happHold && happMaybe(fb, u)) return { text: ROUTE_TEXT.causeFailedHapp, action: "addPrimary", link: happLink };
    if (!netOk(w)) return { text: ROUTE_TEXT.causeFailedUnsure(vpn), action: "recheck" };
    return { text: ROUTE_TEXT.causeFailed(vpn), action: add };
  }
  if (!bridgeTries(u)) return null;
  const silent = routeCauseKind(p.reason) === "silent";
  return { text: silent ? ROUTE_TEXT.causeTryingSilent(vpn) : ROUTE_TEXT.causeTrying(vpn), action: "recheck" };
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
    спорит с запасным путём: пока он включён или предложен (и когда подсказку
    скрыли) - его нет. Спокойная строка «мост ходит мимо VPN» - неправда, пока
    путь через VPN. on - вместо предупреждения одна строка «исключения не
    нужны»: только пока запасной путь правда в деле у прокси Claude. */
export function vpnNoticeQuiet(w: RouteWorld): { warning: boolean; calm: boolean; on: boolean } {
  const m = routeMode(w);
  const kind = w.fb ? routeLabelAt(w, w.fb.upstream)?.kind : undefined;
  return {
    warning: m === "loading" || m === "on" || m === "via" || routeOffer({ ...w, offerOff: null }) !== null,
    calm: m === "loading" || m === "via",
    on: routeOn(w) && (kind === "via" || kind === "trying"),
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
  const cause = routeCauseAt(w, i);
  const add = { text: T.addProxy, kind: "add" as const };
  switch (label?.kind) {
    case "via":
      return { bad: false, summary: T.stepVia(vpn) };
    case "trying":
      return { bad: false, summary: T.trying(vpn) };
    case "failed":
      return {
        bad: true,
        summary: label.text,
        cause: T.causeFailedShort(vpn),
        detail: cause?.text,
        // Интернет под вопросом - сначала проверить ещё раз, а не искать другой прокси.
        does: label.action ? add : undefined,
        root: true,
      };
    case "refused":
      return { bad: true, summary: label.text, cause: T.causeRefusedShort(vpn), detail: cause?.text, does: add, root: true };
    case "happ": {
      const maybe = !fb.excluded_in_happ;
      return {
        bad: true,
        summary: label.text,
        // «Возможно» - не причина, а догадка: в итоге - что известно точно.
        cause: maybe ? T.causeFailedShort(vpn) : T.causeHappShort,
        detail: maybe ? T.causeFailedHapp : T.happText(false),
        does: { text: T.howRemove, kind: "happ" },
        root: true,
      };
    }
    case "needTun":
      // Без режима TUN запасной путь не поможет, но прокси не отвечает и без
      // VPN: итог - «прокси не отвечает», здесь - как это исправить.
      return {
        bad: true,
        summary: label.text,
        cause: T.causeNeedTunShort(fb.need_tun_app),
        detail: T.needTun(fb.need_tun_app),
        does: { text: T.howTun, kind: "tun" },
      };
    default:
      // VPN нет совсем («не найден») или прокси не про VPN: шаг как в 1.1.0,
      // но без совета про исключения (его отсекает checkSteps по routeOn).
      return null;
  }
}
