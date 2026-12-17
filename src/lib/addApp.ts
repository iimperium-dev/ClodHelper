/*
  Добавить найденную программу - один путь для строки мастера «Что пустить
  через прокси», «Добавить» в «Есть на компьютере» и поиска «Своя программа»
  (если нашлась встроенная). В список «Приложений» (apps_add_builtin)
  программа попадает, только когда человек довёл подключение до конца:
  - Claude Desktop - сначала политика прокси (окно прав Windows, пароль
    macOS), потом в список; если он открыт - перезапуск через прокси;
  - Telegram - сначала его окно «Добавить прокси» и «Подключить», потом в список;
  - остальные - сразу в список; открытую программу перезапускаем через
    прокси, закрытую Clod Helper откроет через прокси сам.
  Отказ в окне прав или в Telegram - программа остаётся в «Есть на
  компьютере», причина - в её строке. Не вышел только перезапуск - она уже в
  списке, там же «Перезапустить».
*/
import { appsAddBuiltin, appsRelaunch, appsTraffic, telegramSetup, wizardConnectClaude } from "./api";
import { BROWSER_ID, CLAUDE_ID, OPEN_FROM_APP, TELEGRAM_ID, TERMINAL_ID, offerLine } from "./wizardChoices";
import { isLinux } from "./platform";
import type { AppProfileStatus, AppTraffic } from "./types";

export interface AddRun {
  /** Что происходит сейчас - строкой в строке программы. */
  note: (text: string) => void;
  /** Программа открыта (как видели до нажатия; соединения могут не прочитаться). */
  running?: boolean;
  /** Claude Desktop уже настроен: окна прав не будет, только перезапуск. */
  configured?: boolean;
  /** Строка уже в списке: что вернул бэкенд. */
  onChosen?: (list: AppProfileStatus[]) => void;
  mac: boolean;
}

/** Программа открыта сейчас и идёт ли через мост (перечитываем перед действием). */
async function trafficNow(id: string, fallback?: boolean) {
  const t = (await appsTraffic().catch(() => null))?.find((x) => x.id === id);
  if (!t) return { running: !!fallback, through: false };
  return { running: t.running, through: t.running && t.via_bridge > 0 && t.direct === 0 };
}

/** Добавить и подключить. Ответ - итог одной строкой; ошибка - причина. */
export async function addFoundApp(id: string, run: AddRun): Promise<string> {
  // Не «onChosen?.(await ...)»: без onChosen (мастер) вызов с аргументом пропускается целиком.
  const choose = async () => {
    const list = await appsAddBuiltin(id);
    run.onChosen?.(list);
  };
  switch (id) {
    case CLAUDE_ID: {
      // Уже настроен и идёт через прокси (или закрыт) - только в список.
      if (run.configured) {
        const now = await trafficNow(id, run.running);
        if (!now.running || now.through) {
          await choose();
          return now.running ? "Идёт через прокси" : "Откроется через прокси";
        }
      } else if (isLinux) {
        // Linux: без окна прав и без защиты от утечек.
        run.note("Подключаю Claude Desktop");
      } else {
        // Подключение Claude Desktop включает и защиту от утечек - говорим честно.
        run.note(`${run.mac ? "Введите пароль Mac" : "Разрешите в окне Windows"}. Включится и защита от утечек`);
      }
      const r = await wizardConnectClaude();
      if (!r.ok) throw r.error ?? "Claude Desktop не подключился. Подключить можно в «Приложениях»";
      await choose();
      if (!r.running) return "Откроется через прокси";
      run.note("Перезапускаю Claude…");
      await appsRelaunch(CLAUDE_ID);
      return "Перезапущен через прокси";
    }
    case TELEGRAM_ID:
      // Уже идёт через мост (прокси в нём включён раньше) - окно не нужно.
      if (!(await trafficNow(id)).through) {
        run.note("В окне Telegram нажмите «Подключить»");
        await telegramSetup();
      }
      await choose();
      return "Идёт через прокси";
    default: {
      await choose();
      const now = await trafficNow(id, run.running);
      if (!now.running) return OPEN_FROM_APP;
      if (now.through) return "Идёт через прокси";
      run.note("Перезапускаю…");
      await appsRelaunch(id);
      return "Перезапущен через прокси";
    }
  }
}

/** Ошибка в строке - одной строкой: полный текст программы бывает в три строки. */
const ROW_ERROR_MAX = 52;
const ROW_ERROR: Record<string, string> = {
  [CLAUDE_ID]: "Claude Desktop не подключился",
  [TERMINAL_ID]: "Переменные прокси не записались",
  [BROWSER_ID]: "Браузер не подключился",
  [TELEGRAM_ID]: "Telegram не подключился",
};
export function shortRowError(id: string, full: string): string {
  if (id === TELEGRAM_ID && /«Подключить»/.test(full)) return "Нажмите «Подключить» в окне Telegram и «Повторить»";
  if (/не дали разрешения|не ввели|Разрешение не дано|отменён/i.test(full)) return "Разрешение не дано";
  if (/уже есть другой прокси/i.test(full)) return "В системе уже есть другой прокси";
  const t = full.replace(/\.$/, "");
  return t.length <= ROW_ERROR_MAX ? t : (ROW_ERROR[id] ?? "Не включилась");
}

/** Найденная программа уже идёт через мост (её открыли из Clod Helper раньше), но её нет в списке. */
export const FOUND_THROUGH = "Уже через прокси. Добавьте, чтобы видеть статус";

/**
 * Что будет по «Добавить» в «Есть на компьютере» - те же слова, что в
 * строке мастера (wizardChoices.offerLine).
 */
export function addLine(id: string, t: AppTraffic | undefined, o: { mac: boolean; configured?: boolean }): string {
  if (t?.running && t.via_bridge > 0 && t.direct === 0) return FOUND_THROUGH;
  return offerLine(id, { running: !!t?.running, mac: o.mac, configured: o.configured });
}
