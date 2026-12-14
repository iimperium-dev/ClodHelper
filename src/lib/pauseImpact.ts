import { useEffect, useState } from "react";
import { claudeProxyStatus, leakGuardStatus } from "./api";
import type { LeakGuardStatus } from "./types";

/*
  Что перестаёт работать, пока мост стоит (пауза или остановка). Пауза снимает
  только переменные прокси, и остальные программы идут напрямую. Но Claude
  Desktop держит фиксированный прокси моста (политика), а защита от утечек
  закрывает прямой выход к Claude и Telegram, даже через VPN. Без моста у них
  связи нет, и обещать им «напрямую» нельзя.
*/

/**
 * Кто без моста остаётся без связи: «Claude» или «Claude Desktop», «Telegram».
 * null - не узнали (команды упали): подписи прежние, без догадок.
 * undefined - ещё спрашиваем: подпись лучше подождать, чем показать и сменить.
 */
export type CutOff = string[] | null | undefined;

export function cutOffWithoutBridge(policyConfigured: boolean, guard: LeakGuardStatus | null): string[] {
  const guarded = (service: string) => !!guard?.enabled && guard.services.split(",").includes(service);
  const out: string[] = [];
  // Защита закрывает Claude целиком (и терминал, и браузер), политика - только Claude Desktop.
  if (guarded("claude")) out.push("Claude");
  else if (policyConfigured) out.push("Claude Desktop");
  // Telegram защиту получает только после того, как пошёл через мост.
  if (guarded("telegram")) out.push("Telegram");
  return out;
}

const names = (cut: string[]) => cut.join(" и ");
/** Неразрывный пробел: «без связи» не разрывается переносом. */
const NBSP = "\u00a0";

/** Подпись в меню паузы: что будет, до того как человек выбрал. */
export function pauseMenuNote(cut: CutOff): string {
  if (cut === undefined) return NBSP;
  if (!cut?.length) return "Приложения пойдут напрямую, без прокси";
  const tail = cut.length > 1 ? "работать не будут - они настроены" : "работать не будет - он настроен";
  return `${names(cut)} на паузе ${tail} только через мост. Остальное пойдёт напрямую`;
}

/**
 * Строка под «Мост на паузе» и «Мост остановлен» на «Обзоре», одной строкой:
 * что остальное идёт напрямую, человек уже прочитал в меню паузы.
 * overdue - пауза кончилась, а мост не поднялся.
 */
export function bridgeStoppedNote(cut: CutOff, overdue = false): string {
  // Ещё спрашиваем: пустая строка той же высоты, без смены текста на глазах.
  if (cut === undefined) return NBSP;
  if (!cut?.length) return overdue ? "Приложения идут без прокси - запустите мост" : "Приложения идут напрямую";
  return overdue ? `${names(cut)} без связи - запустите мост` : `${names(cut)} без связи`;
}

/** Трей: подпись под «Мост остановлен». null - у трея своя подпись. */
export function bridgeStoppedShort(cut: CutOff): string | null {
  if (cut === undefined) return NBSP;
  return cut?.length ? `${names(cut)} без${NBSP}связи` : null;
}

/** Вопрос в трее перед остановкой моста. */
export function stopBridgeQuestion(cut: CutOff): string {
  // Ещё спрашиваем: сам вопрос, подробности допишутся.
  if (cut === undefined) return "Остановить мост?";
  if (!cut?.length) return "Остановить мост? Claude и другие приложения останутся без прокси.";
  return `Остановить мост? ${names(cut)} ${cut.length > 1 ? "останутся" : "останется"} без связи, остальное пойдёт напрямую.`;
}

/** «Проверка по шагам», шаг «Мост на паузе»: почему Claude не открывается. */
export function pauseStepNote(cut: CutOff): string {
  const claude = cut?.find((n) => n.startsWith("Claude"));
  if (!claude) return "Вы поставили мост на паузу, поэтому Claude идёт без прокси.";
  return `Вы поставили мост на паузу, а ${claude} настроен только через мост, поэтому сейчас он без связи.`;
}

/** Ответы держим недолго: настройки меняются редко, а окна спрашивают часто. */
const FRESH_MS = 15_000;
let cached: { at: number; cut: string[] | null } | null = null;
let inflight: Promise<string[] | null> | null = null;

/** Узнать по уже существующим статусам: политика Claude и защита от утечек. */
export function loadCutOff(): Promise<string[] | null> {
  if (cached && Date.now() - cached.at < FRESH_MS) return Promise.resolve(cached.cut);
  if (!inflight) {
    inflight = Promise.all([claudeProxyStatus().catch(() => null), leakGuardStatus().catch(() => null)])
      .then(([claude, guard]) => {
        const cut = !claude && !guard ? null : cutOffWithoutBridge(claude?.policy.configured ?? false, guard);
        cached = { at: Date.now(), cut };
        return cut;
      })
      .finally(() => {
        inflight = null;
      });
  }
  return inflight;
}

const same = (a: CutOff, b: CutOff) => (Array.isArray(a) && Array.isArray(b) ? a.join() === b.join() : a === b);

/**
 * Кто останется без связи без моста - для подписей паузы. Спрашивает, только
 * пока active: мост стоит или человек тянется к паузе (наведение, фокус,
 * открытое меню). Статус защиты проверяет соединение с Claude вживую, гонять
 * его при каждом показе окна незачем. Пока active, перечитывает и при
 * возврате фокуса в окно (человек мог подключить Telegram в другом окне).
 */
export function useCutOff(active: boolean): CutOff {
  const [cut, setCut] = useState<CutOff>(() => (cached ? cached.cut : undefined));
  useEffect(() => {
    if (!active) return;
    let alive = true;
    const load = () =>
      void loadCutOff().then((c) => {
        if (alive) setCut((old) => (same(old, c) ? old : c));
      });
    load();
    window.addEventListener("focus", load);
    return () => {
      alive = false;
      window.removeEventListener("focus", load);
    };
  }, [active]);
  return cut;
}
