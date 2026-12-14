import { expect, test, type Page } from "@playwright/test";

/*
  1.1.0, честные тексты и запасные кнопки.
  - Пауза: Claude Desktop держит фиксированный прокси моста, защита от утечек
    закрывает прямой выход к Claude и Telegram. Им «напрямую» не обещаем.
    Стенд по умолчанию: политика Claude стоит, защита закрывает Claude;
    ?guard=off|tg|all, ?nopolicy, ?cutfail - другие сочетания.
*/

async function open(page: Page, query = "", size = { width: 800, height: 600 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?still&platform=win&${query}`);
  return errors;
}

const pauseButton = (page: Page) => page.getByRole("button", { name: "Поставить мост на паузу" });
const menu = (page: Page) => page.getByRole("menu", { name: "Пауза моста" });

async function pauseUntilOn(page: Page) {
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 5000 });
}

// ── Пауза ────────────────────────────────────────────────────────────

test("пауза: Claude под защитой - меню честно говорит, что он не будет работать", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText(
    "Claude на паузе работать не будет - он настроен только через мост. Остальное пойдёт напрямую",
  );
  await expect(menu(page)).not.toContainText("Telegram");
  await expect(menu(page)).not.toContainText("Приложения пойдут напрямую");
  expect(errors).toEqual([]);
});

test("пауза: Claude и Telegram под защитой - оба в меню, в шапке и без «напрямую»", async ({ page }) => {
  const errors = await open(page, "guard=all");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText(
    "Claude и Telegram на паузе работать не будут - они настроены только через мост. Остальное пойдёт напрямую",
  );
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 5000 });
  const sub = page.getByText("Claude и Telegram без связи", { exact: true });
  await expect(sub).toBeVisible();
  // Одной строкой под заголовком.
  expect((await sub.boundingBox())!.height).toBeLessThan(22);
  await expect(page.getByText("Приложения идут напрямую")).toHaveCount(0);
  // Боковая панель тоже не обещает «напрямую».
  await page.getByRole("button", { name: "Развернуть панель" }).click();
  await expect(page.getByText("пока не включите")).toBeVisible();
  await expect(page.getByText("приложения напрямую")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("пауза: только политика Claude Desktop (без защиты) - называем именно его", async ({ page }) => {
  const errors = await open(page, "guard=off");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Claude Desktop на паузе работать не будет - он настроен только через мост");
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByText("Claude Desktop без связи", { exact: true })).toBeVisible({ timeout: 5000 });
  expect(errors).toEqual([]);
});

test("пауза: только Telegram под защитой", async ({ page }) => {
  const errors = await open(page, "guard=tg&nopolicy");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Telegram на паузе работать не будет - он настроен только через мост");
  await expect(menu(page)).not.toContainText("Claude");
  expect(errors).toEqual([]);
});

test("пауза: ничего не настроено только через мост - прежнее «напрямую»", async ({ page }) => {
  const errors = await open(page, "guard=off&nopolicy");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Приложения пойдут напрямую, без прокси");
  await expect(menu(page)).not.toContainText("работать не будет");
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByText("Приложения идут напрямую")).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("без связи")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("пауза: статусы не читаются - подписи прежние, без ошибок", async ({ page }) => {
  const errors = await open(page, "cutfail");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Приложения пойдут напрямую, без прокси");
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByText("Приложения идут напрямую")).toBeVisible({ timeout: 5000 });
  expect(errors).toEqual([]);
});

test("пауза: пока мост работает и к паузе не тянутся, защиту не опрашиваем", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  const calls = () => page.evaluate(() => ((window as unknown as { __cutCalls?: string[] }).__cutCalls ?? []).length);
  // Окно снова в фокусе - тоже не повод: живая проверка защиты стучится к Claude.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.waitForTimeout(400);
  expect(await calls()).toBe(0);
  // Навели на паузу - спросили заранее, к открытию меню ответ готов.
  await pauseButton(page).hover();
  await expect.poll(calls).toBeGreaterThan(0);
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Claude на паузе работать не будет");
  expect(errors).toEqual([]);
});

test("пауза кончилась, мост не поднялся: кто без связи, жёлтым", async ({ page }) => {
  const errors = await open(page, "paused=15&pauseover=1&guard=all");
  await expect(page.getByRole("heading", { name: "Пауза кончилась" })).toBeVisible({ timeout: 20_000 });
  const sub = page.getByText("Claude и Telegram без связи - запустите мост");
  await expect(sub).toBeVisible();
  await expect(sub).toHaveClass(/text-vb-warn/);
  expect(errors).toEqual([]);
});

test("пауза с таймером: в шапке отсчёт, а не «без связи»", async ({ page }) => {
  const errors = await open(page, "guard=all");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "На 15 минут" }).click();
  await expect(page.getByText("Включится сам через 15 мин")).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("без связи")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("мост остановлен (не пауза): та же честная подпись", async ({ page }) => {
  const errors = await open(page, "nopause&guard=all");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост остановлен" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Claude и Telegram без связи", { exact: true })).toBeVisible();
  expect(errors.filter((e) => !/unknown command|Failed to load resource/.test(e))).toEqual([]);
});

// ── Трей ─────────────────────────────────────────────────────────────

const TRAY = { width: 332, height: 460 };

test("трей: вопрос перед остановкой и подпись после - кто без связи", async ({ page }) => {
  const errors = await open(page, "view=tray&guard=all", TRAY);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  const q = page.getByTestId("tray-stop-confirm");
  await expect(q).toContainText("Остановить мост? Claude и Telegram останутся без связи, остальное пойдёт напрямую.");
  await q.getByRole("button", { name: "Остановить", exact: true }).click();
  await expect(page.getByText("Мост остановлен")).toBeVisible({ timeout: 5000 });
  const sub = page.getByText("Claude и Telegram без связи");
  await expect(sub).toBeVisible();
  // Не обрезана: переносится целиком.
  expect(await sub.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  await expect(page.getByText("приложения без прокси")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("трей: ничего не настроено только через мост - прежние тексты", async ({ page }) => {
  const errors = await open(page, "view=tray&guard=off&nopolicy", TRAY);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  const q = page.getByTestId("tray-stop-confirm");
  await expect(q).toContainText("Claude и другие приложения останутся без прокси");
  await q.getByRole("button", { name: "Остановить", exact: true }).click();
  await expect(page.getByText("Мост остановлен")).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("приложения без прокси")).toBeVisible();
  expect(errors).toEqual([]);
});

// ── Проверка по шагам ────────────────────────────────────────────────

async function runChecks(page: Page, query: string) {
  const errors = await open(page, query, { width: 760, height: 600 });
  await page.getByRole("button", { name: "Claude не работает?" }).click({ timeout: 20_000 });
  const dialog = page.getByRole("dialog", { name: "Проверка по шагам" });
  await expect(dialog.getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 15_000 });
  return { errors, bridge: dialog.locator('[data-step="bridge"]') };
}

test("проверка по шагам: мост на паузе, Claude под защитой - «без связи», а не «без прокси»", async ({ page }) => {
  const { errors, bridge } = await runChecks(page, "paused=15");
  await expect(bridge).toHaveAttribute("data-state", "bad");
  await expect(bridge).toContainText("а Claude настроен только через мост, поэтому сейчас он без связи");
  await expect(bridge).not.toContainText("идёт без прокси");
  expect(errors).toEqual([]);
});

test("проверка по шагам: мост на паузе, ничего не настроено - прежняя причина", async ({ page }) => {
  const { errors, bridge } = await runChecks(page, "paused=15&guard=off&nopolicy");
  await expect(bridge).toContainText("Вы поставили мост на паузу, поэтому Claude идёт без прокси.");
  expect(errors).toEqual([]);
});
