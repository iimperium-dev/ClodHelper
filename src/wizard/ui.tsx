import { forwardRef, type ButtonHTMLAttributes, type CSSProperties, type ReactNode } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { ArrowLeft } from "lucide-react";
import { CountryFlag } from "../components/CountryFlag";
import { cn } from "../lib/cn";

/*
  Детали мастера («Calm precision»). Свои, а не общие Button и Toggle: у мастера
  другой размер и главная кнопка без свечения, а остальная программа должна
  остаться как есть. Цвета - только токены index.css.
*/

/** Часть шага, которая входит по очереди: задержка от начала смены шага. */
export function rise(delayMs: number, style?: CSSProperties) {
  return { className: "wz-in", style: { "--wz-d": `${delayMs}ms`, ...style } as CSSProperties };
}

/** Блоки тела шага: с 110 мс через 28 мс (заголовок - 30 мс, подзаголовок - 70 мс). */
export const blockDelay = (i: number) => 110 + 28 * i;

/*
  Пустой onUpdate у motion-элемента: framer считает его анимацию в JS, а не
  через WAAPI. Иначе в конце одиночного затухания (когда других анимаций нет,
  например при «Уменьшить движение») браузер успевает нарисовать один кадр со
  старой прозрачностью - элемент мигает.
*/
export const mainThread = () => {};

type Variant = "primary" | "ghost" | "secondary" | "quiet";

interface BtnProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: "md" | "sm";
  /** Недоступна, но фокус остаётся на ней (aria-disabled): нажатие ничего не делает. */
  soft?: boolean;
}

/*
  Кнопка мастера. Главная - изумрудная без свечения: объём даёт только верхний
  блик и тень в 1-2 px. Нажатие - scale(.97) за 120 мс, наведение меняет только
  цвет и фон. Неактивная главная - спокойная серая. soft - недоступна, но не
  disabled: кнопка, на которой стоит фокус, его не теряет (идёт проверка).
*/
export const WizButton = forwardRef<HTMLButtonElement, BtnProps>(function WizButton(
  { variant = "primary", size = "md", soft, className, children, type = "button", onClick, ...rest },
  ref,
) {
  const off = !!rest.disabled || !!soft;
  return (
    <button
      ref={ref}
      type={type}
      {...rest}
      aria-disabled={soft ? true : rest["aria-disabled"]}
      onClick={soft ? (e) => e.preventDefault() : onClick}
      className={cn(
        "inline-flex shrink-0 items-center justify-center font-medium tracking-[-0.005em] whitespace-nowrap select-none",
        "transition-[transform,background-color,color,box-shadow,opacity] duration-[160ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
        off ? "cursor-default" : "active:scale-[0.97] active:duration-[120ms]",
        size === "md" ? "h-[38px] gap-2 rounded-[9px] px-4 text-[14px]" : "h-7 gap-1.5 rounded-[7px] px-2.5 text-[12.5px]",
        variant === "primary" &&
          (off
            ? "bg-vb-surface-2 text-vb-silver-faint shadow-[inset_0_0_0_1px_var(--color-vb-border)]"
            : "bg-vb-emerald text-[oklch(17%_0.03_158)] shadow-[inset_0_1px_0_oklch(100%_0_0/0.2),0_1px_2px_oklch(0%_0_0/0.35)] hover:bg-vb-emerald-bright"),
        variant === "ghost" && (off ? "text-vb-silver-dim opacity-45" : "text-vb-silver-dim hover:bg-vb-surface-2/60 hover:text-vb-silver"),
        variant === "secondary" &&
          cn(
            "bg-vb-surface-2 text-vb-silver shadow-[inset_0_0_0_1px_var(--color-vb-border)]",
            off ? "opacity-45" : "hover:shadow-[inset_0_0_0_1px_var(--color-vb-border-strong)]",
          ),
        // Тихая: текстовая кнопка без подложки (в подвале, «Закрепить значок»).
        variant === "quiet" && (off ? "text-vb-silver-dim opacity-45" : "text-vb-silver-dim hover:bg-vb-surface-2/55 hover:text-vb-silver"),
        className,
      )}
    >
      {children}
    </button>
  );
});

