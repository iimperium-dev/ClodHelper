import { expect, test, type Page } from "@playwright/test";

/*
  Мастер, «Готово»: блок «Программа остаётся у часов». Windows - с кнопкой
  «Закрепить значок» (tray_pin), macOS - только текст про строку меню.
  ?pinfail - tray_pin падает (строкой), ?pinmissing - команды нет (строкой, как Tauri).
*/

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  return errors;
}

async function toDone(page: Page, query: string) {
  await page.goto(`/mock.html?still&fresh${query}`);
  const input = page.getByLabel("Строка прокси");
  await expect(input).toBeVisible({ timeout: 20_000 });
  await input.fill("185.68.187.138:8000:user:pass");
  await input.press("Enter");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
}

const pinned = (page: Page) => page.evaluate(() => (window as unknown as { __trayPinned?: boolean }).__trayPinned ?? false);

/** Все картинки внутри блока загрузились (настоящие PNG значков, не битые). */
async function imagesLoaded(page: Page, sel: string, count: number) {
  const imgs = page.locator(sel);
  await expect(imgs).toHaveCount(count);
  const ok = await imgs.evaluateAll((l) => l.map((i) => (i as HTMLImageElement).complete && (i as HTMLImageElement).naturalWidth > 0));
  expect(ok).toEqual(Array(count).fill(true));
}

test("Windows: блок виден, «Закрепить значок» вызывает tray_pin и меняется на «Закреплено»", async ({ page }) => {
  const errors = collectErrors(page);
  await toDone(page, "&platform=win");
  await expect(page.getByText("Программа остаётся у часов:")).toBeVisible();
  await expect(page.getByText("Значок может спрятаться под")).toBeVisible();
  const legend = page.getByRole("list", { name: "Цвет значка" });
  await expect(legend.getByText("работает")).toBeVisible();
  await expect(legend.getByText("перебои")).toBeVisible();
  await expect(legend.getByText("остановлен")).toBeVisible();
  // В легенде три настоящих значка, на рисунке панели задач - наш.
  await imagesLoaded(page, '[role="list"][aria-label="Цвет значка"] img', 3);
  await expect(page.getByRole("img", { name: /после стрелки, перед значками сети и звука/ })).toBeVisible();
  await page.screenshot({ path: "test-results/wizard-tray-win.png" });
  const btn = page.getByRole("button", { name: "Закрепить значок" });
  expect(await pinned(page)).toBe(false);
  await btn.click();
  // Кнопка не disabled: фокус остаётся на ней.
  await expect(page.getByRole("button", { name: "Закрепляю…" })).toHaveAttribute("aria-disabled", "true");
  const done = page.getByRole("button", { name: "Закреплено" });
  await expect(done).toHaveAttribute("aria-disabled", "true");
  await expect(done).toBeFocused();
  expect(await pinned(page)).toBe(true);
  expect(errors).toEqual([]);
});

test("Windows: ?pinfail - «Не вышло» и ручной способ, фокус на «Открыть Clod Helper»", async ({ page }) => {
  const errors = collectErrors(page);
  await toDone(page, "&platform=win&pinfail");
  await page.getByRole("button", { name: "Закрепить значок" }).click();
  await expect(page.getByText("Не вышло. Перетащите значок из-под стрелки на панель задач.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Закрепить значок" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeFocused();
  expect(await pinned(page)).toBe(false);
  expect(errors).toEqual([]);
});

test("Windows: ?pinmissing - команды нет, без «Не вышло», спокойный ручной способ", async ({ page }) => {
  const errors = collectErrors(page);
  await toDone(page, "&platform=win&pinmissing");
  await page.getByRole("button", { name: "Закрепить значок" }).click();
  await expect(page.getByText("Если значка не видно, перетащите его из-под")).toBeVisible();
  await expect(page.getByText("Не вышло")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Закрепить значок" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeFocused();
  await page.screenshot({ path: "test-results/wizard-tray-nocmd.png" });
  expect(await pinned(page)).toBe(false);
  expect(errors).toEqual([]);
});

test("macOS: без кнопки, текст про строку меню, значки для тёмной строки", async ({ page }) => {
  const errors = collectErrors(page);
  await toDone(page, "");
  await expect(page.getByText("Программа остаётся в строке меню:")).toBeVisible();
  await expect(page.getByText("может спрятаться")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Закрепить значок" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeVisible();
  await imagesLoaded(page, '[role="list"][aria-label="Цвет значка"] img', 3);
  await page.screenshot({ path: "test-results/wizard-tray-mac.png" });
  expect(errors).toEqual([]);
});
