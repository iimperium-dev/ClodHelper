import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Loader2 } from "lucide-react";
import {
  claudeUpdateApt,
  claudeUpdateKind,
  claudeUpdateOpenStore,
  type ClaudeUpdateKind,
  claudeUpdateApply,
  claudeUpdateCancelWait,
  claudeUpdateCheck,
  claudeUpdatePrepare,
  claudeUpdateWait,
  type ClaudeActivity,
  type ClaudeUpdateInfo,
  type ClaudeUpdateMode,
  type ClaudeUpdateProgress,
  type ClaudeUpdateResult,
} from "../lib/api";

/**
 * macOS: «Обновить Claude». Встроенный обновлятор Claude Desktop на Маке
 * ходит к Anthropic напрямую, мимо прокси, и защита от утечек его сбрасывает.
 * Clod Helper скачивает новую версию через мост, проверяет подпись Anthropic
 * и ставит её сам.
 *
 * Claude не закрывается посреди работы: пока качается обновление, Clod
 * Helper смотрит, работают ли сессии Claude Code и идёт ли ответ в чате.
 *  - Claude закрыт - ставим сразу;
 *  - открыт, но тихо - отсчёт 10 секунд с «Отменой», потом закрыть и поставить;
 *  - идёт работа - спросить: «Обновить сейчас» или «Подождать» (поставим,
 *    когда 2 минуты тихо или Claude закроют).
 */

const COUNTDOWN_S = 10;

const STAGE: Record<ClaudeUpdateProgress["stage"], string> = {
  download: "Скачиваю",
  verify: "Проверяю подпись Anthropic",
  close: "Закрываю Claude",
  install: "Ставлю новую версию",
  launch: "Открываю Claude",
  wait: "Жду",
};

type Phase =
  | { kind: "idle" }
  | { kind: "preparing" }
  | { kind: "countdown"; left: number }
  | { kind: "ask"; activity: ClaudeActivity }
  | { kind: "ready" }
  | { kind: "waiting" }
  | { kind: "installing" }
  | { kind: "done"; result: ClaudeUpdateResult };

function mb(n: number) {
  return `${Math.round(n / 1048576)} МБ`;
}

/** «активна 1 сессия Claude Code», «идёт ответ в чате». */
export function describeWork(a: ClaudeActivity): string {
  const parts: string[] = [];
  if (a.working > 0) {
    const n = a.working;
    const word = n % 10 === 1 && n % 100 !== 11 ? "сессия" : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 >= 20) ? "сессии" : "сессий";
    parts.push(`${n === 1 ? "работает" : "работают"} ${n} ${word} Claude Code`);
  }
  if (a.chat) parts.push("идёт ответ в чате");
  return parts.join(", ");
}

