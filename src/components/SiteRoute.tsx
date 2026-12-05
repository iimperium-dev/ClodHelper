import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Loader2, Signpost, X } from "lucide-react";
import { Button } from "./Button";
import { CountryFlag } from "./CountryFlag";
import { checkProxy, siteRoute } from "../lib/api";
import { hostOnly, hostPort, loadGeoCache, saveGeoCache } from "../lib/proxyGeo";
import { useStatus } from "../lib/status";
import { isLocalInput, routeFromList } from "../lib/siteRouteLocal";
import type { SiteRoute as Route } from "../lib/types";
import { cn } from "../lib/cn";

/** Почему сайты сейчас не работают вообще (null - работают). Решает страница «Сайты». */
export type SitesOffReason = string | null;

interface Props {
  pool: string[];
  labels: Record<string, string>;
  /** Меняется при любом изменении списка: ответ спрашивается заново. */
  listKey: string;
  /** Сайты списка: ввод «you» понимается как YouTube. */
  sites: { id: string; name: string; domains: string[]; enabled: boolean }[];
  /** Состояние сайтов ещё не прочитано: отвечать рано («Через прокси» могло бы оказаться неправдой). */
  pending: boolean;
  /** Сайты не работают совсем: ответ «через прокси» был бы неправдой. */
  offReason: SitesOffReason;
  /** Сайты работают, но не везде (автонастройку сбросили): пояснение под ответом. */
  partialNote: string | null;
  busy: boolean;
  onAdd: (host: string) => void;
  onEnable: (siteId: string) => void;
}

interface View {
  tone: "ok" | "warn" | "dim" | "faint";
  head: string;
  tail: string | null;
  via?: boolean;
  sub?: string | null;
  action: { label: string; run: () => void } | null;
}

const EASE = [0.22, 1, 0.36, 1] as const;
/** Есть пробел, точка, слэш, двоеточие или @ - это не имя сайта, а адрес или мусор. */
const NOT_A_NAME = /[\s./:@]/;

