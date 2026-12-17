import { useRef, useState } from "react";
import { Loader2, SquareTerminal } from "lucide-react";
import { useStatus } from "../lib/status";
import { CODE_MODES, applyCodeMode, codeModeOf, type CodeMode } from "../lib/codeMode";
import { TERMINAL_NAME } from "../lib/wizardChoices";
import { cn } from "../lib/cn";

/** Под именем: что значит выбранный режим - одной строкой (сам режим виден на переключателе). */
const LINE: Record<CodeMode, string> = {
  ai: "npm и git напрямую",
  all: "Весь трафик через прокси",
  off: "Напрямую, без Clod Helper",
};
/** После выбора - коротко: подробности в подсказке. */
const DONE: Record<CodeMode, string> = {
  ai: "Сохранено для новых окон",
  all: "Сохранено для новых окон",
  off: "Выключено для новых окон",
};

/*
  Claude Code и терминал - своим разделом «Терминал» в «Приложениях», когда
  Claude Desktop в списке нет (обычно этот выбор - в его настройках). Те же
  три режима, что там, коротким переключателем. Имя - как строка мастера.
  Подложка и рамка - как у «Есть на компьютере», значок - как у терминала в
  мастере: строку не спутать с найденной программой.
*/
export function CodeModeRow() {
  const { env, setEnv, health, refresh } = useStatus();
  const mode = codeModeOf(env, health);
  const [busy, setBusy] = useState<CodeMode | null>(null);
  const [note, setNote] = useState<{ ok: boolean; text: string; full: string } | null>(null);
  const radios = useRef<(HTMLButtonElement | null)[]>([]);
  if (!mode) return null;

  const pick = async (m: CodeMode) => {
    if (m === mode || busy) return;
    setBusy(m);
    setNote(null);
    try {
      await applyCodeMode(m, { env, health, setEnv, refresh });
      setNote({ ok: true, text: DONE[m], full: "Действует в новых окнах терминала" });
    } catch (e) {
      const full = String(e).replace(/^Error:\s*/i, "");
      setNote({ ok: false, text: full, full });
    } finally {
      setBusy(null);
    }
  };
  // Стрелки двигают выбор, Tab - одна остановка на группу.
  const onKey = (e: React.KeyboardEvent, i: number) => {
    const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const next = (i + step + CODE_MODES.length) % CODE_MODES.length;
    void pick(CODE_MODES[next].id);
    radios.current[next]?.focus();
  };
  const foreign = !!env?.present && !env.points_to_bridge;
  const line = note?.text ?? (foreign && mode === "off" ? "В системе чужой прокси" : LINE[mode]);
  const full = note?.full ?? (foreign && mode === "off" ? "В системе чужой прокси, выбор заменит его" : CODE_MODES.find((o) => o.id === mode)?.sub);

  return (
    <section aria-labelledby="code-mode-title" className="mt-7" data-testid="code-mode-row">
      <h2 className="px-1 text-[12px] font-medium text-vb-silver-dim">Терминал</h2>
      <div className="mt-2 flex items-center gap-3 rounded-xl border border-vb-border/60 bg-vb-surface/40 px-4 py-2.5">
        <span className="flex w-8 shrink-0 justify-center">
          <span className="flex h-6 w-6 items-center justify-center rounded-[24%] bg-vb-surface-2 text-vb-silver">
            <SquareTerminal className="h-3.5 w-3.5" aria-hidden />
          </span>
        </span>
        <div className="min-w-0 flex-1">
          <p id="code-mode-title" className="truncate text-[13px] leading-[18px] text-vb-silver">
            {TERMINAL_NAME}
          </p>
          <p
            role="status"
            title={full}
            className={cn("text-[12px] leading-4", note && !note.ok ? "text-pretty text-vb-warn" : "truncate text-vb-silver-faint")}
          >
            {line}
          </p>
        </div>
        <div
          role="radiogroup"
          aria-label={TERMINAL_NAME}
          className="flex shrink-0 rounded-lg border border-vb-border bg-vb-bg p-0.5"
        >
          {CODE_MODES.map((o, i) => (
            <button
              key={o.id}
              ref={(el) => {
                radios.current[i] = el;
              }}
              type="button"
              role="radio"
              aria-checked={mode === o.id}
              tabIndex={mode === o.id ? 0 : -1}
              title={o.sub}
              disabled={!!busy || (o.id !== "off" && !health)}
              onClick={() => void pick(o.id)}
              onKeyDown={(e) => onKey(e, i)}
              className={cn(
                "flex items-center gap-1 rounded-md px-2 py-1 text-[12px] transition-colors duration-150 disabled:cursor-not-allowed",
                mode === o.id ? "bg-vb-surface-2 text-vb-fg" : "text-vb-silver-dim hover:text-vb-silver disabled:hover:text-vb-silver-dim",
              )}
            >
              {busy === o.id && <Loader2 className="h-3 w-3 animate-spin" aria-hidden />}
              {o.short}
            </button>
          ))}
        </div>
      </div>
    </section>
  );
}
