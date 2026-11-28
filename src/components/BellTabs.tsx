import { useRef, type KeyboardEvent } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { cn } from "../lib/cn";

export type BellTab = "notices" | "conn";

const TABS: { id: BellTab; label: string }[] = [
  { id: "notices", label: "Уведомления" },
  { id: "conn", label: "Связь" },
];

/** Две вкладки панели колокольчика: сегменты, подложка перетекает; стрелки меняют вкладку. */
export function TabSwitch({ value, onChange, connAlert }: { value: BellTab; onChange: (v: BellTab) => void; connAlert?: boolean }) {
  const refs = useRef<Record<string, HTMLButtonElement | null>>({});
  const reduced = !!useReducedMotion();

  const onKey = (e: KeyboardEvent) => {
    const i = TABS.findIndex((t) => t.id === value);
    let next = -1;
    if (e.key === "ArrowRight" || e.key === "ArrowDown") next = (i + 1) % TABS.length;
    else if (e.key === "ArrowLeft" || e.key === "ArrowUp") next = (i + TABS.length - 1) % TABS.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = TABS.length - 1;
    if (next < 0) return;
    e.preventDefault();
    onChange(TABS[next].id);
    refs.current[TABS[next].id]?.focus();
  };

  return (
    <div className="relative flex rounded-lg border border-vb-border bg-vb-surface p-0.5" role="tablist" aria-label="Раздел" onKeyDown={onKey}>
      {/* Подложка едет между двумя равными сегментами (без layoutId: он мешает закрытию панели). */}
      <motion.span
        aria-hidden
        initial={false}
        animate={{ x: value === "conn" ? "100%" : "0%" }}
        transition={reduced ? { duration: 0 } : { type: "spring", bounce: 0.2, duration: 0.35 }}
        className="pointer-events-none absolute bottom-0.5 left-0.5 top-0.5 w-[calc(50%-2px)] rounded-md bg-vb-surface-2"
      />
      {TABS.map(({ id, label }) => (
        <button
          key={id}
          ref={(el) => {
            refs.current[id] = el;
          }}
          id={`bell-tab-${id}`}
          type="button"
          role="tab"
          aria-selected={value === id}
          aria-controls={value === id ? `bell-panel-${id}` : undefined}
          tabIndex={value === id ? 0 : -1}
          onClick={() => onChange(id)}
          className={cn(
            "relative flex h-7 flex-1 items-center justify-center rounded-md text-[12px] font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-vb-emerald/60",
            value === id ? "text-vb-fg" : "text-vb-silver-faint hover:text-vb-silver",
          )}
        >
          <span className="relative flex items-center gap-1.5">
            {label}
            {id === "conn" && connAlert && (
              <>
                <span data-testid="conn-dot" aria-hidden className="h-1.5 w-1.5 rounded-full bg-vb-warn" />
                <span className="sr-only">, сбой идёт сейчас</span>
              </>
            )}
          </span>
        </button>
      ))}
    </div>
  );
}
