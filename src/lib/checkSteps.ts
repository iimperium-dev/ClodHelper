import {
  appsList,
  appsTraffic,
  bridgeExeLegacy,
  bridgeHealth,
  bridgePauseGet,
  checkProxy,
  claudeProxyStatus,
  claudeReach,
  globalProxyEnv,
  internetCheck,
  proxiesGet,
  proxiesPing,
  proxyAssignmentsGet,
  shimStatus,
  vpnFallbackGet,
  vpnStatus,
} from "./api";
import { causeOf, isRefusedReason } from "./proxyCause";
import { hostPort, loadGeoCache } from "./proxyGeo";
import { pauseResumePhrase } from "./pause";
import { loadCutOff, pauseStepNote } from "./pauseImpact";
import { restoreStateNow } from "./restore";
import { poolOnly, proxyStatesOf, routeLiveOf, type ProxyState } from "./status";
import { isFallback, routeSnapNow } from "./vpnRoute";
import { ROUTE_TEXT, routeCauseAt, routeCheck, routeOn, type RouteCheck, type RouteWorld } from "./vpnRouteUi";
import type { BridgeHealth } from "./types";

/*
  «Проверка по шагам»: Claude не открывается, а где сломалось - неясно. Шаги
  идут по очереди, каждый возвращает итог одной строкой и, если сломано,
  причину по-человечески и одно действие. Шаг после блокирующей проблемы
  (нет интернета, мост стоит, прокси не отвечает) пропускается.
*/

export type StepId = "net" | "bridge" | "proxy" | "country" | "reach" | "apps" | "vpn";
/** unknown - шаг проверить не вышло (команды нет или она упала): не проблема и не блокирует. */
export type StepState = "wait" | "run" | "ok" | "bad" | "skip" | "unknown";

export const STEP_TITLES: Record<StepId, string> = {
  net: "Интернет",
  bridge: "Мост",
  proxy: "Прокси отвечает",
  country: "Страна прокси",
  reach: "Claude открывается через прокси",
  apps: "Claude Desktop и Claude Code подключены",
  vpn: "VPN",
};

export const STEP_ORDER: StepId[] = ["net", "bridge", "proxy", "country", "reach", "apps", "vpn"];

export type StepAction =
  | { kind: "startBridge"; label: string }
  | { kind: "restartBridge"; label: string }
  | { kind: "openProxies"; label: string }
  /** primary - новый прокси встаёт основным. */
  | { kind: "addProxy"; label: string; primary?: boolean }
  | { kind: "openApps"; label: string }
  | { kind: "connect"; label: string; desktop: boolean; env: boolean }
  | { kind: "vpnHelp"; label: string }
  /** Программа отключена: «Включить снова» - мастер, как полоса сверху окна. */
  | { kind: "rewizard"; label: string }
  /** Запасной путь к прокси: раздел в «Настройках», окна «Режим TUN» и «Исключения Happ». */
  | { kind: "routeSettings"; label: string }
  | { kind: "tunHelp"; label: string; vpn: string | null }
  | { kind: "happHelp"; label: string };

export interface StepView {
  state: StepState;
  /** Итог одной строкой. */
  summary: string;
  /** Что случилось и что делать (только у проблемы). */
  detail?: string;
  /** Причина двумя-тремя словами - для итога внизу. */
  cause?: string;
  /** Проблема целиком из-за VPN: в итоге считается одной причиной с шагом VPN. */
  byVpn?: boolean;
  /** Шаг VPN объясняет, почему не отвечают прокси или Claude (запасной путь):
      итог - по нему. */
  root?: boolean;
  action?: StepAction;
}

interface Outcome extends StepView {
  /** Дальше идти бессмысленно. */
  blocks?: "all" | "proxy";
}

