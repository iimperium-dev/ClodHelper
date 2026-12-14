import { expect, test, type Page } from "@playwright/test";

/*
  Мастер 1.1.0c: три шага.
  1. «Вставьте прокси» - проверка сразу по вставке и Enter, итог одной строкой
     («Прокси работает» и мс, IP не показываем) или одна причина и один совет.
  2. «Что пустить через прокси» - только то, что есть на компьютере, всё
     выключено. «Включить» включает выбранное прямо в строках, «Пропустить» -
     ничего не включает.
  3. «Готово» - что включено и что всё работает, окно без прокрутки.
  Стенд: ?wizfound=none|all, ?wizenablefail=<id>, window.__enableHeal,
  ?wizhold (window.__wizRelease), ?wizfail[=bridge|denied|sac|auth].
  Что включалось: __claudeConnects, __envSets, __appsOn, __telegramSetups,
  __browserEnables, __browserPicks, __relaunched, __wizInstalls, __checked.
*/

type W = Window & Record<string, unknown> & { __wizRelease?: () => void };

const PROXY = "185.68.187.138:8000:user:pass";
/** Прокси, у которого адрес выхода (185.68.187.138 на стенде) не совпадает с адресом в строке. */
const OTHER = "1.2.3.4:8000:user:pass";
const EXIT_IP = "185.68.187.138";
const NOTHING_ON = "Ничего не включено. Включить можно в любой момент в «Приложениях».";

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  return errors;
}

async function openWizard(page: Page, query = "&platform=win") {
  await page.goto(`/mock.html?still&fresh${query}`);
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible({ timeout: 20_000 });
}

async function toChoose(page: Page, query = "&platform=win", proxy = PROXY) {
  await openWizard(page, query);
  const input = page.getByLabel("Строка прокси");
  await input.fill(proxy);
  await input.press("Enter");
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible({ timeout: 15_000 });
  await expect(rows(page).first()).toBeVisible({ timeout: 10_000 });
}

const read = <T,>(page: Page, key: string) => page.evaluate((k) => (window as unknown as W)[k] as T | undefined, key);
const rows = (page: Page) => page.getByRole("list", { name: "Что пустить через прокси" }).locator("[data-choice]");
const row = (page: Page, id: string) => page.locator(`[data-choice="${id}"]`);
const sw = (page: Page, name: string) => page.getByRole("switch", { name, exact: true });
const enableBtn = (page: Page) => page.getByRole("button", { name: /^Включить/ });
const ids = (page: Page) => rows(page).evaluateAll((l) => l.map((e) => e.getAttribute("data-choice")));

async function release(page: Page) {
  await page.waitForFunction(() => typeof (window as unknown as W).__wizRelease === "function");
  await page.evaluate(() => (window as unknown as W).__wizRelease!());
}

async function noScroll(page: Page) {
  const m = await page.evaluate(() => {
    const main = document.querySelector("main")!;
    return { sh: main.scrollHeight, ch: main.clientHeight };
  });
  expect(m.sh).toBeLessThanOrEqual(m.ch);
}

// ─── Шаг 1: прокси ──────────────────────────────────────────────

test("шаг 1: вставка - проверка сразу, «Прокси работает» и мс, IP выхода не показан", async ({ page, context }) => {
  const errors = collectErrors(page);
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await openWizard(page);
  await expect(page.getByText("Шаг 1 из 3")).toBeVisible();
  await expect(page.getByRole("list", { name: "Шаги настройки" }).getByRole("listitem")).toHaveCount(3);
  await page.evaluate((t) => navigator.clipboard.writeText(t), OTHER);
  const input = page.getByLabel("Строка прокси");
  await input.focus();
  await page.keyboard.press("Control+V");
  // По вставке - без паузы набора.
  await expect.poll(() => read<string[]>(page, "__checked"), { timeout: 500 }).toEqual(["http://user:pass@1.2.3.4:8000"]);
  await expect(page.getByText("Прокси работает")).toBeVisible();
  await expect(page.getByText("74 мс")).toBeVisible();
  await expect(page.getByRole("img", { name: "FI" })).toBeVisible();
  await expect(page.getByText(EXIT_IP)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Дальше" })).toBeEnabled();
  expect(errors).toEqual([]);
});

test("шаг 1: набор руками - проверка после паузы, Enter - сразу", async ({ page }) => {
  await openWizard(page);
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY);
  await page.waitForTimeout(250);
  expect(await read<string[]>(page, "__checked")).toBeUndefined();
  await expect(page.getByText("Проверяю…")).toBeVisible();
  await expect(page.getByText("Прокси работает")).toBeVisible();
  expect(await read<string[]>(page, "__checked")).toHaveLength(1);
});

