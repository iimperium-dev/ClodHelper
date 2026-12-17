import type { SiteRoute } from "./types";

interface ListedSite {
  id: string;
  name: string;
  domains: string[];
  enabled: boolean;
}

/** Встроенные AI-сервисы моста (bridge: DEFAULT_PROXY_DOMAINS): идут через прокси всегда. */
const AI_DOMAINS = [
  "anthropic.com", "claude.ai", "claude.com", "openai.com", "chatgpt.com", "oaistatic.com", "oaiusercontent.com",
  "generativelanguage.googleapis.com", "ai.google.dev", "x.ai", "mistral.ai", "openrouter.ai", "perplexity.ai",
  "githubcopilot.com", "cursor.sh", "cursor.com", "grok.com", "accounts.spacexsi.com",
  "windsurf.com", "codeium.com", "codeiumdata.com", "devin.ai",
  "cloudcode-pa.googleapis.com", "daily-cloudcode-pa.googleapis.com", "aicode.googleapis.com",
];

/** Адрес домашней сети или этого компьютера: всегда напрямую, прокси тут не при чём. */
export function isLocalInput(input: string): boolean {
  const t = input.trim().toLowerCase().replace(/^[a-z][a-z0-9+.-]*:\/\//, "").split(/[/?#]/)[0].replace(/^.*@/, "").replace(/:\d+$/, "");
  if (t === "localhost" || t.endsWith(".localhost") || t.endsWith(".local")) return true;
  const m = /^(\d{1,3})\.(\d{1,3})\.\d{1,3}\.\d{1,3}$/.exec(t);
  if (!m) return false;
  const a = Number(m[1]);
  const b = Number(m[2]);
  return a === 10 || a === 127 || a === 0 || (a === 192 && b === 168) || (a === 172 && b >= 16 && b <= 31) || (a === 169 && b === 254);
}

/** Хост из ссылки или адреса: без схемы, пути, порта и www; не адрес - null. */
export function hostOfInput(input: string): string | null {
  let t = input.trim().toLowerCase().replace(/^[a-z][a-z0-9+.-]*:\/\//, "");
  t = t.split(/[/?#]/)[0].replace(/^.*@/, "").replace(/:\d+$/, "").replace(/^www\./, "");
  return /^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,}$/.test(t) || /^\d{1,3}(\.\d{1,3}){3}$/.test(t) ? t : null;
}

/**
 * Ответ «куда пойдёт адрес» по списку сайтов окна, когда мост на команду не ответил
 * (в программе её ещё нет). Приблизительный: режим «весь трафик» и конкретный прокси
 * здесь неизвестны.
 */
export function routeFromList(input: string, sites: ListedSite[]): SiteRoute {
  const host = hostOfInput(input);
  if (!host) return { host: "", route: "direct", reason: "invalid" };
  const covers = (d: string) => host === d || host.endsWith(`.${d}`);
  const hits = sites.filter((s) => s.domains.some(covers));
  const on = hits.find((s) => s.enabled);
  if (on) return { host, route: "proxy", reason: "listed", site_id: on.id, site_name: on.name };
  if (AI_DOMAINS.some(covers)) return { host, route: "proxy", reason: "ai" };
  if (hits[0]) return { host, route: "direct", reason: "disabled", site_id: hits[0].id, site_name: hits[0].name };
  return { host, route: "direct", reason: "not_listed" };
}