export function ClaudeUpdateSection() {
  const [info, setInfo] = useState<ClaudeUpdateInfo | null>(null);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [checking, setChecking] = useState(true);
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [progress, setProgress] = useState<ClaudeUpdateProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [version, setVersion] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setInterval> | null>(null);

  const stopTimer = () => {
    if (timer.current) clearInterval(timer.current);
    timer.current = null;
  };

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
      stopTimer();
      void un.then((f) => f());
    };
  }, []);

  const finish = (r: ClaudeUpdateResult) => {
    setPhase({ kind: "done", result: r });
    setInfo((i) => (i ? { ...i, installed: r.version, available: false } : i));
  };

  const apply = async (mode: ClaudeUpdateMode) => {
    stopTimer();
    setError(null);
    setProgress(null);
    setPhase({ kind: "installing" });
    try {
      finish(await claudeUpdateApply(mode));
    } catch (e) {
      // Не поставили (работа началась, Claude не закрылся…) - обновление
      // остаётся скачанным, можно повторить или подождать.
      setError(String(e));
      setPhase({ kind: "ready" });
    } finally {
      setProgress(null);
    }
  };

  const startCountdown = () => {
    let left = COUNTDOWN_S;
    setPhase({ kind: "countdown", left });
    stopTimer();
    timer.current = setInterval(() => {
      left -= 1;
      if (left <= 0) {
        // Тихо ли до сих пор - решает программа (if_quiet).
        void apply("if_quiet");
      } else {
        setPhase({ kind: "countdown", left });
      }
    }, 1000);
  };

  const update = async () => {
    setError(null);
    setProgress(null);
    setPhase({ kind: "preparing" });
    try {
      const p = await claudeUpdatePrepare();
      setVersion(p.version);
      if (p.next === "install") await apply("closed");
      else if (p.next === "countdown") startCountdown();
      else setPhase({ kind: "ask", activity: p.activity });
    } catch (e) {
      setError(String(e));
      setPhase({ kind: "idle" });
    } finally {
      setProgress(null);
    }
  };

  const wait = async () => {
    stopTimer();
    setError(null);
    setProgress(null);
    setPhase({ kind: "waiting" });
    try {
      finish(await claudeUpdateWait());
    } catch (e) {
      const msg = String(e);
      if (msg !== "Ожидание отменено") setError(msg);
      setPhase((ph) => (ph.kind === "waiting" ? { kind: "ready" } : ph));
    } finally {
      setProgress(null);
    }
  };

  const cancelWait = async () => {
    await claudeUpdateCancelWait();
    setPhase({ kind: "ready" });
  };

  const cancelCountdown = () => {
    stopTimer();
    setPhase({ kind: "ready" });
  };

  const busy = phase.kind === "preparing" || phase.kind === "installing";
  const choosing = ["countdown", "ask", "ready", "waiting"].includes(phase.kind);
  let line: string;
  if (phase.kind === "preparing" || phase.kind === "installing") {
    const p = progress;
    line = !p
      ? phase.kind === "preparing"
        ? "Готовлю обновление…"
        : "Ставлю обновление…"
      : p.stage === "download" && p.total > 0
        ? `${STAGE.download}: ${mb(p.done)} из ${mb(p.total)}`
        : `${STAGE[p.stage]}…`;
  } else if (phase.kind === "countdown") {
    line = `В Claude сейчас тихо. Закрою его через ${phase.left} с, поставлю ${version ?? "обновление"} и открою снова`;
  } else if (phase.kind === "ask") {
    line = `В Claude идёт работа: ${describeWork(phase.activity)}`;
  } else if (phase.kind === "ready") {
    line = `Обновление ${version ?? ""} скачано и проверено`.replace("  ", " ");
  } else if (phase.kind === "waiting") {
    const quiet = progress?.stage === "wait" ? progress.done : 0;
    line = `Поставлю, когда в Claude 2 минуты будет тихо или вы его закроете${quiet > 0 ? ` (тихо ${quiet} с)` : ""}`;
  } else if (phase.kind === "done") {
    line = `Claude обновлён до ${phase.result.version}${phase.result.relaunched ? " и открыт через прокси" : ""}`;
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
    busy && progress?.stage === "download" && progress.total > 0
      ? Math.min(100, Math.round((progress.done / progress.total) * 100))
      : null;

  const btn =
    "shrink-0 rounded-md px-2.5 py-1 text-[12px] text-vb-fg ring-1 ring-vb-line hover:bg-vb-hover disabled:opacity-50";
  const primary = "shrink-0 rounded-md bg-vb-surface-2 px-2.5 py-1 text-[12px] text-vb-fg ring-1 ring-vb-line hover:bg-vb-hover";

  return (
    <div className="px-4 pb-3" data-testid="claude-update">
      <div className="mb-1.5 text-[11px] text-vb-silver-faint">Обновление Claude Desktop</div>
      <div className="overflow-hidden rounded-xl bg-vb-surface-2/50">
        <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
          <span className="min-w-0">
            <span
              role={phase.kind === "countdown" || phase.kind === "ask" ? "status" : undefined}
              className={`block text-[13px] ${checkError && phase.kind === "idle" ? "text-vb-warn" : "text-vb-fg"}`}
            >
              {line}
            </span>
            <span className="block text-[11px] leading-snug text-vb-silver-faint">
              {phase.kind === "ask"
                ? "Если обновить сейчас, работа прервётся. Переписка сохранится, сессии можно будет продолжить"
                : "Встроенное обновление Claude на Маке идёт мимо прокси и не проходит. Clod Helper скачает новую версию через мост, проверит подпись Anthropic и не закроет Claude посреди работы"}
            </span>
          </span>
          {busy ? (
            <Loader2 className="h-4 w-4 shrink-0 animate-spin text-vb-silver-faint" />
          ) : choosing ? null : (
            <button
              type="button"
              disabled={checking || phase.kind === "done" || (!info?.available && !checkError)}
              onClick={() => void (checkError ? check() : update())}
              className={btn}
            >
              {checkError ? "Повторить" : "Обновить"}
            </button>
          )}
        </div>
        {choosing && (
          <div className="flex justify-end gap-1.5 px-3.5 pb-2.5">
            {phase.kind === "countdown" ? (
              <button type="button" className={btn} onClick={cancelCountdown}>
                Отмена
              </button>
            ) : (
              <>
                {phase.kind === "waiting" ? (
                  <button type="button" className={btn} onClick={() => void cancelWait()}>
                    Отменить
                  </button>
                ) : (
                  <button type="button" className={btn} onClick={() => void wait()}>
                    Подождать
                  </button>
                )}
                <button type="button" className={primary} onClick={() => void apply("now")}>
                  Обновить сейчас
                </button>
              </>
            )}
          </div>
        )}
        {pct !== null && (
          <div className="mx-3.5 mb-2.5 h-1 overflow-hidden rounded-full bg-vb-line">
            <div className="h-full bg-vb-emerald transition-[width]" style={{ width: `${pct}%` }} />
          </div>
        )}
        {error && <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-warn">{error}</p>}
        {phase.kind === "done" && phase.result.launch_error && (
          <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-warn">
            Claude обновлён, но открыть его не вышло: {phase.result.launch_error}
          </p>
        )}
      </div>
    </div>
  );
}

/**
 * Windows и Ubuntu: то же «Обновление Claude Desktop», но без своей установки.
 * - Windows, Claude из Microsoft Store: обновляет сам Store (с серверов
 *   Microsoft, защита от утечек их не трогает) - открываем его обновления.
 * - Windows, установщик с сайта: его обновления идут мимо прокси и не
 *   проходят - предлагаем версию из Store.
 * - Ubuntu: apt идёт напрямую, мимо прокси - обновляем через мост.
 */
export function ClaudeUpdateOther() {
  const [kind, setKind] = useState<ClaudeUpdateKind | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    claudeUpdateKind()
      .then((k) => alive && setKind(k))
      .catch(() => alive && setKind("none"));
    return () => {
      alive = false;
    };
  }, []);

  if (!kind || kind === "none") return null;

  const run = async () => {
    setError(null);
    if (kind !== "apt") {
      try {
        await claudeUpdateOpenStore(kind);
      } catch (e) {
        setError(String(e));
      }
      return;
    }
    setBusy(true);
    try {
      setDone(await claudeUpdateApt());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const line =
    kind === "store"
      ? "Claude обновляет Microsoft Store"
      : kind === "installer"
        ? "Обновления этой версии идут мимо прокси"
        : busy
          ? "Обновляю через мост…"
          : done
            ? `Claude обновлён до ${done}`
            : "Обновить Claude через мост";
  const sub =
    kind === "store"
      ? "Новые версии приходят из Store сами. Проверить можно в «Загрузках и обновлениях»"
      : kind === "installer"
        ? "Claude, поставленный с сайта, ищет обновления мимо прокси, и они не проходят. Поставьте Claude из Microsoft Store - его обновления приходят без сбоев"
        : "Обычное обновление идёт мимо прокси и может не пройти. Clod Helper обновит Claude через мост, попросит пароль. Claude перед этим нужно закрыть";
  const label = kind === "store" ? "Открыть Store" : kind === "installer" ? "Найти в Store" : "Обновить";

  return (
    <div className="px-4 pb-3" data-testid="claude-update">
      <div className="mb-1.5 text-[11px] text-vb-silver-faint">Обновление Claude Desktop</div>
      <div className="overflow-hidden rounded-xl bg-vb-surface-2/50">
        <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
          <span className="min-w-0">
            <span className="block text-[13px] text-vb-fg">{line}</span>
            <span className="block text-[11px] leading-snug text-vb-silver-faint">{sub}</span>
          </span>
          {busy ? (
            <Loader2 className="h-4 w-4 shrink-0 animate-spin text-vb-silver-faint" />
          ) : (
            <button
              type="button"
              disabled={!!done}
              onClick={() => void run()}
              className="shrink-0 rounded-md px-2.5 py-1 text-[12px] text-vb-fg ring-1 ring-vb-line hover:bg-vb-hover disabled:opacity-50"
            >
              {label}
            </button>
          )}
        </div>
        {error && <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-warn">{error}</p>}
      </div>
    </div>
  );
}
