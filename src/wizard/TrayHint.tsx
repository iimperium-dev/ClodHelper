import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Check, ChevronUp, Loader2, Pin } from "lucide-react";
import { trayPin } from "../lib/api";
// Настоящие значки трея (те же файлы использует монитор моста, monitor.rs).
import trayOk from "../../src-tauri/icons/tray-ok.png";
import trayWarn from "../../src-tauri/icons/tray-warn.png";
import trayDown from "../../src-tauri/icons/tray-down.png";
import trayMacOk from "../../src-tauri/icons/tray-mac-ok-dark.png";
import trayMacWarn from "../../src-tauri/icons/tray-mac-warn-dark.png";
import trayMacDown from "../../src-tauri/icons/tray-mac-down-dark.png";
import { isMac, isLinux, isWindows } from "../lib/platform";
import { Button } from "../components/Button";
import { cn } from "../lib/cn";

/*
  «Программа остаётся у часов». После «Готово» человек закрывает окно, и
  программа «пропадает»: живёт она у часов (значок в области уведомлений
  Windows, который Windows 11 по умолчанию прячет под «^», или значок в строке
  меню macOS). Экран «Готово» и так заполнен, поэтому блок разложен по
  свободным местам: рисунок и цвета значка - во второй строке списка, кнопка
  «Закрепить значок» - слева в подвале шага. Цвета те же, что рисует монитор
  моста (monitor.rs): зелёный - всё хорошо, жёлтый - прокси не отвечает или
  медленный отклик, красный - мост остановлен.
  tray_pin просит Rust вынести значок из-под «^». Команды может не быть или
  система не даёт - тогда ручной способ словами.
*/
/** missing - команды tray_pin в программе нет (Tauri отвечает строкой «not found»). */
export type PinState = "idle" | "busy" | "done" | "err" | "missing";

/** Текст ошибки из программы, если он написан для человека: не короткий и без технических слов. */
export function humanPinError(e: unknown): string | null {
  const t = String(e).replace(/^Error:s*/i, "").trim();
  return t.length > 10 && !/error|command|exception|panic/i.test(t) ? t : null;
}

export function useTrayPin() {
  const [pin, setPin] = useState<PinState>("idle");
  const [msg, setMsg] = useState<string | null>(null);
  const run = async () => {
    // Нажатие во время закрепления или после него ничего не делает.
    if (pin !== "idle") return;
    setPin("busy");
    try {
      await trayPin();
      setPin("done");
    } catch (e) {
      // Команды нет - спокойно даём ручной способ; настоящая ошибка - «Не вышло».
      const missing = /not found|unknown command|не найден/i.test(String(e));
      setMsg(missing ? null : humanPinError(e));
      setPin(missing ? "missing" : "err");
    }
  };
  return { pin, run, msg };
}

/** Подвал шага, слева (только Windows): кнопка и короткая подсказка. */
export function TrayPinControl({ pin, run, msg, onGone }: { pin: PinState; run: () => Promise<void>; msg?: string | null; onGone?: () => void }) {
  const reduce = useReducedMotion();
  // Кнопка исчезла (ошибка или команды нет): фокус клавиатуры не должен улететь на body.
  const gone = useRef(onGone);
  gone.current = onGone;
  useEffect(() => {
    if (pin === "err" || pin === "missing") gone.current?.();
  }, [pin]);
  if (!isWindows) return null;
  const fade = { duration: reduce ? 0 : 0.18, ease: [0.22, 1, 0.36, 1] as const };
  const cls = "text-[12px] leading-snug";
  const note = (key: string, text: React.ReactNode, tone: string) => (
    <motion.p
      key={key}
      className={cn(cls, tone)}
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={fade}
    >
      {text}
    </motion.p>
  );
  return (
    <div className="flex items-center gap-3">
      {pin !== "err" && pin !== "missing" && (
        <Button
          size="sm"
          variant="secondary"
          onClick={() => void run()}
          // aria-disabled, а не disabled: фокус остаётся на кнопке.
          aria-disabled={pin !== "idle"}
          className={cn(
            "shrink-0",
            pin === "busy" && "cursor-default opacity-60 active:scale-100",
            pin === "done" && "cursor-default active:scale-100",
          )}
          // Цвет «Закреплено» - строкой: cn без tailwind-merge, класс text-vb-emerald проигрывал text-vb-silver кнопки.
          style={pin === "done" ? { color: "var(--color-vb-emerald)" } : undefined}
        >
          {pin === "busy" ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />
          ) : pin === "done" ? (
            <Check className="h-3.5 w-3.5" aria-hidden />
          ) : (
            <Pin className="h-3.5 w-3.5" aria-hidden />
          )}
          {pin === "busy" ? "Закрепляю…" : pin === "done" ? "Закреплено" : "Закрепить значок"}
        </Button>
      )}
      <div className={cn("min-w-0", pin === "err" && msg ? "max-w-[26rem]" : "max-w-[15rem]")} aria-live="polite">
        <AnimatePresence mode="wait" initial={false}>
          {pin === "err"
            ? note(
                "err",
                <>
                  {msg ?? "Не вышло."} {msg ? "Или перетащите" : "Перетащите"} значок из-под{" "}
                  <ChevronUp className="-mt-0.5 inline h-3 w-3" aria-hidden />
                  <span className="sr-only">стрелки</span> на панель задач.
                </>,
                "text-vb-loss",
              )
            : pin === "missing"
              ? note(
                "missing",
                <>
                  Если значка не видно, перетащите его из-под <ChevronUp className="-mt-0.5 inline h-3 w-3" aria-hidden />
                  <span className="sr-only">стрелки</span> на панель задач.
                </>,
                "text-vb-silver-dim",
              )
            : pin === "done"
              ? note("done", "Теперь он всегда на панели задач", "text-vb-silver-dim")
              : note(
                "hint",
                <>
                  Значок может спрятаться{" "}
                  <span className="whitespace-nowrap">
                    под <ChevronUp className="-mt-0.5 inline h-3 w-3" aria-hidden />
                    <span className="sr-only">стрелкой</span> у часов
                  </span>
                </>,
                "text-vb-silver-dim",
              )}
        </AnimatePresence>
      </div>
    </div>
  );
}

