import { expect, test, type Page } from "@playwright/test";

/*
  Причина сбоя прокси (1.1.0, решения владельца):
  - прокси отказал в доступе (403): совет без адреса человека. Программа не
    узнаёт ваш IP на стороннем сайте и нигде его не показывает;
  - пометку «замирает» программа тихо перепроверяет раз в 15 минут (Rust,
    spawn_stall_recheck). Снялась - окну приходит событие, и оно освежает
    обычную проверку пула: без полной проверки и без уведомлений.
  Снимки для владельца: SHOTS_DIR=<папка> (иначе - test-results).
*/

const DENIED = "Прокси отказал в доступе. Проверьте в кабинете продавца оплату и список разрешённых IP.";
const SHOTS = process.env.SHOTS_DIR ?? "test-results";

type W = { __pingDeep?: boolean[]; __stallRecheck?: () => void };

async function open(page: Page, query: string, size = { width: 700, height: 640 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?still&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  return errors;
}

const deepFlags = (page: Page) => page.evaluate(() => (window as unknown as W).__pingDeep ?? []);
const stallRecheck = (page: Page) => page.evaluate(() => (window as unknown as W).__stallRecheck?.());
const issue = (page: Page) => page.getByTestId("proxy-issue").first();
const cause = (page: Page) => page.getByTestId("proxy-cause");
const dialog = (page: Page) => page.getByRole("dialog", { name: "Проверка по шагам" });
const step = (page: Page, id: string) => dialog(page).locator(`[data-step="${id}"]`);

async function go(page: Page, label: string) {
  await page.getByRole("tab", { name: label }).click();
  if (label !== "Обзор") await expect(page.getByRole("heading", { level: 1, name: label })).toBeVisible({ timeout: 15_000 });
}

async function runSteps(page: Page, query: string, size = { width: 760, height: 600 }) {
  const errors = await open(page, `platform=win&${query}`, size);
  await page.getByRole("button", { name: "Claude не работает?" }).click();
  await expect(dialog(page)).toBeVisible();
  await expect(dialog(page).getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 15_000 });
  return errors;
}

