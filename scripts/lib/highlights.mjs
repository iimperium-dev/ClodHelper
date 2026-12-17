// Пункты «Что нового» по ОС для манифеста обновления (make-manifest.mjs).
//
// Пункт src/whats-new.json - строка (для всех ОС) или
// { "text": "…", "platforms": ["mac"] | ["windows"] | ["linux"] } (без platforms -
// для всех ОС; title, details, image - карточка в окне «Что нового», здесь
// нужен только text).

/** «0.9.10» → [0, 9, 10]; не версия - null. */
export function parseVer(v) {
  const m = /^(\d+)\.(\d+)\.(\d+)$/.exec(String(v).trim());
  return m ? m.slice(1).map(Number) : null;
}

export function cmpVer(a, b) {
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] - b[i];
  return 0;
}

/** Пункты версии для ОС ("windows" | "mac" | "linux"): строки - всем, объекты - своим. */
export function itemsFor(notes, version, os) {
  return (notes[version]?.items ?? [])
    .filter((i) => typeof i === "string" || !i.platforms || i.platforms.includes(os))
    .map((i) => (typeof i === "string" ? i : i.text));
}

/**
 * «Что нового» ОС в манифесте версии `version`.
 *
 * Пусто в этой версии - программа на ОС обновление не предлагает (≥0.8.11).
 * Так выпуск «только для Windows» не зовёт Mac. Но если общие новшества
 * вышли в версии, которая прожила недолго (0.9.5 - 4 часа), Mac до неё
 * не успевал обновиться, а следующие выпуски его уже не звали: Mac застрял
 * на 0.9.4. Поэтому пустой список заполняется пунктами ближайшей прошлой
 * версии, где для этой ОС что-то было, и в notes_from пишется её номер:
 * программа ≥0.9.8 на notes_from или новее не предлагает обновление
 * (updater.rs), старая - предлагает (лишнее обновление лучше вечного
 * застревания).
 *
 * Возвращает { highlights, notes_from? }.
 */
export function highlightsFor(notes, version, os) {
  const own = itemsFor(notes, version, os);
  if (own.length) return { highlights: own };
  const cur = parseVer(version);
  if (!cur) return { highlights: [] };
  const older = Object.keys(notes)
    .map((v) => [v, parseVer(v)])
    .filter(([, p]) => p && cmpVer(p, cur) < 0)
    .sort((a, b) => cmpVer(b[1], a[1]));
  for (const [v] of older) {
    const items = itemsFor(notes, v, os);
    if (items.length) return { highlights: items, notes_from: v };
  }
  return { highlights: [] };
}
