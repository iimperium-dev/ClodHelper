import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  AlertCircle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Loader2,
  Pause,
  Play,
  RotateCw,
  ShieldAlert,
} from "lucide-react";
import { Button } from "../components/Button";
import { StatusOrb } from "../components/StatusOrb";
import { NumberTicker } from "../components/NumberTicker";
import { Sparkline } from "../components/Sparkline";
import { UpdateBanner } from "../components/UpdateBanner";
import { PromoBanner } from "../components/PromoBanner";
import { BridgeFileNotice } from "../components/BridgeFileNotice";
import { IdleNotice } from "../components/IdleNotice";
import { VpnNotice } from "../components/VpnNotice";
import { openCheckSteps } from "../components/CheckSteps";
import { WhoUsesProxy } from "../components/WhoUsesProxy";
import { PauseMenu } from "../components/PauseMenu";
import { pauseResumePhrase } from "../lib/pause";
import { bridgeStoppedNote, useCutOff } from "../lib/pauseImpact";
import { hostPort, loadGeoCache } from "../lib/proxyGeo";
import {
  ACTION_LABEL,
  causeOf,
  intentOf,
  isAuthReason,
  isRefusedReason,
  setProxyIntent,
  stallContext,
  type CauseAction,
} from "../lib/proxyCause";
import {
  bridgePauseFor,
  bridgeTaskRegister,
  bridgeUpdate,
  shimRestart,
  shimStart,
  shimStop,
  shimTest,
  privacyCheck,
  appsList,
  proxyAssignmentsGet,
  proxyLabelsGet,
  sitesGet,
  shopMetaGet,
  openWindowsSecurity,
} from "../lib/api";
import { isExpired } from "../lib/shopClaim";
import { useSwitchedOff, useSwitchedOffIdle } from "../lib/restore";
import { formatUptime, isUsable, useStatus, type ProxyState } from "../lib/status";
import type { AppProfileStatus, PrivacyReport, ShimTestResult, SiteEntry } from "../lib/types";
import { fadeInUp, staggerContainer } from "../lib/motion";
import { cn } from "../lib/cn";
import { isWindows } from "../lib/platform";
import { AV_HINT } from "../lib/winSecurity";
import { ROUTE_TEXT, routeCauseAt, routeExitLine, routeLabelAt, vpnName } from "../lib/vpnRouteUi";
import { useRouteWorld } from "../lib/useVpnRoute";
import { RouteOfferNotice } from "../components/vpnRoute/RouteOffer";
import { RouteLine } from "../components/vpnRoute/RouteLine";
import { RouteTip } from "../components/vpnRoute/RouteTip";
import { openHappHelp, openTunHelp } from "../components/vpnRoute/RouteDialogs";

interface Props {
  /** Переход в раздел «Прокси» (клик по строке пула). */
  onOpenProxies: () => void;
  /** Переход в «Приложения» или «Сайты» (строка «ничего не идёт»). */
  onNavigate: (view: "apps" | "sites") => void;
  /** Переход в раздел «Приложения» (клик по ряду «Приложения сейчас»). */
  onOpenApps: (appId?: string) => void;
  /** «Настройки», раздел «Запасной путь к прокси» (подсказка «Есть запасной путь»). */
  onOpenRouteSettings?: () => void;
}

/** Названия сервисов назначений - как в «Прокси». */
const SERVICE_NAMES: Record<string, string> = {
  anthropic: "Claude",
  openai: "ChatGPT",
  google: "Gemini",
  antigravity: "Antigravity",
  other_ai: "остальные AI",
  telegram: "Telegram",
};

/** Кто закреплён за прокси пула: сервисы, сайты, приложения. */
interface Pins {
  assign: Record<string, number>;
  sites: SiteEntry[];
  apps: AppProfileStatus[];
  labels: Record<string, string>;
}

function pinnedTo(pins: Pins | null, i: number): string[] {
  if (!pins) return [];
  return [
    ...Object.entries(pins.assign)
      .filter(([, v]) => v === i)
      .map(([k]) => SERVICE_NAMES[k] ?? k),
    ...pins.sites.filter((s) => s.enabled && s.proxy === i).map((s) => s.name),
    ...pins.apps.filter((a) => !a.hidden && a.proxy === i).map((a) => a.name),
  ];
}

/**
 * Что значит отказ прокси для пользователя - одной строкой. null - ничего
 * не задето: строку о последствиях не показываем вовсе.
 */
function impactOf(p: ProxyState, i: number, exit: number | null, allMode: boolean, pins: Pins | null, proxies: ProxyState[]): { text: string; hurts: boolean } | null {
  // Резерв: сейчас ничего не ломает, но подстраховки у своего прокси нет.
  if (p.backupOf !== undefined) {
    const owner = proxies[p.backupOf];
    return { text: owner ? `Резерв для ${owner.host}: подстраховки сейчас нет` : "Резервный прокси", hurts: false };
  }
  const users = pinnedTo(pins, i);
  // Подменён живым резервом - всё работает, но с другого IP.
  if (p.coveredBy !== undefined) {
    const sub = proxies[p.coveredBy];
    return { text: `Работает через резерв ${sub?.host ?? ""}`, hurts: false };
  }
  const parts: string[] = [];
  if (exit === i) {
    parts.push(allMode ? "Через него идёт весь трафик - сейчас он стоит" : "Через него сейчас выход в интернет");
  } else if (i === 0 && !allMode) {
    const alt = exit !== null ? proxies[exit] : undefined;
    parts.push(alt ? `Основной: «Авто» сейчас идёт через ${alt.host}` : "Основной, а запасных живых нет");
  }
  if (users.length) parts.push(`${p.state === "down" ? "Не работают" : "Сбоят"}: ${users.slice(0, 4).join(", ")}${users.length > 4 ? "…" : ""}`);
  return parts.length ? { text: parts.join(" · "), hurts: true } : null;
}

