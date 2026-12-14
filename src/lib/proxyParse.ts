/*
  Умный парсер прокси-строк: принимает любые популярные форматы прокси-шопов
  и раскладывает на хост/порт/логин/пароль. Когда формат неоднозначен
  (например host:port:user:pass vs user:pass:host:port) - возвращает
  confidence:"low" + альтернативу, и UI эскалирует подтверждение.

  Поддерживаемые формы:
    http://user:pass@host:port      (стандарт; также https:// и socks5://)
    user:pass@host:port
    host:port@user:pass
    host:port:user:pass             (частый формат шопов; всё после третьего
                                     двоеточия - пароль)
    user:pass:host:port
    host:port
    "host:port user:pass"           (через пробел/таб)
    поля с подписями                «IP: … Порт: … Логин: … Пароль: …»
                                    (и Хост/Host/Port/Login/User/Password)
    подпись перед строкой           «Прокси: 1.2.3.4:8000:u:p»; «SOCKS5: …»
                                    и «Тип: SOCKS5» - заодно протокол

  Вставили список (каждый прокси строкой) - parseProxyList отдаёт все,
  parseProxyInput - первый, остальные в rest. Поле ввода type=text при
  вставке меняет переводы строк на пробелы, поэтому разбор идёт по словам:
  «1.2.3.4:8000 1.2.3.5:8000» - два прокси, а «1.2.3.4:8000 login:pass» -
  один с логином. «;», «,» и «|» бывают в паролях: по ним слово делится,
  только если иначе не разобрать или так выходит список прокси.
*/

type Scheme = "http" | "https" | "socks5";

export interface ParsedProxy {
  host: string;
  port: number;
  username?: string;
  password?: string;
  /** Нормализованный URL схема://[user:pass@]host:port (без схемы в строке - http). */
  url: string;
  confidence: "high" | "low";
  /** Альтернативная трактовка (для «Поменять местами») при low. */
  alt?: ParsedProxy;
  /** Протокол назван в строке (socks5://, «SOCKS5:», «Тип: HTTP»), а не подставлен по умолчанию. */
  schemeGiven?: boolean;
  /** Вставили список: остальные прокси по порядку (только у первого). */
  rest?: ParsedProxy[];
}

function isPort(s: string): boolean {
  if (!/^\d{1,5}$/.test(s)) return false;
  const n = Number(s);
  return n >= 1 && n <= 65535;
}

function isIPv4(s: string): boolean {
  const m = s.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
  return !!m && m.slice(1).every((o) => Number(o) <= 255);
}

function isHostLike(s: string): boolean {
  return /^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$/i.test(s) && (s.includes(".") || s === "localhost");
}

const isHost = (s: string) => isIPv4(s) || isHostLike(s);

function schemeOf(s: string): Scheme | null {
  const v = s.toLowerCase();
  if (v === "http" || v === "https") return v;
  if (v === "socks" || v === "socks5" || v === "socks5h") return "socks5";
  return null;
}

function buildUrl(scheme: Scheme, host: string, port: number, user?: string, pass?: string): string {
  const auth = user ? `${encodeURIComponent(user)}:${encodeURIComponent(pass ?? "")}@` : "";
  return `${scheme}://${auth}${host}:${port}`;
}

function make(
  host: string,
  port: number,
  user: string | undefined,
  pass: string | undefined,
  confidence: "high" | "low",
): ParsedProxy {
  return {
    host,
    port,
    username: user,
    password: pass,
    url: buildUrl("http", host, port, user, pass),
    confidence,
  };
}

function withScheme(p: ParsedProxy, scheme: Scheme): ParsedProxy {
  return {
    ...p,
    url: buildUrl(scheme, p.host, p.port, p.username, p.password),
    schemeGiven: true,
    alt: p.alt ? withScheme(p.alt, scheme) : undefined,
  };
}

/** Вставили только адрес сервера. */
export const BARE_HOST_HINT =
  "Это только адрес сервера, а нужна строка прокси с портом, логином и паролем. Если сервер новый, откройте clodhelper.com/proxy, вставьте IP там и выполните команду на сервере. Готовую строку прокси страница покажет в конце - её и вставьте сюда.";

/** Ошибка разбора с человеческим объяснением (например, SOCKS-прокси). */
export interface ParseReject {
  error: string;
}

export function isParseReject(r: ParsedProxy | ParsedProxy[] | ParseReject | null): r is ParseReject {
  return !!r && "error" in r;
}

const badScheme = (given: string) => `Протокол ${given}:// не поддерживается - нужен http, https или socks5.`;

