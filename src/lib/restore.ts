/*
  «Отключить Clod Helper и вернуть как было» (Rust: src-tauri/src/restore.rs).
  Команда снимает всё, что программа поставила в систему, и отвечает итогом по
  каждой части. Отметка «отключено» живёт в программе: её видят «Настройки» и
  полоса сверху окна, снимает её любой запуск моста (мастер, смена прокси).
  Пока отметка стоит, «Обзор», трей и «Проверка по шагам» не зовут
  «Запустить»: включают снова мастером, он возвращает и терминал, и Claude Desktop.
*/
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type RestorePart =
  | "claude_policy"
  | "leak_guard"
  | "browsers"
  | "store_apps"
  | "killswitch"
  | "system_pac"
  | "env"
  | "autostart"
  | "bridge"
  | "task";

export interface RestoreStep {
  part: RestorePart;
  /** done - снято, failed - осталось, kept - не трогали (не снялось то, что требует прав). */
  state: "done" | "failed" | "kept";
  error: string | null;
}

export interface RestoreReport {
  /** Только то, что было включено. */
  steps: RestoreStep[];
  /** Отказ в окне разрешения: ничего не изменено. */
  cancelled: boolean;
  /** Отключено: мост сам больше не поднимается. */
  off: boolean;
  claude_running: boolean;
  /** В Telegram мог остаться прокси моста. */
  telegram: boolean;
  /** Есть ярлыки «<приложение> (proxy)»: без программы они не работают. */
  shortcuts: boolean;
  error: string | null;
}

export interface RestoreState {
  off: boolean;
  /** Когда отключили (мс эпохи). */
  since: number | null;
  /** Что снято (за все запуски). */
  removed: RestorePart[];
  /** Что осталось включённым после последнего запуска. */
  left: RestorePart[];
  /** Есть ярлыки «<приложение> (proxy)». */
  shortcuts: boolean;
}

const NOT_OFF: RestoreState = { off: false, since: null, removed: [], left: [], shortcuts: false };

/** Части, которые снимаются с правами администратора, одним окном. */
export const ADMIN_PARTS: RestorePart[] = ["claude_policy", "leak_guard", "browsers", "store_apps", "killswitch"];

export function restoreRun(): Promise<RestoreReport> {
  return invoke<RestoreReport>("restore_run");
}

/** Событие окна: «Включить снова» - открыть мастер с сохранённым прокси («Отмена» на шаге прокси - назад, ничего не меняя). */
export const REWIZARD_EVENT = "clod:rewizard";

export function openRewizard() {
  window.dispatchEvent(new CustomEvent(REWIZARD_EVENT));
}

/*
  Полоса «отключён, но не всё снято» ведёт в «Настройки» к этому разделу.
  Раздел мог ещё не открыться - просьба ждёт его в переменной.
*/
export const SHOW_EVENT = "clod:restore-show";
let showAsked = false;

export function askShowRestore() {
  showAsked = true;
  window.dispatchEvent(new CustomEvent(SHOW_EVENT));
}

/** Просили показать раздел (просьба остаётся, пока её не заберут)? */
export function wantsShowRestore(): boolean {
  return showAsked;
}

/** Забрать просьбу: показ сделан. */
export function takeShowRestore(): boolean {
  const asked = showAsked;
  showAsked = false;
  return asked;
}

// Общее состояние для полосы сверху и «Настроек»: один запрос и одна подписка.
let current: RestoreState | null = null;
const subs = new Set<(s: RestoreState) => void>();
let started = false;

function publish(s: RestoreState) {
  // Старый ответ без списков - как пустые.
  const full = { ...NOT_OFF, ...s, removed: s.removed ?? [], left: s.left ?? [] };
  current = full;
  for (const f of subs) f(full);
}

function fetchState() {
  // В программе без этой команды отметки нет.
  return invoke<RestoreState>("restore_state").then(publish, () => {
    if (!current) publish(NOT_OFF);
  });
}

/** Отметка прямо сейчас («Проверка по шагам»). Не узнали - считаем, что не отключена. */
export function restoreStateNow(): Promise<RestoreState> {
  return invoke<RestoreState>("restore_state").then(
    (s) => ({ ...NOT_OFF, ...s, removed: s.removed ?? [], left: s.left ?? [] }),
    () => NOT_OFF,
  );
}

/** Отключение закончилось - перечитать отметку, не дожидаясь события. */
export function refreshRestoreState() {
  return fetchState();
}

function start() {
  if (started) return;
  started = true;
  void fetchState();
  void listen<RestoreState>("restore:changed", (e) => publish(e.payload)).catch(() => {});
}

/**
  Отключена и мост стоит: показываем спокойно («Clod Helper отключён», серая
  точка), а не аварию «Мост остановлен» с красной. status - из useStatus
  (null - ещё не знаем; тогда и не отключена).
*/
export function useSwitchedOffIdle(status: { running: boolean } | null): boolean {
  const state = useSwitchedOff();
  return state?.off === true && status !== null && !status.running;
}

/** Отключён ли Clod Helper кнопкой «Вернуть как было» (null - ещё не знаем). */
export function useSwitchedOff(): RestoreState | null {
  const [state, setState] = useState<RestoreState | null>(current);
  useEffect(() => {
    subs.add(setState);
    start();
    if (current) setState(current);
    return () => {
      subs.delete(setState);
    };
  }, []);
  return state;
}