test("шаг 1: не прошла - одна причина, один совет, «Проверить снова», поле можно править", async ({ page }) => {
  const errors = collectErrors(page);
  await openWizard(page, "&platform=win&pcheck=refused");
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY);
  await expect(page.getByText("Сервер не отвечает", { exact: true })).toBeVisible();
  await expect(page.getByText("Проверьте адрес и порт", { exact: true })).toBeVisible();
  await expect(page.getByText("Прокси работает")).toHaveCount(0);
  const again = page.getByRole("button", { name: "Проверить снова" });
  await expect(again).toBeVisible();
  await expect(page.getByRole("button", { name: "Всё равно дальше" })).toBeEnabled();
  await expect(input).toBeEditable();
  await again.click();
  await expect.poll(async () => (await read<string[]>(page, "__checked"))?.length).toBe(2);
  // Enter в поле - тоже «Проверить снова», а не «Дальше».
  await input.press("Enter");
  await expect.poll(async () => (await read<string[]>(page, "__checked"))?.length).toBe(3);
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  expect(await read<string[]>(page, "__wizInstalls")).toBeUndefined();
  expect(errors).toEqual([]);
});

test("шаг 1: «Всё равно дальше» - на шаг выбора", async ({ page }) => {
  await openWizard(page, "&platform=win&pcheck=denied");
  await page.getByLabel("Строка прокси").fill(PROXY);
  await expect(page.getByText("Проверьте оплату и список разрешённых IP")).toBeVisible();
  await page.getByRole("button", { name: "Всё равно дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible();
  await expect(page.getByText("Шаг 2 из 3")).toBeVisible();
});

// ─── Шаг 2: что пустить через прокси ────────────────────────────

test("шаг 2: только то, что есть на компьютере, всё выключено, «Включить» недоступна", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page);
  expect(await ids(page)).toEqual(["claude-desktop", "terminal", "browser", "telegram", "antigravity", "vscode", "codex"]);
  for (const s of await page.getByRole("list", { name: "Что пустить через прокси" }).getByRole("switch").all()) {
    await expect(s).toHaveAttribute("aria-checked", "false");
  }
  await expect(enableBtn(page)).toBeDisabled();
  await expect(page.getByRole("button", { name: "Пропустить" })).toBeEnabled();
  // Настоящие значки программ.
  for (const id of ["claude-desktop", "telegram", "antigravity"]) {
    await expect(row(page, id).locator("img")).toHaveCount(1);
  }
  await expect(row(page, "claude-desktop")).toContainText("Windows спросит разрешение, Claude перезапустится");
  await expect(row(page, "terminal")).toContainText("Новые окна терминала пойдут через прокси");
  await expect(row(page, "telegram")).toContainText("нажмите «Подключить»");
  expect(errors).toEqual([]);
});

test("шаг 2: ?wizfound=none - только терминал и браузеры", async ({ page }) => {
  await toChoose(page, "&platform=win&wizfound=none");
  expect(await ids(page)).toEqual(["terminal", "browser"]);
  await expect(page.getByText("Claude Desktop")).toHaveCount(0);
  await expect(page.getByText("Telegram")).toHaveCount(0);
});

test("шаг 2: ?wizfound=all - Cursor и Devin Desktop тоже, порядок постоянный", async ({ page }) => {
  await toChoose(page, "&platform=win&wizfound=all");
  expect(await ids(page)).toEqual([
    "claude-desktop",
    "terminal",
    "browser",
    "telegram",
    "antigravity",
    "cursor",
    "windsurf",
    "vscode",
    "codex",
  ]);
  await expect(row(page, "windsurf")).toContainText("Devin Desktop");
});

