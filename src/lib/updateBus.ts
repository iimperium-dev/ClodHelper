import type { UpdateInfo } from "./types";
import whatsNew from "../whats-new.json";
import { isMac, isLinux } from "./platform";

/*
  Открыть окно обновления из любого места (баннер в Обзоре и Настройках,
  уведомление в углу экрана - через событие Tauri "update:open").
*/
const OPEN = "clod:update-open";

export function openUpdateDialog(info: UpdateInfo): void {
  window.dispatchEvent(new CustomEvent<UpdateInfo>(OPEN, { detail: info }));
}

export function onOpenUpdateDialog(fn: (info: UpdateInfo) => void): () => void {
  const h = (e: Event) => fn((e as CustomEvent<UpdateInfo>).detail);
  window.addEventListener(OPEN, h);
  return () => window.removeEventListener(OPEN, h);
}

type Os = "mac" | "windows" | "linux";

/** Пункт «Что нового» в src/whats-new.json: строка - для всех ОС; объект - для
    ОС из platforms (нет platforms - для всех). text - одна строка (её же видят
    старые версии и описание релиза); title, details, image, where, icon -
    карточка с подробностями (с 1.1.0). */
type WhatsNewEntry =
  | string
  | {
      text: string;
      platforms?: Os[];
      title?: string;
      details?: string[];
      image?: string;
      where?: string;
      icon?: string;
    };

/** Пункт для окна: карточка (есть title) или простая строка. */
export type WhatsNewItem = {
  text: string;
  title?: string;
  details?: string[];
  image?: string;
  where?: string;
  icon?: string;
};

/** «0.9.10» → [0, 9, 10]; не версия - null. */
function parseVer(v: string): number[] | null {
  const m = /^(\d+)\.(\d+)\.(\d+)$/.exec(v.trim());
  return m ? m.slice(1).map(Number) : null;
}

function cmpVer(a: number[], b: number[]): number {
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] - b[i];
  return 0;
}

/** Сколько пунктов показывает окно «Что нового» (список прокручивается):
    Mac с 0.9.4 на 0.9.8 - 23 пункта, и последние из них важные. */
const MAX_ITEMS = 30;

/** Пункты «Что нового» для этой ОС из src/whats-new.json (его же CI кладёт
    в релиз и в манифест обновления - по ОС). С from - пункты всех версий
    после from до version включительно, новые сверху: обновление могло
    перешагнуть через несколько выпусков (Mac шёл с 0.9.4 сразу на 0.9.7, а
    всё новое для него было в 0.9.5). Без from - только version. */
export function whatsNewItems(
  version: string,
  from: string | null = null,
  os: Os = isMac ? "mac" : isLinux ? "linux" : "windows",
  notes: Record<string, { items?: WhatsNewEntry[] }> = whatsNew as Record<string, { items?: WhatsNewEntry[] }>,
): WhatsNewItem[] {
  const to = parseVer(version);
  const after = from ? parseVer(from) : null;
  const versions =
    to && after
      ? Object.keys(notes)
          .map((v) => [v, parseVer(v)] as const)
          .filter((e): e is readonly [string, number[]] => e[1] !== null)
          .filter(([, p]) => cmpVer(p, after) > 0 && cmpVer(p, to) <= 0)
          .sort((a, b) => cmpVer(b[1], a[1]))
          .map(([v]) => v)
      : [version];
  const out: WhatsNewItem[] = [];
  for (const v of versions) {
    for (const i of notes[v]?.items ?? []) {
      if (typeof i === "string") {
        if (!out.some((o) => o.text === i)) out.push({ text: i });
        continue;
      }
      if (i.platforms && !i.platforms.includes(os)) continue;
      if (out.some((o) => o.text === i.text)) continue;
      const { platforms: _p, ...item } = i;
      out.push(item);
    }
  }
  return out.slice(0, MAX_ITEMS);
}

/** 8 123 456 → «7,7 МБ». */
export function formatMb(bytes: number): string {
  return `${(bytes / 1024 / 1024).toFixed(1).replace(".", ",")} МБ`;
}
