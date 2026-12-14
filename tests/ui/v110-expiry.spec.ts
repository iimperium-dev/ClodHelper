import { expect, test, type Page } from "@playwright/test";

/* 1.1.0: уведомление в углу - отсчёт без перерисовок и срок купленного прокси. */

const enc = encodeURIComponent;

async function open(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 372, height: 180 });
  await page.goto(`/mock.html?view=toast&${query}`);
  return errors;
}

const bar = (page: Page) => page.locator("span.origin-left");
const scale = async (page: Page) => {
  const t = await bar(page).evaluate((e) => (e as HTMLElement).style.transform);
  return Number(/scaleX\(([\d.e-]+)\)/.exec(t)?.[1] ?? NaN);
};

test("отсчёт: полоска сжимается через transform, без размытия; под курсором стоит", async ({ page }) => {
  await page.clock.install();
  const errors = await open(page, `n=proxy-down&t=${enc("Прокси не отвечает")}&s=${enc("Мост повторяет подключение")}`);
  await page.clock.runFor(500);
  const card = page.getByRole("group", { name: "Прокси не отвечает" });
  await expect(card).toBeVisible();
  await page.mouse.move(2, 2);
  // Окно прозрачное - размывать за карточкой нечего.
  expect(await card.evaluate((e) => getComputedStyle(e).backdropFilter)).toBe("none");
  // Ширину не трогаем (раскладка на каждом кадре), только scaleX.
  expect(await bar(page).evaluate((e) => (e as HTMLElement).style.width)).toBe("");
  expect(await bar(page).evaluate((e) => (e as HTMLElement).style.transition)).toContain("transform");
  const s0 = await scale(page);
  await page.clock.runFor(6000);
  const s1 = await scale(page);
  expect(s1).toBeLessThan(s0);
  expect(s1).toBeGreaterThan(0.3);
  expect(s1).toBeLessThan(0.7);
  // Курсор над карточкой - отсчёт стоит.
  await card.hover();
  await page.clock.runFor(3000);
  expect(Math.abs((await scale(page)) - s1)).toBeLessThan(0.03);
  // Увели курсор - отсчёт пошёл дальше.
  await page.mouse.move(2, 2);
  await page.clock.runFor(3000);
  expect(await scale(page)).toBeLessThan(s1 - 0.15);
  expect(errors).toEqual([]);
});

test("отсчёт: после неудачной проверки срок продлевается, полоска снова длиннее", async ({ page }) => {
  await page.clock.install();
  await open(page, `n=proxy-down&t=${enc("Прокси не отвечает")}&s=${enc("Мост повторяет подключение")}`);
  await page.clock.runFor(500);
  await expect(page.getByRole("group", { name: "Прокси не отвечает" })).toBeVisible();
  await page.mouse.move(2, 2);
  await page.clock.runFor(10_000);
  const low = await scale(page);
  expect(low).toBeLessThan(0.25);
  await page.getByRole("button", { name: "Проверить" }).click();
  await page.clock.runFor(1000);
  await expect(page.getByText("Пока не отвечает").last()).toBeVisible();
  // Дали минимум 6 с прочитать итог: полоска выросла (6 из 12 с).
  expect(await scale(page)).toBeGreaterThan(low + 0.2);
});

// Срок купленного прокси: напоминание и сбой из-за срока, оба с «Продлить».

const ADDR = "45.142.7.19:8000";
const SOON = `n=proxy-expiring&t=${enc("Пора продлить прокси")}&s=${enc("Прокси Финляндия работает до 22 декабря")}&a=${ADDR}`;
const ENDED = `n=proxy-expired&t=${enc("Срок прокси закончился")}&s=${enc("Прокси Финляндия не работает. Продлите, и связь вернётся")}&a=${ADDR}`;

type W = { __renewed?: string[]; __toastOpened?: string[] };

