import { expect, test, type Page } from "@playwright/test";

/*
  1.1.0: Clod Helper сам ничего в «Приложения» не добавляет (и Claude Desktop
  тоже). Найденные программы - тише, в «Есть на компьютере», у каждой
  «Добавить» (тот же путь, что строка мастера: apps_add_builtin, потом окно
  прокси Telegram, подключение Claude Desktop, перезапуск открытой
  программы). Убранная программа возвращается туда же. «Обзор» говорит
  только о выбранных. Букв вместо иконок и строк «Не установлен» нет.
  После мастера «Мост не запустится сам после перезагрузки» не появляется.

  Согласие идёт до записи в список: отказ в окне прав или в окне Telegram
  оставляет программу в «Есть на компьютере». Строки «что будет» - одни
  с мастером и не обрезаются при 600x520.

  Стенд: ?apps=none - ничего не выбрано; ?apps=some - выбраны Claude Desktop,
  VS Code и Chrome; ?apps=upgraded - обновился с 1.0.0, Telegram (его 1.0.0
  добавила сама) ушёл в «Есть на компьютере» и ходит через свой прокси;
  ?apps=many - найдено шесть программ; ?apps=claude - выбран только Claude
  Desktop; ?noicon - у Antigravity нет иконки.
*/

type W = Window & {
  __appsAdded?: string[];
  __appsAddCustom?: unknown[];
  __appsOn?: string[];
  __telegramSetups?: unknown[];
  __claudeConnects?: unknown[];
  __relaunched?: string[];
};

const SHOTS = process.env.V110D_APPS_SHOTS;

async function open(page: Page, query: string, size = { width: 700, height: 580 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?still&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => document.fonts.ready);
  return errors;
}

async function go(page: Page, label: string) {
  await page.getByRole("tab", { name: label }).click();
  if (label !== "Обзор") await expect(page.getByRole("heading", { level: 1, name: label })).toBeVisible({ timeout: 15_000 });
}

const chosen = (page: Page, id: string) => page.locator(`[data-app-id="${id}"]`);
const found = (page: Page, id: string) => page.getByTestId("found-apps").locator(`[data-found-id="${id}"]`);
const read = <T,>(page: Page, key: keyof W) => page.evaluate((k) => (window as unknown as W)[k] as T | undefined, key);
const foundIds = (page: Page) =>
  page.getByTestId("found-apps").locator("[data-found-id]").evaluateAll((els) => els.map((e) => e.getAttribute("data-found-id")));
/** Подписи в «Есть на компьютере» и у терминала, которые не влезли в строку. */
const clippedLines = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>("[data-found-id] p, [data-testid=code-mode-row] p")]
      .filter((p) => p.scrollWidth > p.clientWidth + 1)
      .map((p) => p.textContent),
  );

/** Ничего не вылезает вбок: ни страница, ни кнопки «Добавить». */
async function fitsWidth(page: Page) {
  const over = await page.evaluate(() => {
    const w = window.innerWidth;
    const bad = [...document.querySelectorAll<HTMLElement>("[data-found-id], [data-app-id], [data-testid=code-mode-row]")]
      .map((el) => el.getBoundingClientRect())
      .filter((r) => r.right > w + 0.5 || r.left < -0.5);
    return { page: document.documentElement.scrollWidth > w, bad: bad.length };
  });
  expect(over).toEqual({ page: false, bad: 0 });
}

