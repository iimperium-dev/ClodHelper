import { expect, test, type Page } from "@playwright/test";

/* 1.1.0: уведомление в углу - отсчёт без перерисовок и срок купленного прокси. */

const enc = encodeURIComponent;

async function open(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 372, height: 180 });
  await page.goto(`/mock.html?view=toast&${query}`);
  return errors;
}

const bar = (page: Page) => page.locator("span.origin-left");
const scale = async (page: Page) => {
  const t = await bar(page).evaluate((e) => (e as HTMLElement).style.transform);
  return Number(/scaleX\(([\d.e-]+)\)/.exec(t)?.[1] ?? NaN);
};

test("отсчёт: полоска сжимается через transform, без размытия; под курсором стоит", async ({ page }) => {
  await page.clock.install();
  const errors = await open(page, `n=proxy-down&t=${enc("Прокси не отвечает")}&s=${enc("Мост повторяет подключение")}`);
  await page.clock.runFor(500);
  const card = page.getByRole("group", { name: "Прокси не отвечает" });
  await expect(card).toBeVisible();
  await page.mouse.move(2, 2);
  // Окно прозрачное - размывать за карточкой нечего.
  expect(await card.evaluate((e) => getComputedStyle(e).backdropFilter)).toBe("none");
  // Ширину не трогаем (раскладка на каждом кадре), только scaleX.
  expect(await bar(page).evaluate((e) => (e as HTMLElement).style.width)).toBe("");
  expect(await bar(page).evaluate((e) => (e as HTMLElement).style.transition)).toContain("transform");
  const s0 = await scale(page);
  await page.clock.runFor(6000);
  const s1 = await scale(page);
  expect(s1).toBeLessThan(s0);
  expect(s1).toBeGreaterThan(0.3);
  expect(s1).toBeLessThan(0.7);
  // Курсор над карточкой - отсчёт стоит.
  await card.hover();
  await page.clock.runFor(3000);
  expect(Math.abs((await scale(page)) - s1)).toBeLessThan(0.03);
  // Увели курсор - отсчёт пошёл дальше.
  await page.mouse.move(2, 2);
  await page.clock.runFor(3000);
  expect(await scale(page)).toBeLessThan(s1 - 0.15);
  expect(errors).toEqual([]);
});

test("отсчёт: после неудачной проверки срок продлевается, полоска снова длиннее", async ({ page }) => {
  await page.clock.install();
  await open(page, `n=proxy-down&t=${enc("Прокси не отвечает")}&s=${enc("Мост повторяет подключение")}`);
  await page.clock.runFor(500);
  await expect(page.getByRole("group", { name: "Прокси не отвечает" })).toBeVisible();
  await page.mouse.move(2, 2);
  await page.clock.runFor(10_000);
  const low = await scale(page);
  expect(low).toBeLessThan(0.25);
  await page.getByRole("button", { name: "Проверить" }).click();
  await page.clock.runFor(1000);
  await expect(page.getByText("Пока не отвечает").last()).toBeVisible();
  // Дали минимум 6 с прочитать итог: полоска выросла (6 из 12 с).
  expect(await scale(page)).toBeGreaterThan(low + 0.2);
});
