#!/usr/bin/env node
// Манифест обновления latest.json для релиза (запускает CI, release.yml).
//
//   node scripts/make-manifest.mjs <папка-с-файлами> <тег> <whats-new.json>
//
// Программа (≥0.8.9) проверяет обновления по нему, а ставит — только если
// манифест подписан разработчиком (scripts/publish-release.mjs).
//
// Пункты «Что нового» (src/whats-new.json) — строка (для всех) или
// { "text": "…", "platforms": ["mac"] | ["windows"] | ["linux"] }. У каждой ОС в
// манифесте свой список: пустой — в релизе для неё ничего нового, и
// программа на этой ОС (≥0.8.11) обновление не предлагает. Пустой список
// заполняется пунктами ближайшей прошлой версии с пунктами для этой ОС
// (поле notes_from) — см. scripts/lib/highlights.mjs.

import { createHash } from "node:crypto";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

// Необязательные управляющие поля (scripts/lib/controls.mjs; чаще их ставит
// publish-release.mjs перед подписью): --rollout N, --paused, --force,
// --min-version X. CI запускает без них.
import { applyControls, parseArgs } from "./lib/controls.mjs";
import { highlightsFor } from "./lib/highlights.mjs";

let parsed;
try {
  parsed = parseArgs(process.argv.slice(2));
} catch (e) {
  console.error(e.message);
  process.exit(1);
}
const [dir, tag, whatsNew] = parsed.positional;
if (!dir || !/^v\d+\.\d+\.\d+$/.test(tag ?? "") || !whatsNew) {
  console.error("usage: make-manifest.mjs <dir> <vX.Y.Z> <whats-new.json> [--rollout N] [--paused] [--force] [--min-version X]");
  process.exit(1);
}
const version = tag.slice(1);
const files = readdirSync(dir);

/** Установщик платформы: имя — как его назовёт GitHub (пробелы → точки).
    Только файл ЭТОЙ версии: старый установщик из кэша сборки иначе мог
    оказаться первым (так в 0.8.12 манифест указал на 0.8.11). */
function entry(suffix) {
  const all = files.filter((f) => f.endsWith(suffix));
  const name = all.find((f) => f.includes(`_${version}_`));
  if (!name) {
    if (all.length) {
      console.error(`нет установщика версии ${version} (${suffix}), есть только: ${all.join(", ")}`);
      process.exit(1);
    }
    return null;
  }
  const sha256 = createHash("sha256").update(readFileSync(join(dir, name))).digest("hex");
  return { file: name.replaceAll(" ", "."), sha256 };
}

const notes = JSON.parse(readFileSync(whatsNew, "utf8"));
const items = notes[version]?.items ?? [];

const platforms = {};
const win = entry("_x64-setup.exe");
const mac = entry("_universal.dmg");
const linux = entry("_amd64.deb");
if (win) platforms["windows-x86_64"] = { ...win, ...highlightsFor(notes, version, "windows") };
if (mac) platforms["darwin-universal"] = { ...mac, ...highlightsFor(notes, version, "mac") };
if (linux) platforms["linux-x86_64"] = { ...linux, ...highlightsFor(notes, version, "linux") };
if (!Object.keys(platforms).length) {
  console.error("нет ни одного установщика");
  process.exit(1);
}

// Общий список — для версий до 0.8.11, которые не знают пунктов по ОС.
let manifest = {
  version,
  tag,
  pub_date: new Date().toISOString(),
  highlights: items.map((i) => (typeof i === "string" ? i : i.text)),
  platforms,
};
try {
  manifest = applyControls(manifest, parsed.opts);
} catch (e) {
  console.error(e.message);
  process.exit(1);
}
writeFileSync(join(dir, "latest.json"), JSON.stringify(manifest, null, 2) + "\n");
console.log(JSON.stringify(manifest, null, 2));
