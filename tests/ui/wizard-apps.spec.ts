import { expect, test, type Page } from "@playwright/test";

/*
  Мастер и программы на стенде mock.html: на шаге «Что пустить через прокси»
  только то, что стоит на компьютере. Поставить недостающее мастер не
  предлагает. Открытые программы перезапускаются через прокси прямо в строке,
  закрытые - «Открывайте из Clod Helper - пойдёт через прокси». Telegram показывает своё
  окно прокси. ?noclaude / ?nocodex - их нет; ?noapps - ничего не открыто.
  window.__appsOn, __relaunched, __telegramSetups - что включалось.
*/

type W = Window & {
  __appsOn?: string[];
  __relaunched?: string[];
  __telegramSetups?: unknown[];
  __noticeEvents?: unknown[];
  __noticeEventsHeld?: unknown[];
  __setupAsked?: { noticeSeen: boolean }[];
};

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  return errors;
}

async function toChoose(page: Page, query: string) {
  await page.goto(`/mock.html?still&fresh${query}`);
  await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.locator("[data-choice]").first()).toBeVisible({ timeout: 15_000 });
}

const read = <K extends keyof W>(page: Page, k: K) => page.evaluate((x) => (window as unknown as W)[x as keyof W], k);
const row = (page: Page, id: string) => page.locator(`[data-choice="${id}"]`);

test("нет Claude Desktop и Codex: их строк нет, поставить их мастер не предлагает", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win&noclaude&nocodex");
  await expect(row(page, "claude-desktop")).toHaveCount(0);
  await expect(row(page, "codex")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Установить" })).toHaveCount(0);
  await expect(row(page, "terminal")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Mac: нет Claude Desktop - строки нет, остальное на месте", async ({ page }) => {
  await toChoose(page, "&noclaude");
  await expect(row(page, "claude-desktop")).toHaveCount(0);
  await expect(row(page, "codex")).toBeVisible();
});

test("открытый Codex перезапускается через прокси прямо в строке", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win");
  await expect(row(page, "codex")).toContainText("Перезапустится через прокси");
  await page.getByRole("switch", { name: "ChatGPT Codex", exact: true }).click();
  await page.getByRole("button", { name: /^Включить/ }).click();
  await expect(row(page, "codex")).toContainText("Перезапущен через прокси");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read(page, "__appsOn")).toEqual(["codex"]);
  expect(await read(page, "__relaunched")).toEqual(["codex"]);
  expect(errors).toEqual([]);
});

test("ничего не открыто: программа пойдёт через прокси из Clod Helper, без перезапуска", async ({ page }) => {
  await toChoose(page, "&platform=win&noapps");
  await expect(row(page, "antigravity")).toContainText("Открывайте из Clod Helper - пойдёт через прокси");
  await page.getByRole("switch", { name: "Antigravity", exact: true }).click();
  await page.getByRole("button", { name: /^Включить/ }).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read(page, "__appsOn")).toEqual(["antigravity"]);
  expect(await read(page, "__relaunched")).toBeUndefined();
});

test("Telegram: подсказка про его окно, итог в строке", async ({ page }) => {
  await page.goto("/mock.html?fresh&platform=win");
  await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
  await page.getByRole("button", { name: "Дальше" }).click();
  await page.getByRole("switch", { name: "Telegram", exact: true }).click({ timeout: 15_000 });
  await page.getByRole("button", { name: /^Включить/ }).click();
  await expect(row(page, "telegram")).toContainText("В окне Telegram нажмите «Подключить»", { timeout: 10_000 });
  await expect(row(page, "telegram")).toContainText("Идёт через прокси", { timeout: 10_000 });
  expect(await read(page, "__telegramSetups")).toHaveLength(1);
});

test("баннер мастера до согласия: показан, но показ и нажатие никуда не ушли", async ({ page }) => {
  await page.goto("/mock.html?still&fresh&promo&when=setup");
  const banner = page.getByRole("region", { name: "Свой прокси за 5 минут" });
  await expect(banner).toBeVisible({ timeout: 20_000 });
  // Спрашивали отдельной командой мастера, до показа переключателей.
  const asked = await page.evaluate(() => (window as unknown as W).__setupAsked ?? []);
  expect(asked.length).toBeGreaterThan(0);
  expect(asked.every((a) => a.noticeSeen === false)).toBe(true);
  await banner.getByRole("button", { name: "Смотреть" }).click();
  const held = () => page.evaluate(() => (window as unknown as W).__noticeEventsHeld ?? []);
  await expect.poll(held).toContainEqual({ id: "promo-demo", ev: "clicked" });
  expect(await page.evaluate(() => (window as unknown as W).__noticeEvents ?? [])).toEqual([]);
});
