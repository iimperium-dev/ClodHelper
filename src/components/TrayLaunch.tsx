import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { AlertTriangle, Check, Loader2, RotateCw, X } from "lucide-react";
import { appsIcons, appsLaunch, appsList, appsRelaunch } from "../lib/api";
import { isRestartOffer } from "../lib/launch";
import type { AppProfileStatus } from "../lib/types";
import { AppIcon } from "./AppTile";
import { cn } from "../lib/cn";

const MAX_CELLS = 4;
const EASE = [0.22, 1, 0.36, 1] as const;

/** Что показать в ряду: добавленные (не убранные из списка) и установленные.
    Это то же условие, что у кнопки «Открыть» в «Приложениях». Claude Desktop - первым. */
export function launchable(apps: AppProfileStatus[]): AppProfileStatus[] {
  const list = apps.filter((a) => !a.hidden && a.installed);
  return [...list.filter((a) => a.id === "claude-desktop"), ...list.filter((a) => a.id !== "claude-desktop")];
}

const SHORT: Record<string, string> = {
  "Claude Desktop": "Claude",
  "ChatGPT Codex": "Codex",
  "Google Chrome": "Chrome",
  "Microsoft Edge": "Edge",
  "Visual Studio Code": "VS Code",
};

/** Короткое имя под значком: таблица известных, иначе длинное многословное - последнее слово. */
export function shortName(name: string): string {
  if (SHORT[name]) return SHORT[name];
  const words = name.trim().split(/\s+/);
  if (words.length > 1 && name.length > 9) return words[words.length - 1];
  return name;
}

/** Список приложений для ряда и их иконки. Перечитываются при каждом показе окна
    трея (окно прячется, а не пересоздаётся); старый список на экране, пока грузится новый. */
export function useTrayApps() {
  const [apps, setApps] = useState<AppProfileStatus[] | null>(null);
  const [icons, setIcons] = useState<Record<string, string>>({});
  useEffect(() => {
    let alive = true;
    const load = () => {
      void appsList()
        .then((l) => {
          if (!alive) return;
          setApps(launchable(l));
          const paths = l.map((a) => a.location).filter((p): p is string => !!p);
          if (paths.length) {
            appsIcons(paths)
              .then((g) => alive && setIcons(g))
              .catch(() => {});
          }
        })
        // Ошибка при первой загрузке - пустой ряд; при повторной остаётся прежний список.
        .catch(() => alive && setApps((cur) => cur ?? []));
    };
    load();
    let un: Promise<() => void> | null = null;
    try {
      un = getCurrentWindow().onFocusChanged(({ payload }) => payload && load());
    } catch {
      un = null;
    }
    return () => {
      alive = false;
      void un?.then((f) => f()).catch(() => {});
    };
  }, []);
  return { apps, icons };
}

interface Props {
  apps: AppProfileStatus[] | null;
  icons: Record<string, string>;
  /** Мост запущен: иначе значки неактивны. null - статус ещё грузится. */
  running: boolean | null;
  /** Не работает ни один прокси: запуск ничего не даст, ряд прячется. */
  hidden?: boolean;
  onOpenMain: () => void;
}

type Cell = Record<string, "busy" | "done">;
const without = (s: Cell, id: string): Cell => {
  const next = { ...s };
  delete next[id];
  return next;
};

