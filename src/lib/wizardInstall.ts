/*
  Установка моста в мастере идёт фоном: стартует по «Дальше» на шаге
  прокси, пока человек выбирает, что пустить через прокси. Включение
  выбранного и переход на «Готово» её ждут. Отдельным файлом, а не в шаге:
  App.tsx запускает установку, не загружая сам шаг.
*/
import { useCallback, useEffect, useRef, useState } from "react";
import { shimTest, wizardInstall } from "./api";
import { useStatus } from "./status";
import type { ShimTestResult, WizardInstallResult } from "./types";

export type WizardInstall =
  | { kind: "idle" }
  | { kind: "run" }
  | { kind: "ok"; result: WizardInstallResult }
  | { kind: "err"; error: string };

export interface WizardInstaller {
  state: WizardInstall;
  /** Запустить установку заново. after - что сделать до «готово» (запасные прокси в пул). */
  start: (proxyUrl: string, after?: () => Promise<void>) => void;
  /** Дождаться установки: результат или null (не вышло, ошибка - в state). */
  wait: () => Promise<WizardInstallResult | null>;
  /** Мост поставлен, а проверка через него не прошла: проверить ещё раз. Ответ - новая проверка. */
  retest: () => Promise<ShimTestResult>;
  /** Забыть прошлую установку (мастер открыт заново). */
  reset: () => void;
}

export function useWizardInstall(): WizardInstaller {
  const [state, setState] = useState<WizardInstall>({ kind: "idle" });
  // Каждый запуск - новый номер: ответ прежней установки новый не перебьёт.
  const seq = useRef(0);
  const job = useRef<Promise<WizardInstallResult | null>>(Promise.resolve(null));
  // Установки идут по одной: «Назад» во время установки и снова «Дальше» -
  // новая ждёт конца прежней (обе останавливают и запускают мост).
  const tail = useRef<Promise<unknown>>(Promise.resolve());
  // Итог последней установки: «Проверить снова» меняет в нём только проверку.
  const last = useRef<WizardInstallResult | null>(null);

  const start = useCallback((proxyUrl: string, after?: () => Promise<void>) => {
    const id = ++seq.current;
    last.current = null;
    setState({ kind: "run" });
    const before = tail.current;
    const run = (async () => {
      await before;
      if (seq.current !== id) return null;
      try {
        const result = await wizardInstall(proxyUrl);
        await after?.().catch(() => {});
        if (seq.current === id) {
          last.current = result;
          setState({ kind: "ok", result });
        }
        return result;
      } catch (e) {
        if (seq.current === id) setState({ kind: "err", error: String(e).replace(/^Error:\s*/, "") });
        return null;
      }
    })();
    job.current = run;
    tail.current = run.catch(() => null);
  }, []);

  const wait = useCallback(async () => {
    // Пока ждали, установку могли перезапустить («Повторить»): ждём последнюю.
    for (;;) {
      const now = job.current;
      const r = await now;
      if (now === job.current) return r;
    }
  }, []);

  const retest = useCallback(async () => {
    const id = seq.current;
    const test = await shimTest().catch((e) => ({ ok: false, error: String(e) }) as ShimTestResult);
    if (seq.current === id && last.current) {
      const result = { ...last.current, test };
      last.current = result;
      job.current = Promise.resolve(result);
      setState({ kind: "ok", result });
    }
    return test;
  }, []);

  const reset = useCallback(() => {
    seq.current += 1;
    last.current = null;
    job.current = Promise.resolve(null);
    setState({ kind: "idle" });
  }, []);

  return { state, start, wait, retest, reset };
}

/**
 * Установка закончилась (done - её итог): общий статус окна перечитать целиком.
 * Автозапуск моста, переменные прокси и версии он читает только при открытии
 * окна, а мастер их как раз поставил. Без этого «Обзор» после мастера писал
 * «Мост не запустится сам после перезагрузки», хотя задача уже стоит.
 * Только внутри StatusProvider (шаги мастера).
 */
export function useRefreshWhenInstalled(done: unknown) {
  const { refresh } = useStatus();
  useEffect(() => {
    if (done) void refresh();
  }, [done, refresh]);
}
