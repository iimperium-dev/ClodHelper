import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Check, TriangleAlert, X } from "lucide-react";
import { LogoTile } from "../components/LogoTile";
import { ProxyDownActions, RenewActions, UpdateActions, type ToastNote } from "../components/ToastActions";
import { noticeEvent, noticesList, updateLatest, updateToastClose, updateToastOpen } from "../lib/api";
import { isWindows } from "../lib/platform";
import { cn } from "../lib/cn";

/** Сколько уведомление висит само; наведение мыши или фокус ставят отсчёт на паузу. */
const LIFETIME_MS = 12_000;
/** «Прокси снова работает» ничего не просит - уходит быстрее. */
const BACK_LIFETIME_MS = 6_000;
/** После удачной проверки в самом уведомлении. */
const RECOVERED_MS = 3_000;
const EASE = [0.22, 1, 0.36, 1] as const;
/** Шаг отсчёта: полоска едет плавно (transition того же шага), React при этом не перерисовывается. */
const TICK_MS = 200;

/*
  Уведомление в углу экрана - как у Telegram: карточка с логотипом, въезжает
  сбоку, тает через 12 с (полоска внизу показывает остаток). Клик - главное
  окно (для обновления - с окном обновления). Виды: «update-X» (кнопки
  «Обновить» и «Напомнить завтра»), «proxy-down» (проверка прокси прямо тут),
  «proxy-back» (без кнопок), «proxy-expiring» и «proxy-expired» (срок
  купленного прокси, кнопка «Продлить»; host:port прокси - в «a»; клик и
  «Открыть» ведут в раздел «Прокси», см. update_notify::open_from_toast), «vpn-…» и
  рассылки. Окно прозрачное и не забирает фокус (update_notify.rs), звук
  играет Rust.
*/
export function UpdateToast() {
  const q = new URLSearchParams(window.location.search);
  const id = q.get("n") ?? "";
  const isUpdate = id === "" || id.startsWith("update-");
  const isDown = id === "proxy-down";
  const isBack = id === "proxy-back";
  // Срок купленного прокси: скоро закончится или уже закончился (это сбой).
  const isExpired = id === "proxy-expired";
  const isRenew = isExpired || id === "proxy-expiring";
  // Тревожные (знак внимания, жёлтая полоска) и «всё хорошо» (галочка,
  // короче висят): прокси и мост делят одно окно в углу.
  const isWarn = isDown || isExpired || id === "proxy-slow" || id === "bridge-down";
  const isOk = isBack || id === "bridge-up";
  // Свои уведомления программы («vpn-…», «proxy-…», «bridge-…», «bypass-…»):
  // текст приходит в адресе. «bypass-…»: клик перезапускает приложения.
  const isOwn =
    id.startsWith("vpn-") || id.startsWith("proxy-") || id.startsWith("bridge-") || id.startsWith("bypass-");
  const reduced = !!useReducedMotion();
  const [title, setTitle] = useState(isUpdate ? "Доступно обновление" : isOwn ? (q.get("t") ?? "") : "");
  const [sub, setSub] = useState(isUpdate ? "Исправления и улучшения" : isOwn ? (q.get("s") ?? "") : "");
  const [shown, setShown] = useState(true);
  const [hover, setHover] = useState(false);
  const [focus, setFocus] = useState(false);
  const [busy, setBusy] = useState(false);
  const [recovered, setRecovered] = useState(false);
  /** Совет или ошибка кнопок: вместо обычной подписи, высота карточки та же. */
  const [note, setNote] = useState<ToastNote>(null);
  const life = useRef(isOk ? BACK_LIFETIME_MS : LIFETIME_MS);
  const left = useRef(life.current);
  const action = useRef<"open" | "close">("close");
  /** Полоска остатка: её ширину (scaleX) пишет отсчёт напрямую, без перерисовки React. */
  const bar = useRef<HTMLSpanElement>(null);
  const paintBar = () => {
    if (bar.current) bar.current.style.transform = `scaleX(${Math.max(0, left.current / life.current)})`;
  };

  useEffect(() => {
    if (isOwn) return;
    if (isUpdate) {
      void updateLatest()
        .then((i) => {
          if (!i) return;
          setTitle(`Доступно обновление ${i.version}`);
          // Суть версии: первый пункт «Что нового».
          const first = i.highlights?.find((h) => h.trim())?.trim();
          if (first) setSub(first);
        })
        .catch(() => {});
    } else {
      void noticesList()
        .then((list) => {
          const n = list.find((x) => x.id === id);
          setTitle(n?.title ?? "Новое уведомление");
          setSub(n?.body || "Нажмите, чтобы открыть");
        })
        .catch(() => setTitle("Новое уведомление"));
    }
  }, [id, isUpdate, isOwn]);

  const closing = useRef(false);
  const dismiss = (how: "open" | "close") => {
    // Уже закрываемся (идёт выходная анимация): второй вызов не меняет, что откроется.
    if (closing.current) return;
    closing.current = true;
    action.current = how;
    setShown(false);
  };

  // Отсчёт до автоскрытия (стоит, пока курсор над карточкой, в ней фокус или идёт проверка).
  const paused = hover || focus || busy;
  useEffect(() => {
    if (paused || !shown) return;
    let last = performance.now();
    const timer = window.setInterval(() => {
      const now = performance.now();
      left.current -= now - last;
      last = now;
      paintBar();
      if (left.current <= 0) dismiss("close");
    }, TICK_MS);
    return () => window.clearInterval(timer);
  }, [paused, shown]);
  // Срок могли поменять кнопки (onBusy, onRecovered) - после любой перерисовки полоска по нему.
  useLayoutEffect(() => paintBar());

  // Esc - закрыть.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && dismiss("close");
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const hasActions = isUpdate || isDown || isRenew;
  const tone = isWarn && !recovered ? "bg-vb-warn/70" : "bg-vb-emerald/70";

  const onBusy = (b: boolean) => {
    setBusy(b);
    // Проверка не нашла связи - даём время прочитать итог.
    if (!b) {
      left.current = Math.max(left.current, 6_000);
      life.current = Math.max(life.current, left.current);
    }
  };
  const onRecovered = () => {
    left.current = RECOVERED_MS;
    life.current = RECOVERED_MS;
    setRecovered(true);
    // Кнопка «Проверить» исчезла вместе с фокусом - браузер blur не пришлёт.
    setFocus(false);
    setNote(null);
    setTitle("Прокси снова работает");
    setSub("Можно продолжать работу");
  };

  return (
    // Windows - угол над панелью задач (снизу), macOS и Linux (GNOME) - под
    // верхней панелью.
    <div className={`flex h-screen w-screen justify-end p-4 ${isWindows ? "items-end" : "items-start"}`}>
      <AnimatePresence
        onExitComplete={() => void (action.current === "open" ? updateToastOpen(id || undefined) : updateToastClose())}
      >
        {shown && (
          <motion.div
            key="toast"
            role={hasActions ? "group" : "button"}
            aria-label={hasActions ? title : undefined}
            tabIndex={hasActions ? undefined : 0}
            onClick={() => dismiss("open")}
            onKeyDown={(e) => !hasActions && e.key === "Enter" && dismiss("open")}
            onMouseEnter={() => setHover(true)}
            onMouseLeave={() => setHover(false)}
            onFocus={() => setFocus(true)}
            onBlur={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && setFocus(false)}
            initial={reduced ? { opacity: 0 } : { opacity: 0, x: 48, scale: 0.97 }}
            animate={{ opacity: 1, x: 0, scale: 1, transition: { duration: 0.21, ease: EASE } }}
            exit={
              reduced
                ? { opacity: 0, transition: { duration: 0.15 } }
                : {
                    opacity: 0,
                    x: action.current === "open" ? 0 : 32,
                    scale: action.current === "open" ? 0.98 : 1,
                    transition: { duration: 0.16, ease: EASE },
                  }
            }
            // Тень не больше отступа окна (16 px): иначе её режет край прозрачного окна.
            className="group relative w-[340px] cursor-pointer select-none overflow-hidden rounded-2xl border border-vb-border bg-vb-surface/95 px-4 py-4 shadow-[0_4px_12px_rgba(0,0,0,0.35)] transition-colors hover:border-vb-border-strong"
          >
            <div className="flex items-center gap-3">
              <ToastIcon down={isWarn && !recovered} check={isOk || recovered} />
              <div className="min-w-0 flex-1 pr-6">
                <div className="text-[11px] font-medium text-vb-silver-faint">Clod Helper</div>
                {/* Заголовок с именем VPN или прокси бывает длинным: две строки, а не многоточие.
                    С кнопками места по высоте окна нет - там одна строка. */}
                <div className={cn("text-[14px] font-semibold leading-[1.3] text-vb-fg", hasActions ? "truncate" : "line-clamp-2 [text-wrap:balance]")}>{title}</div>
                <div
                  className={cn("line-clamp-2 text-[12px] leading-[1.35]", note?.tone === "error" ? "text-vb-loss" : "text-vb-silver-dim")}
                >
                  {note?.text ?? sub}
                </div>
                {/* Ошибка кнопок: область для чтения с экрана есть всегда, меняется только текст. */}
                {(isUpdate || isRenew) && (
                  <span role="status" className="sr-only">
                    {note?.tone === "error" ? note.text : ""}
                  </span>
                )}
              </div>
            </div>
            {isUpdate && <UpdateActions onOpen={() => dismiss("open")} onLater={() => dismiss("close")} onNote={setNote} onBusy={onBusy} />}
            {isDown && (
              <ProxyDownActions onOpen={() => dismiss("open")} onBusy={onBusy} onRecovered={onRecovered} onNote={setNote} />
            )}
            {isRenew && (
              <RenewActions addr={q.get("a") ?? ""} onOpen={() => dismiss("open")} onDone={() => dismiss("close")} onNote={setNote} onBusy={onBusy} />
            )}
            <button
              type="button"
              aria-label="Закрыть"
              onClick={(e) => {
                e.stopPropagation();
                // Закрыли крестиком (не само по таймеру) - в статистику рассылок.
                if (!isUpdate && !isOwn) void noticeEvent(id, "dismissed").catch(() => {});
                dismiss("close");
              }}
              className="absolute right-2 top-2 rounded-full p-1 text-vb-silver-faint opacity-0 transition-opacity hover:bg-vb-surface-2 hover:text-vb-silver focus-visible:opacity-100 group-focus-within:opacity-100 group-hover:opacity-100"
            >
              <X className="h-3.5 w-3.5" />
            </button>
            {/* Остаток времени до автоскрытия: scaleX без раскладки на каждом кадре (пишет paintBar). */}
            <span
              ref={bar}
              aria-hidden
              className={`absolute inset-x-0 bottom-0 h-[2px] origin-left ${tone}`}
              style={{ transition: `transform ${TICK_MS}ms linear` }}
            />
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

/** Значок слева: логотип; при сбое - знак проблемы цвета предупреждения; check - изумрудная галочка. */
function ToastIcon({ down, check }: { down: boolean; check: boolean }) {
  return (
    <div className="relative shrink-0">
      {down ? (
        <div key="down" className="grid h-11 w-11 place-items-center rounded-[12px] border border-vb-warn/40 bg-vb-warn/10 text-vb-warn">
          <TriangleAlert className="h-5 w-5" aria-hidden />
        </div>
      ) : (
        <motion.div key="logo" initial={{ opacity: 0 }} animate={{ opacity: 1 }} transition={{ duration: 0.2 }}>
          <LogoTile size={44} />
        </motion.div>
      )}
      {check && (
        <motion.span
          initial={{ opacity: 0, scale: 0.6 }}
          animate={{ opacity: 1, scale: 1 }}
          transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
          className="absolute -bottom-1 -right-1 grid h-[18px] w-[18px] place-items-center rounded-full border-2 border-vb-surface bg-vb-emerald text-black">
          <Check className="h-2.5 w-2.5" strokeWidth={3.5} aria-hidden />
        </motion.span>
      )}
    </div>
  );
}