/** "N сек/мин/ч назад" для списка ошибок (t - секунды-от-старта моста). */
function agoLabel(uptimeSec: number, t: number): string {
  const d = Math.max(0, uptimeSec - t);
  if (d < 60) return `${d} сек назад`;
  if (d < 3600) return `${Math.floor(d / 60)} мин назад`;
  return `${Math.floor(d / 3600)} ч назад`;
}

/** Техническую строку моста - в короткую человеческую причину. */
function humanError(msg: string, expiredHosts: string[] = []): string {
  // Прокси из магазина с прошедшим сроком: 407 и молчание - из-за срока.
  if (expiredHosts.some((h) => msg.includes(h)) && /логин\/пароль|407|не отвечает|молчит/.test(msg)) {
    return "Срок купленного прокси закончился";
  }
  if (/unreachable|No route|os error 51|os error 65/i.test(msg)) return "Не было интернета на Mac";
  if (/логин\/пароль|407/.test(msg)) return "Прокси не принял логин или пароль";
  if (/молчит на CONNECT|нет ответа на TCP|не отвечает/.test(msg)) return "Прокси не отвечал";
  if (/ответил 5\d\d/.test(msg)) return "Прокси не смог открыть сайт";
  if (/прямое соединение/.test(msg)) return "Сайт не открылся напрямую";
  if (/лимит/.test(msg)) return "Слишком много соединений сразу";
  return msg.length > 60 ? `${msg.slice(0, 57)}…` : msg;
}

/** Сгруппировать одинаковые причины: свежие - первыми, с количеством. */
function errorGroups(
  errors: { t: number; msg: string }[],
  uptimeSec: number,
  expiredHosts: string[] = [],
): { text: string; count: number; ago: string; fresh: boolean }[] {
  const map = new Map<string, { text: string; count: number; t: number }>();
  for (const e of errors) {
    const text = humanError(e.msg, expiredHosts);
    const g = map.get(text);
    if (g) {
      g.count += 1;
      g.t = Math.max(g.t, e.t);
    } else {
      map.set(text, { text, count: 1, t: e.t });
    }
  }
  return [...map.values()]
    .sort((a, b) => b.t - a.t)
    .map((g) => ({
      text: g.text,
      count: g.count,
      ago: agoLabel(uptimeSec, g.t),
      // Старые перебои не должны вечно гореть оранжевым.
      fresh: uptimeSec - g.t < 30 * 60,
    }));
}

