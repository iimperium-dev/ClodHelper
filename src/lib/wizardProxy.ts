/*
  Шаг мастера «Вставьте прокси»: быстрая проверка с понятной причиной и
  запасные прокси из вставленного списка. Здесь - логика без интерфейса.
*/
import { checkProxy, proxiesGet, proxiesSet } from "./api";
import type { ParsedProxy } from "./proxyParse";
import { hostPortOf } from "./shopClaim";
import type { ProxyCheckResult } from "./types";

/** В программе до 5 прокси: основной и до 4 запасных. */
export const POOL_MAX = 5;

export interface QuickCheck {
  result: ProxyCheckResult | null;
  /** Схемы в строке не было, по HTTP прокси не ответил, а по SOCKS5 - да: его адрес. */
  socksUrl?: string;
}

export const toSocks = (url: string) => url.replace(/^http:\/\//i, "socks5://");

/**
 * Стоит ли тихо попробовать SOCKS5: схему не указали, и по HTTP прокси
 * ответил не как HTTP-прокси. Ответил кодом (407 и др.) - это HTTP;
 * закрытый порт и таймаут SOCKS5 не исправит.
 */
function socksWorthTrying(p: ParsedProxy, r: ProxyCheckResult | null): boolean {
  if (p.schemeGiven || !/^http:\/\//i.test(p.url) || !r || r.reachable) return false;
  return r.status_code == null && r.cause !== "auth" && r.cause !== "refused" && r.cause !== "timeout";
}

/** Быстрая проверка: страна и задержка, а не вышло - причина. */
export async function quickCheck(p: ParsedProxy): Promise<QuickCheck> {
  const result = await checkProxy(p.url).catch(() => null);
  if (!socksWorthTrying(p, result)) return { result };
  const socksUrl = toSocks(p.url);
  const socks = await checkProxy(socksUrl).catch(() => null);
  // Ответил по SOCKS5 или отказал в пароле по SOCKS5 - значит, это он.
  if (socks && (socks.reachable || socks.cause === "auth")) return { result: socks, socksUrl };
  return { result };
}

/** Подпись под строкой, когда страну узнать не вышло. warn - знаем, что не так. */
export function quickCheckNote(q: QuickCheck, schemeGiven: boolean): { text: string; warn: boolean } | null {
  const r = q.result;
  if (r?.reachable && r.country_code) return null;
  switch (r?.cause) {
    case "auth":
      return {
        text: q.socksUrl ? "Это SOCKS5-прокси, но он не принял логин или пароль" : "Прокси не принял логин или пароль",
        warn: true,
      };
    case "refused":
      return { text: "Сервер не отвечает - проверьте адрес и порт", warn: true };
    case "timeout":
      return { text: "Прокси не ответил за 10 секунд. Проверьте адрес или попробуйте позже", warn: true };
    case "protocol":
      if (schemeGiven) return { text: "Прокси отвечает по другому протоколу - проверьте, HTTP это или SOCKS5", warn: true };
  }
  // Сервис проверки бывает недоступен или ограничивает запросы.
  return { text: "Быстрая проверка не ответила - не страшно, настоящая будет на следующем шаге", warn: false };
}

/**
 * Запасные из списка: без повторов основного и друг друга. Тот же сервер с
 * тем же логином, но другим протоколом («HTTP: …» и «SOCKS5: …» в одном
 * письме) - не запасной.
 */
export function backupsOf(first: ParsedProxy, rest: ParsedProxy[]): ParsedProxy[] {
  const scheme = (p: ParsedProxy) => p.url.slice(0, p.url.indexOf("://"));
  const out: ParsedProxy[] = [];
  for (const p of rest) {
    const same = (q: ParsedProxy) =>
      hostPortOf(q.url) === hostPortOf(p.url) ||
      (q.host === p.host && q.username === p.username && scheme(q) !== scheme(p));
    if (!same(first) && !out.some(same)) out.push(p);
  }
  return out;
}

/** Адреса запасных для пула: до 4; у основного нашёлся SOCKS5 - у них, без схемы, тоже. */
export function backupUrls(first: ParsedProxy, rest: ParsedProxy[], socks: boolean): string[] {
  return backupsOf(first, rest)
    .slice(0, POOL_MAX - 1)
    .map((p) => (socks && !p.schemeGiven ? toSocks(p.url) : p.url));
}

/** Пул с запасными в конце: без повторов (по адресу и порту), всего до 5. */
export function withBackups(pool: string[], backups: string[]): string[] {
  const out = [...pool];
  for (const url of backups) {
    if (out.length >= POOL_MAX) break;
    if (!out.some((u) => hostPortOf(u) === hostPortOf(url))) out.push(url);
  }
  return out;
}

/**
 * Мастер поставил основной прокси - запасные дописываются в пул (мост
 * перезапускается с новым списком). Пул не прочитался - ничего не трогаем.
 */
export async function addBackups(backups: string[]): Promise<void> {
  if (!backups.length) return;
  const pool = await proxiesGet();
  if (!pool.length) return;
  const next = withBackups(pool, backups);
  if (next.length > pool.length) await proxiesSet(next);
}
