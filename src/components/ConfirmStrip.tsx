import { useEffect, useId, useRef, type ReactNode, type RefObject } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { Loader2 } from "lucide-react";
import { Button } from "./Button";
import { cn } from "../lib/cn";

interface Props {
  /** Вопрос: «Убрать Antigravity?», «Удалить прокси 93.1.2.3?». */
  text: string;
  /** Что случится - строкой под вопросом. */
  note?: string | null;
  /** Полное «что случится», когда в строке - сокращённое: в подсказке и для диктора. */
  noteFull?: string | null;
  /** Последствие переносится целиком (окно, ряд кнопок: высоту строки держать
      не нужно). Иначе - одна строка, как у строки до вопроса; полностью - в
      подсказке. Длинное «что будет» - отдельной строкой рядом (detailId). */
  wrap?: boolean;
  /** Подробности вне вопроса (строка под ним): тоже читаются диктором. */
  detailId?: string;
  /** Строка мельче обычной (резерв под прокси): вопрос и последствие на
      ступень меньше, чтобы строка не выросла. */
  compact?: boolean;
  /** Иконка того, о чём спрашиваем (приложение, точка прокси) - приглушается. */
  icon?: ReactNode;
  confirmLabel: string;
  /** Действие ничего не удаляет (перезапуск): спокойная кнопка, не красная. */
  calm?: boolean;
  busy?: boolean;
  /** Кнопка подтверждения недоступна (идёт другое действие). */
  disabled?: boolean;
  /** Действие не вышло - строка ошибки вместо последствия, вопрос остаётся. */
  error?: string | null;
  /** Нажатие внутри этого блока - не «мимо»: рядом с вопросом настройки,
      которые меняют его последствие (очистка данных в «Инструментах»). */
  keepWithin?: RefObject<HTMLElement | null>;
  onConfirm: () => void;
  onCancel: () => void;
  className?: string;
}

/*
  Вопрос целиком в окне, с отступом scroll-my-4 сверху и снизу. Не
  scrollIntoView: вопрос часто стоит в карточке с overflow-hidden (окно
  настроек приложения), и Chrome обрезает отступ по её краю - низ вопроса
  вставал вплотную к краю окна, скругление карточки уходило за него.
  Прокручиваем ближайшую прокручиваемую область сами, как block: "nearest".
*/
function bringIntoView(el: HTMLElement, still: boolean) {
  // overflow-x без overflow-y тоже даёт overflowY: auto - берём только ту
  // область, которой правда есть куда прокручиваться.
  let box = el.parentElement;
  while (box && !(/(auto|scroll)/.test(getComputedStyle(box).overflowY) && box.scrollHeight > box.clientHeight + 1)) {
    box = box.parentElement;
  }
  const behavior: ScrollBehavior = still ? "auto" : "smooth";
  if (!box) {
    el.scrollIntoView({ block: "nearest", behavior });
    return;
  }
  const css = getComputedStyle(el);
  const top = parseFloat(css.scrollMarginTop) || 0;
  const bottom = parseFloat(css.scrollMarginBottom) || 0;
  const r = el.getBoundingClientRect();
  const c = box.getBoundingClientRect();
  let dy = 0;
  if (r.bottom + bottom > c.bottom) dy = r.bottom + bottom - c.bottom;
  // Не влезает целиком - важнее верх (вопрос).
  if (r.top - top - dy < c.top) dy = r.top - top - c.top;
  if (Math.abs(dy) >= 1) box.scrollBy({ top: dy, behavior });
}

