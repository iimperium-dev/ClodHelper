import { expect, test, type Page } from "@playwright/test";

/*
  «Обзор»: ряд «Приложения сейчас» - запущенные приложения из списка,
  мимо прокси - помечены и первыми; клик ведёт в «Приложения».
*/

async function open(page: Page, query = "") {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize({ width: 760, height: 600 });
  await page.goto(`/mock.html?still&platform=win&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  return errors;
}

const row = (page: Page) => page.getByTestId("who-uses-proxy");

test("ряд: Claude Desktop с числом, Chrome с перехватом помечен и первый", async ({ page }) => {
  const errors = await open(page);
  const chips = row(page).getByTestId("who-chip");
  await expect(chips).toHaveCount(4);
  await expect(chips.first()).toHaveAccessibleName(/Google Chrome: Расширение FoxyProxy в браузере забирает прокси себе/);
  await expect(chips.first()).toHaveAttribute("data-warn", "1");
  const claude = chips.filter({ hasText: "Claude Desktop" });
  await expect(claude).toContainText("6");
  await expect(claude).toHaveAccessibleName(/через прокси, 6 соединений/);
  await expect(row(page).getByText("Расширение FoxyProxy в браузере забирает прокси себе")).toBeVisible();
  await expect(row(page).getByRole("button", { name: "Настроить Google Chrome" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("клик по приложению ведёт в «Приложения»", async ({ page }) => {
  await open(page);
  await row(page).getByTestId("who-chip").filter({ hasText: "Claude Desktop" }).click();
  await expect(page.getByRole("heading", { name: "Приложения" })).toBeVisible();
});

test("ошибка запроса: «Повторить» возвращает ряд", async ({ page }) => {
  const errors = await open(page, "trafficfail");
  await expect(row(page).getByText("Не удалось узнать, кто подключён")).toBeVisible();
  await page.evaluate(() => ((window as unknown as { __trafficFailOff: boolean }).__trafficFailOff = true));
  await row(page).getByRole("button", { name: "Повторить" }).click();
  await expect(row(page).getByTestId("who-chip").first()).toBeVisible();
  await expect(row(page).getByText("Не удалось узнать")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("никто не запущен: одна тихая строка", async ({ page }) => {
  await open(page, "noapps");
  await expect(row(page).getByText("Приложения из списка сейчас не запущены")).toBeVisible();
  await expect(row(page).getByTestId("who-chip")).toHaveCount(0);
});

test("список приложений не перечитывается при каждом опросе соединений", async ({ page }) => {
  await page.clock.install();
  await open(page);
  await expect(row(page).getByTestId("who-chip").first()).toBeVisible();
  const calls = () => page.evaluate(() => (window as unknown as { __appsListCalls: number }).__appsListCalls);
  const before = await calls();
  await page.clock.fastForward(16_000);
  await expect(row(page).getByTestId("who-chip").first()).toBeVisible();
  expect(await calls()).toBe(before);
});
