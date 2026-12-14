import { useEffect, useId, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Check, Loader2, TriangleAlert } from "lucide-react";
import { Button } from "./Button";
import { ConfirmRow, InPlaceConfirm } from "./ConfirmStrip";
import { useStatus } from "../lib/status";
import { isMac } from "../lib/platform";
import { cn } from "../lib/cn";
import {
  ADMIN_PARTS,
  SHOW_EVENT,
  openRewizard,
  refreshRestoreState,
  restoreRun,
  takeShowRestore,
  useSwitchedOff,
  wantsShowRestore,
  type RestorePart,
  type RestoreReport,
  type RestoreState,
  type RestoreStep,
} from "../lib/restore";

/** Названия частей - как в разделах программы. */
const LABEL: Record<RestorePart, string> = {
  claude_policy: "Прокси в Claude Desktop",
  leak_guard: "Защита от утечек",
  browsers: "Прокси в настройках браузеров",
  killswitch: "Старая блокировка прямого выхода",
  system_pac: "Сайты во всех браузерах",
  env: "Прокси для терминала и VS Code",
  autostart: "Открывать при входе",
  bridge: "Мост",
  task: "Мост запускается сам",
};

/** Внутри фразы «Осталось: <части>» - что именно осталось включённым. */
const LEFT: Record<RestorePart, string> = {
  claude_policy: "прокси в Claude Desktop",
  leak_guard: "защита от утечек",
  browsers: "прокси в настройках браузеров",
  killswitch: "старая блокировка прямого выхода",
  system_pac: "сайты во всех браузерах",
  env: "прокси для терминала и VS Code",
  autostart: "открытие при входе",
  bridge: "мост работает",
  task: "мост запускается сам",
};

const GENERIC = "Не получилось, попробуйте ещё раз";

/** Русский текст от программы - как есть (без хвоста «(os error N)»), остальное - общий. */
function humanError(e: unknown): string {
  const raw = typeof e === "string" ? e : e instanceof Error ? e.message : "";
  if (/[^\s/@]+:[^\s/@]*@/.test(raw)) return GENERIC;
  const s = raw.replace(/\s*\(os error \d+\)/gi, "").trim();
  if (/[а-яё]/i.test(s) && !/os error/i.test(s)) return s;
  return GENERIC;
}

function stateWord(s: RestoreStep): string {
  if (s.state === "kept") return "оставлено";
  if (s.state === "failed") return "не вышло";
  return s.part === "bridge" ? "остановлен" : "снято";
}

function sinceText(ms: number | null): string {
  if (!ms) return "";
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleDateString("ru-RU", { day: "numeric", month: "long" });
}

function inlineList(parts: RestorePart[]): string {
  return parts.map((p) => LEFT[p]).join(", ");
}

/**
  Что дальше, когда программа отключена: удалить или включить снова. Мастер
  возвращает мост, переменные и Claude Desktop. Браузер он сам не включает:
  на «Готово» спрашивает кнопкой «Включить», она включает режим, выбранный в
  «Сайтах» («Во всех браузерах» или только в выбранных - с теми же
  браузерами, что были до отключения). Строка браузера на «Готово» есть только
  при успешной проверке (StepDone, !needOther), поэтому обещание - с «если»,
  а на неудачу - куда идти самому. «Всегда через мост» у отдельных
  браузеров и открытие при входе мастер не возвращает - про них отдельно
  (про «Всегда через мост» - с «если»: было ли оно, отметка не помнит).
*/
function afterOff(removed: RestorePart[], shortcuts: boolean, allRemoved: boolean): string[] {
  const out: string[] = [];
  if (shortcuts) out.push("Ярлыки с «(proxy)» в названии без программы не работают, их можно удалить");
  if (allRemoved) out.push("Программу можно удалить обычным способом");
  out.push("«Включить снова» откроет мастер: он вернёт мост, терминал и Claude Desktop");
  out.push(
    "Сайты в браузере мастер сам не включает: если всё заработает, в конце спросит, и «Включить» вернёт режим, выбранный в «Сайтах». Иначе включите их там же",
  );
  const browsers = removed.includes("browsers");
  const login = removed.includes("autostart");
  if (browsers) out.push("Если у браузеров было «Всегда через мост», включите его снова в «Приложениях»");
  if (login) out.push("Открытие при входе мастер не включает: оно в «Настройках»");
  return out;
}

