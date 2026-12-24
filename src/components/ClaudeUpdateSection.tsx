import { useEffect, useRef, useState, type ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  ArrowDownToLine,
  Check,
  CirclePause,
  Clock,
  Loader2,
  Lock,
  Package,
  ShieldCheck,
  ShieldX,
  Store,
  TriangleAlert,
  type LucideIcon,
} from "lucide-react";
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
 *
 * Вид (макет design/claude-update-variants.html, вариант «A+B»): в покое одна
 * строка, версия мелко под ней, кнопка - только когда есть что делать. Пока идёт
 * обновление, строка раскрывается в этапы «Скачать - Подпись - Поставить».
 */

const COUNTDOWN_S = 10;
const QUIET_S = 120;

const WHY_MAC =
  "Встроенное обновление Claude на Маке идёт мимо прокси и не доходит. Clod Helper скачивает его через мост, проверяет подпись Anthropic и не закрывает Claude посреди работы";
const WHY_APT =
  "Обычное обновление apt идёт мимо прокси и может не пройти. Clod Helper обновит Claude через мост, подпись пакета проверит сам apt";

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
  return Math.round(n / 1048576);
}

/** «работает 1 сессия Claude Code», «идёт ответ в чате». */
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

const cap = (s: string) => (s ? s[0].toUpperCase() + s.slice(1) : s);

/* ───────── общий вид строки ───────── */

type Tone = "ok" | "muted" | "busy" | "accent" | "warn" | "loss";

const ICON_TONE: Record<Tone, string> = {
  ok: "bg-vb-surface-2 text-vb-emerald",
  muted: "bg-vb-surface-2 text-vb-silver-dim",
  busy: "bg-vb-surface-2 text-vb-silver-dim",
  accent: "bg-vb-emerald/20 text-vb-fg",
  warn: "bg-vb-surface-2 text-vb-warn",
  loss: "bg-vb-surface-2 text-vb-loss",
};

const btn =
  "shrink-0 whitespace-nowrap rounded-md px-2.5 py-1 text-[12px] text-vb-fg ring-1 ring-vb-border-strong hover:bg-vb-surface-2 disabled:opacity-50";
const btnSoft =
  "shrink-0 whitespace-nowrap rounded-md bg-vb-surface-2 px-2.5 py-1 text-[12px] text-vb-fg ring-1 ring-vb-border hover:bg-vb-border";
const btnPrimary =
  "shrink-0 whitespace-nowrap rounded-md bg-vb-emerald px-2.5 py-1 text-[12px] font-medium text-vb-bg hover:bg-vb-emerald-bright";
const btnLink =
  "shrink-0 whitespace-nowrap text-[12px] text-vb-silver-dim underline decoration-vb-border-strong underline-offset-[3px] hover:text-vb-fg";

/** Этапы установки на Маке: 0 скачать, 1 подпись, 2 поставить. */
type Steps = { at: 0 | 1 | 2; bad?: boolean };

function StepTrack({ at, bad }: Steps) {
  const names = ["Скачать", "Подпись", "Поставить"];
  return (
    <ol className="flex items-center pb-2.5 pl-[53px] pr-3.5 max-[360px]:pl-3.5" aria-label="Этапы обновления">
      {names.map((n, i) => {
        const state = i < at ? "done" : i === at ? (bad ? "bad" : "cur") : "next";
        return (
          <li key={n} className={`flex items-center ${i < 2 ? "flex-1" : ""}`} aria-current={i === at ? "step" : undefined}>
            <span
              className={`flex items-center gap-1.5 whitespace-nowrap text-[11px] ${
                state === "done"
                  ? "text-vb-silver-dim"
                  : state === "cur"
                    ? "text-vb-fg"
                    : state === "bad"
                      ? "text-vb-loss"
                      : "text-vb-silver-faint"
              }`}
            >
              <span
                className={`grid h-4 w-4 place-items-center rounded-full text-[10px] ${
                  state === "done"
                    ? "bg-vb-emerald/25 text-vb-emerald"
                    : state === "cur"
                      ? "ring-[1.5px] ring-inset ring-vb-emerald"
                      : state === "bad"
                        ? "ring-[1.5px] ring-inset ring-vb-loss"
                        : "ring-1 ring-inset ring-vb-border-strong"
                }`}
              >
                {state === "done" ? <Check className="h-2.5 w-2.5" strokeWidth={3} /> : state === "bad" ? "!" : null}
              </span>
              {n}
            </span>
            {i < 2 && <span className={`mx-[7px] h-px min-w-1.5 flex-1 ${i < at ? "bg-vb-emerald-dim" : "bg-vb-border"}`} />}
          </li>
        );
      })}
    </ol>
  );
}

