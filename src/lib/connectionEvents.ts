import type { ConnectionEvent, ConnectionEventKind } from "./types";

/** Русское склонение: 1 сбой, 2 сбоя, 5 сбоев. */
export function ruPlural(n: number, one: string, few: string, many: string): string {
  const a = Math.abs(n) % 100;
  const b = a % 10;
  if (a > 10 && a < 20) return many;
  if (b === 1) return one;
  if (b >= 2 && b <= 4) return few;
  return many;
}

/** Длительность словами: «меньше минуты», «4 мин», «1 ч 22 мин». */
export function formatDuration(sec: number): string {
  const min = Math.round(sec / 60);
  if (sec < 30 || min < 1) return "меньше минуты";
  if (min < 60) return `${min} мин`;
  const h = Math.floor(min / 60);
  const m = min % 60;
  return m ? `${h} ч ${m} мин` : `${h} ч`;
}

export type Tone = "warn" | "ok" | "neutral";

const TONE: Record<ConnectionEventKind, Tone> = {
  net_down: "warn",
  proxy_down: "warn",
  proxy_slow: "warn",
  bridge_down: "warn",
  net_up: "ok",
  proxy_up: "ok",
  bridge_up: "ok",
  bridge_restart: "neutral",
  vpn_on: "neutral",
  vpn_off: "neutral",
  route_vpn: "neutral",
  route_direct: "ok",
  route_refused: "warn",
  vpn_gone_proxy_down: "warn",
};

/** Запасной путь: мост пошёл к прокси через VPN не потому, что прокси молчит,
    а потому, что VPN не пускает к нему напрямую (подменяет адреса, держит всё у себя). */
const VPN_HOLDS = new Set(["vpn_blocks_direct", "fake_ip", "cgnat"]);

/** Имя прокси без подписи - это его адрес (host:port или IP): в строках запасного пути его не пишем. */
const isAddress = (s: string) => /:\d+$/.test(s) || /^\d{1,3}(\.\d{1,3}){3}$/.test(s) || /^\[?[0-9a-f]*:[0-9a-f:.]*\]?$/i.test(s);

/** « «Финляндия»» для подписи, « 1.2.3.4:8000» для адреса, пусто без имени. */
const proxyName = (p?: string | null) => (p ? (isAddress(p) ? ` ${p}` : ` «${p}»`) : "");
/** То же для строк запасного пути: адрес в них не пишем, только подпись. */
const routeName = (p?: string | null) => (p && !isAddress(p) ? ` «${p}»` : "");

/** «Прокси «Финляндия» перестал отвечать»: имя - из данных события, если оно есть. */
export function eventText(e: ConnectionEvent): string {
  // Имя прокси - в кавычках («Прокси «Финляндия» перестал отвечать»), адрес - без них.
  const name = proxyName(e.proxy);
  const route = routeName(e.proxy);
  const vpn = e.vpn?.trim() || "VPN";
  switch (e.kind) {
    case "net_down":
      return "Связи нет: прокси не отвечают";
    case "net_up":
      return "Связь вернулась";
    case "proxy_down":
      return `Прокси${name} перестал отвечать`;
    case "proxy_up":
      return `Прокси${name} снова отвечает`;
    case "proxy_slow": {
      const ms = e.ms && e.ms >= 1000 ? `, ${(e.ms / 1000).toFixed(1).replace(".", ",")} с` : "";
      return `Прокси${name} отвечает медленно${ms}`;
    }
    case "bridge_down":
      return "Мост остановился";
    case "bridge_up":
      return "Мост снова работает";
    case "bridge_restart":
      return "Мост перезапущен";
    case "vpn_on":
      return "VPN включён";
    case "vpn_off":
      return "VPN выключен";
    case "route_vpn":
      return VPN_HOLDS.has(e.stage ?? "")
        ? `До прокси${route} через ${vpn}: ${vpn} не пускает к нему напрямую`
        : `До прокси${route} через ${vpn}: напрямую прокси не отвечает`;
    case "route_direct":
      return `До прокси${route} снова напрямую`;
    case "route_refused":
      return `Через ${vpn} прокси${route} не пускает`;
    case "vpn_gone_proxy_down":
      return `VPN выключен, а напрямую прокси${route} не отвечает`;
    default:
      return "Событие связи";
  }
}

export interface HistoryRow {
  key: string;
  time: string;
  text: string;
  tone: Tone;
  /** У восстановления: «не было 4 мин» (сколько длился сбой). */
  after?: string;
}

export interface HistoryGroup {
  key: string;
  label: string;
  rows: HistoryRow[];
}

/** Что сказать о времени сбоя у восстановления: «Связь вернулась · не было 4 мин». */
const LOST: Partial<Record<ConnectionEventKind, string>> = {
  net_up: "не было",
  proxy_up: "не отвечал",
  bridge_up: "не работал",
};

type Family = "net" | "bridge" | "proxy";

function family(k: ConnectionEventKind): Family | null {
  if (k === "net_down" || k === "net_up") return "net";
  if (k === "bridge_down" || k === "bridge_up") return "bridge";
  if (k === "proxy_down" || k === "proxy_up") return "proxy";
  return null;
}