/** Итог показывается и после ухода на другую вкладку. */
let lastReport: RestoreReport | null = null;

/*
  «Настройки» - «Отключить Clod Helper и вернуть как было». Снимает прокси и
  защиту, которые программа ставила в систему (политика Claude Desktop,
  защита от утечек, браузеры, переменные прокси, «Сайты во всех браузерах»,
  открытие при входе, мост и его автозапуск). Сначала строка становится
  вопросом; итог - по каждой части простыми словами, и что делать
  дальше. Включить снова - через мастер (про браузер он спросит на «Готово»).
*/
export function RestoreCard({ onDone }: { onDone?: () => void }) {
  const { refresh } = useStatus();
  const state = useSwitchedOff();
  const reduce = !!useReducedMotion();
  const titleId = useId();
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [report, setReport] = useState<RestoreReport | null>(() => lastReport);
  const sectionRef = useRef<HTMLElement>(null);
  const resultRef = useRef<HTMLDivElement>(null);

  // Программу включили снова (мастер, «Запустить») - прежний итог больше не правда.
  useEffect(() => {
    if (state && !state.off && report?.off) {
      lastReport = null;
      setReport(null);
    }
  }, [state, report]);

  // Полоса «не всё снято» просит показать раздел (он в самом низу «Настроек»).
  // Раздел только что открылся - ждём, пока он встанет на место. Просьба
  // забирается, только когда показ сделан.
  const reduceRef = useRef(reduce);
  reduceRef.current = reduce;
  useEffect(() => {
    let t = 0;
    const show = () => {
      if (!wantsShowRestore()) return;
      window.clearTimeout(t);
      t = window.setTimeout(() => {
        if (!takeShowRestore()) return;
        const still = reduceRef.current;
        sectionRef.current?.scrollIntoView({ block: "center", behavior: still ? "auto" : "smooth" });
      }, 320);
    };
    show();
    window.addEventListener(SHOW_EVENT, show);
    return () => {
      window.removeEventListener(SHOW_EVENT, show);
      window.clearTimeout(t);
    };
  }, []);

  // Итог появился - фокус и прокрутка к нему (кнопка, которой начинали, ушла).
  useEffect(() => {
    if (!report && !error) return;
    const t = window.setTimeout(() => {
      resultRef.current?.focus({ preventScroll: true });
      resultRef.current?.scrollIntoView({ block: "nearest", behavior: reduce ? "auto" : "smooth" });
    }, reduce ? 60 : 280);
    return () => window.clearTimeout(t);
  }, [report, error, reduce]);

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await restoreRun();
      lastReport = r;
      setReport(r);
      if (r.off) void refreshRestoreState();
      void refresh().catch(() => {});
      onDone?.();
    } catch (e) {
      setError(humanError(e));
    } finally {
      setConfirm(false);
      setBusy(false);
    }
  };

  const off = !!state?.off;
  const fade = reduce
    ? { initial: { opacity: 0 }, animate: { opacity: 1 }, transition: { duration: 0.15 } }
    : { initial: { opacity: 0, y: 4 }, animate: { opacity: 1, y: 0 }, transition: { duration: 0.22, ease: [0.22, 1, 0.36, 1] as const } };

  return (
    <section ref={sectionRef} aria-labelledby={titleId} className="mt-6 scroll-my-4">
      <h2 id={titleId} className="mb-1.5 px-1 text-[11px] font-medium text-vb-silver-faint">
        Вернуть как было
      </h2>
      <div className="surface-card relative isolate p-4">
        {/* Вопрос «Отключить?» - вся карточка чуть светлее, до краёв, как
            строка-вопрос в списках (а не плашка внутри отступов). */}
        <span
          aria-hidden
          className={cn(
            "pointer-events-none absolute inset-0 -z-10 rounded-[9px] bg-vb-surface-2/50 opacity-0 transition-opacity duration-150 motion-reduce:transition-none",
            confirm && !report && !(off && state) && "opacity-100",
          )}
        />
        <AnimatePresence initial={false} mode="wait">
          {report ? (
            <motion.div key="report" {...fade} ref={resultRef} tabIndex={-1} role="status" className="scroll-my-4 outline-none">
              <Result report={report} removedBefore={state?.removed ?? []} busy={busy} onAgain={() => void run()} />
            </motion.div>
          ) : off && state ? (
            <motion.div key="off" {...fade}>
              <OffNote state={state} busy={busy} onAgain={() => void run()} />
            </motion.div>
          ) : (
            <motion.div key="idle" {...fade}>
              {/* Строка сама становится вопросом - как подтверждения в других разделах. */}
              <InPlaceConfirm
                ask={
                  confirm && (
                    <ConfirmRow
                      text="Отключить Clod Helper?"
                      note={`Всё пойдёт напрямую. ${isMac ? "macOS может спросить пароль" : "Windows может спросить разрешение администратора"}`}
                      wrap
                      confirmLabel="Отключить"
                      busy={busy}
                      onConfirm={() => void run()}
                      onCancel={() => setConfirm(false)}
                    />
                  )
                }
              >
                <div className="flex items-center justify-between gap-4">
                  <div className="min-w-0">
                    <div className="text-[13px] text-vb-fg">Отключить Clod Helper</div>
                    <div className="text-[12px] leading-snug text-vb-silver-faint">
                      Снимет настройки прокси и защиту, которые программа ставила в систему. Список прокси и сайтов в ней
                      останется
                    </div>
                  </div>
                  <Button variant="secondary" size="sm" className="shrink-0" onClick={() => setConfirm(true)} disabled={busy}>
                    Отключить
                  </Button>
                </div>
              </InPlaceConfirm>
              {busy && (
                <p role="status" className="mt-2 text-[12px] text-vb-silver-dim">
                  Отключаю…
                </p>
              )}
            </motion.div>
          )}
        </AnimatePresence>
        {error && (
          <div ref={report ? undefined : resultRef} tabIndex={-1} role="alert" className="mt-3 scroll-my-4 outline-none">
            <p className="text-[12px] leading-snug text-vb-loss">{error}</p>
          </div>
        )}
      </div>
    </section>
  );
}

