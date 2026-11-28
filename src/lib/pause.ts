/** Сколько ждём после назначенного времени, прежде чем сказать «не включился сам». */
export const PAUSE_GRACE_MS = 20_000;

/** Сколько осталось до включения моста, словами («3 мин», «1 ч 5 мин»). */
export function pauseLeftText(resumeAt: number, now = Date.now()): string {
  const min = Math.max(Math.ceil((resumeAt - now) / 60_000), 1);
  if (min < 60) return `${min} мин`;
  const h = Math.floor(min / 60);
  const m = min % 60;
  return m ? `${h} ч ${m} мин` : `${h} ч`;
}

/** Время паузы вышло, а мост так и не поднялся. */
export function pauseOverdue(resumeAt: number, now = Date.now()): boolean {
  return now - resumeAt > PAUSE_GRACE_MS;
}

/**
 * Фраза про время включения целиком - одна на шапку «Обзора», «Проверку по шагам»
 * и боковую панель. short - для узкой панели: строчными, без «сам».
 */
export function pauseResumePhrase(resumeAt: number, now = Date.now(), short = false): string {
  if (pauseOverdue(resumeAt, now)) return short ? "не включился сам" : "Не включился сам - запустите";
  if (resumeAt - now < 60_000) return short ? "включится скоро" : "Включится сам с минуты на минуту";
  return short ? `включится через ${pauseLeftText(resumeAt, now)}` : `Включится сам через ${pauseLeftText(resumeAt, now)}`;
}

/** Состояние паузы для окна: общее, живёт в StatusProvider. */
export interface PauseInfo {
  /** Мост остановлен намеренно. */
  paused: boolean;
  /** Когда включится сам (мс эпохи); null - без таймера или паузы нет. */
  at: number | null;
  /** Время вышло, а мост не включился. */
  overdue: boolean;
  /** Время, на которое посчитаны подписи (обновляется раз в 15 с). */
  now: number;
}