/*
  Подтверждение опасного действия - сама строка становится вопросом:
  приглушённая иконка, вопрос, под ним что случится, справа «Отмена» и
  действие. Ничего не выезжает и не перекрывает экран.
  Висит, пока не ответили: клик мимо или Esc - отмена (Esc не закрывает
  окно, в котором вопрос). Фокус - на «Отмена»: Enter по привычке ничего не
  удалит. Ответили - фокус возвращается туда, откуда спросили.
*/
export function ConfirmRow({
  text,
  note,
  noteFull,
  wrap,
  detailId,
  compact,
  icon,
  confirmLabel,
  calm,
  busy,
  disabled,
  error,
  keepWithin,
  onConfirm,
  onCancel,
  className,
}: Props) {
  const ref = useRef<HTMLDivElement>(null);
  // Фокус встаёт на «Отмена»: без описания диктор прочитал бы только
  // «Подтверждение, группа» - вопрос и последствие привязаны к группе.
  const textId = useId();
  const noteId = useId();
  const cancelRef = useRef<HTMLButtonElement>(null);
  const still = !!useReducedMotion();
  const latest = useRef({ busy, onCancel, still, keepWithin });
  latest.current = { busy, onCancel, still, keepWithin };

  useEffect(() => {
    const node = ref.current;
    // Откуда спросили (кнопка «−», корзина, пункт окна) - туда вернём фокус.
    const opener = document.activeElement as HTMLElement | null;
    // Кадр спустя: меню, из которого пришли, успевает закрыться и вернуть фокус.
    const raf = requestAnimationFrame(() => {
      cancelRef.current?.focus({ preventScroll: true });
      if (ref.current) bringIntoView(ref.current, latest.current.still);
    });
    const outside = (e: PointerEvent) => {
      if (latest.current.busy) return;
      if (latest.current.keepWithin?.current?.contains(e.target as Node)) return;
      if (ref.current && !ref.current.contains(e.target as Node)) latest.current.onCancel();
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // Перехват до остальных: Esc снимает только вопрос, не окно под ним.
      e.stopPropagation();
      e.preventDefault();
      if (!latest.current.busy) latest.current.onCancel();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("keydown", esc, true);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("keydown", esc, true);
      const active = document.activeElement;
      const lost = !active || active === document.body || !!node?.contains(active);
      if (!lost || !opener || opener === document.body || !opener.isConnected) return;
      // Строка с кнопкой только что снова стала видимой. При «меньше
      // движения» видимость возвращается коротким переходом - несколько
      // кадров кнопка ещё скрыта, и фокус на неё не встаёт. Тогда пробуем
      // ещё (не дольше ~20 кадров), пока фокус никто другой не забрал.
      let frames = 0;
      const back = () => {
        const now = document.activeElement;
        if ((now && now !== document.body && !node?.contains(now)) || !opener.isConnected) return;
        opener.focus({ preventScroll: true });
        if (document.activeElement !== opener && frames++ < 20) requestAnimationFrame(back);
      };
      back();
    };
  }, []);

  // Последствие часто узнаём уже после вопроса (статус защиты идёт секунду),
  // а с переносом строка от него растёт - и низ вопроса уходит за край окна.
  // Прокручиваем ещё раз, когда оно пришло впервые или появилась ошибка. На
  // каждое изменение - нет: в «Инструментах» оно меняется от переключателей
  // ниже, и страница дёргалась бы назад, пока человек их читает.
  const hadNote = useRef(!!note);
  useEffect(() => {
    const first = !!note && !hadNote.current;
    if (note) hadNote.current = true;
    if (!first && !error) return;
    const raf = requestAnimationFrame(() => ref.current && bringIntoView(ref.current, latest.current.still));
    return () => cancelAnimationFrame(raf);
  }, [note, error]);

  return (
    <motion.div
      ref={ref}
      role="group"
      aria-label="Подтверждение"
      aria-describedby={[textId, noteId, detailId].filter(Boolean).join(" ")}
      aria-busy={busy || undefined}
      data-keep-editing
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: still ? 0 : 0.16, ease: [0.22, 1, 0.36, 1] }}
      // Нажатие в вопросе - не начало перетаскивания строки, в которой он стоит.
      onPointerDown={(e) => e.stopPropagation()}
      className={cn("flex w-full min-w-0 scroll-my-4 items-center gap-3", className)}
    >
      {icon && <span className="flex shrink-0 opacity-40">{icon}</span>}
      <div className="min-w-0 flex-1">
        <div
          id={textId}
          className={cn(
            "font-semibold text-vb-fg",
            compact ? "text-[13px] leading-tight" : "text-[14px] leading-snug",
            wrap ? "break-words" : "truncate",
          )}
          title={wrap ? undefined : text}
        >
          {text}
        </div>
        {error ? (
          <p
            id={noteId}
            role="alert"
            className={cn("mt-px break-words text-vb-loss", compact ? "text-[11px] leading-tight" : "text-[12px] leading-snug")}
          >
            {error}
          </p>
        ) : (
          // Строка есть всегда: пока последствие узнаём, вопрос не скачет.
          <div
            id={noteId}
            className={cn(
              "mt-px break-words text-vb-silver-faint",
              compact ? "text-[11px] leading-tight" : "text-[12px] leading-snug",
              // Одна строка: строка, ставшая вопросом, не растёт.
              !wrap && "truncate",
            )}
            title={(!wrap && (noteFull || note)) || undefined}
          >
            {note && noteFull && noteFull !== note && <span className="sr-only">{noteFull}</span>}
            {note ? (
              <motion.span
                key={note}
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                transition={{ duration: still ? 0 : 0.16 }}
                aria-hidden={noteFull && noteFull !== note ? true : undefined}
              >
                {note}
              </motion.span>
            ) : (
              " "
            )}
          </div>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">
        <Button ref={cancelRef} variant="ghost" size="sm" onClick={onCancel} disabled={busy}>
          Отмена
        </Button>
        <Button
          variant={calm ? "secondary" : "secondary-danger"}
          size="sm"
          onClick={onConfirm}
          disabled={busy || disabled}
          className={cn("relative", busy && "disabled:cursor-wait disabled:opacity-100")}
        >
          {/* Ширина кнопки не прыгает: подпись держит место под спиннер (и
              остаётся названием кнопки для экранного диктора). */}
          <span className={cn(busy && "opacity-0")}>{confirmLabel}</span>
          {busy && <Loader2 className="absolute h-3.5 w-3.5 animate-spin" aria-hidden />}
        </Button>
      </div>
    </motion.div>
  );
}

