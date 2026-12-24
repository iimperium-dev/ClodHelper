import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { motion } from "framer-motion";
import { AlertTriangle, Globe, LayoutGrid, List, Loader2, Plus, X } from "lucide-react";
import { Button } from "../components/Button";
import { type RowAction, type RowStatus } from "../components/AppRow";
import { AppSearchAdd } from "../components/AppSearchAdd";
import { AppsBoard } from "../components/AppsBoard";
import { AppSettingsModal } from "../components/AppSettingsModal";
import { CodeModeRow } from "../components/CodeModeRow";
import { FoundApps } from "../components/FoundApps";
import { LaunchNotice } from "../components/LaunchNotice";
import { ConfirmRow } from "../components/ConfirmStrip";
import { removeNote } from "../lib/removeApp";
import { isRestartOffer } from "../lib/launch";
import { moveApp } from "../lib/appLayout";
import { reconcile, smartFolderId, type AppsLayout, type AppsView } from "../lib/appLayout";
import {
  appsAddCustom,
  appsCreateShortcut,
  appsIcons,
  appsLayoutGet,
  appsLayoutSet,
  appsLaunch,
  appsOpenExtension,
  appsList,
  appsRelaunch,
  appsRemove,
  appsSettingsSet,
  appsStoreOrphans,
  appsStoreOrphansClear,
  appsStoreRouteApply,
  appsTraffic,
  browserPolicySet,
  browserPolicyStatus,
  claudeProxyDisable,
  claudeProxyEnable,
  claudeProxyStatus,
  telegramSetup,
  systemPacStatus,
  telegramStatus,
} from "../lib/api";
import type {
  AppProfileStatus,
  AppTraffic,
  BrowserPolicyStatus,
  ClaudeProxyStatus,
  StoreOrphan,
  StoreRow,
  TelegramStatus,
} from "../lib/types";
import { fadeInUp, staggerContainer } from "../lib/motion";
import { isMac, isLinux } from "../lib/platform";
import { cn } from "../lib/cn";
import { trafficText } from "../lib/trafficText";
import { useStatus } from "../lib/status";
import { foundApps, foundByPath, isChosen } from "../lib/appChoice";
import { addFoundApp, addLine, shortRowError } from "../lib/addApp";

/** Статус по соединениям: раз в 5с, после действия - чаще (ждём переключения). */
const TRAFFIC_POLL_MS = 5_000;
const TRAFFIC_FAST_MS = 1_500;
const FAST_TICKS = 20;

const CLAUDE_ID = "claude-desktop";
const LOGIN_HINT = "Если Claude попросит войти, а страница входа в браузере не откроется, включите «Во всех браузерах» на странице «Сайты».";
const TELEGRAM_ID = "telegram";
/** Как полностью перезапустить Claude Desktop, чтобы он перечитал прокси. */
const RESTART_CLAUDE = isMac
  ? "Перезапустите Claude Desktop (Cmd+Q и открыть снова)."
  : isLinux
    ? "Перезапустите Claude Desktop (меню Claude - Выход и открыть снова)."
    : "Перезапустите Claude Desktop (закройте его через значок в трее и откройте снова).";

/** «Перезапустить WhatsApp?»: что будет. */
const STORE_RESTART_NOTE = "Закроется и откроется снова. Идущий звонок прервётся";

/** Общая часть статуса: что показывают живые соединения процесса. */
function trafficStatus(t: AppTraffic | undefined, idle: string): RowStatus {
  const r = trafficText(t);
  return { tone: r.tone, text: r.text ?? idle };
}

