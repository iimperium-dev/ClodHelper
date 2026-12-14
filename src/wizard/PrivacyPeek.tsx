import { useEffect, useId, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { ChevronUp } from "lucide-react";
import { privacySummary } from "../components/PrivacyCard";
import { PRIVACY_ITEMS } from "../components/PrivacySwitches";
import { cn } from "../lib/cn";
import type { PrivacyKey } from "../lib/types";
import { WizSwitch } from "./ui";

const EXPO = [0.16, 1, 0.3, 1] as const;
const QUINT = [0.22, 1, 0.36, 1] as const;

/*
  «Готово»: автообновление, отчёты и статистика спрятаны в одну тихую строку
  «Автообновление и отчёты» со сводкой ниже («обновляется сама, отчёты
  отправляются» - как в настройках). По нажатию над ней растёт лист с тремя
  переключателями: поверх экрана, ничего не сдвигает и не прокручивает.
  Закрывается той же кнопкой, щелчком мимо и Esc. При открытии фокус - на
  первый переключатель, при закрытии - обратно на кнопку. Значения пишутся
  сразу (onChange), по умолчанию всё включено.
*/
export function PrivacyPeek({
  values,
  onChange,
  className,
}: {
  values: Record<PrivacyKey, boolean>;
  onChange: (key: PrivacyKey, on: boolean) => void;
  className?: string;
}) {
  const reduce = useReducedMotion();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement | null>(null);
  const trigger = useRef<HTMLButtonElement | null>(null);
  const sheet = useRef<HTMLDivElement | null>(null);
  const uid = useId();
  const sheetId = `wizard-privacy-sheet${uid.replace(/:/g, "")}`;
  const sumId = `${sheetId}-sum`;

  const close = (focus = true) => {
    setOpen(false);
    if (focus) trigger.current?.focus({ preventScroll: true });
  };

  // Щелчок мимо и Esc закрывают лист.
  useEffect(() => {
    if (!open) return;
    const down = (e: PointerEvent) => {
      if (root.current && !root.current.contains(e.target as Node)) close(false);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        close();
      }
    };
    document.addEventListener("pointerdown", down, true);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", down, true);
      document.removeEventListener("keydown", key);
    };
  }, [open]);

  // Открыли - фокус на первый переключатель.
  useEffect(() => {
    if (open) sheet.current?.querySelector<HTMLButtonElement>('[role="switch"]')?.focus({ preventScroll: true });
  }, [open]);

  return (
    <div ref={root} className={cn("relative", className)}>
      <AnimatePresence>
        {open && (
          <motion.div
            ref={sheet}
            key="sheet"
            id={sheetId}
            role="group"
            aria-label="Автообновление и отчёты"
            initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.96, y: 4 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, transition: { duration: 0.14, ease: QUINT } }}
            transition={
              reduce
                ? { duration: 0.12 }
                : { opacity: { duration: 0.18, ease: QUINT }, default: { duration: 0.26, ease: EXPO } }
            }
            className={cn(
              "absolute bottom-[calc(100%+14px)] left-0 z-10 w-[min(540px,calc(100vw-64px))] origin-bottom-left",
              "rounded-[12px] bg-vb-surface-2 px-4 py-1.5",
              "shadow-[inset_0_0_0_1px_var(--color-vb-border-strong),0_12px_32px_-8px_oklch(0%_0_0/0.55),0_2px_6px_oklch(0%_0_0/0.3)]",
            )}
          >
            <ul>
              {PRIVACY_ITEMS.map((i, n) => {
                const id = `wizard-${i.key}`;
                return (
                  <li
                    key={i.key}
                    className={cn("flex items-center gap-4 py-2.5", n > 0 && "border-t border-vb-border/70")}
                  >
                    <label htmlFor={id} className="min-w-0 flex-1 cursor-pointer">
                      <span className="block text-[13px] leading-[18px] text-vb-fg">{i.title}</span>
                      <span id={`${id}-hint`} className="block text-[12px] leading-4 text-vb-silver-faint">
                        {i.denseHint ?? i.hint}
                      </span>
                    </label>
                    <WizSwitch
                      size="sm"
                      id={id}
                      describedBy={`${id}-hint`}
                      checked={values[i.key]}
                      onChange={(on) => onChange(i.key, on)}
                    />
                  </li>
                );
              })}
            </ul>
          </motion.div>
        )}
      </AnimatePresence>
      <button
        ref={trigger}
        type="button"
        aria-label="Автообновление и отчёты"
        aria-describedby={sumId}
        aria-expanded={open}
        aria-controls={open ? sheetId : undefined}
        onClick={() => (open ? close() : setOpen(true))}
        className={cn(
          "group -ml-2 flex items-center gap-2.5 rounded-[8px] px-2 py-1.5 text-left",
          "transition-colors duration-[160ms] ease-[cubic-bezier(0.22,1,0.36,1)] hover:bg-vb-surface-2/55",
          open && "bg-vb-surface-2/55",
        )}
      >
        <span className="min-w-0">
          <span className="block text-[12.5px] leading-[17px] text-vb-silver-dim transition-colors duration-[160ms] group-hover:text-vb-silver">
            Автообновление и отчёты
          </span>
          <span id={sumId} className="block truncate text-[12px] leading-4 text-vb-silver-faint">
            {privacySummary(values)}
          </span>
        </span>
        <motion.span
          aria-hidden
          className="flex shrink-0 text-vb-silver-faint"
          initial={false}
          animate={{ rotate: open ? 180 : 0 }}
          transition={reduce ? { duration: 0 } : { duration: 0.26, ease: EXPO }}
        >
          <ChevronUp className="h-3.5 w-3.5" />
        </motion.span>
      </button>
    </div>
  );
}