/*
  Строка, которая на время вопроса становится вопросом. Прежнее содержимое
  остаётся на месте невидимым и держит высоту строки (и кнопку, с которой
  спросили, - на неё вернётся фокус), вопрос - в той же клетке поверх, во
  всю её высоту: отступы строки он берёт себе (className у ConfirmRow), и
  нажатие у края строки - тоже «в вопросе», а не мимо.
  Прячется содержимое плавно, а видимым становится сразу (проявляется только
  прозрачность): иначе кнопка, на которую возвращаем фокус, ещё «скрыта».
  При «меньше движения» у всех элементов короткий переход всех свойств
  (index.css) - и видимость внутри возвращалась бы им же, через несколько
  кадров. Поэтому внутри переходы при «меньше движения» выключены
  (HIDE_NO_FLICKER), их там и так не видно.
  `ask` - вопрос (ConfirmRow) или null.
*/
export const HIDE_NO_FLICKER = "motion-reduce:transition-none motion-reduce:**:transition-none";

export function InPlaceConfirm({
  ask,
  children,
  className,
}: {
  ask: ReactNode | null | undefined;
  children: ReactNode;
  className?: string;
}) {
  const asking = !!ask;
  return (
    <div className={cn("grid", className)}>
      <div
        className={cn(
          "min-w-0 [grid-area:1/1] transition-opacity duration-150",
          HIDE_NO_FLICKER,
          asking && "invisible opacity-0 transition-[opacity,visibility]",
        )}
      >
        {children}
      </div>
      {asking && <div className="flex min-w-0 [grid-area:1/1]">{ask}</div>}
    </div>
  );
}