/*
  Приложения: сверху - то, что человек выбрал, один список одинаковых строк.
  У каждой - статус по ЖИВЫМ соединениям (через мост / мимо моста) и одна
  кнопка, если что-то не так. Claude Desktop и Telegram - такие же строки;
  их настройка - та же кнопка «Подключить», а не отдельные панели.
  Claude Desktop в списке нет - ниже раздел «Терминал» (режим Claude Code).
  Под тонкой линией, тише - «Есть на компьютере»: найденные программы,
  которые Clod Helper сам в список не добавляет. «Добавить» у каждой - тот
  же путь, что строка мастера (lib/addApp). Своя программа - кнопкой «Своя
  программа» вверху; нашлась там встроенная - добавляется тем же путём.
  macOS и Windows - одна логика: соединения считаются по lsof / netstat.
*/
export function Apps({ focus }: { focus?: { id: string; n: number } | null }) {
  const { status: shim, pause } = useStatus();
  const bridgeDown = shim !== null && !shim.running;
  /** Программа из магазина ждёт окна прав Windows (id строки). */
  const [granting, setGranting] = useState<string | null>(null);
  const [apps, setApps] = useState<AppProfileStatus[] | null>(null);
  const [adding, setAdding] = useState(false);
  const [launchNote, setLaunchNote] = useState<{ id: string; text: string; restart: boolean } | null>(null);

  const [traffic, setTraffic] = useState<Record<string, AppTraffic>>({});
  /** «Всегда через мост» у браузеров в списке (null - политики у программы нет). */
  const [policies, setPolicies] = useState<Record<string, BrowserPolicyStatus | null>>({});
  const [claude, setClaude] = useState<ClaudeProxyStatus | null>(null);
  const [telegram, setTelegram] = useState<TelegramStatus | null>(null);
  /** «Подключить» Telegram ждёт, пока в его окне нажмут «Подключить». */
  const [tgWaiting, setTgWaiting] = useState(false);
  const [icons, setIcons] = useState<Record<string, string>>({});
  const [savedLayout, setSavedLayout] = useState<AppsLayout | null | undefined>(undefined);
  const [editing, setEditing] = useState(false);
  const [settingsId, setSettingsId] = useState<string | null>(null);
  // Открытые приложения, которым сменили прокси: он применится только после
  // перезапуска - до тех пор строка это показывает и предлагает перезапуск.
  const [restartPending, setRestartPending] = useState<Set<string>>(new Set());
  const clearPending = (id: string) =>
    setRestartPending((old) => {
      if (!old.has(id)) return old;
      const next = new Set(old);
      next.delete(id);
      return next;
    });
  // Приложение закрыли - при следующем запуске прокси и так будет новый.
  useEffect(() => {
    for (const id of restartPending) if (traffic[id] && !traffic[id].running) clearPending(id);
  }, [traffic, restartPending]);

  // Раскладка (вид, папки, порядок): загрузка один раз, сохранение с паузой.
  useEffect(() => {
    appsLayoutGet()
      .then((l) => setSavedLayout((l as AppsLayout | null) ?? null))
      .catch(() => setSavedLayout(null));
  }, []);
  const visible = (apps ?? []).filter(isChosen);
  const found = apps ? foundApps(apps) : [];
  // Добавили из «Есть на компьютере», а перезапуск через прокси не вышел:
  // программа уже в списке (там же «Перезапустить»), причина - здесь.
  const [addNote, setAddNote] = useState<{ id: string; text: string; full: string } | null>(null);
  // Только что добавленный браузер: спросить, весь трафик или только AI
  // (обращение 30: человек не знал, что выбрано, и не находил переключатель).
  const [browserAsk, setBrowserAsk] = useState<{ id: string; name: string; full: boolean } | null>(null);
  const [browserAskBusy, setBrowserAskBusy] = useState(false);
  const setBrowserTraffic = async (ask: { id: string; full: boolean }) => {
    setBrowserAskBusy(true);
    try {
      const row = apps?.find((a) => a.id === ask.id);
      setApps(await appsSettingsSet(ask.id, row?.proxy ?? null, !ask.full));
      setBrowserAsk(null);
    } catch {
      /* строка останется, можно нажать ещё раз */
    } finally {
      setBrowserAskBusy(false);
    }
  };
  // В поиске «Своя программа» выбрали найденную встроенную: её добавляет
  // «Есть на компьютере» - тем же путём, что «Добавить» (окно Telegram, права).
  const [startFound, setStartFound] = useState<{ id: string; n: number } | null>(null);
  const layout = reconcile(savedLayout ?? null, visible);
  const saveTimer = useRef<number | null>(null);
  const updateLayout = (l: AppsLayout) => {
    setSavedLayout(l);
    if (saveTimer.current !== null) window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => void appsLayoutSet(l).catch(() => {}), 400);
  };
  // Esc выходит из режима упорядочивания.
  useEffect(() => {
    if (!editing) return;
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setEditing(false);
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [editing]);
  const fastTicks = useRef(0);

  // Пришли с другого экрана «к этому приложению» (или только что добавили его
  // из «Есть на компьютере»): прокрутить к строке и подсветить ~1.5 с.
  // Переход к строке - янтарём (ей может быть нужно внимание), только что
  // добавленная - нейтрально: успех не должен выглядеть предупреждением.
  // У добавленной n < 0.
  const focusDone = useRef(-1);
  const [added, setAdded] = useState<{ id: string; n: number } | null>(null);
  const target = added ?? focus ?? null;
  // Новый переход с другого экрана главнее прежней подсветки добавленного.
  useEffect(() => setAdded(null), [focus]);
  const rowsReady = apps !== null && savedLayout !== undefined;
  useEffect(() => {
    if (!target || !rowsReady || focusDone.current === target.n) return;
    const sel = `[data-app-id="${CSS.escape(target.id)}"]`;
    let tries = 0;
    let t = 0;
    const go = () => {
      const el = document.querySelector<HTMLElement>(sel);
      if (!el) {
        // Строка может появиться на кадр позже (раскладка, папки).
        if (++tries < 10) t = window.setTimeout(go, 60);
        return;
      }
      focusDone.current = target.n;
      const flash = target.n < 0 ? "app-flash-added" : "app-flash";
      el.scrollIntoView({ block: "center", behavior: "smooth" });
      el.classList.remove("app-flash", "app-flash-added");
      void el.offsetWidth;
      el.classList.add(flash);
      t = window.setTimeout(() => el.classList.remove(flash), 1600);
    };
    t = window.setTimeout(go, 60);
    return () => window.clearTimeout(t);
  }, [target, rowsReady]);

  const load = useCallback(async () => {
    setApps(await appsList().catch(() => []));
  }, []);

  // Наша настройка Windows осталась без строки (или без моста): программа
  // ходит в мост, а снять настройку из её строки уже нельзя.
  const [orphans, setOrphans] = useState<StoreOrphan[]>([]);
  const [orphanBusy, setOrphanBusy] = useState(false);
  const [orphanError, setOrphanError] = useState<string | null>(null);
  const loadOrphans = useCallback(() => {
    if (isMac) return;
    appsStoreOrphans()
      .then((o) => setOrphans(o ?? []))
      .catch(() => {});
  }, []);
  useEffect(loadOrphans, [loadOrphans]);
  const clearOrphans = async () => {
    setOrphanBusy(true);
    setOrphanError(null);
    try {
      setOrphans((await appsStoreOrphansClear(orphans.map((o) => o.id))) ?? []);
    } catch (e) {
      setOrphanError(String(e).replace(/^Error:\s*/i, ""));
    } finally {
      setOrphanBusy(false);
    }
  };

  // Настоящие иконки программ - и своих, и встроенных (у приложений Store -
  // логотип из пакета); если иконку не достать - первая буква имени.
  // Каждый путь запрашиваем один раз: если иконку не удалось достать, ответ
  // пустой - повторный запрос по изменению icons зациклил бы опрос.
  const askedIcons = useRef(new Set<string>());
  useEffect(() => {
    if (!apps) return;
    const need = apps
      .map((a) => a.location)
      .filter((l): l is string => !!l && !askedIcons.current.has(l));
    if (need.length === 0) return;
    need.forEach((l) => askedIcons.current.add(l));
    appsIcons(need)
      .then((got) => setIcons((old) => ({ ...old, ...got })))
      .catch(() => {});
  }, [apps]);

  // Политику спрашиваем один раз на программу: у браузера, открытого мимо
  // Clod Helper, строка предлагает закрепить его за мостом.
  const askedPolicy = useRef(new Set<string>());
  useEffect(() => {
    if (!apps) return;
    for (const a of apps.filter(isChosen)) {
      if (a.id === CLAUDE_ID || a.id === TELEGRAM_ID || a.store || askedPolicy.current.has(a.id)) continue;
      askedPolicy.current.add(a.id);
      browserPolicyStatus(a.id)
        .then((st) => setPolicies((old) => ({ ...old, [a.id]: st })))
        .catch(() => {});
    }
  }, [apps]);

  const loadTraffic = useCallback(async () => {
    const list = await appsTraffic().catch(() => [] as AppTraffic[]);
    setTraffic(Object.fromEntries(list.map((t) => [t.id, t])));
  }, []);

  const loadSetup = useCallback(async () => {
    await Promise.all([
      claudeProxyStatus().then(setClaude).catch(() => {}),
      telegramStatus().then(setTelegram).catch(() => {}),
    ]);
  }, []);

  useEffect(() => {
    void load();
    void loadSetup();
    void loadTraffic();
    // Скрытое окно не опрашиваем; после действия - чаще, пока не переключится.
    let timer = 0;
    const tick = () => {
      if (!document.hidden) void loadTraffic();
      const fast = fastTicks.current > 0;
      if (fast) fastTicks.current -= 1;
      timer = window.setTimeout(tick, fast ? TRAFFIC_FAST_MS : TRAFFIC_POLL_MS);
    };
    timer = window.setTimeout(tick, TRAFFIC_POLL_MS);
    return () => window.clearTimeout(timer);
  }, [load, loadSetup, loadTraffic]);

  /** После действия: обновить настройки и чаще смотреть соединения. */
  const after = async <T,>(p: Promise<T>): Promise<T> => {
    const r = await p;
    fastTicks.current = FAST_TICKS;
    void loadSetup();
    void loadTraffic();
    return r;
  };

  /** Что будет по «Добавить» у найденной программы - те же слова, что в мастере. */
  const foundLine = (app: AppProfileStatus) =>
    addLine(app.id, traffic[app.id], { mac: isMac, configured: app.id === CLAUDE_ID && !!claude?.policy?.configured });

  /**
   * «Добавить» в «Есть на компьютере»: подключение и список - как в
   * мастере. Строка переезжает в список, когда всё закончилось. Отказ в
   * окне прав или в Telegram - программа не добавлена, причина остаётся в
   * её строке. Добавилась, а перезапуск не вышел - она уже в списке (там
   * «Перезапустить»), коротко - над списком, полный текст - в подсказке.
   */
  const addFound = async (app: AppProfileStatus, note: (text: string) => void) => {
    const got: { list: AppProfileStatus[] | null } = { list: null };
    setAddNote(null);
    try {
      await addFoundApp(app.id, {
        note,
        mac: isMac,
        running: !!traffic[app.id]?.running,
        configured: app.id === CLAUDE_ID && !!claude?.policy?.configured,
        onChosen: (list) => {
          got.list = list;
        },
      });
    } catch (e) {
      if (!got.list) throw e;
      setAddNote({
        id: app.id,
        text: `${app.name} в списке, но не перезапустился через прокси. Нажмите «Перезапустить» в его строке`,
        full: String(e).replace(/^Error:\s*/i, "").trim(),
      });
    } finally {
      fastTicks.current = FAST_TICKS;
      void loadSetup();
      void loadTraffic();
    }
    setApps(got.list ?? (await appsList().catch(() => apps ?? [])));
    setAdded({ id: app.id, n: -Date.now() });
  };

  const shortcutMenu = (app: AppProfileStatus): RowAction[] => [
    {
      label: "Ярлык на рабочий стол",
      run: () => appsCreateShortcut(app.id, "desktop").then(() => "Ярлык на рабочем столе"),
    },
    {
      label: isMac ? "Ярлык в «Программы»" : isLinux ? "Ярлык в меню программ" : "Ярлык в меню Пуск",
      run: () =>
        appsCreateShortcut(app.id, "start_menu").then(() =>
          isMac
            ? "Ярлык в «Программах» - перетащите его в Dock"
            : isLinux
              ? "Ярлык в меню программ - его можно закрепить в доке"
              : "Ярлык в Пуске",
        ),
    },
  ];

  /** Статус, главная кнопка и меню строки - по соединениям. */
  /** Строка + «Убрать из списка» у любого приложения (встроенные прячутся,
      вернуть - через «Добавить»). */
  const describe = (
    app: AppProfileStatus,
  ): { status: RowStatus | null; action: RowAction | null; menu: RowAction[] } => {
    let r = describeInner(app);
    // Окно на движке Edge с новым входом моста сначала ждёт разрешения
    // Windows (строка сама это пишет), перезапуск - после него.
    if (restartPending.has(app.id) && traffic[app.id]?.running && app.store?.route !== "webview" && !app.no_proxy) {
      r = {
        ...r,
        status: { tone: "warn", text: "Прокси сменён - перезапустите" },
        action: {
          label: "Перезапустить",
          run: () => after(appsRelaunch(app.id)).then(() => clearPending(app.id)),
        },
      };
    }
    return {
      ...r,
      menu: [
        ...r.menu.filter((m) => m.label !== "Удалить из списка"),
        { label: "Убрать из списка", run: () => askRemove(app.id), danger: true },
      ],
    };
  };

  const describeInner = (
    app: AppProfileStatus,
  ): { status: RowStatus | null; action: RowAction | null; menu: RowAction[] } => {
    const remove: RowAction[] = app.builtin
      ? []
      : [{ label: "Удалить из списка", run: () => askRemove(app.id), danger: true }];
    const t = traffic[app.id];
    const relaunch: RowAction = {
      label: "Перезапустить",
      run: () => after(appsRelaunch(app.id)),
    };
    // Программа из магазина: окно на движке Edge идёт через прокси по
    // настройке Windows, остальные - как свои программы.
    const storeRow = app.store ? describeStore(app, app.store, t, remove) : null;
    if (storeRow) return storeRow;
    // «Без прокси»: прямые соединения тут не утечка, перезапуск через мост не нужен.
    if (app.no_proxy) {
      return {
        status: { tone: "muted", text: t?.running ? "Открыт без прокси" : "Откроется без прокси" },
        action: null,
        menu: [
          {
            label: "Ярлык на рабочий стол",
            run: () => appsCreateShortcut(app.id, "desktop").then(() => "Ярлык на рабочем столе"),
          },
          ...remove,
        ],
      };
    }
    if (app.id === CLAUDE_ID) {
      const policy = claude?.policy;
      const menu = shortcutMenu(app);
      // macOS стирает управляемые настройки - их возвращает служба; политику
      // HKLM на Windows система не трогает, служба не нужна.
      if (isMac && policy?.configured && policy.auto_restore === false) {
        menu.push({
          label: "Включить автовосстановление",
          run: () => after(claudeProxyEnable()).then((r) => r.policy.notice ?? "Автовосстановление включено"),
        });
      }
      if (policy?.managed) {
        menu.push({
          label: "Отключить прокси Claude",
          run: () => after(claudeProxyDisable()).then((r) => r.policy.notice ?? "Прежние настройки Claude восстановлены"),
          danger: true,
        });
      }
      if (policy && !policy.configured) {
        if (policy.conflict) {
          return { status: { tone: "warn", text: "У Claude Desktop свой прокси, Clod Helper его не трогает" }, action: null, menu };
        }
        return {
          status: { tone: "warn", text: "Прокси Claude не настроен" },
          action: {
            label: "Подключить",
            run: () =>
              after(claudeProxyEnable()).then(async (r) => {
                if (r.policy.notice) return r.policy.notice;
                // Вход в аккаунт Claude открывает страницу в браузере: без
                // «Во всех браузерах» она из России не откроется.
                const pac = await systemPacStatus().catch(() => null);
                const login = pac?.supported && !pac.enabled ? ` ${LOGIN_HINT}` : "";
                return `Готово, защита от утечек включена. ${RESTART_CLAUDE}${login}`;
              }),
          },
          menu,
        };
      }
      const st = trafficStatus(t, "Настроен · откроется через мост");
      if (st.tone === "warn") return { status: { tone: "warn", text: "Открыт до настройки - идёт мимо моста" }, action: relaunch, menu };
      if (st.tone === "muted" && t?.running) {
        // Мост стоит или на паузе: «Через мост» было бы неправдой.
        return bridgeDown
          ? { status: { tone: "muted", text: "Открыт, мост сейчас стоит" }, action: null, menu }
          : { status: { tone: "ok", text: "Через мост" }, action: null, menu };
      }
      return { status: st, action: null, menu };
    }

    if (app.id === TELEGRAM_ID) {
      // Бэкенд открывает окно прокси в Telegram и ждёт, пока тот пойдёт через
      // мост; защиту от утечек включает только после этого.
      const connect: RowAction = {
        label: "Подключить",
        run: async () => {
          setTgWaiting(true);
          try {
            const st = await after(telegramSetup());
            return st.guarded
              ? "Готово: Telegram идёт через мост, мимо прокси не пойдёт"
              : "Готово: Telegram идёт через мост";
          } finally {
            setTgWaiting(false);
          }
        },
      };
      const menu: RowAction[] = [{ label: "Открыть окно прокси в Telegram", run: connect.run }];
      if (telegram && !telegram.socks_ready) {
        return { status: { tone: "warn", text: "Мосту нужно обновление - «Обновить» в Обзоре" }, action: null, menu: [] };
      }
      if (tgWaiting) {
        return { status: { tone: "warn", text: "В окне Telegram нажмите «Подключить»" }, action: connect, menu };
      }
      // Свой локальный прокси (tg-ws-proxy и т.п.) ведёт Telegram мимо моста.
      if (t?.running && t.via_bridge === 0 && t.direct === 0 && t.other_proxy) {
        return { status: { tone: "warn", text: "Через другой прокси, мимо моста" }, action: connect, menu };
      }
      // Прямой выход закрыт защитой, а прокси в Telegram не включён: он без
      // связи и соединений нет вовсе - раньше это выглядело как «без соединений».
      if (telegram?.guarded && t?.running && t.via_bridge === 0) {
        return { status: { tone: "warn", text: "Без связи: в Telegram не включён прокси" }, action: connect, menu };
      }
      const st = trafficStatus(t, "Не запущен");
      return { status: st, action: st.tone === "warn" ? connect : null, menu };
    }

    // Браузер: расширение (FoxyProxy, SwitchyOmega…) перебивает --proxy-server
    // или снимает защиту WebRTC (VPN-расширения вроде Tuxler).
    if (t?.proxy_extension) {
      const ext = t.proxy_extension;
      return {
        status: {
          tone: "warn",
          text: ext.webrtc_only ? `${ext.name} выдаёт ваш IP через WebRTC` : `Расширение ${ext.name} в браузере забирает прокси себе`,
        },
        action: {
          label: "Отключить",
          run: () =>
            after(appsOpenExtension(app.id, ext.id)).then(
              () => `Выключите ${ext.name} в открывшейся вкладке - перезапуск не нужен`,
            ),
        },
        menu: [...shortcutMenu(app), ...remove],
      };
    }
    const st = trafficStatus(t, "Откроется через мост");
    // Браузер открыли не из Clod Helper (ярлык, ссылка) - перезапуск
    // поможет до следующего раза. Политика держит его на мосту всегда.
    const policy = policies[app.id];
    if (st.tone === "warn" && policy && !policy.configured && !policy.conflict) {
      return {
        status: { ...st, note: "«Закрепить» - всегда через мост" },
        action: {
          label: "Закрепить",
          run: async () => {
            const next = await after(browserPolicySet(app.id, true));
            setPolicies((old) => ({ ...old, [app.id]: next }));
            return next.notice ?? "Готово. Перезапустите браузер";
          },
        },
        menu: [relaunch, ...shortcutMenu(app), ...remove],
      };
    }
    return { status: st, action: st.tone === "warn" ? relaunch : null, menu: [...shortcutMenu(app), ...remove] };
  };

  /**
   * Строка программы из магазина Windows (WhatsApp). null - обычная строка
   * (программа на Electron или с переменными прокси). Окно на движке Edge
   * читает прокси из настройки Windows: её ставит одно окно прав, а открытая
   * программа подхватит её только после перезапуска - его спрашиваем.
   */
  const describeStore = (
    app: AppProfileStatus,
    s: StoreRow,
    t: AppTraffic | undefined,
    remove: RowAction[],
  ): { status: RowStatus | null; action: RowAction | null; menu: RowAction[] } | null => {
    const menu = remove;
    if (s.route === "none" || s.state === "unsupported") {
      return { status: { tone: "muted", text: "Пока нельзя пустить через прокси" }, action: null, menu };
    }
    if (s.route !== "webview" || s.state === "missing") return null;
    const running = !!t?.running;
    if (s.state === "conflict") {
      const text = s.conflict === "env" ? "Мешает настройка Windows" : "Мешает настройка другой программы";
      return { status: { tone: "warn", text }, action: null, menu };
    }
    if (s.forbidden) {
      return {
        status: { tone: "warn", text: `Этот прокси не пускает ${app.name}` },
        action: { label: "Выбрать другой", run: () => setSettingsId(app.id) },
        menu,
      };
    }
    if (s.state === "needs_apply" || s.state === "stale") {
      // Окно прав открыто: подсказка, кнопка остаётся (со спиннером).
      if (granting === app.id) {
        return { status: { tone: "warn", text: "Разрешите в окне Windows" }, action: { label: "Разрешить", run: () => {} }, menu };
      }
      return {
        status: { tone: "warn", text: "Нужно разрешение Windows" },
        action: {
          label: "Разрешить",
          run: async () => {
            setGranting(app.id);
            try {
              const list = await after(appsStoreRouteApply(app.id));
              setApps(list);
            } finally {
              setGranting(null);
            }
            // Открытая программа держит прежнее соединение: спрашиваем перезапуск.
            if (running) {
              askRestart(app.id);
              return null;
            }
            return "Готово";
          },
        },
        menu,
      };
    }
    // Настройка стоит. Мост стоит - программе некуда идти.
    if (pause.paused) {
      return { status: { tone: running ? "warn" : "muted", text: `На паузе ${app.name} без связи` }, action: null, menu };
    }
    if (bridgeDown) {
      return { status: { tone: running ? "warn" : "muted", text: `Мост стоит, ${app.name} без связи` }, action: null, menu };
    }
    const idle = "Настроен · откроется через мост";
    if (!running) return { status: { tone: "muted", text: idle }, action: null, menu };
    const restart: RowAction = { label: "Перезапустить", run: () => askRestart(app.id) };
    // Окно чата напрямую к сетям Meta - утечка. Движку адрес прокси задан при
    // запуске, значит окно открыто до настройки. Сам WhatsApp ходит в мост
    // своими соединениями (переменные прокси), поэтому смотрим только direct:
    // иначе текст скакал бы между «Открыт до настройки» и «Частично мимо».
    if (t && t.direct > 0) {
      return { status: { tone: "warn", text: "Открыт до настройки - идёт мимо моста", wrap: true }, action: restart, menu };
    }
    if (t && t.via_bridge > 0) {
      // known_direct (сам WhatsApp: фото профилей для панелей Windows)
      // строку не портит.
      const tt = trafficText(t);
      return {
        status: {
          tone: tt.tone,
          text: tt.text ?? "Через мост",
          note: s.calls_direct ? "Звонки могут идти напрямую" : undefined,
        },
        action: tt.tone === "warn" ? restart : null,
        menu,
      };
    }
    return { status: trafficStatus(t, idle), action: null, menu };
  };

  // «Перезапустить» у программы из магазина - в два клика: закроется окно,
  // в котором человек, может быть, пишет сообщение.
  const [restartAsk, setRestartAsk] = useState<{ id: string; name: string; busy: boolean; error: string | null } | null>(
    null,
  );
  const askRestart = (id: string, name?: string) => {
    const app = apps?.find((a) => a.id === id);
    setRestartAsk({ id, name: name ?? app?.name ?? "", busy: false, error: null });
  };
  const confirmRestart = async () => {
    const ask = restartAsk;
    if (!ask || ask.busy) return;
    setRestartAsk({ ...ask, busy: true, error: null });
    try {
      await after(appsRelaunch(ask.id));
      setRestartAsk((r) => (r?.id === ask.id ? null : r));
    } catch (e) {
      setRestartAsk((r) => (r?.id === ask.id ? { ...r, busy: false, error: String(e) } : r));
    }
  };

  /** Убрать из списка. Ошибку отдаёт тому, кто спрашивал подтверждение. */
  const removeApp = async (id: string) => {
    try {
      setApps(await appsRemove(id));
      // Telegram и Claude теряют и защиту от утечек - перечитать их статус.
      void loadSetup();
      loadOrphans();
    } catch (e) {
      void load();
      throw e;
    }
  };

  // «Убрать из списка» - в два клика, как удаление прокси: сначала строка
  // приложения становится вопросом, с тем, что ещё снимется (защита, политика).
  const [removeAsk, setRemoveAsk] = useState<{
    id: string;
    name: string;
    note: string | null;
    busy: boolean;
    error: string | null;
  } | null>(null);
  const askSeq = useRef(0);
  const removing = useRef(false);
  const askRemove = async (id: string) => {
    const app = apps?.find((a) => a.id === id);
    if (!app) return;
    const seq = ++askSeq.current;
    // Вопрос - сразу; что ещё снимется, дописываем, когда узнаем (статус
    // защиты может идти секунду: он проверяет соединение).
    setRemoveAsk({ id, name: app.name, note: null, busy: false, error: null });
    const note = await removeNote(id, app.installed, app.store, app.name, !!traffic[id]?.running);
    if (seq !== askSeq.current || !note) return;
    setRemoveAsk((r) => (r?.id === id ? { ...r, note } : r));
  };
  const cancelRemove = () => {
    if (removing.current) return;
    askSeq.current++;
    setRemoveAsk(null);
  };
  const confirmRemove = async () => {
    const ask = removeAsk;
    // Ref, а не state: два быстрых клика не уберут дважды.
    if (!ask || removing.current) return;
    removing.current = true;
    setRemoveAsk({ ...ask, busy: true, error: null });
    try {
      await removeApp(ask.id);
      setRemoveAsk((r) => (r?.id === ask.id ? null : r));
    } catch (e) {
      setRemoveAsk((r) => (r?.id === ask.id ? { ...r, busy: false, error: String(e) } : r));
    } finally {
      removing.current = false;
    }
  };
  /** Вопрос на месте строки (список) или ряда плиток (сетка) - про то приложение, о котором спросили. */
  const renderConfirm = (id: string, icon: ReactNode, className: string) =>
    restartAsk?.id === id && removeAsk?.id !== id ? (
      <ConfirmRow
        icon={icon}
        text={`Перезапустить ${restartAsk.name}?`}
        note={STORE_RESTART_NOTE}
        wrap
        calm
        confirmLabel="Перезапустить"
        busy={restartAsk.busy}
        error={restartAsk.error}
        onConfirm={() => void confirmRestart()}
        onCancel={() => !restartAsk.busy && setRestartAsk(null)}
        className={className}
      />
    ) : removeAsk?.id === id ? (
      <ConfirmRow
        icon={icon}
        text={`Убрать ${removeAsk.name}?`}
        note={removeAsk.note}
        confirmLabel="Убрать"
        busy={removeAsk.busy}
        error={removeAsk.error}
        onConfirm={() => void confirmRemove()}
        onCancel={cancelRemove}
        className={className}
      />
    ) : null;

  // «Открыть» у Claude Desktop, открытого без прокси: вопрос с кнопкой
  // «Перезапустить» над списком (в обоих видах). В виде плитками здесь же -
  // причина, почему приложение не открылось (у строки списка она своя).
  const launch = async (id: string) => {
    try {
      await after(appsLaunch(id));
      setLaunchNote((n) => (n?.id === id ? null : n));
    } catch (e) {
      if (isRestartOffer(e)) {
        setLaunchNote({ id, text: String(e), restart: true });
        return;
      }
      throw e;
    }
  };
  const onBoardError = (id: string, e: unknown) =>
    setLaunchNote({ id, text: String(e), restart: isRestartOffer(e) });

  return (
    <motion.div
      variants={staggerContainer}
      initial="hidden"
      animate="show"
      className="mx-auto flex w-full max-w-[520px] flex-col px-6 py-6"
    >
      <motion.header variants={fadeInUp} className="flex items-end justify-between gap-3">
        <div className="min-w-0">
          <h1 className="text-[20px] font-semibold leading-tight tracking-[-0.02em] text-vb-fg">
            Приложения
          </h1>
          <p className="text-[12px] text-vb-silver-faint">
            {editing ? "Перетаскивайте между папками" : "Что вы пустили через прокси"}
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {!editing && (
            <ViewSwitch
              value={layout.view}
              onChange={(view) => updateLayout({ ...layout, view })}
            />
          )}
          {editing ? (
            <Button variant="primary" size="sm" onClick={() => setEditing(false)}>
              Готово
            </Button>
          ) : (
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setAdding((v) => !v)}
              title={adding ? undefined : "Добавить свою программу"}
            >
              {/* Плюс поворачивается в крестик: открытый поиск закрывается той же кнопкой */}
              <Plus
                className={cn(
                  "h-3.5 w-3.5 transition-transform duration-200 ease-[cubic-bezier(0.22,1,0.36,1)]",
                  adding && "rotate-45",
                )}
              />
              {adding ? "Закрыть" : "Своя программа"}
            </Button>
          )}
        </div>
      </motion.header>

      {/* Умный поиск среди установленных программ (Spotlight / меню «Пуск») */}
      {adding && (
        <AppSearchAdd
          existing={visible.map((a) => a.location ?? "").filter(Boolean)}
          onAdd={async (name, path) => {
            // Нашлась встроенная из «Есть на компьютере» (Telegram, Claude
            // Desktop…) - её добавляют там, с её подключением.
            const builtin = apps ? foundByPath(apps, path) : undefined;
            if (builtin) {
              setAdding(false);
              setStartFound({ id: builtin.id, n: Date.now() });
              return;
            }
            const before = new Set(visible.map((a) => a.id));
            const list = await appsAddCustom(name, path);
            setApps(list);
            setAdding(false);
            // Новая строка (или вернувшаяся из убранных) - подсветить.
            const fresh = list.find((a) => isChosen(a) && !before.has(a.id));
            if (fresh) setAdded({ id: fresh.id, n: -Date.now() });
            // Браузер: новый или уже бывший в списке (второй строкой он не добавляется).
            const leaf = path.split(/[\\/]/).pop()?.toLowerCase() ?? "";
            const browser =
              fresh ??
              list.find((a) => isChosen(a) && a.process_names.some((n) => n.toLowerCase() === leaf));
            if (browser && smartFolderId(browser.name) === "browsers" && !browser.store) {
              setBrowserAsk({ id: browser.id, name: browser.name, full: browser.full_proxy });
            }
            const now = await appsTraffic().catch(() => [] as AppTraffic[]);
            setTraffic(Object.fromEntries(now.map((t) => [t.id, t])));
            fastTicks.current = FAST_TICKS;
            // Окно на движке Edge уже открыто: настройка Windows подхватится
            // только после перезапуска - спрашиваем сразу.
            if (fresh?.store?.route === "webview" && fresh.store.state === "ready" && now.some((t) => t.id === fresh.id && t.running)) {
              askRestart(fresh.id, fresh.name);
            }
          }}
          onClose={() => setAdding(false)}
        />
      )}

      {browserAsk && (
        <div
          role="status"
          data-testid="browser-traffic-ask"
          className="mt-4 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border border-vb-border bg-vb-surface px-3.5 py-2.5 text-[13px] leading-snug text-vb-silver"
        >
          <Globe className="h-4 w-4 shrink-0 text-vb-silver-faint" aria-hidden />
          <span className="min-w-0 flex-1">
            {browserAsk.full
              ? `${browserAsk.name}: весь трафик через прокси`
              : `${browserAsk.name}: через прокси только AI и сайты из «Сайтов»`}
          </span>
          <div className="flex shrink-0 items-center gap-1.5">
            <Button size="sm" variant="secondary" disabled={browserAskBusy} onClick={() => void setBrowserTraffic(browserAsk)}>
              {browserAsk.full ? "Только AI и сайты" : "Весь трафик"}
            </Button>
            <Button size="sm" variant="ghost" disabled={browserAskBusy} onClick={() => setBrowserAsk(null)}>
              Так и оставить
            </Button>
          </div>
        </div>
      )}

      {addNote && (
        <div
          role="alert"
          className="mt-4 flex items-start gap-2.5 rounded-xl border border-vb-warn/30 bg-vb-warn/[0.06] px-3.5 py-2.5 text-[13px] leading-snug text-vb-silver"
        >
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-vb-warn" aria-hidden />
          <span className="min-w-0 flex-1" title={addNote.full}>
            {addNote.text}
          </span>
          <button
            type="button"
            onClick={() => setAddNote(null)}
            aria-label="Скрыть"
            className="-my-0.5 shrink-0 rounded p-1 text-vb-silver-faint hover:text-vb-silver focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50"
          >
            <X className="h-3.5 w-3.5" aria-hidden />
          </button>
        </div>
      )}

      {orphans.length > 0 && (
        <div
          role="alert"
          data-testid="store-orphans"
          className="mt-4 flex items-start gap-2.5 rounded-xl border border-vb-warn/30 bg-vb-warn/[0.06] px-3.5 py-2.5 text-[13px] leading-snug text-vb-silver"
        >
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-vb-warn" aria-hidden />
          <span className="min-w-0 flex-1">
            {orphans.some((o) => !o.bridge)
              ? `${orphanNames(orphans)} без связи: настройка ведёт в мост, а моста нет`
              : `Осталась настройка прокси для ${orphanNames(orphans)}, а в списке ${orphans.length > 1 ? "их" : "его"} нет`}
            {orphanError && <span className="mt-1 block text-[12px] text-vb-loss">{orphanError}</span>}
          </span>
          <Button size="sm" variant="secondary" onClick={() => void clearOrphans()} disabled={orphanBusy}>
            {orphanBusy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            Снять настройку
          </Button>
        </div>
      )}

      {launchNote && (
        <LaunchNotice
          key={`${launchNote.id}:${launchNote.text}`}
          className="mt-4"
          text={launchNote.text}
          restart={launchNote.restart}
          onRestart={() => after(appsRelaunch(launchNote.id))}
          onClose={() => setLaunchNote(null)}
        />
      )}

      {/* Список - одна поверхность, hairline-разделители */}
      <motion.section variants={fadeInUp} className="mt-5">
        {apps === null ? (
          <div className="surface-card flex items-center justify-center gap-2 p-8 text-[13px] text-vb-silver-dim">
            <Loader2 className="h-4 w-4 animate-spin" />
            Загружаю приложения…
          </div>
        ) : visible.length === 0 ? (
          // Ничего не выбрано: одна строка, ниже - что есть на компьютере.
          <p className="px-1 text-[13px] leading-relaxed text-vb-silver-dim" data-testid="apps-empty">
            {found.length
              ? "Пока ничего не выбрано. Добавьте программы ниже."
              : "Пока ничего не выбрано. Свою программу можно добавить кнопкой выше."}
          </p>
        ) : (
          <AppsBoard
            apps={visible}
            layout={layout}
            onLayout={updateLayout}
            editing={editing}
            onEditing={setEditing}
            describe={describe}
            icons={icons}
            onLaunch={launch}
            onError={onBoardError}
            onRemove={(id) => void askRemove(id)}
            renderConfirm={renderConfirm}
            onSettings={setSettingsId}
          />
        )}
      </motion.section>

      {/* «Claude Code и терминал» обычно - в настройках Claude Desktop; его нет в списке - разделом здесь. */}
      {apps !== null && !visible.some((a) => a.id === CLAUDE_ID) && !editing && (
        <motion.div variants={fadeInUp}>
          <CodeModeRow />
        </motion.div>
      )}

      {found.length > 0 && !editing && (
        <motion.div variants={fadeInUp}>
          <FoundApps
            apps={found}
            icons={icons}
            line={foundLine}
            onAdd={addFound}
            short={shortRowError}
            compact={layout.view === "grid"}
            start={startFound}
          />
        </motion.div>
      )}
      {(() => {
        const app = visible.find((a) => a.id === settingsId) ?? null;
        return (
          <AppSettingsModal
            app={app}
            icon={app?.location ? icons[app.location] : undefined}
            status={app ? describe(app).status : null}
            actions={app ? describe(app).menu.filter((m) => m.label !== "Убрать из списка") : []}
            folders={layout.folders}
            onMoveToFolder={(fid) => app && updateLayout(moveApp(layout, app.id, { folder: fid }))}
            onRemove={async () => {
              if (!app) return;
              await removeApp(app.id);
              setSettingsId(null);
            }}
            running={!!(app && traffic[app.id]?.running)}
            onStoreGrant={
              app?.store?.route === "webview" && (app.store.state === "needs_apply" || app.store.state === "stale")
                ? async () => {
                    setGranting(app.id);
                    try {
                      setApps(await after(appsStoreRouteApply(app.id)));
                    } finally {
                      setGranting(null);
                    }
                  }
                : undefined
            }
            onRelaunch={() =>
              app ? after(appsRelaunch(app.id)).then(() => clearPending(app.id)) : Promise.resolve()
            }
            needsRestart={
              !!app && app.store?.route !== "webview" && restartPending.has(app.id) && !!traffic[app.id]?.running
            }
            onProxySaved={(id) => {
              if (traffic[id]?.running) setRestartPending((old) => new Set(old).add(id));
            }}
            onChanged={(list) => {
              if (list) setApps(list);
              void loadSetup();
              void loadTraffic();
            }}
            onClose={() => {
              // В настройках могли включить или снять «Всегда через мост».
              if (app && app.id in policies) {
                browserPolicyStatus(app.id)
                  .then((st) => setPolicies((old) => ({ ...old, [app.id]: st })))
                  .catch(() => {});
              }
              setSettingsId(null);
            }}
          />
        );
      })()}
    </motion.div>
  );
}

