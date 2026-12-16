import { expect, test, type Page } from "@playwright/test";

/*
  «Обновить Claude» в окне Claude Desktop (только macOS): встроенный обновлятор
  Claude на Маке идёт мимо прокси, и защита от утечек его сбрасывает. Clod
  Helper качает новую версию через мост и ставит сам. ?claudeupdated - уже
  последняя, ?claudeupdatefail - проверка подписи не прошла.
*/

async function openClaude(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto(`/mock.html?still${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Приложения" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Приложения" })).toBeVisible({ timeout: 15_000 });
  await page.getByText("Claude Desktop", { exact: true }).first().hover();
  await page.getByRole("button", { name: "Настройки - Claude Desktop" }).click();
  return { errors, section: page.getByRole("dialog").getByTestId("claude-update") };
}

test("mac: есть новая версия - «Обновить» качает, ставит и открывает Claude", async ({ page }) => {
  const { errors, section } = await openClaude(page, "");
  await expect(section.getByText("Есть версия 19.28495.1, у вас 4.16336.0")).toBeVisible();
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText(/Скачиваю: \d+ МБ из 427 МБ|Проверяю подпись Anthropic|Ставлю новую версию/).first()).toBeVisible();
  await expect(section.getByText("Claude обновлён до 19.28495.1 и открыт через прокси")).toBeVisible();
  await expect(section.getByRole("button", { name: "Обновить" })).toBeDisabled();
  expect(await page.evaluate(() => (window as unknown as { __claudeUpdates?: number }).__claudeUpdates)).toBe(1);
  await page.screenshot({ path: "test-results/claude-update.png" });
  expect(errors).toEqual([]);
});

test("mac: уже последняя версия - кнопка неактивна", async ({ page }) => {
  const { errors, section } = await openClaude(page, "&claudeupdated");
  await expect(section.getByText("У вас последняя версия (19.28495.1)")).toBeVisible();
  await expect(section.getByRole("button", { name: "Обновить" })).toBeDisabled();
  expect(errors).toEqual([]);
});

test("mac: подпись не прошла - причина видна, Claude не тронут", async ({ page }) => {
  const { section } = await openClaude(page, "&claudeupdatefail");
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText(/не прошёл проверку \(подписан не Anthropic\)/)).toBeVisible();
  await expect(section.getByRole("button", { name: "Обновить" })).toBeEnabled();
  expect(await page.evaluate(() => (window as unknown as { __claudeUpdates?: number }).__claudeUpdates)).toBeUndefined();
});

test("windows: раздела обновления Claude нет", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&platform=win");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Приложения" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Приложения" })).toBeVisible({ timeout: 15_000 });
  await page.getByText("Claude Desktop", { exact: true }).first().hover();
  await page.getByRole("button", { name: "Настройки - Claude Desktop" }).click();
  await expect(page.getByRole("dialog").getByText("Claude Code в терминале и VS Code")).toBeVisible();
  await expect(page.getByTestId("claude-update")).toHaveCount(0);
});