/*
  Галочка мастера вместо системного флажка: 16 px, радиус 5. Выключена -
  тонкая рамка vb-border-strong, включена - изумрудная с тёмной галочкой.
  Цвет меняется за 160 мс. Подпись и пояснение - через aria.
*/
export function WizCheck({ checked, className }: { checked: boolean; className?: string }) {
  return (
    <span
      aria-hidden
      className={cn(
        "flex h-4 w-4 shrink-0 items-center justify-center rounded-[5px]",
        "transition-[background-color,box-shadow] duration-[160ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
        checked ? "bg-vb-emerald shadow-none" : "bg-transparent shadow-[inset_0_0_0_1px_var(--color-vb-border-strong)]",
        className,
      )}
    >
      <svg viewBox="0 0 16 16" width="12" height="12" className={cn("transition-opacity duration-[160ms]", checked ? "opacity-100" : "opacity-0")}>
        <path d="M3.5 8.5 6.5 11.5 12.5 5" fill="none" stroke="oklch(17% 0.03 158)" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </span>
  );
}

/*
  Кольцо «идёт работа»: дорожка vb-border-strong и серебряная дуга. Крутится
  CSS (animate-spin - в списке паузы .ui-asleep), при «Уменьшить движение»
  стоит на месте, текст рядом остаётся.
*/
export function Spinner({ size = 14, className, label }: { size?: number; className?: string; label?: string }) {
  return (
    <svg
      viewBox="0 0 16 16"
      width={size}
      height={size}
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      className={cn("shrink-0 animate-spin [animation-duration:0.9s]", className)}
    >
      <circle cx="8" cy="8" r="6.25" fill="none" stroke="var(--color-vb-border-strong)" strokeWidth="1.5" />
      <path d="M8 1.75a6.25 6.25 0 0 1 6.25 6.25" fill="none" stroke="var(--color-vb-silver)" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  );
}