/*
  Обзор - hero-зона статуса (НЕ карточка: открытая композиция с орбом),
  живые метрики с тикерами и sparkline, и группа управления одной
  поверхностью с hairline-разделителями (вместо трёх отдельных карточек).
  Описания «для чайника» живут в «?»-подсказках, не в инлайн-тексте.
*/
export function Overview({ onOpenProxies, onNavigate, onOpenApps, onOpenRouteSettings }: Props) {
  const {
    status,
    health,
    healthErr,
    task,
    exeLegacy,
    versions,
    proxies,
    orb,
    orbPulse,
    history,
    refresh,
    refreshPoolPing,
    bridgeFile,
    setAlertMuted,
    pause,
  } = useStatus();
  // Программа отключена («Вернуть как было»): мосту и не нужно запускаться
  // самому, «Мост не запустится сам · Исправить» тут лишнее. Пока не знаем - молчим.
  const switchedOff = useSwitchedOff();
  // Запасной путь к прокси: подписи у прокси, строка под выходом, причины.
  const route = useRouteWorld();
  const taskMissing = task !== null && !task.registered && switchedOff?.off === false;

  const [busy, setBusy] = useState<"start" | "stop" | "restart" | "extend" | "test" | null>(null);
  const [testResult, setTestResult] = useState<ShimTestResult | null>(null);
  const [report, setReport] = useState<PrivacyReport | null>(null);
  const [taskBusy, setTaskBusy] = useState(false);
  const [updatingBridge, setUpdatingBridge] = useState(false);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [errorsOpen, setErrorsOpen] = useState(false);
  // Хосты прокси из магазина с прошедшим сроком - для причин сбоев.
  const [expiredHosts, setExpiredHosts] = useState<string[]>([]);
  useEffect(() => {
    void shopMetaGet()
      .then((m) =>
        setExpiredHosts(
          Object.entries(m)
            .filter(([, info]) => isExpired(info))
            .map(([url]) => url.slice(url.lastIndexOf("@") + 1)),
        ),
      )
      .catch(() => {});
  }, []);

  const loading = status === null;
  const running = status?.running ?? false;
  // Пауза с таймером: когда мост включится сам (состояние общее, в StatusProvider).
  const { paused, at: pauseAt, overdue: pauseOverdue } = pause;
  // Программа отключена («Отключить Clod Helper»): мост стоит намеренно, это
  // не авария - спокойный индикатор и без «Запустить». Одно «Запустить»
  // вернуло бы только мост (и сняло бы отметку), а терминал и Claude Desktop
  // так и шли бы напрямую без подсказки. Включают снова мастером - кнопкой
  // в полосе прямо над заголовком (вторая такая же здесь была бы лишней).
  const off = useSwitchedOffIdle(status);
  const [pauseMenu, setPauseMenu] = useState(false);
  const closePauseMenu = useCallback(() => setPauseMenu(false), []);
  const pauseBtn = useRef<HTMLButtonElement | null>(null);
  const startBtn = useRef<HTMLButtonElement | null>(null);
  // Claude и Telegram без моста без связи (политика, защита от утечек): «напрямую» им не обещаем.
  // Спрашиваем, когда мост стоит или человек тянется к паузе: к открытию меню ответ уже есть.
  const [nearPause, setNearPause] = useState(false);
  const cutOff = useCutOff((!loading && !running) || nearPause || pauseMenu);
  /** После выбора в меню паузы фокус - на «Запустить» (кнопка паузы исчезает). */
  const [focusAfterPause, setFocusAfterPause] = useState(false);
  useEffect(() => {
    if (!focusAfterPause || busy !== null) return;
    (running ? pauseBtn.current : startBtn.current)?.focus();
    setFocusAfterPause(false);
  }, [focusAfterPause, busy, running]);
  /** Пауза на время не поставилась (старая программа): мост просто остановлен. */
  const [pauseUnavailable, setPauseUnavailable] = useState(false);
  useEffect(() => {
    if (running) setPauseUnavailable(false);
  }, [running]);
  // Страна прокси - из кэша «Прокси» (проверка гео идёт там).
  const [geo] = useState(loadGeoCache);
  const inRussia = (p: ProxyState) => geo[hostPort(p.url)]?.country_code?.toUpperCase() === "RU";
  // Кто за каким прокси закреплён - нужно только при проблемах.
  const [pins, setPins] = useState<Pins | null>(null);
  // Claude ходит через закреплённый за ним прокси, иначе - через основной.
  const carriesClaude = (i: number) => (pins?.assign.anthropic ?? 0) === i;
  // Прокси с проблемами: каждый - отдельной строкой с последствиями.
  // Прокси в России работает, но Claude через него не откроется.
  // Скрытое человеком предупреждение («знаю, не оплатил») здесь не висит.
  const issues = proxies
    .map((p, i) => ({ p, i, ru: p.backupOf === undefined && p.state !== "down" && inRussia(p) && carriesClaude(i) }))
    .filter(({ p, ru }) => (!p.muted && (p.state === "down" || p.state === "unstable")) || ru);
  const issueKey = proxies
    .map((p, i) => (p.state === "down" || p.state === "unstable" || inRussia(p) ? `${i}:${p.state}` : ""))
    .filter(Boolean)
    .join(",");
  useEffect(() => {
    if (!issueKey) return;
    void Promise.all([
      proxyAssignmentsGet().catch(() => ({})),
      sitesGet().catch(() => [] as SiteEntry[]),
      appsList().catch(() => [] as AppProfileStatus[]),
      proxyLabelsGet().catch(() => ({})),
    ]).then(([assign, sites, apps, labels]) => setPins({ assign, sites, apps, labels }));
  }, [issueKey]);
  // Раскрытая строка проблемы (URL прокси): причина и одна кнопка.
  const [openIssue, setOpenIssue] = useState<string | null>(null);
  const [causeBusy, setCauseBusy] = useState<string | null>(null);
  // Только что скрытое предупреждение: строка «скрыто · Вернуть» на несколько секунд.
  const [justMuted, setJustMuted] = useState<{ url: string; title: string } | null>(null);
  useEffect(() => {
    if (!justMuted) return;
    const t = window.setTimeout(() => setJustMuted(null), 8000);
    return () => window.clearTimeout(t);
  }, [justMuted]);
  const muteAlert = async (url: string, title: string, mute: boolean) => {
    setCauseBusy(url);
    try {
      await setAlertMuted(url, mute);
      setOpenIssue(null);
      setJustMuted(mute ? { url, title } : null);
    } catch (e) {
      setActionError(String(e));
    } finally {
      setCauseBusy(null);
    }
  };
  const poolSize = proxies.filter((p) => p.backupOf === undefined).length;
  const bridgeOutdated = running && (versions?.outdated ?? false);

  const oldBridge =
    !health && (exeLegacy || (healthErr !== null && healthErr.includes("разобрать")));

  // ── Действия моста ──
  // Все команды могут реально упасть (порт занят, exe удалён, PowerShell
  // отказал) - без catch клик выглядел бы как «нажал и ничего»: спиннер
  // мигнул, ошибки нет. Показываем её строкой под hero.
  const [actionError, setActionError] = useState<string | null>(null);

  const bridgeAction = async (
    kind: "start" | "stop" | "restart" | "extend",
    fn: () => Promise<unknown>,
  ) => {
    setBusy(kind);
    setActionError(null);
    try {
      await fn();
      await refresh();
    } catch (e) {
      setActionError(String(e));
    } finally {
      setBusy(null);
    }
  };

  /** Пауза из меню: мост встаёт, с таймером или без. */
  const pauseBridge = (minutes: number | null) => {
    setPauseMenu(false);
    setFocusAfterPause(true);
    void bridgeAction("stop", async () => {
      try {
        await bridgePauseFor(minutes);
      } catch {
        // Команды паузы нет в этой версии программы: просто останавливаем мост.
        await shimStop();
        if (minutes !== null) setPauseUnavailable(true);
      }
    });
  };
  /** «+15 мин»: таймер переставляется на остаток плюс 15 минут. */
  const extendPause = () => {
    if (pauseAt === null) return;
    const minutes = Math.ceil(Math.max(pauseAt - Date.now(), 0) / 60_000) + 15;
    void bridgeAction("extend", () => bridgePauseFor(minutes));
  };

  /** «Проверить»: связь через мост + проверка приватности (IP, DNS, утечки). */
  const handleTest = async () => {
    setBusy("test");
    setTestResult(null);
    setReport(null);
    setActionError(null);
    try {
      // Заодно - свежий пинг: рядом с выходным IP должна стоять актуальная цифра.
      // Полный: человек сам нажал «Проверить» - смотрим и не замирает ли соединение.
      // Он дольше (до 20 с на прокси): итог связи его не ждёт, причина появится сама.
      void refreshPoolPing(true).catch(() => {});
      const [t, r] = await Promise.all([shimTest(), privacyCheck().catch(() => null)]);
      setTestResult(t);
      setReport(r);
    } catch (e) {
      setActionError(String(e));
    } finally {
      setBusy(null);
    }
  };

  /** Кнопка под причиной поломки. */
  const runCause = async (action: CauseAction, url: string) => {
    const intent = intentOf(action, url);
    if (intent) {
      setProxyIntent(intent);
      onOpenProxies();
      return;
    }
    setCauseBusy(url);
    setActionError(null);
    try {
      if (action === "restart") {
        await shimRestart();
        await refresh();
      }
      // Разбор причины по кнопке - полная проверка, с замиранием.
      await refreshPoolPing(true);
    } catch (e) {
      setActionError(String(e));
    } finally {
      setCauseBusy(null);
    }
  };

  const handleTaskRegister = async () => {
    setTaskBusy(true);
    setActionError(null);
    try {
      await bridgeTaskRegister();
      await refresh();
    } catch (e) {
      setActionError(String(e));
    } finally {
      setTaskBusy(false);
    }
  };

  const handleBridgeUpdate = async () => {
    setUpdatingBridge(true);
    setUpdateError(null);
    try {
      await bridgeUpdate();
      await refresh();
    } catch (e) {
      setUpdateError(String(e));
    } finally {
      setUpdatingBridge(false);
    }
  };

  // Через какой прокси реально идёт трафик моста. «Весь трафик» - строго
  // через один (закреплённый за Claude, иначе основной), без запасных.
  // Умный режим («Авто») - первый работающий по порядку пула (мост так и
  // переключается). IP - ровно одно место на экране; после «Проверить» -
  // реальный выходной IP.
  const allMode = health?.mode === "all";
  // Сам прокси пула (по индексу моста) или резерв, который его подменяет.
  // Замирающий прокси мост не бросает (подключения открываются): выход - через него.
  const viaCover = (i: number) => proxies[i]?.coveredBy ?? i;
  const poolIdx = proxies.map((p, i) => (p.backupOf === undefined ? i : -1)).filter((i) => i >= 0);
  const exitIndex: number | null = !poolIdx.length
    ? null
    : allMode && typeof health?.strict_upstream_index === "number"
      ? viaCover(health.strict_upstream_index)
      : allMode
        ? viaCover(0)
        : viaCover(poolIdx.find((i) => isUsable(proxies[i].state) || proxies[i].stalled) ?? 0);
  const exitProxy = exitIndex !== null ? proxies[exitIndex] : undefined;
  const exitIp =
    report?.exit?.ip ?? (testResult?.ok && testResult.external_ip ? testResult.external_ip : exitProxy?.host ?? null);
  // «мс» - всегда TCP-пинг прокси, как в «Прокси». Время запроса из
  // «Проверить» (TLS до сайта через прокси + ответ сервиса, секунды) сюда
  // не годится: рядом с IP его читали как пинг. Выход не совпал ни с одним
  // прокси пула (у провайдера выходной IP другой) - пинг не показываем.
  const exitMs = proxies.find((p) => p.host === exitIp)?.ms ?? undefined;
  const exitState = testResult && !testResult.ok ? "down" : (exitProxy?.state ?? "unknown");
  const spare = allMode ? 0 : poolIdx.filter((i) => i !== exitIndex && isUsable(proxies[i].state)).length;
  const exitVia = routeExitLine(route, exitIndex);
  /** «Добавить прокси» из подписи запасного пути: форма в «Прокси», сразу основным. */
  const addPrimary = () => {
    setProxyIntent({ kind: "add", primary: true });
    onOpenProxies();
  };

  return (
    <motion.div
      variants={staggerContainer}
      initial="hidden"
      animate="show"
      className="mx-auto flex w-full max-w-[460px] flex-col px-6 py-6"
    >
      {/* ── Статус ── */}
      <motion.section variants={fadeInUp} className="flex items-center gap-3">
        <StatusOrb state={off ? "paused" : paused ? (pauseOverdue ? "warn" : "paused") : orb} pulse={orbPulse} size={12} />
        <div className="min-w-0 flex-1">
          <h1 className="text-[20px] font-semibold leading-tight tracking-[-0.02em] text-vb-fg">
            {loading
              ? "Проверяю…"
              : running
                ? "Мост активен"
                : off
                  ? "Clod Helper отключён"
                  : paused
                  ? pauseOverdue
                    ? "Пауза кончилась"
                    : "Мост на паузе"
                  : "Мост остановлен"}
          </h1>
          <p className={cn("tnum text-[12px]", paused && pauseOverdue && !running ? "text-vb-warn" : "text-vb-silver-faint")}>
            {busy === "stop"
              ? "Ставлю на паузу…"
              : running
                ? `работает ${formatUptime(health?.uptime_sec ?? status?.uptime_sec)}`
                : loading
                  ? " "
                  : bridgeFile && bridgeFile.kind !== "restored"
                    ? "Антивирус удалил файл моста"
                    : pauseAt !== null
                      ? pauseOverdue
                        ? bridgeStoppedNote(cutOff, true)
                        : pauseResumePhrase(pauseAt, pause.now)
                      : bridgeStoppedNote(cutOff)}
          </p>
        </div>
        {!loading &&
          !off &&
          (running ? (
            <div className="flex shrink-0 items-center">
              <button
                type="button"
                onClick={() => bridgeAction("restart", shimRestart)}
                disabled={busy !== null}
                title="Перезапустить мост"
                aria-label="Перезапустить мост"
                className="rounded-lg p-2 text-vb-silver-faint transition-colors hover:bg-vb-surface-2 hover:text-vb-silver active:scale-[0.94] disabled:opacity-40"
              >
                <RotateCw className={cn("h-4 w-4", busy === "restart" && "animate-spin")} />
              </button>
              {/* Не рядом вплотную: «перезапустить» и «пауза» - разные вещи. */}
              <span className="mx-1.5 h-4 w-px bg-vb-border" aria-hidden />
              <div className="relative">
                <button
                  ref={pauseBtn}
                  type="button"
                  onClick={() => setPauseMenu((v) => !v)}
                  onPointerEnter={() => setNearPause(true)}
                  onPointerLeave={() => setNearPause(false)}
                  onFocus={() => setNearPause(true)}
                  onBlur={() => setNearPause(false)}
                  disabled={busy !== null}
                  title="Поставить мост на паузу"
                  aria-label={busy === "stop" ? "Ставлю мост на паузу" : "Поставить мост на паузу"}
                  aria-haspopup="menu"
                  aria-expanded={pauseMenu}
                  className={cn(
                    "rounded-lg p-2 text-vb-silver-faint transition-colors hover:bg-vb-surface-2 hover:text-vb-silver active:scale-[0.94] disabled:opacity-40",
                    busy === "stop" && "disabled:opacity-100",
                  )}
                >
                  {busy === "stop" ? <Loader2 className="h-4 w-4 animate-spin" /> : <Pause className="h-4 w-4" />}
                </button>
                <AnimatePresence>
                  {pauseMenu && <PauseMenu onPick={pauseBridge} onClose={closePauseMenu} anchorRef={pauseBtn} cutOff={cutOff} />}
                </AnimatePresence>
              </div>
            </div>
          ) : (
            <div className="flex shrink-0 items-center gap-1">
              {pauseAt !== null && !pauseOverdue && (
                <button
                  type="button"
                  onClick={extendPause}
                  disabled={busy !== null}
                  aria-label="+15 мин - продлить паузу"
                  className="rounded-lg border border-vb-border px-2 py-1.5 text-[12px] text-vb-silver transition-colors hover:bg-vb-surface-2 hover:text-vb-fg focus-visible:border-vb-border-strong focus-visible:text-vb-fg focus-visible:outline-none active:scale-[0.94] disabled:opacity-40"
                >
                  {busy === "extend" ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : "+15 мин"}
                </button>
              )}
              <Button
                ref={startBtn}
                variant="primary"
                size="sm"
                onClick={() => bridgeAction("start", shimStart)}
                disabled={busy !== null}
              >
                <Play className="h-3.5 w-3.5" />
                {busy === "start" ? "Запуск…" : "Запустить"}
              </Button>
            </div>
          ))}
      </motion.section>

      <AnimatePresence>
        {actionError && (
          <motion.p
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            className="mt-2 overflow-hidden text-[12px] text-vb-loss"
          >
            {actionError}
          </motion.p>
        )}
      </AnimatePresence>
      {/* «Исправить» или запуск упёрлись в антивирус: сразу в «Безопасность Windows». */}
      {actionError && isWindows && AV_HINT.test(actionError) && (
        <Button size="sm" variant="secondary" className="mt-2" onClick={() => void openWindowsSecurity().catch(() => {})}>
          <ShieldAlert className="h-3.5 w-3.5" aria-hidden />
          Безопасность Windows
        </Button>
      )}

      <AnimatePresence>
        {pauseUnavailable && !running && !off && (
          <motion.p
            role="status"
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            className="mt-2 overflow-hidden text-[12px] text-vb-silver-faint"
          >
            Пауза на время пока недоступна - запустите мост сами, когда нужно
          </motion.p>
        )}
      </AnimatePresence>

      {/* Антивирус удалил мост: восстановлен сам / инструкция */}
      <BridgeFileNotice className="mt-4" />

      {/* Запасной путь выключен, а прокси отвечает только через VPN */}
      {running && onOpenRouteSettings && <RouteOfferNotice onOpenSettings={onOpenRouteSettings} />}

      {/* VPN рядом: подсказка, только когда есть что чинить */}
      {running && (
        <VpnNotice
          className="mt-4"
          problems={issues.some(({ p, ru }) => !ru && !isAuthReason(p.reason)) || (testResult !== null && !testResult.ok)}
          hosts={[...new Set(proxies.map((p) => p.host).filter(Boolean))]}
        />
      )}

      {/* Мост работает, но ничего не включено: объясняем и даём кнопки */}
      {running && <IdleNotice onNavigate={onNavigate} />}

      {/* ── Выход в интернет: единственное место с IP ── */}
      {running && (
        <motion.section variants={fadeInUp} className="surface-card mt-5">
          <div className="flex items-center gap-3 p-4">
            <button
              type="button"
              onClick={onOpenProxies}
              className="group flex min-w-0 flex-1 items-center gap-3 text-left"
            >
              <span
                className={cn(
                  "h-2 w-2 shrink-0 rounded-full",
                  exitState === "down"
                    ? "bg-vb-loss"
                    : exitState === "unstable" || exitState === "slow"
                      ? "bg-vb-warn"
                      : exitState === "unknown"
                        ? "bg-vb-silver-faint"
                        : "bg-vb-emerald",
                )}
              />
              <span className="min-w-0">
                <span className="block text-[11px] text-vb-silver-faint">
                  Выход через мост{allMode ? " · весь трафик" : spare > 0 ? ` · ещё ${spare} в запасе` : ""}
                </span>
                <span className="flex items-baseline gap-2">
                  <span className="truncate font-mono text-[14px] text-vb-fg">
                    {exitIp ?? "прокси не настроен"}
                  </span>
                  {exitMs !== undefined && exitMs !== null && (
                    <span className="tnum shrink-0 font-mono text-[11px] text-vb-silver-faint">
                      {exitMs} мс
                    </span>
                  )}
                </span>
              </span>
              <ChevronRight className="ml-auto h-4 w-4 shrink-0 text-vb-silver-faint transition-transform group-hover:translate-x-0.5" />
            </button>
            <Button variant="secondary" size="sm" onClick={handleTest} disabled={busy !== null}>
              {busy === "test" ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : null}
              Проверить
            </Button>
          </div>
          {/* Мост идёт к прокси выхода через VPN: своей тихой строкой под адресом.
              Выход - по-прежнему этот прокси. */}
          {exitVia && (
            <p data-testid="route-exit" className="-mt-2.5 pb-3 pl-9 pr-4 text-[11px] leading-snug text-vb-silver-faint">
              <span>{exitVia}</span>
              {"\u00A0"}
              <RouteTip className="align-[-1px]" now={ROUTE_TEXT.tipNow(vpnName(route.fb))} />
            </p>
          )}
          {/* Проверка приватности - вердикт по пунктам */}
          <AnimatePresence>
            {report && (
              <motion.div
                initial={{ opacity: 0, height: 0 }}
                animate={{ opacity: 1, height: "auto" }}
                exit={{ opacity: 0, height: 0 }}
                transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}
                className="overflow-hidden border-t border-vb-border/70"
              >
                <PrivacyRows report={report} />
              </motion.div>
            )}
          </AnimatePresence>
          {!report && testResult?.error && (
            <p role="status" className="border-t border-vb-border/70 px-4 py-2.5 text-[12px] leading-snug text-vb-loss">
              {testResult.error}
            </p>
          )}
          {/* Проверка приватности не ответила, а связь есть - не молчим.
              IP уже выше (он из этой же проверки), здесь - время ответа:
              это не пинг прокси, поэтому «ответ за», а не просто «мс». */}
          {!report && testResult?.ok && (
            <p
              role="status"
              className="tnum flex flex-wrap items-center gap-x-1.5 gap-y-0.5 border-t border-vb-border/70 px-4 py-2.5 text-[12px] leading-snug"
            >
              <span className="flex items-center gap-1.5 text-vb-emerald">
                <Check className="h-3.5 w-3.5 shrink-0" aria-hidden />
                Связь есть
                {typeof testResult.latency_ms === "number" && `, ответ за ${testResult.latency_ms} мс`}
              </span>
              <span className="text-vb-silver-faint">· проверка утечек не ответила</span>
            </p>
          )}
          {/* Прокси с проблемами: одна тихая строка на прокси. Вторая строка -
              только если что-то правда задето (выход, сервисы, сайты). По клику -
              причина простыми словами и одна кнопка, что с этим сделать. */}
          {issues.length > 0 && (
            <ul className="border-t border-vb-border/70 py-1">
              {issues.map(({ p, i, ru }) => {
                const name = pins?.labels[p.url];
                const impact = ru
                  ? { text: "Claude через него не откроется", hurts: true }
                  : impactOf(p, i, exitIndex, allMode, pins, proxies);
                const hurts = impact?.hurts ?? false;
                const open = openIssue === p.url;
                // Запасной путь знает больше: пробует через VPN, не вышло и так, нет интернета.
                const routeCause = ru ? null : routeCauseAt(route, i);
                const routeLabel = ru ? null : routeLabelAt(route, i);
                const cause = routeCause ?? causeOf(p, { inRussia: ru, canAddSpare: poolSize < 5, ...stallContext(proxies, i, { exit: exitIndex, pinned: pinnedTo(pins, i).length > 0 }) });
                const busyHere = causeBusy === p.url;
                return (
                  <li key={p.url || i} data-testid="proxy-issue">
                    {/* Подпись запасного пути - часть строки: общая подсветка, нажатие по ней
                        раскрывает строку. Подписи нет - обёртки как будто нет (как в 1.1.0). */}
                    <div className={routeLabel ? "transition-colors hover:bg-white/[0.02]" : "contents"}>
                    <button
                      type="button"
                      onClick={() => setOpenIssue(open ? null : p.url)}
                      aria-expanded={open}
                      className={cn(
                        "group flex w-full items-start gap-3 px-4 py-2 text-left transition-colors",
                        !routeLabel && "hover:bg-white/[0.02]",
                      )}
                    >
                      <span
                        className={cn(
                          "mt-[7px] h-1.5 w-1.5 shrink-0 rounded-full",
                          // Цвет - как на «Прокси»: не отвечает - красный, иначе жёлтый.
                          p.state === "down" && !ru ? "bg-vb-loss" : "bg-vb-warn",
                          !hurts && "opacity-80",
                        )}
                      />
                      <span className="min-w-0 flex-1">
                        {/* Имя - главным, адрес - тише второй строкой (как на «Прокси»).
                            Имени нет - главным становится адрес. */}
                        <span className="flex items-baseline gap-2 text-[12px]">
                          <span
                            data-testid="proxy-issue-title"
                            className={cn("min-w-0 truncate", name ? "font-medium text-vb-silver" : "font-mono text-vb-silver")}
                          >
                            {name || p.host}
                          </span>
                          <span className={cn("ml-auto shrink-0", p.state === "down" && !ru ? "text-vb-loss/80" : "text-vb-warn/80")}>
                            {p.backupOf !== undefined ? "резерв " : ""}
                            {ru
                              ? "в России"
                              : p.stalled
                                ? "замирает"
                                : isRefusedReason(p.reason)
                                  ? "нет доступа"
                                  : p.state === "down"
                                    ? "не отвечает"
                                    : "сбоит"}
                          </span>
                          <ChevronDown
                            className={cn(
                              "h-3.5 w-3.5 shrink-0 self-center text-vb-silver-faint/60 transition-transform",
                              open && "rotate-180",
                            )}
                          />
                        </span>
                        {/* Адрес уже крупно в строке выхода выше - второй раз не пишем. */}
                        {name && p.host !== exitIp && (
                          <span data-testid="proxy-issue-addr" className="mt-0.5 block truncate font-mono text-[11px] leading-snug text-vb-silver-faint">
                            {p.host}
                          </span>
                        )}
                        {impact && (
                          <span
                            className={cn(
                              "mt-0.5 block text-[11px] leading-snug",
                              hurts ? "text-vb-warn/90" : "text-vb-silver-faint",
                            )}
                          >
                            {impact.text}
                          </span>
                        )}
                      </span>
                    </button>
                    {/* Раскрыли, а причина ниже говорит то же: подпись уходит, остаётся причина. */}
                    <AnimatePresence initial={false}>
                      {routeLabel && !(open && routeCause) && (
                        <motion.div
                          key="route-label"
                          initial={{ opacity: 0, height: 0, marginTop: 0 }}
                          animate={{ opacity: 1, height: "auto", marginTop: -4 }}
                          exit={{ opacity: 0, height: 0, marginTop: 0 }}
                          transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
                          onClick={() => setOpenIssue(open ? null : p.url)}
                          className="cursor-pointer overflow-hidden"
                        >
                          {/* Рядом уже есть цветная строка влияния - подпись тише. */}
                          <RouteLine label={routeLabel} onAdd={addPrimary} quiet={!!impact} className="pb-2 pl-[34px] pr-4" />
                        </motion.div>
                      )}
                    </AnimatePresence>
                    </div>
                    <AnimatePresence initial={false}>
                      {open && (
                        <motion.div
                          initial={{ opacity: 0, height: 0 }}
                          animate={{ opacity: 1, height: "auto" }}
                          exit={{ opacity: 0, height: 0 }}
                          transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
                          className="overflow-hidden"
                        >
                          <div className="pb-3 pl-[34px] pr-4">
                            <p data-testid="proxy-cause" className="text-[12px] leading-snug text-vb-silver">
                              {cause.text}
                            </p>
                            <div className="mt-2 flex flex-wrap items-center gap-2">
                              <Button
                                variant="secondary"
                                size="sm"
                                onClick={() => void runCause(cause.action, p.url)}
                                disabled={busyHere || busy !== null}
                              >
                                {busyHere && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                                {ACTION_LABEL[cause.action]}
                              </Button>
                              {routeCause?.link && (
                                <button
                                  type="button"
                                  onClick={() =>
                                    routeCause.link?.does === "happ" ? openHappHelp() : openTunHelp(routeCause.link?.app ?? null)
                                  }
                                  className="rounded px-1.5 py-1 text-[12px] text-vb-silver underline decoration-vb-silver-faint/60 underline-offset-2 transition-colors hover:text-vb-fg"
                                >
                                  {routeCause.link.text}
                                </button>
                              )}
                              {/* Знаю, почему не работает (например, не оплачен) - не напоминать,
                                  пока он снова не заработает. Проверки идут как раньше. */}
                              {p.state === "down" && !ru && (
                                <button
                                  type="button"
                                  data-testid="proxy-issue-mute"
                                  onClick={() => void muteAlert(p.url, name || p.host, true)}
                                  disabled={busyHere}
                                  title="Не напоминать, пока прокси снова не заработает. Вернуть можно на странице «Прокси»"
                                  className="rounded-md px-1.5 py-1 text-[12px] text-vb-silver-faint transition-colors hover:text-vb-silver disabled:opacity-40"
                                >
                                  Скрыть
                                </button>
                              )}
                              <button
                                type="button"
                                onClick={onOpenProxies}
                                className="flex items-center gap-0.5 rounded-md px-1.5 py-1 text-[12px] text-vb-silver-faint transition-colors hover:text-vb-silver"
                              >
                                Все прокси
                                <ChevronRight className="h-3 w-3" />
                              </button>
                            </div>
                          </div>
                        </motion.div>
                      )}
                    </AnimatePresence>
                  </li>
                );
              })}
            </ul>
          )}
          {justMuted && (
            <p
              data-testid="proxy-muted-note"
              className="flex items-center gap-2 border-t border-vb-border/70 px-4 py-2 text-[12px] text-vb-silver-faint"
            >
              <span className="min-w-0 truncate">
                Предупреждение о <span className="text-vb-silver-dim">{justMuted.title}</span> скрыто
              </span>
              <button
                type="button"
                onClick={() => void muteAlert(justMuted.url, justMuted.title, false)}
                className="ml-auto shrink-0 rounded-md px-1.5 py-0.5 text-vb-silver transition-colors hover:text-vb-fg"
              >
                Вернуть
              </button>
            </p>
          )}
        </motion.section>
      )}

      {/* ── Трафик: доля через прокси / напрямую + человеческий статус сбоев ── */}
      {running && health && (
        <motion.section variants={fadeInUp} className="mt-5">
          {(() => {
            const total = health.via_upstream + health.via_direct;
            const share = total > 0 ? (health.via_upstream / total) * 100 : 0;
            const groups = errorGroups(health.last_errors ?? [], health.uptime_sec, expiredHosts);
            const lastAgo = groups[0]?.ago;
            return (
              <>
                <div className="flex items-center gap-3">
                  <div className="relative h-1.5 flex-1 overflow-hidden rounded-full bg-vb-surface-2">
                    <motion.div
                      className="absolute inset-y-0 left-0 rounded-full bg-vb-emerald"
                      initial={false}
                      animate={{ width: `${share}%` }}
                      transition={{ type: "spring", bounce: 0, duration: 0.6 }}
                    />
                  </div>
                  <span className="tnum flex shrink-0 items-center gap-1.5 text-[12px] text-vb-silver-faint" title="Открытых соединений">
                    <span className="deco-loop h-1.5 w-1.5 animate-pulse rounded-full bg-vb-emerald" />
                    <NumberTicker value={health.active} /> сейчас
                  </span>
                  <Sparkline data={history} width={72} height={20} className="shrink-0 opacity-80" />
                </div>
                <div className="tnum mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 whitespace-nowrap text-[12px] text-vb-silver-faint">
                  <span>
                    <span className="text-vb-silver">
                      <NumberTicker value={health.via_upstream} />
                    </span>{" "}
                    через прокси
                  </span>
                  <span>
                    <span className="text-vb-silver">
                      <NumberTicker value={health.via_direct} />
                    </span>{" "}
                    напрямую
                  </span>
                  <button
                    type="button"
                    onClick={() => groups.length > 0 && setErrorsOpen((v) => !v)}
                    className={cn(
                      "ml-auto flex items-center gap-0.5 transition-colors",
                      groups.length === 0
                        ? "cursor-default"
                        : groups[0].fresh
                          ? "text-vb-warn/90 hover:text-vb-warn"
                          : "hover:text-vb-silver",
                    )}
                  >
                    {groups.length > 0 ? `перебои ${lastAgo}` : "без сбоев"}
                    {groups.length > 0 && (
                      <ChevronDown className={cn("h-3 w-3 transition-transform", errorsOpen && "rotate-180")} />
                    )}
                  </button>
                </div>
                <AnimatePresence>
                  {errorsOpen && groups.length > 0 && (
                    <motion.ul
                      initial={{ opacity: 0, height: 0 }}
                      animate={{ opacity: 1, height: "auto" }}
                      exit={{ opacity: 0, height: 0 }}
                      transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
                      className="mt-2 overflow-hidden"
                    >
                      {groups.slice(0, 3).map((g) => (
                        <li key={g.text} className="flex items-center gap-2 py-1 text-[12px]">
                          <span className="h-1 w-1 shrink-0 rounded-full bg-vb-warn/70" />
                          <span className="min-w-0 flex-1 truncate text-vb-silver">{g.text}</span>
                          {g.count > 1 && <span className="tnum text-vb-silver-faint">×{g.count}</span>}
                          <span className="tnum shrink-0 text-vb-silver-faint">{g.ago}</span>
                        </li>
                      ))}
                    </motion.ul>
                  )}
                </AnimatePresence>
                <WhoUsesProxy onOpenApps={onOpenApps} />
              </>
            );
          })()}
        </motion.section>
      )}

      {/* ── Требует внимания (только когда есть что сделать) ── */}
      {(bridgeOutdated || (running && oldBridge) || taskMissing) && (
        <motion.section variants={fadeInUp} className="mt-3 space-y-2">
          {(bridgeOutdated || (running && oldBridge)) && (
            <div className="flex items-center justify-between gap-3 rounded-lg border border-vb-border bg-vb-surface-2/60 px-4 py-2.5">
              <p className="text-[12px] text-vb-silver">
                Новый мост{versions?.bundled ? ` ${versions.bundled}` : ""} - стабильнее при сбоях прокси
              </p>
              <Button variant="secondary" size="sm" onClick={handleBridgeUpdate} disabled={updatingBridge}>
                {updatingBridge && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                Обновить
              </Button>
            </div>
          )}
          {taskMissing && (
            <div className="flex items-center justify-between gap-3 rounded-lg border border-vb-warn/30 bg-vb-warn/[0.05] px-4 py-2.5">
              <p className="text-[12px] text-vb-warn">Мост не запустится сам после перезагрузки</p>
              <Button variant="secondary" size="sm" onClick={handleTaskRegister} disabled={taskBusy}>
                {taskBusy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                Исправить
              </Button>
            </div>
          )}
          {updateError && <p className="text-[12px] text-vb-loss">{updateError}</p>}
        </motion.section>
      )}

      <UpdateBanner compact />

      {/* Баннер из админки (объявление с оформлением) */}
      <PromoBanner className="mt-3" />

      <div className="mt-4 flex flex-col items-center gap-1">
        <button
          type="button"
          onClick={openCheckSteps}
          className="rounded text-[12px] text-vb-silver-dim underline decoration-vb-border-strong underline-offset-2 transition-colors hover:text-vb-silver"
        >
          Claude не работает?
        </button>
        {health && <p className="font-mono text-[10px] text-vb-silver-faint">мост {health.version}</p>}
      </div>
    </motion.div>
  );
}

/** Вердикт проверки приватности: одна строка на пункт, ✓ или ⚠. */
function PrivacyRows({ report }: { report: PrivacyReport }) {
  const rows: { ok: boolean; title: string; sub?: string }[] = [];
  if (report.error && !report.exit) {
    rows.push({ ok: false, title: "Проверка не удалась", sub: report.error });
  } else {
    rows.push({
      ok: report.ip_hidden,
      title: report.ip_hidden ? "Через мост ваш IP скрыт" : "Через мост виден ваш настоящий IP",
      sub: report.exit
        ? `Видят ${report.exit.ip}${report.exit.country ? ` · ${report.exit.country}` : ""}${
            report.home ? ` - настоящий ${report.home.ip}` : ""
          }`
        : undefined,
    });
    const dnsOrg = [...new Set(report.dns.map((d) => d.org).filter(Boolean))].slice(0, 2).join(", ");
    rows.push({
      ok: !report.dns_leak,
      title: report.dns_leak ? "DNS выдаёт вашего провайдера" : "DNS не выдаёт провайдера",
      sub: dnsOrg || undefined,
    });
  }
  rows.push({
    ok: report.leaking_apps.length === 0,
    title:
      report.leaking_apps.length === 0
        ? "Приложения из вашего списка - через мост"
        : `Мимо моста: ${report.leaking_apps.join(", ")}`,
    // Мост - не VPN: остальные программы компьютера ходят напрямую.
    sub:
      report.leaking_apps.length > 0
        ? "Подробности - в «Приложениях»"
        : "Остальные программы работают напрямую, как обычно",
  });
  const allOk = rows.every((r) => r.ok);
  return (
    <div className="px-4 py-3">
      <div className={cn("mb-2 text-[13px] font-medium", allOk ? "text-vb-emerald" : "text-vb-warn")}>
        {allOk ? "Всё чисто" : "Есть что поправить"}
      </div>
      <ul className="space-y-1.5">
        {rows.map((r) => (
          <li key={r.title} className="flex items-start gap-2">
            {r.ok ? (
              <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0 text-vb-emerald" />
            ) : (
              <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-vb-warn" />
            )}
            <span className="min-w-0">
              <span className="block text-[12px] text-vb-fg">{r.title}</span>
              {r.sub && <span className="block truncate text-[11px] text-vb-silver-faint">{r.sub}</span>}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
