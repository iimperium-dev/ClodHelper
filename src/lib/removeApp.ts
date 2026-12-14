import { browserPolicyStatus, leakGuardStatus } from "./api";
import type { StoreRow } from "./types";

/** Приложение и его сервис защиты от прямого соединения (как guard_service_of в Rust). */
const GUARD: Record<string, string> = { telegram: "telegram", "claude-desktop": "claude", codex: "codex" };

/**
  Что ещё снимет «Убрать из списка» (apps_remove): защиту от прямого
  соединения у Telegram, Claude и Codex и «Всегда через мост» у браузера.
  Строка для подтверждения или null, если снимать нечего. Не узнали про
  защиту - предупреждаем на всякий случай. Называем переключатели так же,
  как в настройках приложения, и коротко: строка под вопросом - одна.
*/
export async function removeConsequences(id: string): Promise<string | null> {
  const service = GUARD[id];
  const [guard, policy] = await Promise.all([
    service ? leakGuardStatus().catch(() => null) : Promise.resolve(null),
    browserPolicyStatus(id).catch(() => null),
  ]);
  const notes: string[] = [];
  if (service && (!guard || (guard.enabled && guard.services.split(",").includes(service)))) {
    notes.push("Снимется «Не пускать мимо прокси»");
  }
  if (policy?.configured) notes.push("Снимется «Всегда через мост»");
  return notes.length ? notes.join(". ") : null;
}

/**
  Строка под вопросом «Убрать …?»: что ещё снимется, а если нечего - что
  сама программа никуда не денется (из списка уходит только строка).
  null - сказать нечего (программы на компьютере и так нет).
*/
export async function removeNote(
  id: string,
  installed: boolean,
  store?: StoreRow,
  name?: string,
  running?: boolean,
): Promise<string | null> {
  // Программа из магазина с нашей настройкой Windows: её снимает одно окно
  // прав. Открытая программа держит прежнее соединение до перезапуска.
  if (store?.ours) {
    const restart = running && name ? `. ${name} потом перезапустите` : "";
    return `Windows спросит разрешение, чтобы убрать настройку прокси${restart}`;
  }
  return (await removeConsequences(id)) ?? (installed ? "Программа останется на компьютере" : null);
}
