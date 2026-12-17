import { useCallback, useEffect, useRef, useState } from "react";
import { motion } from "framer-motion";
import { ChevronRight, Loader2, MessageSquareWarning, ShieldAlert, Stethoscope } from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import { Toggle } from "../components/Toggle";
import { PrivacyCard } from "../components/PrivacyCard";
import { ReportDialog } from "../components/ReportDialog";
import { openCheckSteps } from "../components/CheckSteps";
import { Button } from "../components/Button";
import { UpdateBanner } from "../components/UpdateBanner";
import { SettingsTransfer } from "../components/SettingsTransfer";
import { RestoreCard } from "../components/RestoreCard";
import { RouteSettings } from "../components/vpnRoute/RouteSettings";
import { useSwitchedOff } from "../lib/restore";
import { useStatus } from "../lib/status";
import { autostartGet, autostartSet, bridgeTaskRegister, openLoginItems, openWindowsSecurity } from "../lib/api";
import { fadeInUp, staggerContainer } from "../lib/motion";
import { isMac, isLinux, isWindows, osName } from "../lib/platform";
import { AV_HINT } from "../lib/winSecurity";
import { cn } from "../lib/cn";
import { isWinterSeason, setWinterMode, useWinterMode, type WinterMode } from "../lib/season";

/** Подпись группы - как на странице «Прокси». */
const GROUP = "mb-1.5 px-1 text-[11px] font-medium text-vb-silver-faint";
/** Строка-кнопка в группе помощи. */
const HELP_ROW =
  "flex w-full items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-white/[0.03] focus-visible:bg-white/[0.04] focus-visible:outline-none";