interface RowProps {
  tone: Tone;
  icon: LucideIcon;
  spin?: boolean;
  title: string;
  /** Под заголовком: версия или короткое пояснение. */
  sub?: string | null;
  subTone?: "warn" | "loss";
  /** Пояснение «почему через Clod Helper» под «?». */
  why?: string;
  /** Кнопка в строке (одна) или ряд кнопок под ней. */
  action?: ReactNode;
  below?: ReactNode;
  steps?: Steps;
  /** Скачивание: сделано и всего, байты. */
  bytes?: { done: number; total: number };
  /** Тонкая бегущая линия по нижнему краю: идёт работа без этапов. */
  running?: boolean;
  status?: boolean;
}

function UpdateRow(p: RowProps) {
  const [whyOpen, setWhyOpen] = useState(false);
  const Icon = p.spin ? Loader2 : p.icon;
  const pct = p.bytes && p.bytes.total > 0 ? Math.min(100, Math.round((p.bytes.done / p.bytes.total) * 100)) : null;
  return (
    <div className="px-4 pb-3" data-testid="claude-update">
      <div className="relative overflow-hidden rounded-xl bg-vb-surface-2/50">
        <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
          <div className="flex min-w-0 flex-1 items-center gap-[11px]">
            <span
              className={`grid h-7 w-7 shrink-0 place-items-center rounded-full ${ICON_TONE[p.tone]}`}
              aria-hidden="true"
            >
              <Icon className={`h-4 w-4 ${p.spin ? "animate-spin" : ""}`} strokeWidth={1.8} />
            </span>
            <span className="min-w-0">
              <span className="flex items-center gap-1.5">
                <span role={p.status ? "status" : undefined} className="text-[13px] text-vb-fg">
                  {p.title}
                </span>
                {p.why && (
                  <button
                    type="button"
                    title={p.why}
                    aria-label="Почему через Clod Helper"
                    aria-expanded={whyOpen}
                    onClick={() => setWhyOpen((o) => !o)}
                    className="grid h-[15px] w-[15px] shrink-0 place-items-center rounded-full text-[10px] leading-none text-vb-silver-faint ring-1 ring-inset ring-vb-border-strong hover:text-vb-fg"
                  >
                    ?
                  </button>
                )}
              </span>
              {p.sub && (
                <span
                  className={`block text-[11px] leading-snug ${
                    p.subTone === "loss" ? "text-vb-loss" : p.subTone === "warn" ? "text-vb-warn" : "text-vb-silver-faint"
                  }`}
                >
                  {p.sub}
                </span>
              )}
            </span>
          </div>
          {p.action}
        </div>
        {whyOpen && p.why && (
          <p className="-mt-1 pb-2.5 pl-[53px] pr-3.5 text-[11px] leading-snug text-vb-silver-faint">{p.why}</p>
        )}
        {p.steps && <StepTrack {...p.steps} />}
        {pct !== null && p.bytes && (
          <>
            <div className="mb-1.5 ml-[53px] mr-3.5 h-1 overflow-hidden rounded-full bg-vb-border max-[360px]:ml-3.5">
              <div className="h-full rounded-full bg-vb-emerald transition-[width]" style={{ width: `${pct}%` }} />
            </div>
            <div className="flex justify-between pb-2.5 pl-[53px] pr-3.5 text-[11px] text-vb-silver-faint max-[360px]:pl-3.5">
              <span>
                {mb(p.bytes.done)} из {mb(p.bytes.total)} МБ
              </span>
              <span className="font-mono text-[10.5px]">{pct}%</span>
            </div>
          </>
        )}
        {p.below && <div className="flex flex-wrap justify-end gap-1.5 px-3.5 pb-2.5">{p.below}</div>}
        {p.running && (
          <div className="absolute inset-x-0 bottom-0 h-0.5 overflow-hidden" aria-hidden="true">
            <div className="h-full w-1/3 animate-[claude-upd-run_1.4s_ease-in-out_infinite] bg-vb-emerald motion-reduce:animate-none" />
          </div>
        )}
      </div>
    </div>
  );
}

/* ───────── macOS ───────── */

