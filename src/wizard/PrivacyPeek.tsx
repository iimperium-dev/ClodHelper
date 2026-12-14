import { useEffect, useId, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { ChevronUp } from "lucide-react";
import { privacySummary } from "../components/PrivacyCard";
import { PRIVACY_ITEMS } from "../components/PrivacySwitches";
import { cn } from "../lib/cn";
import type { PrivacyKey } from "../lib/types";
import { WizSwitch, mainThread } from "./ui";

const EXPO = [0.16, 1, 0.3, 1] as const;
const QUINT = [0.22, 1, 0.36, 1] as const;

/*
  «Готово»: автообновление, отчёты и статистика спрятаны в одну тихую строку
  в подвале - «Автообновление и отчёты» с шевроном и сводкой ниже
  («обновляется сама, отчёты отправляются» - как в настройках). По нажатию
  над ней растёт лист с тремя переключателями: поверх экрана, ничего не
  сдвигает и не прокручивает. Под листом экран притушен (подвал - нет):
  строки шага не выглядывают из-за его краёв, щелчок по ним закрывает лист.
  Закрывается той же кнопкой, щелчком мимо, Esc и уходом фокуса из листа
  (Tab дальше): фокус не прячется под листом. При открытии фокус - на первый
  переключатель, при закрытии кнопкой или Esc - обратно на кнопку. Значения
  пишутся сразу (onChange), по умолчанию всё включено.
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

  const fade = reduce ? { duration: 0.12 } : { duration: 0.18, ease: QUINT };

  return (
    <div
      ref={root}
      className={cn("relative", className)}
      // Фокус ушёл из листа и кнопки (Tab, Shift+Tab) - лист закрывается, фокус не трогаем.
      onBlur={(e) => {
        const to = e.relatedTarget as Node | null;
        if (open && to && !root.current?.contains(to)) close(false);
      }}
    >
      <AnimatePresence>
        {open && (
          // Притушенный экран под листом: от строки заголовка окна до низа. Лежит под
          // содержимым подвала (z -1 в его слое), поэтому кнопки подвала остаются яркими.
          <motion.div
            key="scrim"
            aria-hidden
            className="fixed inset-x-0 top-9 bottom-0 -z-10 bg-vb-bg/72"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0, transition: reduce ? { duration: 0.12 } : { duration: 0.14, ease: QUINT } }}
            transition={fade}
            onUpdate={mainThread}
            onPointerDown={() => close(false)}
          />
        )}
        {open && (
          <motion.div
            ref={sheet}
            key="sheet"
            id={sheetId}
            role="group"
            aria-label="Автообновление и отчёты"
            initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.96, y: 4 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, transition: reduce ? { duration: 0.12 } : { duration: 0.14, ease: QUINT } }}
            transition={reduce ? fade : { opacity: fade, default: { duration: 0.26, ease: EXPO } }}
            // Затухание - в JS: без кадра со старой прозрачностью в конце.
            onUpdate={mainThread}
            className={cn(
              "absolute bottom-[calc(100%+14px)] left-0 z-10 w-[min(460px,calc(100vw-64px))] origin-bottom-left",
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
                      <span id={`${id}-title`} className="block text-[13px] leading-[18px] text-vb-fg">
                        {i.title}
                      </span>
                      <span id={`${id}-hint`} className="block text-[12px] leading-4 text-vb-silver-faint">
                        {i.denseHint ?? i.hint}
                      </span>
                    </label>
                    {/* Имя - только заголовок, пояснение - отдельно: читалка не повторяет его дважды. */}
                    <WizSwitch
                      size="sm"
                      id={id}
                      labelledBy={`${id}-title`}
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
          "group -ml-2 block rounded-[8px] px-2 py-1.5 text-left",
          "transition-colors duration-[160ms] ease-[cubic-bezier(0.22,1,0.36,1)] hover:bg-vb-surface-2/55",
          open && "bg-vb-surface-2/55",
        )}
      >
        {/* Шеврон - сразу за подписью, в её строке: он про неё, а не про сводку. */}
        <span className="flex items-center gap-1.5 text-[12.5px] leading-[17px] text-vb-silver-dim transition-colors duration-[160ms] group-hover:text-vb-silver">
          Автообновление и отчёты
          <motion.span
            aria-hidden
            className="flex shrink-0 text-vb-silver-faint transition-colors duration-[160ms] group-hover:text-vb-silver-dim"
            initial={false}
            animate={{ rotate: open ? 180 : 0 }}
            transition={reduce ? { duration: 0 } : { duration: 0.26, ease: EXPO }}
          >
            <ChevronUp className="h-3.5 w-3.5" />
          </motion.span>
        </span>
        <span id={sumId} className="block truncate text-[12px] leading-4 text-vb-silver-faint">
          {privacySummary(values)}
        </span>
      </button>
    </div>
  );
}
