import { useLayoutEffect, useMemo, type RefObject } from "react";
import { useReducedMotion } from "framer-motion";
import { easeExit, easeQuint } from "./motion";
import { useStatus } from "./status";
import { useRouteSnap } from "./vpnRoute";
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
    () => ({ fb: snap.fb, fbState: snap.state, offerOff: snap.offerOff, route, running, proxies }),
    [snap, route, running, proxies],
  );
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
