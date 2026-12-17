import { useCallback, useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { AlertCircle, CheckCircle2, ChevronDown, Circle, HelpCircle, Loader2, MinusCircle } from "lucide-react";
import { Button } from "./Button";
import { ReportDialog } from "./ReportDialog";
import { openVpnHelp } from "./VpnHelp";
import { openHappHelp, openTunHelp } from "./vpnRoute/RouteDialogs";
import { claudeProxyEnable, setGlobalProxyEnv, shimRestart, shimStart } from "../lib/api";
import {
  STEP_ORDER,
  STEP_TITLES,
  conclusion,
  reportText,
  runChecks,
  type StepAction,
  type StepId,
  type StepView,
} from "../lib/checkSteps";
import { useStatus } from "../lib/status";
import { openRewizard } from "../lib/restore";
import { openRouteNext } from "../lib/vpnRoute";
import { setProxyIntent } from "../lib/proxyCause";
import { useDialogFocus } from "../lib/useDialogFocus";
import { cn } from "../lib/cn";
import type { AppView } from "../lib/types";

/*
  «Claude не работает?»: окно «Проверка по шагам». Открывается с «Обзора» и из
  «Настроек» (openCheckSteps), шаги идут сверху вниз; первый сломанный раскрыт
  и сразу предлагает одно действие.
*/

const OPEN_EVENT = "clod:check-steps";

/** Открыть окно из любого места главного окна. */
export function openCheckSteps() {
  window.dispatchEvent(new Event(OPEN_EVENT));
}

/** Что сказать человеку, если действие не вышло (подробности - только в отчёте). */
const ACTION_FAIL: Record<StepAction["kind"], string> = {
  startBridge: "Мост не запустился. Попробуйте ещё раз или нажмите «Сообщить о проблеме».",
  restartBridge: "Мост не перезапустился. Попробуйте ещё раз или нажмите «Сообщить о проблеме».",
  connect: "Не получилось подключить. Попробуйте ещё раз или нажмите «Сообщить о проблеме».",
  openProxies: "",
  addProxy: "",
  openApps: "",
  vpnHelp: "",
  rewizard: "",
  routeSettings: "",
  tunHelp: "",
  happHelp: "",
};

const WAITING: Record<StepId, StepView> = Object.fromEntries(
  STEP_ORDER.map((id) => [id, { state: "wait", summary: "" } as StepView]),
) as Record<StepId, StepView>;

export function CheckStepsHost({ onNavigate }: { onNavigate: (v: AppView) => void }) {
  const [open, setOpen] = useState(false);
  const [report, setReport] = useState<{ open: boolean; text: string }>({ open: false, text: "" });
  // Кто открыл окно: ему вернётся фокус, когда закроется «Сообщить о проблеме».
  const opener = useRef<HTMLElement | null>(null);
  useEffect(() => {
    const show = () => {
      const a = document.activeElement;
      opener.current = a instanceof HTMLElement && a !== document.body ? a : null;
      setOpen(true);
    };
    window.addEventListener(OPEN_EVENT, show);
    return () => window.removeEventListener(OPEN_EVENT, show);
  }, []);
  const close = useCallback(() => setOpen(false), []);
  return (
    <>
      <CheckSteps
        open={open}
        onClose={close}
        onNavigate={(v) => {
          setOpen(false);
          onNavigate(v);
        }}
        onReport={(text) => {
          setOpen(false);
          setReport({ open: true, text });
        }}
      />
      <ReportDialog
        open={report.open}
        returnFocusTo={opener}
        initialText={report.text}
        onClose={() => setReport((r) => ({ ...r, open: false }))}
      />
    </>
  );
}

function CheckSteps({
  open,
  onClose,
  onNavigate,
  onReport,
}: {
  open: boolean;
  onClose: () => void;
  onNavigate: (v: AppView) => void;
  onReport: (text: string) => void;
}) {
  const reduce = useReducedMotion();
  const uid = useId();
  const { refresh } = useStatus();
  const dialogRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const backdropDown = useRef(false);
  useDialogFocus(open, dialogRef, closeRef, onClose);

  const [steps, setSteps] = useState<Record<StepId, StepView>>(WAITING);
  const [running, setRunning] = useState(false);
  const [finished, setFinished] = useState(false);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  /** Сырой текст ошибки действия: человеку не показываем, в отчёт кладём. */
  const rawError = useRef<string | null>(null);
  const listRef = useRef<HTMLOListElement>(null);
  const [more, setMore] = useState(false);
  const measure = useCallback(() => {
    const el = listRef.current;
    setMore(!!el && el.scrollHeight - el.scrollTop - el.clientHeight > 4);
  }, []);
  const gen = useRef(0);
  const latest = useRef(steps);
  /** Раскрыто руками: поверх «первая проблема раскрыта сама». */
  const [toggled, setToggled] = useState<Partial<Record<StepId, boolean>>>({});

  const start = useCallback(() => {
    const g = ++gen.current;
    setSteps(WAITING);
    latest.current = WAITING;
    setRunning(true);
    setFinished(false);
    setActionError(null);
    setToggled({});
    rawError.current = null;
    void runChecks(
      (id, v) => {
        if (gen.current !== g) return;
        latest.current = { ...latest.current, [id]: v };
        setSteps(latest.current);
      },
      () => gen.current !== g,
    ).then(() => {
      if (gen.current !== g) return;
      setRunning(false);
      setFinished(true);
    });
  }, []);

  // Открыли окно - проверка идёт сама; закрыли - устаревшая проверка бросается.
  useEffect(() => {
    if (open) start();
    else {
      gen.current++;
      setRunning(false);
    }
  }, [open, start]);

  // Высота списка меняется (раскрытие, шаги) - пересчитать тень.
  useEffect(() => {
    const el = listRef.current;
    if (!open || !el) return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    for (const c of Array.from(el.children)) ro.observe(c);
    measure();
    return () => ro.disconnect();
  }, [open, measure, steps]);

  const result = finished ? conclusion(steps) : null;

  const act = async (a: StepAction) => {
    setActionError(null);
    if (a.kind === "openProxies") return onNavigate("proxies");
    if (a.kind === "addProxy") {
      setProxyIntent({ kind: "add", ...(a.primary ? { primary: true } : {}) });
      return onNavigate("proxies");
    }
    if (a.kind === "openApps") return onNavigate("apps");
    if (a.kind === "vpnHelp") {
      onClose();
      return openVpnHelp();
    }
    // Запасной путь к прокси: раздел в «Настройках» (открыт, фокус на нём) и его окна.
    if (a.kind === "routeSettings") {
      openRouteNext();
      return onNavigate("settings");
    }
    if (a.kind === "tunHelp") {
      onClose();
      return openTunHelp(a.vpn);
    }
    if (a.kind === "happHelp") {
      onClose();
      return openHappHelp();
    }
    // Программа отключена: включают мастером (он вернёт и терминал, и Claude
    // Desktop), а не одним запуском моста.
    if (a.kind === "rewizard") {
      onClose();
      return openRewizard();
    }
    setBusy(true);
    // Окно закрыли или проверку перезапустили, пока шло действие - дальше не продолжаем.
    const g = gen.current;
    try {
      if (a.kind === "startBridge") await shimStart();
      else if (a.kind === "restartBridge") await shimRestart();
      else {
        if (a.desktop) await claudeProxyEnable();
        if (a.env) await setGlobalProxyEnv();
      }
      await refresh();
      if (gen.current === g) start();
    } catch (e) {
      if (gen.current === g) {
        rawError.current = String(e);
        setActionError(ACTION_FAIL[a.kind]);
      }
    } finally {
      setBusy(false);
    }
  };

  // «Шаг 2 из 7» пока идёт проверка: строка шага уже говорит «Проверяю…».
  const stepNo = STEP_ORDER.findIndex((id) => steps[id].state === "run") + 1 || STEP_ORDER.filter((id) => steps[id].state !== "wait").length || 1;
  const progress = `Шаг ${stepNo} из ${STEP_ORDER.length}`;

  const ease = [0.22, 1, 0.36, 1] as const;
  const firstBad = result?.firstBad ?? STEP_ORDER.find((id) => steps[id].state === "bad") ?? null;

  return createPortal(
    <AnimatePresence>
      {open && (
        <motion.div
          key="check-steps"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1, transition: { duration: 0.2, ease: "easeOut" } }}
          exit={{ opacity: 0, transition: { duration: 0.15, ease: "easeIn" } }}
          className="fixed inset-x-0 bottom-0 top-9 z-[85] flex items-center justify-center bg-black/55 p-5 backdrop-blur-[6px]"
          onMouseDown={(e) => {
            backdropDown.current = e.target === e.currentTarget;
          }}
          onClick={(e) => {
            if (e.target === e.currentTarget && backdropDown.current) onClose();
            backdropDown.current = false;
          }}
        >
          <motion.div
            ref={dialogRef}
            initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
            animate={{ opacity: 1, scale: 1, transition: { duration: 0.2, ease } }}
            exit={reduce ? { opacity: 0, transition: { duration: 0.15 } } : { opacity: 0, scale: 0.97, transition: { duration: 0.15, ease: "easeIn" } }}
            role="dialog"
            aria-modal="true"
            aria-labelledby={`${uid}-title`}
            className="flex max-h-full w-full max-w-[500px] flex-col overflow-hidden rounded-2xl border border-vb-border bg-vb-surface shadow-[0_24px_64px_rgba(0,0,0,0.6)]"
          >
            <div className="px-5 pb-2.5 pt-4">
              <h2 id={`${uid}-title`} className="text-[17px] font-semibold tracking-[-0.01em] text-vb-fg">
                Проверка по шагам
              </h2>
              <p className="mt-1 text-[12px] text-vb-silver-faint">Ищу, где ломается связь Claude с интернетом</p>
            </div>

            <div className="relative flex min-h-0 flex-1 flex-col border-y border-vb-border/60">
            <ol
              ref={listRef}
              onScroll={measure}
              className="min-h-0 flex-1 divide-y divide-vb-border/60 overflow-y-auto px-2"
            >
              {STEP_ORDER.map((id) => (
                <StepRow
                  key={id}
                  id={id}
                  view={steps[id]}
                  expanded={toggled[id] ?? (id === firstBad && steps[id].state === "bad")}
                  onToggle={() => setToggled((t) => ({ ...t, [id]: !(t[id] ?? id === firstBad) }))}
                  reduce={!!reduce}
                  busy={busy}
                  error={id === firstBad ? actionError : null}
                  onAction={act}
                />
              ))}
            </ol>
            {/* Список длиннее окна - снизу тень: видно, что он прокручивается. */}
            <div
              aria-hidden
              className={cn(
                "pointer-events-none absolute inset-x-0 bottom-0 h-9 bg-gradient-to-t from-vb-surface to-transparent transition-opacity duration-200",
                more ? "opacity-100" : "opacity-0",
              )}
            />
            </div>

            <div className="px-5 pb-0 pt-2.5">
              <p
                role="status"
                aria-live="polite"
                className={cn(
                  "min-h-[20px] text-[13px] font-medium leading-snug",
                  !result ? "text-vb-silver-faint" : result.partial ? "text-vb-silver" : result.ok ? "text-vb-emerald" : "text-vb-warn",
                )}
              >
                {!result ? (running ? progress : "") : result.text}
              </p>
            </div>

            <div className="flex flex-wrap items-center justify-end gap-2 px-5 pb-4 pt-2.5">
              <Button variant="ghost" size="sm" disabled={running || busy} onClick={() => start()}>
                Проверить ещё раз
              </Button>
              <Button variant="ghost" size="sm" disabled={running} onClick={() => onReport(reportText(steps, rawError.current))}>
                Сообщить о проблеме
              </Button>
              <Button ref={closeRef} variant="secondary" size="sm" onClick={onClose}>
                Закрыть
              </Button>
            </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

function StepRow({
  id,
  view,
  expanded,
  reduce,
  busy,
  error,
  onAction,
  onToggle,
}: {
  id: StepId;
  view: StepView;
  expanded: boolean;
  onToggle: () => void;
  reduce: boolean;
  busy: boolean;
  error: string | null;
  onAction: (a: StepAction) => void;
}) {
  const canToggle = view.state === "bad" && !!view.detail;
  const tone =
    view.state === "bad" ? "text-vb-warn" : view.state === "ok" ? "text-vb-silver-dim" : "text-vb-silver-faint";
  return (
    <li data-step={id} data-state={view.state} className="px-3 py-2">
      <div className="flex items-start gap-3">
        <span className="mt-px grid h-5 w-5 shrink-0 place-items-center">
          <motion.span
            key={view.state}
            initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.7 }}
            animate={{ opacity: 1, scale: 1 }}
            transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
            className="grid place-items-center"
          >
            <StateIcon state={view.state} />
          </motion.span>
        </span>
        <div className="min-w-0 flex-1">
          <Head
            as={canToggle ? "button" : "div"}
            onClick={canToggle ? onToggle : undefined}
            expanded={canToggle ? expanded : undefined}
          >
            <span
              className={cn(
                "text-[13px] font-medium",
                view.state === "wait" || view.state === "skip" || view.state === "unknown" ? "text-vb-silver-faint" : "text-vb-fg",
              )}
            >
              {STEP_TITLES[id]}
            </span>
            <span className={cn("flex items-center gap-1 text-[12px]", tone)}>
              {view.summary}
              {canToggle && (
                <ChevronDown
                  className={cn("h-3.5 w-3.5 transition-transform duration-200", expanded && "rotate-180")}
                  aria-hidden
                />
              )}
            </span>
          </Head>
          <AnimatePresence initial={false}>
            {expanded && view.detail && (
              <motion.div
                initial={reduce ? { opacity: 0 } : { opacity: 0, height: 0 }}
                animate={reduce ? { opacity: 1 } : { opacity: 1, height: "auto" }}
                exit={reduce ? { opacity: 0 } : { opacity: 0, height: 0 }}
                transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
                className="overflow-hidden"
              >
                <p className="mt-1.5 text-[12px] leading-snug text-vb-silver">{view.detail}</p>
                {view.action && (
                  <Button
                    variant="primary"
                    size="sm"
                    className="mt-2.5"
                    disabled={busy}
                    onClick={() => onAction(view.action!)}
                  >
                    {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
                    {view.action.label}
                  </Button>
                )}
                {error && (
                  <p role="alert" className="mt-2 text-[12px] leading-snug text-vb-loss">
                    {error}
                  </p>
                )}
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>
    </li>
  );
}

/** Шапка шага: у проблемы - кнопка (раскрыть пояснение), у остальных - обычная строка. */
function Head({
  as,
  onClick,
  expanded,
  children,
}: {
  as: "button" | "div";
  onClick?: () => void;
  expanded?: boolean;
  children: React.ReactNode;
}) {
  const cls = "flex w-full flex-wrap items-baseline justify-between gap-x-3 text-left";
  if (as === "button") {
    return (
      <button
        type="button"
        onClick={onClick}
        aria-expanded={expanded}
        className={cn(cls, "rounded-md focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-vb-border-strong")}
      >
        {children}
      </button>
    );
  }
  return <div className={cls}>{children}</div>;
}

function StateIcon({ state }: { state: StepView["state"] }) {
  const cls = "h-[18px] w-[18px]";
  switch (state) {
    case "run":
      return <Loader2 className={cn(cls, "animate-spin text-vb-silver")} aria-label="Идёт" />;
    case "ok":
      return <CheckCircle2 className={cn(cls, "text-vb-emerald")} aria-label="Хорошо" />;
    case "bad":
      return <AlertCircle className={cn(cls, "text-vb-warn")} aria-label="Проблема" />;
    case "unknown":
      return <HelpCircle className={cn(cls, "text-vb-silver-faint")} aria-label="Не удалось проверить" />;
    case "skip":
      return <MinusCircle className={cn(cls, "text-vb-silver-faint")} aria-label="Пропущено" />;
    default:
      return <Circle className={cn(cls, "text-vb-silver-faint/60")} aria-label="Ждёт" />;
  }
}