for (const platform of ["win", "mac"] as const) {
  const q = platform === "win" ? "&platform=win" : "";

  test(`${platform}: ничего не выбрано - одна строка и «Есть на компьютере», Claude Desktop тоже там`, async ({ page }) => {
    const errors = await open(page, `apps=none${q}`);
    await go(page, "Приложения");
    await expect(page.getByTestId("apps-empty")).toHaveText(/Пока ничего не выбрано/);
    await expect(page.locator("[data-app-id]")).toHaveCount(0);
    for (const id of ["claude-desktop", "vscode", "codex", "antigravity", "telegram"]) {
      await expect(found(page, id)).toBeVisible();
      await expect(found(page, id).getByRole("button", { name: /^Добавить / })).toBeVisible();
    }
    await expect(page.getByText("Не установлен")).toHaveCount(0);
    // Порядок - как в мастере: Claude Desktop, Telegram, потом остальные.
    expect(await foundIds(page)).toEqual(["claude-desktop", "telegram", "antigravity", "vscode", "codex"]);
    // Claude Desktop не в списке - «Claude Code и терминал» своим разделом.
    await expect(page.getByTestId("code-mode-row")).toBeVisible();
    await expect(page.getByTestId("code-mode-row")).toContainText("Claude Code и терминал");
    await fitsWidth(page);
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/none-${platform}.png`, fullPage: true });
    expect(errors).toEqual([]);
  });

  test(`${platform}: «Добавить» - тот же путь, что мастер; строка переезжает в список`, async ({ page }) => {
    const errors = await open(page, `apps=none${q}`);
    await go(page, "Приложения");
    // Закрытая программа: только в список и включена, без перезапуска.
    await found(page, "vscode").getByRole("button", { name: "Добавить VS Code" }).click();
    await expect(chosen(page, "vscode")).toBeVisible();
    await expect(found(page, "vscode")).toHaveCount(0);
    expect(await read<string[]>(page, "__appsAdded")).toEqual(["vscode"]);
    expect(await read<string[]>(page, "__appsOn")).toEqual(["vscode"]);
    expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
    // Открытая мимо прокси - перезапуск через прокси, как в мастере.
    await expect(found(page, "codex")).toContainText("Перезапустится через прокси");
    await found(page, "codex").getByRole("button", { name: "Добавить ChatGPT Codex" }).click();
    await expect(chosen(page, "codex")).toBeVisible();
    expect(await read<string[]>(page, "__relaunched")).toEqual(["codex"]);
    // Перезапущена через мост - строка в списке так и говорит.
    await expect(chosen(page, "codex")).toContainText("Через мост", { timeout: 10_000 });
    // Пустой строки больше нет: в списке есть что показать.
    await expect(page.getByTestId("apps-empty")).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

test("«Добавить» Telegram: его окно прокси, потом строка в списке", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win");
  await go(page, "Приложения");
  await expect(found(page, "telegram")).toContainText("Покажет окно прокси и спросит разрешение");
  await found(page, "telegram").getByRole("button", { name: "Добавить Telegram" }).click();
  await expect(found(page, "telegram")).toContainText("В окне Telegram нажмите «Подключить»");
  // Пока идёт одно добавление, другие ждут: окна прав не идут наперегонки.
  await expect(found(page, "vscode").getByRole("button", { name: "Добавить VS Code" })).toBeDisabled();
  await expect(chosen(page, "telegram")).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__telegramSetups")).toHaveLength(1);
  expect(await read<string[]>(page, "__appsAdded")).toEqual(["telegram"]);
  // Telegram подключают в нём самом - флаг «включено» ему не ставим.
  expect(await read<string[]>(page, "__appsOn")).toBeUndefined();
  expect(errors).toEqual([]);
});

test("«Добавить» Claude Desktop: подключение и перезапуск, строка в списке, отдельной строки терминала больше нет", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win");
  await go(page, "Приложения");
  await expect(found(page, "claude-desktop")).toContainText("Спросит разрешение Windows и перезапустится");
  await found(page, "claude-desktop").getByRole("button", { name: "Добавить Claude Desktop" }).click();
  await expect(chosen(page, "claude-desktop")).toBeVisible({ timeout: 10_000 });
  await expect(found(page, "claude-desktop")).toHaveCount(0);
  expect(await read<unknown[]>(page, "__claudeConnects")).toHaveLength(1);
  expect(await read<string[]>(page, "__relaunched")).toEqual(["claude-desktop"]);
  await expect(page.getByTestId("code-mode-row")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("Claude Desktop: отказ в окне прав - в список не попал, причина и «Повторить» в его строке", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win&claudeerr");
  await go(page, "Приложения");
  await found(page, "claude-desktop").getByRole("button", { name: "Добавить Claude Desktop" }).click();
  await expect(found(page, "claude-desktop").getByRole("button", { name: "Повторить Claude Desktop" })).toBeVisible({ timeout: 10_000 });
  await expect(found(page, "claude-desktop")).toContainText("Разрешение не дано");
  // Согласие - до записи: строки в списке нет, выбор не сохранён.
  await expect(chosen(page, "claude-desktop")).toHaveCount(0);
  expect(await read<string[]>(page, "__appsAdded")).toBeUndefined();
  await expect(page.getByTestId("apps-empty")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Telegram: в его окне не нажали «Подключить» - в список не попал, «Повторить» в строке", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win&wizenablefail=telegram");
  await go(page, "Приложения");
  await found(page, "telegram").getByRole("button", { name: "Добавить Telegram" }).click();
  await expect(found(page, "telegram").getByRole("button", { name: "Повторить Telegram" })).toBeVisible({ timeout: 10_000 });
  await expect(chosen(page, "telegram")).toHaveCount(0);
  expect(await read<string[]>(page, "__appsAdded")).toBeUndefined();
  expect(errors).toEqual([]);
});

test("«Своя программа» нашла Telegram - он добавляется своим путём, с окном прокси", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win");
  await go(page, "Приложения");
  await page.getByRole("button", { name: "Своя программа" }).click();
  await page.getByPlaceholder("Название программы").fill("Telegr");
  await page.getByRole("option", { name: /Telegram/ }).click();
  await expect(chosen(page, "telegram")).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__telegramSetups")).toHaveLength(1);
  expect(await read<string[]>(page, "__appsAdded")).toEqual(["telegram"]);
  await expect(found(page, "telegram")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("добавленная строка подсвечивается спокойно, без зелёного", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win");
  await go(page, "Приложения");
  await found(page, "vscode").getByRole("button", { name: "Добавить VS Code" }).click();
  await expect(chosen(page, "vscode")).toHaveClass(/app-flash-added/);
  await expect(chosen(page, "vscode")).not.toHaveClass(/(^|\s)app-flash(\s|$)/);
  expect(errors).toEqual([]);
});

test("перезапуск не вышел: программа в списке, коротко над списком и «Перезапустить» в строке", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win&relaunchfail");
  await go(page, "Приложения");
  await found(page, "codex").getByRole("button", { name: "Добавить ChatGPT Codex" }).click();
  await expect(chosen(page, "codex")).toBeVisible();
  await expect(page.getByRole("alert")).toContainText("ChatGPT Codex в списке, но не перезапустился через прокси");
  await expect(chosen(page, "codex").getByRole("button", { name: /Перезапустить/ })).toBeVisible();
  expect(errors).toEqual([]);
});

test("сетка: «Есть на компьютере» - короче, без подписей", async ({ page }) => {
  const errors = await open(page, "apps=upgraded&platform=win");
  await go(page, "Приложения");
  await page.getByRole("radio", { name: "Сетка" }).click();
  await expect(found(page, "telegram")).toBeVisible();
  await expect(found(page, "telegram")).not.toContainText("Уже через прокси");
  await expect(found(page, "telegram").getByRole("button", { name: "Добавить Telegram" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("?apps=claude: выбран только Claude Desktop, остальное ниже по порядку мастера", async ({ page }) => {
  const errors = await open(page, "apps=claude&platform=win");
  await go(page, "Приложения");
  await expect(page.locator("[data-app-id]")).toHaveCount(1);
  await expect(chosen(page, "claude-desktop")).toContainText("Через мост");
  expect(await foundIds(page)).toEqual(["telegram", "antigravity", "vscode", "codex"]);
  await expect(page.getByTestId("code-mode-row")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("добавить не вышло: причина в строке и «Повторить», программа не в списке", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win&addfail=antigravity");
  await go(page, "Приложения");
  await found(page, "antigravity").getByRole("button", { name: "Добавить Antigravity" }).click();
  await expect(found(page, "antigravity").getByRole("button", { name: "Повторить Antigravity" })).toBeVisible();
  await expect(found(page, "antigravity")).toContainText("Не включилась");
  // Полный текст - в подсказке строки.
  await expect(found(page, "antigravity").locator("[title]")).toHaveAttribute("title", /Не получилось сохранить настройки/);
  await expect(chosen(page, "antigravity")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("убрать из списка - программа снова в «Есть на компьютере»", async ({ page }) => {
  const errors = await open(page, "platform=win");
  await go(page, "Приложения");
  await expect(page.getByTestId("found-apps")).toHaveCount(0);
  await page.getByText("VS Code", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Убрать из списка" }).click();
  await page.getByRole("button", { name: "Убрать", exact: true }).click();
  await expect(chosen(page, "vscode")).toHaveCount(0);
  await expect(found(page, "vscode")).toBeVisible();
  // И добавляется обратно тем же «Добавить».
  await found(page, "vscode").getByRole("button", { name: "Добавить VS Code" }).click();
  await expect(chosen(page, "vscode")).toBeVisible();
  expect(errors).toEqual([]);
});

test("обновился с 1.0.0: Telegram в «Есть на компьютере», на «Обзоре» о нём ни слова", async ({ page }) => {
  const errors = await open(page, "apps=upgraded&platform=win");
  const who = page.getByTestId("who-uses-proxy");
  await expect(who.getByTestId("who-chip").first()).toBeVisible();
  await expect(who.getByText("Telegram")).toHaveCount(0);
  await expect(page.getByText(/другой прокси/)).toHaveCount(0);
  await expect(who.locator("[data-warn]")).toHaveCount(1); // только выбранный Chrome с расширением
  await expect(who.locator("[data-warn]")).toContainText("Google Chrome");
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/upgraded-overview.png` });
  await go(page, "Приложения");
  await expect(chosen(page, "telegram")).toHaveCount(0);
  await expect(found(page, "telegram")).toBeVisible();
  for (const id of ["claude-desktop", "codex", "custom-1"]) await expect(chosen(page, id)).toBeVisible();
  expect(errors).toEqual([]);
});