test("шаг 2: Claude Desktop нет на компьютере - строки нет", async ({ page }) => {
  await toChoose(page, "&platform=win&noclaude");
  await expect(row(page, "claude-desktop")).toHaveCount(0);
  await expect(row(page, "terminal")).toBeVisible();
});

test("шаг 2: «Пропустить» ничего не включает, «Готово» так и говорит", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page);
  await page.getByRole("button", { name: "Пропустить" }).click();
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText("Шаг 3 из 3")).toBeVisible();
  await expect(page.getByText(NOTHING_ON, { exact: true })).toBeVisible();
  for (const k of ["__claudeConnects", "__envSets", "__appsOn", "__telegramSetups", "__browserEnables", "__relaunched"]) {
    expect(await read<unknown[]>(page, k), k).toBeUndefined();
  }
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeFocused();
  expect(errors).toEqual([]);
});

test("шаг 2: «Включить» со счётом включает только выбранное и само ведёт на «Готово»", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page);
  await sw(page, "Claude Code и терминал").click();
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 1");
  await sw(page, "Antigravity").click();
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 2");
  // Сняли - счёт меньше.
  await sw(page, "Antigravity").click();
  await sw(page, "VS Code").click();
  await enableBtn(page).click();
  await expect(row(page, "terminal")).toContainText("Новые окна терминала идут через прокси");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  const list = page.getByRole("region", { name: "Что включено" });
  await expect(list.getByText("Claude Code и терминал")).toBeVisible();
  await expect(list.getByText("VS Code")).toBeVisible();
  await expect(list.getByText("Antigravity")).toHaveCount(0);
  expect(await read<unknown[]>(page, "__envSets")).toHaveLength(1);
  expect(await read<string[]>(page, "__appsOn")).toEqual(["vscode"]);
  for (const k of ["__claudeConnects", "__telegramSetups", "__browserEnables"]) {
    expect(await read<unknown[]>(page, k), k).toBeUndefined();
  }
  // VS Code не был открыт - его не перезапускали.
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
  await expect(page.getByText("Claude открывается")).toBeVisible();
  await expect(page.getByText(EXIT_IP)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("шаг 2: Claude Desktop - окно прав Windows и перезапуск прямо в строке", async ({ page }) => {
  const errors = collectErrors(page);
  await page.goto("/mock.html?fresh&platform=win");
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY, { timeout: 20_000 });
  await input.press("Enter");
  await sw(page, "Claude Desktop").click({ timeout: 15_000 });
  await enableBtn(page).click();
  const claude = row(page, "claude-desktop");
  await expect(claude).toContainText("Разрешите в окне Windows", { timeout: 10_000 });
  await expect(page.getByRole("button", { name: "Включаю…" })).toBeDisabled();
  await expect(claude).toContainText("Перезапущен через прокси", { timeout: 10_000 });
  expect(await read<string[]>(page, "__relaunched")).toEqual(["claude-desktop"]);
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  // Терминал не трогали: Claude Desktop включается без переменных окружения.
  expect(await read<unknown[]>(page, "__envSets")).toBeUndefined();
  expect(errors).toEqual([]);
});

test("шаг 2, macOS: Claude Desktop спросит пароль; закрытый - без перезапуска", async ({ page }) => {
  await toChoose(page, "&noapps");
  await expect(row(page, "claude-desktop")).toContainText("macOS спросит пароль");
  await expect(row(page, "claude-desktop")).not.toContainText("перезапустится");
  await sw(page, "Claude Desktop").click();
  await enableBtn(page).click();
  await expect(row(page, "claude-desktop")).toContainText("Откроется через прокси");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
});

test("шаг 2: не вышло - причина в строке и «Повторить»; «Дальше» - «Почти готово»", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win&wizenablefail=telegram");
  await sw(page, "Claude Code и терминал").click();
  await sw(page, "Telegram").click();
  await enableBtn(page).click();
  const tg = row(page, "telegram");
  await expect(tg).toContainText("Telegram не подключился к мосту", { timeout: 10_000 });
  await expect(tg.getByRole("button", { name: "Повторить" })).toBeVisible();
  await expect(row(page, "terminal")).toContainText("Готово");
  // Сам не уходит: человек видит, что не вышло.
  await page.waitForTimeout(1500);
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible();
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.getByRole("heading", { name: "Почти готово" })).toBeVisible();
  await expect(page.getByText("Не включилось: Telegram. Включить можно в «Приложениях»")).toBeVisible();
  await expect(page.getByRole("region", { name: "Что включено" }).getByText("Claude Code и терминал")).toBeVisible();
  await page.getByRole("button", { name: "Сообщить о проблеме" }).click();
  await expect(page.getByRole("dialog").getByRole("textbox").first()).toHaveValue(/не включилось: Telegram - Telegram не подключился/);
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Открыть", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Приложения" })).toBeVisible({ timeout: 10_000 });
  expect(errors).toEqual([]);
});