const done = (summary: string): Outcome => ({ state: "ok", summary });
/** Проверить не вышло: нейтрально, дальше идём как обычно. */
const unknown = (): Outcome => ({ state: "unknown", summary: "Не удалось проверить" });
const bad = (
  summary: string,
  cause: string,
  detail: string,
  action?: StepAction,
  blocks?: Outcome["blocks"],
): Outcome => ({ state: "bad", summary, cause, detail, action, blocks });

/** Страна по-русски («FI» - «Финляндия»). */
function countryName(code: string, fallback?: string | null): string {
  try {
    return new Intl.DisplayNames(["ru"], { type: "region" }).of(code.toUpperCase()) ?? fallback ?? code;
  } catch {
    return fallback ?? code;
  }
}

interface Ctx {
  health: BridgeHealth | null;
  /** Прокси, через который ходит Claude (или резерв, подменяющий его). */
  exit: ProxyState | null;
  proxyBad: boolean;
  /** Прокси в России: Claude через него не откроется, как бы ни ответил сайт. */
  ru: boolean;
  envBroken: boolean;
  /** Прокси не отвечает, работает с перебоями или Claude не открывается: есть что искать ниже по списку (VPN). */
  unreachable: boolean;
  /** Сколько прокси в пуле (без запасных). */
  poolCount: number;
  /** Запасной путь к прокси: настройка, путь моста и проверка прокси (null - его нет). */
  world: RouteWorld | null;
  /** Прокси Claude - индекс в мосте. */
  exitIndex: number | null;
  /** Шаг «Интернет» прошёл: интернет точно есть. */
  netOk: boolean;
}

async function stepNet(): Promise<Outcome> {
  let r;
  try {
    r = await internetCheck();
  } catch {
    // Команда не ответила - это не «нет интернета».
    return unknown();
  }
  if (r.ok) return done("Выход в интернет есть");
  return bad(
    "Нет выхода в интернет",
    "нет интернета",
    r.error ?? "Компьютер не выходит в интернет даже без прокси. Проверьте Wi-Fi или кабель, потом запустите проверку ещё раз.",
    undefined,
    "all",
  );
}

async function stepBridge(ctx: Ctx): Promise<Outcome> {
  const st = await shimStatus().catch(() => null);
  if (!st?.running) {
    // Отключили намеренно - это не поломка моста. «Запустить мост» вернул
    // бы только мост (и снял бы отметку), а терминал и Claude Desktop так и
    // шли бы напрямую: включаем через мастер.
    if ((await restoreStateNow()).off) {
      return bad(
        "Clod Helper отключён",
        "программа отключена",
        "Вы отключили программу, поэтому мост не работает. Включить снова можно кнопкой ниже.",
        { kind: "rewizard", label: "Включить снова" },
        "all",
      );
    }
    // Нет ни одного прокси - мост и не может работать. «Запустить мост»
    // тут не поможет, нужен прокси.
    const list = await proxiesGet().catch(() => null);
    if (list && list.length === 0) {
      ctx.proxyBad = true;
      return bad(
        "Прокси не добавлен",
        "нет прокси",
        "Мост не запускается без прокси. Добавьте прокси, и мост запустится сам.",
        { kind: "addProxy", label: "Добавить прокси" },
        "all",
      );
    }
    const pause = await bridgePauseGet().catch(() => null);
    const action: StepAction = { kind: "startBridge", label: "Запустить мост" };
    if (pause) {
      const when = pause.resume_at ? `${pauseResumePhrase(pause.resume_at)}.` : "Мост ждёт, пока вы его включите.";
      // Политика Claude или защита от утечек: без моста Claude без связи, а не «без прокси».
      const why = pauseStepNote(await loadCutOff().catch(() => null));
      return bad("Мост на паузе", "мост на паузе", `${why} ${when}`, action, "all");
    }
    return bad("Мост остановлен", "мост остановлен", "Мост не запущен, поэтому приложения не могут выйти через прокси.", action, "all");
  }
  try {
    ctx.health = await bridgeHealth();
  } catch {
    // Старый мост без /healthz отвечает только процессом - ему верим.
    const legacy = await bridgeExeLegacy().catch(() => false);
    if (!legacy) {
      return bad(
        "Запущен, но не отвечает",
        "мост не отвечает",
        "Мост запущен, но не отвечает на запросы. Обычно помогает перезапуск.",
        { kind: "restartBridge", label: "Перезапустить мост" },
        "all",
      );
    }
  }
  return done(ctx.health ? `Работает, версия ${ctx.health.version}` : "Работает");
}

