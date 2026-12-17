import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { ChevronDown, Loader2 } from "lucide-react";
import { Button } from "./Button";
import { PrivacySwitches } from "./PrivacySwitches";
import { privacyGet, privacySet } from "../lib/api";
import { cn } from "../lib/cn";
import { isLinux } from "../lib/platform";
import type { PrivacyKey, PrivacyState } from "../lib/types";

/** Раскрыть переключатели при следующем показе настроек: переход по ссылке
    «в настройках» или с плашки про отчёты - человек пришёл именно сюда. */
let openNext = false;
export function openPrivacyNext() {
  openNext = true;
}

/** Коротко, что сейчас включено, - видно и в свёрнутом виде (и в мастере на «Готово»). */
export function privacySummary(s: Record<PrivacyKey, boolean> | null): string {
  if (!s) return "";
  const reports = s.crash_reports || s.usage_stats ? "отчёты отправляются" : "отчёты выключены";
  // Linux: автообновления нет (только с паролем), в строке - одни отчёты.
  if (isLinux) return reports.charAt(0).toUpperCase() + reports.slice(1);
  return [s.auto_update ? "обновляется сама" : "обновление вручную", reports].join(", ");
}

/*
  Настройки: «Обновления и отчёты». Сверху - строка обновления (top),
  ниже свёрнутая строка «Автообновление и отчёты» с тремя переключателями:
  их меняют редко, поэтому они спрятаны, а в строке видно, что включено.
  Переключатели пишутся сразу, при ошибке записи возвращаются обратно.
*/
export function PrivacyCard({ top, footer }: { top?: ReactNode; footer?: ReactNode }) {
  const ref = useRef<HTMLElement>(null);
  const reduce = useReducedMotion();
  const bodyId = useId();
  const [open, setOpen] = useState(() => openNext);
  const [state, setState] = useState<PrivacyState | null>(null);

  // Не прочиталось - не рисуем переключатели с выдуманными значениями.
  const [loadError, setLoadError] = useState<string | null>(null);

  const load = () => {
    setLoadError(null);
    setState(null);
    void privacyGet()
      .then(setState)
      .catch((e) => setLoadError(typeof e === "string" && e ? e : "Не получилось прочитать настройки"));
  };
  useEffect(load, []);

  useEffect(() => {
    if (!openNext) return;
    openNext = false;
    ref.current?.scrollIntoView({ block: "start" });
  }, []);

  const change = (key: PrivacyKey, on: boolean) => {
    setState((s) => (s ? { ...s, [key]: on } : s));
    void privacySet(key, on)
      .then(setState)
      .catch(() => setState((s) => (s ? { ...s, [key]: !on } : s)));
  };

  return (
    <section ref={ref} className="mt-6 scroll-mt-4" aria-labelledby="privacy-card-title">
      <h2 id="privacy-card-title" className="mb-1.5 px-1 text-[11px] font-medium text-vb-silver-faint">
        Обновления и отчёты
      </h2>
      <div className="surface-card divide-y divide-vb-border/70 overflow-hidden">
        {top}
        <div>
          <button
            type="button"
            aria-expanded={open}
            aria-controls={bodyId}
            onClick={() => setOpen((o) => !o)}
            className="flex w-full items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-white/[0.03] focus-visible:bg-white/[0.04] focus-visible:outline-none"
          >
            <span className="min-w-0 flex-1">
              <span className="block text-[13px] text-vb-fg">{isLinux ? "Отчёты" : "Автообновление и отчёты"}</span>
              <span className={cn("block truncate text-[12px]", loadError ? "text-vb-loss" : "text-vb-silver-faint")}>
                {loadError ? "Не получилось прочитать" : privacySummary(state) || "Загружаю…"}
              </span>
            </span>
            <ChevronDown
              className={cn(
                "h-4 w-4 shrink-0 text-vb-silver-faint transition-transform duration-200",
                reduce && "transition-none",
                open && "rotate-180",
              )}
              aria-hidden
            />
          </button>
          <AnimatePresence initial={false}>
            {open && (
              <motion.div
                id={bodyId}
                key="privacy"
                initial={reduce ? { opacity: 1 } : { height: 0, opacity: 0 }}
                animate={reduce ? { opacity: 1 } : { height: "auto", opacity: 1 }}
                exit={reduce ? { opacity: 0, transition: { duration: 0 } } : { height: 0, opacity: 0 }}
                transition={reduce ? { duration: 0 } : { duration: 0.22, ease: [0.22, 1, 0.36, 1] }}
                className="overflow-hidden"
              >
                <div className="px-4 pb-3">
                  {loadError !== null ? (
                    <div role="alert" className="flex items-center gap-3">
                      <p className="min-w-0 flex-1 text-[12px] leading-snug text-vb-loss">{loadError}</p>
                      <Button variant="secondary" size="sm" onClick={load}>
                        Повторить
                      </Button>
                    </div>
                  ) : state === null ? (
                    <Loader2 className="h-4 w-4 animate-spin text-vb-silver-dim" role="status" aria-label="Загрузка настроек" />
                  ) : (
                    <PrivacySwitches idPrefix="settings" toggleSize="sm" values={state} onChange={change} className="border-t border-vb-border/60 pt-2" />
                  )}
                </div>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
        {footer}
      </div>
    </section>
  );
}
