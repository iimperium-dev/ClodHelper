import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Bell, BellOff, CheckCheck, Download, ExternalLink, Trash2 } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { ongoingSeconds } from "../lib/connectionEvents";
import { connectionEvents, noticeEvent, noticesClearRead, noticesList, noticesMarkRead, noticesQuietGet, noticesQuietSet, type NoticesQuiet, noticesRefresh, updateLatest } from "../lib/api";
import { openUpdateDialog } from "../lib/updateBus";
import { cn } from "../lib/cn";
import { AutoHeight } from "./AutoHeight";
import { TabSwitch, type BellTab } from "./BellTabs";
import { ConnectionHistory, type ConnState } from "./ConnectionHistory";
import type { NoticeItem } from "../lib/types";

/** «2026-10-22» → «22.10.2026». */
function formatDate(d: string): string {
  const [y, m, day] = d.split("-");
  return y && m && day ? `${day}.${m}.${y}` : d;
}

/** «Не беспокоить на»: часы (0 - навсегда) и подпись. */
const QUIET_OPTIONS: [number, string][] = [
  [1, "1 час"],
  [6, "6 часов"],
  [12, "12 часов"],
  [24, "Сутки"],
  [24 * 7, "Неделю"],
  [0, "Навсегда"],
];

/** «Не беспокоить до 18:40» или «до 27.11, 18:40», если не сегодня. */
function quietText(q: NoticesQuiet): string {
  if (q.forever || q.until === null) return "Не беспокоить включено";
  const d = new Date(q.until * 1000);
  const time = d.toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" });
  const today = new Date().toDateString() === d.toDateString();
  const date = d.toLocaleDateString("ru-RU", { day: "2-digit", month: "2-digit" });
  return `Не беспокоить до ${today ? time : `${date}, ${time}`}`;
}

