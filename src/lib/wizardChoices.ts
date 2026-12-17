/*
  Шаг мастера «Что пустить через прокси»: какие строки показать и что
  написать в каждой. Здесь - решение без интерфейса (его проверяет тест).

  В списке только то, что есть на компьютере: Claude Desktop, Telegram и
  программы - если стоят (выбраны они уже или только найдены - сами в
  «Приложения» они не попадают); терминал и браузер есть всегда. Что уже идёт через
  прокси (по живым соединениям, а не по флагу) - строкой «Уже идёт через
  прокси», без переключателя. Нельзя включить (чужой прокси в системе, свои
  переменные прокси, свой прокси у Claude Desktop) - одна строка почему.
*/
import { PROGRAM_ORDER, chosenElsewhere } from "./appChoice";
import { isLinux } from "./platform";
import type {
  AppProfileStatus,
  AppTraffic,
  ClaudeProxyStatus,
  GlobalProxyEnv,
  SitesScope,
  TelegramStatus,
  WizardBrowser,
} from "./types";

/**
 * Что включено до выбора человека. Пусто: мастер включает только то, что
 * выбрали. Чтобы строка была включена сразу, её id добавляется сюда.
 */
export const DEFAULT_ON: readonly string[] = [];

export const CLAUDE_ID = "claude-desktop";
export const TERMINAL_ID = "terminal";
export const TERMINAL_NAME = "Claude Code и терминал";
export const BROWSER_ID = "browser";
export const TELEGRAM_ID = "telegram";

/** Программы со своей строкой - в этом порядке, если стоят (тот же, что в «Есть на компьютере»). */
export const PROGRAM_IDS = PROGRAM_ORDER.filter((id) => id !== CLAUDE_ID && id !== TELEGRAM_ID);

export interface Choice {
  id: string;
  name: string;
  /** Иконка программы (путь для apps_icons); у терминала и браузера - значок. */
  location?: string;
  glyph?: "terminal" | "browser";
  /** offer - включается переключателем, on - уже идёт через прокси, blocked - нельзя (почему - в line). */
  state: "offer" | "on" | "blocked";
  /** Что будет при включении, или почему нельзя. */
  line: string;
  /** Программа открыта: включение её перезапустит. */
  running?: boolean;
  /** Claude Desktop уже настроен, но открыт до настройки: окна прав не будет, только перезапуск. */
  configured?: boolean;
}

export interface ChoiceFacts {
  /** apps_list; null - не прочитался (строк программ нет). */
  apps: AppProfileStatus[] | null;
  traffic: AppTraffic[] | null;
  claude: ClaudeProxyStatus | null;
  env: GlobalProxyEnv | null;
  /** wizard_browser; null - команда не ответила. */
  browser: WizardBrowser | null;
  telegram: TelegramStatus | null;
  mac: boolean;
}

export const ALREADY = "Уже идёт через прокси";
const BROWSER_LATER = "Браузер не подключён. Включить можно в «Сайтах»";
/** Программа закрыта: Clod Helper откроет её через прокси. */
export const OPEN_FROM_APP = "Открывайте из Clod Helper - пойдёт через прокси";
/** Claude Desktop настроен раньше, но открыт до настройки и идёт напрямую. */
const CLAUDE_EARLY = "Открыт до настройки, перезапустится";

/**
 * Что будет при включении найденной программы - одной строкой. Одни слова
 * для строки мастера и «Есть на компьютере» в «Приложениях»; там строка
 * уже, чем в мастере: каждая - не длиннее ширины строки при 600x520.
 * configured - у Claude Desktop политика уже стоит: окна прав не будет.
 */
export function offerLine(id: string, o: { running: boolean; mac: boolean; configured?: boolean }): string {
  if (id === CLAUDE_ID) {
    if (o.configured) return o.running ? CLAUDE_EARLY : "Откроется через прокси";
    // Linux: настройка без прав администратора - окна прав нет.
    if (isLinux) return o.running ? "Перезапустится через прокси" : "Откроется через прокси";
    const ask = o.mac ? "Спросит пароль macOS" : "Спросит разрешение Windows";
    return o.running ? `${ask} и перезапустится` : ask;
  }
  // После «Подключить» в окне Telegram включается защита от утечек - второе окно прав.
  // На Linux защиты от утечек нет - и окна прав тоже.
  if (id === TELEGRAM_ID && isLinux) return "Покажет окно прокси";
  if (id === TELEGRAM_ID) return `Покажет окно прокси и спросит ${o.mac ? "пароль" : "разрешение"}`;
  return o.running ? "Перезапустится через прокси" : OPEN_FROM_APP;
}

/** Идёт через прокси по живым соединениям: открыта, через мост, напрямую - ничего. */
const through = (t: AppTraffic | undefined) => !!t?.running && t.via_bridge > 0 && t.direct === 0;
/** Открыта, а идёт напрямую. */
const direct = (t: AppTraffic | undefined) => !!t?.running && t.direct > 0 && t.via_bridge === 0;