async function stepProxy(ctx: Ctx): Promise<Outcome> {
  const open: StepAction = { kind: "openProxies", label: "Открыть прокси" };
  // «Добавлен или нет» - по списку из настроек: упавший пинг не значит, что прокси нет.
  const list = await proxiesGet().catch(() => null);
  if (list && list.length === 0) {
    ctx.proxyBad = true;
    return bad("Прокси не добавлен", "нет прокси", "В программе нет ни одного прокси. Добавьте прокси в разделе «Прокси».", open, "proxy");
  }
  // Полная проверка: человек ищет причину - смотрим и не замирает ли соединение.
  // Заодно - запасной путь к прокси: с ним причина и совет другие.
  const [ping, fb] = await Promise.all([proxiesPing(true).catch(() => null), soon(vpnFallbackGet(), FB_MS)]);
  if (!ping) return unknown();
  const states = proxyStatesOf(ping, ctx.health, []);
  const pool = poolOnly(states);
  if (pool.length === 0) return unknown();
  ctx.poolCount = pool.length;
  // Claude ходит через закреплённый за ним прокси, иначе через основной.
  const assign = await proxyAssignmentsGet().catch(() => ({}) as Record<string, number>);
  const wanted = assign.anthropic ?? 0;
  const carrier = states[wanted] && states[wanted].backupOf === undefined ? states[wanted] : pool[0];
  const via = carrier.coveredBy !== undefined ? states[carrier.coveredBy] : carrier;
  ctx.exit = via;
  const idx = states.indexOf(carrier);
  ctx.exitIndex = idx;
  // Настройка не успела прийти (команда занята): берём ту, что программа уже знает.
  const snap = routeSnapNow();
  const known = fb ?? (snap.state === "ready" ? snap.fb : null);
  if (isFallback(known)) {
    // Путь к прокси - по свежему ответу моста: пока шла проверка, он мог смениться.
    const h = await soon(bridgeHealth(), FB_MS);
    // Шаг «Интернет» прошёл - интернет есть. Проверка запасного пути решила,
    // что сети нет (её адрес бывает закрыт): две проверки спорят, про интернет
    // молчим. Она ещё не проверяла - теперь известно, что сеть есть.
    const internet = !ctx.netOk ? known.internet : known.internet === null || known.internet === "ok" ? "ok" : null;
    ctx.world = {
      fb: { ...known, internet },
      fbState: "ready",
      offerOff: null,
      route: routeLiveOf(h ?? ctx.health),
      running: true,
      proxies: states,
    };
  }
  // Мост пробует дойти до прокси через VPN, не вышло и так, нет интернета.
  const routeCause = ctx.world ? routeCauseAt(ctx.world, idx) : null;
  // Причину объясняет шаг VPN («Через Happ тоже не отвечает»): здесь - коротко, без повтора.
  const routeRoot = !!routeCause && !!ctx.world && routeCheck(ctx.world, idx, true)?.root === true;
  if (carrier.state === "down" && carrier.coveredBy === undefined) {
    ctx.proxyBad = true;
    // Маленький запрос прошёл, большой встал: дело в сети до сервера, а не в
    // VPN, и Claude проверять дальше незачем - через этот прокси он не откроется.
    if (carrier.stalled) {
      // Мост с него не уходит: помогает другой основной. Claude закреплён за
      // этим прокси - смена основного его не переведёт, совет общий.
      const c = causeOf(carrier, {
        canAddSpare: pool.length < 5,
        carries: assign.anthropic === undefined && carrier === pool[0],
        otherWorks: pool.some((p) => p !== carrier && p.state !== "down"),
      });
      return bad(
        "Соединение замирает",
        "соединение с прокси замирает",
        c.text,
        c.action === "addPrimary" ? { kind: "addProxy", label: "Добавить прокси", primary: true } : open,
        "proxy",
      );
    }
    ctx.unreachable = true;
    const c = causeOf(carrier, { canAddSpare: false });
    // Голое «Прокси не отвечает» ничего не объясняет - говорим, что делать.
    const bare = c.generic || /^Прокси не отвечает.?$/.test(c.text);
    let text = routeRoot
      ? ROUTE_TEXT.stepProxyDirect
      : routeCause
        ? routeCause.text
        : bare
        ? "Прокси выключен, сменил адрес или закончилась оплата. Проверьте у продавца или добавьте другой прокси. Если сервер новый и на нём всё работает, ваш интернет-провайдер может не пускать к его адресу: проверьте через мобильный интернет или возьмите сервер в другой стране."
        : c.text;
    const spares = states.filter((s) => s.backupOf === idx);
    if (spares.length > 0 && spares.every((s) => s.state === "down")) {
      text += " Запасные прокси тоже не отвечают.";
    }
    // Отвечает, но отказывает: «не отвечает» было бы неправдой.
    if (isRefusedReason(carrier.reason)) return bad("Не пускает", "прокси не пускает", text, open, "proxy");
    // Запасной путь: пробует через VPN или нет интернета - ждать, а не искать
    // другой прокси; не вышло и так - добавить прокси.
    const add: StepAction = { kind: "addProxy", label: ROUTE_TEXT.addProxy, primary: true };
    // VPN без режима TUN: причина - здесь, и выход («Как включить») - тоже здесь.
    const tun: StepAction | undefined =
      routeCause?.link?.does === "tun" ? { kind: "tunHelp", label: routeCause.link.text, vpn: routeCause.link.app ?? null } : undefined;
    const act = routeRoot ? undefined : routeCause ? (routeCause.action === "addPrimary" ? add : tun) : open;
    return bad("Не отвечает", "прокси не отвечает", text, act, "proxy");
  }
  if (carrier.state === "down") return done("Основной не отвечает, Claude идёт через запасной");
  if (carrier.state === "unstable") {
    ctx.proxyBad = true;
    ctx.unreachable = true;
    const text = routeRoot ? ROUTE_TEXT.stepProxyDirect : (routeCause?.text ?? causeOf(carrier, { canAddSpare: false }).text);
    return bad("Отвечает с перебоями", "прокси работает с перебоями", text, routeCause ? undefined : open);
  }
  return done(carrier.ms != null ? `Отвечает за ${carrier.ms} мс` : "Отвечает");
}

