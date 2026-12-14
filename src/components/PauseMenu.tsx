import { useEffect, useRef, type RefObject } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { pauseMenuNote, type CutOff } from "../lib/pauseImpact";

interface Props {
  /** null - без таймера. */
  onPick: (minutes: number | null) => void;
  onClose: () => void;
  /** Кнопка, что открыла меню: её клик меню не «мимо», а закрытие через саму кнопку. Фокус возвращается ей. */
  anchorRef: RefObject<HTMLElement | null>;
  /** Кто без моста останется без связи (Claude, Telegram). */
  cutOff: CutOff;
}

const ITEMS: { label: string; minutes: number | null }[] = [
  { label: "На 15 минут", minutes: 15 },
  { label: "На 1 час", minutes: 60 },
  { label: "Пока не включу", minutes: null },
];

/*
  Меню паузы моста: поповер у кнопки «Остановить мост». Появляется из угла кнопки,
  закрывается Esc, кликом мимо и уходом фокуса. Стрелки и Tab ходят по пунктам.
  Родитель держит position: relative и рисует меню только пока оно открыто
  (AnimatePresence снаружи даёт плавный уход).
*/
export function PauseMenu({ onPick, onClose, anchorRef, cutOff }: Props) {
  const ref = useRef<HTMLDivElement | null>(null);
  const reduced = !!useReducedMotion();

  useEffect(() => {
    ref.current?.querySelector<HTMLButtonElement>("button")?.focus();
    // После закрытия фокус - на кнопку паузы, если его никто не взял (клик по другому полю не трогаем).
    const giveBack = () =>
      window.setTimeout(() => {
        const a = document.activeElement;
        if (!a || a === document.body) anchorRef.current?.focus();
      }, 0);
    const down = (e: MouseEvent) => {
      const t = e.target as Node;
      if (ref.current?.contains(t) || anchorRef.current?.contains(t)) return;
      onClose();
      giveBack();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      onClose();
      anchorRef.current?.focus();
    };
    window.addEventListener("mousedown", down);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("mousedown", down);
      window.removeEventListener("keydown", key);
    };
  }, [onClose, anchorRef]);

  const move = (e: React.KeyboardEvent, dir: 1 | -1) => {
    e.preventDefault();
    const btns = Array.from(ref.current?.querySelectorAll<HTMLButtonElement>("button") ?? []);
    const i = btns.indexOf(document.activeElement as HTMLButtonElement);
    btns[(i + dir + btns.length) % btns.length]?.focus();
  };

  return (
    <motion.div
      ref={ref}
      role="menu"
      aria-label="Пауза моста"
      initial={reduced ? { opacity: 0 } : { opacity: 0, scale: 0.92 }}
      animate={reduced ? { opacity: 1 } : { opacity: 1, scale: 1 }}
      exit={reduced ? { opacity: 0, transition: { duration: 0.1 } } : { opacity: 0, scale: 0.96, transition: { duration: 0.1 } }}
      transition={{ duration: 0.15, ease: [0.22, 1, 0.36, 1] }}
      style={{ transformOrigin: "top right" }}
      onKeyDown={(e) => {
        if (e.key === "ArrowDown") move(e, 1);
        else if (e.key === "ArrowUp") move(e, -1);
      }}
      onBlur={(e) => {
        const to = e.relatedTarget as Node | null;
        if (to && !e.currentTarget.contains(to) && !anchorRef.current?.contains(to)) onClose();
      }}
      className="absolute right-0 top-full z-40 mt-1 w-[220px] rounded-xl border border-vb-border bg-vb-surface/95 p-1 shadow-[0_12px_32px_rgba(0,0,0,0.55)] backdrop-blur-xl"
    >
      <div className="px-2.5 pb-1 pt-1.5 text-[11px] leading-snug text-vb-silver-faint">{pauseMenuNote(cutOff)}</div>
      {ITEMS.map((it) => (
        <button
          key={it.label}
          type="button"
          role="menuitem"
          onClick={() => onPick(it.minutes)}
          className="flex w-full items-center rounded-md px-2.5 py-1.5 text-left text-[13px] text-vb-silver transition-[color,background-color,transform] active:scale-[0.98] hover:bg-vb-emerald/15 hover:text-vb-fg focus-visible:bg-vb-emerald/15 focus-visible:text-vb-fg focus-visible:outline-none"
        >
          {it.label}
        </button>
      ))}
    </motion.div>
  );
}