/**
 * Разобрать строку прокси. Схема сохраняется: мост (≥1.8) умеет HTTP, HTTPS
 * (TLS до прокси) и SOCKS5; без схемы - http. Вставили список - первый
 * прокси, остальные в rest.
 */
export function parseProxyInput(raw: string): ParsedProxy | ParseReject | null {
  const r = parseProxyList(raw);
  if (!r || isParseReject(r)) return r;
  const [first, ...rest] = r;
  return rest.length ? { ...first, rest } : first;
}

/** Все прокси из вставленного текста по порядку, без повторов. */
export function parseProxyList(raw: string): ParsedProxy[] | ParseReject | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const m = trimmed.match(/^([a-z0-9]+):\/\//i);
  if (m && !schemeOf(m[1])) return { error: badScheme(m[1].toLowerCase()) };
  // Только адрес сервера, без порта и логина: так вставляют IP только что
  // купленного сервера. Прокси на нём ещё нет - его ставит команда со
  // страницы настройки на сайте.
  const bare = trimmed.replace(/^[a-z0-9]+:\/\//i, "").replace(/\/+$/, "");
  if (isIPv4(bare) || (bare.includes(".") && !bare.includes(":") && !bare.includes("@") && isHostLike(bare))) {
    return { error: BARE_HOST_HINT };
  }
  const { proxies, error } = assemble(itemsOf(trimmed));
  const seen = new Set<string>();
  const unique = proxies.filter((p) => !seen.has(p.url) && !!seen.add(p.url));
  if (unique.length) return unique;
  return error ? { error } : null;
}

// ─── Слова → куски прокси ─────────────────────────────────────────

type Kind = "host" | "port" | "user" | "pass" | "scheme";

/** Подписи полей у продавцов (по-русски и по-английски). */
const LABELS: Record<string, Kind> = {
  ip: "host", "ip-адрес": "host", айпи: "host", хост: "host", host: "host", hostname: "host",
  адрес: "host", address: "host", сервер: "host", server: "host",
  порт: "port", port: "port",
  логин: "user", login: "user", user: "user", username: "user", пользователь: "user", пользователя: "user", юзер: "user",
  пароль: "pass", password: "pass", pass: "pass", pwd: "pass",
  тип: "scheme", type: "scheme", протокол: "scheme", protocol: "scheme",
};

type Item =
  | { t: "full"; p: ParsedProxy }
  | { t: "hp"; host: string; port?: number; user?: string; scheme?: Scheme }
  | { t: "cred"; user: string; pass: string }
  | { t: "port"; port: number }
  | { t: "word"; s: string }
  | { t: "label"; kind: Kind; value: string }
  | { t: "scheme"; scheme: Scheme }
  | { t: "bad"; error: string };

function labelOf(tok: string): { kind: Kind; word: string; value: string } | null {
  const m = tok.match(/^([\p{L}-]+)[:=](.*)$/u);
  const kind = m && LABELS[m[1].toLowerCase()];
  // «user:pass@host:port» - не подпись, а прокси с логином user.
  return kind && !/@|:\/\//.test(m[2]) ? { kind, word: m[1], value: m[2] } : null;
}

const CYRILLIC = /[а-яё]/i;

/** Кавычки вокруг строки из письма: открывающая и какие закрывающие к ней. */
const QUOTE_PAIRS: Record<string, string> = { "«": "»", '"': '"', "“": "”“", "„": "“”", "”": "”", "`": "`" };
const QUOTE_CHARS = /[«»"“”„`]/;

/** Снять кавычки, только если они парные с обеих сторон: «"pass"» - pass, а «pass"» - как есть. */
function unquote(s: string): string {
  while (s.length >= 2 && QUOTE_PAIRS[s[0]]?.includes(s[s.length - 1])) s = s.slice(1, -1).trim();
  return s;
}

/** Разделители в списке без пробелов: «a;b», «a,b», «a|b». */
const DELIMS = /[;,|]+/;
const DELIM_EDGE = /^[;,|]|[;,|]$/;
const proxyItem = (it: Item) => it.t === "full" || it.t === "hp";

/**
 * Слово без пробелов. Разделители «;», «,» и «|» бывают и в пароле, поэтому
 * слово сначала разбирается целиком. Делится по ним, только если так
 * выходит список прокси («a;b», «a,» в конце) или целиком не разобралось
 * («1.2.3.4:8000|user|pass»). Строки с @ и схемой не делятся вовсе.
 */
function chunkItems(tok: string): Item[] {
  const whole = classify(tok);
  if (!DELIMS.test(tok)) return whole;
  const solid = whole.every((it) => it.t !== "word");
  if (solid && (tok.includes("@") || tok.includes("://"))) return whole;
  const parts = tok
    .split(DELIMS)
    .map(unquote)
    .filter(Boolean)
    .map((p) => classify(p));
  const items = parts.flat();
  if (solid) {
    const list =
      (parts.length > 1 || DELIM_EDGE.test(tok)) &&
      parts.every((its) => its.length > 0 && its.every((it) => proxyItem(it) || it.t === "cred" || it.t === "scheme"));
    return list ? items : whole;
  }
  return items.some((it) => proxyItem(it) || it.t === "cred") ? items : whole;
}

/** Значение после подписи: «Порт: 8000,» - запятая из перечисления, не данные. */
const labelValue = (v: string) => unquote(v.replace(/[;,|]+$/, ""));

function itemsOf(text: string): Item[] {
  // Вся вставка в кавычках: «"1.2.3.4:8000 user:pass"».
  const inner = unquote(text);
  const body = QUOTE_CHARS.test(inner) ? text : inner;
  const toks = body.split(/\s+/).map(unquote).filter(Boolean);
  // «Login:abc» без пробела - подпись, только если подписей в тексте
  // хотя бы две разных (иначе это может быть логин:пароль).
  const kinds = new Set(toks.map((t) => labelOf(t)?.kind).filter(Boolean));
  const labeled = kinds.size >= 2;
  const items: Item[] = [];
  for (let i = 0; i < toks.length; i++) {
    const lab = labelOf(toks[i]);
    if (lab && (lab.value === "" || labeled || CYRILLIC.test(lab.word))) {
      let value = labelValue(lab.value);
      // «Порт: 8000» - значение следующим словом (если это не новая подпись).
      if (!value && i + 1 < toks.length && labelOf(toks[i + 1])?.value !== "") value = labelValue(toks[++i]);
      if (value) items.push({ t: "label", kind: lab.kind, value });
      continue;
    }
    items.push(...chunkItems(toks[i]));
  }
  return items;
}

/** Одно слово без пробелов. */
function classify(tok: string, nested = false): Item[] {
  const sch = tok.match(/^\(?(socks5h?|socks|https?)\)?:?$/i);
  if (sch) return [{ t: "scheme", scheme: schemeOf(sch[1])! }];

  let s = tok;
  let scheme: Scheme | undefined;
  const m = s.match(/^([a-z0-9]+):\/\//i);
  if (m) {
    const sc = schemeOf(m[1]);
    if (!sc) return [{ t: "bad", error: badScheme(m[1].toLowerCase()) }];
    scheme = sc;
    s = s.slice(m[0].length);
  }
  s = s.replace(/\/+$/, "");
  if (!s) return scheme ? [{ t: "scheme", scheme }] : [];
  const full = (p: ParsedProxy | null): Item[] => (p ? [{ t: "full", p: scheme ? withScheme(p, scheme) : p }] : [{ t: "word", s }]);

  // Подписи («Прокси:», «1.»), даты и время, тире - не данные прокси.
  if (/^[^:]+:$/.test(s) || /^[-–—•*#№.:)]+$/.test(s) || /^(#|№)?\d{1,3}[.)]$/.test(s)) return [];
  if (/^\d{1,2}[./-]\d{1,2}[./-]\d{2,4}$/.test(s) || /^\d{1,2}:\d{2}(:\d{2})?$/.test(s)) return [];

  if (s.includes("@")) return full(atForm(s, !!scheme));

  if (s.includes(":")) {
    const parts = s.split(":");
    const n = parts.length;
    const hpAt = (i: number) => isPort(parts[i + 1]) && isHost(parts[i]);
    if (n === 2) {
      if (hpAt(0)) return [{ t: "hp", host: parts[0], port: Number(parts[1]), scheme }];
      if (parts[0] && parts[1] && !isIPv4(parts[0])) return [{ t: "cred", user: parts[0], pass: parts[1] }];
      return [{ t: "word", s }];
    }
    const v1 = hpAt(0); // host:port:user:pass
    const v2 = hpAt(n - 2); // user:pass:host:port
    if (n === 3 && v1) return [{ t: "hp", host: parts[0], port: Number(parts[1]), user: parts[2] || undefined, scheme }];
    if (n === 4 && v1 && v2) {
      // Два «IP:порт» подряд - два прокси: логинов-IP не бывает.
      if (isIPv4(parts[0]) && isIPv4(parts[2])) {
        return [
          { t: "hp", host: parts[0], port: Number(parts[1]), scheme },
          { t: "hp", host: parts[2], port: Number(parts[3]), scheme },
        ];
      }
      const a = make(parts[0], Number(parts[1]), parts[2], parts[3], "low");
      const b = make(parts[2], Number(parts[3]), parts[0], parts[1], "low");
      if (isIPv4(parts[0])) return full({ ...a, confidence: "high" });
      if (isIPv4(parts[2])) return full({ ...b, confidence: "high" });
      // Неоднозначно: предлагаем host:port:user:pass (чаще у шопов) + alt.
      return full({ ...a, alt: b });
    }
    if (n >= 4 && v1) {
      // Всё после третьего двоеточия - пароль.
      const sure = !v2 || (isIPv4(parts[0]) && !isIPv4(parts[n - 2]));
      return full(make(parts[0], Number(parts[1]), parts[2], parts.slice(3).join(":"), sure ? "high" : "low"));
    }
    if (n >= 4 && v2) {
      return full(make(parts[n - 2], Number(parts[n - 1]), parts[0], parts.slice(1, n - 2).join(":"), "high"));
    }
    // «Прокси:1.2.3.4:8000:u:p», «socks5:1.2.3.4:1080» - подпись слитно со строкой.
    if (!nested && /^\p{L}+\d?$/u.test(parts[0])) {
      const restItems = classify(parts.slice(1).join(":"), true);
      if (restItems.length && restItems.every((it) => it.t !== "word")) {
        const sc = schemeOf(parts[0]);
        return sc ? [{ t: "scheme", scheme: sc }, ...restItems] : restItems;
      }
    }
    if (n === 3 && parts[0] && !isHost(parts[0])) return [{ t: "cred", user: parts[0], pass: parts.slice(1).join(":") }];
    return [{ t: "word", s }];
  }

  if (isIPv4(s) || (isHostLike(s) && /[a-z]/i.test(s))) return [{ t: "hp", host: s, scheme }];
  if (isPort(s)) return [{ t: "port", port: Number(s) }];
  return [{ t: "word", s }];
}

/** URL-форма: логин и пароль в ней экранированы (%40 - это @). */
function unescape(s: string, url: boolean): string {
  if (!url) return s;
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

/** Формы с @: одна из сторон - host:port. */
function atForm(s: string, url: boolean): ParsedProxy | null {
  const at = s.lastIndexOf("@");
  const lp = s.slice(0, at).split(":");
  const rp = s.slice(at + 1).split(":");
  const leftIsHost = lp.length === 2 && isPort(lp[1]) && isHost(lp[0]);
  const rightIsHost = rp.length === 2 && isPort(rp[1]) && isHost(rp[0]);
  const u = (x: string) => unescape(x, url);

  if (leftIsHost && rightIsHost) {
    // Обе стороны похожи на host:port («доменный» логин + цифровой пароль).
    // IP-адрес - сильный сигнал хоста; без него - эскалация в UI.
    const asStd = make(rp[0], Number(rp[1]), u(lp[0]), u(lp.slice(1).join(":")), "low"); // user:pass@host:port
    const asRev = make(lp[0], Number(lp[1]), u(rp[0]), u(rp.slice(1).join(":")), "low"); // host:port@user:pass
    if (isIPv4(rp[0]) && !isIPv4(lp[0])) return { ...asStd, confidence: "high" };
    if (isIPv4(lp[0]) && !isIPv4(rp[0])) return { ...asRev, confidence: "high" };
    return { ...asStd, alt: asRev };
  }
  if (rightIsHost) {
    // user:pass@host:port - стандарт.
    const [user, ...passParts] = lp;
    return make(rp[0], Number(rp[1]), u(user), u(passParts.join(":")), "high");
  }
  if (leftIsHost) {
    // host:port@user:pass
    const [user, ...passParts] = rp;
    return make(lp[0], Number(lp[1]), u(user), u(passParts.join(":")), "high");
  }
  return null;
}

// ─── Куски → прокси ───────────────────────────────────────────────

interface Rec {
  host?: string;
  port?: number;
  user?: string;
  pass?: string;
  /** Протокол из самой строки или из подписи внутри блока. */
  scheme?: Scheme;
  /** Протокол из подписи раньше («SOCKS5:» перед списком). */
  inherit?: Scheme;
  /** Блок начался с подписи («IP: …»): «Тип: SOCKS5» внутри относится к нему. */
  labeled?: boolean;
}

/** Логин и пароль без подписей - латиница и знаки, без скобок вокруг. */
const credWord = (s: string) => /^[\x21-\x7e]+$/.test(s) && !/^\(|\)$/.test(s);

function assemble(items: Item[]): { proxies: ParsedProxy[]; error?: string } {
  const proxies: ParsedProxy[] = [];
  let error: string | undefined;
  // Меняются и во вложенных close/open: «as», чтобы TypeScript не сузил тип до null.
  let cur = null as Rec | null;
  // Слова до адреса: «user pass 1.2.3.4 8000».
  let words: string[] = [];
  // «SOCKS5:» или «Тип: SOCKS5» - для этого и следующих прокси.
  let sticky = undefined as Scheme | undefined;
  // «IP: 1.2.3.4:1080:u:p» без протокола в самой строке: «Тип: SOCKS5»
  // следом относится к нему.
  let labeledFull = -1;

  const close = () => {
    const r = cur;
    cur = null;
    words = [];
    if (!r?.host || !r.port) return;
    const scheme = r.scheme ?? r.inherit;
    const user = r.user || undefined;
    const p = make(r.host, r.port, user, user ? (r.pass ?? "") : undefined, !user || r.pass ? "high" : "low");
    proxies.push(scheme ? withScheme(p, scheme) : p);
  };
  const open = (labeled = false): Rec => (cur ??= { inherit: sticky, labeled });
  const setScheme = (s: Scheme, fromLabel = false) => {
    sticky = s;
    if (cur?.labeled && !cur.scheme) cur.scheme = s;
    else if (fromLabel && !cur && labeledFull >= 0 && labeledFull === proxies.length - 1) {
      proxies[labeledFull] = withScheme(proxies[labeledFull], s);
    }
    labeledFull = -1;
  };

  for (const it of items) {
    switch (it.t) {
      case "bad":
        error ??= it.error;
        break;
      case "scheme":
        setScheme(it.scheme);
        break;
      case "full":
        close();
        proxies.push(it.p.schemeGiven || !sticky ? it.p : withScheme(it.p, sticky));
        break;
      case "hp": {
        if (cur?.host) close();
        const pending = words;
        const c = open();
        if (c.user === undefined && pending.length === 2) [c.user, c.pass] = pending;
        words = [];
        c.host = it.host;
        if (it.port !== undefined) c.port = it.port;
        if (it.user !== undefined && c.user === undefined) c.user = it.user;
        if (it.scheme) c.scheme = it.scheme;
        break;
      }
      case "port":
        if (cur?.host && cur.port === undefined) cur.port = it.port;
        else addWord(String(it.port));
        break;
      case "cred": {
        if (cur && cur.user !== undefined) close();
        const c = open();
        c.user = it.user;
        c.pass = it.pass;
        break;
      }
      case "word":
        addWord(it.s);
        break;
      case "label": {
        const v = it.value;
        if (it.kind === "scheme") {
          const s = schemeOf(v.replace(/[()]/g, ""));
          if (s) setScheme(s, true);
          break;
        }
        if (it.kind === "host") {
          const [h, p, ...more] = v.split(":");
          if (more.length || v.includes("@")) {
            // «IP: 1.2.3.4:8000:u:p» - целая строка прокси после подписи.
            for (const x of classify(v)) {
              if (x.t !== "full") continue;
              close();
              proxies.push(x.p.schemeGiven || !sticky ? x.p : withScheme(x.p, sticky));
              labeledFull = x.p.schemeGiven ? -1 : proxies.length - 1;
            }
            break;
          }
          if (!isHost(h) || (p !== undefined && !isPort(p))) break;
          if (cur?.host) close();
          const c = open(true);
          c.host = h;
          if (p !== undefined) c.port = Number(p);
          break;
        }
        if (it.kind === "port") {
          if (!isPort(v)) break;
          if (cur?.port !== undefined) close();
          open(true).port = Number(v);
          break;
        }
        if (it.kind === "user") {
          if (cur?.user !== undefined) close();
          open(true).user = v;
          break;
        }
        if (cur?.pass !== undefined) close();
        open(true).pass = v;
        break;
      }
    }
  }
  close();
  return { proxies, error };

  function addWord(s: string) {
    if (!credWord(s)) return;
    const c = cur;
    if (c?.host && c.port !== undefined) {
      if (c.user === undefined) c.user = s;
      else if (c.pass === undefined) c.pass = s;
    } else if (!c) {
      words.push(s);
    }
  }
}