async function stepCountry(ctx: Ctx): Promise<Outcome> {
  const exit = ctx.exit;
  if (!exit) return unknown();
  let code: string | null = null;
  let name: string | null = null;
  try {
    const r = await checkProxy(exit.url);
    code = r.country_code ?? null;
    name = r.country_name ?? null;
  } catch {
    /* возьмём из кэша «Прокси» */
  }
  if (!code) {
    const cached = loadGeoCache()[hostPort(exit.url)];
    code = cached?.country_code ?? null;
    name = cached?.country_name ?? null;
  }
  if (!code) return unknown();
  const ru = countryName(code, name);
  if (code.toUpperCase() === "RU") {
    ctx.ru = true;
    return bad(
      ru,
      "прокси в России",
      "Прокси в России, а Claude из России не открывается. Добавьте прокси в другой стране и сделайте его основным.",
      { kind: "addProxy", label: "Добавить прокси" },
    );
  }
  return done(ru);
}

async function stepReach(ctx: Ctx): Promise<Outcome> {
  // Причина уже найдена: зелёный шаг рядом с «Claude из России не открывается» был бы враньём.
  if (ctx.ru) return { state: "skip", summary: "Не проверял: прокси в России" };
  let r;
  try {
    r = await claudeReach();
  } catch {
    // Команда не ответила - это не «Claude не открывается».
    return unknown();
  }
  if (r.ok) return done(r.ms != null ? `Открывается за ${r.ms} мс` : "Открывается");
  ctx.unreachable = true;
  const err = r.error ?? "";
  // Отказал сам прокси или мост не открыл туннель: сайт Claude тут ни при
  // чём, причина - как её сказала программа.
  const byProxy = /^(Прокси|Мост)/.test(err);
  // Отказ сайта с кодом (403, 451) человеку ни о чём не говорит: объясняем и советуем другой прокси.
  const refused = !byProxy && /40[13]|451|отказ/i.test(err);
  const another =
    ctx.poolCount > 1
      ? "У вас есть другой прокси: откройте «Прокси» и сделайте его основным."
      : "Добавьте другой прокси (лучше в другой стране) и сделайте его основным.";
  if (refused || !r.error) {
    return bad(
      "Не открывается",
      "Claude не открывается через прокси",
      `Сайт Claude не пускает с этого прокси. ${another}`,
      ctx.poolCount > 1 ? { kind: "openProxies", label: "Открыть прокси" } : { kind: "addProxy", label: "Добавить прокси" },
    );
  }
  return bad(
    "Не открывается",
    /^Прокси/.test(err) ? "прокси не пускает к Claude" : "Claude не открывается через прокси",
    err,
    { kind: "openProxies", label: "Открыть прокси" },
  );
}

