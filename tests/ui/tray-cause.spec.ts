import { expect, test, type Page } from "@playwright/test";

/** Трей (окно 332x404, Windows): собираем ошибки консоли. */
async function open(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 332, height: 404 });
  await page.goto(`/mock.html?still&platform=win&view=tray&${query}`);
  await expect(page.getByRole("button", { name: "Тест соединения" })).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => document.fonts.ready);
  return errors;
}

test("трей: ни один прокси не отвечает - заголовок и кнопка", async ({ page }) => {
  const errors = await open(page, "down=all");
  await expect(page.getByText(/Прокси не отвечают?$/).first()).toBeVisible();
  await expect(page.getByText("Мост активен")).toHaveCount(0);
  await expect(page.getByText("началось только что")).toBeVisible();
  const card = page.getByTestId("tray-cause");
  await expect(card).toBeVisible();
  await expect(card.getByText(/без связи/)).toBeVisible();
  await expect(card.getByRole("button")).toHaveCount(1);
  await expect(card.getByRole("button", { name: "Проверить снова" })).toBeVisible();
  // Панель целиком в окне, не вылезает за верх.
  const top = await page.locator(".rounded-xl").first().evaluate((el) => el.getBoundingClientRect().top);
  expect(top).toBeGreaterThanOrEqual(0);
  await page.screenshot({ path: "test-results/tray-cause-all.png" });
  expect(errors).toEqual([]);
});

test("трей: неверный пароль - кнопка ведёт в главное окно", async ({ page }) => {
  const errors = await open(page, "cause=auth");
  await expect(page.getByText("Работает с перебоями")).toBeVisible();
  // Подпись: имя прокси и причина, не просто цифры.
  await expect(page.getByText(": неверный пароль")).toBeVisible();
  await expect(page.getByText("Прокси не принял логин или пароль")).toBeVisible();
  await page.getByRole("button", { name: "Вставить новые данные" }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __mainShown?: number }).__mainShown ?? 0))
    .toBeGreaterThan(0);
  const emitted = await page.evaluate(() => (window as unknown as { __emitted: { event: string; payload: unknown }[] }).__emitted);
  expect(emitted).toEqual([
    { event: "tray:proxy-intent", payload: { kind: "replace", url: "socks5://u:p@93.1.2.3:1080" } },
  ]);
  expect(errors).toEqual([]);
});

