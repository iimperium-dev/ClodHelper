import { useCallback, useEffect, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  Loader2,
  Plus,
} from "lucide-react";
import { Button } from "../components/Button";
import {
  appsList,
  checkProxy,
  proxyBackupsGet,
  proxyBackupsSet,
  proxiesGet,
  proxiesSet,
  proxyAssignmentsGet,
  proxyLabelsGet,
  proxyLabelSet,
  proxyReplace,
  proxySpeedtest,
  shopMetaGet,
  shopRenew,
  sitesGet,
} from "../lib/api";
import { takeProxyIntent } from "../lib/proxyCause";
import { routeCauseAt, routeLabelAt } from "../lib/vpnRouteUi";
import { useRouteWorld } from "../lib/useVpnRoute";
import { RouteOnProxies } from "../components/vpnRoute/RouteSettings";
import type { ParsedProxy } from "../lib/proxyParse";
import { backupsOf, withBackups } from "../lib/wizardProxy";
import { ProxyInputField, useProxyInput } from "../components/ProxyInput";
import { ProxyBackups } from "../components/ProxyBackups";
import { BridgeFileNotice } from "../components/BridgeFileNotice";
import {
  ProxyPoolView,
  proxyDeleteAsk,
  type PoolActions,
  type PoolRow,
  type SpeedEntry,
} from "../components/ProxyPoolViews";
import { useStatus } from "../lib/status";
import { countryName, expiryShort, hostPortOf, isExpired, openShopKey, POOL_CHANGED_EVENT, type ShopInfo } from "../lib/shopClaim";
import type { AppProfileStatus, ProxyCheckResult, ServiceGroup, SiteEntry } from "../lib/types";
import { fadeInUp, staggerContainer } from "../lib/motion";
import { hostOnly, hostPort, loadGeoCache, saveGeoCache } from "../lib/proxyGeo";

/** Сервисы для назначений (mirror tasks::SERVICE_GROUPS в Rust). */
const SERVICES: { id: ServiceGroup; name: string; sub: string }[] = [
  { id: "anthropic", name: "Claude", sub: "Anthropic · claude.ai" },
  { id: "openai", name: "ChatGPT", sub: "OpenAI · Codex" },
  { id: "google", name: "Gemini", sub: "Google AI" },
  { id: "antigravity", name: "Antigravity", sub: "Среда разработки Google" },
  { id: "other_ai", name: "Остальные AI", sub: "Cursor · Windsurf · Copilot · Grok" },
  // Telegram ходит через SOCKS-вход моста (macOS и Windows).
  { id: "telegram", name: "Telegram", sub: "Через мост · «Авто» = основной прокси" },
];


const MAX_POOL = 5;
// Помощники переехали в lib/proxyGeo, components/CopyIp и components/ProxySelect
// (их берут окна и «Обзор»); реэкспорт - для старых импортов.
export { hostOnly, hostPort, loadGeoCache, saveGeoCache } from "../lib/proxyGeo";
export { CopyIp } from "../components/CopyIp";
export { ProxySelect } from "../components/ProxySelect";

/** Последний замер скорости прокси: host:port → результат. Хранится, чтобы
    цифра не пропадала при переходе между экранами и перезапуске. */
const SPEED_CACHE_KEY = "clod-proxy-speed-v1";

function loadSpeedCache(): Record<string, SpeedEntry> {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(SPEED_CACHE_KEY) ?? "{}");
    if (!v || typeof v !== "object" || Array.isArray(v)) return {};
    // Неудачный замер не помним: сбой был разовым (сеть, перезапуск моста),
    // а «не замерить» потом висело бы у рабочего прокси неделями.
    return Object.fromEntries(
      Object.entries(v as Record<string, SpeedEntry>).filter(([, e]) => e && "mbps" in e),
    );
  } catch {
    return {};
  }
}

function saveSpeedCache(cache: Record<string, SpeedEntry>) {
  try {
    localStorage.setItem(SPEED_CACHE_KEY, JSON.stringify(cache));
  } catch {
    /* ignore */
  }
}

/**
 * Вставили список в «Новый прокси»: какие ещё прокси из него можно добавить
 * в пул вместе с первым. Тот же отбор, что у запасных в мастере (без логина
 * и пароля, сомнительные и повторы - нет), плюс без тех, что уже в пуле, и
 * не больше свободных мест (первый тоже займёт место, если его ещё нет).
 * overflow - подходящих больше, чем мест. inPool - сколько подошли, но уже в пуле.
 */