async function stepApps(ctx: Ctx): Promise<Outcome> {
  const [cps, env, traffic, apps, vpn] = await Promise.all([
    claudeProxyStatus().catch(() => null),
    globalProxyEnv().catch(() => null),
    appsTraffic().catch(() => []),
    appsList().catch(() => []),
    vpnStatus().catch(() => null),
  ]);
  const desktop = apps.find((a) => a.id === "claude-desktop");
  const hasDesktop = !!desktop && desktop.installed && !desktop.hidden;
  const problems: string[] = [];
  let needDesktop = false;
  let needEnv = false;
  let direct = false;
  if (hasDesktop && cps && !cps.policy.configured) {
    problems.push("Он открывается без прокси. Подключите его кнопкой ниже.");
    needDesktop = true;
  }
  const t = traffic.find((x) => x.id === "claude-desktop");
  if (hasDesktop && !needDesktop && t?.running && t.direct > 0 && t.via_bridge === 0) {
    problems.push("Закройте его и откройте из раздела «Приложения».");
    direct = true;
  }
  if (env && !env.points_to_bridge) {
    ctx.envBroken = true;
    problems.push(
      vpn?.sota
        ? "Системную настройку прокси стёр SOTA VPN. Подключите Claude Code заново."
        : "Нет системной настройки прокси. Подключите Claude Code заново.",
    );
    needEnv = true;
  }
  if (problems.length === 0) {
    return done(hasDesktop ? "Идут через мост" : "Claude Code идёт через мост");
  }
  const first = needDesktop ? "Claude Desktop не подключён" : direct ? "Claude Desktop идёт мимо моста" : "Claude Code не подключён";
  const out = bad(
    first,
    first,
    problems.join(" "),
    needDesktop || needEnv
      ? { kind: "connect", label: "Подключить", desktop: needDesktop, env: needEnv }
      : { kind: "openApps", label: "Открыть приложения" },
  );
  // Единственная причина - стёртая SOTA VPN настройка: первопричина в шаге VPN.
  if (needEnv && !needDesktop && !direct && vpn?.sota) out.byVpn = true;
  return out;
}

