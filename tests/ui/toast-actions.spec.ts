import { expect, test, type Page } from "@playwright/test";

const T = encodeURIComponent("Прокси не отвечает");
const S = encodeURIComponent("Claude и приложения из списка сейчас без связи");

/** Открыть уведомление в углу, собрать ошибки консоли. */
async function open(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 372, height: 180 });
  await page.goto(`/mock.html?view=toast&${query}`);
  return errors;
}

test("обновление: две кнопки, «Напомнить завтра» просит не напоминать и закрывает", async ({ page }) => {
  const errors = await open(page, "n=update-0.9.5");
  await expect(page.getByRole("button", { name: "Обновить" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("button", { name: "Напомнить завтра" })).toBeVisible();
  await page.getByRole("button", { name: "Напомнить завтра" }).click();
  await expect(page.getByRole("button", { name: "Напомнить завтра" })).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as { __snoozed?: number[] }).__snoozed?.length)).toBe(1);
  expect(await page.evaluate(() => (window as unknown as { __toastOpened?: unknown[] }).__toastOpened ?? [])).toEqual([]);
  expect(errors).toEqual([]);
});

test("обновление: «Напомнить завтра» не вышло - окно остаётся, причина видна", async ({ page }) => {
  await open(page, "n=update-0.9.5&snoozefail");
  await page.getByRole("button", { name: "Напомнить завтра" }).click();
  await expect(page.getByRole("status")).toHaveText(/Не получилось отложить/);
  await expect(page.getByText("Не получилось отложить")).toHaveCount(2);
  await expect(page.getByRole("button", { name: "Напомнить завтра" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Обновить" })).toBeVisible();
});

test("обновление: «Обновить» открывает окно обновления", async ({ page }) => {
  await open(page, "n=update-0.9.5");
  await page.getByRole("button", { name: "Обновить" }).click();
  await expect(page.getByRole("button", { name: "Обновить" })).toHaveCount(0);
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __toastOpened?: string[] }).__toastOpened ?? []))
    .toEqual(["update-0.9.5"]);
});

test("прокси не отвечает: проверка со спиннером, прокси не ожил - есть «Открыть»", async ({ page }) => {
  const errors = await open(page, `n=proxy-down&t=${T}&s=${S}`);
  await expect(page.getByText("Прокси не отвечает", { exact: true })).toBeVisible({ timeout: 20_000 });
  await page.getByRole("button", { name: "Проверить" }).click();
  await expect(page.getByRole("button", { name: "Проверяю…" })).toBeDisabled();
  await expect(page.getByText("Пока не отвечает").last()).toBeVisible();
  await expect(page.getByRole("status")).toHaveText("Пока не отвечает");
  await expect(page.getByRole("button", { name: "Ещё раз" })).toBeVisible();
  await page.getByRole("button", { name: "Открыть" }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __toastOpened?: string[] }).__toastOpened ?? []))
    .toEqual(["proxy-down"]);
  expect(errors).toEqual([]);
});

test("прокси не отвечает: прокси ожил - «Снова работает» и уведомление уходит само", async ({ page }) => {
  // Часы страницы - свои: 3 с автоскрытия проматываем, а не ждём.
  await page.clock.install();
  const errors = await open(page, `n=proxy-down&t=${T}&s=${S}&testok`);
  await page.clock.runFor(1000);
  await page.getByRole("button", { name: "Проверить" }).click();
  await page.clock.runFor(1000);
  await expect(page.getByText("Можно продолжать работу")).toBeVisible();
  await expect(page.getByText("Прокси снова работает", { exact: true })).toBeVisible();
  // Через 3 с карточка уходит сама (пока курсор над ней, отсчёт стоит - уводим мышь).
  await page.mouse.move(2, 2);
  await page.clock.runFor(4000);
  await expect(page.getByText("Можно продолжать работу")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("прокси не отвечает: запасной ожил, но запрос через мост не прошёл - «Пока не отвечает»", async ({ page }) => {
  await open(page, `n=proxy-down&t=${T}&s=${S}`);
  await page.getByRole("button", { name: "Проверить" }).click();
  await expect(page.getByText("Пока не отвечает").last()).toBeVisible();
  await expect(page.getByText("Прокси снова работает")).toHaveCount(0);
});

test("обновление: «Обновить», а затем Esc во время ухода - открывается окно обновления", async ({ page }) => {
  await open(page, "n=update-0.9.5");
  await page.getByRole("button", { name: "Обновить" }).click();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Обновить" })).toHaveCount(0);
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __toastOpened?: string[] }).__toastOpened ?? []))
    .toEqual(["update-0.9.5"]);
});

test("прокси работает снова: без кнопок, Esc закрывает", async ({ page }) => {
  const errors = await open(page, `n=proxy-back&t=${encodeURIComponent("Прокси снова работает")}&s=${encodeURIComponent("Сбой длился 4 мин")}`);
  await expect(page.getByText("Сбой длился 4 мин")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("button", { name: "Проверить" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Напомнить завтра" })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByText("Сбой длился 4 мин")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("прокси не отвечает: кнопки не двигаются, совет после неудачи, высота карточки стабильна", async ({ page }) => {
  await open(page, `n=proxy-down&t=${T}&s=${S}`);
  const check = page.getByRole("button", { name: "Проверить" });
  const openBtn = page.getByRole("button", { name: "Открыть Clod Helper" });
  await expect(check).toBeVisible({ timeout: 20_000 });
  await page.waitForTimeout(500);
  const card = page.getByRole("group").first();
  const h0 = (await card.boundingBox())!.height;
  const c0 = await check.boundingBox();
  const o0 = await openBtn.boundingBox();
  await check.click();
  await expect(page.getByRole("button", { name: "Проверяю…" })).toBeDisabled();
  expect(Math.abs((await openBtn.boundingBox())!.x - o0!.x)).toBeLessThan(1);
  await expect(page.getByText("Пока не отвечает").last()).toBeVisible();
  await expect(page.getByText("напишите продавцу прокси")).toBeVisible();
  const c1 = await page.getByRole("button", { name: "Ещё раз" }).boundingBox();
  expect(Math.abs(c1!.x - c0!.x)).toBeLessThan(1);
  expect(Math.abs(c1!.width - c0!.width)).toBeLessThan(1);
  expect(Math.abs((await openBtn.boundingBox())!.x - o0!.x)).toBeLessThan(1);
  expect(Math.abs((await card.boundingBox())!.height - h0)).toBeLessThan(1);
  // Карточка с отступом помещается в окно 372x180.
  expect(h0 + 32).toBeLessThanOrEqual(180);
});

test("прокси ожил: на месте кнопок строка «Снова работает», ряд держит высоту", async ({ page }) => {
  await open(page, `n=proxy-down&t=${T}&s=${S}&testok`);
  const check = page.getByRole("button", { name: "Проверить" });
  await expect(check).toBeVisible({ timeout: 20_000 });
  const card = page.getByRole("group").first();
  // Расстояние от ряда до низа карточки не меняется (подпись над ним может стать короче).
  const gap = async (el: ReturnType<Page["locator"]>) => {
    const b = (await el.boundingBox())!;
    const c = (await card.boundingBox())!;
    return c.y + c.height - (b.y + b.height);
  };
  const g0 = await gap(check);
  await check.click();
  const done = page.locator("p", { hasText: "Снова работает" });
  await expect(done).toBeVisible();
  await page.waitForTimeout(400);
  expect(Math.abs((await gap(done)) - g0)).toBeLessThan(8);
});
