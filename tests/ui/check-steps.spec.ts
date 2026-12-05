import { expect, test, type Page } from "@playwright/test";

/*
  «Проверка по шагам» (окно «Claude не работает?»): шаги идут по очереди,
  первый сломанный раскрыт с одним действием, внизу итог.
*/

async function open(page: Page, query = "") {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize({ width: 760, height: 600 });
  await page.goto(`/mock.html?still&platform=win&${query}`);
  await expect(page.locator("main").first()).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("button", { name: "Claude не работает?" })).toBeVisible({ timeout: 20_000 });
  return errors;
}

const dialog = (page: Page) => page.getByRole("dialog", { name: "Проверка по шагам" });
const step = (page: Page, id: string) => dialog(page).locator(`[data-step="${id}"]`);

async function run(page: Page, query = "") {
  const errors = await open(page, query);
  await page.getByRole("button", { name: "Claude не работает?" }).click();
  await expect(dialog(page)).toBeVisible();
  // Проверка закончилась: кнопка «ещё раз» снова доступна.
  await expect(dialog(page).getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 15_000 });
  return errors;
}

test("всё хорошо: все шаги ок, итог - всё в порядке", async ({ page }) => {
  const errors = await run(page);
  for (const id of ["net", "bridge", "proxy", "country", "reach", "apps", "vpn"]) {
    await expect(step(page, id)).toHaveAttribute("data-state", "ok");
  }
  await expect(dialog(page).getByRole("status")).toContainText("Всё в порядке - Claude должен работать");
  expect(errors).toEqual([]);
});

test("Esc закрывает окно", async ({ page }) => {
  await run(page);
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeHidden();
});

test("страна прокси - Россия: проблема на шаге страны, «Добавить прокси» ведёт в «Прокси»", async ({ page }) => {
  await run(page, "ru");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "ok");
  await expect(step(page, "country")).toHaveAttribute("data-state", "bad");
  await expect(dialog(page).getByRole("status")).toContainText("прокси в России");
  // Шаг Claude не зелёный, пока страна - Россия.
  await expect(step(page, "reach")).toHaveAttribute("data-state", "skip");
  await dialog(page).getByRole("button", { name: "Добавить прокси" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(page.getByRole("heading", { name: "Прокси", exact: true })).toBeVisible();
});

test("мост на паузе: «Запустить мост» запускает, проверка идёт дальше", async ({ page }) => {
  await run(page, "paused=15");
  await expect(step(page, "bridge")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "skip");
  await expect(dialog(page).getByRole("status")).toContainText("мост на паузе");
  await dialog(page).getByRole("button", { name: "Запустить мост" }).click();
  await expect(dialog(page).getByRole("status")).toContainText("Всё в порядке", { timeout: 15_000 });
  await expect(step(page, "bridge")).toHaveAttribute("data-state", "ok");
});

test("нет интернета: остальные шаги пропущены", async ({ page }) => {
  await run(page, "nonet");
  await expect(step(page, "net")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "skip");
  await expect(step(page, "reach")).toContainText("Пропущено: нет интернета");
  await expect(dialog(page).getByRole("status")).toContainText("нет интернета");
});

test("команда internet_check не ответила: «Не удалось проверить», остальные шаги идут", async ({ page }) => {
  const errors = await run(page, "netcmdfail");
  await expect(step(page, "net")).toHaveAttribute("data-state", "unknown");
  await expect(step(page, "net")).toContainText("Не удалось проверить");
  for (const id of ["bridge", "proxy", "country", "reach", "apps", "vpn"]) {
    await expect(step(page, id)).toHaveAttribute("data-state", "ok");
  }
  await expect(dialog(page).getByRole("status")).toContainText("Проблем не нашёл");
  await expect(dialog(page).getByText("Нет интернета")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("команда claude_reach не ответила: не «Claude не открывается» и без совета про прокси", async ({ page }) => {
  const errors = await run(page, "reachcmdfail");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "unknown");
  await expect(dialog(page).getByRole("button", { name: "Открыть прокси" })).toHaveCount(0);
  await expect(dialog(page).getByRole("status")).toContainText("Проблем не нашёл");
  expect(errors).toEqual([]);
});

test("пинг прокси не ответил: шаг «Не удалось проверить», а не «Прокси не добавлен»", async ({ page }) => {
  await run(page, "pingfail");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "unknown");
  await expect(dialog(page).getByText("Прокси не добавлен")).toHaveCount(0);
  await expect(step(page, "reach")).toHaveAttribute("data-state", "ok");
});

test("действие не вышло: человеческий текст, сырая ошибка только в отчёте", async ({ page }) => {
  await run(page, "paused=15&startfail");
  await dialog(page).getByRole("button", { name: "Запустить мост" }).click();
  await expect(dialog(page).getByRole("alert")).toContainText("Мост не запустился");
  await expect(dialog(page).getByText("access denied")).toHaveCount(0);
  await dialog(page).getByRole("button", { name: "Сообщить о проблеме" }).click();
  const report = page.getByRole("dialog", { name: "Сообщить о проблеме" });
  await expect(report.getByRole("textbox").first()).toHaveValue(/access denied/);
  await page.keyboard.press("Escape");
  await expect(report).toBeHidden();
  await expect(page.getByRole("button", { name: "Claude не работает?" })).toBeFocused();
});

test("окно закрыли, пока шло действие: проверка заново не запускается", async ({ page }) => {
  await run(page, "paused=15");
  await dialog(page).getByRole("button", { name: "Запустить мост" }).click();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeHidden();
  // Мост запустился (действие дошло до конца), а окно остаётся закрытым и не оживает.
  await expect(page.getByRole("heading", { name: "Мост активен" })).toBeVisible({ timeout: 5000 });
  await expect(dialog(page)).toHaveCount(0);
});

test("Claude не открывается через прокси: проблема на своём шаге, отчёт открывается с итогом", async ({ page }) => {
  await run(page, "claudeblock");
  await expect(step(page, "country")).toHaveAttribute("data-state", "ok");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "bad");
  await dialog(page).getByRole("button", { name: "Сообщить о проблеме" }).click();
  const report = page.getByRole("dialog", { name: "Сообщить о проблеме" });
  await expect(report).toBeVisible();
  await expect(report.getByRole("textbox").first()).toHaveValue(/Claude не открывается через прокси/);
});

test("прокси не отвечает: причина на шаге прокси, страна и Claude пропущены", async ({ page }) => {
  await run(page, "down=all");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "country")).toHaveAttribute("data-state", "skip");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "skip");
});

test("VPN мешает: шаг VPN открывает подсказку про исключения", async ({ page }) => {
  await run(page, "vpn=wg&bypass=blocked");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await dialog(page).getByRole("button", { name: "Как добавить исключение" }).click();
  await expect(page.getByRole("dialog", { name: "Исключения VPN" })).toBeVisible();
});

test("вход из «Настроек»", async ({ page }) => {
  const errors = await open(page);
  await page.getByRole("tab", { name: "Настройки" }).click();
  await page.getByRole("button", { name: "Проверка по шагам" }).click();
  await expect(dialog(page)).toBeVisible();
  await expect(step(page, "net")).toBeVisible();
  expect(errors).toEqual([]);
});

test("окно на 760x600 помещается, кнопки внизу видны", async ({ page }) => {
  await run(page, "claudeblock");
  const box = await dialog(page).boundingBox();
  expect(box!.y + box!.height).toBeLessThanOrEqual(600);
  await expect(dialog(page).getByRole("button", { name: "Закрыть" })).toBeInViewport();
});