/*
  Настройки по группам: запуск, обновления и отчёты, помощь, перенос. Прокси-пул и назначения живут в
  своём разделе «Прокси» (сайдбар) - здесь только системное.
*/
export function Settings() {
  const { health, task, refresh } = useStatus();
  // Программа отключена («Вернуть как было»): «нет» у «Мост запускается сам» -
  // так и задумано, без предупреждения и «Исправить». Пока не знаем - тоже.
  const switchedOff = useSwitchedOff();
  const taskWarn = task !== null && !task.registered && switchedOff?.off === false;

  const [autostart, setAutostart] = useState<boolean | null>(null);
  /** macOS: объект входа добавлен, но ждёт разрешения в Системных настройках. */
  const [needsApproval, setNeedsApproval] = useState(false);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const [appVersion, setAppVersion] = useState<string>("");
  const [reportOpen, setReportOpen] = useState(false);
  const reportBtn = useRef<HTMLButtonElement>(null);

  const load = useCallback(async () => {
    const st = await autostartGet().catch(() => null);
    setAutostart(st?.enabled ?? false);
    setNeedsApproval(st?.needs_approval ?? false);
    setAppVersion(await getVersion().catch(() => ""));
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handleAutostartToggle = async () => {
    setAutostartBusy(true);
    setAutostartError(null);
    try {
      const st = await autostartSet(!autostart);
      setAutostart(st.enabled);
      setNeedsApproval(st.needs_approval);
    } catch {
      setAutostartError(
        isMac
          ? "Не получилось изменить автозапуск. Можно вручную: в Системных настройках откройте «Объекты входа»."
          : isLinux
            ? "Не получилось изменить автозапуск. Можно вручную: в программе «Автозапуск» или в папке ~/.config/autostart."
            : "Не получилось изменить автозапуск: нет прав в Windows. Можно вручную: откройте Пуск, затем «Автозагрузка».",
      );
    } finally {
      setAutostartBusy(false);
    }
  };

  // Задача автозапуска моста пропала - та же кнопка, что на «Обзоре».
  const [taskBusy, setTaskBusy] = useState(false);
  const [taskError, setTaskError] = useState<string | null>(null);
  const handleTaskRegister = async () => {
    setTaskBusy(true);
    setTaskError(null);
    try {
      await bridgeTaskRegister();
      await refresh();
    } catch (e) {
      setTaskError(String(e));
    } finally {
      setTaskBusy(false);
    }
  };

  return (
    <motion.div
      variants={staggerContainer}
      initial="hidden"
      animate="show"
      className="mx-auto flex w-full max-w-[520px] flex-col px-6 py-6"
    >
      <motion.header variants={fadeInUp}>
        <h1 className="text-[20px] font-semibold leading-tight tracking-[-0.02em] text-vb-fg">
          Настройки
        </h1>
      </motion.header>

      {/* ── Запуск: программа и мост ── */}
      <motion.section variants={fadeInUp} className="mt-5" aria-labelledby="settings-start">
        <h2 id="settings-start" className={GROUP}>
          Запуск
        </h2>
        <div className="surface-card divide-y divide-vb-border/70">
          <div className="px-4 py-3">
            <div className="flex items-center justify-between gap-4">
              <div className="min-w-0">
                <div className="text-[13px] text-vb-fg">Открывать при входе</div>
                <div className="text-[12px] text-vb-silver-faint">
                  Значок в {isMac ? "строке меню" : isLinux ? "верхней панели" : "трее"}. Мост работает и без этого
                </div>
              </div>
              {autostart === null ? (
                <Loader2 className="h-4 w-4 shrink-0 animate-spin text-vb-silver-dim" />
              ) : (
                <Toggle
                  checked={autostart}
                  onChange={handleAutostartToggle}
                  disabled={autostartBusy}
                  label="Автозапуск"
                  size="sm"
                />
              )}
            </div>
            {autostartError && <p className="mt-2 text-[12px] text-vb-warn">{autostartError}</p>}
            {!autostartError && needsApproval && (
              <p className="mt-2 text-[12px] leading-snug text-vb-warn">
                Разрешите в Системных настройках, раздел «Объекты входа»
              </p>
            )}
            {isMac && (autostartError || needsApproval) && (
              <Button size="sm" variant="secondary" className="mt-2" onClick={() => void openLoginItems().catch(() => {})}>
                Открыть «Объекты входа»
              </Button>
            )}
          </div>
          <div className="px-4 py-3">
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="text-[13px] text-vb-fg">Мост запускается сам</div>
                <div className="text-[12px] text-vb-silver-faint">Вместе с {osName}, даже без значка</div>
              </div>
              <span className="flex items-center gap-2">
                <span
                  className={cn(
                    "text-[12px]",
                    task?.registered ? "text-vb-emerald" : taskWarn ? "text-vb-warn" : "text-vb-silver-faint",
                  )}
                >
                  {task === null ? "-" : task.registered ? "да" : "нет"}
                </span>
                {taskWarn && (
                  <Button variant="secondary" size="sm" onClick={handleTaskRegister} disabled={taskBusy}>
                    {taskBusy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                    Исправить
                  </Button>
                )}
              </span>
            </div>
            {taskError && (
              <p role="alert" className="mt-2 text-[12px] leading-snug text-vb-loss">
                {taskError}
              </p>
            )}
            {/* Планировщику мешает антивирус: сразу в «Безопасность Windows», как в мастере. */}
            {isWindows && taskError && AV_HINT.test(taskError) && (
              <Button size="sm" variant="secondary" className="mt-2" onClick={() => void openWindowsSecurity().catch(() => {})}>
                <ShieldAlert className="h-3.5 w-3.5" aria-hidden />
                Безопасность Windows
              </Button>
            )}
          </div>
        </div>
      </motion.section>

      {/* ── Оформление: зимняя тема ── */}
      <motion.section variants={fadeInUp} className="mt-6" aria-labelledby="settings-look">
        <h2 id="settings-look" className={GROUP}>
          Оформление
        </h2>
        <div className="surface-card px-4 py-3">
          <WinterSetting />
        </div>
      </motion.section>

      {/* ── Обновления и отчёты: строка обновления, переключатели, версии ── */}
      <motion.div variants={fadeInUp}>
        <PrivacyCard
          top={<UpdateBanner embedded />}
          footer={
            <div className="flex items-center justify-between gap-3 px-4 py-2.5 text-[12px] text-vb-silver-faint">
              <span>Установлено</span>
              <span className="font-mono text-vb-silver-dim">
                Clod Helper {appVersion ? `v${appVersion}` : "-"} · мост {health ? `v${health.version}` : "-"}
              </span>
            </div>
          }
        />
      </motion.div>

      {/* ── Помощь ── */}
      <motion.section variants={fadeInUp} className="mt-6" aria-labelledby="settings-help">
        <h2 id="settings-help" className={GROUP}>
          Если что-то не так
        </h2>
        <div className="surface-card divide-y divide-vb-border/70 overflow-hidden">
          <button type="button" onClick={openCheckSteps} className={HELP_ROW}>
            <Stethoscope className="h-4 w-4 shrink-0 text-vb-silver-dim" aria-hidden />
            <span className="min-w-0 flex-1">
              <span className="block text-[13px] text-vb-fg">Проверка по шагам</span>
              <span className="block text-[12px] text-vb-silver-faint">Найдёт, на каком шаге не работает</span>
            </span>
            <ChevronRight className="h-4 w-4 shrink-0 text-vb-silver-faint" aria-hidden />
          </button>
          <button ref={reportBtn} type="button" onClick={() => setReportOpen(true)} className={HELP_ROW}>
            <MessageSquareWarning className="h-4 w-4 shrink-0 text-vb-silver-dim" aria-hidden />
            <span className="min-w-0 flex-1">
              <span className="block text-[13px] text-vb-fg">Сообщить о проблеме</span>
              <span className="block text-[12px] text-vb-silver-faint">Опишите, что случилось, - мы посмотрим</span>
            </span>
            <ChevronRight className="h-4 w-4 shrink-0 text-vb-silver-faint" aria-hidden />
          </button>
        </div>
      </motion.section>

      {/* ── Запасной путь к прокси: через VPN, если напрямую прокси не отвечает ── */}
      <motion.div variants={fadeInUp}>
        <RouteSettings />
      </motion.div>

      {/* ── Перенос на другой компьютер: редкое действие, внизу ── */}
      <motion.div variants={fadeInUp}>
        <SettingsTransfer />
      </motion.div>

      {/* ── Отключить и вернуть как было: самое редкое, в самом низу ── */}
      <motion.div variants={fadeInUp}>
        <RestoreCard onDone={() => void load()} />
      </motion.div>
      <ReportDialog open={reportOpen} onClose={() => setReportOpen(false)} returnFocusTo={reportBtn} />
    </motion.div>
  );
}

const WINTER_OPTS: { id: WinterMode; label: string }[] = [
  { id: "auto", label: "Авто" },
  { id: "on", label: "Вкл" },
  { id: "off", label: "Выкл" },
];

/** Зимнее оформление: авто по датам, всегда или никогда. */
function WinterSetting() {
  const mode = useWinterMode();
  const sub =
    mode === "auto"
      ? isWinterSeason()
        ? "Тихий снег и ледяные блики. Сейчас включено, выключится само 21 января"
        : "Тихий снег и ледяные блики с 10 декабря по 20 января"
      : mode === "on"
        ? "Тихий снег и ледяные блики в любое время года"
        : "Обычное оформление круглый год";
  return (
    <div className="flex items-center justify-between gap-4">
      <div className="min-w-0">
        <div className="text-[13px] text-vb-fg">Зимнее оформление</div>
        <div className="text-[12px] text-vb-silver-faint">{sub}</div>
      </div>
      <div
        className="flex shrink-0 rounded-lg border border-vb-border bg-vb-surface p-0.5"
        role="radiogroup"
        aria-label="Зимнее оформление"
      >
        {WINTER_OPTS.map(({ id, label }) => (
          <button
            key={id}
            type="button"
            role="radio"
            aria-checked={mode === id}
            onClick={() => setWinterMode(id)}
            className={cn(
              "relative h-7 rounded-md px-2.5 text-[12px] transition-colors",
              mode === id ? "text-vb-fg" : "text-vb-silver-faint hover:text-vb-silver",
            )}
          >
            {mode === id && (
              <motion.span
                layoutId="winter-switch"
                className="absolute inset-0 rounded-md bg-vb-surface-2"
                transition={{ type: "spring", bounce: 0, duration: 0.3 }}
              />
            )}
            <span className="relative">{label}</span>
          </button>
        ))}
      </div>
    </div>
  );
}