function moreFromList(
  first: ParsedProxy,
  rest: ParsedProxy[],
  pool: string[],
): { urls: string[]; overflow: boolean; inPool: number } {
  const fit = backupsOf(first, rest);
  const fresh = fit.filter((p) => !pool.some((u) => hostPortOf(u) === hostPortOf(p.url)));
  const room = Math.max(0, MAX_POOL - pool.length - (pool.includes(first.url) ? 0 : 1));
  return { urls: fresh.slice(0, room).map((p) => p.url), overflow: fresh.length > room, inPool: fit.length - fresh.length };
}

/**
 * Вставили список, а добавится только первый: почему. null - сказать нечего
 * (не список, есть галочка «Добавить ещё» или первый сам уже в пуле - тогда
 * честная ошибка по «Добавить»).
 */
function onlyFirstNote(
  more: { urls: string[]; overflow: boolean; inPool: number },
  listed: number,
  firstKnown: boolean,
): string | null {
  if (!listed || more.urls.length || firstKnown) return null;
  if (more.overflow) return `Добавлю только первый: всего в программе до ${MAX_POOL} прокси`;
  if (more.inPool === listed) return "Добавлю только первый: остальные уже в пуле";
  return "Добавлю только первый: остальные из списка не подошли";
}

/*
  Прокси: пул до 5 адресов с тэгами, живым пингом и постоянным гео (флаг +
  страна из кэша), умное добавление любого формата с эскалацией, назначения
  «сервис → прокси» через кастомный пикер, удаление с подтверждением.
*/
export function Proxies() {
  const { proxies, refresh, refreshPoolPing, bridgeFile, setAlertMuted } = useStatus();
  // Запасной путь к прокси: подписи и причины у строк.
  const route = useRouteWorld();

  const [pool, setPool] = useState<string[] | null>(null);
  // Пул не прочитался: вместо «Прокси ещё не добавлены» - ошибка и «Повторить».
  const [loadFailed, setLoadFailed] = useState(false);
  const [labels, setLabels] = useState<Record<string, string>>({});
  // Прокси из магазина: срок (ключ живёт только в Rust).
  const [shopMeta, setShopMeta] = useState<Record<string, ShopInfo>>({});
  const [assignments, setAssignments] = useState<Record<string, number>>({});
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Пришли с «Обзора» с готовым действием: заменить пароль или добавить прокси.
  const [intent] = useState(takeProxyIntent);
  const [adding, setAdding] = useState(intent?.kind === "add");
  // Соединение через основной замирает, а мост с него не уходит: новый
  // прокси встаёт основным, а не в конец.
  const [addFirst, setAddFirst] = useState(intent?.kind === "add" && intent.primary === true);
  useEffect(() => {
    if (!adding) setAddFirst(false);
  }, [adding]);
  const addInput = useProxyInput();
  // Вставили список: остальные из него - тоже в пул (по умолчанию да, как в мастере).
  const [addMore, setAddMore] = useState(true);
  const addParsed = addInput.shopKey ? null : addInput.parsed;
  const firstKnown = !!addParsed && !!pool?.includes(addParsed.url);
  // «Станет основным», а первый уже в пуле: добавить нельзя (ошибка по
  // «Добавить»), галочку «Добавить ещё» не предлагаем.
  const more =
    addParsed && pool && !(addFirst && firstKnown)
      ? moreFromList(addParsed, addInput.rest, pool)
      : { urls: [], overflow: false, inPool: 0 };
  const onlyFirst = addParsed && pool ? onlyFirstNote(more, addInput.more, firstKnown) : null;
  // Замена прокси (новый логин или пароль): URL заменяемого.
  const [replacing, setReplacing] = useState<string | null>(intent?.kind === "replace" ? intent.url : null);
  const replaceInput = useProxyInput();
  useEffect(() => {
    if (intent?.kind === "replace") replaceInput.setValue(intent.url);
    // Один раз при открытии раздела.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  // Резервы прокси (URL прокси → резервы) и раскрытые строки пула.
  const [backups, setBackups] = useState<Record<string, string[]>>({});
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  // Закреплённые за прокси приложения - для предупреждения о резервах.
  const [apps, setApps] = useState<AppProfileStatus[]>([]);
  // Сайты со своим прокси: удаление прокси переводит их на «Авто» - скажем в вопросе.
  const [sites, setSites] = useState<SiteEntry[]>([]);

  const [geo, setGeo] = useState<Record<string, ProxyCheckResult>>(loadGeoCache);
  const [geoBusy, setGeoBusy] = useState<Record<string, boolean>>({});

  // Скорость: по кнопке, не автоматически - замер тратит трафик прокси.
  const [speed, setSpeed] = useState<Record<string, SpeedEntry>>(loadSpeedCache);
  const [speedBusy, setSpeedBusy] = useState<Record<string, boolean>>({});

  const speedCheck = async (url: string) => {
    const key = hostPort(url);
    setSpeedBusy((b) => ({ ...b, [key]: true }));
    let entry: SpeedEntry;
    try {
      const r = await proxySpeedtest(url);
      entry = { mbps: r.mbps, conns: r.conns, slow: r.slow, dropped: r.dropped, at: Date.now() };
    } catch (e) {
      entry = { error: String(e), at: Date.now() };
    }
    setSpeed((old) => {
      const next = { ...old, [key]: entry };
      saveSpeedCache(next);
      return next;
    });
    setSpeedBusy((b) => ({ ...b, [key]: false }));
  };

  const [editingTag, setEditingTag] = useState<number | null>(null);
  const [tagInput, setTagInput] = useState("");

  const [confirmDel, setConfirmDel] = useState<number | null>(null);
  // Вопрос - по номеру в пуле: пул сменился (купили прокси по ссылке, другое
  // окно) - номер мог уехать на другой прокси, вопрос снимаем.
  const poolKey = pool?.join("\n");
  useEffect(() => setConfirmDel(null), [poolKey]);

  const load = useCallback(async () => {
    // Сбой чтения пула - не «пусто»: человек решил бы, что потерял прокси.
    // Уже показанный пул при сбое обновления не стираем.
    setLoadFailed(false);
    try {
      setPool(await proxiesGet());
      setLoadFailed(false);
    } catch {
      setLoadFailed(true);
    }
    // Подписи, закрепления, резервы, приложения, магазин: сбой не стирает
    // уже загруженное.
    await Promise.all([
      proxyLabelsGet().then(setLabels).catch(() => {}),
      proxyAssignmentsGet().then(setAssignments).catch(() => {}),
      proxyBackupsGet().then((b) => setBackups(b ?? {})).catch(() => {}),
      appsList().then(setApps).catch(() => {}),
      shopMetaGet().then((m) => setShopMeta(m ?? {})).catch(() => {}),
      sitesGet().then(setSites).catch(() => {}),
    ]);
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // Пул поменяли снаружи (купленный прокси по ссылке) - перечитать.
  useEffect(() => {
    const on = () => void load();
    window.addEventListener(POOL_CHANGED_EVENT, on);
    return () => window.removeEventListener(POOL_CHANGED_EVENT, on);
  }, [load]);

  // Гео автоматом для записей без кэша - флаг виден всегда, не только
  // после ручной проверки. deep - нажали «Проверить снова»: ещё и не
  // замирает ли соединение (это трафик, поэтому не автоматом).
  const geoCheck = useCallback(
    async (url: string, deep = false) => {
      const key = hostPort(url);
      setGeoBusy((b) => ({ ...b, [key]: true }));
      try {
        // Заодно - настоящая проверка всего пула: состояние (точка, пинг,
        // «не работает») обновляется вместе с гео, а не через 5 минут.
        const [r] = await Promise.all([checkProxy(url), refreshPoolPing(deep)]);
        if (!r) return; // нет ответа - не роняем страницу, просто без флага
        // Прокси не ответил - страна от этого не поменялась: флаг из кэша
        // оставляем, а «не работает» покажет состояние прокси.
        if (!r.reachable && !r.country_code) return;
        setGeo((old) => {
          const next = { ...old, [key]: r };
          // Провал (гео-API недоступен, прокси моргнул) навсегда не кэшируем -
          // иначе флаг «не появится никогда». В кэш - только удачные ответы,
          // с прунингом по текущему пулу (записи удалённых прокси не копятся).
          if (r.reachable || r.country_code) {
            const keep = new Set([...(pool ?? []), ...Object.values(backups).flat()].map(hostPort));
            keep.add(key);
            saveGeoCache(
              Object.fromEntries(Object.entries(next).filter(([k]) => keep.has(k))),
            );
          }
          return next;
        });
      } finally {
        setGeoBusy((b) => ({ ...b, [key]: false }));
      }
    },
    [pool, backups],
  );

  // Гео нового резерва (проверенного перед добавлением) - сразу в кэш.
  const rememberGeo = (url: string, r: ProxyCheckResult) =>
    setGeo((old) => {
      const next = { ...old, [hostPort(url)]: r };
      saveGeoCache(next);
      return next;
    });

  useEffect(() => {
    if (!pool) return;
    for (const url of [...pool, ...Object.values(backups).flat()]) {
      const key = hostPort(url);
      if (!geo[key] && !geoBusy[key]) void geoCheck(url);
    }
    // geo/geoBusy намеренно не в deps: цикл сам себя не перезапускает
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pool, backups, geoCheck]);

  const applyPool = async (next: string[], busyKey: string): Promise<boolean> => {
    setBusy(busyKey);
    // Вопрос «Удалить?» стоит со спиннером, пока удаление идёт; любое другое
    // действие снимает его сразу.
    if (!busyKey.startsWith("del:")) setConfirmDel(null);
    setError(null);
    try {
      const saved = await proxiesSet(next);
      // Вместе с новым пулом: иначе вопрос на миг встал бы на соседнюю
      // строку (номер удалённого прокси теперь у неё).
      setConfirmDel(null);
      setPool(saved);
      await refresh();
      await refreshPoolPing();
      // Бэкенд перемапил индексы назначений по URL - перечитываем их состояние.
      setAssignments(await proxyAssignmentsGet().catch(() => ({})));
      setLabels(await proxyLabelsGet().catch(() => ({})));
      // Резервы едут за своим прокси, удалённый уносит свои - перечитываем.
      setBackups((await proxyBackupsGet().catch(() => null)) ?? {});
      // Прокси сайтов перемаплены так же.
      setSites(await sitesGet().catch(() => []));
      return true;
    } catch (e) {
      setConfirmDel(null);
      setError(String(e));
      return false;
    } finally {
      setBusy(null);
    }
  };

  const handleAdd = async () => {
    // Ключ из магазина - то же окно покупки, что по ссылке со страницы оплаты.
    if (addInput.shopKey) {
      openShopKey(addInput.shopKey);
      closeAdd();
      return;
    }
    const parsed = addInput.parsed;
    if (!parsed || !pool) return;
    const extra = addMore ? more.urls : [];
    // Первый уже в пуле: из списка - только остальные (вставили письмо продавца заново).
    const known = pool.includes(parsed.url);
    // Форма обещает «Станет основным» про этот прокси - молча дописать одни
    // остальные нельзя: основной бы не сменился.
    if (known && addFirst) {
      setError("Этот прокси уже в пуле. Вставьте другой - он станет основным");
      return;
    }
    if (known && !extra.length) {
      setError("Этот прокси уже в пуле");
      return;
    }
    const next = known ? pool : addFirst ? [parsed.url, ...pool] : [...pool, parsed.url];
    // Ввод чистим только при успехе - иначе пользователь перенабирает строку.
    if (await applyPool(withBackups(next, extra), "add")) {
      closeAdd();
    }
  };

  const closeAdd = () => {
    setAdding(false);
    addInput.reset();
    setAddMore(true);
  };

  /** Заменить прокси на тот же с новым логином или паролем: имя, резервы и
      назначения остаются за ним. */
  const handleReplace = async () => {
    const parsed = replaceInput.parsed;
    if (!parsed || !replacing) return;
    if (parsed.url === replacing) {
      setReplacing(null);
      replaceInput.reset();
      return;
    }
    setBusy("replace");
    setError(null);
    try {
      setPool(await proxyReplace(replacing, parsed.url));
      await refresh();
      await refreshPoolPing();
      setLabels(await proxyLabelsGet().catch(() => ({})));
      setBackups((await proxyBackupsGet().catch(() => null)) ?? {});
      setReplacing(null);
      replaceInput.reset();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  /** Сохранить резервы прокси: мост перезапускается с новым списком. */
  const saveBackups = async (parent: string, list: string[]): Promise<boolean> => {
    setBusy(`bk:${parent}`);
    setError(null);
    try {
      setBackups((await proxyBackupsSet(parent, list)) ?? {});
      await refresh();
      await refreshPoolPing();
      setLabels(await proxyLabelsGet().catch(() => ({})));
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    } finally {
      setBusy(null);
    }
  };

  /** Кто работает через прокси №i: сервисы ИИ и закреплённые приложения. */
  const usersOf = (i: number): string[] => {
    const names = SERVICES.filter((s) => s.id !== "telegram" && assignments[s.id] === i).map((s) => s.name);
    // Claude без назначения в «весь трафик» и Claude Desktop - на основном.
    if (i === 0 && assignments.anthropic === undefined) names.push("Claude");
    for (const a of apps) {
      if (a.hidden) continue;
      // Программа из магазина со своей группой (WhatsApp) - по назначению
      // группы, нет назначения - основной.
      const group = a.store?.group;
      const proxy = group ? (assignments[group] ?? 0) : a.proxy;
      if (proxy === i) names.push(a.name);
    }
    return [...new Set(names)];
  };

  const toggleExpanded = (url: string) =>
    setExpanded((old) => {
      const next = new Set(old);
      if (next.has(url)) next.delete(url);
      else next.add(url);
      return next;
    });

  // Вопрос висит, пока не ответили: клик мимо или Esc - отмена (ConfirmStrip).
  const askDelete = (i: number) => {
    setConfirmDel(i);
    // Сайты могли поменять на своей странице - для честного «перейдёт на «Авто»».
    void sitesGet().then(setSites).catch(() => {});
  };

  const handleRemove = async (i: number) => {
    if (!pool || pool.length === 0) return;
    await applyPool(pool.filter((_, k) => k !== i), `del:${i}`);
  };

  const handleMakePrimary = async (i: number) => {
    if (!pool || i === 0) return;
    const next = [pool[i], ...pool.filter((_, k) => k !== i)];
    await applyPool(next, `primary:${i}`);
  };


  const startTagEdit = (i: number, url: string) => {
    setEditingTag(i);
    setTagInput(labels[url] ?? "");
  };

  const saveTag = async (url: string) => {
    setEditingTag(null);
    try {
      setLabels(await proxyLabelSet(url, tagInput));
    } catch {
      /* ignore */
    }
  };


  const stateFor = (url: string) => proxies.find((p) => p.url === url);

  /** IP прокси для строки - с портом, если тот же IP в пуле не один. */
  const shownOf = (url: string) =>
    (pool ?? []).filter((u) => hostOnly(u) === hostOnly(url)).length > 1 ? hostPort(url) : hostOnly(url);

  // Модель строк пула - общая для всех трёх вариантов вида.
  const rows: PoolRow[] = (pool ?? []).map((url, i) => {
    const st = stateFor(url);
    const key = hostPort(url);
    const host = hostOnly(url);
    const g = geo[key];
    const pinnedHere = SERVICES.filter((s) => assignments[s.id] === i).map((s) => s.name);
    const myBackups = backups[url] ?? [];
    const cover = st?.coveredBy !== undefined ? proxies[st.coveredBy] : undefined;
    const at = proxies.findIndex((p) => p.url === url);
    const next = i === 0 ? pool![1] : undefined;
    const confirm =
      confirmDel !== i
        ? undefined
        : proxyDeleteAsk({
            self: { tag: labels[url], shown: shownOf(url) },
            next: next ? { tag: labels[next], shown: shownOf(next) } : undefined,
            last: pool!.length === 1,
            primary: i === 0,
            pinned: [...pinnedHere, ...sites.filter((s) => s.proxy === i).map((s) => s.name)],
            backups: myBackups.length,
          });
    return {
      url,
      i,
      primary: i === 0,
      tag: labels[url] || undefined,
      shown: shownOf(url),
      host,
      countryCode: g?.country_code ?? undefined,
      countryName: (g?.country_code ? countryName(g.country_code) : null) ?? g?.country_name ?? undefined,
      geoBusy: !!geoBusy[key],
      ms: st?.ms,
      live: st?.state ?? "unknown",
      reason: st?.reason,
      coverHost: cover?.host,
      speed: speed[key],
      speedBusy: !!speedBusy[key],
      backups: myBackups.length,
      open: expanded.has(url),
      confirm,
      shop: shopMeta[url] ? { until: expiryShort(shopMeta[url].expires_at), expired: isExpired(shopMeta[url]) } : undefined,
      muted: st?.muted,
      route: at >= 0 ? (routeLabelAt(route, at) ?? undefined) : undefined,
      routeCause: at >= 0 ? (routeCauseAt(route, at) ?? undefined) : undefined,
    };
  });

  const poolActions: PoolActions = {
    unmute: (url) => void setAlertMuted(url, false).catch((e) => setError(String(e))),
    addPrimary: () => {
      setAdding(true);
      setAddFirst(true);
      // Прокручивается область страницы, а не окно: форма - вверху.
      document.querySelector("main")?.scrollTo({ top: 0, behavior: "smooth" });
    },
    busy,
    toggle: toggleExpanded,
    speed: (url) => void speedCheck(url),
    recheck: (url) => void geoCheck(url, true),
    askDelete,
    remove: (i) => void handleRemove(i),
    cancelDelete: () => setConfirmDel(null),
    makePrimary: (i) => void handleMakePrimary(i),
    renew: (url) => void shopRenew(url).catch((e) => setError(String(e))),
    editing: editingTag,
    tagInput,
    setTagInput,
    startEdit: startTagEdit,
    saveTag: (url) => void saveTag(url),
    cancelEdit: () => setEditingTag(null),
    replace: (url) => {
      setReplacing(url);
      replaceInput.setValue(url);
      window.scrollTo({ top: 0, behavior: "smooth" });
    },
    backupsPanel: (row) => (
      <ProxyBackups
        parent={row.url}
        parentIndex={row.i}
        backups={backups[row.url] ?? []}
        states={proxies}
        geo={geo}
        geoBusy={geoBusy}
        onRecheck={(u) => void geoCheck(u, true)}
        onGeo={rememberGeo}
        users={usersOf(row.i)}
        existing={[...(pool ?? []), ...Object.values(backups).flat()]}
        busy={busy !== null}
        onSave={(list) => saveBackups(row.url, list)}
      />
    ),
  };


  return (
    <motion.div
      variants={staggerContainer}
      initial="hidden"
      animate="show"
      className="mx-auto flex w-full max-w-[520px] flex-col px-6 py-6"
    >
      <motion.header variants={fadeInUp} className="flex items-end justify-between">
        <div>
          <h1 className="text-[20px] font-semibold leading-tight tracking-[-0.02em] text-vb-fg">
            Прокси
          </h1>
          <p className="text-[12px] text-vb-silver-faint">
            Основной - для всего, у чего нет своего прокси.<br />Резервы - по клику на прокси
          </p>
        </div>
        {pool !== null && pool.length < MAX_POOL && (
          <Button variant="secondary" size="sm" onClick={() => setAdding((v) => !v)}>
            <Plus className="h-3.5 w-3.5" />
            Добавить
          </Button>
        )}
      </motion.header>

      {/* ── Добавление: умный парсер любого формата ── */}
      <AnimatePresence>
        {adding && (
          <motion.div
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            transition={{ duration: 0.24, ease: [0.22, 1, 0.36, 1] }}
            className="overflow-hidden"
          >
            <div className="surface-card mt-4 p-4">
              <div className={addFirst ? "text-[13px] font-semibold text-vb-fg" : "mb-3 text-[13px] font-semibold text-vb-fg"}>
                Новый прокси
              </div>
              {addFirst && (
                <p className="mb-3 mt-0.5 text-[12px] text-vb-silver-faint">
                  Станет основным: через него пойдёт всё, у чего нет своего прокси.
                </p>
              )}
              <ProxyInputField input={addInput} autoFocus shopKeys listHint={false} onEnter={() => void handleAdd()} />

              {/* Вставили список: остальные - тоже в пул, как запасные в мастере. */}
              {more.urls.length > 0 ? (
                <label className="mt-3 flex cursor-pointer items-start gap-2.5 rounded-lg px-1 py-1 text-[13px] text-vb-silver">
                  <input
                    type="checkbox"
                    checked={addMore}
                    onChange={(e) => setAddMore(e.target.checked)}
                    className="mt-0.5 h-4 w-4 shrink-0 accent-[var(--color-vb-emerald)]"
                  />
                  <span className="min-w-0">
                    {more.urls.length === 1 ? "Добавить ещё один из списка" : `Добавить ещё ${more.urls.length} из списка`}
                    <span className="block truncate font-mono text-[12px] leading-snug text-vb-silver-dim">
                      {more.urls.map(hostPortOf).join(", ")}
                    </span>
                    {more.overflow && (
                      <span className="block text-[12px] leading-snug text-vb-silver-dim">Всего в программе до {MAX_POOL} прокси</span>
                    )}
                  </span>
                </label>
              ) : (
                onlyFirst && <p className="mt-2 text-[12px] text-vb-silver-dim">{onlyFirst}</p>
              )}

              <div className="mt-4 flex items-center justify-end gap-2">
                <Button variant="ghost" size="sm" onClick={closeAdd} disabled={busy === "add"}>
                  Отмена
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  onClick={handleAdd}
                  disabled={(!addInput.parsed && !addInput.shopKey) || busy !== null}
                >
                  {busy === "add" ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Plus className="h-3.5 w-3.5" />}
                  {busy === "add" ? "Добавляю…" : "Добавить"}
                </Button>
              </div>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* ── Замена прокси: тот же сервер с новым логином или паролем ── */}
      <AnimatePresence>
        {replacing && (
          <motion.div
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            transition={{ duration: 0.24, ease: [0.22, 1, 0.36, 1] }}
            className="overflow-hidden"
          >
            <div className="surface-card mt-4 p-4" data-testid="proxy-replace">
              <div className="text-[13px] font-semibold text-vb-fg">Новый логин и пароль</div>
              <p className="mb-3 mt-0.5 text-[12px] text-vb-silver-faint">
                Для <span className="font-mono">{hostOnly(replacing)}</span>. Вставьте строку прокси от продавца целиком.
                Имя, резервы и закреплённые программы останутся.
              </p>
              <ProxyInputField input={replaceInput} autoFocus listHint={false} onEnter={() => void handleReplace()} />
              <div className="mt-4 flex items-center justify-end gap-2">
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    setReplacing(null);
                    replaceInput.reset();
                  }}
                  disabled={busy === "replace"}
                >
                  Отмена
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  onClick={handleReplace}
                  disabled={!replaceInput.parsed || busy !== null}
                >
                  {busy === "replace" && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                  {busy === "replace" ? "Сохраняю…" : "Сохранить"}
                </Button>
              </div>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Антивирус удалил мост - чаще всего всплывает здесь, при добавлении
          прокси (мост перезапускается). Блок объясняет и ведёт по шагам -
          ту же ошибку отдельной красной строкой не дублируем. */}
      <BridgeFileNotice className="mt-4" />

      {error && !(bridgeFile && bridgeFile.kind !== "restored" && /Антивирус/.test(error)) && (
        <motion.p variants={fadeInUp} className="mt-3 text-[12px] text-vb-loss">
          {error}
        </motion.p>
      )}

      {/* ── Пул ── */}
      <motion.section variants={fadeInUp} className="mt-5">
        {pool === null && loadFailed ? (
          <div role="alert" className="surface-card flex flex-col items-center gap-3 p-8 text-center text-[13px] text-vb-silver-dim">
            Не удалось прочитать список прокси
            <button
              type="button"
              onClick={() => void load()}
              className="rounded-lg border border-vb-border px-3 py-1.5 text-[12px] text-vb-silver transition-colors hover:border-vb-border-strong hover:text-vb-fg"
            >
              Повторить
            </button>
          </div>
        ) : pool === null ? (
          <div className="surface-card flex items-center justify-center gap-2 p-8 text-[13px] text-vb-silver-dim">
            <Loader2 className="h-4 w-4 animate-spin" />
            Загружаю…
          </div>
        ) : pool.length === 0 ? (
          <div className="surface-card p-8 text-center text-[13px] text-vb-silver-dim">
            Прокси ещё не добавлены.
          </div>
        ) : (
          <ProxyPoolView rows={rows} a={poolActions} />
        )}
      </motion.section>

      {/* Запасной путь включён: переключатель и пояснение - здесь же */}
      {pool !== null && pool.length > 0 && <RouteOnProxies />}

    </motion.div>
  );
}