test("шаг 2: «Повторить» прошло - «Готово» само", async ({ page }) => {
  await toChoose(page, "&platform=win&wizenablefail=claude");
  await sw(page, "Claude Desktop").click();
  await enableBtn(page).click();
  const claude = row(page, "claude-desktop");
  await expect(claude).toContainText("В окне Windows не дали разрешения", { timeout: 10_000 });
  await page.evaluate(() => ((window as unknown as W).__enableHeal = true));
  await claude.getByRole("button", { name: "Повторить" }).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__claudeConnects")).toHaveLength(2);
});

test("шаг 2: браузер «Только в выбранных» - без выбранного браузера не включается", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page);
  await sw(page, "Сайты в браузерах").click();
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 1");
  await page.getByRole("radio", { name: "Только в выбранных" }).click();
  await expect(page.getByText("Выберите хотя бы один")).toBeVisible();
  await expect(enableBtn(page)).toBeDisabled();
  const chrome = page.getByRole("group", { name: "Браузеры" }).getByRole("button", { name: "Google Chrome" });
  await chrome.click();
  await expect(chrome).toHaveAttribute("aria-pressed", "true");
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 1");
  await enableBtn(page).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<string[]>(page, "__browserEnables")).toEqual(["selected"]);
  expect(await read<string[][]>(page, "__browserPicks")).toEqual([["Google\\Chrome"]]);
  await expect(page.getByText("Выбранные браузеры подхватят прокси после перезапуска")).toBeVisible();
  expect(errors).toEqual([]);
});

test("шаг 2: браузер «Во всех браузерах» - режим all", async ({ page }) => {
  await toChoose(page);
  await sw(page, "Сайты в браузерах").click();
  await expect(page.getByRole("radio", { name: "Во всех браузерах" })).toHaveAttribute("aria-checked", "true");
  await enableBtn(page).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<string[]>(page, "__browserEnables")).toEqual(["all"]);
  expect(await read<unknown>(page, "__browserPicks")).toBeUndefined();
});

test("шаг 2: мост ставится фоном - «Включить» ждёт конца установки", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win&wizhold");
  await expect(page.getByText("Настраиваю Clod Helper…")).toBeVisible();
  await expect(page.getByRole("button", { name: "Назад" })).toBeDisabled();
  await sw(page, "Claude Code и терминал").click();
  await enableBtn(page).click();
  await expect(page.getByRole("button", { name: "Включаю…" })).toBeVisible();
  await page.waitForTimeout(300);
  expect(await read<unknown[]>(page, "__envSets")).toBeUndefined();
  await release(page);
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__envSets")).toHaveLength(1);
  expect(errors).toEqual([]);
});