/** Действие шага VPN при запасном пути. */
function routeAction(d: NonNullable<RouteCheck["does"]>, ctx: Ctx): StepAction {
  switch (d.kind) {
    case "add":
      return { kind: "addProxy", label: d.text, primary: true };
    case "tun":
      return { kind: "tunHelp", label: d.text, vpn: ctx.world?.fb?.need_tun_app ?? null };
    case "happ":
      return { kind: "happHelp", label: d.text };
    case "settings":
      return { kind: "routeSettings", label: d.text };
  }
}

async function stepVpn(ctx: Ctx): Promise<Outcome> {
  const vpn = await vpnStatus().catch(() => null);
  // Запасной путь к прокси: до прокси через VPN, что ему мешает или его можно включить.
  const rc = ctx.world && ctx.exitIndex !== null ? routeCheck(ctx.world, ctx.exitIndex, vpn?.active === true) : null;
  if (rc) {
    if (!rc.bad) return done(rc.summary);
    const out = bad(rc.summary, rc.cause ?? rc.summary, rc.detail ?? "", rc.does && routeAction(rc.does, ctx));
    return rc.root ? { ...out, root: true } : out;
  }
  if (!vpn || (!vpn.active && !vpn.sota)) return done("Не включён");
  const help: StepAction = { kind: "vpnHelp", label: "Как добавить исключение" };
  const who = vpn.name ? `VPN ${vpn.name}` : "VPN";
  // Запасной путь включён: программа сама пойдёт к прокси через VPN, совет
  // «исключения или выключите VPN» ему противоречит.
  const routeLive = !!ctx.world && routeOn(ctx.world);
  if (vpn.active) {
    if (ctx.unreachable && routeLive) return done(ROUTE_TEXT.stepOn(who));
    // VPN - причина, только если ниже по списку что-то сломалось: иначе он просто включён.
    if (ctx.unreachable) {
      return bad(
        `${who} включён`,
        "VPN мешает мосту",
        `${who} может не пускать мост к прокси. Добавьте адреса прокси в исключения VPN или выключите его на время работы с Claude.`,
        help,
      );
    }
    return done(`${who} включён, сейчас не мешает`);
  }
  if (ctx.envBroken) {
    return bad(
      "SOTA VPN стирает настройки",
      "SOTA VPN стирает настройки",
      "SOTA VPN время от времени стирает системную настройку прокси. Подключите Claude Code заново и не держите SOTA VPN включённым.",
      { kind: "connect", label: "Подключить Claude Code", desktop: false, env: true },
    );
  }
  return done("SOTA VPN запущен, настройки на месте");
}

const MIN_STEP_MS = 260;
const SKIP_MS = 70;
const sleep = (ms: number) => new Promise<void>((r) => window.setTimeout(r, ms));
/** Сколько ждать настройку запасного пути и свежий ответ моста. */
const FB_MS = 6000;
/** Ответ или null: упало или не успело. */
const soon = <T,>(p: Promise<T>, ms: number): Promise<T | null> =>
  Promise.race([p.catch(() => null), sleep(ms).then(() => null)]);

/**
 * Прогнать все шаги. onStep зовётся при смене шага; stale() - проверку
 * перезапустили или закрыли окно, дальше не идём.
 */
