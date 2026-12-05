import { useMemo } from "react";
import { groupEvents, todaySummary, type Tone } from "../lib/connectionEvents";
import type { ConnectionEvent } from "../lib/types";
import { cn } from "../lib/cn";

/** Состояние журнала связи; его грузит колокольчик (один вызов на открытие). */
export type ConnState = { status: "loading" } | { status: "error" } | { status: "ok"; events: ConnectionEvent[] };
type State = ConnState;

const DOT: Record<Tone, string> = {
  warn: "bg-vb-warn",
  ok: "bg-vb-emerald",
  neutral: "bg-vb-silver-faint",
};

/*
  Вкладка «Связь» в колокольчике: итог за сегодня и лента сбоев по дням.
  Данные - журнал монитора (connection_events). Пустой ответ - спокойное пустое
  состояние. Если команды в программе нет, колокольчик вкладку не показывает вовсе.
*/
export function ConnectionHistory({ state, onRetry }: { state: State; onRetry: () => void }) {
  const load = onRetry;

  const view = useMemo(
    () => (state.status === "ok" ? { summary: todaySummary(state.events), groups: groupEvents(state.events) } : null),
    [state],
  );

  return (
    <>
      {state.status !== "error" && (
        <div className="sticky top-0 z-10 flex h-[37px] items-center border-b border-vb-border/70 bg-vb-surface px-4">
          {view ? (
            <span className={cn("text-[12px]", view.summary.startsWith("Сейчас") ? "text-vb-warn" : "text-vb-silver")} data-testid="conn-summary">
              {view.summary}
            </span>
          ) : (
            <span className="h-3 w-40 animate-pulse rounded bg-vb-surface-2" />
          )}
        </div>
      )}

      {state.status === "loading" && (
        <div aria-busy="true" aria-label="Загрузка" className="py-1">
          {[0, 1, 2].map((i) => (
            <div key={i} className="flex items-center gap-3 px-4 py-2.5">
              <span className="h-3 w-9 animate-pulse rounded bg-vb-surface-2" />
              <span className="h-2 w-2 shrink-0 rounded-full bg-vb-surface-2" />
              <span className="h-3 animate-pulse rounded bg-vb-surface-2" style={{ width: `${[62, 48, 70][i]}%` }} />
            </div>
          ))}
        </div>
      )}

      {state.status === "error" && (
        <div className="px-4 py-8 text-center">
          <p className="text-[12px] text-vb-silver-dim">Не удалось загрузить историю связи.</p>
          <button
            type="button"
            onClick={load}
            className="mt-3 rounded-lg border outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/60 border-vb-border px-3 py-1.5 text-[12px] text-vb-silver transition-colors hover:border-vb-border-strong hover:text-vb-fg"
          >
            Повторить
          </button>
        </div>
      )}

      {view && view.groups.length === 0 && (
        <p className="px-6 py-8 text-center text-[12px] leading-snug text-vb-silver-faint">
          Пока всё спокойно. Здесь появятся сбои связи и когда она вернулась.
        </p>
      )}

      {view?.groups.map((g) => (
        <section key={g.key} aria-label={g.label}>
          <h3 className="sticky top-[37px] z-[5] bg-vb-surface px-4 pb-1 pt-3 text-[11px] font-semibold text-vb-silver-dim">{g.label}</h3>
          <ul>
            {g.rows.map((r) => (
              <li key={r.key} className="flex items-start gap-3 px-4 py-1.5">
                <span className="tnum w-9 shrink-0 pt-px text-[11px] leading-[18px] text-vb-silver-faint">{r.time}</span>
                {/* Нейтральные события (VPN, перезапуск) - серая точка: ряд не выглядит «без цвета по ошибке». */}
                <span className={cn("mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full", DOT[r.tone])} aria-hidden />
                <div className="min-w-0 flex-1 text-[13px] leading-[18px] text-vb-fg [overflow-wrap:anywhere]">
                  {r.text}
                  {r.after && <span className="text-vb-silver-faint"> · {r.after.replace(/(\d) (ч|мин)/g, "$1 $2")}</span>}
                </div>
              </li>
            ))}
          </ul>
        </section>
      ))}
      {view && view.groups.length > 0 && <div className="h-2" />}
    </>
  );
}