test.describe("отказ в доступе: без адреса человека", () => {
  test("«Обзор» и «Прокси»: совет про оплату и список IP, адреса нет", async ({ page }) => {
    const errors = await open(page, "cause=denied");
    await issue(page).getByRole("button").first().click();
    await expect(cause(page)).toHaveText(DENIED);
    // Полная проверка по кнопке тоже не приносит адрес.
    await page.getByRole("button", { name: "Проверить", exact: true }).click();
    await expect.poll(async () => (await deepFlags(page)).includes(true)).toBe(true);
    await expect(cause(page)).toHaveText(DENIED);
    await expect(page.getByText(/Ваш IP сейчас/)).toHaveCount(0);
    await go(page, "Прокси");
    // Раскрытая строка прокси - та же фраза.
    await page.getByRole("button", { name: /нет доступа/ }).first().press("Enter");
    await expect(page.getByText(DENIED)).toBeVisible();
    await expect(page.getByText(/Ваш IP сейчас/)).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("«Проверка по шагам»: тот же совет на шаге прокси", async ({ page }) => {
    const errors = await runSteps(page, "cause=denied&pin2");
    await expect(step(page, "proxy")).toHaveAttribute("data-state", "bad");
    await expect(step(page, "proxy")).toContainText(DENIED);
    await expect(dialog(page)).not.toContainText("Ваш IP сейчас");
    expect(errors).toEqual([]);
  });

  test("трей: тот же совет, без адреса", async ({ page }) => {
    await page.setViewportSize({ width: 332, height: 404 });
    await page.goto("/mock.html?still&platform=win&view=tray&cause=denied");
    await expect(page.getByText(": нет доступа")).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId("tray-cause")).toContainText(DENIED);
    await expect(page.getByTestId("tray-cause")).not.toContainText("Ваш IP сейчас");
  });
});

test.describe("тихая перепроверка замирающего прокси", () => {
  test("пометка снялась - прокси снова рабочий, без полной проверки", async ({ page }) => {
    const errors = await open(page, "stall");
    await page.getByRole("button", { name: "Проверить", exact: true }).click();
    await expect(issue(page)).toContainText("замирает");
    const before = (await deepFlags(page)).length;
    await stallRecheck(page);
    // Окно само освежило проверку пула - обычную, без скачивания.
    await expect(page.getByTestId("proxy-issue")).toHaveCount(0);
    const after = (await deepFlags(page)).slice(before);
    expect(after.length).toBeGreaterThan(0);
    expect(after).not.toContain(true);
    await go(page, "Прокси");
    await expect(page.getByText("Claude main").first()).toBeVisible();
    await expect(page.getByText("замирает", { exact: true })).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("трей: замирали все, перепроверка сняла пометку - причины больше нет", async ({ page }) => {
    await page.setViewportSize({ width: 332, height: 404 });
    await page.goto("/mock.html?still&platform=win&view=tray&stall=all&auto");
    await expect(page.getByText("Соединение замирает", { exact: true })).toBeVisible({ timeout: 20_000 });
    await stallRecheck(page);
    await expect(page.getByText("Соединение замирает", { exact: true })).toHaveCount(0);
    await expect(page.getByTestId("tray-cause")).toHaveCount(0);
  });

  test("проверка, начатая до перепроверки, не оставляет старую пометку", async ({ page }) => {
    await page.setViewportSize({ width: 332, height: 404 });
    // Обычная проверка уже прочитала пометку «замирает» и ещё не ответила, а тут
    // перепроверка её сняла: старый ответ придёт позже события.
    await page.goto("/mock.html?still&platform=win&view=tray&stall=all&auto&pinglatch");
    await expect
      .poll(() => page.evaluate(() => typeof (window as unknown as { __pingUnlatch?: unknown }).__pingUnlatch), { timeout: 20_000 })
      .toBe("function");
    await stallRecheck(page);
    await page.evaluate(() => (window as unknown as { __pingUnlatch: () => void }).__pingUnlatch());
    // Окно не верит проверке, начатой до события, и проверяет пул ещё раз.
    await expect.poll(async () => (await deepFlags(page)).length).toBeGreaterThanOrEqual(2);
    expect(await deepFlags(page)).not.toContain(true);
    await expect(page.getByText("Соединение замирает", { exact: true })).toHaveCount(0);
    await expect(page.getByTestId("tray-cause")).toHaveCount(0);
  });
});

test.describe("снимки для владельца", () => {
  test.use({ deviceScaleFactor: 2 });
  const size = { width: 700, height: 580 };

  test("отказ в доступе: «Обзор», «Проверка по шагам», трей", async ({ page }) => {
    await open(page, "cause=denied", size);
    await issue(page).getByRole("button").first().click();
    await expect(cause(page)).toHaveText(DENIED);
    await page.screenshot({ path: `${SHOTS}/denied-overview.png` });

    await go(page, "Прокси");
    await page.getByRole("button", { name: /нет доступа/ }).first().press("Enter");
    await expect(page.getByText(DENIED)).toBeVisible();
    // Без фокуса и мыши на строке: кнопки действий не заслоняют метку.
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    await page.mouse.move(1, 1);
    await page.screenshot({ path: `${SHOTS}/denied-proxies.png` });

    await runSteps(page, "cause=denied&pin2", size);
    await expect(step(page, "proxy")).toContainText(DENIED);
    await page.screenshot({ path: `${SHOTS}/denied-steps.png` });

    await page.setViewportSize({ width: 332, height: 404 });
    await page.goto("/mock.html?still&platform=win&view=tray&cause=denied");
    await expect(page.getByTestId("tray-cause")).toContainText(DENIED, { timeout: 20_000 });
    await page.screenshot({ path: `${SHOTS}/denied-tray.png` });
  });
});
