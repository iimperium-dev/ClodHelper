import { useEffect, useLayoutEffect, useMemo, type RefObject } from "react";
import { useReducedMotion } from "framer-motion";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { easeExit, easeQuint } from "./motion";
import { useStatus } from "./status";
import { loadRoute, routeChanged, useRouteSnap } from "./vpnRoute";
import type { VpnFallback } from "./types";
import type { RouteWorld } from "./vpnRouteUi";

/*
  Запасной путь к прокси в компонентах: картина целиком (настройка, мост,
  проверки) и общие мелочи окон. Сами решения - в vpnRouteUi.ts.
*/

/** Всё, из чего vpnRouteUi.ts складывает подписи. Меняется, когда меняется
    настройка, путь моста или состояние прокси (не на каждый снимок моста). */
export function useRouteWorld(): RouteWorld {
  const { route, proxies, status } = useStatus();
  const snap = useRouteSnap();
  const running = status ? status.running : null;
  return useMemo(
    () => ({ fb: snap.fb, fbState: snap.state, offerOff: snap.offerOff, seen: snap.seen, route, running, proxies }),
    [snap, route, running, proxies],
  );
}

/** Окно без RouteWatch (трей): настройку читаем при показе окна и когда
    мост сменил путь, смену из другого окна слышим. */
export function useRouteLoad() {
  const { route } = useStatus();
  const key = `${route.bridge}|${route.enabled}|${route.tunnel}|${route.ups.map((u) => u.path + +u.viaFailed).join(",")}`;
  useEffect(() => {
    const t = window.setTimeout(() => void loadRoute(), 400);
    return () => window.clearTimeout(t);
  }, [key]);
  useEffect(() => {
    const un = listen<VpnFallback>("vpn-fallback", (e) => routeChanged(e.payload));
    let focus: Promise<() => void> | null = null;
    try {
      focus = getCurrentWindow().onFocusChanged(({ payload }) => payload && void loadRoute());
    } catch {
      focus = null;
    }
    return () => {
      void un.then((f) => f()).catch(() => {});
      void focus?.then((f) => f()).catch(() => {});
    };
  }, []);
}

type Tween = { duration: number; ease: readonly [number, number, number, number] };

/** Длительности - только из motion.ts; без движения при «уменьшить анимацию». */
export function useRouteEase() {
  const reduce = useReducedMotion();
  const t = easeQuint as Tween;
  return { duration: reduce ? 0 : t.duration, ease: t.ease };
}
export function useRouteExit() {
  const reduce = useReducedMotion();
  const t = easeExit as Tween;
  return { duration: reduce ? 0 : t.duration, ease: t.ease };
}

/** Фокус на область страницы: когда элемент, где он был, исчез. */
export function focusMain() {
  const main = document.querySelector<HTMLElement>("main");
  if (!main) return;
  main.tabIndex = -1;
  main.focus({ preventScroll: true });
}

/** Элемент исчез сам, а фокус был на нём или внутри: не теряем. */
export function useKeepFocus(ref: RefObject<HTMLElement | null>) {
  useLayoutEffect(() => {
    const el = ref.current;
    return () => {
      if (el?.contains(document.activeElement)) {
        window.setTimeout(() => document.activeElement === document.body && focusMain(), 80);
      }
    };
  }, [ref]);
}