const isDown = (k: ConnectionEventKind) => k === "net_down" || k === "bridge_down" || k === "proxy_down";

/** Сбой без пары старше суток - программу закрыли между «пропало» и «вернулось»: не считаем идущим. */
const STALE_SEC = 24 * 3600;

const dayStart = (ms: number) => {
  const d = new Date(ms);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
};

/** Пара «пропало - вернулось»; без конца идёт до now. */
interface Outage {
  down: ConnectionEvent;
  up: ConnectionEvent | null;
  endSec: number;
}

function pairOutages(asc: ConnectionEvent[], nowSec: number): Outage[] {
  const open: Outage[] = [];
  const all: Outage[] = [];
  for (const e of asc) {
    const f = family(e.kind);
    if (!f) continue;
    if (isDown(e.kind)) {
      // Повторное «пропало» того же рода (и прокси) при незакрытом - то же самое событие.
      if (open.some((o) => family(o.down.kind) === f && (o.down.proxy ?? "") === (e.proxy ?? ""))) continue;
      const o: Outage = { down: e, up: null, endSec: nowSec };
      open.push(o);
      all.push(o);
    } else {
      // Тот же прокси, а если имени нет - любой незакрытый сбой этого рода.
      let i = open.findIndex((o) => family(o.down.kind) === f && (o.down.proxy ?? "") === (e.proxy ?? ""));
      if (i < 0) i = open.findIndex((o) => family(o.down.kind) === f);
      if (i >= 0) {
        const [o] = open.splice(i, 1);
        o.up = e;
        o.endSec = e.t;
      }
    }
  }
  // Незакрытый и старый - пары нет, сбоем не считаем.
  return all.filter((o) => o.up || nowSec - o.down.t <= STALE_SEC);
}

/** Сбои уровня «вся связь»: не работает ни один прокси или остановлен мост. */
const wideOutages = (events: ConnectionEvent[], nowSec: number) =>
  pairOutages([...events].sort((a, b) => a.t - b.t), nowSec).filter((o) => family(o.down.kind) !== "proxy");

const fmtTime = (sec: number) =>
  new Date(sec * 1000).toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit", hour12: false });

function dayLabel(sec: number, nowMs: number): string {
  const start = dayStart(sec * 1000);
  const today = dayStart(nowMs);
  if (start === today) return "Сегодня";
  if (start === dayStart(today - 1)) return "Вчера";
  return new Date(sec * 1000).toLocaleDateString("ru-RU", { day: "numeric", month: "long" });
}

/** Связи нет прямо сейчас: сколько секунд (по самому давнему незакрытому), иначе null.
    Сбой одного прокси из нескольких сюда не входит. */
export function ongoingSeconds(events: ConnectionEvent[], nowMs = Date.now()): number | null {
  const nowSec = Math.floor(nowMs / 1000);
  const open = wideOutages(events, nowSec).filter((o) => !o.up);
  if (open.length === 0) return null;
  return Math.max(0, nowSec - Math.min(...open.map((o) => o.down.t)));
}

/** Итог дня: «Сегодня связь не пропадала» или «Сегодня 2 сбоя, без связи 9 мин».
    Считаем только сбои всей связи, пересекающиеся интервалы объединяем, берём часть, попавшую в сегодня. */
export function todaySummary(events: ConnectionEvent[], nowMs = Date.now()): string {
  const ongoing = ongoingSeconds(events, nowMs);
  if (ongoing !== null) return `Сейчас нет связи, сбой идёт ${formatDuration(ongoing)}`;
  const nowSec = Math.floor(nowMs / 1000);
  const todaySec = Math.floor(dayStart(nowMs) / 1000);
  const spans = wideOutages(events, nowSec)
    .map((o) => [Math.max(o.down.t, todaySec), o.endSec] as [number, number])
    .filter(([s, e]) => e >= s && e > todaySec)
    .sort((a, b) => a[0] - b[0]);
  const merged: [number, number][] = [];
  for (const [s, e] of spans) {
    const last = merged[merged.length - 1];
    if (last && s <= last[1]) last[1] = Math.max(last[1], e);
    else merged.push([s, e]);
  }
  if (merged.length === 0) {
    // Вся связь была, но отдельные прокси сбоили: не делаем вид, что всё было гладко.
    const proxyFails = pairOutages([...events].sort((a, b) => a.t - b.t), nowSec).filter(
      (o) => family(o.down.kind) === "proxy" && o.endSec > todaySec,
    ).length;
    return proxyFails
      ? `Связь не пропадала, отдельные прокси сбоили ${proxyFails} ${ruPlural(proxyFails, "раз", "раза", "раз")}`
      : "Сегодня связь не пропадала";
  }
  const lost = merged.reduce((sum, [s, e]) => sum + (e - s), 0);
  const head = `Сегодня ${merged.length} ${ruPlural(merged.length, "сбой", "сбоя", "сбоев")}`;
  return lost >= 30 ? `${head}, без связи ${formatDuration(lost)}` : head;
}

