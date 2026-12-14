/*
  Шаг мастера «Что пустить через прокси»: какие строки показать и что
  написать в каждой. Здесь - решение без интерфейса (его проверяет тест).

  В списке только то, что есть на компьютере: Claude Desktop, Telegram и
  программы - если стоят; терминал и браузер есть всегда. Что уже идёт через
  прокси - строкой «Уже идёт через прокси», без переключателя. Нельзя
  включить (чужой прокси в системе, свой прокси у Claude Desktop) - одна
  строка почему.
*/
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

/** Программы со своей строкой - в этом порядке, если стоят. */
export const PROGRAM_IDS = ["antigravity", "cursor", "windsurf", "vscode", "codex"] as const;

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

export function buildChoices(f: ChoiceFacts): Choice[] {
  const out: Choice[] = [];
  const app = (id: string) => f.apps?.find((a) => a.id === id && a.installed && !a.hidden);
  const traffic = (id: string) => f.traffic?.find((t) => t.id === id);
  const os = f.mac ? "macOS спросит пароль" : "Windows спросит разрешение";

  const claude = app(CLAUDE_ID);
  if (claude) {
    const policy = f.claude?.policy;
    const running = !!traffic(CLAUDE_ID)?.running;
    out.push(
      policy?.configured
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
              line: running ? `${os}, Claude перезапустится` : os,
            },
    );
  }

  out.push(
    f.env?.present && f.env.points_to_bridge
      ? { id: TERMINAL_ID, name: TERMINAL_NAME, glyph: "terminal", state: "on", line: ALREADY }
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
            line: "Telegram покажет окно прокси - нажмите «Подключить»",
          },
    );
  }

  for (const id of PROGRAM_IDS) {
    const a = app(id);
    if (!a) continue;
    const t = traffic(id);
    const running = !!t?.running;
    const through = running && (t?.via_bridge ?? 0) > 0 && (t?.direct ?? 0) === 0;
    out.push(
      through && a.enabled
        ? { id, name: a.name, location: a.location, state: "on", line: ALREADY }
        : {
            id,
            name: a.name,
            location: a.location,
            state: "offer",
            running,
            line: running ? "Перезапустится через прокси" : "Откроется через прокси из Clod Helper",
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
