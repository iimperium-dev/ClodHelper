import { useEffect, useRef, useState, type ReactNode } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { AlertTriangle } from "lucide-react";
import type { WizardStep } from "../lib/types";
import { cn } from "../lib/cn";
import { countryName } from "../lib/shopClaim";
import { ProxyChip, rise, type ChipGeo } from "../wizard/ui";

const LABELS: Record<WizardStep, string> = {
  proxy: "Прокси",
  apps: "Программы",
  done: "Готово",
};

const STEP_IDS: WizardStep[] = ["proxy", "apps", "done"];

/** Общий layoutId фишки прокси: строка итога шага 1 и строка шага. */
export const CHIP_LAYOUT_ID = "wizard-proxy-chip";

interface Props {
  step: WizardStep;
  /** Страна и задержка прокси с первого шага: фишка справа в строке шага (шаги 2-3). */
  chip?: ChipGeo | null;
  children: ReactNode;
}

/*
  Каркас мастера первого запуска («Calm precision»).
  - Одна колонка по центру: min(540px, 100% - 64px), текст слева. Заголовок
    шага на одной высоте на всех трёх шагах - якорь смены шага.
  - Строка шага: тонкая рейка 64x2 и «Шаг N из 3» слева, фишка прокси справа
    (шаги 2-3). Фишка живёт здесь, вне анимации шага: по «Дальше» она
    перелетает сюда из строки итога (layoutId) и дальше не двигается.
  - Смена шага: старый снимается сразу (не framer AnimatePresence: в App.tsx
    описано, как он изредка оставлял экран в opacity 0). Части нового входят
    по очереди CSS-анимацией .wz-in (index.css), со стороны движения:
    вперёд - снизу, назад - сверху. Reduced motion - без движения. Подвал
    не анимируется: только что нажатая кнопка не гаснет и не мигает.
  - С шага прокси вперёд фишка перелетает в строку шага. Пока она идёт
    сквозь полосу заголовка, новый шаг ждёт (--wz-shift): фишка не
    пересекает проявляющийся заголовок.
  - После смены шага фокус - на заголовок шага (tabIndex -1): читалка
    экрана объявляет новый шаг, Tab идёт с начала шага.
  - Кнопки шага - в <WizardFooter>: прилипают к низу прокрутки, на маленьком
    окне всегда видны. Подвал сплошной: строки под ним не просвечивают. Ниже
    края есть ещё строки - над подвалом мягкое затухание (data-more у main).
*/

/** Сколько новый шаг ждёт перелёта фишки, и когда это ожидание снять (для строк, пришедших позже). */
const FLIGHT_SHIFT_MS = 240;
const FLIGHT_HOLD_MS = 1100;

