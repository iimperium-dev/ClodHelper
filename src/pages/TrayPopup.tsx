import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  Activity,
  ExternalLink,
  Loader2,
  LogOut,
  Pause,
  Play,
  RotateCw,
} from "lucide-react";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { isMac } from "../lib/platform";
import { StatusOrb, type OrbState } from "../components/StatusOrb";
import { NumberTicker } from "../components/NumberTicker";
import { listen } from "@tauri-apps/api/event";
import {
  hideSelf,
  noticesList,
  noticesRefresh,
  quitApp,
  shimRestart,
  shimStart,
  shimStop,
  shimTest,
  showMainWindow,
  updateToastOpen,
} from "../lib/api";
import { formatUptime, useStatus } from "../lib/status";
import { bridgeStoppedShort, stopBridgeNote, useCutOff } from "../lib/pauseImpact";
import { Button } from "../components/Button";
import type { NoticeItem, ShimTestResult } from "../lib/types";
import { cn } from "../lib/cn";
import { TrayCause, useTrayProblem } from "../components/TrayCause";
import { TrayLaunch, useTrayApps } from "../components/TrayLaunch";
import { useSwitchedOffIdle } from "../lib/restore";

/*
  Трей-попап: компактная живая панель у иконки трея (левый клик) - паттерн
  Tailscale/WARP вместо нативного меню. Окно прозрачное, скрывается по blur
  (Rust), тень рисуем CSS. Всё управление - не открывая большого окна.
*/
export function TrayPopup() {
  // orb - единое состояние из StatusProvider (учитывает и «нестабилен»).
  const { status, health, refresh, orb } = useStatus();

  const [busy, setBusy] = useState<"start" | "stop" | "restart" | "test" | null>(null);
  const [testResult, setTestResult] = useState<ShimTestResult | null>(null);
  /** Ошибка последнего действия: без неё упавшая команда выглядит как
      «нажал и ничего не произошло». Держится до следующего действия:
      попап часто открывают уже после того, как ошибка случилась. */
  const [actionError, setActionError] = useState<string | null>(null);
  /** Удачный тест гаснет сам; таймер один - новый тест сбрасывает старый. */
  const okTimer = useRef<number | null>(null);
  const clearOkTimer = () => {
    if (okTimer.current !== null) window.clearTimeout(okTimer.current);
    okTimer.current = null;
  };
  useEffect(() => clearOkTimer, []);

  const loading = status === null;
  const running = status?.running ?? false;
  // Программу отключили («Отключить Clod Helper»): не «Мост остановлен» с
  // зелёной «Запустить» - она вернула бы только мост в обход мастера.
  // Включают снова в окне программы (там мастер), как и подсказка значка.
  const off = useSwitchedOffIdle(status);
  const problem = useTrayProblem();
  const trayApps = useTrayApps();
  // Кто без моста без связи (Claude, Telegram) - для вопроса перед остановкой и подписи.
  // Спрашиваем, когда мост стоит или человек тянется к «Остановить»: к вопросу ответ уже есть.
  const [nearStop, setNearStop] = useState(false);
  const [confirmStop, setConfirmStop] = useState(false);
  const cutOff = useCutOff((!loading && !running) || nearStop || confirmStop);
  const stoppedCut = !loading && !running && busy !== "stop" ? bridgeStoppedShort(cutOff) : null;
  // Мост запустили или остановили (тут же, в окне, сам) - старая ошибка
  // уже не про то, что сейчас.
  useEffect(() => {
    setActionError(null);
    setTestResult((r) => (r && !r.ok ? null : r));
  }, [running]);

  /** Команда моста уже идёт: двойной клик не запускает вторую. */
  const acting = useRef(false);
  /** Возвращает false, если команда не вышла (ошибка показана в окне). */
  const act = async (
    kind: "start" | "stop" | "restart",
    fn: () => Promise<unknown>,
  ): Promise<boolean> => {
    if (acting.current) return false;
    acting.current = true;
    setBusy(kind);
    setActionError(null);
    clearOkTimer();
    setTestResult(null);
    try {
      await fn();
      await refresh();
      return true;
    } catch (e) {
      setActionError(String(e));
      return false;
    } finally {
      acting.current = false;
      setBusy(null);
    }
  };

  const handleTest = async () => {
    setBusy("test");
    clearOkTimer();
    setTestResult(null);
    setActionError(null);
    try {
      const r = await shimTest();
      setTestResult(r);
      if (r.ok) okTimer.current = window.setTimeout(() => setTestResult(null), 6000);
    } catch (e) {
      setActionError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const openApp = async () => {
    await showMainWindow();
    await hideSelf();
  };

  // Обновление и непрочитанные уведомления - индикатор прямо в попапе.
  const [notices, setNotices] = useState<NoticeItem[]>([]);
  useEffect(() => {
    const reload = () => void noticesList().then(setNotices).catch(() => {});
    reload();
    const subs = [
      listen("notices:changed", reload),
      listen("update:available", reload),
      getCurrentWindow().onFocusChanged(({ payload }) => {
        if (!payload) return;
        reload();
        void noticesRefresh().catch(() => {});
      }),
    ];
    return () => subs.forEach((s) => void s.then((f) => f()));
  }, []);
  const update = notices.find((n) => n.kind === "update");
  const unreadNews = notices.filter((n) => n.kind === "news" && !n.read).length;
  const openUpdate = async () => {
    if (!update) return;
    await updateToastOpen(update.id);
    await hideSelf();
  };

  // macOS: значок сверху - панель висит от верха окна, а окно ровно по её
  // высоте (растёт вниз при результате теста). Без этого под панелью
  // оставалась невидимая область окна, перехватывающая клики.
  const panelRef = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    const el = panelRef.current;
    if (!isMac || !el) return;
    // + отступы окна: 3 сверху (вплотную к строке меню) и 10 снизу под тень.
    const fit = () => void getCurrentWindow().setSize(new LogicalSize(332, Math.ceil(el.offsetHeight) + 13)).catch(() => {});
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    // Каждое открытие - панель «выезжает» из значка вниз (CSS .tray-drop).
    const replay = () => {
      el.classList.remove("tray-drop");
      void el.offsetWidth;
      el.classList.add("tray-drop");
    };
    const un = getCurrentWindow().onFocusChanged(({ payload }) => payload && replay());
    return () => {
      ro.disconnect();
      void un.then((f) => f());
    };
  }, []);

  // Орб трея читается с первого взгляда и не мигает: сбой всех прокси - красный,
  // частичный - ровный жёлтый, иначе общий (зелёный, остановлен, загрузка).
  // Заголовок берётся из той же проблемы, так что цвет и слова не расходятся.
  const trayOrb: OrbState = off ? "paused" : running && problem ? (problem.level === "all" ? "down" : "warn") : orb;
  const allDown = running && problem?.level === "all";

  // Остановка моста - с вопросом прямо в трее: один случайный клик не должен
  // оставлять Claude без прокси. Отмена: Esc, уход из окна или 6 секунд.
  // (confirmStop объявлен выше: от него зависит, спрашивать ли, кто останется без связи.)
  const stopBtn = useRef<HTMLButtonElement | null>(null);
  const stopBox = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    if (!confirmStop) return;
    const t = window.setTimeout(() => {
      // Фокус был в вопросе - возвращаем на кнопку остановки, а не на body.
      if (stopBox.current?.contains(document.activeElement)) stopBtn.current?.focus();
      setConfirmStop(false);
    }, 6000);
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      setConfirmStop(false);
      stopBtn.current?.focus();
    };
    window.addEventListener("keydown", onKey);
    let un: Promise<() => void> | null = null;
    try {
      un = getCurrentWindow().onFocusChanged(({ payload }) => !payload && setConfirmStop(false));
    } catch {
      un = null;
    }
    return () => {
      window.clearTimeout(t);
      window.removeEventListener("keydown", onKey);
      void un?.then((f) => f()).catch(() => {});
    };
  }, [confirmStop]);
  useEffect(() => {
    if (!running) setConfirmStop(false);
  }, [running]);

  const crowded = !!problem && running && (!!update || !!testResult || !!actionError);

  return (
    // Windows: трей внизу - панель прижата к низу окна и растёт ВВЕРХ.
    // Клик по прозрачной зоне - закрыть (как клик мимо).
    <div
      className={cn(
        "flex h-screen w-screen flex-col",
        isMac ? "justify-start px-2.5 pb-2.5 pt-[3px]" : "justify-end p-2.5",
      )}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) void hideSelf();
      }}
    >
      <div
        ref={panelRef}
        // shrink-0: высота панели - по содержимому, а не по окну. Иначе окно
        // подгонялось под панель, панель под окно - и футер обрезался.
        className={cn(
          // [&>*]:shrink-0: блоки не сжимаются под высоту окна - при нехватке места
          // панель прокручивается, а не налезает сама на себя.
          "flex shrink-0 flex-col rounded-xl border [&>*]:shrink-0 border-vb-border bg-vb-bg shadow-[0_8px_28px_rgba(0,0,0,0.5)]",
          // Windows: окно фиксированной высоты. Если всё сразу не помещается
          // (причина, обновление, запуск с вопросом, тест), панель прокручивается,
          // а не уходит за верх окна. На macOS окно подгоняется под панель.
          isMac ? "overflow-hidden" : "max-h-full overflow-y-auto",
        )}
      >
        {/* Статус */}
        <div className="flex items-center gap-3 px-4 pb-3 pt-4">
          <StatusOrb state={trayOrb} size={11} />
          <div className="min-w-0 flex-1">
            <div className="truncate text-[14px] font-semibold leading-tight text-vb-fg">
              {loading ? "Проверяю…" : running ? (problem?.title ?? "Мост активен") : off ? "Clod Helper отключён" : "Мост остановлен"}
            </div>
            {/* Кто без моста без связи - целиком, переносом: обрезанное «Claude и Telegram без…» не читается. */}
            <div className={cn("tnum text-[11px] text-vb-silver-faint", stoppedCut ? "leading-snug" : "truncate")}>
              {busy === "stop"
                ? "Останавливаю…"
                : running
                  ? (problem?.subName !== undefined ? (
                      // Адрес и страна не обрезаются; обрезается только длинная метка. «+N» не показываем:
                      // важнее, какой прокси и что с ним.
                      <span className="flex min-w-0 flex-nowrap" title={problem.subtitle}>
                        <span className={cn("whitespace-nowrap", problem.subName.length <= 15 ? "shrink-0" : "min-w-0 truncate")}>{problem.subName}</span>
                        <span className={cn("whitespace-nowrap", problem.subName.length <= 15 ? "min-w-0 truncate" : "shrink-0")}>{problem.subTail}</span>
                      </span>
                    ) : problem?.subtitle ?? `работает ${formatUptime(health?.uptime_sec ?? status?.uptime_sec)}`)
                  : loading ? "" : (stoppedCut ?? (off ? "Включить снова можно в окне программы" : "приложения без прокси"))}
            </div>
          </div>
          {running ? (
            <div className="flex shrink-0 gap-1">
              {problem?.cause.action !== "restart" && (
                <button
                  type="button"
                  onClick={() => act("restart", shimRestart)}
                  disabled={busy !== null}
                  className="rounded-lg p-2 text-vb-silver-dim transition-colors hover:bg-vb-surface-2 hover:text-vb-silver focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50 active:scale-[0.95] disabled:opacity-35"
                  title="Перезапустить мост"
                  aria-label="Перезапустить мост"
                >
                  <RotateCw className={cn("h-4 w-4", busy === "restart" && "animate-spin")} />
                </button>
              )}
              <button
                ref={stopBtn}
                type="button"
                onClick={() => setConfirmStop((v) => !v)}
                onPointerEnter={() => setNearStop(true)}
                onPointerLeave={() => setNearStop(false)}
                onFocus={() => setNearStop(true)}
                onBlur={() => setNearStop(false)}
                disabled={busy !== null}
                aria-expanded={confirmStop}
                className={cn(
                  "rounded-lg p-2 text-vb-silver-dim transition-colors hover:bg-vb-surface-2 hover:text-vb-loss focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50 active:scale-[0.95] disabled:opacity-35",
                  busy === "stop" && "disabled:opacity-100",
                  confirmStop && "bg-vb-surface-2 text-vb-loss",
                )}
                title="Остановить мост"
                aria-label={busy === "stop" ? "Останавливаю мост" : "Остановить мост"}
              >
                {busy === "stop" ? <Loader2 className="h-4 w-4 animate-spin" /> : <Pause className="h-4 w-4" />}
              </button>
            </div>
          ) : loading || off ? null : (
            <button
              type="button"
              onClick={() => act("start", shimStart)}
              disabled={busy !== null}
              className="flex shrink-0 items-center gap-1 rounded-lg bg-vb-emerald px-2.5 py-1.5 text-[12px] font-semibold text-black transition-colors hover:bg-vb-emerald-bright focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50 focus-visible:ring-offset-2 focus-visible:ring-offset-vb-bg active:scale-[0.97] disabled:opacity-50"
            >
              <Play className="h-3.5 w-3.5" />
              Запустить
            </button>
          )}
        </div>

        {/* Вопрос перед остановкой */}
        <AnimatePresence initial={false}>
          {confirmStop && running && busy === null && (
            <motion.div
              key="stopq"
              initial={{ opacity: 0, height: 0 }}
              animate={{ opacity: 1, height: "auto" }}
              exit={{ opacity: 0, height: 0, pointerEvents: "none", transition: { duration: 0.14, ease: [0.22, 1, 0.36, 1] } }}
              transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
              className="overflow-hidden"
            >
              {/* Вид - как вопрос в строке в главном окне (ConfirmRow): вопрос,
                  под ним что будет, «Отмена» и спокойная кнопка с красным
                  текстом. В строку статуса он не помещается - трей узкий.
                  Отступы плотнее обычных: в окне 332x460 вопрос встаёт на
                  место прежней плашки, и панель не начинает прокручиваться. */}
              <div ref={stopBox} role="group" aria-label="Остановить мост?" data-testid="tray-stop-confirm" className="mx-4 mb-2 rounded-lg bg-vb-surface-2/50 px-3 py-2">
                <p className="text-[14px] font-semibold leading-snug text-vb-fg">Остановить мост?</p>{" "}
                {/* Строка есть всегда: пока узнаём, кто без связи, вопрос не скачет. */}
                <p className="mt-px text-[12px] leading-snug text-vb-silver-faint">{stopBridgeNote(cutOff) || " "}</p>
                <div className="mt-2 flex justify-end gap-1.5">
                  <Button
                    variant="ghost"
                    size="sm"
                    autoFocus
                    onClick={() => {
                      setConfirmStop(false);
                      stopBtn.current?.focus();
                    }}
                  >
                    Отмена
                  </Button>
                  <Button
                    variant="secondary-danger"
                    size="sm"
                    onClick={() => {
                      if (acting.current) return;
                      setConfirmStop(false);
                      void act("stop", shimStop);
                    }}
                  >
                    Остановить
                  </Button>
                </div>
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        {/* Что не так и что делать */}
        <TrayCause
          problem={running ? problem : null}
          restarting={busy === "restart"}
          onRestart={() => act("restart", shimRestart)}
          onOpenMain={openApp}
        />

        {/* Вышло обновление */}
        {update && (
          <button
            type="button"
            onClick={() => void openUpdate()}
            className="mx-4 mb-3 flex items-center gap-2.5 rounded-lg border border-vb-emerald/30 bg-vb-emerald/[0.07] px-3 py-2 text-left transition-colors hover:bg-vb-emerald/[0.12] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50 active:scale-[0.98]"
          >
            <span className="h-2 w-2 shrink-0 rounded-full bg-vb-emerald" aria-hidden />
            <span className="min-w-0 flex-1 truncate text-[12px] font-medium text-vb-fg">{update.title}</span>
            <span className="shrink-0 text-[11px] font-semibold text-vb-emerald">Обновить</span>
          </button>
        )}

        {/* Быстрый запуск приложений через мост */}
        <TrayLaunch
          apps={trayApps.apps}
          icons={trayApps.icons}
          running={loading ? null : running}
          // Отключена - «Сначала запустите мост» было бы неправдой: включают через мастер.
          hidden={allDown || off}
          onOpenMain={openApp}
        />

        {/* Ошибка последнего действия */}
        <AnimatePresence>
          {actionError && (
            <motion.p
              initial={{ opacity: 0, height: 0 }}
              animate={{ opacity: 1, height: "auto" }}
              exit={{ opacity: 0, height: 0 }}
              transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
              role="alert"
              className="overflow-hidden break-words px-4 pb-1 text-[11px] leading-snug text-vb-loss"
            >
              {actionError}
            </motion.p>
          )}
        </AnimatePresence>

        {/* Метрики. Окно трея невысокое: когда карточке причины тесно (рядом
            обновление или результат теста), цифры уходят - при сбое они не главное. */}
        <AnimatePresence initial={false}>
          {health && running && !allDown && !crowded && (
            <motion.div
              key="metrics"
              initial={{ opacity: 0, height: 0 }}
              animate={{ opacity: 1, height: "auto" }}
              exit={{ opacity: 0, height: 0, transition: { duration: 0.14, ease: [0.22, 1, 0.36, 1] } }}
              transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
              className="overflow-hidden"
            >
          <div className="mx-4 flex items-center justify-between rounded-lg bg-vb-surface px-3 py-2">
            <div className="text-center">
              <div className="font-mono text-[15px] font-semibold leading-none text-vb-fg">
                <NumberTicker value={health.via_upstream} />
              </div>
              <div className="mt-1 text-[11px] text-vb-silver-faint">
                прокси
              </div>
            </div>
            <div className="text-center">
              <div className="font-mono text-[15px] font-semibold leading-none text-vb-fg">
                <NumberTicker value={health.via_direct} />
              </div>
              <div className="mt-1 text-[11px] text-vb-silver-faint">
                напрямую
              </div>
            </div>
            <div className="text-center">
              <div className="font-mono text-[15px] font-semibold leading-none text-vb-emerald">
                <NumberTicker value={health.active} />
              </div>
              <div className="mt-1 text-[11px] text-vb-silver-faint">
                активных
              </div>
            </div>
            <div className="text-center">
              <div
                className={cn(
                  "font-mono text-[15px] font-semibold leading-none",
                  health.errors > 0 ? "text-vb-warn" : "text-vb-silver-faint",
                )}
              >
                <NumberTicker value={health.errors} />
              </div>
              <div className="mt-1 text-[11px] text-vb-silver-faint">
                ошибок
              </div>
            </div>
          </div>
            </motion.div>
          )}
        </AnimatePresence>

        {/* Тест */}
        <div className="px-4 pt-3">
          <button
            type="button"
            onClick={handleTest}
            disabled={busy !== null || !running}
            className="flex w-full items-center justify-center gap-2 rounded-lg border border-vb-border bg-vb-surface px-3 py-2 text-[13px] font-medium text-vb-silver transition-colors hover:border-vb-border-strong hover:bg-vb-surface-2 active:scale-[0.98] disabled:opacity-40"
          >
            {busy === "test" ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Activity className="h-3.5 w-3.5" />
            )}
            Тест соединения
          </button>
          <AnimatePresence>
            {testResult && (
              <motion.div
                initial={{ opacity: 0, height: 0 }}
                animate={{ opacity: 1, height: "auto" }}
                exit={{ opacity: 0, height: 0 }}
                transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
                className="overflow-hidden"
              >
                <div
                  role="status"
                  className={cn(
                    "tnum mt-1.5 flex items-start gap-2 rounded-lg px-3 py-1.5 text-[12px] leading-snug",
                    testResult.ok
                      ? "bg-vb-emerald/[0.08] text-vb-emerald"
                      : "bg-vb-loss/[0.08] text-vb-loss",
                  )}
                >
                  <span
                    className={cn(
                      "mt-[6px] h-1.5 w-1.5 shrink-0 rounded-full",
                      testResult.ok ? "bg-vb-emerald" : "bg-vb-loss",
                    )}
                  />
                  {testResult.ok ? (
                    <span className="min-w-0 truncate font-mono">
                      {`${testResult.external_ip ?? "OK"} · ${testResult.latency_ms ?? "-"} мс`}
                    </span>
                  ) : (
                    <span className="min-w-0 break-words">{testResult.error || "Соединение не прошло"}</span>
                  )}
                </div>
              </motion.div>
            )}
          </AnimatePresence>
        </div>

        {/* Футер */}
        <div className="mt-3 flex items-center justify-between border-t border-vb-border/60 px-2 py-1.5">
          <button
            type="button"
            onClick={openApp}
            className="flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-[12px] font-medium text-vb-silver-dim transition-colors hover:bg-vb-surface-2 hover:text-vb-silver active:scale-[0.97]"
          >
            <ExternalLink className="h-3.5 w-3.5" />
            Открыть приложение
            {unreadNews > 0 && (
              <span
                className="tnum grid h-[17px] min-w-[17px] place-items-center rounded-full bg-vb-emerald px-1 text-[11px] font-bold leading-none text-black"
                title={`Новых уведомлений: ${unreadNews}`}
              >
                {unreadNews}
              </span>
            )}
          </button>
          <button
            type="button"
            onClick={() => void quitApp()}
            className="flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-[12px] font-medium text-vb-silver-faint transition-colors hover:bg-vb-loss/10 hover:text-vb-loss active:scale-[0.97]"
            title="Закрыть программу. Прокси продолжит работать"
          >
            <LogOut className="h-3.5 w-3.5" />
            Выход
          </button>
        </div>
      </div>
    </div>
  );
}
