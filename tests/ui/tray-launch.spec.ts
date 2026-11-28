import { expect, test, type Page } from "@playwright/test";

/** Трей (окно 332x460, Windows): собираем ошибки консоли. */
async function open(page: Page, query = "") {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 332, height: 460 });
  await page.goto(`/mock.html?still&platform=win&view=tray&${query}`);
  await expect(page.getByRole("button", { name: "Тест соединения" })).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => document.fonts.ready);
  return errors;
}

const w = (page: Page) =>
  page.evaluate(() => {
    const x = window as unknown as { __launched?: string[]; __relaunched?: string[] };
    return { __launched: x.__launched, __relaunched: x.__relaunched };
  });

test("трей: ряд запуска - Claude первым, три значка и «Ещё 2»", async ({ page }) => {
  const errors = await open(page);
  const row = page.getByTestId("tray-launch");
  await expect(row).toBeVisible();
  await expect(row.getByText("Открыть через мост")).toBeVisible();
  const names = await row.getByRole("button").evaluateAll((b) => b.map((x) => x.getAttribute("aria-label")));
  expect(names).toEqual([
    "Открыть Claude Desktop через мост",
    "Открыть VS Code через мост",
    "Открыть ChatGPT Codex через мост",
    "Ещё 2 - открыть Clod Helper",
  ]);
  // Слово «Терминал» в трее не нужно (app.spec).
  await expect(page.getByText("Терминал")).toHaveCount(0);
  // Панель целиком в окне.
  const top = await page.locator(".rounded-xl").first().evaluate((el) => el.getBoundingClientRect().top);
  expect(top).toBeGreaterThanOrEqual(0);
  await page.screenshot({ path: "test-results/tray-launch-normal.png" });
  expect(errors).toEqual([]);
});

test("трей: клик по Claude Desktop - запуск и отметка «Открыт»", async ({ page }) => {
  const errors = await open(page);
  const btn = page.getByRole("button", { name: "Открыть Claude Desktop через мост" });
  await btn.click();
  await expect(btn.getByText("Открыт", { exact: true })).toBeVisible();
  expect((await w(page)).__launched).toEqual(["claude-desktop"]);
  await page.screenshot({ path: "test-results/tray-launch-done.png" });
  // Через 2 секунды - обычный вид.
  await expect(btn.getByText("Claude", { exact: true })).toBeVisible({ timeout: 5000 });
  expect(errors).toEqual([]);
});

test("трей: Claude открыт без прокси - вопрос и «Перезапустить»", async ({ page }) => {
  const errors = await open(page, "claudedirect");
  await page.getByRole("button", { name: "Открыть Claude Desktop через мост" }).click();
  await expect(page.getByText("Claude Desktop открыт без прокси. Перезапустить его с прокси?")).toBeVisible();
  await page.screenshot({ path: "test-results/tray-launch-direct.png" });
  await page.getByRole("button", { name: "Перезапустить", exact: true }).click();
  await expect.poll(async () => (await w(page)).__relaunched).toEqual(["claude-desktop"]);
  await expect(page.getByText("открыт без прокси")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("трей: перезапуск не вышел - причина видна текстом", async ({ page }) => {
  const errors = await open(page, "claudedirect&relaunchfail");
  await page.getByRole("button", { name: "Открыть Claude Desktop через мост" }).click();
  await page.getByRole("button", { name: "Перезапустить", exact: true }).click();
  await expect(page.getByText(/не закрылся - закройте его/)).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: мост остановлен - значки неактивны, причина вместо подписи", async ({ page }) => {
  const errors = await open(page);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  const row = page.getByTestId("tray-launch");
  await expect(row.getByText("Сначала запустите мост")).toBeVisible();
  const claude = page.getByRole("button", { name: "Открыть Claude Desktop через мост" });
  await expect(claude).toBeDisabled();
  await expect(page.getByRole("button", { name: "Открыть VS Code через мост" })).toBeDisabled();
  await page.screenshot({ path: "test-results/tray-launch-stopped.png" });
  expect((await w(page)).__launched ?? []).toEqual([]);
  expect(errors).toEqual([]);
});

test("трей: самый тяжёлый случай - всё в окне", async ({ page }) => {
  const errors = await open(page, "cause=silent&notice");
  await expect(page.getByTestId("tray-launch")).toBeVisible();
  await page.getByRole("button", { name: "Тест соединения" }).click();
  await expect(page.getByRole("status").filter({ hasText: "мс" })).toBeVisible();
  const box = await page.locator(".rounded-xl").first().evaluate((el) => {
    const r = el.getBoundingClientRect();
    return { top: r.top, bottom: r.bottom };
  });
  expect(box.top).toBeGreaterThanOrEqual(0);
  expect(box.bottom).toBeLessThanOrEqual(460);
  await page.screenshot({ path: "test-results/tray-launch-heavy.png" });
  expect(errors).toEqual([]);
});

test("трей: ни один прокси не работает - ряда запуска нет, при перебоях он есть", async ({ page }) => {
  const errors = await open(page, "down=all");
  await expect(page.getByTestId("tray-cause")).toBeVisible();
  await expect(page.getByTestId("tray-launch")).toHaveCount(0);
  await page.screenshot({ path: "test-results/tray-launch-down.png" });
  expect(errors).toEqual([]);
  const e2 = await open(page, "cause=silent");
  await expect(page.getByTestId("tray-launch")).toBeVisible();
  expect(e2).toEqual([]);
});

test("трей: длинные имена не из таблицы - последнее слово", async ({ page }) => {
  const errors = await open(page, "longnames");
  const row = page.getByTestId("tray-launch");
  await expect(row.getByText("Desktop", { exact: true })).toBeVisible();
  await expect(row.getByText("Browser", { exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: список приложений обновляется при показе окна", async ({ page }) => {
  const errors = await open(page);
  const row = page.getByTestId("tray-launch");
  await expect(row.getByRole("button", { name: "Ещё 2 - открыть Clod Helper" })).toBeVisible();
  await page.evaluate(() => {
    const w = window as unknown as { __mockApps: { id: string; installed: boolean }[] };
    w.__mockApps.find((a) => a.id === "telegram")!.installed = false;
    w.__mockApps.find((a) => a.id === "custom-1")!.installed = false;
    (window as unknown as { __emit: (e: string, p: unknown) => void }).__emit("tauri://focus", null);
  });
  // Приложений стало три: «Ещё» больше нет.
  await expect(row.getByRole("button", { name: /^Ещё/ })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("трей: повторный клик во время запуска игнорируется, ошибка уходит при скрытии", async ({ page }) => {
  const errors = await open(page, "launchslow&claudedirect");
  const btn = page.getByRole("button", { name: "Открыть VS Code через мост" });
  await btn.click();
  await btn.click({ force: true });
  await expect(btn.getByText("Открыт", { exact: true })).toBeVisible();
  expect((await w(page)).__launched).toEqual(["vscode"]);
  await page.getByRole("button", { name: "Открыть Claude Desktop через мост" }).click();
  await expect(page.getByText("Claude Desktop открыт без прокси. Перезапустить его с прокси?")).toBeVisible();
  await page.evaluate(() => (window as unknown as { __emit: (e: string, p: unknown) => void }).__emit("tauri://blur", null));
  await expect(page.getByText("открыт без прокси")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("трей: короткие имена под значками", async ({ page }) => {
  await open(page);
  const row = page.getByTestId("tray-launch");
  await expect(row.getByText("Codex", { exact: true })).toBeVisible();
  await expect(row.getByText("Claude", { exact: true })).toBeVisible();
});