export async function runChecks(
  onStep: (id: StepId, v: StepView) => void,
  stale: () => boolean,
): Promise<Record<StepId, StepView>> {
  const ctx: Ctx = {
    health: null,
    exit: null,
    proxyBad: false,
    ru: false,
    envBroken: false,
    unreachable: false,
    poolCount: 0,
    world: null,
    exitIndex: null,
    netOk: false,
  };
  const out = {} as Record<StepId, StepView>;
  const runners: Record<StepId, () => Promise<Outcome>> = {
    net: async () => {
      const r = await stepNet();
      ctx.netOk = r.state === "ok";
      return r;
    },
    bridge: () => stepBridge(ctx),
    proxy: () => stepProxy(ctx),
    country: () => stepCountry(ctx),
    reach: () => stepReach(ctx),
    apps: () => stepApps(ctx),
    vpn: () => stepVpn(ctx),
  };
  let blocks: Outcome["blocks"];
  let blockedBy: StepId | null = null;
  for (const id of STEP_ORDER) {
    if (stale()) return out;
    const skipped = blocks === "all" || (blocks === "proxy" && (id === "country" || id === "reach"));
    if (skipped) {
      await sleep(SKIP_MS);
      if (stale()) return out;
      const why = blockedBy ? out[blockedBy]?.cause : undefined;
      out[id] = { state: "skip", summary: why ? `Пропущено: ${why}` : "Пропущено" };
      onStep(id, out[id]);
      continue;
    }
    onStep(id, { state: "run", summary: "Проверяю…" });
    // Шаг должен быть виден хотя бы чуть-чуть, но не дольше, чем он идёт сам.
    const [r] = await Promise.all([runners[id]().catch((): Outcome => unknown()), sleep(MIN_STEP_MS)]);
    if (stale()) return out;
    if (r.blocks && blocks !== "all") {
      blocks = r.blocks;
      blockedBy = id;
    }
    const { blocks: _b, ...view } = r;
    out[id] = view;
    onStep(id, view);
  }
  return out;
}

/** Итог: первая найденная причина или «всё в порядке». */
export function conclusion(res: Partial<Record<StepId, StepView>>): { ok: boolean; text: string; firstBad: StepId | null; partial: boolean } {
  let bads = STEP_ORDER.filter((id) => res[id]?.state === "bad");
  // Шаг «подключены» плохой только из-за VPN, и шаг VPN это показал: одна причина.
  if (res.apps?.byVpn && res.vpn?.state === "bad") bads = bads.filter((id) => id !== "apps");
  let firstBad: StepId | null = bads[0] ?? null;
  // VPN не пускает мост к прокси: прокси «не отвечает» из-за него, настоящая причина - VPN.
  if (res.vpn?.state === "bad" && (res.vpn.cause === "VPN мешает мосту" || res.vpn.root) && (firstBad === "proxy" || firstBad === "reach")) {
    firstBad = "vpn";
    // Запасной путь: прокси и Claude не отвечают по той же причине - это одна проблема.
    if (res.vpn.root) bads = bads.filter((id) => id !== "proxy" && id !== "reach");
  }
  const partial = STEP_ORDER.some((id) => res[id]?.state === "unknown");
  if (!firstBad && partial) {
    return { ok: true, partial, text: "Проблем не нашёл, но часть шагов проверить не удалось. Если Claude не открывается, перезапустите его", firstBad };
  }
  if (!firstBad) return { ok: true, partial, text: "Всё в порядке - Claude должен работать. Если нет, перезапустите его", firstBad };
  const rest = bads.filter((id) => id !== firstBad).length;
  const more = rest === 0 ? "" : ` и ещё ${rest} ${rest === 1 ? "проблема" : rest < 5 ? "проблемы" : "проблем"}`;
  return { ok: false, partial, text: `Нашёл причину: ${res[firstBad]?.cause ?? STEP_TITLES[firstBad]}${more}`, firstBad };
}

/** Текст для окна «Сообщить о проблеме»: что показала проверка. */
export function reportText(res: Partial<Record<StepId, StepView>>, actionError?: string | null): string {
  const lines = STEP_ORDER.map((id) => {
    const r = res[id];
    return r ? `- ${STEP_TITLES[id]}: ${r.state === "bad" ? "проблема, " : ""}${r.summary}` : null;
  }).filter(Boolean);
  const extra = actionError ? `\nОшибка действия: ${actionError}` : "";
  return `Проверка по шагам. ${conclusion(res).text}.\n${lines.join("\n")}${extra}\n\nЧто случилось: `;
}
