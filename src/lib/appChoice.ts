/*
  Какие программы человек выбрал. Clod Helper сам ничего в «Приложения» не
  добавляет: найденные на компьютере программы ложатся невыбранными (hidden) и
  предлагаются в мастере и в «Есть на компьютере». В список - только то, что
  выбрали там или добавили поиском. Убранная из списка встроенная снова
  только найдена.
*/
import type { AppProfileStatus } from "./types";

/** Выбрана человеком: строка в списке «Приложений», на «Обзоре», в трее. */
export const isChosen = (a: AppProfileStatus) => !a.hidden;

/**
 * Порядок найденных программ - один для мастера и «Есть на компьютере»:
 * Claude Desktop, Telegram, редакторы, Codex. Остальные - следом, как пришли.
 */
export const PROGRAM_ORDER: readonly string[] = [
  "claude-desktop",
  "telegram",
  "antigravity",
  "cursor",
  "windsurf",
  "vscode",
  "codex",
];

const rank = (id: string) => {
  const i = PROGRAM_ORDER.indexOf(id);
  return i < 0 ? PROGRAM_ORDER.length : i;
};

/** Путь для сравнения: регистр и хвостовые слэши не важны. */
export const normPath = (p: string | null | undefined) => (p ?? "").replace(/[\\/]+$/, "").toLowerCase();

/**
 * Та же программа уже выбрана другой строкой: человек когда-то добавил её
 * поиском как свою. Встроенную тогда не предлагаем - второй строки не будет.
 */
export function chosenElsewhere(apps: AppProfileStatus[], a: AppProfileStatus): boolean {
  const loc = normPath(a.location);
  return !!loc && apps.some((x) => x.id !== a.id && isChosen(x) && normPath(x.location) === loc);
}

/** «Есть на компьютере»: встроенные программы, которые стоят, но не выбраны. */
export function foundApps(apps: AppProfileStatus[]): AppProfileStatus[] {
  return apps
    .filter((a) => a.builtin && a.hidden && a.installed && !chosenElsewhere(apps, a))
    .sort((a, b) => rank(a.id) - rank(b.id));
}

/** Найденная (не выбранная) встроенная программа с этим файлом - для поиска «Своя программа». */
export function foundByPath(apps: AppProfileStatus[], path: string): AppProfileStatus | undefined {
  const p = normPath(path);
  return p ? foundApps(apps).find((a) => normPath(a.location) === p) : undefined;
}