test("трей: «Проверить снова» - спиннер и итог", async ({ page }) => {
  const errors = await open(page, "cause=closed&pingslow");
  const btn = page.getByRole("button", { name: "Проверить снова" });
  // Сначала проверка ничего не меняет: та же причина, пометка рядом.
  const w0 = (await btn.boundingBox())!.width;
  await btn.click();
  const busy = page.getByRole("button", { name: "Проверяю…" });
  await expect(busy).toBeDisabled();
  expect(Math.abs((await busy.boundingBox())!.width - w0)).toBeLessThan(1);
  await expect(page.getByText("Проверил: пока не работает")).toBeVisible();
  await expect(btn).toBeEnabled();
  // Потом прокси ожил.
  await page.evaluate(() => ((window as unknown as { __heal: boolean }).__heal = true));
  await btn.click();
  await expect(page.getByRole("button", { name: "Проверяю…" })).toBeVisible();
  await expect(page.getByText("Снова работает")).toBeVisible();
  await page.screenshot({ path: "test-results/tray-cause-healed.png" });
  await expect(page.getByTestId("tray-cause")).toHaveCount(0, { timeout: 8000 });
  await expect(page.getByText("Мост активен")).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: проблем нет - карточки нет", async ({ page }) => {
  const errors = await open(page, "");
  await expect(page.getByText("Мост активен")).toBeVisible();
  await expect(page.getByTestId("tray-cause")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("трей: Claude закреплён за вторым прокси в России - карточка «в России»", async ({ page }) => {
  const errors = await open(page, "rupin");
  await expect(page.getByText("Работает с перебоями")).toBeVisible();
  await expect(page.getByText(": Claude не откроется")).toBeVisible();
  await expect(page.getByTestId("tray-cause")).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: первый прокси не в России - ложной карточки нет", async ({ page }) => {
  const errors = await open(page, "");
  await expect(page.getByText("Мост активен")).toBeVisible();
  await expect(page.getByText(": Claude не откроется")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("трей: тесно - панель прокручивается, блоки не сжимаются", async ({ page }) => {
  const errors = await open(page, "down=1&cause=auth&claudedirect&notice");
  await page.getByRole("button", { name: "Тест соединения" }).click();
  await page.getByRole("button", { name: "Открыть Claude Desktop через мост" }).click();
  await expect(page.getByRole("button", { name: "Перезапустить", exact: true })).toBeVisible();
  const sq = await page.locator(".rounded-xl").first().evaluate((panel) =>
    [...panel.children].filter((c) => (c as HTMLElement).offsetHeight + 1 < (c as HTMLElement).scrollHeight).length,
  );
  expect(sq).toBe(0);
  await page.getByRole("button", { name: "Вставить новые данные" }).scrollIntoViewIfNeeded();
  await expect(page.getByRole("button", { name: "Вставить новые данные" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: все прокси упали - красный кружок, без цифр, тест не проходит", async ({ page }) => {
  const errors = await open(page, "down=all");
  await expect(page.locator(".rounded-full.bg-vb-loss").first()).toBeVisible();
  await expect(page.locator(".rounded-full.bg-vb-warn")).toHaveCount(0);
  await expect(page.getByText("активных")).toHaveCount(0);
  await page.getByRole("button", { name: "Тест соединения" }).click();
  await expect(page.getByText("Ни один прокси не ответил")).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: частичный сбой - ровный жёлтый кружок, подпись с причиной", async ({ page }) => {
  const errors = await open(page, "down=1&cause=auth");
  await expect(page.locator(".rounded-full.bg-vb-warn").first()).toBeVisible();
  const sub = page.getByText(": неверный пароль");
  await expect(sub).toBeVisible();
  // Имя не уходит на вторую строку.
  const h = await sub.locator("..").evaluate((el) => el.getBoundingClientRect().height);
  expect(h).toBeLessThan(18);
  expect(errors).toEqual([]);
});

test("трей: остановка моста - сначала вопрос, Esc отменяет", async ({ page }) => {
  const errors = await open(page);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  const q = page.getByTestId("tray-stop-confirm");
  await expect(q).toBeVisible();
  // На стенде защита от утечек закрывает Claude, Telegram идёт через мост: без моста они без связи.
  await expect(q.getByText("Claude и Telegram останутся без связи, остальное пойдёт напрямую")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(q).toHaveCount(0);
  await expect(page.getByText("Мост активен")).toBeVisible();
  // Само по себе тоже уходит.
  await page.getByRole("button", { name: "Остановить мост" }).click();
  await expect(q).toBeVisible();
  await expect(q).toHaveCount(0, { timeout: 9000 });
  // «Отмена» и «Остановить».
  await page.getByRole("button", { name: "Остановить мост" }).click();
  await page.getByRole("button", { name: "Отмена" }).click();
  await expect(q).toHaveCount(0);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  await page.getByRole("button", { name: "Остановить", exact: true }).click();
  await expect(page.getByText("Мост остановлен")).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Claude и Telegram без связи")).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: перезапуск моста - итог про перезапуск держится, значок в шапке прячется", async ({ page }) => {
  const errors = await open(page, "cause=bridge");
  await expect(page.getByText("мост не подключается")).toBeVisible();
  await expect(page.getByRole("button", { name: "Перезапустить мост" })).toHaveCount(1);
  await page.getByTestId("tray-cause").getByRole("button", { name: "Перезапустить мост" }).click();
  await expect(page.getByText("Мост перезапущен, проверяю…")).toBeVisible();
  await expect(page.getByText(/Мост перезапущен: /)).toBeVisible({ timeout: 8000 });
  await page.waitForTimeout(5000);
  await expect(page.getByText(/Мост перезапущен: /)).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: перезапуск моста не вышел - «Мост перезапущен» не пишется, ошибка видна", async ({ page }) => {
  const errors = await open(page, "cause=bridge&restartfail");
  await page.getByTestId("tray-cause").getByRole("button", { name: "Перезапустить мост" }).click();
  await expect(page.getByRole("alert")).toContainText("Не удалось перезапустить мост");
  await page.waitForTimeout(2200);
  await expect(page.getByText(/Мост перезапущен/)).toHaveCount(0);
  await expect(page.getByTestId("tray-cause").getByRole("button", { name: "Перезапустить мост" })).toBeEnabled();
  expect(errors).toEqual([]);
});

test("трей: окно спрятали во время перезапуска - итог не появляется, второй перезапуск не запускается", async ({ page }) => {
  const errors = await open(page, "cause=bridge");
  const btn = page.getByTestId("tray-cause").getByRole("button", { name: "Перезапустить мост" });
  await btn.click();
  await expect(page.getByText("Мост перезапущен, проверяю…")).toBeVisible();
  const emit = (e: string) => page.evaluate((n) => (window as unknown as { __emit: (e: string, p: unknown) => void }).__emit(n, null), e);
  await emit("tauri://blur");
  await emit("tauri://focus");
  // Окно показали снова, пока запуск ещё идёт: кнопка занята, повторный клик ничего не делает.
  await expect(btn).toBeDisabled();
  await btn.click({ force: true });
  await page.waitForTimeout(2500);
  await expect(page.getByText(/Мост перезапущен/)).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as { __restarts?: number }).__restarts)).toBe(1);
  await expect(btn).toBeEnabled();
  expect(errors).toEqual([]);
});

test("трей: двойной клик по «Остановить» - одна остановка", async ({ page }) => {
  const errors = await open(page);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  await page.getByRole("button", { name: "Остановить", exact: true }).dblclick();
  await expect(page.getByText("Мост остановлен")).toBeVisible({ timeout: 5000 });
  expect(await page.evaluate(() => (window as unknown as { __stops?: number }).__stops)).toBe(1);
  expect(errors).toEqual([]);
});

test("трей: вопрос закрылся сам - фокус на кнопке остановки, а не на body", async ({ page }) => {
  const errors = await open(page);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  await expect(page.getByRole("button", { name: "Отмена" })).toBeFocused();
  await expect(page.getByTestId("tray-stop-confirm")).toHaveCount(0, { timeout: 9000 });
  await expect(page.getByRole("button", { name: "Остановить мост" })).toBeFocused();
  expect(errors).toEqual([]);
});
