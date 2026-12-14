import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { appsIcons, appsList, appsTraffic } from "../lib/api";
import type { AppProfileStatus, AppTraffic } from "../lib/types";
import { AppIcon } from "./AppTile";
import { cn } from "../lib/cn";
import { connections, trafficText } from "../lib/trafficText";
import { isChosen } from "../lib/appChoice";

/** Как часто спрашивать соединения: столько же, сколько приходит снимок моста. */
const POLL_MS = 5_000;
/** Список приложений перечитываем раз в N опросов (~30 с). */
const APPS_EVERY_TICKS = 6;
/** «5 приложений» с правильным склонением. */
function appsWord(k: number): string {
  const w =
    k % 10 === 1 && k % 100 !== 11
      ? "приложение"
      : k % 10 >= 2 && k % 10 <= 4 && (k % 100 < 10 || k % 100 >= 20)
        ? "приложения"
        : "приложений";
  return `${k} ${w}`;
}

/** Показываем не больше стольких, остальные - «ещё N». */
const MAX_SHOWN = 5;

interface Item {
  id: string;
  name: string;
  icon?: string;
  count: number;
  /** Не так, как надо: короткая причина. */
  warn: string | null;
  /** Открыто, но соединений нет. */
  idle: boolean;
}

/** Состояние приложения по живым соединениям - тексты те же, что в «Приложениях». */
function describe(app: AppProfileStatus, t: AppTraffic, icon?: string): Item {
  const base = { id: app.id, name: app.name, icon, count: t.via_bridge };
  const ext = t.proxy_extension;
  if (ext) {
    return { ...base, idle: false, warn: ext.webrtc_only ? `${ext.name} выдаёт ваш IP через WebRTC` : `Расширение ${ext.name} в браузере забирает прокси себе` };
  }
  if (t.via_bridge === 0 && t.direct === 0 && t.other_proxy) {
    return { ...base, idle: false, warn: "Идёт через другой прокси, не через ваш" };
  }
  const st = trafficText(t, "прокси");
  if (st.tone === "warn") return { ...base, idle: false, warn: st.text };
  return { ...base, idle: t.via_bridge === 0, warn: null };
}

/*
  «Приложения сейчас» на «Обзоре»: запущенные приложения из списка -
  значок, имя, число соединений. Идущие мимо прокси - жёлтые и первыми,
  причина в подсказке, в доступном имени и строкой под рядом. Только то,
  что человек выбрал: о найденных, но не выбранных программах (Telegram
  со своим прокси и т.п.) здесь ни слова.
*/
/** После «Имя:» причина идёт со строчной, если это обычное слово, а не название вроде «SOTA VPN». */
function afterColon(text: string | null): string {
  if (!text) return "";
  const [a, b] = text;
  return a && b && b === b.toLowerCase() ? a.toLowerCase() + text.slice(1) : text;
}

