import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import { Check, Loader2, RotateCw, X } from "lucide-react";
import { Toggle } from "./Toggle";
import { CountryFlag } from "./CountryFlag";
import { CopyIp } from "./CopyIp";
import { hostOnly, hostPort, loadGeoCache, saveGeoCache } from "../lib/proxyGeo";
import { AppIcon } from "./AppTile";
import { ConfirmRow, InPlaceConfirm } from "./ConfirmStrip";
import { useDialogFocus } from "../lib/useDialogFocus";
import { removeNote } from "../lib/removeApp";
import type { RowAction, RowStatus } from "./AppRow";
import {
  appsCreateShortcut,
  appsNoProxySet,
  appsSettingsSet,
  appsStoreProbe,
  leakGuardSet,
  leakGuardStatus,
  browserPolicySet,
  browserPolicyStatus,
  checkProxy,
  claudeTelemetryGet,
  claudeTelemetrySet,
  antigravityStatus,
  antigravityPatchSet,
  proxiesGet,
  proxyAssignmentsGet,
  proxyAssignmentsSet,
  proxyLabelsGet,
} from "../lib/api";
import type { AppFolder } from "../lib/appLayout";
import type { AntigravityStatus, BridgeApply } from "../lib/api";
import type { AppProfileStatus, BrowserPolicyStatus, LeakGuardStatus, ProxyCheckResult } from "../lib/types";
import { cn } from "../lib/cn";
import { isMac, isLinux } from "../lib/platform";
import { ClaudeUpdateSection, ClaudeUpdateOther } from "./ClaudeUpdateSection";
import { useStatus, type ProxyState } from "../lib/status";
import { CODE_MODES, applyCodeMode, codeModeDone, codeModeOf, type CodeMode } from "../lib/codeMode";
import { reloadRoute } from "../lib/vpnRoute";
import { countryName } from "../lib/shopClaim";


/** Сервис защиты от утечек (брандмауэр: pf на macOS, Windows) по id приложения.
    На Linux защиты пока нет - переключатель не показывается. */
const GUARD_OF: Record<string, { id: string; sub: string }> = isLinux ? {} : {
  "claude-desktop": {
    id: "claude",
    sub: isMac
      ? "Брандмауэр закрывает прямой выход к Claude - IP не уйдёт, даже если программа обойдёт мост"
      : "Брандмауэр закрывает прямой выход к Claude и WebRTC - IP не уйдёт, даже если программа обойдёт мост",
  },
  telegram: {
    id: "telegram",
    sub: "Если прокси упадёт, Telegram не переключится на прямое соединение - будет ждать прокси",
  },
  // Только Windows: на Mac брандмауэр не различает программы.
  ...(isMac
    ? {}
    : {
        codex: {
          id: "codex",
          sub: "Брандмауэр закрывает WebRTC (голос, звонки) - он ходит мимо прокси и выдаёт настоящий IP",
        },
      }),
};

/** Встроенные, чей прокси - назначение сервиса (мост роутит по доменам). */
const GROUP_OF: Record<string, string> = {
  "claude-desktop": "anthropic",
  codex: "openai",
  telegram: "telegram",
};

/** Строка выбора прокси: как в «Прокси» - имя, флаг и страна, IP (копируется), пинг. */
function ProxyChoice({
  title,
  hint,
  badge,
  url,
  geo,
  live,
  selected,
  busy,
  disabled,
  onPick,
  shown,
  refused,
}: {
  title: string;
  /** Этот прокси не пускает программу (проверено соединением). */
  refused?: boolean;
  hint?: string;
  badge?: string;
  url?: string;
  geo?: ProxyCheckResult;
  live?: ProxyState;
  selected: boolean;
  busy: boolean;
  disabled: boolean;
  onPick: () => void;
  shown?: string;
}) {
  const ms = live?.ms;
  const state = live?.state ?? "unknown";
  const dot =
    state === "down"
      ? "bg-vb-loss"
      : state === "unstable" || state === "slow"
        ? "bg-vb-warn"
        : state === "ok"
          ? "bg-vb-emerald"
          : "bg-vb-silver-faint";
  return (
    <div
      role="radio"
      aria-checked={selected}
      tabIndex={disabled ? -1 : 0}
      onClick={() => !disabled && onPick()}
      onKeyDown={(e) => {
        if (!disabled && (e.key === "Enter" || e.key === " ")) {
          e.preventDefault();
          onPick();
        }
      }}
      className={cn(
        "relative flex w-full cursor-pointer items-center gap-3 px-3.5 py-2.5 text-left outline-none transition-colors",
        "hover:bg-vb-surface-2/60 focus-visible:bg-vb-surface-2/60",
        selected && "bg-vb-emerald/[0.05]",
        disabled && "cursor-default",
      )}
    >
      {/* Радио-кружок: выбранный - зелёный с точкой */}
      <span
        className={cn(
          "flex h-4 w-4 shrink-0 items-center justify-center rounded-full border transition-colors",
          selected ? "border-vb-emerald bg-vb-emerald/15" : "border-vb-border-strong",
        )}
      >
        {selected &&
          (busy ? (
            <Loader2 className="h-2.5 w-2.5 animate-spin text-vb-emerald" />
          ) : (
            <span className="h-1.5 w-1.5 rounded-full bg-vb-emerald" />
          ))}
      </span>
      <span className="min-w-0 flex-1">
        <span className="flex min-w-0 items-center gap-1.5">
          <span className={cn("truncate text-[13px]", selected ? "font-semibold text-vb-fg" : "text-vb-fg")}>
            {title}
          </span>
          {!refused && hint && <span className="truncate text-[11px] text-vb-silver-faint">{hint}</span>}
          {badge && (
            <span className="shrink-0 text-[11px] text-vb-emerald/80">{badge}</span>
          )}
          {refused && badge && (
            <span aria-hidden="true" className="shrink-0 text-[11px] text-vb-silver-faint">
              ·
            </span>
          )}
          {refused && <span className="shrink-0 text-[11px] text-vb-warn">не пускает</span>}
        </span>
        {url && (
          <span className="mt-1 flex min-w-0 items-center gap-1.5 whitespace-nowrap text-[11px] leading-none text-vb-silver-faint">
            {geo?.country_code && (
              <>
                <span className="inline-flex shrink-0 items-center gap-1.5">
                  <CountryFlag code={geo.country_code} />
                  {(geo.country_code ? countryName(geo.country_code) : null) ?? geo.country_name ?? geo.country_code}
                </span>
                <span aria-hidden="true">·</span>
              </>
            )}
            <CopyIp text={shown ?? hostOnly(url)} copy={hostOnly(url)} />
          </span>
        )}
      </span>
      {url && (
        <span
          className={cn(
            "tnum flex shrink-0 items-center gap-1.5 whitespace-nowrap font-mono text-[11px]",
            state === "down" ? "text-vb-loss" : state === "unstable" || state === "slow" ? "text-vb-warn" : "text-vb-silver-dim",
          )}
          title={live?.reason}
        >
          {state === "down" ? "не работает" : ms === undefined || ms === null ? "" : `${ms} мс`}
          <span className={cn("h-1.5 w-1.5 rounded-full", dot)} />
        </span>
      )}
    </div>
  );
}

