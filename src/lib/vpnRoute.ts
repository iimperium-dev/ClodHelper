import { useSyncExternalStore } from "react";
import { vpnFallbackGet, vpnFallbackHappForget, vpnFallbackSet } from "./api";
import type { VpnFallback } from "./types";
import { ROUTE_TEXT } from "./vpnRouteUi";

/*
  Запасной путь к прокси: настройка и то, что программа знает о VPN
  (vpn_fallback_get / vpn_fallback_set, событие "vpn-fallback"). Как мост идёт
  к каждому прокси сейчас, приходит с его обычным статусом (status.tsx, route):
  своего опроса здесь нет. Окно спрашивает настройку при запуске и когда
  что-то вокруг сменилось (RouteWatch).

  Тумблер двигается сразу; команды идут по одной, побеждает последнее нажатие.
  Не сохранилось - тумблер возвращается, под ним фраза.
*/

export interface RouteSnap {
  /** Что показываем; enabled - как стоит тумблер (сразу после нажатия). */
  fb: VpnFallback | null;
  /** loading - ещё не знаем; none - команды нет или она не отвечает (старая
      программа): функции нет нигде; ready - ответ есть. */
  state: "loading" | "ready" | "none";
  /** Не получилось сохранить. */
  error: string | null;
  /** Хост прокси, у которого подсказку «Есть запасной путь» скрыли. */
  offerOff: string | null;
  /** Мост с запасным путём уже отвечал, пока программа запущена: если он на
      миг не ответит (занят, перезапускается), раздел в «Настройках» не пропадёт. */
  seen: boolean;
  /** Нажали «Убрал» (правило Happ): мост забывает прошлые неудачи через VPN.
      Пока он не попробовал заново, «тоже не отвечает» и догадку про Happ не
      показываем. at - когда нажали; fails - счётчик неудач через туннель,
      каким его увидели после нажатия (null - ещё не видели). */
  happHold: HappHold | null;
}

export interface HappHold {
  at: number;
  fails: number | null;
}

const GET_MS = 12_000;
const SET_MS = 15_000;
const RETRY_MS = 5000;
const RETRIES = 2;
const OFFER_KEY = "clod.vpn-offer-off";
/** «Убрал» помним для всех окон (трей тоже) не дольше этого. */
export const HAPP_HOLD_MS = 2 * 60_000;
const HOLD_KEY = "clod.vpn-happ-hold";

const within = <T,>(p: Promise<T>, ms: number) =>
  new Promise<T>((ok, fail) => {
    const t = window.setTimeout(() => fail(new Error("timeout")), ms);
    p.then(
      (v) => (window.clearTimeout(t), ok(v)),
      (e) => (window.clearTimeout(t), fail(e)),
    );
  });

function storedOffer(): string | null {
  try {
    return localStorage.getItem(OFFER_KEY);
  } catch {
    return null;
  }
}

function storedHold(): HappHold | null {
  try {
    const v = JSON.parse(localStorage.getItem(HOLD_KEY) ?? "null") as HappHold | null;
    return v && typeof v.at === "number" && Date.now() - v.at < HAPP_HOLD_MS ? v : null;
  } catch {
    return null;
  }
}

let snap: RouteSnap = { fb: null, state: "loading", error: null, offerOff: storedOffer(), seen: false, happHold: storedHold() };
/** Последнее, что подтвердила программа: сюда возвращаемся, если сохранить не вышло. */
let real: VpnFallback | null = null;
let seq = 0;
let queued = 0;
let gen = 0;
let tail: Promise<void> = Promise.resolve();
let loading = false;
let again = false;
let retries = 0;
const listeners = new Set<() => void>();

function publish(next: Partial<RouteSnap>) {
  snap = { ...snap, ...next };
  listeners.forEach((l) => l());
}
const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => void listeners.delete(l);
};

/** Ответ похож на VpnFallback (стенд без команды отвечает null). */
export const isFallback = (r: unknown): r is VpnFallback => !!r && typeof r === "object" && "enabled" in r && "supported" in r;

function confirm(r: VpnFallback) {
  real = r;
  const seen = snap.seen || (r.platform && r.supported);
  if (JSON.stringify(r) !== JSON.stringify(snap.fb) || snap.state !== "ready" || seen !== snap.seen) publish({ fb: r, state: "ready", seen });
}