/** Галочка, которая рисуется сама (stroke-dashoffset). delay - когда начать. */
export function DrawCheck({ size = 16, delay = 0, className }: { size?: number; delay?: number; className?: string }) {
  return (
    <svg viewBox="0 0 24 24" width={size} height={size} aria-hidden className={cn("shrink-0 text-vb-emerald", className)}>
      <path
        d="M20 6 9 17l-5-5"
        pathLength={1}
        className="wz-draw"
        style={{ "--wz-d": `${delay}ms` } as CSSProperties}
        fill="none"
        stroke="currentColor"
        strokeWidth="2.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/** Число моно с ровными цифрами, единица - обычным шрифтом через пробел. */
export function Measure({ value, unit, className }: { value: ReactNode; unit: string; className?: string }) {
  return (
    <span className={cn("whitespace-nowrap", className)}>
      <span className="tnum font-mono text-[11.5px] text-vb-silver-dim">{value}</span>{" "}
      <span className="text-[12px] text-vb-silver-faint">{unit}</span>
    </span>
  );
}

export interface ChipGeo {
  country_code: string | null;
  country_name: string | null;
  latency_ms: number | null;
}

/** Что показывает фишка прокси: страна и задержка. IP - никогда. */
export function chipOf(geo: { country_code?: string | null; country_name?: string | null; latency_ms?: number | null } | null): ChipGeo | null {
  if (!geo) return null;
  const chip = { country_code: geo.country_code ?? null, country_name: geo.country_name ?? null, latency_ms: geo.latency_ms ?? null };
  return chip.country_code || chip.latency_ms != null ? chip : null;
}

/*
  Фишка прокси: флаг, страна и задержка. Одна и та же на строке итога шага 1
  и в строке шага 2-3 (layoutId): по «Дальше» она перелетает наверх и дальше
  стоит на месте - доказательство, что прокси работает.
*/
export const ProxyChip = forwardRef<HTMLSpanElement, { chip: ChipGeo; name: string | null; layoutId?: string; enter?: "appear" | "fade" | "none" }>(
  function ProxyChip({ chip, name, layoutId, enter = "none" }, ref) {
    const reduce = useReducedMotion();
    const initial =
      enter === "appear" && !reduce
        ? { opacity: 0, x: -6, scale: 0.97 }
        : enter === "fade" || (enter === "appear" && reduce)
          ? { opacity: 0 }
          : false;
    return (
      <motion.span
        ref={ref}
        layoutId={reduce ? undefined : layoutId}
        // Без зависимости framer меряет фишку на каждой перерисовке и обрывает
        // перелёт, если мастер перерисовался в первые кадры (так и бывает).
        layoutDependency={`${chip.country_code ?? ""}|${chip.latency_ms ?? ""}`}
        initial={initial}
        animate={{ opacity: 1, x: 0, scale: 1 }}
        // «Уменьшить движение»: остаётся только затухание - считаем его в JS, без мигания в конце.
        onUpdate={reduce ? mainThread : undefined}
        transition={{
          layout: { type: "spring", bounce: 0, duration: 0.62 },
          default: reduce ? { duration: 0.16 } : { duration: 0.3, delay: enter === "appear" ? 0.09 : 0, ease: [0.16, 1, 0.3, 1] },
        }}
        className="inline-flex h-[26px] shrink-0 items-center gap-2 rounded-[7px] border border-vb-border bg-vb-surface/72 px-2.5 text-[12px] text-vb-silver"
      >
        {chip.country_code && (
          <span className="flex items-center gap-1.5 [&_img]:!h-[11px] [&_img]:!w-[15px]">
            {/* Флаг - картинка к названию страны: читалка слышит только «Финляндия». */}
            <span aria-hidden className="flex">
              <CountryFlag code={chip.country_code} />
            </span>
            {name}
          </span>
        )}
        {chip.country_code && chip.latency_ms != null && <span aria-hidden className="h-2.5 w-px bg-vb-border-strong" />}
        {chip.latency_ms != null && <Measure value={chip.latency_ms} unit="мс" />}
      </motion.span>
    );
  },
);

/*
  Переключатель мастера: 34x20 (в листе приватности 30x18). Ручка едет
  пружиной без отскока, дорожка меняет цвет за 200 мс. Нажатие: весь
  контрол .97, ручка вытягивается в сторону хода.
*/
export function WizSwitch({
  checked,
  onChange,
  disabled,
  label,
  labelledBy,
  id,
  describedBy,
  size = "md",
}: {
  checked: boolean;
  onChange: (on: boolean) => void;
  disabled?: boolean;
  label?: string;
  /** id подписи: имя переключателя - только она, пояснение - через describedBy. */
  labelledBy?: string;
  id?: string;
  describedBy?: string;
  size?: "md" | "sm";
}) {
  const reduce = useReducedMotion();
  const w = size === "md" ? 34 : 30;
  const h = size === "md" ? 20 : 18;
  const k = size === "md" ? 16 : 14;
  const travel = w - k - 4;
  return (
    <button
      type="button"
      role="switch"
      id={id}
      aria-checked={checked}
      aria-label={label}
      aria-labelledby={labelledBy}
      aria-describedby={describedBy}
      disabled={disabled}
      onClick={() => !disabled && onChange(!checked)}
      style={{ width: w, height: h }}
      className={cn(
        "group/sw relative inline-flex shrink-0 items-center rounded-full p-0.5",
        "transition-[background-color,transform,opacity] duration-200 ease-[cubic-bezier(0.22,1,0.36,1)]",
        "active:scale-[0.97] active:duration-[120ms] disabled:cursor-default disabled:opacity-40 disabled:active:scale-100",
        checked ? "bg-vb-emerald" : "bg-vb-border-strong",
      )}
    >
      <motion.span
        className="block"
        style={{ width: k, height: k }}
        initial={false}
        animate={{ x: checked ? travel : 0 }}
        transition={reduce ? { duration: 0 } : { type: "spring", bounce: 0, duration: 0.42 }}
      >
        <span
          className={cn(
            "block h-full w-full rounded-full shadow-[0_1px_2px_oklch(0%_0_0/0.35)]",
            "transition-[transform,background-color] duration-[160ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
            checked ? "origin-right bg-vb-fg" : "origin-left bg-vb-silver",
            !disabled && "group-active/sw:scale-x-[1.25]",
          )}
        />
      </motion.span>
    </button>
  );
}

/** Неразрывный пробел перед « - »: строка не начнётся с дефиса. */
export const keepDash = (s: string) => s.replace(/ - /g, " - ");

/** «Назад» и «Другой прокси»: тихая кнопка подвала со стрелкой. */
export function BackLink({ onClick, disabled, children }: { onClick: () => void; disabled?: boolean; children: ReactNode }) {
  return (
    <WizButton variant="quiet" size="sm" onClick={onClick} disabled={disabled} className="-ml-2.5 shrink-0 px-2.5 text-[13px]">
      <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
      {children}
    </WizButton>
  );
}
