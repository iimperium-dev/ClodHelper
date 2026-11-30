import { expect, test } from "@playwright/test";

/*
  Строка «Через прокси сейчас ничего не идёт» на Обзоре (стенд mock.html):
  ?idle - ничего не включено, ?idle&noclaude - и Claude Desktop не установлен.
*/

test("ничего не включено - строка видна, «Включить Claude Desktop» её убирает", async ({ page }) => {
  await page.goto("/mock.html?still&idle");
  const notice = page.getByTestId("idle-notice");
  await expect(notice).toContainText("Через прокси сейчас ничего не идёт", { timeout: 20_000 });
  await notice.getByRole("button", { name: "Включить Claude Desktop" }).click();
  await expect(notice).toHaveCount(0);
  await expect(page.getByTestId("idle-done")).toContainText("перезапустите", { timeout: 10_000 });
});

test("Claude Desktop не установлен - нет его кнопки, «Добавить браузер» ведёт в приложения", async ({ page }) => {
  await page.goto("/mock.html?still&idle&noclaude");
  const notice = page.getByTestId("idle-notice");
  await expect(notice).toBeVisible({ timeout: 20_000 });
  await expect(notice.getByRole("button", { name: "Включить Claude Desktop" })).toHaveCount(0);
  await expect(notice.getByRole("button", { name: "Выбрать сайты" })).toBeVisible();
  await notice.getByRole("button", { name: "Добавить браузер" }).click();
  await expect(page.getByRole("heading", { name: "Приложения" }).first()).toBeVisible();
});

test("что-то включено - строки нет", async ({ page }) => {
  await page.goto("/mock.html?still");
  await expect(page.getByText("Мост активен")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByTestId("idle-notice")).toHaveCount(0);
});
