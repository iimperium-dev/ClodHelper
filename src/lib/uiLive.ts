import { useSyncExternalStore } from "react";

/*
  Живо ли окно - для бесконечных анимаций.

  Любая бесконечная анимация (дыхание индикатора, пульс точки) заставляет
  WebView рисовать кадр на каждой частоте монитора. На 144-200 Гц это
  заметная нагрузка на процессор и видеокарту даже на неподвижном экране.
  Поэтому:
  - awake: окно видно и в фокусе. Без этого все CSS-анимации стоят на паузе
    (класс ui-asleep на <html>), а анимации на motion не запускаются.
  - active: awake и с последнего движения мыши, клавиши или прокрутки прошло
    меньше IDLE_MS. Только тогда играют чисто декоративные петли (класс
    ui-idle ставит на паузу элементы с классом deco-loop).
  Индикаторы работы (крутилки загрузки) идут и в простое: их видно, пока
  что-то происходит.
*/

const IDLE_MS = 20_000;

let awake = false;
let active = false;
let lastInput = Date.now();
let idleTimer: number | undefined;
let started = false;
const listeners = new Set<() => void>();

const computeAwake = () => document.visibilityState === "visible" && document.hasFocus();

function apply() {
  const nextAwake = computeAwake();
  const nextActive = nextAwake && Date.now() - lastInput < IDLE_MS;
  if (idleTimer !== undefined) {
    window.clearTimeout(idleTimer);
    idleTimer = undefined;
  }
  if (nextActive) {
    idleTimer = window.setTimeout(apply, IDLE_MS - (Date.now() - lastInput) + 50);
  }
  const root = document.documentElement;
  root.classList.toggle("ui-asleep", !nextAwake);
  root.classList.toggle("ui-idle", !nextActive);
  if (nextAwake === awake && nextActive === active) return;
  awake = nextAwake;
  active = nextActive;
  for (const l of listeners) l();
}

function onInput() {
  const was = active;
  lastInput = Date.now();
  // Частые события (движение мыши) не пересчитываем, пока и так активно.
  if (!was) apply();
}

function start() {
  if (started || typeof document === "undefined") return;
  started = true;
  document.addEventListener("visibilitychange", apply);
  window.addEventListener("focus", () => {
    lastInput = Date.now();
    apply();
  });
  window.addEventListener("blur", apply);
  for (const ev of ["pointermove", "pointerdown", "keydown", "wheel"] as const) {
    window.addEventListener(ev, onInput, { passive: true, capture: true });
  }
  apply();
}

function subscribe(cb: () => void) {
  start();
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}

/** Окно видно и в фокусе. */
export function useUiAwake(): boolean {
  return useSyncExternalStore(subscribe, () => awake, () => false);
}

/** Окно видно, в фокусе, и человек недавно им пользовался. Для декоративных петель. */
export function useUiActive(): boolean {
  return useSyncExternalStore(subscribe, () => active, () => false);
}

/** Запустить слежение сразу при старте, чтобы классы на <html> стояли и без хуков. */
export function startUiLive() {
  start();
}
