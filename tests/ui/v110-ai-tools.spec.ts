import { expect, test, type Page } from "@playwright/test";

/*
  1.1.0: AI-редакторы Cursor и Windsurf (после переименования - Devin Desktop)
  в «Приложениях» - встроенные строки, как VS Code: папка AI, запуск через
  мост, по умолчанию через прокси только AI-сайты. Стенд: ?aitools.
*/

async function open(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto(`/mock.html?still&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => document.fonts.ready);
  return errors;
}

async function go(page: Page, label: string) {
  await page.getByRole("tab", { name: label }).click();
  await expect(page.getByRole("heading", { level: 1, name: label })).toBeVisible({ timeout: 15_000 });
}

const aiFolder = (page: Page) => page.locator('section[data-drop-folder="ai"]');

for (const platform of ["win", "mac"] as const) {
  test(`${platform}: Cursor и Devin Desktop - в папке AI, открываются через мост`, async ({ page }) => {
    const errors = await open(page, `aitools${platform === "win" ? "&platform=win" : ""}`);
    await go(page, "Приложения");
    const folder = aiFolder(page);
    for (const id of ["cursor", "windsurf"]) {
      await expect(folder.locator(`[data-app-id="${id}"]`)).toBeVisible();
    }
    const cursor = folder.locator('[data-app-id="cursor"]');
    await expect(cursor.getByText("Cursor", { exact: true })).toBeVisible();
    await expect(cursor.getByText("Откроется через мост")).toBeVisible();
    await expect(folder.locator('[data-app-id="windsurf"]').getByText("Devin Desktop", { exact: true })).toBeVisible();

    await cursor.getByRole("button", { name: "Открыть" }).click();
    await expect
      .poll(() => page.evaluate(() => (window as unknown as { __launched?: string[] }).__launched ?? []))
      .toContain("cursor");
    await page.screenshot({ path: `test-results/v110-ai-tools-${platform}.png`, fullPage: true });
    expect(errors).toEqual([]);
  });
}

test("настройки Cursor: свой прокси и по умолчанию только AI-сайты", async ({ page }) => {
  const errors = await open(page, "aitools&platform=win");
  await go(page, "Приложения");
  await page.getByRole("button", { name: "Настройки - Cursor" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText("Прокси", { exact: true })).toBeVisible();
  await expect(dialog.getByText("Весь трафик через прокси")).toBeVisible();
  await expect(dialog.getByRole("switch", { name: "Весь трафик через прокси" })).not.toBeChecked();
  // Защиты от утечек и Claude Code у редактора нет - это строки других приложений.
  await expect(dialog.getByText("Не пускать мимо прокси")).toHaveCount(0);
  await expect(dialog.getByText("Claude Code в терминале и VS Code")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("без Cursor и Windsurf на компьютере строк нет", async ({ page }) => {
  await open(page, "platform=win");
  await go(page, "Приложения");
  await expect(page.locator('[data-app-id="cursor"]')).toHaveCount(0);
  await expect(page.locator('[data-app-id="windsurf"]')).toHaveCount(0);
});
