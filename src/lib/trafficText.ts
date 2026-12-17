import type { AppTraffic } from "./types";

/** «6 соединений» с правильным склонением. */
export function connections(k: number): string {
  const word =
    k % 10 === 1 && k % 100 !== 11
      ? "соединение"
      : k % 10 >= 2 && k % 10 <= 4 && (k % 100 < 10 || k % 100 >= 20)
        ? "соединения"
        : "соединений";
  return `${k} ${word}`;
}

export interface TrafficText {
  tone: "ok" | "warn" | "muted";
  /** Пусто для «не запущен»: текст подставляет вызывающий. */
  text: string | null;
}

/**
 * Состояние приложения по живым соединениям. В «Приложениях» - «мост» (так называется
 * вещь, которую они настраивают), на «Обзоре» - «прокси» (так её называет человек).
 * known_direct (фото профилей WhatsApp для панелей Windows) сюда не входит: «мимо» - только direct.
 */
export function trafficText(t: AppTraffic | undefined, word: "мост" | "прокси" = "мост"): TrafficText {
  if (!t?.running) return { tone: "muted", text: null };
  const via = word === "мост" ? "мост" : "прокси";
  const past = word === "мост" ? "моста" : "прокси";
  if (t.via_bridge > 0 && t.direct === 0) return { tone: "ok", text: `Через ${via} · ${connections(t.via_bridge)}` };
  if (t.direct > 0 && t.via_bridge === 0) return { tone: "warn", text: `Напрямую, мимо ${past}` };
  if (t.direct > 0) return { tone: "warn", text: `Частично мимо ${past} · напрямую ${t.direct}` };
  return { tone: "muted", text: "Открыт · сейчас без соединений" };
}
