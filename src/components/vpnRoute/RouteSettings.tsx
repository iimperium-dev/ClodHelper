import { useEffect, useId, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { ChevronDown } from "lucide-react";
import { Toggle } from "../Toggle";
import { cn } from "../../lib/cn";
import { ROUTE_OPEN_EVENT, routeFold, setRouteEnabled, useRouteSnap } from "../../lib/vpnRoute";
import { ROUTE_TEXT, routeMode, routeNotes, routeSummary, routeVisible, vpnName, type RouteNote } from "../../lib/vpnRouteUi";
import { useRouteEase, useRouteWorld } from "../../lib/useVpnRoute";
import { openHappHelp, openTunHelp } from "./RouteDialogs";
import { RouteChain, RouteTip } from "./RouteTip";

/*
  «Настройки», раздел «Запасной путь к прокси». Свёрнутая строка «Если прокси не
  отвечает напрямую» с тем, что сейчас; внутри - что это, схема, что куда
  идёт, что будет без VPN, и переключатель. Как «Обновления и отчёты».
  Мост стоит или ещё грузится - раздел всё равно есть (сохранённое значение).
*/

const LINK =
  "rounded text-vb-silver underline decoration-vb-silver-faint/60 underline-offset-2 transition-colors hover:text-vb-fg";

export function RouteSettings() {
  const w = useRouteWorld();
  const snap = useRouteSnap();
  const ref = useRef<HTMLElement>(null);
  const rowRef = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(() => routeFold.open);
  const ease = useRouteEase();
  const bodyId = useId();
  const titleId = useId();
  const explainId = useId();
  const errorId = useId();
  const toggleId = useId();
  const notesId = useId();

  // Пришли по «Открыть настройку»: раздел открыт, фокус на строке.
  const visible = routeVisible(w);
  useEffect(() => {
    if (!visible) return;
    const reveal = () => {
      if (!routeFold.focus) return;
      routeFold.focus = false;
      setOpen(true);
      ref.current?.scrollIntoView({ block: "nearest" });
      rowRef.current?.focus({ preventScroll: true });
    };
    reveal();
    // «Настройки» уже открыты (например, «Проверка по шагам» поверх них):
    // окно закроется и вернёт фокус - раздел открываем после этого.
    let timer: number | undefined;
    const later = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(reveal, 120);
    };
    window.addEventListener(ROUTE_OPEN_EVENT, later);
    return () => {
      window.removeEventListener(ROUTE_OPEN_EVENT, later);
      window.clearTimeout(timer);
    };
  }, [visible]);
  useEffect(() => {
    routeFold.open = open;
  }, [open]);
  // Раскрыли сами: тело целиком в окне (при показе страницы не двигаем).
  const toggled = useRef(false);
  useEffect(() => {
    if (!open || !toggled.current) return;
    const t = window.setTimeout(() => ref.current?.scrollIntoView({ block: "nearest", behavior: ease.duration ? "smooth" : "auto" }), 240);
    return () => window.clearTimeout(t);
  }, [open, ease.duration]);

  // Не сохранилось: строка с ошибкой видна, а не под краем окна.
  const errorRef = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    if (snap.error) errorRef.current?.scrollIntoView({ block: "nearest" });
  }, [snap.error]);

  if (!visible) return null;
  const T = ROUTE_TEXT;
  const mode = routeMode(w);
  const fb = snap.fb;
  const notes = routeNotes(w);
  const loading = mode === "loading";
  // Переключатель описан пояснением, заметками (что мешает) и ошибкой.
  const describedBy = [explainId, ...notes.map((n) => `${notesId}-${n.kind}`), snap.error ? errorId : null].filter(Boolean).join(" ");
  return (
    <section ref={ref} className="mt-6 scroll-mt-4" aria-labelledby={titleId} data-testid="route-settings">
      <h2 id={titleId} className="mb-1.5 px-1 text-[11px] font-medium text-vb-silver-faint">
        {T.group}
      </h2>
      <div className="surface-card overflow-hidden">
        <button
          ref={rowRef}
          type="button"
          aria-expanded={open}
          aria-controls={bodyId}
          onClick={() => {
            toggled.current = true;
            setOpen((o) => !o);
          }}
          className="flex w-full items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-white/[0.03] focus-visible:bg-white/[0.04] focus-visible:outline-none"
        >
          <span className="min-w-0 flex-1">
            <span className="block text-[13px] text-vb-fg">{T.rowTitle}</span>
            <span data-testid="route-summary" className="block truncate text-[12px] text-vb-silver-faint">
              {routeSummary(w)}
            </span>
          </span>
          <ChevronDown
            aria-hidden
            className={cn(
              "h-4 w-4 shrink-0 text-vb-silver-faint transition-transform duration-200",
              ease.duration === 0 && "transition-none",
              open && "rotate-180",
            )}
          />
        </button>
        <AnimatePresence initial={false}>
          {open && (
            <motion.div
              id={bodyId}
              key="route"
              initial={ease.duration === 0 ? { opacity: 1 } : { height: 0, opacity: 0 }}
              animate={ease.duration === 0 ? { opacity: 1 } : { height: "auto", opacity: 1 }}
              exit={ease.duration === 0 ? { opacity: 0, transition: { duration: 0 } } : { height: 0, opacity: 0 }}
              transition={ease}
              className="overflow-hidden"
            >
              <div className="px-4 pb-3">
                <div className="space-y-2 border-t border-vb-border/60 pt-3 text-[12px] leading-snug text-vb-silver-dim">
                  {/* «Если прокси не отвечает напрямую» - уже в строке выше: здесь «Тогда…».
                      Читалке экрана - фраза целиком (ею описан переключатель). */}
                  <p className="text-pretty text-vb-silver">
                    <span aria-hidden>{T.explainThen}</span>
                    <span id={explainId} className="sr-only">
                      {T.explain}
                    </span>
                  </p>
                  <RouteChain className="py-0.5" />
                  <p className="text-pretty">{T.where}</p>
                  <p className="text-pretty">{T.noVpn}</p>
                </div>
                {notes.map((n) => (
                  <Note key={n.kind} id={`${notesId}-${n.kind}`} note={n} tunName={fb?.need_tun_app ?? null} />
                ))}
                <div className="mt-3 flex items-center gap-3 border-t border-vb-border/60 pt-2">
                  <label htmlFor={toggleId} className="min-w-0 flex-1 cursor-pointer text-[13px] text-vb-fg">
                    {T.toggle}
                  </label>
                  <Toggle
                    id={toggleId}
                    size="sm"
                    checked={fb?.enabled ?? false}
                    disabled={loading || !fb}
                    describedBy={describedBy}
                    onChange={(on) => setRouteEnabled(on)}
                  />
                </div>
                {snap.error && (
                  // Текст ошибки не в label: нажатие на него не переключает.
                  <p ref={errorRef} id={errorId} role="alert" className="mt-1.5 text-[12px] leading-snug text-vb-loss">
                    {snap.error}
                  </p>
                )}
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    </section>
  );
}

function Note({ id, note, tunName }: { id: string; note: RouteNote; tunName: string | null }) {
  return (
    <p id={id} data-testid={`route-note-${note.kind}`} className="mt-2 text-pretty text-[12px] leading-snug text-vb-silver-faint">
      {note.text}
      {note.link && (
        <>
          {" "}
          <button
            type="button"
            onClick={() => (note.link?.does === "happ" ? openHappHelp() : openTunHelp(tunName))}
            className={cn(LINK, "whitespace-nowrap")}
          >
            {note.link.text}
          </button>
        </>
      )}
    </p>
  );
}

/*
  «Прокси»: строка «Запасной путь к прокси» после списка, пока он включён
  (выключили здесь - строка остаётся, пока не уйдёте со страницы).
*/
export function RouteOnProxies() {
  const w = useRouteWorld();
  const snap = useRouteSnap();
  const id = useId();
  const errorId = useId();
  const titleId = useId();
  const mode = routeMode(w);
  const [seen, setSeen] = useState(false);
  const on = mode === "on" || mode === "via" || mode === "waiting" || mode === "paused";
  useEffect(() => {
    if (on) setSeen(true);
  }, [on]);
  if (mode === "none" || mode === "loading" || !(on || seen) || !snap.fb) return null;
  const T = ROUTE_TEXT;
  return (
    // Своя группа с подписью, как «Основной» и «Другие прокси» выше: не третий прокси списка.
    <section className="mt-4" aria-labelledby={titleId} data-testid="route-proxies">
      <h2 id={titleId} className="mb-1.5 px-1 text-[11px] font-medium text-vb-silver-faint">
        {T.proxiesRow}
      </h2>
      <div className="surface-card flex items-center gap-3 px-4 py-3">
        <span className="min-w-0 flex-1">
          <span className="flex items-center gap-1.5">
            <label htmlFor={id} className="cursor-pointer text-[13px] text-vb-fg">
              {T.toggle}
            </label>
            <RouteTip now={mode === "via" ? T.tipNow(vpnName(snap.fb)) : null} />
          </span>
          <span className="block truncate text-[12px] text-vb-silver-faint">{routeSummary(w)}</span>
        </span>
        <Toggle
          id={id}
          size="sm"
          checked={snap.fb.enabled}
          describedBy={snap.error ? errorId : undefined}
          onChange={(v) => setRouteEnabled(v)}
        />
      </div>
      {snap.error && (
        <p id={errorId} role="alert" className="mt-1.5 px-1 text-[12px] leading-snug text-vb-loss">
          {snap.error}
        </p>
      )}
    </section>
  );
}
