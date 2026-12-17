// Описание релиза на GitHub: шапка с кнопками скачивания, «Что нового»,
// инструкции первой установки под спойлерами.
// Запуск: node scripts/release-notes.mjs vX.Y.Z src/whats-new.json [папка-с-файлами] > release-notes.md
// С папкой кнопка и инструкция Linux - только если пакет .deb собрался
// (сборка Linux может упасть, а Windows-версия всё равно выходит).
//
// ВАЖНО: старые версии программы (≤0.8.8) берут пункты из этого описания —
// всё, что начинается с «- » после заголовка «Что нового» (updater::highlights,
// ** и ` они вырезают). Поэтому: заголовок «## Что нового» и пункты «- »
// оставлять как есть; ниже секции — никаких строк, начинающихся с «- »;
// в пунктах — обычный текст без ссылок и HTML.
import { readdirSync, readFileSync } from "node:fs";

const [tag, whatsNew, assetsDir] = process.argv.slice(2);
if (!/^v\d+\.\d+\.\d+$/.test(tag || "") || !whatsNew) {
  console.error("usage: release-notes.mjs vX.Y.Z <whats-new.json>");
  process.exit(1);
}
const version = tag.slice(1);
const REPO = "iimperium-dev/ClodHelper";
const raw = `https://raw.githubusercontent.com/${REPO}/main/.github/assets`;
const dl = (file) => `https://github.com/${REPO}/releases/download/${tag}/${file}`;
const exe = dl(`Clod.Helper_${version}_x64-setup.exe`);
const dmg = dl(`Clod.Helper_${version}_universal.dmg`);
const debName = `Clod.Helper_${version}_amd64.deb`;
const deb = dl(debName);
const hasLinux = !assetsDir || readdirSync(assetsDir).some((f) => f.endsWith(`_${version}_amd64.deb`));
const badge = (os, logo) =>
  `https://img.shields.io/badge/${encodeURIComponent(os)}-${encodeURIComponent("скачать")}-34d399?style=for-the-badge&logo=${logo}&logoColor=white&labelColor=0b0f0d`;

const notes = JSON.parse(readFileSync(whatsNew, "utf8"));
const items = notes[version]?.items ?? [];
// Пункт только для одной системы - её имя впереди (в окне старой версии оно тоже видно).
const OS_MARK = { mac: "macOS: ", windows: "Windows: ", linux: "Linux: " };
const mark = (p) => (p.length === 1 ? OS_MARK[p[0]] ?? "" : "");
const lines = items.map((i) => (typeof i === "string" ? `- ${i}` : `- ${mark(i.platforms ?? [])}${i.text}`));

const out = [];
out.push(`<div align="center">`);
out.push(``);
out.push(`<img src="${raw}/logo.png" width="72" alt="Clod Helper" />`);
out.push(``);
out.push(`### Clod Helper ${version}`);
out.push(``);
out.push(`<a href="${exe}"><img src="${badge("Windows", "windows")}" alt="Скачать для Windows" /></a>`);
out.push(`<a href="${dmg}"><img src="${badge("macOS", "apple")}" alt="Скачать для macOS" /></a>`);
if (hasLinux) out.push(`<a href="${deb}"><img src="${badge("Linux", "linux")}" alt="Скачать для Linux" /></a>`);
out.push(``);
out.push(`<sub>Clod Helper уже установлен? Программа сама предложит обновление, а с автообновлением поставит его, пока вы не за компьютером.</sub>`);
out.push(``);
out.push(`</div>`);
out.push(``);
if (lines.length) {
  out.push(`## Что нового`);
  out.push(``);
  out.push(...lines);
  out.push(``);
}
out.push(`<details>`);
out.push(`<summary><b>Первая установка на Windows 10 / 11</b></summary>`);
out.push(``);
out.push(`1. Скачайте установщик кнопкой выше и запустите его.`);
out.push(`2. Если появится синее окно «Система Windows защитила ваш компьютер», нажмите **Подробнее**, затем **Выполнить в любом случае**.`);
out.push(`3. Если файл не запускается, нажмите по нему правой кнопкой, откройте **Свойства**, поставьте галочку **«Разблокировать»** и нажмите **ОК**.`);
out.push(``);
out.push(`Программа не подписана платным сертификатом Microsoft, поэтому Windows осторожничает. Исходный код открыт в этом репозитории.`);
out.push(``);
out.push(`</details>`);
out.push(``);
out.push(`<details>`);
out.push(`<summary><b>Первая установка на macOS 11+ (Apple Silicon и Intel)</b></summary>`);
out.push(``);
out.push(`1. Скачайте образ кнопкой выше, откройте его и перетащите Clod Helper в «Программы».`);
out.push(`2. Первый запуск: нажмите по приложению правой кнопкой, выберите **Открыть** и ещё раз **Открыть**.`);
out.push(`3. На macOS 15 и новее, если кнопки «Открыть» нет: откройте **Системные настройки**, раздел **Конфиденциальность и безопасность**, и нажмите **«Всё равно открыть»**.`);
out.push(``);
out.push(`Приложение не заверено Apple, поэтому macOS предупреждает. Исходный код открыт в этом репозитории.`);
out.push(``);
out.push(`</details>`);
if (hasLinux) {
  out.push(``);
  out.push(`<details>`);
  out.push(`<summary><b>Первая установка на Linux (Ubuntu 22.04+ и похожие, x86_64)</b></summary>`);
  out.push(``);
  out.push(`1. Скачайте пакет .deb кнопкой выше.`);
  out.push(`2. В папке с файлом выполните \`sudo apt install ./${debName}\`. Можно и двойным щелчком по файлу, если система предложит установку.`);
  out.push(`3. Откройте Clod Helper из меню программ.`);
  out.push(``);
  out.push(`Значок программы - в верхней панели. В Ubuntu он виден сразу, в чистом GNOME нужно расширение AppIndicator. Обновления программа ставит сама, система спросит пароль.`);
  out.push(``);
  out.push(`</details>`);
}
console.log(out.join("\n"));