/** Прочитать настройку. Незавершённое сохранение ответ не затирает. */
export async function loadRoute() {
  if (loading) {
    again = true;
    return;
  }
  loading = true;
  const g = gen;
  try {
    const r = await within(vpnFallbackGet(), GET_MS);
    retries = 0;
    if (!isFallback(r)) {
      if (!snap.fb) publish({ state: "none" });
    } else if (g === gen && queued === 0) confirm(r);
  } catch {
    if (!snap.fb) publish({ state: "none" });
    if (retries++ < RETRIES) window.setTimeout(() => !document.hidden && void loadRoute(), RETRY_MS);
  } finally {
    loading = false;
    if (again) {
      again = false;
      void loadRoute();
    }
  }
}

/** Claude перевели на другой прокси, перенесли настройки: перечитать. */
export const reloadRoute = () => void loadRoute();

/** Настройку сменили: мы сами или другое окно (событие "vpn-fallback"). */
export function routeChanged(r: VpnFallback) {
  if (queued > 0 || !isFallback(r)) return;
  gen++;
  // Сохранение шло дольше, чем ждали, и всё же вышло.
  clearRouteError();
  confirm(r);
}

/** Тумблер: двигается сразу, побеждает последнее нажатие, команды идут по одной. */
export function setRouteEnabled(enabled: boolean) {
  const cur = snap.fb;
  if (!cur) return;
  const mine = ++seq;
  gen++;
  publish({ fb: { ...cur, enabled }, error: null });
  queued++;
  tail = tail
    .then(async () => {
      if (mine !== seq) return; // позднее нажатие отправит своё
      try {
        const r = await within(vpnFallbackSet(enabled), SET_MS);
        if (isFallback(r)) real = r;
        if (mine === seq) publish({ fb: real ?? { ...cur, enabled }, state: "ready" });
      } catch {
        if (mine === seq) publish({ fb: real, error: ROUTE_TEXT.saveError });
      }
    })
    .finally(() => void queued--);
}

export const clearRouteError = () => void (snap.error !== null && publish({ error: null }));

/** «Убрал» в окне про исключения Happ: забыть правило, мост снова пробует через Happ. */
export async function happForget(): Promise<void> {
  const r = await within(vpnFallbackHappForget(), SET_MS);
  gen++;
  setHappHold({ at: Date.now(), fails: null });
  if (isFallback(r)) confirm(r);
}

/** «Убрал» помним во всех окнах: другое окно слышит это через storage. */
function setHappHold(h: HappHold | null) {
  if (JSON.stringify(h) === JSON.stringify(snap.happHold)) return;
  publish({ happHold: h });
  try {
    if (h) localStorage.setItem(HOLD_KEY, JSON.stringify(h));
    else localStorage.removeItem(HOLD_KEY);
  } catch {
    /* только это окно */
  }
}

/** После «Убрал» мост попробовал заново (через VPN не вышло снова или
    вышло) или прошло HAPP_HOLD_MS: показываем как есть. */
export const releaseHappHold = () => setHappHold(null);

/** Первый взгляд на счётчик неудач через туннель после «Убрал». */
export function happHoldSeen(fails: number) {
  const h = snap.happHold;
  if (h && h.fails === null) setHappHold({ ...h, fails });
}

if (typeof window !== "undefined") {
  window.addEventListener("storage", (e) => {
    if (e.key === HOLD_KEY && JSON.stringify(storedHold()) !== JSON.stringify(snap.happHold)) publish({ happHold: storedHold() });
  });
}

/** Подсказку скрыли (хост) или прокси заработал (null): после нового обрыва покажем снова. */
export function setOfferOff(host: string | null) {
  if (snap.offerOff === host) return;
  publish({ offerOff: host });
  try {
    if (host) localStorage.setItem(OFFER_KEY, host);
    else localStorage.removeItem(OFFER_KEY);
  } catch {
    /* запомним хотя бы до перезапуска */
  }
}

/** Снимок сейчас, без подписки («Проверка по шагам»: свежий ответ не успел). */
export const routeSnapNow = (): RouteSnap => snap;

/** Снимок настройки; перерисовка - только когда он сменился. */
export function useRouteSnap(): RouteSnap {
  return useSyncExternalStore(subscribe, () => snap);
}

/** «Настройки»: раздел помнит, что открыт, пока программа запущена. */
export const routeFold = { open: false, focus: false };
/** «Настройки» уже на экране: раздел слышит это событие и открывается сам. */
export const ROUTE_OPEN_EVENT = "clod:route-open";
/** Открыть раздел и поставить на него фокус при следующем показе «Настроек». */
export function openRouteNext() {
  routeFold.open = true;
  routeFold.focus = true;
  window.dispatchEvent(new Event(ROUTE_OPEN_EVENT));
}
