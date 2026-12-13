import { useStatus } from "../lib/status";
import { cn } from "../lib/cn";
import { useReducedMotion } from "framer-motion";
import { useUiActive } from "../lib/uiLive";
import { WarnPulse } from "./StatusOrb";
import { useWinter } from "../lib/season";

interface Props {
  size?: number;
  /** Живая статус-точка в углу (как у иконки в трее). */
  withStatus?: boolean;
  className?: string;
}

/*
  Фирменный знак - C-монограмма из иконки приложения (изумрудная дуга с
  узлом-точкой на тёмной плитке), в SVG чтобы был чёткий на любом размере.
  Со статус-бейджем в углу: зелёный/жёлтый/красный - то же состояние, что
  у иконки в трее. Используется в titlebar и сайдбаре.
*/
export function BrandMark({ size = 32, withStatus = true, className }: Props) {
  const { orb, orbPulse, pause } = useStatus();
  // Намеренная пауза - бейдж приглушённый, не красный.
  const st = pause.paused ? "paused" : orb;
  const reduce = useReducedMotion();
  const active = useUiActive();
  const winter = useWinter();
  const dotColor =
    st === "ok"
      ? "bg-vb-emerald"
      : st === "warn"
        ? "bg-vb-warn"
        : st === "down"
          ? "bg-vb-loss"
          : "bg-vb-silver-faint";

  return (
    <span
      className={cn("relative inline-flex shrink-0", className)}
      style={{ width: size, height: size }}
      aria-hidden
    >
      <svg viewBox="0 0 32 32" width={size} height={size}>
        <rect width="32" height="32" rx="7.5" fill="oklch(21% 0.012 160)" />
        <rect
          x="0.5"
          y="0.5"
          width="31"
          height="31"
          rx="7"
          fill="none"
          stroke="oklch(100% 0 0 / 0.06)"
        />
        {/* C-дуга: разрыв справа, в разрыве - узел-точка */}
        <path
          d="M 23.09 21.54 A 9 9 0 1 1 23.09 10.46"
          fill="none"
          stroke="var(--color-vb-emerald)"
          strokeWidth="3.1"
          strokeLinecap="round"
        />
        <circle cx="25.2" cy="16" r="2.3" fill="var(--color-vb-emerald-bright)" />
        {/* Зимой - снежная шапка на плитке, с наплывами на краю. */}
        {winter && (
          <g data-testid="brand-snowcap">
            <defs>
              <linearGradient id="brand-snow" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0" stopColor="oklch(99% 0.004 240)" />
                <stop offset="1" stopColor="oklch(88% 0.03 235)" />
              </linearGradient>
            </defs>
            <path
              d="M0.6 7.4 Q0.6 0.6 7.5 0.6 H24.5 Q31.4 0.6 31.4 7.4 Q30.2 8.6 28.8 7.6 Q27.5 6.7 26.3 8 Q25 9.6 23.6 8.3 Q22.4 7.1 20.9 7.7 Q19.4 8.3 18.1 7.3 Q16.5 6.2 14.9 7.5 Q13.4 8.8 12 7.7 Q10.6 6.7 9.2 8 Q7.8 9.4 6.5 8 Q5.3 6.8 3.9 7.8 Q2.2 8.9 0.6 7.4 Z"
              fill="url(#brand-snow)"
            />
            <circle cx="6.5" cy="9.3" r="0.9" fill="oklch(92% 0.02 235)" />
            <circle cx="23.6" cy="9.6" r="0.8" fill="oklch(92% 0.02 235)" />
          </g>
        )}
      </svg>
      {withStatus && (
        <span
          className={cn("absolute overflow-hidden rounded-full border-2 border-vb-bg", dotColor)}
          style={{
            width: Math.max(8, size * 0.34),
            height: Math.max(8, size * 0.34),
            right: -size * 0.07,
            bottom: -size * 0.07,
          }}
        >
          <WarnPulse on={st === "ok" && !!orbPulse} period={orbPulse ?? 10} reduce={!!reduce || !active} />
        </span>
      )}
    </span>
  );
}