/** Вторая строка списка: где живёт программа и что значит цвет значка. */
export function TrayLegend() {
  return (
    <span className="mt-0.5 flex flex-wrap items-center gap-x-3 text-[12px] leading-snug text-vb-silver-dim">
      <span>{isMac ? "В строке меню:" : isLinux ? "В верхней панели:" : "Программа остаётся у часов:"}</span>
      <span role="list" className="flex flex-wrap gap-x-3" aria-label="Цвет значка">
        <Legend src={isMac ? trayMacOk : trayOk}>работает</Legend>
        <Legend src={isMac ? trayMacWarn : trayWarn}>перебои</Legend>
        <Legend src={isMac ? trayMacDown : trayDown}><span className="sr-only">мост </span>остановлен</Legend>
      </span>
    </span>
  );
}

/** Настоящий значок трея (16 px) и подпись. На Mac значки для тёмной строки меню лежат на тёмной плашке. */
function Legend({ src, children }: { src: string; children: React.ReactNode }) {
  return (
    <span role="listitem" className="flex items-center gap-1.5">
      <img
        src={src}
        alt=""
        width={16}
        height={16}
        className={cn("h-4 w-4 shrink-0", isMac && "rounded bg-vb-bg")}
      />
      {children}
    </span>
  );
}

/*
  Рисунок: угол панели задач Windows или кусок строки меню macOS. Наш значок -
  настоящая картинка из src-tauri/icons (та, что человек увидит у часов) в
  кольце, остальные значки серые. Windows 11: «^», затем значки программ (наш),
  затем сеть и звук, потом часы.
*/
/** mac - панель сверху (строка меню macOS, верхняя панель Linux), иначе панель задач Windows. */
export function TrayPicture({ mac }: { mac: boolean }) {
  const h = mac ? 24 : 34;
  return (
    <svg
      viewBox={`0 0 112 ${h}`}
      width="112"
      height={h}
      role="img"
      aria-label={
        mac
          ? isLinux
            ? "Угол верхней панели справа: значок Clod Helper рядом с часами"
            : "Угол строки меню macOS справа вверху: значок Clod Helper рядом с часами"
          : "Угол панели задач Windows справа внизу: значок Clod Helper после стрелки, перед значками сети и звука"
      }
      className="shrink-0"
    >
      <rect
        x="0.5"
        y="0.5"
        width="111"
        height={h - 1}
        rx="7"
        fill={mac ? "var(--color-vb-bg)" : "var(--color-vb-surface-2)"}
        stroke={mac ? "var(--color-vb-border)" : "none"}
      />
      {mac ? (
        <>
          {/* Строка меню macOS (тёмная): слева пункты, справа значки одной высоты, наш и часы. */}
          <rect x="9" y="10.25" width="14" height="3.5" rx="1.75" fill="var(--color-vb-silver-faint)" opacity="0.5" />
          <rect x="26" y="10.25" width="7" height="3.5" rx="1.75" fill="var(--color-vb-silver-faint)" opacity="0.35" />
          <rect x="40" y="8" width="8" height="8" rx="2.5" fill="var(--color-vb-silver-faint)" opacity="0.5" />
          <rect x="51" y="8" width="8" height="8" rx="2.5" fill="var(--color-vb-silver-faint)" opacity="0.35" />
          <rect x="63" y="3" width="18" height="18" rx="5" fill="none" stroke="var(--color-vb-emerald)" strokeWidth="1.2" />
          <image href={trayMacOk} x="66" y="6" width="12" height="12" />
          <text x="106" y="15" textAnchor="end" fontSize="7" fill="var(--color-vb-silver)" fontFamily="inherit">
            14:32
          </text>
        </>
      ) : (
        <>
          {/* Панель задач: «^», наш значок, сеть и звук, часы (не вплотную к ним). */}
          <path d="M 8 20 L 11.5 16.5 L 15 20" fill="none" stroke="var(--color-vb-silver-dim)" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
          <rect x="22" y="6" width="22" height="22" rx="6.5" fill="none" stroke="var(--color-vb-emerald)" strokeWidth="1.2" />
          <image href={trayOk} x="26" y="10" width="14" height="14" />
          <rect x="52" y="12" width="10" height="10" rx="2.5" fill="var(--color-vb-silver-faint)" opacity="0.5" />
          <rect x="66" y="12" width="10" height="10" rx="2.5" fill="var(--color-vb-silver-faint)" opacity="0.35" />
          <text x="105" y="16" textAnchor="end" fontSize="8.5" fill="var(--color-vb-silver)" fontFamily="inherit">
            14:32
          </text>
          <text x="105" y="26" textAnchor="end" fontSize="7.5" fill="var(--color-vb-silver-dim)" fontFamily="inherit">
            28.11
          </text>
        </>
      )}
    </svg>
  );
}
