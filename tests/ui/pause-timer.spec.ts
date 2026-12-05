import { expect, test, type Page } from "@playwright/test";

/*
  Пауза моста на время («Обзор»): меню у кнопки паузы, отсчёт в шапке,
  «Запустить» и «+15 мин», возврат к «Мост активен» по истечении.
*/

type Win = { __pauseFinish: () => void; __pauseCalls: (number | null)[] };

async function open(page: Page, query = "", size = { width: 800, height: 600 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?still&platform=win&${query}`);
  return errors;
}

const pauseButton = (page: Page) => page.getByRole("button", { name: "Поставить мост на паузу" });

test("меню паузы открывается и закрывается Esc", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(page.getByRole("menu", { name: "Пауза моста" })).toBeVisible();
  await expect(page.getByText("Приложения пойдут напрямую")).toBeVisible();
  await expect(page.getByRole("menuitem")).toHaveCount(3);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toHaveCount(0);
  // Клик мимо тоже закрывает.
  await pauseButton(page).click();
  await expect(page.getByRole("menu")).toBeVisible();
  await page.mouse.click(40, 560);
  await expect(page.getByRole("menu")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("«На 15 минут»: мост стоит, в шапке отсчёт; время вышло - мост снова активен", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "На 15 минут" }).click();
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Включится сам через 15 мин")).toBeVisible();
  await expect(page.getByRole("button", { name: "Запустить" })).toBeVisible();
  await expect(page.getByRole("button", { name: "+15 мин - продлить паузу" })).toBeVisible();
  await page.evaluate(() => (window as unknown as Win).__pauseFinish());
  await expect(page.getByRole("heading", { name: "Мост активен" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Включится сам")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("«+15 мин» продлевает, «Запустить» отменяет отсчёт", async ({ page }) => {
  const errors = await open(page, "paused=15");
  await expect(page.getByText("Включится сам через 15 мин")).toBeVisible({ timeout: 20_000 });
  await page.getByRole("button", { name: "+15 мин - продлить паузу" }).click();
  await expect(page.getByText("Включится сам через 30 мин")).toBeVisible({ timeout: 5000 });
  await page.getByRole("button", { name: "Запустить" }).click();
  await expect(page.getByRole("heading", { name: "Мост активен" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Включится сам")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "+15 мин - продлить паузу" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("«Пока не включу»: без отсчёта и без «+15 мин»", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Приложения идут напрямую")).toBeVisible();
  await expect(page.getByText("Включится сам")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "+15 мин - продлить паузу" })).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as Win).__pauseCalls)).toEqual([null]);
  expect(errors).toEqual([]);
});

test("?paused=15: отсчёт виден сразу после открытия окна", async ({ page }) => {
  const errors = await open(page, "paused=15");
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Включится сам через 15 мин")).toBeVisible();
  await page.getByRole("button", { name: "Развернуть панель" }).click();
  await expect(page.getByText("включится через 15 мин")).toBeVisible();
  expect(errors).toEqual([]);
});

test("окно 760x600: меню не выходит за край, отсчёт помещается", async ({ page }) => {
  const errors = await open(page, "", { width: 760, height: 600 });
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  const menu = page.getByRole("menu", { name: "Пауза моста" });
  await expect(menu).toBeVisible();
  const box = (await menu.boundingBox())!;
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(760);
  await expect(page.getByText("Включится сам", { exact: false })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("повторный клик по кнопке паузы закрывает меню, Esc возвращает фокус на кнопку", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(page.getByRole("menu")).toBeVisible();
  await pauseButton(page).click();
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(pauseButton(page)).toHaveAttribute("aria-expanded", "false");
  await pauseButton(page).click();
  await expect(page.getByRole("menu")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(pauseButton(page)).toBeFocused();
  // Клик мимо: фокус тоже возвращается на кнопку.
  await pauseButton(page).click();
  await expect(page.getByRole("menu")).toBeVisible();
  await page.mouse.click(790, 300);
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(pauseButton(page)).toBeFocused();
  expect(errors).toEqual([]);
});

test("после выбора в меню фокус на «Запустить»", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "На 1 час" }).click();
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByRole("button", { name: "Запустить" })).toBeFocused();
  expect(errors).toEqual([]);
});

test("отсчёт идёт вместе со временем (часы страницы)", async ({ page }) => {
  await page.clock.install();
  const errors = await open(page, "paused=15");
  await expect(page.getByText("Включится сам через 15 мин")).toBeVisible({ timeout: 20_000 });
  await page.clock.fastForward(5 * 60_000);
  await expect(page.getByText("Включится сам через 10 мин")).toBeVisible();
  await page.clock.fastForward(9 * 60_000 + 20_000);
  await expect(page.getByText("Включится сам с минуты на минуту")).toBeVisible();
  expect(errors).toEqual([]);
});

test("срок вышел, мост не поднялся: «Не включился сам», без «+15 мин»", async ({ page }) => {
  const errors = await open(page, "paused=15&pauseover=1");
  await expect(page.getByRole("heading", { name: "Пауза кончилась" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Приложения идут без прокси - запустите мост")).toBeVisible();
  await expect(page.getByRole("button", { name: "Запустить" })).toBeVisible();
  await expect(page.getByRole("button", { name: "+15 мин - продлить паузу" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("запуск не из окна (событие паузы не пришло): пауза пропадает, когда мост работает", async ({ page }) => {
  const errors = await open(page, "paused=15");
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 20_000 });
  // Мост поднят снаружи: стенд меняет статус, события bridge-pause нет.
  await page.evaluate(() => (window as unknown as { __bridgeUpQuiet: () => void }).__bridgeUpQuiet());
  // Окно снова показали - статус перечитывается сразу.
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await expect(page.getByRole("heading", { name: "Мост активен" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Включится сам")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("программа без команд паузы: мост всё равно останавливается, строка про недоступную паузу", async ({ page }) => {
  const errors = await open(page, "nopause");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "На 15 минут" }).click();
  await expect(page.getByRole("heading", { name: "Мост остановлен" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Пауза на время пока недоступна")).toBeVisible();
  await expect(page.getByText("unknown command")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Запустить" })).toBeVisible();
  await page.getByRole("button", { name: "Запустить" }).click();
  await expect(page.getByRole("heading", { name: "Мост активен" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Пауза на время пока недоступна")).toHaveCount(0);
  // «Пока не включу» - тихо, без пояснения.
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост остановлен" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Пауза на время пока недоступна")).toHaveCount(0);
  expect(errors.filter((e) => !/unknown command|Failed to load resource/.test(e))).toEqual([]);
});
