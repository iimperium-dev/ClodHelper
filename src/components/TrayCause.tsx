import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Check, Loader2 } from "lucide-react";
import { emitProxyIntent, proxyAssignmentsGet, proxyLabelsGet } from "../lib/api";
import {
  ACTION_LABEL,
  causeOf,
  intentOf,
  isAuthReason,
  isRefusedReason,
  isStallReason,
  stallContext,
  type CauseAction,
  type ProxyCause,
} from "../lib/proxyCause";
import { hostPort, loadGeoCache } from "../lib/proxyGeo";
import { poolOnly, useStatus, type ProxyState } from "../lib/status";
import { routeCauseAt } from "../lib/vpnRouteUi";
import { useRouteLoad, useRouteWorld } from "../lib/useVpnRoute";
import { cn } from "../lib/cn";

/*
  Трей: что не так и что с этим делать. Заголовок говорит состояние простыми
  словами, под ним - карточка с причиной и одной кнопкой. Причины и действия
  те же, что на «Обзоре» (proxyCause.ts).
*/

export interface TrayProblem {
  /** Не работает ни один прокси, или часть из них. */
  level: "all" | "partial";
  /** Заголовок вместо «Мост активен». */
  title: string;
  /** Подпись под заголовком: что именно или с какого момента. */
  subtitle: string;
  /** Подпись по частям: имя обрезается многоточием, хвост («: неверный пароль») - всегда виден. */
  subName?: string;
  subTail?: string;
  /** Сколько ещё прокси с проблемой (кроме названного). */
  subMore?: number;
  cause: ProxyCause;
  /** Самый важный проблемный прокси (для «Заменить пароль»). */
  url: string;
}

const hhmm = (t: number) =>
  new Date(t).toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" });

/** С какого момента не работает: «только что», «уже 5 мин», «с 14:32». */
function sinceText(since: number | null, now: number): string {
  if (since === null) return "";
  const min = Math.floor((now - since) / 60_000);
  if (min < 1) return "началось только что";
  if (min < 60) return `уже ${min} мин`;
  return `с ${hhmm(since)}`;
}

/** Страна по-русски из кэша гео («FI» - «Финляндия»), иначе как записана. */
function countryOf(g?: { country_code?: string; country_name?: string }): string | null {
  const code = g?.country_code?.trim().toUpperCase();
  if (code && /^[A-Z]{2}$/.test(code)) {
    try {
      const n = new Intl.DisplayNames(["ru"], { type: "region" }).of(code);
      if (n && n !== code) return n;
    } catch {
      /* без названия */
    }
  }
  return g?.country_name?.trim() || null;
}

/** Что с прокси, двумя-тремя словами для подписи под заголовком. */
function whatOf(p: ProxyState, ru: boolean): string {
  if (ru) return "Claude не откроется";
  if (isStallReason(p.reason)) return "соединение замирает";
  if (isAuthReason(p.reason)) return "неверный пароль";
  if (isRefusedReason(p.reason)) return "нет доступа";
  if (/Мост не может/.test(p.reason ?? "")) return "мост не подключается";
  return p.state === "down" ? "не отвечает" : "сбоит";
}

