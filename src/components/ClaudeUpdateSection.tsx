import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Loader2 } from "lucide-react";
import {
  claudeUpdateCheck,
  claudeUpdateInstall,
  type ClaudeUpdateInfo,
  type ClaudeUpdateProgress,
  type ClaudeUpdateResult,
} from "../lib/api";

/**
 * macOS: «Обновить Claude». Встроенный обновлятор Claude Desktop на Маке
 * ходит к Anthropic напрямую, мимо прокси, и защита от утечек его сбрасывает.
 * Clod Helper скачивает новую версию через мост, проверяет подпись Anthropic
 * и ставит её сам.
 */

const STAGE: Record<ClaudeUpdateProgress["stage"], string> = {
  download: "Скачиваю",
  verify: "Проверяю подпись Anthropic",
  close: "Закрываю Claude",
  install: "Ставлю новую версию",
  launch: "Открываю Claude",
};

function mb(n: number) {
  return `${Math.round(n / 1048576)} МБ`;
}

export function ClaudeUpdateSection() {
  const [info, setInfo] = useState<ClaudeUpdateInfo | null>(null);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [checking, setChecking] = useState(true);
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<ClaudeUpdateProgress | null>(null);
  const [result, setResult] = useState<ClaudeUpdateResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const check = async () => {
    setChecking(true);
    setCheckError(null);
    try {
      setInfo(await claudeUpdateCheck());
    } catch (e) {
      setCheckError(String(e));
    } finally {
      setChecking(false);
    }
  };

  useEffect(() => {
    void check();
    const un = listen<ClaudeUpdateProgress>("claude-update:progress", (e) => setProgress(e.payload));
    return () => {
      void un.then((f) => f());
    };
  }, []);

  const update = async () => {
    setRunning(true);
    setError(null);
    setResult(null);
    setProgress(null);
    try {
      const r = await claudeUpdateInstall();
      setResult(r);
      setInfo((i) => (i ? { ...i, installed: r.version, available: false } : i));
    } catch (e) {
      setError(String(e));
    } finally {
      setRunning(false);
      setProgress(null);
    }
  };

  let line: string;
  if (running) {
    const p = progress;
    line = !p
      ? "Готовлю обновление…"
      : p.stage === "download" && p.total > 0
        ? `${STAGE.download}: ${mb(p.done)} из ${mb(p.total)}`
        : `${STAGE[p.stage]}…`;
  } else if (result) {
    line = `Claude обновлён до ${result.version}${result.relaunched ? " и открыт через прокси" : ""}`;
  } else if (checking) {
    line = "Проверяю версию…";
  } else if (checkError) {
    line = checkError;
  } else if (info?.available) {
    line = `Есть версия ${info.latest}, у вас ${info.installed}`;
  } else if (info) {
    line = `У вас последняя версия${info.installed ? ` (${info.installed})` : ""}`;
  } else {
    line = "";
  }
  const pct =
    running && progress?.stage === "download" && progress.total > 0
      ? Math.min(100, Math.round((progress.done / progress.total) * 100))
      : null;

  return (
    <div className="px-4 pb-3" data-testid="claude-update">
      <div className="mb-1.5 text-[11px] text-vb-silver-faint">Обновление Claude Desktop</div>
      <div className="overflow-hidden rounded-xl bg-vb-surface-2/50">
        <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
          <span className="min-w-0">
            <span className={`block text-[13px] ${checkError && !running ? "text-vb-warn" : "text-vb-fg"}`}>{line}</span>
            <span className="block text-[11px] leading-snug text-vb-silver-faint">
              Встроенное обновление Claude на Маке идёт мимо прокси и не проходит. Clod Helper скачает новую
              версию через мост и проверит подпись Anthropic
            </span>
          </span>
          {running ? (
            <Loader2 className="h-4 w-4 shrink-0 animate-spin text-vb-silver-faint" />
          ) : (
            <button
              type="button"
              disabled={checking || (!info?.available && !checkError)}
              onClick={() => void (checkError ? check() : update())}
              className="shrink-0 rounded-md px-2.5 py-1 text-[12px] text-vb-fg ring-1 ring-vb-line hover:bg-vb-hover disabled:opacity-50"
            >
              {checkError ? "Повторить" : "Обновить"}
            </button>
          )}
        </div>
        {pct !== null && (
          <div className="mx-3.5 mb-2.5 h-1 overflow-hidden rounded-full bg-vb-line">
            <div className="h-full bg-vb-emerald transition-[width]" style={{ width: `${pct}%` }} />
          </div>
        )}
        {error && <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-warn">{error}</p>}
        {result?.launch_error && (
          <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-warn">
            Claude обновлён, но открыть его не вышло: {result.launch_error}
          </p>
        )}
        {running && (
          <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-silver-faint">
            Перед установкой Claude закроется, а после неё откроется снова. Чаты и настройки сохранятся
          </p>
        )}
      </div>
    </div>
  );
}