export function ClaudeUpdateSection() {
  const [info, setInfo] = useState<ClaudeUpdateInfo | null>(null);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [checking, setChecking] = useState(true);
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [progress, setProgress] = useState<ClaudeUpdateProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** На каком этапе сорвалась подготовка (загрузка или подпись). */
  const [failedAt, setFailedAt] = useState<0 | 1>(0);
  const [version, setVersion] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setInterval> | null>(null);
  const lastStage = useRef<ClaudeUpdateProgress["stage"] | null>(null);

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
    const un = listen<ClaudeUpdateProgress>("claude-update:progress", (e) => {
      lastStage.current = e.payload.stage;
      setProgress(e.payload);
    });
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
    lastStage.current = null;
    setPhase({ kind: "preparing" });
    try {
      const p = await claudeUpdatePrepare();
      setVersion(p.version);
      if (p.next === "install") await apply("closed");
      else if (p.next === "countdown") startCountdown();
      else setPhase({ kind: "ask", activity: p.activity });
    } catch (e) {
      setFailedAt(lastStage.current === "verify" ? 1 : 0);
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

  const ver = version ?? info?.latest ?? "";
  const waitOrNow = (
    <>
      <button type="button" className={btn} onClick={() => void wait()}>
        Подождать
      </button>
      <button type="button" className={btnSoft} onClick={() => void apply("now")}>
        Обновить сейчас
      </button>
    </>
  );

  if (phase.kind === "preparing") {
    const p = progress;
    if (p?.stage === "download" && p.total > 0)
      return <UpdateRow tone="busy" icon={ArrowDownToLine} title="Скачиваю обновление" steps={{ at: 0 }} bytes={p} />;
    if (p?.stage === "verify")
      return <UpdateRow tone="busy" icon={ShieldCheck} spin title="Проверяю подпись Anthropic" steps={{ at: 1 }} />;
    return <UpdateRow tone="busy" icon={Loader2} spin title="Готовлю обновление" steps={{ at: 0 }} />;
  }
  if (phase.kind === "installing") {
    const title =
      progress?.stage === "close" ? "Закрываю Claude" : progress?.stage === "launch" ? "Открываю Claude" : "Ставлю новую версию";
    return <UpdateRow tone="busy" icon={Loader2} spin title={title} steps={{ at: 2 }} />;
  }
  if (phase.kind === "countdown") {
    return (
      <UpdateRow
        tone="accent"
        icon={Clock}
        status
        title={`Закрою Claude через ${phase.left} с`}
        sub={`Сейчас в нём тихо. Поставлю ${ver || "обновление"} и открою снова`}
        steps={{ at: 2 }}
        below={
          <button type="button" className={btn} onClick={cancelCountdown}>
            Отмена
          </button>
        }
      />
    );
  }
  if (phase.kind === "ask") {
    const work = describeWork(phase.activity);
    return (
      <UpdateRow
        tone="warn"
        icon={CirclePause}
        status
        title="В Claude идёт работа"
        sub={`${work ? `${cap(work)}. ` : ""}Если обновить сейчас, работа прервётся, переписка сохранится`}
        steps={{ at: 2 }}
        below={waitOrNow}
      />
    );
  }
  if (phase.kind === "ready") {
    return (
      <UpdateRow
        tone={error ? "warn" : "accent"}
        icon={error ? CirclePause : ShieldCheck}
        title="Обновление скачано и проверено"
        sub={error ?? (ver ? `Версия ${ver}` : null)}
        subTone={error ? "warn" : undefined}
        steps={{ at: 2 }}
        below={waitOrNow}
      />
    );
  }
  if (phase.kind === "waiting") {
    const quiet = progress?.stage === "wait" ? Math.round(progress.done) : 0;
    return (
      <UpdateRow
        tone="busy"
        icon={Clock}
        title="Поставлю, когда в Claude станет тихо"
        sub={`${quiet > 0 ? `Тихо ${quiet} с из ${QUIET_S}` : "Жду 2 минуты тишины"}. Или закройте Claude сами`}
        steps={{ at: 2 }}
        below={
          <button type="button" className={btn} onClick={() => void cancelWait()}>
            Отменить
          </button>
        }
      />
    );
  }
  if (phase.kind === "done") {
    const r = phase.result;
    return r.launch_error ? (
      <UpdateRow
        tone="warn"
        icon={Check}
        title="Claude обновлён, но не открылся"
        sub={`${r.version}. Откройте его сами: ${r.launch_error}`}
      />
    ) : (
      <UpdateRow tone="ok" icon={Check} title="Claude обновлён" sub={`${r.version}${r.relaunched ? ", открыт через прокси" : ""}`} />
    );
  }
  // Подготовка сорвалась: видно, на каком этапе.
  if (error) {
    const sign = failedAt === 1;
    // «Claude из загрузки не прошёл проверку (подписан не Anthropic) - не ставлю» -> «Подписан не Anthropic…»,
    // «Загрузка Claude не удалась: сервер не отвечает» -> «Сервер не отвечает».
    const why = sign ? /\(([^)]+)\)/.exec(error)?.[1] : null;
    const short = why
      ? `${cap(why)}. Ничего не ставлю, Claude не тронут`
      : cap(error.replace(/^Загрузка Claude не удалась: /, ""));
    return (
      <UpdateRow
        tone={sign ? "loss" : "warn"}
        icon={sign ? ShieldX : TriangleAlert}
        title={sign ? "Обновление не прошло проверку" : "Обновление не скачалось"}
        sub={short}
        subTone={sign ? "loss" : undefined}
        steps={{ at: failedAt, bad: true }}
        action={
          <button type="button" className={btn} onClick={() => void update()}>
            Повторить
          </button>
        }
      />
    );
  }
  if (checking) return <UpdateRow tone="busy" icon={Loader2} spin title="Проверяю обновления" />;
  if (checkError) {
    return (
      <UpdateRow
        tone="warn"
        icon={TriangleAlert}
        title="Не удалось проверить обновления"
        sub={checkError}
        action={
          <button type="button" className={btn} onClick={() => void check()}>
            Повторить
          </button>
        }
      />
    );
  }
  if (info?.available) {
    return (
      <UpdateRow
        tone="accent"
        icon={ArrowDownToLine}
        title="Есть новая версия"
        sub={`${info.latest}${info.installed ? `, у вас ${info.installed}` : ""}`}
        why={WHY_MAC}
        action={
          <button type="button" className={btnPrimary} onClick={() => void update()}>
            Обновить
          </button>
        }
      />
    );
  }
  if (info) return <UpdateRow tone="ok" icon={Check} title="Последняя версия" sub={info.installed || null} />;
  return null;
}

