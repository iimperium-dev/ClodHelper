import { useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Loader2 } from "lucide-react";
import { shimTest, updateSnooze } from "../lib/api";

/* Кнопки уведомления в углу. Клик по кнопке не доходит до карточки. */

const BASE =
  "inline-flex h-7 items-center justify-center gap-1.5 rounded-lg px-2.5 text-[12px] transition-colors active:scale-[0.97] disabled:cursor-default disabled:active:scale-100";
const SECONDARY = `${BASE} border border-vb-border bg-vb-surface font-medium text-vb-silver hover:border-vb-border-strong hover:bg-vb-surface-2 disabled:opacity-60`;
const PRIMARY = `${BASE} bg-vb-emerald font-semibold text-black hover:bg-vb-emerald-bright disabled:opacity-70`;

const EASE = [0.22, 1, 0.36, 1] as const;

function stop(fn: () => void) {
  return (e: { stopPropagation: () => void }) => {
    e.stopPropagation();
    fn();
  };
}

/** «Обновить» и «Напомнить завтра»: вторая просит программу молчать до завтра. */
export function UpdateActions({ onOpen, onLater }: { onOpen: () => void; onLater: () => void }) {
  return (
    <div className="mt-3 flex items-center gap-2">
      <button type="button" onClick={stop(onOpen)} className={PRIMARY}>
        Обновить
      </button>
      <button
        type="button"
        onClick={stop(() => {
          // Команды может не быть (старая сборка) - тогда просто закрываем.
          void updateSnooze().catch(() => {});
          onLater();
        })}
        className={SECONDARY}
      >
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
}: {
  onOpen: () => void;
  /** Идёт проверка: отсчёт автоскрытия стоит. */
  onBusy: (busy: boolean) => void;
  /** Прокси ожил: уведомление уйдёт само через 3 с. */
  onRecovered: () => void;
}) {
  const [phase, setPhase] = useState<Phase>("idle");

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
      onRecovered();
    } else {
      setPhase("still-down");
    }
  };

  return (
    <>
      {/* Итог для чтения с экрана: кнопки при удаче исчезают, а голос должен сказать результат. */}
      <span role="status" className="sr-only">
        {phase === "ok" ? "Снова работает" : phase === "still-down" ? "Пока не отвечает" : ""}
      </span>
      <AnimatePresence initial={false}>
        {phase !== "ok" && (
          <motion.div
            key="buttons"
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0, marginTop: 0 }}
            transition={{ duration: 0.2, ease: EASE }}
            className="overflow-hidden"
          >
            <div className="mt-3 flex min-h-7 items-center gap-2">
              {phase === "still-down" && <span className="mr-auto text-[12px] text-vb-warn">Пока не отвечает</span>}
              <button
                type="button"
                onClick={stop(() => void check())}
                disabled={phase === "busy"}
                aria-busy={phase === "busy"}
                className={phase === "still-down" ? SECONDARY : PRIMARY}
              >
                {phase === "busy" ? (
                  <>
                    <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />
                    Проверяю…
                  </>
                ) : phase === "still-down" ? (
                  "Ещё раз"
                ) : (
                  "Проверить"
                )}
              </button>
              <button type="button" onClick={stop(onOpen)} className={phase === "still-down" ? PRIMARY : SECONDARY}>
                Открыть
              </button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </>
  );
}
