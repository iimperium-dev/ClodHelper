import { useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Box, Minus, Settings } from "lucide-react";
import { cn } from "../lib/cn";
import type { RowStatus } from "./AppRow";

/**
 * Иконки нет (не извлеклась из программы): тихая плитка того же размера,
 * скруглённая и с тенью, как настоящие иконки, с нейтральным знаком. Не буква
 * имени и не знак из бокового меню. Одна для всех экранов (ProgramIcon тоже).
 */
export function NoIcon({ size, dim, className }: { size: number; dim?: boolean; className?: string }) {
  return (
    <span
      aria-hidden
      data-no-icon
      style={{ width: size, height: size }}
      className={cn(
        "inline-flex shrink-0 items-center justify-center rounded-[24%] bg-vb-surface-2 text-vb-silver-faint",
        "shadow-[0_1px_1.5px_rgba(0,0,0,0.45),inset_0_0_0_0.5px_rgba(255,255,255,0.08)]",
        dim && "opacity-50",
        className,
      )}
    >
      <Box style={{ width: size * 0.5, height: size * 0.5 }} strokeWidth={1.6} />
    </span>
  );
}

/** Иконка приложения: настоящая иконка программы, иначе - спокойный знак (NoIcon). */
export function AppIcon({
  icon,
  size = 32,
  dim,
}: {
  /** Имя программы (иконка без подписи - имя рядом в строке). */
  name: string;
  icon?: string;
  size?: number;
  dim?: boolean;
}) {
  if (icon) {
    return (
      <img
        src={icon}
        alt=""
        draggable={false}
        style={{ width: size, height: size }}
        className={cn("shrink-0 select-none", dim && "opacity-50 saturate-50")}
      />
    );
  }
  return <NoIcon size={size} dim={dim} />;
}

/**
 * Иконка с «выезжающей шестерёнкой»: при наведении на приложение снизу на
 * логотип выезжает (с поворотом) половинка кружка-шестерёнки - клик по ней
 * открывает настройки приложения.
 */
export function IconWithGear({
  show,
  size,
  onSettings,
  name,
  children,
}: {
  show: boolean;
  size: number;
  /** Для подписи кнопки: «Настройки - Telegram». */
  name: string;
  onSettings?: () => void;
  children: React.ReactNode;
}) {
  // Крупнее, чем раньше (была 42% иконки - терялась); появляется коротко и
  // ровно, без пружины и вращения - те дёргали кнопку.
  const g = Math.round(Math.max(20, size * 0.56));
  return (
    <div className="relative shrink-0" style={{ width: size, height: size }}>
      {children}
      <AnimatePresence>
        {show && onSettings && (
          <motion.button
            type="button"
            initial={{ opacity: 0, y: 6, scale: 0.85 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 4, scale: 0.9 }}
            transition={{ duration: 0.16, ease: [0.22, 1, 0.36, 1] }}
            onPointerDown={(e) => e.stopPropagation()}
            onPointerUp={(e) => e.stopPropagation()}
            onClick={(e) => {
              e.stopPropagation();
              onSettings();
            }}
            aria-label={`Настройки - ${name}`}
            title="Настройки"
            style={{ width: g, height: g, left: (size - g) / 2, bottom: -g / 2 }}
            className="group/gear absolute z-10 flex items-center justify-center rounded-full border border-vb-border-strong bg-vb-surface text-vb-fg shadow-[0_4px_10px_rgba(0,0,0,0.45)] transition-colors hover:border-vb-emerald/70 hover:bg-vb-emerald/15 hover:text-vb-emerald"
          >
            <Settings
              style={{ width: g * 0.62, height: g * 0.62 }}
              strokeWidth={2}
              className="transition-transform duration-300 group-hover/gear:rotate-45"
            />
          </motion.button>
        )}
      </AnimatePresence>
    </div>
  );
}

interface Props {
  /** Для перехода «к этому приложению» из других экранов. */
  appId?: string;
  name: string;
  icon?: string;
  installed: boolean;
  status: RowStatus | null;
  editing: boolean;
  onRemove: () => void;
  onSettings?: () => void;
}

/*
  Плитка для вида «Сетка» - как иконка на домашнем экране iOS: крупная
  иконка, подпись, точка статуса в углу. В режиме упорядочивания - «−»
  для удаления из списка (покачивание задаёт обёртка).
*/
export function AppTile({ appId, name, icon, installed, status, editing, onRemove, onSettings }: Props) {
  const [hover, setHover] = useState(false);
  const dot =
    !installed || !status || status.tone === "muted"
      ? null
      : status.tone === "ok"
        ? "bg-vb-emerald"
        : "bg-vb-warn";
  return (
    <div
      data-app-id={appId}
      className="flex w-[84px] flex-col items-center gap-1.5 rounded-xl pt-2"
      title={status ? [status.text, status.note].filter(Boolean).join(". ") : undefined}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
    >
      <div className="relative">
        <IconWithGear show={hover && !editing} size={52} onSettings={onSettings} name={name}>
          <AppIcon name={name} icon={icon} size={52} dim={!installed} />
        </IconWithGear>
        {dot && !editing && (
          <span
            className={cn(
              "absolute -bottom-0.5 -right-0.5 h-3 w-3 rounded-full border-2 border-vb-bg",
              dot,
            )}
          />
        )}
        {editing && (
          <motion.button
            type="button"
            initial={{ scale: 0 }}
            animate={{ scale: 1 }}
            exit={{ scale: 0 }}
            transition={{ type: "spring", bounce: 0.4, duration: 0.3 }}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={(e) => {
              e.stopPropagation();
              onRemove();
            }}
            aria-label={`Убрать ${name}`}
            className="absolute -left-1.5 -top-1.5 flex h-5 w-5 items-center justify-center rounded-full bg-vb-silver-dim text-vb-bg shadow"
          >
            <Minus className="h-3 w-3" strokeWidth={3} />
          </motion.button>
        )}
      </div>
      <span
        className={cn(
          "w-full truncate text-center text-[11px] leading-tight",
          installed ? "text-vb-silver" : "text-vb-silver-faint",
        )}
      >
        {name}
      </span>
    </div>
  );
}
