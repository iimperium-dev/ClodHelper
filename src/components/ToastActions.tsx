import { useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Check, Loader2 } from "lucide-react";
import { shimTest, shopRenew, updateSnooze } from "../lib/api";
import { cn } from "../lib/cn";

/* Кнопки уведомления в углу. Клик по кнопке не доходит до карточки. */

const BASE =
  "inline-flex h-7 items-center justify-center gap-1.5 rounded-lg px-2.5 text-[12px] transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50 active:scale-[0.97] disabled:cursor-default disabled:active:scale-100";
const SECONDARY = `${BASE} border border-vb-border bg-vb-surface font-medium text-vb-silver hover:border-vb-border-strong hover:bg-vb-surface-2 disabled:opacity-60`;
const PRIMARY = `${BASE} bg-vb-emerald font-semibold text-black hover:bg-vb-emerald-bright disabled:opacity-70`;

const EASE = [0.22, 1, 0.36, 1] as const;

/** Подпись под заголовком, которую кнопки просят показать вместо обычной (совет или ошибка). */
export type ToastNote = { text: string; tone: "hint" | "error" } | null;

function stop(fn: () => void) {
  return (e: { stopPropagation: () => void }) => {
    e.stopPropagation();
    fn();
  };
}

/** «Обновить» и «Напомнить завтра»: вторая просит программу молчать до завтра. */
export function UpdateActions({
  onOpen,
  onLater,
  onNote,
  onBusy,
}: {
  onOpen: () => void;
  onLater: () => void;
  onNote: (n: ToastNote) => void;
  /** Ждём ответ: отсчёт автоскрытия стоит. */
  onBusy: (busy: boolean) => void;
}) {
  const [busy, setBusy] = useState(false);
  const snooze = async () => {
    if (busy) return;
    setBusy(true);
    onBusy(true);
    onNote(null);
    try {
      await updateSnooze();
      onLater();
    } catch {
      // Не вышло отложить: окно остаётся, кнопки на месте, причина видна.
      onNote({ text: "Не получилось отложить. Попробуйте ещё раз.", tone: "error" });
    } finally {
      setBusy(false);
      onBusy(false);
    }
  };
  return (
    <div className="mt-3 flex items-center gap-2">
      <button type="button" onClick={stop(onOpen)} className={PRIMARY}>
        Обновить
      </button>
      <button type="button" onClick={stop(() => void snooze())} disabled={busy} className={SECONDARY}>
        Напомнить завтра
      </button>
    </div>
  );
}

type Phase = "idle" | "busy" | "still-down" | "ok";

/** «Проверить» и «Открыть»: проверка прокси прямо в уведомлении. */
export function ProxyDownActions({
  onOpen,
  onBusy,
  onRecovered,
  onNote,
}: {
  onOpen: () => void;
  /** Идёт проверка: отсчёт автоскрытия стоит. */
  onBusy: (busy: boolean) => void;
  /** Прокси ожил: уведомление уйдёт само через 3 с. */
  onRecovered: () => void;
  onNote: (n: ToastNote) => void;
}) {
  const [phase, setPhase] = useState<Phase>("idle");
  const reduced = !!useReducedMotion();

  const check = async () => {
    if (phase === "busy") return;
    setPhase("busy");
    onBusy(true);
    let alive = false;
    try {
      // Настоящий запрос через мост - то же, что «Тест соединения» в трее. Он учитывает
      // запасные прокси, заглушённые и правила моста, как это чувствует человек.
      alive = (await shimTest()).ok;
    } catch {
      alive = false;
    }
    onBusy(false);
    if (alive) {
      setPhase("ok");
      onNote(null);
      onRecovered();
    } else {
      setPhase("still-down");
      onNote({ text: "Если не заработает через пару минут, напишите продавцу прокси.", tone: "hint" });
    }
  };

  const busy = phase === "busy";
  return (
    // Высота ряда не меняется ни при проверке, ни после неё: карточка не прыгает.
    <div className="mt-3 h-7">
      {/* Итог для чтения с экрана: область есть всегда, меняется только текст - так его озвучивают. */}
      <span role="status" className="sr-only">
        {phase === "ok" ? "Снова работает" : phase === "still-down" ? "Пока не отвечает" : ""}
      </span>
      <AnimatePresence initial={false} mode="wait">
        {phase !== "ok" ? (
          <motion.div
            key="buttons"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0, transition: { duration: 0.12 } }}
            transition={{ duration: 0.18, ease: EASE }}
            className="flex h-7 items-center gap-2"
          >
            <button
              type="button"
              onClick={stop(() => void check())}
              disabled={busy}
              aria-busy={busy}
              className={PRIMARY}
            >
              {/* Подписи стопкой: кнопка одной ширины и при проверке, и после неё. */}
              <span className="grid">
                <span className={cn("col-start-1 row-start-1 text-center", busy && "invisible")}>
                  {phase === "still-down" ? "Ещё раз" : "Проверить"}
                </span>
                <span className="invisible col-start-1 row-start-1 text-center" aria-hidden>
                  {phase === "still-down" ? "Проверить" : "Ещё раз"}
                </span>
                <span
                  aria-hidden={!busy}
                  className={cn("col-start-1 row-start-1 inline-flex items-center justify-center gap-1.5", !busy && "invisible")}
                >
                  <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />
                  Проверяю…
                </span>
              </span>
            </button>
            <button type="button" onClick={stop(onOpen)} aria-label="Открыть Clod Helper" className={SECONDARY}>
              Открыть
            </button>
            <span className="ml-auto truncate text-[12px] text-vb-warn">
              {phase === "still-down" ? "Пока не отвечает" : ""}
            </span>
          </motion.div>
        ) : (
          <motion.p
            key="ok"
            initial={reduced ? { opacity: 0 } : { opacity: 0 }}
            animate={{ opacity: 1 }}
            transition={{ duration: 0.2, ease: EASE }}
            className="flex h-7 items-center gap-1.5 text-[12px] font-medium text-vb-emerald"
          >
            <Check className="h-3.5 w-3.5" aria-hidden />
            Снова работает
          </motion.p>
        )}
      </AnimatePresence>
    </div>
  );
}

/** «Продлить» и «Открыть»: срок купленного прокси. Продлевают в кабинете покупателя на сайте. */
export function RenewActions({
  addr,
  onOpen,
  onDone,
  onNote,
  onBusy,
}: {
  /** host:port прокси без логина и пароля: по нему Rust найдёт ключ покупки. Пусто - без «Продлить». */
  addr: string;
  onOpen: () => void;
  /** Кабинет открылся в браузере: уведомление уходит. */
  onDone: () => void;
  onNote: (n: ToastNote) => void;
  onBusy: (busy: boolean) => void;
}) {
  const [busy, setBusy] = useState(false);
  const renew = async () => {
    if (busy) return;
    setBusy(true);
    onBusy(true);
    onNote(null);
    try {
      await shopRenew(addr);
      onDone();
    } catch {
      // Браузер не открылся: окно остаётся, кнопки на месте, причина видна.
      onNote({ text: "Не получилось открыть сайт. Попробуйте ещё раз.", tone: "error" });
    } finally {
      setBusy(false);
      onBusy(false);
    }
  };
  return (
    <div className="mt-3 flex items-center gap-2">
      {addr && (
        <button type="button" onClick={stop(() => void renew())} disabled={busy} className={PRIMARY}>
          Продлить
        </button>
      )}
      <button type="button" onClick={stop(onOpen)} aria-label="Открыть Clod Helper" className={SECONDARY}>
        Открыть
      </button>
    </div>
  );
}