test("шаг 2: установка упала - причина и «Повторить» запускает её заново", async ({ page }) => {
  await toChoose(page, "&platform=win&wizfail=bridge").catch(() => {});
  await expect(page.getByRole("heading", { name: "Настройка не закончилась" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByRole("alert")).toContainText("Файл моста занят другой программой");
  await expect(page.getByText("Шаг 2 из 3")).toBeVisible();
  await page.getByRole("button", { name: "Повторить" }).click();
  await expect.poll(async () => (await read<string[]>(page, "__wizInstalls"))?.length).toBe(2);
});

test("шаг 2: «Назад» и снова «Дальше» - выбор на месте", async ({ page }) => {
  await toChoose(page);
  await sw(page, "Claude Code и терминал").click();
  await sw(page, "Сайты в браузерах").click();
  await page.getByRole("radio", { name: "Только в выбранных" }).click();
  await page.getByRole("group", { name: "Браузеры" }).getByRole("button", { name: "Microsoft Edge" }).click();
  const back = page.getByRole("button", { name: "Назад" });
  await expect(back).toBeEnabled({ timeout: 10_000 });
  await back.click();
  await expect(page.getByLabel("Строка прокси")).toHaveValue(PROXY);
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(sw(page, "Claude Code и терминал")).toHaveAttribute("aria-checked", "true", { timeout: 10_000 });
  await expect(page.getByRole("radio", { name: "Только в выбранных" })).toHaveAttribute("aria-checked", "true");
  await expect(page.getByRole("button", { name: "Microsoft Edge" })).toHaveAttribute("aria-pressed", "true");
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 2");
});

test("шаг 2: уже включённое - «Включено» без переключателя и в итоге", async ({ page }) => {
  // ?off: программа была настроена - Claude Desktop и терминал уже через мост.
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&platform=win&off");
  await page.getByRole("region", { name: "Clod Helper отключён" }).getByRole("button", { name: "Включить снова" }).click({ timeout: 20_000 });
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(rows(page).first()).toBeVisible({ timeout: 15_000 });
  await expect(row(page, "claude-desktop")).toContainText("Включено");
  await expect(row(page, "claude-desktop").getByRole("switch")).toHaveCount(0);
  await page.getByRole("button", { name: "Пропустить" }).click();
  await expect(page.getByRole("region", { name: "Что включено" }).getByText("Claude Desktop")).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__claudeConnects")).toBeUndefined();
});

test("prefers-reduced-motion: шаги без движения, мастер проходится", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/mock.html?fresh&platform=win");
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible({ timeout: 20_000 });
  const d = await page.locator(".wizard-enter").evaluate((el) => parseFloat(getComputedStyle(el).animationDuration));
  expect(d).toBeLessThan(0.01);
  await page.getByLabel("Строка прокси").fill(PROXY);
  await page.getByRole("button", { name: "Дальше" }).click();
  await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 15_000 });
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 10_000 });
});

// ─── Шаг 3: «Готово» без прокрутки ──────────────────────────────

const ALL_WIN = ["Claude Desktop", "Claude Code и терминал", "Сайты в браузерах", "Telegram", "Antigravity", "VS Code", "ChatGPT Codex"];

for (const [w, h] of [
  [700, 580],
  [600, 520],
] as const) {
  test(`«Готово» на ${w}x${h} без прокрутки: включено всё`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await toChoose(page);
    for (const n of ALL_WIN) await sw(page, n).click();
    await expect(enableBtn(page)).toHaveAccessibleName(`Включить ${ALL_WIN.length}`);
    await enableBtn(page).click();
    await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("Claude открывается")).toBeVisible();
    await noScroll(page);
    await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeInViewport({ ratio: 1 });
  });

  test(`«Готово» на ${w}x${h} без прокрутки: ничего не включено`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await toChoose(page);
    await page.getByRole("button", { name: "Пропустить" }).click();
    await expect(page.getByText(NOTHING_ON)).toBeVisible({ timeout: 10_000 });
    await noScroll(page);
  });
}

for (const [name, query, heading] of [
  ["часть не включилась", "&platform=win&wizenablefail=telegram,vscode", "Почти готово"],
  ["проверка через мост не прошла", "&platform=win&wizfail", "Мост установлен, но проверка не прошла"],
  ["прокси в России", "&platform=win&ru", "Почти готово"],
  ["macOS, включено всё", "", "Всё работает"],
] as const) {
  test(`«Готово» на 700x580 без прокрутки: ${name}`, async ({ page }) => {
    await page.setViewportSize({ width: 700, height: 580 });
    await toChoose(page, query);
    for (const n of await page.getByRole("list", { name: "Что пустить через прокси" }).getByRole("switch").all()) await n.click();
    await enableBtn(page).click();
    const next = page.getByRole("button", { name: "Дальше" });
    const title = page.getByRole("heading", { name: heading });
    await expect(next.or(title)).toBeVisible({ timeout: 15_000 });
    if (await next.isVisible()) await next.click();
    await expect(title).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText("Ищу причину…")).toHaveCount(0);
    await page.waitForTimeout(300);
    await noScroll(page);
  });
}