/** «WhatsApp», «WhatsApp и Slack». */
function orphanNames(list: StoreOrphan[]): string {
  return list.map((o) => o.name).join(" и ");
}

/** Переключатель вида - сегмент в духе iOS: подложка перетекает пружиной. */
function ViewSwitch({ value, onChange }: { value: AppsView; onChange: (v: AppsView) => void }) {
  const opts: { id: AppsView; label: string; icon: typeof List }[] = [
    { id: "list", label: "Список", icon: List },
    { id: "grid", label: "Сетка", icon: LayoutGrid },
  ];
  return (
    <div className="flex rounded-lg border border-vb-border bg-vb-surface p-0.5" role="radiogroup" aria-label="Вид">
      {opts.map(({ id, label, icon: Icon }) => (
        <button
          key={id}
          type="button"
          role="radio"
          aria-checked={value === id}
          aria-label={label}
          title={label}
          onClick={() => onChange(id)}
          className={cn(
            "relative flex h-7 w-8 items-center justify-center rounded-md transition-colors",
            value === id ? "text-vb-fg" : "text-vb-silver-faint hover:text-vb-silver",
          )}
        >
          {value === id && (
            <motion.span
              layoutId="view-switch"
              className="absolute inset-0 rounded-md bg-vb-surface-2"
              transition={{ type: "spring", bounce: 0.2, duration: 0.35 }}
            />
          )}
          <Icon className="relative h-3.5 w-3.5" strokeWidth={2} />
        </button>
      ))}
    </div>
  );
}