/** Отключено раньше (окно открыли заново): что это значит, что осталось и как включить. */
function OffNote({ state, busy, onAgain }: { state: RestoreState; busy: boolean; onAgain: () => void }) {
  const when = sinceText(state.since);
  const left = state.left;
  return (
    <div>
      <p className="text-[13px] text-vb-fg">
        Clod Helper отключён{when ? ` с ${when}` : ""}
        {left.length ? ", но не всё снято" : ""}
      </p>
      <p className="mt-0.5 text-[12px] leading-snug text-vb-silver-faint">
        {left.length ? `Осталось: ${inlineList(left)}` : "Ничего не меняет в системе, мост не запускается"}
      </p>
      <ul className="mt-2 space-y-0.5 text-[12px] leading-snug text-vb-silver-dim">
        {afterOff(state.removed, state.shortcuts, left.length === 0).map((t) => (
          <li key={t}>{t}</li>
        ))}
      </ul>
      <div className="mt-3 flex flex-wrap gap-2">
        {left.length > 0 && (
          <Button variant="secondary" size="sm" onClick={onAgain} disabled={busy}>
            {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
            Снять остатки
          </Button>
        )}
        <Button variant={left.length ? "ghost" : "secondary"} size="sm" onClick={openRewizard} disabled={busy}>
          Включить снова
        </Button>
        {left.length === 0 && (
          <Button variant="ghost" size="sm" onClick={onAgain} disabled={busy}>
            {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
            Проверить и снять остатки
          </Button>
        )}
      </div>
    </div>
  );
}

function Result({
  report,
  removedBefore,
  busy,
  onAgain,
}: {
  report: RestoreReport;
  /** Что было снято прошлыми запусками (из отметки). */
  removedBefore: RestorePart[];
  busy: boolean;
  onAgain: () => void;
}) {
  const failed = report.steps.filter((s) => s.state === "failed");
  const done = (p: RestorePart) => report.steps.some((s) => s.part === p && s.state === "done");
  const leftAdmin = failed.filter((s) => ADMIN_PARTS.includes(s.part)).map((s) => s.part);
  // Переменные прокси не снялись: мост оставлен ради терминала.
  const envLeft = !leftAdmin.length && failed.some((s) => s.part === "env");

  let head: string;
  let tone: "ok" | "warn" | "loss";
  if (report.cancelled) {
    head = "Разрешение не дано, ничего не снято";
    tone = "warn";
  } else if (!report.off) {
    head = "Не всё снялось, отключение остановлено";
    tone = "loss";
  } else if (failed.length || report.error) {
    head = "Clod Helper отключён, но не всё снято";
    tone = "warn";
  } else {
    head = "Clod Helper отключён";
    tone = "ok";
  }

  const next: string[] = [];
  if (report.off) {
    if (report.claude_running && done("claude_policy")) next.push("Перезапустите Claude Desktop: до перезапуска он держит прежнюю настройку");
    if (done("env")) next.push("Откройте заново терминал и редактор кода");
    if (done("browsers") || done("system_pac")) next.push("Перезапустите браузеры");
    if (report.telegram) next.push("В Telegram выключите прокси в настройках соединения, если включали его там");
    const removed = [...removedBefore, ...report.steps.filter((s) => s.state === "done").map((s) => s.part)];
    next.push(...afterOff(removed, report.shortcuts, failed.length === 0));
  }

  return (
    <div>
      <p className="flex items-start gap-2 text-[13px] text-vb-fg">
        {tone === "ok" ? (
          <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-vb-emerald" aria-hidden />
        ) : (
          <TriangleAlert className={cn("mt-0.5 h-3.5 w-3.5 shrink-0", tone === "warn" ? "text-vb-warn" : "text-vb-loss")} aria-hidden />
        )}
        <span>{head}</span>
      </p>

      {report.cancelled && (
        <p className="mt-1 pl-[22px] text-[12px] leading-snug text-vb-silver-dim">
          {leftAdmin.length ? `Осталось как было: ${inlineList(leftAdmin)}. ` : ""}
          Мост работает дальше, иначе эти приложения остались бы без сети
        </p>
      )}
      {!report.cancelled && !report.off && (
        <p className="mt-1 pl-[22px] text-[12px] leading-snug text-vb-silver-dim">
          {envLeft
            ? "Мост работает дальше, иначе терминал и редактор кода остались бы без сети"
            : "Мост работает дальше, иначе приложения с прокси остались бы без сети"}
        </p>
      )}

      {!report.cancelled && report.steps.length > 0 && (
        <ul className="mt-2.5 divide-y divide-vb-border/60 rounded-lg border border-vb-border/60" aria-label="Что сделано">
          {report.steps.map((s) => (
            <li key={s.part} className="px-3 py-1.5">
              <div className="flex items-center justify-between gap-3 text-[12px]">
                <span className="min-w-0 text-vb-silver">{LABEL[s.part]}</span>
                <span
                  className={cn(
                    "shrink-0",
                    s.state === "done" ? "text-vb-silver-faint" : s.state === "failed" ? "text-vb-loss" : "text-vb-silver-dim",
                  )}
                >
                  {stateWord(s)}
                </span>
              </div>
              {s.state === "failed" && s.error && (
                <p className="mt-0.5 text-[11px] leading-snug text-vb-silver-faint">{humanError(s.error)}</p>
              )}
            </li>
          ))}
        </ul>
      )}
      {report.off && report.steps.length === 0 && (
        <p className="mt-1 pl-[22px] text-[12px] leading-snug text-vb-silver-faint">В системе ничего не было включено</p>
      )}
      {report.error && <p className="mt-2 text-[12px] leading-snug text-vb-loss">{humanError(report.error)}</p>}

      {report.off && (
        <div className="mt-3">
          <p className="text-[11px] font-medium text-vb-silver-faint">Что дальше</p>
          <ul className="mt-1 space-y-0.5 text-[12px] leading-snug text-vb-silver-dim">
            {next.map((t) => (
              <li key={t}>{t}</li>
            ))}
          </ul>
        </div>
      )}

      <div className="mt-3 flex flex-wrap gap-2">
        {report.off ? (
          <>
            <Button variant="secondary" size="sm" onClick={openRewizard} disabled={busy}>
              Включить снова
            </Button>
            {(failed.length > 0 || report.error) && (
              <Button variant="ghost" size="sm" onClick={onAgain} disabled={busy}>
                {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
                Повторить
              </Button>
            )}
          </>
        ) : (
          <Button variant="secondary" size="sm" onClick={onAgain} disabled={busy}>
            {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
            Попробовать снова
          </Button>
        )}
      </div>
    </div>
  );
}