interface Props {
  app: AppProfileStatus | null;
  icon?: string;
  status: RowStatus | null;
  folders: AppFolder[];
  onMoveToFolder: (folderId: string) => void;
  /** Убрать из списка (после подтверждения в окне). Ошибка - строкой в окне. */
  onRemove: () => Promise<void>;
  onRelaunch: () => Promise<void>;
  onChanged: (apps?: AppProfileStatus[]) => void;
  onClose: () => void;
  /** Действия приложения, что раньше жили в меню «…» строки (ярлыки у
      Claude, «Отключить прокси Claude», окно прокси Telegram…). */
  actions?: RowAction[];
  /** Прокси приложения сменили, а оно открыто - ждёт перезапуска. */
  needsRestart?: boolean;
  /** Новый прокси сохранён (приложению с флагом запуска нужен перезапуск). */
  onProxySaved?: (appId: string) => void;
  /** Программа сейчас открыта. */
  running?: boolean;
  /** Окно на движке Edge ждёт разрешения Windows: «Разрешить» (окно прав). */
  onStoreGrant?: () => Promise<void>;
}

/*
  Настройки приложения - шторка в духе iOS: прокси (Авто / конкретный из
  пула), «весь трафик или только AI», папка, ярлыки, убрать из списка.
  Выбор прокси - черновик: снизу всплывает «Сохранить» / ✕, без
  сохранения ничего не меняется. Сохранили, а приложение открыто - та же
  панель предлагает перезапустить его: прокси применяется при запуске.
*/
export function AppSettingsModal({
  app,
  icon,
  status,
  folders,
  onMoveToFolder,
  onRemove,
  onRelaunch,
  onChanged,
  onClose,
  actions = [],
  needsRestart = false,
  onProxySaved,
  running = false,
  onStoreGrant,
}: Props) {
  /** Выбранный, но ещё не сохранённый прокси (null - изменений нет). */
  const [draft, setDraft] = useState<number | null>(null);
  /** Панель перезапуска закрыли крестиком - в этот раз не показываем. */
  const [restartHidden, setRestartHidden] = useState(false);
  const [pool, setPool] = useState<string[]>([]);
  const [labels, setLabels] = useState<Record<string, string>>({});
  const [assign, setAssign] = useState<Record<string, number>>({});
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [policy, setPolicy] = useState<BrowserPolicyStatus | null>(null);
  const [guard, setGuard] = useState<LeakGuardStatus | null>(null);
  /** Claude Desktop: мост не выпускает его телеметрию (null - ещё не знаем). */
  const [telemetryOff, setTelemetryOff] = useState<boolean | null>(null);
  const [agPatch, setAgPatch] = useState<AntigravityStatus | null>(null);
  const [agError, setAgError] = useState<string | null>(null);
  // Тело прокручено - под закреплённой шапкой появляется линия.
  const [scrolled, setScrolled] = useState(false);
  // Системные переменные прокси (Claude Code в терминале) - общее состояние.
  const { env, setEnv, health, refresh, proxies } = useStatus();
  // Гео прокси - общий с экраном «Прокси» кэш; недостающее проверяем фоном.
  const [geo, setGeo] = useState<Record<string, ProxyCheckResult>>(loadGeoCache);
  const envForeign = !!env?.present && !env.points_to_bridge;
  const guardOf = app ? GUARD_OF[app.id] : undefined;

  // Загрузка - только при открытии другого приложения (по id): родитель
  // перерисовывается после каждого действия, и по ссылке на app/onClose окно
  // сбрасывало подсказку «Сохранено» / текст ошибки сразу после показа.
  const appId = app?.id;
  useEffect(() => {
    if (!appId) return;
    setNote(null);
    setScrolled(false);
    setDraft(null);
    setRestartHidden(false);
    void Promise.all([
      proxiesGet().then(setPool).catch(() => {}),
      proxyLabelsGet().then(setLabels).catch(() => {}),
      proxyAssignmentsGet().then(setAssign).catch(() => {}),
      browserPolicyStatus(appId).then(setPolicy).catch(() => setPolicy(null)),
      GUARD_OF[appId] ? leakGuardStatus().then(setGuard).catch(() => setGuard(null)) : Promise.resolve(),
      appId === "claude-desktop"
        ? claudeTelemetryGet().then(setTelemetryOff).catch(() => setTelemetryOff(null))
        : Promise.resolve(setTelemetryOff(null)),
      appId === "antigravity"
        ? antigravityStatus().then(setAgPatch).catch(() => setAgPatch(null))
        : Promise.resolve(setAgPatch(null)),
    ]);
    setAgError(null);
  }, [appId]);
  useEffect(() => {
    if (!appId) return;
    let alive = true;
    for (const url of pool) {
      const key = hostPort(url);
      if (geo[key]?.country_code) continue;
      void checkProxy(url)
        .then((r) => {
          if (!alive || !r?.country_code) return;
          setGeo((old) => {
            const next = { ...old, [key]: r };
            saveGeoCache(next);
            return next;
          });
        })
        .catch(() => {});
    }
    return () => {
      alive = false;
    };
    // geo намеренно не в deps: проверяем один раз на открытие
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [appId, pool]);
  // Фокус: на «Закрыть» при открытии, Tab внутри окна, Esc закрывает,
  // после закрытия - обратно на шестерёнку.
  const dialogRef = useRef<HTMLDivElement>(null);
  const closeBtnRef = useRef<HTMLButtonElement>(null);
  useDialogFocus(!!appId, dialogRef, closeBtnRef, onClose);

  // «Убрать из списка» - в два клика, с тем, что ещё снимется.
  const [removeAsk, setRemoveAsk] = useState<{ note: string | null } | null>(null);
  const [removeBusy, setRemoveBusy] = useState(false);
  const [removeError, setRemoveError] = useState<string | null>(null);
  useEffect(() => {
    setRemoveAsk(null);
    setRemoveBusy(false);
    setRemoveError(null);
  }, [appId]);
  // Ответ про защиту приходит позже: не дописываем его в окно другого приложения.
  const askFor = useRef<string | null>(null);
  useEffect(() => {
    askFor.current = null;
  }, [appId]);
  const removing = useRef(false);
  const askRemove = async () => {
    if (!appId) return;
    askFor.current = appId;
    setRemoveError(null);
    setRemoveAsk({ note: null });
    const note = await removeNote(appId, app?.installed ?? true, app?.store, app?.name, running);
    if (askFor.current === appId && note) setRemoveAsk((r) => (r ? { note } : r));
  };

  // «Перезапустить WhatsApp» - тоже в два клика: в окне может идти звонок.
  const [restartAsk, setRestartAsk] = useState(false);
  const [restartBusy, setRestartBusy] = useState(false);
  const [restartError, setRestartError] = useState<string | null>(null);
  useEffect(() => {
    setRestartAsk(false);
    setRestartBusy(false);
    setRestartError(null);
  }, [appId]);
  const confirmRestart = async () => {
    if (restartBusy) return;
    setRestartBusy(true);
    setRestartError(null);
    try {
      await onRelaunch();
      setRestartAsk(false);
      setNote("Перезапущено");
    } catch (e) {
      setRestartError(String(e).replace(/^Error:\s*/i, ""));
    } finally {
      setRestartBusy(false);
    }
  };
  const confirmRemove = async () => {
    if (removing.current) return;
    removing.current = true;
    setRemoveBusy(true);
    setRemoveError(null);
    try {
      await onRemove();
    } catch (e) {
      setRemoveError(String(e));
    } finally {
      removing.current = false;
      setRemoveBusy(false);
    }
  };

  // Программа из магазина со своей группой адресов (WhatsApp) - как сервис.
  const group = app ? (app.store?.group ?? GROUP_OF[app.id]) : undefined;
  // У неё прокси всегда выбран явно: «Авто» взял бы самый быстрый, а он
  // может её не пускать. Назначения ещё нет - основной.
  const storeGroup = !!app?.store?.group;
  const current = !app ? -1 : group ? (assign[group] ?? (storeGroup ? 0 : -1)) : (app.proxy ?? -1);
  // Окно на движке Edge (магазин): прокси - настройкой Windows, не флагом запуска.
  const webview = app?.store?.route === "webview";
  const storeState = app?.store?.state;
  /** Окно на движке Edge с готовой настройкой: открытое - можно перезапустить. */
  const storeRestart = webview && storeState === "ready" && !app?.store?.forbidden && running;
  /** Перезапускать «через мост» нечего: окно на движке Edge или программа, которую пока нельзя пустить. */
  const noBridgeRelaunch = webview || app?.store?.route === "none";
  const launchable = app ? !group && !webview : false; // VS Code и свои: флаг --proxy-server
  /** Режим «Без прокси»: программа открывается без переменных прокси. */
  const direct = !!app?.no_proxy;
  /** Его можно включить: программа со своим файлом (не только из магазина). */
  const directOk = !!app && app.installed && launchable && app.kind !== "msix" && app.id !== "claude-desktop" && !app.store;
  /** Прокси, что не пускают программу (проверено соединением). */
  const blocked = new Set(app?.store?.blocked ?? []);
  const guardOn = !!guardOf && !!guard?.enabled && guard.services.split(",").includes(guardOf.id);

  // Режим Claude Code вне приложения: переменные прокси (вкл/выкл) и режим
  // общего входа моста (только AI / всё). Через него ходят только программы,
  // понимающие системный прокси, - остальные приложения он не трогает.
  const codeMode = codeModeOf(env, health);
  const pickCodeMode = (m: CodeMode) => {
    if (m === codeMode) return;
    void run(() => applyCodeMode(m, { env, health, setEnv, refresh }).then(() => null), codeModeDone(m));
  };

  const toggleGuard = () => {
    if (!guardOf) return;
    const list = new Set(guard?.enabled ? guard.services.split(",").filter(Boolean) : []);
    if (guardOn) list.delete(guardOf.id);
    else list.add(guardOf.id);
    void run(async () => {
      setGuard(await leakGuardSet([...list]));
      return null;
    }, guardOn ? "Защита снята" : "Защита включена");
  };

  // Те же сервисы заново: скрипт ставит правила на нынешние exe.
  const refreshGuard = () => {
    if (!guard?.enabled) return;
    const list = guard.services.split(",").filter(Boolean);
    void run(async () => {
      setGuard(await leakGuardSet(list));
      return null;
    }, "Защита обновлена");
  };

  const toggleTelemetry = () => {
    if (telemetryOff === null) return;
    const next = !telemetryOff;
    void run(async () => {
      setTelemetryOff(await claudeTelemetrySet(next));
      return null;
    }, next ? "Телеметрия Claude больше не уходит" : "Телеметрия Claude снова отправляется");
  };

  // Патч региона Antigravity: накладывает/откатывает прямо в файлах программы.
  // Если Antigravity открыт, бэкенд вернёт понятную ошибку - показываем её.
  const toggleAgPatch = () => {
    if (busy) return;
    const next = !(agPatch?.enabled ?? false);
    setAgError(null);
    void run(async () => {
      try {
        setAgPatch(await antigravityPatchSet(next));
      } catch (e) {
        setAgError(String(e));
        setAgPatch(await antigravityStatus().catch(() => null) as AntigravityStatus | null);
      }
      return null;
    });
  };

  /** `done` - текст после успеха; функцией - если он зависит от того, как прошло. */
  const run = async (fn: () => Promise<unknown>, done?: string | (() => string)) => {
    setBusy(true);
    setNote(null);
    try {
      const r = await fn();
      onChanged(Array.isArray(r) ? (r as AppProfileStatus[]) : undefined);
      if (done) setNote(typeof done === "function" ? done() : done);
    } catch (e) {
      setNote(String(e));
    } finally {
      setBusy(false);
    }
  };

  /** Сохранить прокси/режим трафика. Браузер с политикой «Всегда через мост»
      переводим на новый вход моста сразу: политика главнее флагов запуска,
      и без этого браузер остался бы на прежнем входе. */
  const saveTraffic = async (proxy: number | null, full: boolean | null) => {
    if (!app) return null;
    const r = await appsSettingsSet(app.id, proxy, full);
    if (policy?.configured) setPolicy(await browserPolicySet(app.id, true));
    return r;
  };

  // Выбор - только черновик; сохраняет кнопка на панели снизу.
  const pickProxy = (v: number) => {
    if (!app || busy) return;
    setDraft(v === current ? null : v);
  };

  const saveDraft = () => {
    if (!app || draft === null) return;
    const v = draft;
    if (group) {
      // Сервис (Claude, ChatGPT, Telegram): мост перезапускается и сразу ведёт
      // его через новый прокси - перезапуск приложения не нужен. Программу из
      // магазина (WhatsApp) мост переводит на ходу, не обрывая соединений.
      const next = { ...assign };
      if (v < 0) delete next[group];
      else next[group] = v;
      let how: BridgeApply = "nothing";
      void run(
        async () => {
          how = await proxyAssignmentsSet(next);
          // Claude мог уйти на другой прокси: запасной путь смотрит на него.
          reloadRoute();
          setAssign(next);
          setDraft(null);
          // Программа из магазина: проверить новый прокси (если ещё не
          // проверяли) - строка узнаёт, пускает ли он её.
          return app.store ? await appsStoreProbe(app.id) : null;
        },
        () => (how === "restart" ? "Сохранено - мост перезапущен" : "Сохранено"),
      );
    } else {
      void run(async () => {
        const r = await saveTraffic(v < 0 ? null : v, app.full_proxy ?? null);
        setDraft(null);
        setRestartHidden(false);
        onProxySaved?.(app.id);
        return r;
      });
    }
  };

  const relaunchNow = () => void run(onRelaunch, "Перезапущено через новый прокси");
  const selectedV = draft ?? current;
  const bar: "save" | "restart" | null =
    draft !== null ? "save" : needsRestart && !restartHidden && app?.installed ? "restart" : null;

  const liveOf = (url: string) => proxies.find((p) => p.url === url);
  // Один IP на разных портах - показываем с портом, иначе строки неотличимы.
  const shownOf = (url: string) =>
    pool.filter((u) => hostOnly(u) === hostOnly(url)).length > 1 ? hostPort(url) : hostOnly(url);
  const options = [
    // «Авто» = основной прокси пула (при его падении мост уходит на запасные)
    ...(storeGroup
      ? []
      : [{ v: -1, title: "Авто", hint: "основной, при сбое - запасной" as string | undefined, badge: undefined as string | undefined, url: pool[0] }]),
    ...pool.map((url, i) => ({
      v: i,
      title: labels[url] || `Прокси ${i + 1}`,
      hint: undefined as string | undefined,
      badge: i === 0 ? "основной" : undefined,
      url,
    })),
  ];
  const currentFolder = app ? folders.find((f) => f.apps.includes(app.id))?.id : undefined;

  return createPortal(
    <AnimatePresence>
      {app && (
        <motion.div
          key="backdrop"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.18 }}
          onMouseDown={onClose}
          // Под заголовком окна: шторка не залезает на него, окно можно
          // свернуть, перетащить, закрыть.
          className="fixed inset-x-0 bottom-0 top-9 z-[70] flex items-center justify-center bg-black/45 p-5 backdrop-blur-[6px]"
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.94, y: 12 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.96, y: 8 }}
            transition={{ type: "spring", bounce: 0.18, duration: 0.42 }}
            onMouseDown={(e) => e.stopPropagation()}
            ref={dialogRef}
            role="dialog"
            aria-modal="true"
            aria-label={`Настройки ${app.name}`}
            className="relative flex max-h-full w-full max-w-[400px] flex-col overflow-hidden rounded-2xl border border-vb-border bg-vb-surface shadow-[0_24px_64px_rgba(0,0,0,0.6)]"
          >
            {/* Шапка - закреплена, листается только тело */}
            <div
              className={cn(
                "flex shrink-0 items-center gap-3 border-b p-4 pb-3 transition-colors",
                scrolled ? "border-vb-border/70" : "border-transparent",
              )}
            >
              <AppIcon name={app.name} icon={icon} size={44} dim={!app.installed} />
              <div className="min-w-0 flex-1">
                <div className="truncate text-[16px] font-semibold text-vb-fg">{app.name}</div>
                <div
                  className={cn(
                    "truncate text-[12px]",
                    status?.tone === "ok"
                      ? "text-vb-emerald"
                      : status?.tone === "warn"
                        ? "text-vb-warn"
                        : "text-vb-silver-faint",
                  )}
                >
                  {status?.text ?? (app.installed ? "" : "Файл программы не найден")}
                </div>
              </div>
              <button
                ref={closeBtnRef}
                type="button"
                onClick={onClose}
                aria-label="Закрыть"
                className="rounded-full bg-vb-surface-2 p-1.5 text-vb-silver-faint transition-colors hover:text-vb-silver"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>

            <div
              className={cn("min-h-0 flex-1 overflow-y-auto overscroll-contain", bar && "pb-16")}
              onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 0)}
            >
              {/* Прокси (у «Без прокси» выбирать нечего) */}
              {!direct && (
                <Section title="Прокси">
                  <div role="radiogroup" aria-label="Прокси" className="divide-y divide-vb-border/60">
                    {options.map((o, k) => (
                      <div key={o.v}>
                        {/* «Авто» отделён от конкретных прокси подписью */}
                        {k === 1 && !storeGroup && (
                          <div className="px-3.5 pb-0.5 pt-2 text-[10px] font-medium uppercase tracking-wide text-vb-silver-faint">
                            Или закрепить за прокси
                          </div>
                        )}
                        <ProxyChoice
                          title={o.title}
                          hint={o.hint}
                          badge={o.badge}
                          url={o.url}
                          shown={o.url ? shownOf(o.url) : undefined}
                          refused={o.v >= 0 && blocked.has(o.v)}
                          geo={o.url ? geo[hostPort(o.url)] : undefined}
                          live={o.url ? liveOf(o.url) : undefined}
                          selected={o.v === selectedV}
                          busy={busy && o.v === selectedV}
                          disabled={busy}
                          onPick={() => pickProxy(o.v)}
                        />
                      </div>
                    ))}
                  </div>
                  {app.store?.forbidden && (
                    <p className="px-3.5 pb-2.5 pt-1 text-[11px] leading-snug text-vb-warn" data-testid="store-forbidden">
                      Выберите прокси, который пускает {app.name}
                    </p>
                  )}
                  {app.store?.calls_direct && storeState === "ready" && !app.store.forbidden && (
                    <p className="px-3.5 pb-2.5 pt-1 text-[11px] leading-snug text-vb-silver-faint">
                      Сообщения, фото и голосовые идут через прокси. Звонки могут идти напрямую.
                    </p>
                  )}
                  {storeState === "conflict" && (
                    <p className="px-3.5 pb-2.5 pt-1 text-[11px] leading-snug text-vb-warn" data-testid="store-conflict">
                      {app.store?.conflict === "env"
                        ? `В Windows задана настройка, которая перебивает прокси для ${app.name}. Clod Helper её не трогает`
                        : `Другая программа уже задала ${app.name} свою настройку. Clod Helper её не трогает, поэтому прокси не включится`}
                    </p>
                  )}
                </Section>
              )}

              {/* Защита от утечек (брандмауэр): Claude и Telegram - включается при подключении */}
              {((guardOf && guard) || telemetryOff !== null) && (
                <Section>
                  {guardOf && guard && (
                    <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
                      <span className="min-w-0">
                        <span className="block text-[13px] text-vb-fg">Не пускать мимо прокси</span>
                        <span className="block text-[11px] leading-snug text-vb-silver-faint">{guardOf.sub}</span>
                      </span>
                      <Toggle checked={guardOn} disabled={busy} onChange={toggleGuard} label="Не пускать мимо прокси" />
                    </div>
                  )}
                  {/* Приложение обновилось из Store - правило WebRTC стоит на прежнюю версию */}
                  {guardOf && guardOn && (guard?.stale ?? "").split(",").includes(guardOf.id) && (
                    <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
                      <span className="min-w-0 text-[11px] leading-snug text-vb-warn">
                        Приложение обновилось - защита WebRTC стоит на прежнюю версию
                      </span>
                      <button
                        type="button"
                        disabled={busy}
                        onClick={refreshGuard}
                        className="shrink-0 rounded-md px-2.5 py-1 text-[12px] text-vb-fg ring-1 ring-vb-line hover:bg-vb-hover disabled:opacity-50"
                      >
                        Обновить
                      </button>
                    </div>
                  )}
                  {/* Claude Desktop: отчёты об ошибках (имя компьютера, железо) - не выпускать */}
                  {telemetryOff !== null && (
                    <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
                      <span className="min-w-0">
                        <span className="block text-[13px] text-vb-fg">Не отправлять телеметрию</span>
                        <span className="block text-[11px] leading-snug text-vb-silver-faint">
                          Отчёты об ошибках с именем компьютера и железом (Sentry, Datadog) не уходят. Claude работает
                          как обычно
                        </span>
                      </span>
                      <Toggle
                        checked={telemetryOff}
                        disabled={busy}
                        onChange={toggleTelemetry}
                        label="Не отправлять телеметрию"
                      />
                    </div>
                  )}
                </Section>
              )}

              {/* macOS: встроенный обновлятор Claude идёт мимо прокси - обновляем сами */}
              {app.id === "claude-desktop" && (isMac ? <ClaudeUpdateSection /> : <ClaudeUpdateOther />)}

              {/* Claude: Claude Code вне приложения - системные переменные + режим моста */}
              {app.id === "claude-desktop" && env && (
                <Section title="Claude Code в терминале и VS Code">
                  {CODE_MODES.map((o) => (
                    <button
                      key={o.id}
                      type="button"
                      disabled={busy || (o.id !== "off" && !health)}
                      onClick={() => pickCodeMode(o.id)}
                      className="flex w-full items-center gap-3 px-3.5 py-2.5 text-left transition-colors hover:bg-vb-surface-2/60"
                    >
                      <span className="min-w-0 flex-1">
                        <span className="block text-[13px] text-vb-fg">{o.title}</span>
                        <span className="block text-[11px] leading-snug text-vb-silver-faint">{o.sub}</span>
                      </span>
                      {o.id === codeMode &&
                        (busy ? (
                          <Loader2 className="h-4 w-4 animate-spin text-vb-silver-faint" />
                        ) : (
                          <Check className="h-4 w-4 text-vb-emerald" />
                        ))}
                    </button>
                  ))}
                  {envForeign && (
                    <p className="px-3.5 py-2 text-[11px] leading-snug text-vb-warn">
                      В системе задан чужой прокси - выбор режима заменит его на мост
                    </p>
                  )}
                </Section>
              )}

              {/* Трафик - только для запускаемых с --proxy-server */}
              {launchable && !direct && (
                <Section>
                  <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
                    <span className="min-w-0">
                      <span className="block text-[13px] text-vb-fg">Весь трафик через прокси</span>
                      <span className="block text-[11px] text-vb-silver-faint">
                        {selectedV >= 0
                          ? "С выбранным прокси - всегда весь"
                          : policy
                            ? "Иначе через прокси только AI и ваши сайты («Сайты»)"
                            : "Иначе через прокси только AI-сайты"}
                      </span>
                    </span>
                    <Toggle
                      checked={selectedV >= 0 || app.full_proxy}
                      disabled={busy || selectedV >= 0}
                      onChange={() =>
                        void run(() => saveTraffic(current < 0 ? null : current, !app.full_proxy), "Сохранено")
                      }
                      label="Весь трафик через прокси"
                    />
                  </div>
                </Section>
              )}

              {/* Без прокси: программы, которые не запускаются с настройками прокси */}
              {(directOk || direct) && (
                <Section>
                  <div className="flex items-center justify-between gap-3 px-3.5 py-2.5" data-testid="no-proxy-row">
                    <span className="min-w-0">
                      <span className="block text-[13px] text-vb-fg">Запускать без прокси</span>
                      <span className="block text-[11px] leading-snug text-vb-silver-faint">
                        Откроется без настроек прокси. Остальные программы работают как прежде.
                      </span>
                    </span>
                    <Toggle
                      checked={direct}
                      disabled={busy}
                      onChange={() =>
                        void run(
                          () => appsNoProxySet(app.id, !direct),
                          direct ? "Ярлык без прокси убран с рабочего стола" : `На рабочем столе ярлык «${app.name} (без прокси)»`,
                        )
                      }
                      label="Запускать без прокси"
                    />
                  </div>
                </Section>
              )}

              {/* Antigravity: снять проверку региона прямо в файлах программы.
                  Выключено по умолчанию, с предупреждением. */}
              {/* Linux: программа в /usr/share - без прав root её файлы не поправить. */}
              {app.id === "antigravity" && agPatch?.installed && !isLinux && (
                <Section title="Доступ из вашей страны">
                  <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
                    <span className="min-w-0">
                      <span className="block text-[13px] text-vb-fg">Снять проверку региона в программе</span>
                      <span className="block text-[11px] leading-snug text-vb-silver-faint">
                        Если программа пишет, что недоступна в вашей стране. Правка файлов программы, откат в один
                        клик. Google это не одобряет - аккаунт могут ограничить. Включайте, только если без этого
                        не работает
                      </span>
                    </span>
                    <Toggle
                      checked={agPatch.enabled}
                      disabled={busy}
                      onChange={toggleAgPatch}
                      label="Снять проверку региона в программе"
                    />
                  </div>
                  {agPatch.enabled && (!agPatch.has_targets || !agPatch.supported) && (
                    <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-warn">
                      Эту версию Antigravity пока не получается поправить - проверка региона осталась
                    </p>
                  )}
                  {agError && <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-warn">{agError}</p>}
                  <p className="px-3.5 pb-2.5 text-[11px] leading-snug text-vb-silver-faint">
                    Адреса сервиса и так идут через прокси - часто этого достаточно, и проверку снимать не нужно
                  </p>
                </Section>
              )}

              {/* Браузер: политика главнее Dock-запуска и расширений. «Без прокси» -
                  предлагать её незачем; уже стоит - оставляем, чтобы её можно было снять. */}
              {policy && (!direct || policy.configured) && (
                <Section>
                  <div className="flex items-center justify-between gap-3 px-3.5 py-2.5">
                    <span className="min-w-0">
                      <span className="block text-[13px] text-vb-fg">Всегда через мост</span>
                      <span className="block text-[11px] text-vb-silver-faint">
                        {policy.conflict
                          ? policy.conflict
                          : isMac
                            ? "Даже из Dock, расширения не перебивают. Пароль Mac один раз"
                            : "Даже из меню «Пуск», расширения не перебивают. Один запрос прав администратора"}
                      </span>
                    </span>
                    <Toggle
                      checked={policy.configured}
                      disabled={busy || !!policy.conflict}
                      onChange={() =>
                        void run(async () => {
                          const next = await browserPolicySet(app.id, !policy.configured);
                          setPolicy(next);
                          return null;
                        }, policy.configured ? "Снято - перезапустите браузер" : "Готово - перезапустите браузер")
                      }
                      label="Всегда через мост"
                    />
                  </div>
                </Section>
              )}

              {/* Папка */}
              {folders.length > 0 && (
                <div className="px-4 pb-3">
                  <div className="mb-1.5 text-[11px] text-vb-silver-faint">Папка</div>
                  <div className="flex flex-wrap gap-1.5">
                    {folders.map((f) => (
                      <button
                        key={f.id}
                        type="button"
                        onClick={() => onMoveToFolder(f.id)}
                        className={cn(
                          "rounded-full border px-2.5 py-1 text-[12px] transition-colors",
                          f.id === currentFolder
                            ? "border-vb-emerald/50 bg-vb-emerald/10 text-vb-fg"
                            : "border-vb-border text-vb-silver-dim hover:text-vb-silver",
                        )}
                      >
                        {f.name}
                      </button>
                    ))}
                  </div>
                </div>
              )}

              {/* Действия */}
              <Section>
                {app.installed && direct && (
                  <ActionRow label="Ярлык на рабочий стол" onClick={() => void run(() => appsCreateShortcut(app.id, "desktop"), "Ярлык на рабочем столе")} />
                )}
                {app.installed && launchable && !direct && (
                  <>
                    <ActionRow label="Ярлык на рабочий стол" onClick={() => void run(() => appsCreateShortcut(app.id, "desktop"), "Ярлык на рабочем столе")} />
                    <ActionRow
                      label={isMac ? "Ярлык в «Программы»" : isLinux ? "Ярлык в меню программ" : "Ярлык в меню Пуск"}
                      onClick={() =>
                        void run(
                          () => appsCreateShortcut(app.id, "start_menu"),
                          isMac ? "Ярлык в «Программах»" : isLinux ? "Ярлык в меню программ" : "Ярлык в Пуске",
                        )
                      }
                    />
                  </>
                )}
                {app.installed && onStoreGrant && (
                  <ActionRow label="Разрешить" onClick={() => void run(onStoreGrant, "Готово")} />
                )}
                {app.installed && storeRestart && (
                  <InPlaceConfirm
                    ask={
                      restartAsk && (
                        <ConfirmRow
                          text={`Перезапустить ${app.name}?`}
                          // Окно узкое: «закроется и откроется» уже в слове «перезапустить».
                          note="Идущий звонок прервётся"
                          wrap
                          calm
                          confirmLabel="Перезапустить"
                          busy={restartBusy}
                          error={restartError}
                          onConfirm={() => void confirmRestart()}
                          onCancel={() => !restartBusy && setRestartAsk(false)}
                          className="bg-vb-surface-2/50 px-3.5 py-2.5"
                        />
                      )
                    }
                  >
                    <ActionRow label={`Перезапустить ${app.name}`} onClick={() => setRestartAsk(true)} />
                  </InPlaceConfirm>
                )}
                {app.installed && !noBridgeRelaunch && !direct && (
                  <ActionRow label="Перезапустить через мост" onClick={() => void run(onRelaunch, "Перезапущено")} />
                )}
                {actions
                  // Ярлыки запускаемых приложений уже есть выше.
                  .filter((a) => !(launchable && a.label.startsWith("Ярлык")))
                  .map((a) => (
                    <ActionRow
                      key={a.label}
                      label={a.label}
                      danger={a.danger}
                      onClick={() =>
                        void run(async () => {
                          const r = await a.run();
                          if (typeof r === "string") setNote(r);
                          return null;
                        })
                      }
                    />
                  ))}
                {/* Пункт сам становится вопросом - как строка в списке приложений.
                    Иконка уже в шапке окна, а окно узкое: место - тексту. */}
                <InPlaceConfirm
                  ask={
                    removeAsk && (
                      <ConfirmRow
                        text={`Убрать ${app.name}?`}
                        note={removeAsk.note}
                        wrap
                        confirmLabel="Убрать"
                        busy={removeBusy}
                        error={removeError}
                        onConfirm={() => void confirmRemove()}
                        onCancel={() => setRemoveAsk(null)}
                        className="bg-vb-surface-2/50 px-3.5 py-2.5"
                      />
                    )
                  }
                >
                  <ActionRow label="Убрать из списка" danger onClick={() => void askRemove()} />
                </InPlaceConfirm>
              </Section>
            </div>

            {/* Плавающая панель: сохранить выбранный прокси / перезапустить */}
            <AnimatePresence>
              {bar && (
                <motion.div
                  key="bar"
                  initial={{ opacity: 0, y: 18, scale: 0.94, x: "-50%" }}
                  animate={{ opacity: 1, y: 0, scale: 1, x: "-50%" }}
                  exit={{ opacity: 0, y: 14, scale: 0.96, x: "-50%" }}
                  transition={{ type: "spring", bounce: 0.28, duration: 0.45 }}
                  className={cn(
                    "absolute left-1/2 z-10 flex items-center gap-1 rounded-full border border-vb-border bg-vb-surface-2/80 p-1 shadow-[0_10px_30px_rgba(0,0,0,0.5)] backdrop-blur-xl",
                    note ? "bottom-12" : "bottom-3",
                  )}
                >
                  <button
                    type="button"
                    onClick={() => (bar === "save" ? setDraft(null) : setRestartHidden(true))}
                    disabled={busy}
                    aria-label={bar === "save" ? "Отменить" : "Не сейчас"}
                    title={bar === "save" ? "Отменить" : "Не сейчас"}
                    className="flex h-8 w-8 items-center justify-center rounded-full text-vb-silver-dim transition-colors hover:bg-vb-surface hover:text-vb-fg active:scale-[0.94] disabled:opacity-40"
                  >
                    <X className="h-4 w-4" />
                  </button>
                  <motion.button
                    key={bar}
                    type="button"
                    initial={{ opacity: 0, filter: "blur(4px)" }}
                    animate={{ opacity: 1, filter: "blur(0px)" }}
                    transition={{ duration: 0.22 }}
                    onClick={bar === "save" ? saveDraft : relaunchNow}
                    disabled={busy}
                    className="flex h-8 items-center gap-1.5 whitespace-nowrap rounded-full bg-vb-emerald px-4 text-[13px] font-semibold text-vb-bg transition-[filter,transform] hover:brightness-110 active:scale-[0.97] disabled:opacity-70"
                  >
                    {busy ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : bar === "save" ? (
                      <Check className="h-3.5 w-3.5" />
                    ) : (
                      <RotateCw className="h-3.5 w-3.5" />
                    )}
                    {bar === "save" ? "Сохранить" : "Перезапустить с новым прокси"}
                  </motion.button>
                </motion.div>
              )}
            </AnimatePresence>

            {/* Итог действия - внизу окна, виден при любой прокрутке */}
            <AnimatePresence>
              {note && (
                <motion.p
                  initial={{ opacity: 0, height: 0 }}
                  animate={{ opacity: 1, height: "auto" }}
                  exit={{ opacity: 0, height: 0 }}
                  className="shrink-0 overflow-hidden border-t border-vb-border/70 px-4 py-2.5 text-center text-[12px] text-vb-silver-dim"
                >
                  {note}
                </motion.p>
              )}
            </AnimatePresence>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

function Section({ title, children }: { title?: string; children: React.ReactNode }) {
  return (
    <div className="px-4 pb-3">
      {title && <div className="mb-1.5 text-[11px] text-vb-silver-faint">{title}</div>}
      <div className="divide-y divide-vb-border/60 overflow-hidden rounded-xl bg-vb-surface-2/50">{children}</div>
    </div>
  );
}

function ActionRow({ label, danger, onClick }: { label: string; danger?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "block w-full px-3.5 py-2.5 text-left text-[13px] transition-colors hover:bg-vb-surface-2/70",
        danger ? "text-vb-loss" : "text-vb-silver",
      )}
    >
      {label}
    </button>
  );
}
