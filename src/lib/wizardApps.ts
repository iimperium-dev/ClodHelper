/*
  Мастер и приложения. Claude Desktop - главная программа: если его нет,
  мастер предлагает его поставить. Остальные встроенные (Codex) - только у
  тех, у кого программа уже стоит: без неё строки нет нигде, в мастере тоже.
  Отдельным файлом, а не в StepApps: App.tsx решает про шаг, не загружая сам шаг.
*/
import type { WizardAppId, WizardApps } from "./types";

/** Нужен ли шаг «Приложения»: только когда нет Claude Desktop. */
export function needsAppsStep(apps: WizardApps): boolean {
  return !apps.claude;
}

/** Строки шага: Claude Desktop - всегда, остальные - если уже стоят. */
export function wizardAppIds(apps: WizardApps): WizardAppId[] {
  return (["claude", "codex"] as const).filter((id) => id === "claude" || apps[id]);
}
