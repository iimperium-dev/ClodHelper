import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import { ROUTE_TEXT } from "../../lib/vpnRouteUi";
import { useKeepFocus, useRouteEase, useRouteExit } from "../../lib/useVpnRoute";
import { cn } from "../../lib/cn";

/* Пояснение про запасной путь и кружок «i» с ним: наведение, фокус, нажатие. */

/** Цепочка «Вы - VPN - прокси - Claude»: спокойные метки через дефис. */
export function RouteChain({ className }: { className?: string }) {
  const T = ROUTE_TEXT;
  return (
    <span className={cn("flex flex-wrap items-center gap-1.5", className)} aria-label={T.chainLabel} role="img">
      {T.chain.map((c, i) => (
        <span key={c} aria-hidden className="flex items-center gap-1.5">
          {i > 0 && <span className="text-vb-silver-faint">-</span>}
          <span
            className={cn(
              "rounded-md border border-vb-border px-1.5 py-0.5 text-[11px] leading-none",
              c === "прокси" ? "text-vb-fg" : "text-vb-silver-dim",
            )}
          >
            {c}
          </span>
        </span>
      ))}
    </span>
  );
}

/** Само пояснение: в подсказке «i». now - что происходит сейчас (первой строкой). */
export function RouteExplain({ now, extra, className }: { now?: string | null; extra?: string | null; className?: string }) {
  const T = ROUTE_TEXT;
  return (
    <span className={cn("block space-y-2 text-pretty text-[12px] leading-relaxed text-vb-silver-dim", className)}>
      {now && <span className="block text-vb-silver">{now}</span>}
      <span className="block">{T.explain}</span>
      <RouteChain />
      <span className="block">{T.where}</span>
      {extra && <span className="block text-vb-silver">{extra}</span>}
    </span>
  );
}

/** Текст пояснения одной строкой - для читалки экрана. */
const explainText = (now?: string | null, extra?: string | null) =>
  [now, ROUTE_TEXT.explain, ROUTE_TEXT.chainLabel, ROUTE_TEXT.where, extra].filter(Boolean).join(" ");

const GAP = 8;
const EDGE = 12;
/** Под заголовком окна. */
const TOP = 44;

/** «i» у подписи. now - строка «сейчас идёт так», extra - строка про Happ. */
export function RouteTip({ now, extra, className }: { now?: string | null; extra?: string | null; className?: string }) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number; up: boolean } | null>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const tip = useRef<HTMLDivElement>(null);
  const pinned = useRef(false);
  const timer = useRef<number | undefined>(undefined);
  const descId = useId();
  const ease = useRouteEase();
  const exit = useRouteExit();

  const later = (v: boolean, ms: number) => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setOpen(v), ms);
  };
  const close = () => {
    window.clearTimeout(timer.current);
    pinned.current = false;
    setOpen(false);
  };
  useEffect(() => () => window.clearTimeout(timer.current), []);
  // Подпись пропала вместе с «i», а фокус был на нём: не теряем его.
  useKeepFocus(btn);

  useLayoutEffect(() => {
    if (!open || !btn.current || !tip.current) return;
    const b = btn.current.getBoundingClientRect();
    const w = tip.current.offsetWidth;
    const h = tip.current.offsetHeight;
    const below = b.bottom + GAP;
    const up = below + h > window.innerHeight - EDGE && b.top - GAP - h >= TOP;
    const top = up ? b.top - GAP - h : Math.max(TOP, Math.min(below, window.innerHeight - EDGE - h));
    setPos({ left: Math.max(EDGE, Math.min(b.left - 16, window.innerWidth - EDGE - w)), top, up });
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      const t = e.target as Node;
      if (!btn.current?.contains(t) && !tip.current?.contains(t)) close();
    };
    // Escape закрывает только подсказку, не то, что под ней.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      e.preventDefault();
      close();
    };
    window.addEventListener("pointerdown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
    };
  }, [open]);

  return (
    <>
      <button
        ref={btn}
        type="button"
        data-testid="route-tip-button"
        aria-label={ROUTE_TEXT.tipButton}
        // Без aria-expanded: сама подсказка для читалки скрыта, текст - в описании кнопки.
        aria-describedby={descId}
        onPointerEnter={(e) => e.pointerType === "mouse" && later(true, 120)}
        onPointerLeave={(e) => e.pointerType === "mouse" && !pinned.current && later(false, 160)}
        onFocus={(e) => e.currentTarget.matches(":focus-visible") && setOpen(true)}
        onBlur={close}
        onKeyDown={(e) => e.stopPropagation()}
        onClick={(e) => {
          e.stopPropagation();
          window.clearTimeout(timer.current);
          if (open && pinned.current) return close();
          pinned.current = true;
          setOpen(true);
        }}
        className={cn(
          "relative z-[1] inline-flex h-[15px] w-[15px] shrink-0 items-center justify-center rounded-full border font-sans text-[10px] font-semibold leading-none transition-colors duration-150",
          "after:absolute after:-inset-2 after:content-['']",
          open
            ? "border-vb-silver-dim text-vb-silver"
            : "border-vb-silver-faint/60 text-vb-silver-dim hover:border-vb-silver-dim hover:text-vb-silver",
          className,
        )}
      >
        <span aria-hidden>i</span>
      </button>
      {/* Пояснение для читалки экрана - всегда, а не только пока подсказка открыта. */}
      <span id={descId} className="sr-only">
        {explainText(now, extra)}
      </span>
      {createPortal(
        <AnimatePresence>
          {open && (
            <motion.div
              ref={tip}
              aria-hidden
              data-testid="route-tip"
              initial={{ opacity: 0, scale: 0.98 }}
              animate={{ opacity: 1, scale: 1, transition: ease }}
              exit={{ opacity: 0, scale: 0.99, transition: exit }}
              style={{ left: pos?.left ?? 0, top: pos?.top ?? 0, transformOrigin: pos?.up ? "bottom left" : "top left" }}
              onPointerEnter={() => window.clearTimeout(timer.current)}
              onPointerLeave={(e) => e.pointerType === "mouse" && !pinned.current && later(false, 160)}
              // Нажатие внутри не уводит фокус с кружка: подсказка остаётся.
              onMouseDown={(e) => e.preventDefault()}
              onClick={(e) => e.stopPropagation()}
              className="fixed z-[70] w-[300px] max-w-[calc(100vw-24px)] rounded-lg border border-vb-border bg-vb-surface p-3 text-left shadow-[0_12px_32px_rgba(0,0,0,0.55)]"
            >
              <RouteExplain now={now} extra={extra} />
            </motion.div>
          )}
        </AnimatePresence>,
        document.body,
      )}
    </>
  );
}