/**
 * Windows и Ubuntu: то же «Обновление Claude Desktop», но без своей установки.
 * - Windows, Claude из Microsoft Store: обновляет сам Store (с серверов
 *   Microsoft, защита от утечек их не трогает) - открываем его обновления.
 * - Windows, установщик с сайта: его обновления идут мимо прокси и не
 *   проходят - предлагаем версию из Store.
 * - Ubuntu: apt идёт напрямую, мимо прокси - обновляем через мост. Версию
 *   программа здесь не проверяет, поэтому кнопка видна всегда.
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

  if (kind === "store") {
    return (
      <UpdateRow
        tone={error ? "warn" : "ok"}
        icon={error ? TriangleAlert : Store}
        title={error ? "Не открылся Microsoft Store" : "Обновляет Microsoft Store"}
        sub={error ? "Откройте его сами: «Загрузки и обновления»" : "Новые версии приходят сами"}
        action={
          <button type="button" className={btnLink} onClick={() => void run()}>
            {error ? "Повторить" : "Открыть Store"}
          </button>
        }
      />
    );
  }
  if (kind === "installer") {
    return (
      <UpdateRow
        tone="warn"
        icon={TriangleAlert}
        title="Обновления до Claude не доходят"
        sub={error ?? "Версия с сайта ищет их мимо прокси. Версия из Microsoft Store обновляется без сбоев"}
        below={
          <button type="button" className={btn} onClick={() => void run()}>
            Найти в Store
          </button>
        }
      />
    );
  }

  // Ubuntu
  if (busy) return <UpdateRow tone="busy" icon={Loader2} spin title="Обновляю через мост" sub="Введите пароль в окне системы" running />;
  if (done) return <UpdateRow tone="ok" icon={Check} title="Claude обновлён" sub={done} />;
  const retry = (
    <button type="button" className={btn} onClick={() => void run()}>
      Повторить
    </button>
  );
  if (error) {
    const noPass = error.includes("пароль не введён");
    const open = error.startsWith("Claude открыт");
    return (
      <UpdateRow
        tone={noPass ? "muted" : "warn"}
        icon={noPass ? Lock : TriangleAlert}
        title={noPass ? "Обновление отменено" : open ? "Claude открыт" : "Не удалось обновить Claude"}
        sub={noPass ? "Пароль не введён" : open ? "Закройте его и повторите" : cap(error.replace(/^Не удалось обновить Claude: /, ""))}
        action={retry}
      />
    );
  }
  return (
    <UpdateRow
      tone="muted"
      icon={Package}
      title="Обновление через мост"
      sub="Claude нужно закрыть, система спросит пароль"
      why={WHY_APT}
      action={
        <button type="button" className={btn} onClick={() => void run()}>
          Обновить
        </button>
      }
    />
  );
}