/*
  Вопрос или причина под рядом. Та же логика, что у LaunchNotice в главном окне
  (вопрос с кнопкой «Перезапустить»; не вышло - текст ошибки), но в столбик:
  в окне трея 280 px, строка с кнопкой там не помещается.
*/
function TrayNote({ text, restart, onRestart, onClose }: { text: string; restart: boolean; onRestart: () => Promise<unknown>; onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const offer = restart && !failed;
  const run = async () => {
    setBusy(true);
    try {
      await onRestart();
      onClose();
    } catch (e) {
      setFailed(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div
      role={offer ? "status" : "alert"}
      className={cn(
        "mt-2 rounded-lg border px-3 py-2 text-[12px] leading-snug",
        offer ? "border-vb-warn/30 bg-vb-warn/[0.06] text-vb-silver" : "border-vb-loss/30 bg-vb-loss/[0.06] text-vb-loss",
      )}
    >
      <div className="flex items-start gap-2">
        <AlertTriangle className={cn("mt-0.5 h-3.5 w-3.5 shrink-0", offer ? "text-vb-warn" : "text-vb-loss")} aria-hidden />
        <span className="min-w-0 flex-1 break-words">{failed ?? text}</span>
        {!busy && (
          <button
            type="button"
            onClick={onClose}
            aria-label="Скрыть"
            className="-m-1 shrink-0 rounded p-1 text-vb-silver-faint hover:text-vb-silver focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50"
          >
            <X className="h-3.5 w-3.5" aria-hidden />
          </button>
        )}
      </div>
      {offer && (
        <button
          type="button"
          onClick={() => void run()}
          disabled={busy}
          className="mt-2 inline-flex items-center gap-1.5 rounded-lg border border-vb-border bg-vb-surface-2 px-3 py-1.5 text-[12px] font-medium text-vb-fg transition-colors hover:border-vb-border-strong active:scale-[0.97] disabled:opacity-60"
        >
          {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden /> : <RotateCw className="h-3.5 w-3.5" aria-hidden />}
          Перезапустить
        </button>
      )}
    </div>
  );
}

/*
  Трей: быстрый запуск. Клик по значку открывает приложение через мост
  (apps_launch), без захода в главное окно. Claude Desktop, открытый без
  прокси, отвечает предложением перезапуска - его показываем под рядом.
*/
export function TrayLaunch({ apps, icons, running, hidden, onOpenMain }: Props) {
  const [state, setState] = useState<Cell>({});
  const [note, setNote] = useState<{ id: string; text: string; restart: boolean } | null>(null);
  // Таймер «Открыт» - по одному на плитку; новый запуск отменяет старый, при уходе чистим все.
  const timers = useRef<Record<string, number>>({});
  const busy = useRef<Set<string>>(new Set());
  useEffect(
    () => () => {
      Object.values(timers.current).forEach((t) => window.clearTimeout(t));
      timers.current = {};
    },
    [],
  );
  // Окно трея прячется, а не закрывается: вопрос и текст ошибки сбрасываем при скрытии.
  useEffect(() => {
    let un: Promise<() => void> | null = null;
    try {
      un = getCurrentWindow().onFocusChanged(({ payload }) => {
        if (!payload) setNote(null);
      });
    } catch {
      un = null;
    }
    return () => void un?.then((f) => f()).catch(() => {});
  }, []);

  const show = running !== null && !hidden && !!apps && apps.length > 0;
  const more = apps && apps.length > MAX_CELLS ? apps.length - (MAX_CELLS - 1) : 0;
  const cells = apps ? (more ? apps.slice(0, MAX_CELLS - 1) : apps) : [];
  const enabled = running === true;

  const launch = async (app: AppProfileStatus) => {
    // Пока плитка запускается, повторный клик игнорируем.
    if (busy.current.has(app.id)) return;
    busy.current.add(app.id);
    const old = timers.current[app.id];
    if (old !== undefined) {
      window.clearTimeout(old);
      delete timers.current[app.id];
    }
    setNote(null);
    setState((s) => ({ ...s, [app.id]: "busy" }));
    try {
      await appsLaunch(app.id);
      setState((s) => ({ ...s, [app.id]: "done" }));
      timers.current[app.id] = window.setTimeout(() => {
        delete timers.current[app.id];
        setState((s) => without(s, app.id));
      }, 2000);
    } catch (e) {
      setState((s) => without(s, app.id));
      setNote({ id: app.id, text: String(e), restart: isRestartOffer(e) });
    } finally {
      busy.current.delete(app.id);
    }
  };

  return (
    <AnimatePresence initial={false}>
      {show && (
        <motion.div
          key="launch"
          initial={{ opacity: 0, height: 0 }}
          animate={{ opacity: 1, height: "auto" }}
          exit={{ opacity: 0, height: 0, transition: { duration: 0.14, ease: EASE } }}
          transition={{ duration: 0.2, ease: EASE }}
          className="overflow-hidden"
          data-testid="tray-launch"
        >
          <div className="px-4 pb-3">
            <div className="mb-1 text-[11px] text-vb-silver-faint">
              {enabled ? "Открыть через мост" : "Сначала запустите мост"}
            </div>
            <div className="grid grid-cols-4 gap-1">
              {cells.map((app) => {
                const st = state[app.id];
                return (
                  <button
                    key={app.id}
                    type="button"
                    onClick={() => void launch(app)}
                    disabled={!enabled}
                    aria-label={`Открыть ${app.name} через мост`}
                    title={enabled ? `Открыть ${app.name} через мост` : "Сначала запустите мост"}
                    className="flex min-w-0 flex-col items-center gap-1 rounded-lg px-1 pb-1.5 pt-2 transition-[transform,background-color] duration-150 hover:bg-vb-surface-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50 active:scale-[0.97] disabled:cursor-not-allowed disabled:hover:bg-transparent disabled:active:scale-100"
                  >
                    <span className="relative">
                      <span className={cn("block transition-opacity duration-150", st === "busy" && "opacity-40")}>
                        <AppIcon name={app.name} icon={icons[app.location ?? ""]} size={36} dim={!enabled} />
                      </span>
                      <AnimatePresence mode="wait" initial={false}>
                        {st === "busy" && (
                          <motion.span
                            key="busy"
                            initial={{ opacity: 0 }}
                            animate={{ opacity: 1 }}
                            exit={{ opacity: 0 }}
                            transition={{ duration: 0.15, ease: EASE }}
                            className="absolute inset-0 grid place-items-center text-vb-fg"
                          >
                            <Loader2 className="h-4 w-4 animate-spin" aria-hidden />
                          </motion.span>
                        )}
                        {st === "done" && (
                          <motion.span
                            key="done"
                            initial={{ opacity: 0, scale: 0.7 }}
                            animate={{ opacity: 1, scale: 1 }}
                            exit={{ opacity: 0 }}
                            transition={{ duration: 0.18, ease: EASE }}
                            className="absolute -bottom-1 -right-1 grid h-4 w-4 place-items-center rounded-full border-2 border-vb-bg bg-vb-emerald text-black"
                          >
                            <Check className="h-2.5 w-2.5" strokeWidth={4} aria-hidden />
                          </motion.span>
                        )}
                      </AnimatePresence>
                    </span>
                    <span
                      className={cn(
                        "w-full truncate text-center text-[11px] leading-tight transition-colors duration-150",
                        st === "done" ? "text-vb-emerald" : enabled ? "text-vb-silver" : "text-vb-silver-faint",
                      )}
                    >
                      {st === "done" ? "Открыт" : shortName(app.name)}
                    </span>
                  </button>
                );
              })}
              {more > 0 && (
                <button
                  type="button"
                  onClick={onOpenMain}
                  aria-label={`Ещё ${more} - открыть Clod Helper`}
                  className="flex min-w-0 flex-col items-center gap-1 rounded-lg px-1 pb-1.5 pt-2 transition-[transform,background-color] duration-150 hover:bg-vb-surface-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50 active:scale-[0.97]"
                >
                  <span className="grid h-9 w-9 place-items-center rounded-[22%] border border-vb-border bg-vb-surface text-vb-silver-dim">
                    <span className="tnum text-[13px] font-semibold leading-none">+{more}</span>
                  </span>
                  <span className="w-full truncate text-center text-[11px] leading-tight text-vb-silver-dim">Ещё</span>
                </button>
              )}
            </div>
            <AnimatePresence initial={false}>
              {note && (
                <motion.div
                  key={`${note.id}:${note.text}`}
                  initial={{ opacity: 0, height: 0 }}
                  animate={{ opacity: 1, height: "auto" }}
                  exit={{ opacity: 0, height: 0, transition: { duration: 0.14 } }}
                  transition={{ duration: 0.18, ease: EASE }}
                  className="overflow-hidden"
                >
                  <TrayNote
                    key={`${note.id}:${note.text}`}
                    text={note.text}
                    restart={note.restart}
                    onRestart={() => appsRelaunch(note.id)}
                    onClose={() => setNote(null)}
                  />
                </motion.div>
              )}
            </AnimatePresence>
          </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