/*
  Колокольчик в заголовке окна: обновления и рассылки разработчика
  (notices.json в репозитории). Непрочитанное - кружок с числом, идущий сбой связи - жёлтая точка.
  Панель: «Прочитать все», клик по уведомлению - прочитано; у обновления -
  «Обновить», у рассылки со ссылкой - «Подробнее» (или своя подпись link_label).
*/
export function NotificationBell() {
  const [items, setItems] = useState<NoticeItem[]>([]);
  const [open, setOpen] = useState(false);
  // Вкладка помнится, пока живо окно.
  const [tab, setTab] = useState<BellTab>("notices");
  const [conn, setConn] = useState<ConnState>({ status: "loading" });
  // Команды connection_events в программе нет - вкладки «Связь» нет вовсе.
  const [connMissing, setConnMissing] = useState(false);
  const reduced = !!useReducedMotion();
  const [focusId, setFocusId] = useState<string | null>(null);
  const [quiet, setQuiet] = useState<NoticesQuiet>({ until: null, forever: false });
  const [quietMenu, setQuietMenu] = useState(false);
  const panelRef = useRef<HTMLDivElement | null>(null);
  const bellRef = useRef<HTMLButtonElement | null>(null);
  const loadConnRef = useRef<() => void>(() => {});

  // Пустой ответ (null) - пустой список: колокольчик не должен ронять окно.
  const reload = useCallback(() => {
    void noticesList().then((l) => setItems(l ?? [])).catch(() => {});
    // Срок «Не беспокоить» мог выйти, пока панель была закрыта.
    void noticesQuietGet().then((q) => q && setQuiet(q)).catch(() => {});
  }, []);

  // Окно открыли - проверить рассылки сразу, не дожидаясь фоновой проверки.
  useEffect(() => {
    const onFocus = () => {
      void noticesRefresh().catch(() => {});
      loadConnRef.current();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, []);

  useEffect(() => {
    reload();
    const subs = [
      listen("notices:changed", reload),
      listen("update:available", reload),
      // Монитор записал событие в журнал связи - перечитываем, не дожидаясь открытия панели.
      listen("connection:changed", () => loadConnRef.current()),
      // Клик по уведомлению в углу экрана - открыть колокольчик на нём.
      listen<string>("notices:open", (e) => {
        setFocusId(e.payload);
        // Свои уведомления о сбое прокси ведут во вкладку «Связь».
        setTab(e.payload === "proxy-down" || e.payload === "proxy-back" ? "conn" : "notices");
        setOpen(true);
        reload();
      }),
    ];
    return () => subs.forEach((s) => void s.then((f) => f()));
  }, [reload]);

  // Закрыть по клику мимо и по Esc.
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!panelRef.current?.contains(t) && !bellRef.current?.contains(t)) setOpen(false);
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    window.addEventListener("mousedown", down);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("mousedown", down);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);

  // Журнал связи читаем здесь, один вызов на открытие панели: из него и точка у «Связи»,
  // и сама вкладка. Одна проверка при запуске нужна, чтобы знать, есть ли команда вообще.
  const connReq = useRef(0);
  const loadConn = useCallback((fresh = false) => {
    const id = ++connReq.current;
    // Повтор после ошибки - снова скелет; обычное обновление держит прежние данные на экране.
    setConn((c) => (fresh || c.status === "error" ? { status: "loading" } : c));
    connectionEvents(7)
      .then((l) => {
        if (id !== connReq.current) return;
        setConn({ status: "ok", events: Array.isArray(l) ? l : [] });
      })
      .catch((e) => {
        if (id !== connReq.current) return;
        // Команды в программе нет: вкладки «Связь» не будет совсем.
        if (/not found|unknown command|не найден/i.test(String(e))) setConnMissing(true);
        else setConn({ status: "error" });
      });
  }, []);
  useEffect(() => {
    loadConnRef.current = () => loadConn();
  }, [loadConn]);
  useEffect(() => loadConn(true), [loadConn]);
  useEffect(() => {
    if (open) loadConn();
  }, [open, loadConn]);
  const connOngoing = conn.status === "ok" && ongoingSeconds(conn.events) !== null;
  const shownTab: BellTab = connMissing ? "notices" : tab;

  const unread = items.filter((i) => !i.read).length;

  const markRead = async (ids: string[]) => {
    setItems((prev) => prev.map((i) => (ids.length === 0 || ids.includes(i.id) ? { ...i, read: true } : i)));
    setItems((await noticesMarkRead(ids).catch(() => items)) ?? items);
  };

  const quietOn = quiet.forever || quiet.until !== null;
  // Срок вышел, пока окно открыто, - колокольчик снова обычный.
  useEffect(() => {
    if (quiet.until === null) return;
    const left = quiet.until * 1000 - Date.now();
    const id = window.setTimeout(() => setQuiet({ until: null, forever: false }), Math.max(0, Math.min(left, 2 ** 31 - 1)));
    return () => window.clearTimeout(id);
  }, [quiet.until]);
  const setQuietFor = async (hours: number | null) => {
    setQuietMenu(false);
    setQuiet(await noticesQuietSet(hours).catch(() => quiet));
  };

  // Сразу убрать прочитанные на экране, затем взять список из программы.
  const clearRead = async () => {
    const before = items;
    setItems((prev) => prev.filter((i) => !i.read));
    setItems((await noticesClearRead().catch(() => before)) ?? before);
  };

  const openUpdate = async (item: NoticeItem) => {
    void markRead([item.id]);
    const info = await updateLatest().catch(() => null);
    if (info) {
      setOpen(false);
      openUpdateDialog(info);
    }
  };

  return (
    <>
      <button
        ref={bellRef}
        type="button"
        aria-label={`${unread ? `Уведомления: ${unread} новых` : "Уведомления"}${connOngoing ? ", сейчас нет связи" : ""}${quietOn ? ", не беспокоить" : ""}`}
        aria-expanded={open}
        onClick={() => {
          setFocusId(null);
          // Пока сбой идёт, панель открывается сразу на «Связи».
          if (!open && connOngoing && !connMissing) setTab("conn");
          setOpen((v) => !v);
          reload();
        }}
        className={cn(
          "relative flex w-11 items-center justify-center transition-colors duration-150 hover:bg-white/[0.06]",
          open ? "text-vb-fg" : "text-vb-silver-dim hover:text-vb-fg",
        )}
      >
        {/* «Не беспокоить» - перечёркнутый колокольчик, чтобы режим было видно всегда. */}
        {quietOn ? (
          <BellOff className="h-3.5 w-3.5" strokeWidth={2.25} data-testid="bell-quiet" />
        ) : (
          <Bell className="h-3.5 w-3.5" strokeWidth={2.25} />
        )}
        <AnimatePresence>
          {unread > 0 && (
            <motion.span
              initial={{ scale: 0 }}
              animate={{ scale: 1 }}
              exit={{ scale: 0 }}
              transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
              className="absolute right-1 top-1"
            >
              <span className="tnum relative grid h-[17px] min-w-[17px] place-items-center rounded-full bg-vb-emerald px-1 text-[11px] font-bold leading-none text-black">
                {unread > 9 ? "9+" : unread}
              </span>
            </motion.span>
          )}
        </AnimatePresence>
        {/* Связи нет прямо сейчас: ровная жёлтая точка (без числа, без мигания). */}
        <AnimatePresence>
          {connOngoing && (
            <motion.span
              data-testid="bell-conn-dot"
              aria-hidden
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
              className={cn(
                "absolute h-2 w-2 rounded-full border border-vb-bg bg-vb-warn",
                unread > 0 ? "bottom-1.5 right-1.5" : "right-2 top-2",
              )}
            />
          )}
        </AnimatePresence>
      </button>

      {createPortal(
        <AnimatePresence>
          {open && (
            <motion.div
              ref={panelRef}
              initial={reduced ? { opacity: 0 } : { opacity: 0, y: -6, scale: 0.98 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={reduced ? { opacity: 0 } : { opacity: 0, y: -4, scale: 0.98 }}
              transition={{ duration: 0.16, ease: [0.22, 1, 0.36, 1] }}
              role="dialog"
              aria-label="Уведомления"
              className="fixed right-3 top-10 z-[75] flex max-h-[calc(min(460px,100vh-56px)+2px)] w-[340px] origin-top-right flex-col overflow-hidden rounded-xl border border-vb-border bg-vb-surface shadow-[0_16px_48px_rgba(0,0,0,0.6)]"
            >
              {!connMissing && (
                <div className="shrink-0 border-b border-vb-border/70 px-3 py-2">
                  <TabSwitch value={shownTab} onChange={setTab} connAlert={connOngoing} />
                </div>
              )}
              <AutoHeight>
                <AnimatePresence mode="wait" initial={false}>
                  <motion.div
                    key={shownTab}
                    id={`bell-panel-${shownTab}`}
                    role={connMissing ? undefined : "tabpanel"}
                    aria-labelledby={connMissing ? undefined : `bell-tab-${shownTab}`}
                    initial={{ opacity: 0 }}
                    animate={{ opacity: 1, transition: { duration: 0.15, ease: [0.22, 1, 0.36, 1] } }}
                    exit={{ opacity: 0, transition: { duration: 0.08 } }}
                  >
                    {shownTab === "conn" ? (
                      <ConnectionHistory state={conn} onRetry={() => loadConn(true)} />
                    ) : (
                      <>
              <div className="sticky top-0 z-10 bg-vb-surface">
              <div className="flex h-[37px] items-center justify-between border-b border-vb-border/70 px-4">
                <div className="flex w-full items-center gap-3">
                  {unread > 0 && (
                    <button
                      type="button"
                      onClick={() => void markRead([])}
                      className="flex items-center gap-1 text-[11px] text-vb-silver-dim transition-colors hover:text-vb-emerald"
                    >
                      <CheckCheck className="h-3.5 w-3.5" />
                      Прочитать все
                    </button>
                  )}
                  {unread < items.length && (
                    <button
                      type="button"
                      onClick={() => void clearRead()}
                      title="Убрать прочитанные из списка"
                      className="flex items-center gap-1 text-[11px] text-vb-silver-dim transition-colors hover:text-vb-fg"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                      Очистить
                    </button>
                  )}
                  <button
                    type="button"
                    aria-label="Не беспокоить"
                    aria-expanded={quietMenu}
                    title="Не беспокоить"
                    onClick={() => setQuietMenu((v) => !v)}
                    className={cn(
                      "-mr-1 ml-auto grid h-6 w-6 place-items-center rounded-md transition-colors hover:bg-white/[0.06]",
                      quietOn || quietMenu ? "text-vb-fg" : "text-vb-silver-dim hover:text-vb-fg",
                    )}
                  >
                    <BellOff className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
              {(quietMenu || quietOn) && (
                <div className="shrink-0 border-b border-vb-border/70 bg-vb-surface-2/30 px-4 py-2.5">
                  {quietOn && (
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[12px] text-vb-silver">{quietText(quiet)}</span>
                      <button
                        type="button"
                        onClick={() => void setQuietFor(null)}
                        className="text-[11px] text-vb-silver-dim transition-colors hover:text-vb-fg"
                      >
                        Выключить
                      </button>
                    </div>
                  )}
                  {quietMenu && (
                    <div className={quietOn ? "mt-2" : ""}>
                      {!quietOn && (
                        <p className="text-[12px] leading-snug text-vb-silver-dim">
                          Не показывать уведомления в углу экрана. В колокольчике всё сохранится.
                        </p>
                      )}
                      <div className="mt-2 grid grid-cols-3 gap-1.5" role="group" aria-label="Не беспокоить на">
                        {QUIET_OPTIONS.map(([hours, label]) => (
                          <button
                            key={label}
                            type="button"
                            onClick={() => void setQuietFor(hours)}
                            className="rounded-md border border-vb-border px-2 py-1 text-center text-[11px] text-vb-silver transition-colors hover:border-vb-border-strong hover:text-vb-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50"
                          >
                            {label}
                          </button>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              )}
              </div>
              <div>
                {items.length === 0 ? (
                  <div className="px-4 py-8 text-center text-[12px] text-vb-silver-faint">Пока ничего нового</div>
                ) : (
                  items.map((i) => (
                    <div
                      key={i.id}
                      role="button"
                      tabIndex={0}
                      onClick={() => !i.read && void markRead([i.id])}
                      onKeyDown={(e) => e.key === "Enter" && !i.read && void markRead([i.id])}
                      className={cn(
                        "flex gap-3 border-b border-vb-border/50 px-4 py-3 transition-colors last:border-b-0",
                        !i.read ? "cursor-pointer bg-vb-emerald/[0.04] hover:bg-vb-emerald/[0.07]" : "hover:bg-vb-surface-2/40",
                        focusId === i.id && "ring-1 ring-inset ring-vb-emerald/40",
                      )}
                    >
                      <span className="mt-1.5 flex h-2 w-2 shrink-0">
                        {!i.read && <span className="h-2 w-2 rounded-full bg-vb-emerald" />}
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="flex items-baseline justify-between gap-2">
                          <span className={cn("min-w-0 text-[13px] leading-snug [overflow-wrap:anywhere]", i.read ? "text-vb-silver" : "font-semibold text-vb-fg")}>
                            {i.title}
                          </span>
                          {i.date && <span className="tnum shrink-0 text-[11px] text-vb-silver-faint">{formatDate(i.date)}</span>}
                        </div>
                        {i.body && (
                          <p className="mt-0.5 whitespace-pre-line text-[12px] leading-snug text-vb-silver-dim [overflow-wrap:anywhere]">{i.body}</p>
                        )}
                        {(i.kind === "update" || i.link) && (
                          <div className="mt-2">
                            {i.kind === "update" ? (
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void openUpdate(i);
                                }}
                                className="inline-flex items-center gap-1.5 rounded-lg bg-vb-emerald px-2.5 py-1 text-[12px] font-semibold text-black transition-colors hover:bg-vb-emerald-bright active:scale-[0.97]"
                              >
                                <Download className="h-3.5 w-3.5" />
                                Обновить
                              </button>
                            ) : (
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void markRead([i.id]);
                                  void noticeEvent(i.id, "clicked").catch(() => {});
                                  void import("@tauri-apps/plugin-opener").then((m) => m.openUrl(i.link!));
                                }}
                                className="inline-flex max-w-full items-start gap-1.5 rounded-lg border border-vb-border px-2.5 py-1 text-left text-[12px] text-vb-silver transition-colors hover:border-vb-border-strong [overflow-wrap:anywhere]"
                              >
                                <ExternalLink className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                                {i.link_label || "Подробнее"}
                              </button>
                            )}
                          </div>
                        )}
                      </div>
                    </div>
                  ))
                )}
              </div>
                      </>
                    )}
                  </motion.div>
                </AnimatePresence>
              </AutoHeight>
            </motion.div>
          )}
        </AnimatePresence>,
        document.body,
      )}
    </>
  );
}