export function WhoUsesProxy({ onOpenApps }: { onOpenApps: (appId?: string) => void }) {
  const reduce = !!useReducedMotion();
  const [apps, setApps] = useState<AppProfileStatus[] | null>(null);
  const [traffic, setTraffic] = useState<AppTraffic[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [icons, setIcons] = useState<Record<string, string>>({});
  const askedIcons = useRef(new Set<string>());
  // Номер последнего запроса: запоздавший старый ответ не затирает новый.
  const reqId = useRef(0);

  // Список приложений меняется редко: при открытии, раз в 30 с и когда в трафике
  // появился незнакомый id. Соединения - каждые 5 с.
  const knownIds = useRef<Set<string>>(new Set());
  const loadApps = useCallback(async () => {
    const a = await appsList();
    knownIds.current = new Set(a.map((x) => x.id));
    setApps(a);
  }, []);
  const load = useCallback(
    async (withApps = false) => {
      const my = ++reqId.current;
      try {
        const t = await appsTraffic();
        if (withApps || t.some((x) => !knownIds.current.has(x.id))) await loadApps();
        if (my !== reqId.current) return;
        setTraffic(t);
        setFailed(false);
      } catch {
        if (my === reqId.current) setFailed(true);
      }
    },
    [loadApps],
  );

  useEffect(() => {
    void load(true);
    let n = 0;
    const id = window.setInterval(() => {
      if (document.hidden) return;
      n += 1;
      void load(n % APPS_EVERY_TICKS === 0);
    }, POLL_MS);
    return () => window.clearInterval(id);
  }, [load]);

  // Значки запрашиваем один раз на путь.
  useEffect(() => {
    if (!apps) return;
    const need = apps.map((a) => a.location).filter((l): l is string => !!l && !askedIcons.current.has(l));
    if (need.length === 0) return;
    need.forEach((l) => askedIcons.current.add(l));
    appsIcons(need)
      .then((got) => setIcons((old) => ({ ...old, ...got })))
      .catch(() => {});
  }, [apps]);

  const chosen = apps?.filter(isChosen) ?? null;
  const items: Item[] | null =
    chosen && traffic
      ? chosen
          .flatMap((a) => {
            const t = traffic.find((x) => x.id === a.id);
            return t?.running ? [describe(a, t, a.location ? icons[a.location] : undefined)] : [];
          })
          // Мимо прокси - первыми, потом по числу соединений.
          .sort((x, y) => Number(!!y.warn) - Number(!!x.warn) || y.count - x.count)
      : null;

  const fade = reduce ? { duration: 0 } : { duration: 0.2, ease: [0.22, 1, 0.36, 1] as const };
  const shown = items ? items.slice(0, items.length > MAX_SHOWN ? MAX_SHOWN - 1 : MAX_SHOWN) : [];
  const more = items ? items.length - shown.length : 0;
  const warns = shown.filter((i) => i.warn);

  // Что показать на месте ряда: ошибка (только пока данных нет), скелет, пусто, чипы.
  const mode: "error" | "skeleton" | "empty" | "chips" =
    items === null ? (failed ? "error" : "skeleton") : items.length === 0 ? "empty" : "chips";

  return (
    <div data-testid="who-uses-proxy" className="mt-3">
      <div className="flex items-baseline justify-between gap-3 text-[11px] text-vb-silver-faint">
        <p>Приложения сейчас</p>
        {mode === "chips" && <p className="text-right">соединений через прокси</p>}
      </div>
      <motion.div layout={!reduce} transition={fade} className="mt-2">
        <AnimatePresence mode="popLayout" initial={false}>
          {mode === "skeleton" && (
            <motion.div
              key="sk"
              aria-hidden
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={fade}
              className="flex h-7 gap-2"
            >
              <span className="w-28 animate-pulse rounded-lg bg-vb-surface-2" />
              <span className="w-20 animate-pulse rounded-lg bg-vb-surface-2" />
            </motion.div>
          )}
          {mode === "error" && (
            <motion.p
              key="err"
              role="status"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={fade}
              className="flex h-7 items-center gap-2 text-[12px] text-vb-silver-faint"
            >
              Не удалось узнать, кто подключён
              <button
                type="button"
                onClick={() => void load(true)}
                className="rounded-md px-1.5 py-0.5 text-vb-silver transition-colors hover:text-vb-fg"
              >
                Повторить
              </button>
            </motion.p>
          )}
          {mode === "empty" && (
            <motion.p
              key="empty"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={fade}
              className="flex h-7 items-center gap-2 text-[12px] text-vb-silver-faint"
            >
              {chosen?.length ? (
                "Приложения из списка сейчас не запущены"
              ) : (
                <>
                  Приложения пока не выбраны
                  <button
                    type="button"
                    onClick={() => onOpenApps()}
                    className="rounded-md px-1.5 py-0.5 text-vb-silver transition-colors hover:text-vb-fg"
                  >
                    Выбрать
                  </button>
                </>
              )}
            </motion.p>
          )}
          {mode === "chips" && (
            <motion.ul
              key="chips"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={fade}
              className="flex flex-wrap gap-2"
            >
              <AnimatePresence initial={false}>
                {shown.map((it) => {
                  const label = it.warn
                    ? `${it.name}: ${it.warn}`
                    : it.idle
                      ? `${it.name}: открыт, соединений нет`
                      : `${it.name}: через прокси, ${connections(it.count)}`;
                  return (
                    <motion.li
                      key={it.id}
                      layout={!reduce}
                      initial={{ opacity: 0 }}
                      animate={{ opacity: 1 }}
                      exit={{ opacity: 0 }}
                      transition={fade}
                      className="min-w-0 max-w-full"
                    >
                      <button
                        type="button"
                        data-testid="who-chip"
                        data-warn={it.warn ? "1" : undefined}
                        onClick={() => onOpenApps(it.id)}
                        title={it.warn ?? (it.idle ? "Открыт, соединений нет" : "Идёт через прокси")}
                        aria-label={label}
                        className={cn(
                          "flex h-7 max-w-full items-center gap-1.5 rounded-lg border px-2 text-[12px] transition-[color,background-color,transform] active:scale-[0.97]",
                          it.warn
                            ? "border-vb-warn/50 text-vb-fg hover:bg-vb-surface-2"
                            : "border-vb-border bg-vb-surface-2/50 text-vb-silver hover:bg-vb-surface-2 hover:text-vb-fg",
                        )}
                      >
                        <AppIcon name={it.name} icon={it.icon} size={16} />
                        <span className="min-w-0 truncate">{it.name}</span>
                        {it.warn ? (
                          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-vb-warn" aria-hidden />
                        ) : it.idle ? (
                          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-vb-silver-faint" aria-hidden />
                        ) : (
                          <span className="tnum flex shrink-0 items-center gap-1 text-vb-emerald">
                            <span className="h-1.5 w-1.5 rounded-full bg-vb-emerald" aria-hidden />
                            {it.count}
                          </span>
                        )}
                      </button>
                    </motion.li>
                  );
                })}
                {more > 0 && (
                  <motion.li
                    key="more"
                    layout={!reduce}
                    initial={{ opacity: 0 }}
                    animate={{ opacity: 1 }}
                    exit={{ opacity: 0 }}
                    transition={fade}
                  >
                    <button
                      type="button"
                      onClick={() => onOpenApps()}
                      aria-label={`Ещё ${appsWord(more)}`}
                      className="flex h-7 items-center rounded-lg border border-vb-border bg-vb-surface-2/50 px-2 text-[12px] text-vb-silver transition-colors hover:bg-vb-surface-2 hover:text-vb-fg"
                    >
                      Ещё {more}
                    </button>
                  </motion.li>
                )}
              </AnimatePresence>
            </motion.ul>
          )}
        </AnimatePresence>
      </motion.div>
      {/* Причины - строкой: на телефоне и без наведения подсказки не видно. */}
      <AnimatePresence initial={false}>
        {mode === "chips" && warns.length > 0 && (
          <motion.ul
            key="reasons"
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            transition={fade}
            className="overflow-hidden"
          >
            {warns.map((w) => (
              <li key={w.id} className="mt-2 text-[11px] leading-snug text-vb-warn/90">
                {/* Одним потоком: длинное имя обрезается, «Настроить» идёт сразу за причиной. */}
                <span
                  className="inline-block max-w-[10rem] truncate align-bottom font-medium"
                  title={w.name}
                >
                  {w.name}:
                </span>{" "}
                <span>{afterColon(w.warn)}</span>{" "}
                <button
                  type="button"
                  onClick={() => onOpenApps(w.id)}
                  aria-label={`Настроить ${w.name}`}
                  className="rounded-md text-vb-silver underline-offset-2 transition-colors hover:text-vb-fg hover:underline"
                >
                  Настроить
                </button>
              </li>
            ))}
          </motion.ul>
        )}
      </AnimatePresence>
    </div>
  );
}