/** Лента: новые сверху, по дням. */
export function groupEvents(events: ConnectionEvent[], nowMs = Date.now()): HistoryGroup[] {
  const nowSec = Math.floor(nowMs / 1000);
  const asc = [...events].sort((a, b) => a.t - b.t);
  const afterByUp = new Map<ConnectionEvent, string>();
  // Восстановление в тот же день, что и сбой, имя не повторяет: оно видно строкой ниже.
  // Ключ - восстановление, значение - его сбой: если строку сбоя свернули в другую, имя нужно.
  const shortUp = new Map<ConnectionEvent, ConnectionEvent>();
  for (const o of pairOutages(asc, nowSec)) {
    if (o.up && o.up.kind === "proxy_up" && o.up.proxy && dayStart(o.up.t * 1000) === dayStart(o.down.t * 1000)) shortUp.set(o.up, o.down);
    if (o.up) afterByUp.set(o.up, `${LOST[o.up.kind] ?? "не было"} ${formatDuration(o.up.t - o.down.t)}`);
  }
  // Сбой всей связи и сбой прокси, случившиеся почти вместе (до 90 с), - одна строка уровня связи
  // с именем прокси, если он один. Итог дня от этого не меняется.
  const absorbed = new Set<ConnectionEvent>();
  const netText = new Map<ConnectionEvent, string>();
  for (const e of asc) {
    if (e.kind !== "net_down" && e.kind !== "net_up") continue;
    const proxyKind = e.kind === "net_down" ? "proxy_down" : "proxy_up";
    const near = asc.filter((p) => p.kind === proxyKind && !absorbed.has(p) && Math.abs(p.t - e.t) <= 90);
    near.forEach((p) => absorbed.add(p));
    const names = [...new Set(near.map((p) => p.proxy).filter((n): n is string => !!n))];
    if (e.kind === "net_down") netText.set(e, names.length === 1 ? `Связи нет: прокси${proxyName(names[0])} не отвечает` : "Связи нет: прокси не отвечают");
  }
  // Мост остановился и снова поднялся за пару минут (с перезапуском между) - это одна строка.
  const merged = new Map<ConnectionEvent, string>();
  for (const o of pairOutages(asc, nowSec)) {
    if (!o.up || o.down.kind !== "bridge_down" || o.up.t - o.down.t > 120) continue;
    absorbed.add(o.down);
    asc.filter((r) => r.kind === "bridge_restart" && r.t >= o.down.t && r.t <= (o.up as ConnectionEvent).t).forEach((r) => absorbed.add(r));
    merged.set(o.up, "Мост перезапустился");
    const d = o.up.t - o.down.t;
    afterByUp.set(o.up, d > 0 ? `не работал ${formatDuration(d)}` : "");
  }
  // Запасной путь: выключили VPN - это одно событие, а не четыре строки подряд
  // («VPN выключен», «прокси перестал отвечать», «снова напрямую», «напрямую не отвечает»).
  // Включили VPN и сразу пошли через него - тоже одна строка.
  const sameProxy = (a: ConnectionEvent, b: ConnectionEvent) => (a.proxy ?? "") === (b.proxy ?? "");
  for (const e of asc) {
    if (e.kind === "vpn_gone_proxy_down") {
      asc
        .filter(
          (r) =>
            (r.kind === "route_direct" && sameProxy(r, e) && Math.abs(r.t - e.t) <= 60) ||
            (r.kind === "proxy_down" && sameProxy(r, e) && Math.abs(r.t - e.t) <= 60) ||
            (r.kind === "vpn_off" && r.t <= e.t && e.t - r.t <= 90),
        )
        .forEach((r) => absorbed.add(r));
    }
  }
  for (const e of asc) {
    if (e.kind === "route_direct" && e.stage === "vpn_gone" && !absorbed.has(e)) {
      const off = asc.filter((r) => r.kind === "vpn_off" && !absorbed.has(r) && r.t <= e.t && e.t - r.t <= 90);
      if (off.length) {
        off.forEach((r) => absorbed.add(r));
        merged.set(e, `VPN выключен, до прокси${routeName(e.proxy)} снова напрямую`);
      }
    }
    if (e.kind === "route_vpn") {
      asc.filter((r) => r.kind === "vpn_on" && !absorbed.has(r) && r.t <= e.t && e.t - r.t <= 90).forEach((r) => absorbed.add(r));
    }
  }
  const groups: HistoryGroup[] = [];
  for (const e of [...asc].reverse()) {
    if (absorbed.has(e)) continue;
    const label = dayLabel(e.t, nowMs);
    let g = groups[groups.length - 1];
    if (!g || g.label !== label) {
      g = { key: `${dayStart(e.t * 1000)}`, label, rows: [] };
      groups.push(g);
    }
    g.rows.push({
      key: `${e.t}-${e.kind}-${g.rows.length}`,
      time: fmtTime(e.t),
      text: merged.get(e) ?? netText.get(e) ?? (shortUp.has(e) && !absorbed.has(shortUp.get(e) as ConnectionEvent) ? "Снова отвечает" : eventText(e)),
      tone: merged.has(e) ? "ok" : (TONE[e.kind] ?? "neutral"),
      after: afterByUp.get(e) || undefined,
    });
  }
  return groups;
}