test("срок скоро закончится: «Продлить» открывает кабинет по адресу прокси и убирает уведомление", async ({ page }) => {
  const errors = await open(page, SOON);
  const card = page.getByRole("group", { name: "Пора продлить прокси" });
  await expect(card).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Прокси Финляндия работает до 22 декабря")).toBeVisible();
  // Напоминание - не сбой: без знака внимания, полоска спокойного цвета.
  await expect(bar(page)).toHaveClass(/bg-vb-emerald/);
  await expect(page.getByRole("button", { name: "Проверить" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeVisible();
  // Карточка с кнопками и отступом помещается в окно 372x180.
  expect((await card.boundingBox())!.height + 32).toBeLessThanOrEqual(180);

  await page.getByRole("button", { name: "Продлить" }).click();
  await expect(card).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as W).__renewed ?? [])).toEqual([ADDR]);
  // «Продлить» не открывает главное окно - только кабинет в браузере.
  expect(await page.evaluate(() => (window as unknown as W).__toastOpened ?? [])).toEqual([]);
  expect(errors).toEqual([]);
});

test("срок: браузер не открылся - причина видна, уведомление и кнопки на месте", async ({ page }) => {
  await open(page, `${SOON}&renewfail`);
  await page.getByRole("button", { name: "Продлить" }).click();
  await expect(page.getByRole("status")).toHaveText(/Не получилось открыть сайт/);
  await expect(page.getByRole("button", { name: "Продлить" })).toBeEnabled();
  await expect(page.getByRole("group", { name: "Пора продлить прокси" })).toBeVisible();
  expect(await page.evaluate(() => (window as unknown as W).__renewed ?? [])).toEqual([]);
});

test("срок вышел: знак внимания и «Продлить» вместо «Проверить», «Открыть» ведёт в программу", async ({ page }) => {
  const errors = await open(page, ENDED);
  await expect(page.getByText("Срок прокси закончился", { exact: true })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Продлите, и связь вернётся")).toBeVisible();
  await expect(bar(page)).toHaveClass(/bg-vb-warn/);
  await expect(page.getByRole("button", { name: "Проверить" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Продлить" })).toBeVisible();
  await page.getByRole("button", { name: "Открыть Clod Helper" }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as W).__toastOpened ?? []))
    .toEqual(["proxy-expired"]);
  expect(await page.evaluate(() => (window as unknown as W).__renewed ?? [])).toEqual([]);
  expect(errors).toEqual([]);
});

test("срок: без адреса прокси кнопки «Продлить» нет", async ({ page }) => {
  await open(page, SOON.replace(`&a=${ADDR}`, ""));
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("button", { name: "Продлить" })).toHaveCount(0);
});

// Самые широкие имена, которые Rust ещё ставит в подпись (WIDEST_NAMES в shop.rs):
// подпись в две строки, дата и «Продлите» не прячутся за обрезкой.
const WIDEST_NAMES = [
  "Финляндия основной",
  "255.255.255.255:65535",
  "[2001:db8::1]:8000",
  "ЖЖЖЖЖЖ ЖЖЖЖЖЖ",
  "ЮЮЮЮЮЮЮЮЮЮЮЮЮ",
  "WWWWWWWWWWWWW",
  "mmmmmmmmmmmmmm",
  "щщщщщщщщщщщщщщ",
];

test("срок: подпись с самым широким именем - в две строки, без обрезки", async ({ page }) => {
  const date = "22\u00a0сентября\u00a02027";
  for (const n of WIDEST_NAMES) {
    for (const [kind, s] of [
      ["proxy-expiring", `Прокси ${n} работает до ${date}`],
      ["proxy-expired", `Прокси ${n} не работает. Продлите, и связь вернётся`],
    ]) {
      await open(page, `n=${kind}&t=${enc("Срок")}&s=${enc(s)}&a=${ADDR}`);
      const sub = page.getByText(s, { exact: true });
      await expect(sub).toBeVisible({ timeout: 20_000 });
      const { sh, ch } = await sub.evaluate((e) => ({ sh: e.scrollHeight, ch: e.clientHeight }));
      expect(sh, s).toBeLessThanOrEqual(ch);
    }
  }
});