export function buildChoices(f: ChoiceFacts): Choice[] {
  const out: Choice[] = [];
  // Найденная программа (hidden - ещё не выбрана) - тоже строка: выбирают здесь.
  // Уже выбрана своей строкой (добавили поиском) - не предлагаем: вышла бы вторая.
  const app = (id: string) => {
    const a = f.apps?.find((x) => x.id === id && x.installed);
    return a && f.apps && !chosenElsewhere(f.apps, a) ? a : undefined;
  };
  const traffic = (id: string) => f.traffic?.find((t) => t.id === id);
  const line = (id: string, running: boolean, configured?: boolean) => offerLine(id, { running, mac: f.mac, configured });

  const claude = app(CLAUDE_ID);
  if (claude) {
    const policy = f.claude?.policy;
    const t = traffic(CLAUDE_ID);
    const running = !!t?.running;
    out.push(
      policy?.configured && direct(t)
        ? // Настроен, но открыт до настройки и идёт напрямую: нужен только перезапуск.
          {
            id: CLAUDE_ID,
            name: "Claude Desktop",
            location: claude.location,
            state: "offer",
            running: true,
            configured: true,
            line: line(CLAUDE_ID, true, true),
          }
        : policy?.configured
        ? { id: CLAUDE_ID, name: "Claude Desktop", location: claude.location, state: "on", line: ALREADY }
        : policy?.conflict
          ? {
              id: CLAUDE_ID,
              name: "Claude Desktop",
              location: claude.location,
              state: "blocked",
              line: "У Claude Desktop свой прокси, Clod Helper его не трогает",
            }
          : {
              id: CLAUDE_ID,
              name: "Claude Desktop",
              location: claude.location,
              state: "offer",
              running,
              line: line(CLAUDE_ID, running),
            },
    );
  }

  out.push(
    f.env?.present && f.env.points_to_bridge
      ? { id: TERMINAL_ID, name: TERMINAL_NAME, glyph: "terminal", state: "on", line: ALREADY }
      : f.env?.present
        ? // Свои переменные прокси (другая программа или человек сам): не заменяем, как чужой прокси у браузера.
          {
            id: TERMINAL_ID,
            name: TERMINAL_NAME,
            glyph: "terminal",
            state: "blocked",
            line: "В системе свои переменные прокси, Clod Helper их не трогает",
          }
        : {
          id: TERMINAL_ID,
          name: TERMINAL_NAME,
          glyph: "terminal",
          state: "offer",
          line: "Новые окна терминала пойдут через прокси",
        },
  );

  const b = f.browser;
  out.push({
    id: BROWSER_ID,
    name: "Сайты в браузерах",
    glyph: "browser",
    ...(b?.state === "on"
      ? { state: "on", line: "claude.ai и chatgpt.com уже идут через прокси" }
      : b?.state === "offer"
        ? { state: "offer", line: "claude.ai и chatgpt.com пойдут через прокси" }
        : { state: "blocked", line: b?.note ?? BROWSER_LATER }),
  });

  const tg = app(TELEGRAM_ID);
  if (tg) {
    out.push(
      (f.telegram?.via_bridge ?? 0) > 0
        ? { id: TELEGRAM_ID, name: tg.name, location: tg.location, state: "on", line: ALREADY }
        : {
            id: TELEGRAM_ID,
            name: tg.name,
            location: tg.location,
            state: "offer",
            line: line(TELEGRAM_ID, !!traffic(TELEGRAM_ID)?.running),
          },
    );
  }

  for (const id of PROGRAM_IDS) {
    const a = app(id);
    if (!a) continue;
    const t = traffic(id);
    const running = !!t?.running;
    out.push(
      // Уже идёт через мост (открыли из Clod Helper) - включать и перезапускать незачем.
      through(t)
        ? { id, name: a.name, location: a.location, state: "on", line: ALREADY }
        : {
            id,
            name: a.name,
            location: a.location,
            state: "offer",
            running,
            line: line(id, running),
          },
    );
  }
  return out;
}

/** Браузеры для режима «Только в выбранных»: те, что можно включить или уже включены. */
export function scopeChoices(scope: SitesScope | null) {
  if (!scope?.supported) return [];
  return scope.browsers.filter((b) => b.state === "off" || b.state === "pac");
}

/** Выбор человека на шаге: что включить и где - для сайтов в браузерах. */
export interface Picks {
  on: string[];
  /** all - во всех браузерах, selected - только в browsers (домены из «Сайтов»). */
  browserMode: "all" | "selected";
  browsers: string[];
}

export const NO_PICKS: Picks = { on: [...DEFAULT_ON], browserMode: "all", browsers: [] };

/** Что вышло - для «Готово»: включено (в том числе раньше) или не включилось и почему. */
export interface Outcome {
  id: string;
  name: string;
  location?: string;
  glyph?: Choice["glyph"];
  ok: boolean;
  note: string;
}
