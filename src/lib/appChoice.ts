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

/** Путь для сравнения: регистр и хвостовые слэши не важны. */
const norm = (p: string | null | undefined) => (p ?? "").replace(/[\\/]+$/, "").toLowerCase();

/**
 * «Есть на компьютере»: встроенные программы, которые стоят, но не выбраны.
 * Если человек уже добавил ту же программу своей строкой - её не предлагаем.
 */
export function foundApps(apps: AppProfileStatus[]): AppProfileStatus[] {
  const taken = new Set(apps.filter(isChosen).map((a) => norm(a.location)).filter(Boolean));
  return apps.filter((a) => a.builtin && a.hidden && a.installed && !taken.has(norm(a.location)));
}
