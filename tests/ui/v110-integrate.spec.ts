import { expect, test, type Page } from "@playwright/test";

/*
  Стыки групп 1.1.0 на стенде.
  - «Обзор», «Исправить» упёрлось в антивирус (?notask&taskfail=denied):
    рядом с текстом ошибки - «Безопасность Windows», как в мастере и «Настройках».
    Другая ошибка - без кнопки; на Mac кнопки нет.
*/

type W = Window & { __winSecurity?: number[] };

const winSecurityCalls = (page: Page) =>
  page.evaluate(() => ((window as unknown as W).__winSecurity ?? []).length);

test("«Обзор»: Планировщику мешает антивирус - «Безопасность Windows»", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win&notask&taskfail=denied");
  await page.getByRole("button", { name: "Исправить" }).click({ timeout: 20_000 });
  await expect(page.getByText("её блокирует антивирус")).toBeVisible();
  await page.getByRole("button", { name: "Безопасность Windows" }).click();
  expect(await winSecurityCalls(page)).toBe(1);
});

test("«Обзор»: другая ошибка Планировщика - без «Безопасность Windows»", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win&notask&taskfail");
  await page.getByRole("button", { name: "Исправить" }).click({ timeout: 20_000 });
  await expect(page.getByText("Планировщик заданий отказал")).toBeVisible();
  await expect(page.getByRole("button", { name: "Безопасность Windows" })).toHaveCount(0);
});

test("«Обзор», macOS: кнопки Windows нет и при тексте про антивирус", async ({ page }) => {
  await page.goto("/mock.html?still&platform=mac&notask&taskfail=denied");
  await page.getByRole("button", { name: "Исправить" }).click({ timeout: 20_000 });
  await expect(page.getByText("её блокирует антивирус")).toBeVisible();
  await expect(page.getByRole("button", { name: "Безопасность Windows" })).toHaveCount(0);
});
