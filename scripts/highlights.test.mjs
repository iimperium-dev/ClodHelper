// node --test scripts/
import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { highlightsFor } from "./lib/highlights.mjs";

const win = (text) => ({ text, platforms: ["windows"] });
const notes = {
  "0.9.7": { items: [win("без PowerShell")] },
  "0.9.6": { items: [win("без VCRUNTIME")] },
  "0.9.5": { items: ["пауза моста", { text: "только Mac", platforms: ["mac"] }, win("значок в трее")] },
  "0.9.4": { items: ["мост в обход VPN"] },
};

test("свои пункты у ОС - как есть, без notes_from", () => {
  assert.deepEqual(highlightsFor(notes, "0.9.7", "windows"), { highlights: ["без PowerShell"] });
  assert.deepEqual(highlightsFor(notes, "0.9.5", "mac"), { highlights: ["пауза моста", "только Mac"] });
});

test("выпуск только для Windows: Mac получает пункты ближайшей версии для Mac", () => {
  assert.deepEqual(highlightsFor(notes, "0.9.7", "mac"), {
    highlights: ["пауза моста", "только Mac"],
    notes_from: "0.9.5",
  });
  assert.deepEqual(highlightsFor(notes, "0.9.6", "mac").notes_from, "0.9.5");
});

test("версии сравниваются числами, а не строками", () => {
  const n = { "0.9.10": { items: [win("w")] }, "0.9.9": { items: ["девять"] }, "0.9.1": { items: ["один"] } };
  assert.deepEqual(highlightsFor(n, "0.9.10", "mac"), { highlights: ["девять"], notes_from: "0.9.9" });
});

test("для ОС никогда ничего не было - пусто", () => {
  assert.deepEqual(highlightsFor({ "0.9.7": { items: [win("w")] } }, "0.9.7", "mac"), { highlights: [] });
});

test("make-manifest: Mac в выпуске только для Windows получает notes_from", () => {
  const dir = mkdtempSync(join(tmpdir(), "manifest-"));
  writeFileSync(join(dir, "Clod Helper_0.9.7_x64-setup.exe"), "win");
  writeFileSync(join(dir, "Clod Helper_0.9.7_universal.dmg"), "mac");
  const wn = join(dir, "whats-new.json");
  writeFileSync(wn, JSON.stringify(notes));
  const script = fileURLToPath(new URL("./make-manifest.mjs", import.meta.url));
  execFileSync(process.execPath, [script, dir, "v0.9.7", wn], { stdio: "pipe" });
  const m = JSON.parse(readFileSync(join(dir, "latest.json"), "utf8"));
  assert.deepEqual(m.platforms["windows-x86_64"].highlights, ["без PowerShell"]);
  assert.equal(m.platforms["windows-x86_64"].notes_from, undefined);
  assert.deepEqual(m.platforms["darwin-universal"].highlights, ["пауза моста", "только Mac"]);
  assert.equal(m.platforms["darwin-universal"].notes_from, "0.9.5");
  assert.equal(m.platforms["darwin-universal"].file, "Clod.Helper_0.9.7_universal.dmg");
});

test("пункт-карточка без platforms - для всех систем, в описание идёт только text", () => {
  const rich = { "1.1.0": { items: [{ text: "для всех", title: "Карточка", details: ["подробно"], image: "x.jpg" }, win("только Windows")] } };
  assert.deepEqual(highlightsFor(rich, "1.1.0", "mac"), { highlights: ["для всех"] });
  assert.deepEqual(highlightsFor(rich, "1.1.0", "windows"), { highlights: ["для всех", "только Windows"] });
});