/*
  «Куда пойдёт адрес»: вставьте ссылку - ответ по мере ввода. Решает мост
  (команда site_route) по тому же правилу, что применяет к трафику.
*/
export function SiteRouteCheck({ pool, labels, listKey, sites, pending, offReason, partialNote, busy, onAdd, onEnable }: Props) {
  const reduced = !!useReducedMotion();
  // Мост стоит или на паузе: что бы ни решил список, сейчас всё идёт напрямую.
  const { status, pause } = useStatus();
  const bridgeDown = status !== null && !status.running;
  const [text, setText] = useState("");
  const [route, setRoute] = useState<Route | null>(null);
  /** Мост не ответил на команду: ответ посчитан по списку сайтов, приблизительно. */
  const [approx, setApprox] = useState(false);
  const [loading, setLoading] = useState(false);
  const token = useRef(0);
  const sitesRef = useRef(sites);
  sitesRef.current = sites;
  /** Ввод понят как имя сайта из списка. */
  const [byName, setByName] = useState<string | null>(null);
  const [geo, setGeo] = useState(loadGeoCache);

  const run = useCallback(async (value: string) => {
    const v = value.trim();
    const my = ++token.current;
    if (!v) {
      setRoute(null);
      setByName(null);
      setApprox(false);
      setLoading(false);
      return;
    }
    setLoading(true);
    // Без точки и слэшей это скорее имя сайта («you» - YouTube): берём его домен.
    // Подходит одно имя - понимаем так; несколько - не гадаем.
    const q = v.toLowerCase();
    const named =
      q.length >= 3 && !NOT_A_NAME.test(q)
        ? sitesRef.current.filter((x) => x.name.toLowerCase().includes(q) && x.domains.length > 0)
        : [];
    const hit = named.length === 1 ? named[0] : (named.find((x) => x.name.toLowerCase() === q) ?? null);
    const target = hit ? hit.domains[0] : v;
    // Домашняя сеть и этот компьютер - всегда напрямую, мост об этом не спрашиваем.
    if (isLocalInput(target)) {
      setByName(null);
      setRoute({ host: target.trim().toLowerCase().replace(/^[a-z][a-z0-9+.-]*:\/\//, "").split(/[/?#:]/)[0], route: "direct", reason: "local" });
      setApprox(false);
      setLoading(false);
      return;
    }
    try {
      const r = await siteRoute(target);
      if (my !== token.current) return;
      setByName(hit && r.reason !== "invalid" ? hit.name : null);
      setRoute(r);
      setApprox(false);
    } catch {
      // Команды нет в этой версии программы (или мост не ответил): считаем по списку сайтов.
      if (my !== token.current) return;
      const r = routeFromList(target, sitesRef.current);
      setByName(hit && r.reason !== "invalid" ? hit.name : null);
      setRoute(r);
      setApprox(true);
    } finally {
      if (my === token.current) setLoading(false);
    }
  }, []);

  // Ввод: ответ через ~300 мс после последней буквы, пустое поле - без ответа.
  useEffect(() => {
    if (!text.trim()) {
      void run("");
      return;
    }
    const t = window.setTimeout(() => void run(text), 300);
    return () => window.clearTimeout(t);
  }, [text, run]);

  // Список изменили («В список», «Включить», тумблер) - сразу спросить заново.
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    if (text.trim()) void run(text);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [listKey]);

  // Страна прокси - из кэша «Прокси»; нет в кэше - узнаём (как в выборе прокси).
  const proxyUrl = route?.proxy ?? null;
  useEffect(() => {
    if (!proxyUrl || geo[hostPort(proxyUrl)]?.country_code) return;
    let alive = true;
    void checkProxy(proxyUrl)
      .then((r) => {
        if (!alive || !r?.country_code) return;
        const next = { ...loadGeoCache(), [hostPort(proxyUrl)]: r };
        saveGeoCache(next);
        setGeo(next);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [proxyUrl, geo]);

  const proxyTitle = (url: string) => {
    const same = pool.filter((u) => hostOnly(u) === hostOnly(url)).length > 1;
    return labels[url] || (same ? hostPort(url) : hostOnly(url));
  };

  const answerKey = pending ? "pending" : route ? `${route.reason}:${route.route}:${route.host}:${offReason ?? ""}:${approx}:${bridgeDown}` : "none";
  const hasAnswer = text.trim() !== "" && (pending || route !== null);

  const via = (r: Route) => {
    const code = r.proxy ? geo[hostPort(r.proxy)]?.country_code : undefined;
    return r.proxy ? (
      <span className="inline-flex max-w-full items-center gap-1.5 align-middle">
        {code && <CountryFlag code={code} />}
        <span className="max-w-[12rem] truncate font-medium text-vb-fg" title={proxyTitle(r.proxy)}>
          {proxyTitle(r.proxy)}
        </span>
      </span>
    ) : null;
  };

  // Адрес - это и есть сайт списка («vk.com» в сайте «vk.com»): «входит в vk.com» было бы странно.
  const sameAsSite = (r: Route) => !!r.site_name && r.site_name.toLowerCase() === r.host;

  // Что написать про адрес и какую кнопку дать.
  const view = (r: Route): View => {
    if (r.reason === "local") {
      return { tone: "dim", head: "Напрямую", tail: "адреса домашней сети всегда идут напрямую", action: null };
    }
    if (r.reason === "invalid") return { tone: "faint", head: "Не похоже на адрес сайта", tail: null, sub: "Вставьте адрес сайта, например youtube.com", action: null };
    if (bridgeDown && (r.route === "proxy" || r.route === "off")) {
      return {
        tone: "warn",
        head: "Пока напрямую",
        tail: pause.paused ? "мост на паузе" : "мост остановлен",
        sub: pause.paused ? "Когда мост включится, этот адрес пойдёт через прокси" : "Запустите мост, и этот адрес пойдёт через прокси",
        action: null,
      };
    }
    const off = r.route === "off" || (r.route === "proxy" && offReason !== null);
    if (off) {
      return {
        tone: "warn",
        head: "Пока напрямую",
        tail: "сайты выключены - см. выше",
        sub: r.route === "proxy" || r.route === "off" ? "Когда сайты заработают, этот адрес пойдёт через прокси" : null,
        action: null,
      };
    }
    switch (r.reason) {
      case "listed":
        return { tone: "ok", head: "Через прокси", tail: sameAsSite(r) ? `${r.host} в вашем списке` : `входит в ${r.site_name ?? "сайт из списка"}`, via: true, action: null };
      case "ai":
        return { tone: "ok", head: "Через прокси", tail: "AI-сервисы всегда идут через прокси", via: true, action: null };
      case "all":
        return { tone: "ok", head: "Через прокси", tail: "весь трафик идёт через прокси", via: true, action: null };
      case "disabled":
        return {
          tone: "dim",
          head: "Напрямую",
          tail: "сайт в списке, но выключен",
          action: r.site_id ? { label: r.site_name ? `Включить ${r.site_name}` : "Включить", run: () => onEnable(r.site_id!) } : null,
        };
      default:
        return {
          tone: "dim",
          head: "Напрямую",
          tail: "этого сайта нет в списке",
          action: { label: "В список", run: () => onAdd(r.host) },
        };
    }
  };

  const v = route ? view(route) : null;

  return (
    <div className="surface-card px-3 py-2 transition-colors duration-150 focus-within:border-vb-emerald/60" data-testid="site-route">
      <div className="flex items-center gap-2">
        <Signpost className="h-3.5 w-3.5 shrink-0 text-vb-silver-faint" aria-hidden />
        <input
          type="text"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void run(text);
            if (e.key === "Escape" && text) setText("");
          }}
          aria-label="Куда пойдёт адрес"
          placeholder="Куда пойдёт адрес: вставьте ссылку"
          spellCheck={false}
          autoComplete="off"
          className="min-w-0 flex-1 bg-transparent py-1 font-mono text-[12px] text-vb-fg outline-none placeholder:font-sans placeholder:text-vb-silver-faint"
        />
        <Loader2 className={cn("h-3.5 w-3.5 shrink-0 animate-spin text-vb-silver-dim", !loading && "invisible")} aria-hidden />
        {text && (
          <button
            type="button"
            aria-label="Очистить адрес"
            onClick={() => setText("")}
            className="shrink-0 rounded p-0.5 text-vb-silver-faint transition-[color,transform] duration-150 ease-out hover:text-vb-silver active:scale-90"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        )}
      </div>

      <AnimatePresence initial={false}>
        {hasAnswer && (
          <motion.div
            key="answer"
            initial={reduced ? { opacity: 0 } : { opacity: 0, height: 0 }}
            animate={reduced ? { opacity: 1 } : { opacity: 1, height: "auto" }}
            exit={reduced ? { opacity: 0, transition: { duration: 0.12 } } : { opacity: 0, height: 0, transition: { duration: 0.14, ease: EASE } }}
            transition={{ duration: 0.2, ease: EASE }}
            className="overflow-hidden"
          >
            <div className="mt-2 min-h-16 border-t border-vb-border/60 pt-2" aria-live="polite" data-testid="site-route-answer">
              <motion.div
                  key={answerKey}
                  initial={{ opacity: 0.4 }}
                  animate={{ opacity: 1 }}
                  transition={{ duration: 0.12, ease: EASE }}
                >
                  {pending ? (
                    <p className="flex min-h-7 items-center text-[12px] text-vb-silver-faint">Проверяю…</p>
                  ) : (
                    route &&
                    v && (
                      <>
                        <div className="flex min-h-7 items-center justify-between gap-3">
                          <p className="min-w-0 text-[12px] leading-snug text-vb-silver-dim">
                            <span
                              className={cn(
                                "font-semibold",
                                v.tone === "ok" && "text-vb-emerald",
                                v.tone === "warn" && "text-vb-warn",
                                v.tone === "dim" && "text-vb-fg",
                                v.tone === "faint" && "text-vb-silver",
                              )}
                            >
                              {v.head}
                            </span>{" "}
                            {v.via && via(route)}
                            {v.tail && (
                              <>
                                {v.via && route.proxy ? " " : ""}
                                <span className="text-vb-silver-faint">·</span> {v.tail}
                              </>
                            )}
                          </p>
                          {v.action && (
                            <Button variant="secondary" size="sm" disabled={busy} onClick={v.action.run} className="shrink-0">
                              {v.action.label}
                            </Button>
                          )}
                        </div>
                        {v.sub && <p className="mt-1 text-[11px] text-vb-silver-faint">{v.sub}</p>}
                        {route.host && (byName || route.host !== text.trim().toLowerCase()) && (
                          <p className="mt-1 truncate font-mono text-[11px] text-vb-silver-faint">
                            {byName ? byName + " - " + route.host : route.host}
                          </p>
                        )}
                        {approx && route.reason !== "invalid" && (
                          <p className="mt-1 text-[11px] text-vb-silver-faint">
                            Ответ по вашему списку: режим «весь трафик» тут не учтён
                          </p>
                        )}
                        {partialNote && route.route === "proxy" && !v.sub && (
                          <p className="mt-1 text-[11px] text-vb-warn">{partialNote}</p>
                        )}
                      </>
                    )
                  )}
                </motion.div>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
