import { useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Check, Loader2 } from "lucide-react";
import { Button } from "./Button";
import { telemetryReport, telemetryReportPreview } from "../lib/api";
import { cn } from "../lib/cn";

interface Props {
  open: boolean;
  onClose: () => void;
  /** Куда вернуть фокус после закрытия (кнопка, открывшая окно). */
  returnFocusTo?: React.RefObject<HTMLElement | null>;
  /** Готовый текст в поле (например, итог «Проверки по шагам»). */
  initialText?: string;
}

type Phase = "edit" | "sending" | "done" | "error";

/** Номер отчёта: 32 hex, один на открытие окна. «Повторить» шлёт тот же, сервер выбросит дубль. */
function makeNonce(): string {
  const a = new Uint8Array(16);
  crypto.getRandomValues(a);
  return Array.from(a, (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Этот текст приходит из программы, когда сервер ответил 429: повтор сегодня бесполезен. */
const LIMIT_PREFIX = "Лимит отчётов на сегодня";
/** Дольше этого отправка уже идёт запасным путём (до 20 + 20 секунд). */
const SLOW_AFTER_MS = 8000;

/** Сервер берёт до 4 КБ текста: 2000 букв кириллицей это 4000 байт. */
const TEXT_MAX = 2000;
const TEXT_WARN_AT = 1600;

/**
 * Отчёт текстом - переслать самому (Telegram, почта), если отправка не прошла.
 * Берётся тело из «Посмотреть, что уйдёт»: адреса и пароли уже вырезаны.
 * Служебный номер отчёта не нужен: по нему ничего не найти. null - тело не
 * разобрать: лучше ничего, чем текст без очистки.
 */
function reportAsText(preview: string): string | null {
  let b: { v?: unknown; os?: unknown; text?: unknown; diag?: unknown; contact?: unknown };
  try {
    b = JSON.parse(preview);
  } catch {
    return null;
  }
  if (!b || typeof b.text !== "string") return null;
  const os = b.os === "windows" ? "Windows" : b.os === "macos" ? "macOS" : typeof b.os === "string" ? b.os : "";
  const head = ["Clod Helper", typeof b.v === "string" ? b.v : ""].filter(Boolean).join(" ");
  return [
    os ? `${head}, ${os}` : head,
    "",
    "Что случилось:",
    b.text,
    ...(typeof b.contact === "string" && b.contact ? ["", `Как связаться: ${b.contact}`] : []),
    ...(typeof b.diag === "string" && b.diag ? ["", "Состояние программы:", b.diag] : []),
  ].join("\n");
}

/**
 * Текст для «Скопировать отчёт», подготовленный заранее. value: undefined -
 * ещё готовится, null - не вышло. key - что было в полях, когда готовили.
 */
interface CopyPrep {
  key: string;
  promise: Promise<string | null>;
  value?: string | null;
}

/** Поля правят после ошибки: текст готовим заново, когда человек перестанет печатать. */
const COPY_PREP_DEBOUNCE_MS = 300;

const FIELD =
  "w-full rounded-lg border border-vb-border bg-vb-bg px-3 py-2 text-[13px] text-vb-fg placeholder:text-vb-silver-faint " +
  "focus-visible:border-vb-emerald/60 focus-visible:outline-none disabled:opacity-60";

/*
  «Сообщить о проблеме»: человек пишет, что случилось, к тексту уходит
  состояние программы (адреса и пароли прокси вырезает бэкенд). Ошибка не
  стирает введённое - можно нажать «Повторить».
*/
export function ReportDialog({ open, onClose, returnFocusTo, initialText }: Props) {
  const reduce = useReducedMotion();
  const uid = useId();
  const [text, setText] = useState("");
  const [contact, setContact] = useState("");
  const [phase, setPhase] = useState<Phase>("edit");
  const [error, setError] = useState("");
  // «Посмотреть, что уйдёт»: очищенное тело отчёта.
  const [preview, setPreview] = useState<string | null>(null);
  const [previewBusy, setPreviewBusy] = useState(false);
  const [slow, setSlow] = useState(false);
  // «Скопировать отчёт» после ошибки отправки.
  const [copied, setCopied] = useState<null | "done" | "fail">(null);
  const copiedTimer = useRef(0);
  const copyPrep = useRef<CopyPrep | null>(null);
  const nonce = useRef("");
  const sending = useRef(false);
  const backdropDown = useRef(false);
  const dialogRef = useRef<HTMLDivElement>(null);
  const textRef = useRef<HTMLTextAreaElement>(null);
  const doneRef = useRef<HTMLButtonElement>(null);
  const wasOpen = useRef(false);

  useEffect(() => {
    if (open) {
      wasOpen.current = true;
      setText(initialText ?? "");
      setContact("");
      setPhase("edit");
      setError("");
      setPreview(null);
      setSlow(false);
      setCopied(null);
      copyPrep.current = null;
      nonce.current = makeNonce();
      sending.current = false;
      const t = window.setTimeout(() => textRef.current?.focus(), 60);
      return () => window.clearTimeout(t);
    }
    if (wasOpen.current) {
      wasOpen.current = false;
      returnFocusTo?.current?.focus();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, returnFocusTo]);

  useEffect(() => {
    if (phase === "done") doneRef.current?.focus();
    // Лимит на сегодня: «Повторить» нет - фокус на «Скопировать отчёт».
    if (phase === "error") {
      const box = dialogRef.current;
      (box?.querySelector<HTMLElement>("[data-retry]") ?? box?.querySelector<HTMLElement>("[data-copy]"))?.focus();
    }
  }, [phase]);

  useEffect(() => {
    if (!open) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !sending.current) {
        e.preventDefault();
        onClose();
      }
      if (e.key === "Tab" && dialogRef.current) {
        const f = Array.from(
          dialogRef.current.querySelectorAll<HTMLElement>("textarea:not([disabled]), input:not([disabled]), button:not([disabled])"),
        );
        if (!f.length) return;
        const first = f[0];
        const last = f[f.length - 1];
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [open, onClose]);

  const send = async () => {
    if (sending.current || !text.trim()) return;
    sending.current = true;
    setPhase("sending");
    setSlow(false);
    const slowTimer = window.setTimeout(() => setSlow(true), SLOW_AFTER_MS);
    try {
      await telemetryReport(text.trim(), contact.trim() || null, nonce.current);
      setPhase("done");
    } catch (e) {
      setError(typeof e === "string" && e ? e : "Не получилось отправить. Проверьте интернет и попробуйте ещё раз");
      setPhase("error");
    } finally {
      window.clearTimeout(slowTimer);
      setSlow(false);
      sending.current = false;
    }
  };

  useEffect(() => () => window.clearTimeout(copiedTimer.current), []);

  /**
   * Текст для «Скопировать отчёт» по тому, что сейчас в полях. Уже готовый
   * для тех же полей - он и есть (не вышло - пробуем заново).
   */
  const prepareCopy = (t: string, c: string): CopyPrep => {
    const body = t.trim();
    const who = c.trim() || null;
    const key = JSON.stringify([body, who]);
    const old = copyPrep.current;
    if (old && old.key === key && old.value !== null) return old;
    const prep: CopyPrep = {
      key,
      promise: telemetryReportPreview(body, who, nonce.current).then(reportAsText, () => null),
    };
    void prep.promise.then((v) => {
      prep.value = v;
    });
    copyPrep.current = prep;
    return prep;
  };

  // Отправка не прошла - текст для копирования готовим сразу, не дожидаясь
  // щелчка: WebKit (macOS) пускает в буфер обмена только прямо в обработчике
  // щелчка, а после ожидания ответа программы уже нет.
  useEffect(() => {
    if (phase !== "error") return;
    const t = window.setTimeout(() => prepareCopy(text, contact), copyPrep.current ? COPY_PREP_DEBOUNCE_MS : 0);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [phase, text, contact]);

  /** Отправить не вышло: очищенный отчёт - в буфер обмена, переслать самому. */
  const copyReport = () => {
    window.clearTimeout(copiedTimer.current);
    const session = nonce.current;
    const finish = (ok: boolean) => {
      // Окно закрыли и открыли заново - это уже не про него.
      if (nonce.current !== session) return;
      setCopied(ok ? "done" : "fail");
      copiedTimer.current = window.setTimeout(() => setCopied(null), ok ? 2000 : 4000);
    };
    let write: Promise<void>;
    try {
      const prep = prepareCopy(text, contact);
      if (typeof prep.value === "string") {
        // Готово заранее: пишем прямо в щелчке.
        write = navigator.clipboard.writeText(prep.value);
      } else if (typeof ClipboardItem !== "undefined" && typeof navigator.clipboard.write === "function") {
        // Ещё готовится: в буфер уходит обещание текста, но сама запись - в
        // щелчке. Так WebKit её пропускает, Chromium тоже умеет.
        const blob = prep.promise.then((v) => {
          if (v === null) throw new Error("отчёт не подготовлен");
          return new Blob([v], { type: "text/plain" });
        });
        // Отказ и так придёт через write; без этого он ещё и «необработанный».
        blob.catch(() => {});
        write = navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
      } else {
        write = prep.promise.then((v) => {
          if (v === null) throw new Error("отчёт не подготовлен");
          return navigator.clipboard.writeText(v);
        });
      }
    } catch {
      // Буфера обмена нет совсем.
      finish(false);
      return;
    }
    write.then(
      () => finish(true),
      () => finish(false),
    );
  };

  const togglePreview = async () => {
    if (preview !== null) {
      setPreview(null);
      return;
    }
    setPreviewBusy(true);
    try {
      setPreview(await telemetryReportPreview(text.trim(), contact.trim() || null, nonce.current));
    } catch {
      setPreview("Не получилось подготовить показ");
    } finally {
      setPreviewBusy(false);
    }
  };

  const locked = phase === "sending";
  // Дневной лимит: «Повторить» не нужен, пока не наступит завтра.
  const limitHit = phase === "error" && error.startsWith(LIMIT_PREFIX);
  const ease = [0.22, 1, 0.36, 1] as const;

  return createPortal(
    <AnimatePresence>
      {open && (
        <motion.div
          key="report-dialog"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1, transition: { duration: 0.2, ease: "easeOut" } }}
          exit={{ opacity: 0, transition: { duration: 0.15, ease: "easeIn" } }}
          className="fixed inset-x-0 bottom-0 top-9 z-[86] flex items-center justify-center bg-black/55 p-5 backdrop-blur-[6px]"
          // Клик по фону закрывает окно (не во время отправки). Нажатие тоже
          // должно начаться на фоне: выделение текста, отпущенное снаружи,
          // окно не закрывает.
          onMouseDown={(e) => {
            backdropDown.current = e.target === e.currentTarget;
          }}
          onClick={(e) => {
            if (e.target === e.currentTarget && backdropDown.current && !sending.current) onClose();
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
            className="flex max-h-full w-full max-w-[420px] flex-col overflow-y-auto rounded-2xl border border-vb-border bg-vb-surface p-5 shadow-[0_24px_64px_rgba(0,0,0,0.6)]"
          >
            <h2 id={`${uid}-title`} className="text-[17px] font-semibold tracking-[-0.01em] text-vb-fg">
              Сообщить о проблеме
            </h2>

            {phase === "done" ? (
              <>
                <p className="mt-4 flex items-center gap-2 text-[14px] text-vb-fg">
                  <Check className="h-4 w-4 text-vb-emerald" strokeWidth={3} aria-hidden />
                  Отправлено. Спасибо
                </p>
                <div className="mt-5 flex justify-end">
                  <Button ref={doneRef} onClick={onClose}>
                    Закрыть
                  </Button>
                </div>
              </>
            ) : (
              <>
                <label htmlFor={`${uid}-text`} className="mt-4 block text-[12px] text-vb-silver-dim">
                  Что случилось
                </label>
                <textarea
                  id={`${uid}-text`}
                  ref={textRef}
                  rows={5}
                  value={text}
                  disabled={locked}
                  maxLength={TEXT_MAX}
                  onChange={(e) => {
                    setText(e.target.value);
                    setPreview(null);
                  }}
                  className={cn(FIELD, "mt-1 resize-none")}
                />
                {text.length > TEXT_WARN_AT && (
                  <p aria-live="off" className="tnum mt-1 text-right text-[11px] text-vb-silver-faint">
                    {text.length} из {TEXT_MAX}
                  </p>
                )}
                <label htmlFor={`${uid}-contact`} className="mt-3 block text-[12px] text-vb-silver-dim">
                  Как с вами связаться <span className="text-vb-silver-faint">(необязательно)</span>
                </label>
                <input
                  id={`${uid}-contact`}
                  value={contact}
                  disabled={locked}
                  onChange={(e) => {
                    setContact(e.target.value);
                    setPreview(null);
                  }}
                  placeholder="Telegram или почта, если нужен ответ"
                  className={cn(FIELD, "mt-1")}
                />
                <p className="mt-3 text-[12px] leading-snug text-vb-silver-faint">
                  Вместе с текстом уйдёт состояние программы. Адреса и пароли прокси вырезаются
                </p>
                <button
                  type="button"
                  disabled={locked || previewBusy}
                  aria-expanded={preview !== null}
                  onClick={() => void togglePreview()}
                  className="mt-2 self-start rounded text-[12px] text-vb-silver-dim underline decoration-vb-border-strong underline-offset-2 transition-colors hover:text-vb-silver disabled:opacity-60"
                >
                  {preview !== null ? "Скрыть" : previewBusy ? "Готовлю…" : "Посмотреть, что уйдёт"}
                </button>
                {preview !== null && (
                  <pre
                    tabIndex={0}
                    aria-label="Что уйдёт на сервер"
                    className="mt-2 max-h-44 overflow-auto whitespace-pre-wrap break-words rounded-lg border border-vb-border bg-vb-bg p-2.5 font-mono text-[11px] leading-snug text-vb-silver-dim"
                  >
                    {preview}
                  </pre>
                )}
                {phase === "error" && (
                  <>
                    <p role="alert" className="mt-3 text-[12px] leading-snug text-vb-loss">
                      {error}
                    </p>
                    {/* Запасной путь: отчёт текстом, чтобы прислать его самому (Telegram, почта). */}
                    <button
                      type="button"
                      data-copy
                      onClick={copyReport}
                      className="mt-1.5 inline-flex items-center gap-1.5 self-start rounded text-[12px] text-vb-silver-dim underline decoration-vb-border-strong underline-offset-2 transition-colors hover:text-vb-silver disabled:opacity-60"
                    >
                      {copied === "done" && <Check className="h-3.5 w-3.5 text-vb-emerald" strokeWidth={3} aria-hidden />}
                      {copied === "done" ? "Скопировано" : copied === "fail" ? "Не получилось скопировать" : "Скопировать отчёт"}
                    </button>
                    <span role="status" className="sr-only">
                      {copied === "done" ? "Отчёт скопирован" : copied === "fail" ? "Не получилось скопировать отчёт" : ""}
                    </span>
                  </>
                )}
                {locked && slow && (
                  <p className="mt-3 text-[12px] leading-snug text-vb-silver-faint">
                    Отправляю через запасной путь, это может занять до 40 секунд
                  </p>
                )}
                <div className="mt-5 flex justify-end gap-2">
                  <Button variant="ghost" onClick={onClose} disabled={locked}>
                    {limitHit ? "Закрыть" : "Отмена"}
                  </Button>
                  {!limitHit && (
                    <Button data-retry onClick={() => void send()} disabled={locked || !text.trim()}>
                      {locked && <Loader2 className="h-4 w-4 animate-spin" aria-hidden />}
                      {locked ? "Отправляю…" : phase === "error" ? "Повторить" : "Отправить"}
                    </Button>
                  )}
                </div>
              </>
            )}
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}
