import { useSyncExternalStore } from "react";

/*
  Зимнее оформление: тихий снег, кристалл-гравюра, ледяные блики.

  Режим хранится в localStorage (общий у всех окон программы: главное, трей,
  уведомления). «Авто» включает оформление с 10 декабря по 20 января, потом
  оно выключается само - без нового выпуска. Флаг ставится на <html>
  (data-season="winter"), и CSS меняет цвета во всех окнах сразу.
*/

export type WinterMode = "auto" | "on" | "off";

const KEY = "clod.winter";

/** Зимний сезон для режима «Авто»: с 10 декабря по 20 января включительно. */
export function isWinterSeason(d: Date = new Date()): boolean {
  const m = d.getMonth();
  const day = d.getDate();
  return (m === 11 && day >= 10) || (m === 0 && day <= 20);
}

/** Режим, выбранный в этом окне (на случай, если хранилище недоступно). */
let chosen: WinterMode | null = null;

function readMode(): WinterMode {
  if (chosen) return chosen;
  try {
    const v = localStorage.getItem(KEY);
    if (v === "on" || v === "off" || v === "auto") return v;
  } catch {
    // хранилище недоступно - режим по умолчанию
  }
  // Стенд: ?winter / ?nowinter задают режим, пока его не выбрали вручную.
  const p = new URLSearchParams(window.location.search);
  if (p.has("winter")) return "on";
  if (p.has("nowinter")) return "off";
  return "auto";
}

export function winterActive(mode: WinterMode = readMode(), now: Date = new Date()): boolean {
  return mode === "on" || (mode === "auto" && isWinterSeason(now));
}

const listeners = new Set<() => void>();
let mode: WinterMode = "auto";
let active = false;

function apply() {
  mode = readMode();
  active = winterActive(mode);
  const root = document.documentElement;
  if (active) root.dataset.season = "winter";
  else delete root.dataset.season;
  for (const l of listeners) l();
}

let started = false;
/** Поставить флаг на <html> и следить за сменой режима и даты. */
export function startSeason() {
  if (started || typeof document === "undefined") return;
  started = true;
  apply();
  // Режим сменили в другом окне программы (трей, уведомление).
  window.addEventListener("storage", (e) => {
    if (e.key !== KEY) return;
    chosen = null;
    apply();
  });
  // Программа работает неделями: сезон начинается и кончается сам.
  window.setInterval(apply, 60 * 60 * 1000);
}

export function setWinterMode(next: WinterMode) {
  try {
    localStorage.setItem(KEY, next);
  } catch {
    // не сохранилось - действует до перезапуска
  }
  chosen = next;
  apply();
}

function subscribe(cb: () => void) {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

export function useWinterMode(): WinterMode {
  return useSyncExternalStore(subscribe, () => mode);
}

/** Зимнее оформление сейчас включено. */
export function useWinter(): boolean {
  return useSyncExternalStore(subscribe, () => active);
}

