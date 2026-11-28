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

test("обновление: «Напомнить завтра» закрывает, даже если команды нет", async ({ page }) => {
  await open(page, "n=update-0.9.5&snoozefail");
  await page.getByRole("button", { name: "Напомнить завтра" }).click();
  await expect(page.getByRole("button", { name: "Напомнить завтра" })).toHaveCount(0);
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
