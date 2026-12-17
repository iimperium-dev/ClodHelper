/*
  Шаг мастера «Вставьте прокси»: быстрая проверка с понятной причиной и
  запасные прокси из вставленного списка. Здесь - логика без интерфейса.
*/
import { invoke } from "@tauri-apps/api/core";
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
  /** SOCKS5 пробовали, и он тоже не ответил. */
  socksTried?: boolean;
}

/** Ждать быструю проверку по «Дальше» не дольше: HTTP и SOCKS5 по 10 с - это край. */
export const QUICK_CHECK_WAIT_MS = 12_000;

/**
 * Проверка ещё идёт, а человек уже нажал «Дальше»: ждём её, но не дольше
 * QUICK_CHECK_WAIT_MS. Не дождались - null.
 */
export function waitQuickCheck(q: Promise<QuickCheck>, ms = QUICK_CHECK_WAIT_MS): Promise<QuickCheck | null> {
  return Promise.race([q, new Promise<null>((r) => window.setTimeout(() => r(null), ms))]);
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
  return { result, socksTried: true };
}

/** Итог быстрой проверки для шага «Вставьте прокси». */
export type QuickVerdict =
  /** Прокси ответил: страна и задержка, если узнали. */
  | { kind: "ok"; result: ProxyCheckResult }
  /** Знаем, что не так: одна причина и один совет. */
  | { kind: "fail"; reason: string; hint: string }
  /** Сервис проверки не ответил - сам прокси, может быть, в порядке. */
  | { kind: "unknown"; text: string };

/** Проверка не сказала ничего определённого: не пугаем, настоящая проверка будет при настройке. */
export const QUICK_UNKNOWN = "Быстрая проверка не ответила - не страшно, настоящая будет при настройке";

/** Причина и совет по ответу быстрой проверки. */
export function quickVerdict(q: QuickCheck, schemeGiven: boolean): QuickVerdict {
  const r = q.result;
  if (r?.reachable) return { kind: "ok", result: r };
  const fail = (reason: string, hint: string): QuickVerdict => ({ kind: "fail", reason, hint });
  switch (r?.cause) {
    case "auth":
      return fail(
        q.socksUrl ? "Это SOCKS5-прокси, но он не принял логин или пароль" : "Прокси не принял логин или пароль",
        "Сверьте их со строкой от продавца",
      );
    case "refused":
      return fail("Сервер не отвечает", "Проверьте адрес и порт");
    case "denied":
      return fail("Прокси отказал в доступе", "Проверьте оплату и список разрешённых IP");
    case "timeout":
      return fail("Прокси не ответил за 10 секунд", "Проверьте адрес или попробуйте позже");
    case "protocol":
      if (schemeGiven) return fail("Прокси отвечает по другому протоколу", "Проверьте, HTTP это или SOCKS5");
      // Пробовали и HTTP, и SOCKS5 - настоящая проверка тоже не пройдёт.
      if (q.socksTried) return fail("На этом порту не отвечает ни HTTP-, ни SOCKS5-прокси", "Проверьте порт");
  }
  // Сервис проверки бывает недоступен или ограничивает запросы.
  return { kind: "unknown", text: QUICK_UNKNOWN };
}

/**
 * Запасные из списка: без повторов основного и друг друга. Тот же сервер с
 * тем же логином, но другим протоколом («HTTP: …» и «SOCKS5: …» в одном
 * письме) - не запасной. Без логина или пароля в пул не берём: программа
 * отклонит весь список (то же правило, что в proxy::parse). Сомнительный
 * разбор - тоже нет: его некому проверить.
 */
export function backupsOf(first: ParsedProxy, rest: ParsedProxy[]): ParsedProxy[] {
  const scheme = (p: ParsedProxy) => p.url.slice(0, p.url.indexOf("://"));
  const out: ParsedProxy[] = [];
  for (const p of rest) {
    if (!p.username || !p.password || p.confidence !== "high") continue;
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
 * Не вышло - запись в журнал интерфейса: мастер из-за этого не встаёт.
 *
 * prev - что дописал прошлый проход мастера (до «Другой прокси»): чего нет в
 * новом списке, уходит из пула. Основной ([0]) не трогаем никогда. Ответ -
 * запасные мастера в пуле после записи: их передать следующему проходу.
 */
export async function addBackups(backups: string[], prev: string[] = []): Promise<string[]> {
  if (!backups.length && !prev.length) return [];
  const same = (a: string) => (b: string) => hostPortOf(a) === hostPortOf(b);
  try {
    const pool = await proxiesGet();
    if (!pool.length) return prev;
    const base = pool.filter((u, i) => i === 0 || !prev.some(same(u)) || backups.some(same(u)));
    const next = withBackups(base, backups);
    if (next.length !== pool.length || next.some((u, i) => u !== pool[i])) await proxiesSet(next);
    return next.filter((u, i) => i > 0 && backups.some(same(u)) && (prev.some(same(u)) || !pool.some(same(u))));
  } catch (e) {
    void invoke("ui_log", { level: "warn", message: `мастер: запасные прокси не добавились: ${String(e)}` }).catch(() => {});
    return prev;
  }
}