export function WizardShell({ step, chip, children }: Props) {
  const idx = STEP_IDS.indexOf(step);
  const prev = useRef(idx);
  const dir = idx >= prev.current ? 1 : -1;
  // С шага прокси вперёд фишка перелетает (layoutId) - без своего появления.
  const cameFrom = useRef<WizardStep>(step);
  const fromProxy = cameFrom.current === "proxy" && step !== "proxy";
  const mainRef = useRef<HTMLElement>(null);
  const stepRef = useRef<HTMLDivElement>(null);
  const more = useMoreBelow(mainRef);
  const reduce = useReducedMotion();

  const showChip = step !== "proxy" && !!chip;
  // Ожидание перелёта считаем один раз на смену шага: перерисовки шага его не меняют.
  const flight = useRef<{ step: WizardStep; shift: number }>({ step, shift: 0 });
  if (flight.current.step !== step) {
    flight.current = { step, shift: fromProxy && showChip && !reduce ? FLIGHT_SHIFT_MS : 0 };
  }
  const shift = flight.current.shift;

  useEffect(() => {
    prev.current = idx;
    cameFrom.current = step;
    const main = mainRef.current;
    if (!main) return;
    main.scrollTop = 0;
    // Шаг сам поставил фокус (autoFocus поля или главной кнопки) - не трогаем.
    if (main.contains(document.activeElement)) return;
    main.querySelector<HTMLElement>("[data-wizard-title]")?.focus({ preventScroll: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [idx]);

  // Шаг вошёл - ожидание перелёта снимаем: строки, что придут позже, не ждут лишнего.
  useEffect(() => {
    if (!flight.current.shift) return;
    const t = window.setTimeout(() => {
      flight.current.shift = 0;
      stepRef.current?.style.setProperty("--wz-shift", "0ms");
    }, FLIGHT_HOLD_MS);
    return () => window.clearTimeout(t);
  }, [step]);

  return (
    <div className="flex h-full flex-col text-vb-silver">
      <header className="mx-auto mt-[18px] flex h-[26px] w-[min(540px,calc(100%-64px))] shrink-0 items-center justify-between gap-4 max-[639px]:mt-3.5">
        <div className="flex items-center gap-3">
          <Rail idx={idx} reduce={!!reduce} />
          {/* Живая область одна и та же: меняется только текст внутри, читалка объявляет новый шаг. */}
          <span className="tnum text-[12px] text-vb-silver-faint" aria-live="polite">
            <span key={idx} className="wz-dim-in">
              Шаг {idx + 1} из {STEP_IDS.length}
            </span>
          </span>
        </div>
        {showChip && chip && (
          <ProxyChip
            chip={chip}
            name={chip.country_code ? (countryName(chip.country_code) ?? chip.country_name) : null}
            layoutId={CHIP_LAYOUT_ID}
            // «Уменьшить движение»: фишка не летит, а проявляется.
            enter={fromProxy && !reduce ? "none" : "fade"}
          />
        )}
      </header>
      <main
        ref={mainRef}
        data-more={more}
        className="group/main relative flex min-h-0 flex-1 flex-col overflow-y-auto"
      >
        <div
          key={step}
          ref={stepRef}
          className="wizard-enter mx-auto flex w-[min(540px,calc(100%-64px))] flex-1 flex-col"
          style={{ "--wizard-dir": dir, "--wz-shift": `${shift}ms` } as React.CSSProperties}
        >
          {children}
        </div>
      </main>
    </div>
  );
}

/*
  Рейка шагов: три тонких сегмента в полосе 64 px. Текущий длинный (36 px),
  пройденный и будущий короткие (10 px). На «Готово» зазоры смыкаются в одну
  изумрудную линию. Сегменты двигаются transform (x и scaleX), пружина без
  отскока; цвет - переходом. Для читалки - список с именами шагов.
*/
const RAIL_W = 64;
function railLayout(idx: number): { x: number; w: number }[] {
  if (idx >= 2) return [0, 1, 2].map((i) => ({ x: (RAIL_W / 3) * i, w: RAIL_W / 3 }));
  const widths = [0, 1, 2].map((i) => (i === idx ? 36 : 10));
  let x = 0;
  return widths.map((w) => {
    const seg = { x, w };
    x += w + 4;
    return seg;
  });
}

function Rail({ idx, reduce }: { idx: number; reduce: boolean }) {
  const segs = railLayout(idx);
  const finished = idx >= 2;
  return (
    <ol aria-label="Шаги настройки" className="relative h-0.5 shrink-0" style={{ width: RAIL_W }}>
      {STEP_IDS.map((id, i) => {
        const done = i < idx;
        const current = i === idx;
        const { x, w } = segs[i];
        return (
          <li key={id} aria-current={current ? "step" : undefined} className="absolute inset-y-0 left-0">
            <motion.span
              aria-hidden
              className={cn(
                "absolute inset-y-0 left-0 block origin-left",
                "transition-colors duration-[220ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
                finished || current ? "bg-vb-emerald" : done ? "bg-vb-emerald-dim" : "bg-vb-border-strong",
              )}
              style={{ width: RAIL_W }}
              initial={false}
              animate={{ x, scaleX: w / RAIL_W }}
              transition={reduce ? { duration: 0 } : { type: "spring", bounce: 0, duration: 0.42 }}
            />
            <span className="sr-only">
              {LABELS[id]}
              {done ? ", готово" : ""}
            </span>
          </li>
        );
      })}
    </ol>
  );
}

/** Ниже края прокрутки есть ещё что-то: для затухания над подвалом. */
function useMoreBelow(ref: React.RefObject<HTMLElement | null>) {
  const [more, setMore] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const update = () => setMore(el.scrollHeight - el.clientHeight - el.scrollTop > 4);
    update();
    el.addEventListener("scroll", update, { passive: true });
    const ro = new ResizeObserver(update);
    ro.observe(el);
    // Содержимое шага меняет высоту (строки, итог проверки) - следим за ним тоже.
    const mo = new MutationObserver(update);
    mo.observe(el, { childList: true, subtree: true });
    return () => {
      el.removeEventListener("scroll", update);
      ro.disconnect();
      mo.disconnect();
    };
  }, [ref]);
  return more;
}

/** Заголовок шага: получает фокус при смене шага. tone="warn" - со знаком предупреждения. */
export function WizardTitle({ children, sub, tone, id }: { children: ReactNode; sub?: ReactNode; tone?: "warn"; id?: string }) {
  return (
    <div className="mt-[30px] max-[639px]:mt-[22px]">
      <h2
        id={id}
        data-wizard-title
        tabIndex={-1}
        // Заголовок входит почти сразу: между старым и новым шагом нет пустого кадра.
        {...rise(30)}
        className={cn(
          "wz-in flex items-center gap-3 text-[32px] leading-[1.1] font-semibold tracking-[-0.028em] text-vb-fg outline-none",
          "max-[639px]:text-[27px] max-[639px]:tracking-[-0.024em]",
        )}
      >
        {tone === "warn" && <AlertTriangle className="h-[22px] w-[22px] shrink-0 text-vb-warn max-[639px]:h-5 max-[639px]:w-5" strokeWidth={2} aria-hidden />}
        {children}
      </h2>
      {sub && (
        <p id={id ? `${id}-sub` : undefined} {...rise(70)} className="wz-in mt-2 max-w-[62ch] text-[14px] leading-[1.5] text-vb-silver-dim [text-wrap:pretty]">
          {sub}
        </p>
      )}
    </div>
  );
}

/*
  Кнопки шага: прилипают к низу окна, слева - тихое, справа - ghost и одна
  главная. Обе группы прижаты к низу: главная кнопка на всех экранах стоит
  в 22 px от нижнего края, сколько бы строк ни было слева. Одна короткая
  строка слева («Назад») стоит по центру высоты кнопки, две - вровень с её
  низом.
*/
export function WizardFooter({ left, children }: { left?: ReactNode; children?: ReactNode }) {
  return (
    <div className="sticky bottom-0 z-[2] mt-auto flex min-h-[72px] items-end justify-between gap-3 bg-vb-bg pt-3 pb-[22px]">
      <div
        aria-hidden
        className="pointer-events-none absolute inset-x-0 top-0 h-7 -translate-y-full bg-gradient-to-t from-vb-bg to-transparent opacity-0 transition-opacity duration-200 group-data-[more=true]/main:opacity-100"
      />
      <div className="flex min-h-[38px] min-w-0 flex-col items-start justify-center gap-1">{left}</div>
      <div className="flex shrink-0 items-center gap-2">{children}</div>
    </div>
  );
}
