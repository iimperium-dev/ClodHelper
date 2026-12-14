import { useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Loader2, Plus } from "lucide-react";
import { Button } from "./Button";
import { AppIcon } from "./AppTile";
import { cn } from "../lib/cn";
import type { AppProfileStatus } from "../lib/types";

/** Строка во время добавления: что происходит, или почему не вышло. */
type Run = { s: "run"; note: string } | { s: "err"; note: string; full: string };

interface Props {
  apps: AppProfileStatus[];
  icons: Record<string, string>;
  /** Что будет по «Добавить» - строкой под именем. */
  line: (app: AppProfileStatus) => string;
  /**
   * Добавить: тот же путь, что строка мастера (lib/addApp). note - что
   * происходит сейчас. Ошибка, пока программа не в списке, - в строке и
   * «Повторить»; дальше - забота страницы.
   */
  onAdd: (app: AppProfileStatus, note: (text: string) => void) => Promise<void>;
  /** Короткая причина для строки. */
  short: (id: string, full: string) => string;
}

const EASE = [0.22, 1, 0.36, 1] as const;

/*
  «Есть на компьютере»: программы, которые Clod Helper нашёл, но в список
  их не добавлял. Тише списка выше: без заливки, иконка и имя спокойнее, у
  каждой - одна маленькая «Добавить». Строкой под именем - что будет (окно
  прав, окно прокси в Telegram, перезапуск). Одно добавление за раз: окна
  прав и окно Telegram не должны идти наперегонки.
*/
export function FoundApps({ apps, icons, line, onAdd, short }: Props) {
  const reduce = !!useReducedMotion();
  const [runs, setRuns] = useState<Record<string, Run>>({});
  const busy = Object.values(runs).some((r) => r.s === "run");

  const add = async (app: AppProfileStatus) => {
    if (busy) return;
    const set = (r: Run | null) =>
      setRuns((all) => {
        const next = { ...all };
        if (r) next[app.id] = r;
        else delete next[app.id];
        return next;
      });
    set({ s: "run", note: "Добавляю…" });
    try {
      await onAdd(app, (note) => set({ s: "run", note }));
      set(null);
    } catch (e) {
      const full = String(e).replace(/^Error:\s*/i, "").trim();
      set({ s: "err", note: short(app.id, full), full });
    }
  };

  return (
    <section aria-labelledby="found-apps-title" className="mt-7" data-testid="found-apps">
      <h2 id="found-apps-title" className="px-1 text-[12px] font-medium text-vb-silver-dim">
        Есть на компьютере
      </h2>
      <ul className="mt-2 divide-y divide-vb-border/50 rounded-xl border border-vb-border/60">
        <AnimatePresence initial={false}>
          {apps.map((app) => {
            const run = runs[app.id];
            const sub = run ? run.note : line(app);
            return (
              <motion.li
                key={app.id}
                layout={!reduce}
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                transition={reduce ? { duration: 0 } : { duration: 0.2, ease: EASE }}
                data-found-id={app.id}
                className="flex items-center gap-3 px-3.5 py-2"
              >
                <AppIcon name={app.name} icon={app.location ? icons[app.location] : undefined} size={24} />
                <div className="min-w-0 flex-1">
                  <p className="truncate text-[13px] leading-[18px] text-vb-silver">{app.name}</p>
                  <p
                    aria-live="polite"
                    title={run?.s === "err" ? run.full : undefined}
                    className={cn(
                      "truncate text-[12px] leading-4",
                      run?.s === "err" ? "text-vb-warn" : "text-vb-silver-faint",
                    )}
                  >
                    {sub}
                  </p>
                </div>
                {run?.s === "run" ? (
                  <Loader2 role="img" aria-label="Добавляю" className="mx-3 h-4 w-4 shrink-0 animate-spin text-vb-silver" />
                ) : run?.s === "err" ? (
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => void add(app)}
                    disabled={busy}
                    aria-label={`Повторить ${app.name}`}
                    className="shrink-0"
                  >
                    Повторить
                  </Button>
                ) : (
                  // Тихая кнопка, как «Открыть» в строках выше: найденное не спорит с выбранным.
                  <button
                    type="button"
                    onClick={() => void add(app)}
                    disabled={busy}
                    aria-label={`Добавить ${app.name}`}
                    className={cn(
                      "-mr-1.5 flex shrink-0 items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-[12px] font-medium text-vb-silver-dim",
                      "transition-[color,background-color,transform] duration-150 hover:bg-vb-surface-2 hover:text-vb-fg",
                      "active:scale-[0.97] disabled:cursor-not-allowed disabled:opacity-35 disabled:hover:bg-transparent",
                      "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50",
                    )}
                  >
                    <Plus className="h-3.5 w-3.5" aria-hidden />
                    Добавить
                  </button>
                )}
              </motion.li>
            );
          })}
        </AnimatePresence>
      </ul>
    </section>
  );
}
