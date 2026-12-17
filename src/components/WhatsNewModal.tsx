import { useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import {
  Check,
  ChevronDown,
  Download,
  ListChecks,
  MapPin,
  Rocket,
  Route,
  Search,
  Undo2,
  type LucideIcon,
} from "lucide-react";
import { Button } from "./Button";
import { LogoTile } from "./LogoTile";
import { playChime } from "../lib/api";
import { whatsNewItems, type WhatsNewItem } from "../lib/updateBus";
import { useDialogFocus } from "../lib/useDialogFocus";

/*
  «Что нового» - первый запуск после обновления. Логотип с вспышкой искр,
  версия и главные изменения из src/whats-new.json (тот же файл CI кладёт
  в описание релиза). Звук - тот же «динь», что у уведомления.
  С 1.1.0 у главных пунктов есть карточка: заголовок и строка, по нажатию -
  картинка, объяснение простыми словами и где это найти. Простые строки -
  ниже, списком «И ещё».
*/
export function WhatsNewModal({
  version,
  from = null,
  onClose,
}: {
  version: string | null;
  /** С какой версии обновились: пункты - всех версий после неё. */
  from?: string | null;
  onClose: () => void;
}) {
  const items = version ? whatsNewItems(version, from) : [];
  const cards = items.filter((i) => i.title);
  const rest = items.filter((i) => !i.title);
  const [open, setOpen] = useState<string | null>(null);
  // Картинки - заранее: к раскрытию карточки они уже готовы, высота не прыгает.
  const imagesKey = cards.map((c) => c.image ?? "").join("|");
  useEffect(() => {
    for (const src of imagesKey.split("|")) if (src) new Image().src = src;
  }, [imagesKey]);

  useEffect(() => {
    if (version) void playChime().catch(() => {});
  }, [version]);
  // Фокус на «Отлично», Tab внутри окна, Esc закрывает, потом фокус - обратно.
  const dialogRef = useRef<HTMLDivElement>(null);
  const okRef = useRef<HTMLButtonElement>(null);
  useDialogFocus(!!version, dialogRef, okRef, onClose);

  return createPortal(
    <AnimatePresence>
      {version && (
        <motion.div
          key="whats-new"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.2 }}
          onMouseDown={onClose}
          className="fixed inset-x-0 bottom-0 top-9 z-[85] flex items-center justify-center bg-black/50 p-5 backdrop-blur-[6px]"
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.9, y: 18 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.96, y: 8 }}
            transition={{ type: "spring", bounce: 0.28, duration: 0.55 }}
            onMouseDown={(e) => e.stopPropagation()}
            ref={dialogRef}
            role="dialog"
            aria-modal="true"
            aria-label="Что нового"
            className={`relative flex max-h-full w-full ${cards.length ? "max-w-[520px]" : "max-w-[400px]"} flex-col overflow-hidden rounded-2xl border border-vb-border bg-vb-surface shadow-[0_24px_64px_rgba(0,0,0,0.6)]`}
          >
            <div
              aria-hidden
              className="pointer-events-none absolute inset-x-0 -top-28 h-56"
              style={{
                background: "radial-gradient(60% 100% at 50% 0%, var(--color-vb-emerald-glow), transparent 70%)",
              }}
            />
            {cards.length ? (
              // Карточки занимают место: шапка в одну строку.
              <div className="relative flex items-center gap-4 px-6 pb-4 pt-6">
                <Burst size={48} />
                <motion.div
                  initial={{ opacity: 0, x: -6 }}
                  animate={{ opacity: 1, x: 0 }}
                  transition={{ delay: 0.25, duration: 0.3 }}
                >
                  <div className="text-[17px] font-semibold tracking-[-0.01em] text-vb-fg">Clod Helper обновлён</div>
                  <span className="mt-1.5 inline-block rounded-full border border-vb-emerald/40 bg-vb-emerald/10 px-2.5 py-0.5 font-mono text-[12px] text-vb-emerald">
                    v{version}
                  </span>
                </motion.div>
              </div>
            ) : (
              <div className="relative flex flex-col items-center px-6 pt-8 text-center">
                <Burst />
                <motion.div
                  initial={{ opacity: 0, y: 6 }}
                  animate={{ opacity: 1, y: 0 }}
                  transition={{ delay: 0.25, duration: 0.3 }}
                >
                  <div className="mt-4 text-[18px] font-semibold tracking-[-0.01em] text-vb-fg">
                    Clod Helper обновлён
                  </div>
                  <span className="mt-2 inline-block rounded-full border border-vb-emerald/40 bg-vb-emerald/10 px-2.5 py-0.5 font-mono text-[12px] text-vb-emerald">
                    v{version}
                  </span>
                </motion.div>
              </div>
            )}

            <div className={`relative min-h-0 overflow-y-auto px-5 ${cards.length ? "border-t border-vb-border pt-4" : "pt-5"}`}>
              {cards.length > 0 && (
                <>
                  <div className="mb-2 px-1 text-[12px] font-medium text-vb-silver-faint">Главное</div>
                  <ul className="space-y-1.5">
                    {cards.map((c, i) => (
                      <Card
                        key={c.text}
                        item={c}
                        index={i}
                        open={open === c.text}
                        onToggle={() => setOpen((o) => (o === c.text ? null : c.text))}
                      />
                    ))}
                  </ul>
                </>
              )}
              {(rest.length > 0 || cards.length === 0) && (
                <>
                  <div className={`mb-2 px-1 text-[12px] font-medium text-vb-silver-faint ${cards.length ? "mt-5" : ""}`}>
                    {cards.length ? "И ещё" : "Что нового"}
                  </div>
                  <ul className="space-y-1.5">
                    {(rest.length ? rest.map((r) => r.text) : cards.length ? [] : ["Исправления и улучшения стабильности"]).map(
                      (t, i) => (
                        <motion.li
                          key={t}
                          initial={{ opacity: 0, x: -8 }}
                          animate={{ opacity: 1, x: 0 }}
                          transition={{ delay: 0.35 + Math.min(i + cards.length, 8) * 0.07, duration: 0.28 }}
                          className="flex gap-2.5 rounded-lg bg-vb-surface-2/50 px-3 py-2 text-[13px] leading-snug text-vb-silver"
                        >
                          <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-vb-emerald" />
                          {t}
                        </motion.li>
                      ),
                    )}
                  </ul>
                </>
              )}
            </div>

            <div className="relative flex justify-end px-5 pb-5 pt-5">
              <Button ref={okRef} variant="primary" size="sm" onClick={onClose}>
                Отлично
              </Button>
            </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

const ICONS: Record<string, LucideIcon> = {
  route: Route,
  rocket: Rocket,
  download: Download,
  steps: ListChecks,
  search: Search,
  undo: Undo2,
};

/** Карточка новинки: свёрнута - значок, заголовок, строка; развёрнута -
    картинка, объяснение и где найти. Открыта одна за раз. */
function Card({
  item,
  index,
  open,
  onToggle,
}: {
  item: WhatsNewItem;
  index: number;
  open: boolean;
  onToggle: () => void;
}) {
  const Icon = (item.icon && ICONS[item.icon]) || Check;
  const panelId = useId();
  const [imgOk, setImgOk] = useState(true);
  const ref = useRef<HTMLLIElement>(null);
  const reduce = useReducedMotion();
  // Одна пружина на всё: высота, стрелка, соседние карточки. Без отскока, как в iOS.
  const spring = reduce ? { duration: 0 } : { type: "spring" as const, bounce: 0, duration: 0.5 };
  // Раскрылась - если низ ушёл за край, мягко докрутить, когда высота устоялась.
  const reveal = () => {
    const el = ref.current;
    const box = el?.closest(".overflow-y-auto");
    if (!el || !box) return;
    const over = el.getBoundingClientRect().bottom - box.getBoundingClientRect().bottom + 8;
    if (over > 0) box.scrollBy({ top: Math.min(over, el.getBoundingClientRect().top - box.getBoundingClientRect().top), behavior: reduce ? "auto" : "smooth" });
  };
  return (
    <motion.li
      ref={ref}
      initial={{ opacity: 0, y: 6 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ delay: 0.35 + Math.min(index, 8) * 0.06, duration: 0.28 }}
      className={`overflow-hidden rounded-xl border transition-colors duration-300 ${
        open ? "border-vb-border-strong bg-vb-surface-2/60" : "border-vb-border/70 bg-vb-surface-2/30 hover:bg-vb-surface-2/55"
      }`}
    >
      <button
        type="button"
        aria-expanded={open}
        aria-controls={panelId}
        onClick={onToggle}
        className="flex w-full items-start gap-3 px-3 py-2.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/60 focus-visible:ring-inset"
      >
        <span className="mt-0.5 grid h-8 w-8 shrink-0 place-items-center rounded-lg border border-vb-border/70 bg-vb-surface">
          <Icon className="h-4 w-4 text-vb-emerald" aria-hidden />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block text-[13.5px] font-medium leading-snug text-vb-fg">{item.title}</span>
          <span className="mt-0.5 block text-[12.5px] leading-snug text-vb-silver-dim">{item.text}</span>
        </span>
        <motion.span aria-hidden className="mt-2 shrink-0" animate={{ rotate: open ? 180 : 0 }} transition={spring}>
          <ChevronDown className="h-4 w-4 text-vb-silver-faint" />
        </motion.span>
      </button>
      <AnimatePresence initial={false}>
        {open && (
          <motion.div
            id={panelId}
            key="panel"
            initial={{ height: 0 }}
            animate={{ height: "auto", transition: spring }}
            exit={{ height: 0, transition: reduce ? { duration: 0 } : { type: "spring", bounce: 0, duration: 0.42 } }}
            onAnimationComplete={(def) => {
              if (open && (def as { height?: unknown }).height === "auto") reveal();
            }}
          >
            {/* Содержимое проявляется чуть позже высоты и уходит раньше неё - без «шторки». */}
            <motion.div
              className="space-y-2.5 px-3 pb-3 pl-14"
              initial={{ opacity: 0, y: -6, filter: "blur(2px)" }}
              animate={{
                opacity: 1,
                y: 0,
                filter: "blur(0px)",
                transition: reduce ? { duration: 0 } : { duration: 0.35, delay: 0.08, ease: [0.25, 0.1, 0.25, 1] },
              }}
              exit={{ opacity: 0, y: -4, filter: "blur(2px)", transition: { duration: reduce ? 0 : 0.16, ease: "easeOut" } }}
            >
              {item.image && imgOk && (
                <img
                  src={item.image}
                  alt=""
                  onError={() => setImgOk(false)}
                  decoding="async"
                  className="w-full rounded-lg border border-vb-border/70"
                />
              )}
              {(item.details ?? []).map((d) => (
                <p key={d} className="text-[13px] leading-relaxed text-vb-silver">
                  {d}
                </p>
              ))}
              {item.where && (
                <p className="flex items-start gap-1.5 text-[12px] leading-snug text-vb-silver-faint">
                  <MapPin className="mt-px h-3.5 w-3.5 shrink-0" aria-hidden />
                  <span>Где найти: {item.where}</span>
                </p>
              )}
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
    </motion.li>
  );
}

/** Логотип и разлетающиеся от него искры - один раз при открытии. */
function Burst({ size = 64 }: { size?: number }) {
  const sparks = useMemo(
    () =>
      Array.from({ length: 14 }, (_, i) => {
        const a = (i / 14) * Math.PI * 2 + (i % 2 ? 0.2 : 0);
        const d = ((46 + (i % 3) * 14) * size) / 64;
        return { x: Math.cos(a) * d, y: Math.sin(a) * d, s: 3 + (i % 3), bright: i % 2 === 0 };
      }),
    [size],
  );
  return (
    <div className="relative grid shrink-0 place-items-center" style={{ width: size, height: size }}>
      {sparks.map((p, i) => (
        <motion.span
          key={i}
          aria-hidden
          className="absolute rounded-full"
          style={{
            width: p.s,
            height: p.s,
            background: p.bright ? "var(--color-vb-emerald-bright)" : "var(--color-vb-emerald)",
          }}
          initial={{ x: 0, y: 0, opacity: 0, scale: 0.4 }}
          animate={{ x: p.x, y: p.y, opacity: [0, 1, 0], scale: [0.4, 1, 0.6] }}
          transition={{ delay: 0.15, duration: 0.9, ease: [0.22, 1, 0.36, 1] }}
        />
      ))}
      <motion.div
        initial={{ scale: 0.6, rotate: -12 }}
        animate={{ scale: 1, rotate: 0 }}
        transition={{ type: "spring", bounce: 0.5, duration: 0.7 }}
      >
        <LogoTile size={size} />
      </motion.div>
    </div>
  );
}