/** Главная проблема пула, если она есть. Самая важная - одна. */
export function useTrayProblem(): TrayProblem | null {
  const { status, proxies, poolDownSince } = useStatus();
  // Запасной путь к прокси: пока программа пробует дойти до прокси через VPN,
  // «напишите продавцу» рано - причина та же, что на «Обзоре».
  useRouteLoad();
  const route = useRouteWorld();
  const running = status?.running ?? false;
  const [geo] = useState(loadGeoCache);
  const [labels, setLabels] = useState<Record<string, string>>({});
  const [assign, setAssign] = useState<Record<string, number>>({});
  // Пока закрепления не загрузились, «в России» не считаем: индекс 0 не угадываем.
  const [pinsLoaded, setPinsLoaded] = useState(false);
  const [now, setNow] = useState(() => Date.now());

  const inRussia = (p: ProxyState) =>
    geo[hostPort(p.url)]?.country_code?.toUpperCase() === "RU";
  const pool = poolOnly(proxies);
  const all = running && pool.length > 0 && pool.every((p) => p.state === "down" && p.coveredBy === undefined);
  const ruIdx = (i: number) => pinsLoaded && (assign.anthropic ?? 0) === i;
  const items = proxies
    .map((p, i) => ({ p, i, ru: p.backupOf === undefined && p.state !== "down" && inRussia(p) && ruIdx(i) }))
    .filter(({ p, ru }) => ru || (!p.muted && (p.state === "down" || p.state === "unstable")) || (all && p.state === "down"));

  // Имена и закрепления грузим всегда: при монтировании и при каждом показе окна
  // (окно трея прячется, а не пересоздаётся).
  useEffect(() => {
    let alive = true;
    const load = () => {
      void proxyLabelsGet().then((v) => alive && setLabels(v)).catch(() => {});
      void proxyAssignmentsGet()
        .then((v) => {
          if (!alive) return;
          setAssign(v);
          setPinsLoaded(true);
        })
        .catch(() => {});
    };
    load();
    let un: Promise<() => void> | null = null;
    try {
      un = getCurrentWindow().onFocusChanged(({ payload }) => payload && load());
    } catch {
      un = null;
    }
    return () => {
      alive = false;
      void un?.then((f) => f()).catch(() => {});
    };
  }, []);
  // Ключ: состояние, причина и адрес - при смене причины карточка обновляется.
  const key = items.map(({ p, i, ru }) => `${i}:${p.state}:${p.reason ?? ""}:${p.url}:${ru ? 1 : 0}`).join(",");
  // Подпись «уже N мин» обновляется раз в минуту.
  useEffect(() => {
    if (!all) return;
    setNow(Date.now());
    const t = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(t);
  }, [all]);

  return useMemo(() => {
    if (!running || items.length === 0) return null;
    // Важнее: не работает, потом «Claude из России не откроется», потом сбои.
    const rank = (x: (typeof items)[number]) => (x.p.state === "down" ? 0 : x.ru ? 1 : 2);
    const top = [...items].sort((a, b) => rank(a) - rank(b) || a.i - b.i)[0];
    // Как назвать прокси: своё имя, иначе страна по-русски, иначе адрес.
    const name = labels[top.p.url] || countryOf(geo[hostPort(top.p.url)]) || top.p.host;
    const routeCause = top.ru ? null : routeCauseAt(route, top.i);
    let cause: ProxyCause = routeCause
      ? { text: routeCause.text, action: routeCause.action }
      : causeOf(top.p, { inRussia: top.ru, canAddSpare: pool.length < 5, ...stallContext(proxies, top.i, { pinned: Object.values(assign).includes(top.i) }) });
    // Общая причина без подробностей: говорим, что это значит и что делать.
    if (all && cause.text === "Прокси не отвечает.") {
      cause = {
        ...cause,
        text: "Claude и другие приложения из списка сейчас без связи. Если интернет есть, дело в прокси: проверьте ещё раз или напишите продавцу.",
      };
    }
    if (all) {
      return {
        level: "all" as const,
        // Замирающий прокси отвечает: «не отвечает» спорило бы с причиной ниже.
        title: pool.every((p) => p.stalled) ? "Соединение замирает" : pool.length > 1 ? "Прокси не отвечают" : "Прокси не отвечает",
        subtitle: sinceText(poolDownSince, now),
        cause,
        url: top.p.url,
      };
    }
    const what = whatOf(top.p, top.ru);
    const more = items.length - 1;
    return {
      level: "partial" as const,
      title: "Работает с перебоями",
      subtitle: `${name}: ${what}${more > 0 ? ` и ещё ${more}` : ""}`,
      subName: name,
      subTail: `: ${what}`,
      ...(more > 0 ? { subMore: more } : {}),
      cause,
      url: top.p.url,
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [running, key, all, labels, assign, poolDownSince, now, pool.length, route]);
}

/** Итог: после перезапуска (by) и проверки. "checking" - мост перезапущен, ждём ответ. */
type Done =
  | { kind: "ok" }
  | { kind: "checking" }
  | { kind: "still"; better: boolean; by: CauseAction; sig: string }
  | null;

/** Подпись проблемы: пока она та же, итог проверки остаётся на экране. */
const sigOf = (p: TrayProblem | null) => (p ? `${p.level}|${p.url}|${p.cause.text}` : "");

/** В трее кнопка при неверном пароле называется по тому, что нужно человеку. */
const trayLabel = (a: CauseAction) => (a === "replace" ? "Вставить новые данные" : ACTION_LABEL[a]);

/** Карточка причины: одна фраза, одна кнопка, итог проверки. */
export function TrayCause({
  problem,
  restarting,
  onRestart,
  onOpenMain,
}: {
  problem: TrayProblem | null;
  /** Мост перезапускается (кнопка в заголовке или здесь). */
  restarting: boolean;
  /** false - перезапуск не вышел (ошибка уже показана в окне): «проверяю» не пишем. */
  onRestart: () => Promise<boolean | void>;
  /** Открыть главное окно и спрятать трей. */
  onOpenMain: () => Promise<void>;
}) {
  const { refreshPoolPing, refresh } = useStatus();
  const [busy, setBusy] = useState<CauseAction | null>(null);
  const [done, setDone] = useState<Done>(null);
  const [error, setError] = useState<string | null>(null);
  // Свежая проблема после проверки: ждём, пока состояние обновится.
  const latest = useRef(problem);
  latest.current = problem;
  const timer = useRef<number | null>(null);
  const sig = sigOf(problem);
  /** Поколение запуска: скрытие окна увеличивает его, и старый запуск больше ничего не показывает. */
  const gen = useRef(0);
  /** Запуск идёт (держим на ref, не на итоге): второй клик в это время ничего не делает. */
  const inflight = useRef(false);
  const [locked, setLocked] = useState(false);
  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );
  // Окно трея прячется, а не закрывается: ошибку и итог проверки сбрасываем при скрытии.
  useEffect(() => {
    let un: Promise<() => void> | null = null;
    try {
      un = getCurrentWindow().onFocusChanged(({ payload }) => {
        if (payload) return;
        gen.current++;
        if (timer.current !== null) window.clearTimeout(timer.current);
        setError(null);
        setDone(null);
      });
    } catch {
      un = null;
    }
    return () => void un?.then((f) => f()).catch(() => {});
  }, []);

  // Пока карточка уходит, показываем её последний текст.
  const last = useRef<TrayProblem | null>(problem);
  if (problem) last.current = problem;
  const view = problem ?? last.current;
  const open = !!problem || done?.kind === "ok" || done?.kind === "checking";

  // Состояние поменялось (другой прокси, другая причина) - старый итог уже не про то.
  useEffect(() => {
    setDone((d) => (d?.kind === "still" && d.sig !== sig ? null : d));
  }, [sig]);

  const settle = async (by: CauseAction, before: TrayProblem["level"] | undefined, g: number) => {
    // Состояние пула доезжает до окна чуть позже ответа проверки.
    await new Promise((r) => window.setTimeout(r, 120));
    if (g !== gen.current) return;
    const cur = latest.current;
    if (timer.current !== null) window.clearTimeout(timer.current);
    if (cur) {
      // Итог держится, пока не сменится состояние или не спрячут окно.
      setDone({ kind: "still", better: before === "all" && cur.level === "partial", by, sig: sigOf(cur) });
    } else {
      setDone({ kind: "ok" });
      timer.current = window.setTimeout(() => setDone(null), 4000);
    }
  };

  const run = async (action: CauseAction, url: string) => {
    if (inflight.current) return;
    inflight.current = true;
    setLocked(true);
    const g = gen.current;
    setError(null);
    setDone(null);
    const intent = intentOf(action, url);
    if (intent) {
      setBusy(action);
      try {
        await emitProxyIntent(intent);
        await onOpenMain();
      } catch (e) {
        setError(String(e));
      } finally {
        setBusy(null);
        inflight.current = false;
        setLocked(false);
      }
      return;
    }
    setBusy(action);
    const before = latest.current?.level;
    try {
      if (action === "restart") {
        // Не вышло перезапустить - причина уже в окне, «мост перезапущен» не пишем.
        if ((await onRestart()) === false) return;
        if (g !== gen.current) return;
        // Мосту нужно время подняться: сначала говорим, что перезапустили, потом проверяем.
        setBusy(null);
        setDone({ kind: "checking" });
        await Promise.all([refreshPoolPing(), refresh()]);
        await new Promise((r) => window.setTimeout(r, 1500));
        if (g !== gen.current) return;
      }
      // По кнопке - полная проверка: заодно видно, не замирает ли соединение.
      await Promise.all([refreshPoolPing(true), refresh()]);
      await settle(action, before, g);
    } catch (e) {
      if (g === gen.current) {
        setDone(null);
        setError(String(e));
      }
    } finally {
      setBusy(null);
      inflight.current = false;
      setLocked(false);
    }
  };

  const checking = done?.kind === "checking";
  const working = busy === "recheck" || busy === "restart" || restarting;

  return (
    <AnimatePresence initial={false}>
      {open && view && (
        <motion.div
          key="cause"
          initial={{ opacity: 0, height: 0 }}
          animate={{ opacity: 1, height: "auto" }}
          exit={{ opacity: 0, height: 0, transition: { duration: 0.14, ease: [0.22, 1, 0.36, 1] } }}
          transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
          className="overflow-hidden"
        >
          <div
            data-testid="tray-cause"
            className={cn(
              "mx-4 mb-3 rounded-lg border px-3 py-2.5",
              done?.kind === "ok"
                ? "border-vb-emerald/30 bg-vb-emerald/[0.07]"
                : "border-vb-warn/30 bg-vb-warn/[0.07]",
            )}
          >
            {done?.kind === "ok" ? (
              <p role="status" className="flex items-center gap-2 text-[12px] font-medium text-vb-emerald">
                <Check className="h-3.5 w-3.5 shrink-0" />
                Снова работает
              </p>
            ) : (
              <>
                <p className="break-words text-[12px] leading-snug text-vb-silver">{view.cause.text}</p>
                <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1.5">
                  <button
                    type="button"
                    onClick={() => void run(view.cause.action, view.url)}
                    disabled={busy !== null || restarting || checking || locked}
                    aria-busy={working || undefined}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-vb-border bg-vb-surface px-3 py-1.5 text-[12px] font-medium text-vb-fg transition-colors hover:border-vb-border-strong hover:bg-vb-surface-2 active:scale-[0.97] disabled:opacity-60"
                  >
                    {/* Две подписи друг над другом: кнопка не меняет ширину, пока идёт проверка. */}
                    <span className="grid">
                      <span className={cn("col-start-1 row-start-1", working && "invisible")}>
                        {trayLabel(view.cause.action)}
                      </span>
                      {(view.cause.action === "recheck" || view.cause.action === "restart") && (
                        <span
                          aria-hidden={!working}
                          className={cn("col-start-1 row-start-1 inline-flex items-center justify-center gap-1.5", !working && "invisible")}
                        >
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          {view.cause.action === "recheck" ? "Проверяю…" : "Перезапускаю…"}
                        </span>
                      )}
                    </span>
                  </button>
                  {checking && !working && (
                    <span role="status" className="inline-flex items-center gap-1.5 text-[11px] text-vb-silver-faint">
                      <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
                      Мост перезапущен, проверяю…
                    </span>
                  )}
                  {done?.kind === "still" && !working && (
                    <span role="status" className="text-[11px] text-vb-silver-faint">
                      {done.by === "restart"
                        ? done.better
                          ? "Мост перезапущен: стало лучше, сбои ещё видны"
                          : "Мост перезапущен: пока не работает"
                        : done.better
                          ? "Проверил: стало лучше, сбои ещё видны"
                          : "Проверил: пока не работает"}
                    </span>
                  )}
                </div>
                {error && (
                  <p role="alert" className="mt-1.5 break-words text-[11px] leading-snug text-vb-loss">
                    {error}
                  </p>
                )}
              </>
            )}
          </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
