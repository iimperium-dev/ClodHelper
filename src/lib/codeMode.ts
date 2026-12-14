/*
  Режим Claude Code вне приложения: системные переменные прокси (вкл/выкл) и
  режим общего входа моста (только AI / всё). Через него ходят только
  программы, понимающие системный прокси, - остальные приложения он не
  трогает. Выбор - в настройках Claude Desktop и, когда Claude Desktop не в
  списке, строкой внизу «Приложений».
*/
import { bridgeSetRouteMode, clearGlobalProxyEnv, setGlobalProxyEnv } from "./api";
import type { BridgeHealth, GlobalProxyEnv } from "./types";

export type CodeMode = "off" | "ai" | "all";

export const CODE_MODES: { id: CodeMode; title: string; short: string; sub: string }[] = [
  { id: "ai", title: "Через прокси только AI", short: "Только AI", sub: "Claude и другие AI - через прокси; npm, git, загрузки - напрямую, не тратя трафик прокси" },
  { id: "all", title: "Через прокси всё", short: "Всё", sub: "Если что-то не качается из вашей страны (Docker, часть Google Cloud и т.п.)" },
  { id: "off", title: "Выключено", short: "Выключено", sub: "Claude Code в терминале - напрямую, без Clod Helper" },
];

/** Текущий режим; null - ещё не знаем. */
export function codeModeOf(env: GlobalProxyEnv | null, health: BridgeHealth | null): CodeMode | null {
  if (!env) return null;
  if (!(env.present && env.points_to_bridge)) return "off";
  return health?.mode === "all" ? "all" : "ai";
}

/** Что сказать, когда режим включён. */
export const codeModeDone = (m: CodeMode) =>
  m === "off" ? "Выключено - новые окна терминала пойдут напрямую" : "Сохранено - действует в новых окнах терминала";

/** Включить режим. */
export async function applyCodeMode(
  m: CodeMode,
  now: { env: GlobalProxyEnv | null; health: BridgeHealth | null; setEnv: (v: GlobalProxyEnv) => void; refresh: () => Promise<void> },
): Promise<void> {
  if (m === "off") {
    now.setEnv(await clearGlobalProxyEnv());
    return;
  }
  const envOn = !!now.env?.present && !!now.env.points_to_bridge;
  if (!envOn) now.setEnv(await setGlobalProxyEnv());
  if ((now.health?.mode === "all") !== (m === "all")) await bridgeSetRouteMode(m === "all" ? "all" : "smart");
  // Полное обновление статуса может идти секунды - не ждём его.
  void now.refresh();
}