test("ничего не выбрано: на «Обзоре» - «Пока ничего не выбрано» и «Выбрать»", async ({ page }) => {
  const errors = await open(page, "apps=none&platform=win");
  const who = page.getByTestId("who-uses-proxy");
  await expect(who.getByText("Пока ничего не выбрано")).toBeVisible();
  await expect(who.getByTestId("who-chip")).toHaveCount(0);
  await who.getByRole("button", { name: "Выбрать" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Приложения" })).toBeVisible();
  expect(errors).toEqual([]);
});

for (const size of [
  { width: 700, height: 580 },
  { width: 600, height: 520 },
]) {
  test(`много найденных, ${size.width}x${size.height}: всё в ширину окна, у каждой своя «Добавить»`, async ({ page }) => {
    const errors = await open(page, "apps=many&platform=win", size);
    await go(page, "Приложения");
    const rows = page.getByTestId("found-apps").locator("[data-found-id]");
    await expect(rows).toHaveCount(6);
    await fitsWidth(page);
    // Последняя строка достижима прокруткой.
    await rows.last().scrollIntoViewIfNeeded();
    await expect(rows.last().getByRole("button", { name: /^Добавить / })).toBeInViewport();
    // Подписи «что будет» влезают целиком, без многоточия.
    expect(await clippedLines(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

for (const platform of ["win", "mac"] as const) {
  test(`${platform}, 600x520: подписи «что будет» не обрезаны`, async ({ page }) => {
    const errors = await open(page, `apps=none${platform === "win" ? "&platform=win" : ""}`, { width: 600, height: 520 });
    await go(page, "Приложения");
    await expect(found(page, "telegram")).toBeVisible();
    expect(await clippedLines(page)).toEqual([]);
    await fitsWidth(page);
    expect(errors).toEqual([]);
  });
}

test("иконки нет - спокойный знак, а не буква", async ({ page }) => {
  const errors = await open(page, "apps=some&platform=win&noicon");
  await go(page, "Приложения");
  const ag = found(page, "antigravity");
  await expect(ag.locator("[data-no-icon]")).toHaveCount(1);
  await expect(ag.locator("img")).toHaveCount(0);
  // У остальных - настоящие иконки.
  await expect(found(page, "codex").locator("img")).toHaveCount(1);
  await expect(chosen(page, "vscode").locator("img")).toHaveCount(1);
  // Нигде нет плитки с одной буквой.
  const letters = await page.evaluate(() =>
    [...document.querySelectorAll("[data-found-id] span, [data-app-id] span")].filter((s) => /^[A-ZА-Я]$/.test(s.textContent?.trim() ?? "")).length,
  );
  expect(letters).toBe(0);
  expect(errors).toEqual([]);
});

test("мастер: найденные программы - строками; выбранное - в списке, остальное - в «Есть на компьютере»", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&fresh&platform=win");
  await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
  await page.getByRole("button", { name: "Дальше" }).click();
  for (const id of ["claude-desktop", "telegram", "vscode", "codex", "antigravity"]) {
    await expect(page.locator(`[data-choice="${id}"]`)).toBeVisible({ timeout: 15_000 });
  }
  await page.getByRole("switch", { name: "VS Code", exact: true }).click();
  await page.getByRole("button", { name: /^Включить/ }).click();
  await page.getByRole("button", { name: "Открыть Clod Helper" }).click({ timeout: 20_000 });
  expect(await read<string[]>(page, "__appsAdded")).toEqual(["vscode"]);
  await go(page, "Приложения");
  await expect(chosen(page, "vscode")).toBeVisible();
  for (const id of ["claude-desktop", "telegram", "codex", "antigravity"]) {
    await expect(chosen(page, id)).toHaveCount(0);
    await expect(found(page, id)).toBeVisible();
  }
  expect(errors).toEqual([]);
});

for (const platform of ["win", "mac"] as const) {
  test(`${platform}: после мастера на «Обзоре» нет «Мост не запустится сам после перезагрузки»`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await page.setViewportSize({ width: 700, height: 580 });
    await page.goto(`/mock.html?still&fresh${platform === "win" ? "&platform=win" : ""}`);
    // До установки задачи автозапуска нет - стенд это помнит, как система.
    type Ipc = { __TAURI_INTERNALS__: { invoke: (cmd: string) => Promise<{ registered: boolean }> } };
    const task = () => page.evaluate(() => (window as unknown as Ipc).__TAURI_INTERNALS__.invoke("bridge_task_status"));
    await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
    expect((await task()).registered).toBe(false);
    await page.getByRole("button", { name: "Дальше" }).click();
    await expect(page.locator("[data-choice]").first()).toBeVisible({ timeout: 15_000 });
    await page.getByRole("button", { name: "Пропустить" }).click();
    await page.getByRole("button", { name: "Открыть Clod Helper" }).click({ timeout: 20_000 });
    expect((await task()).registered).toBe(true);
    await expect(page.getByRole("tab", { name: "Обзор" })).toHaveAttribute("aria-selected", "true", { timeout: 15_000 });
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
    // Мастер поставил и запустил мост: «Обзор» так и говорит.
    await expect(page.getByText("Мост активен").first()).toBeVisible();
    // Полный статус перечитан после установки: предупреждения нет и через пару секунд.
    await page.waitForTimeout(1500);
    await expect(page.getByText("Мост не запустится сам после перезагрузки")).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}
