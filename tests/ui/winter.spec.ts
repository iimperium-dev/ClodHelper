import { expect, test, type Page } from "@playwright/test";

/*
  Зимнее оформление (lib/season.ts): «Авто» включает его с 10 декабря по
  20 января, переключатель в «Настройках» - Авто / Вкл / Выкл.
*/

async function open(page: Page, date: Date, query = "still") {
  await page.clock.setFixedTime(date);
  await page.goto(`/mock.html?${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
}

const season = (page: Page) => page.evaluate(() => document.documentElement.dataset.season ?? "");

test("авто: зимой снег, сияние и шапка на значке; летом обычный вид", async ({ page }) => {
  await open(page, new Date(2026, 11, 20, 12, 0));
  expect(await season(page)).toBe("winter");
  await expect(page.getByTestId("winter-layer")).toHaveCount(1);
  await expect(page.getByTestId("snowfall")).toHaveCount(1);
  await expect(page.getByTestId("brand-snowcap").first()).toBeAttached();

  await open(page, new Date(2026, 6, 1, 12, 0));
  expect(await season(page)).toBe("");
  await expect(page.getByTestId("winter-layer")).toHaveCount(0);
  await expect(page.getByTestId("brand-snowcap")).toHaveCount(0);
});

test("границы сезона: 10 декабря и 20 января - зима, 9 декабря и 21 января - нет", async ({ page }) => {
  for (const [d, want] of [
    [new Date(2026, 11, 10, 0, 5), "winter"],
    [new Date(2027, 0, 20, 23, 50), "winter"],
    [new Date(2026, 11, 9, 23, 50), ""],
    [new Date(2027, 0, 21, 0, 5), ""],
  ] as const) {
    await open(page, d);
    expect(await season(page), d.toDateString()).toBe(want);
  }
});

test("переключатель в «Настройках»: Выкл убирает зиму, Вкл включает летом, выбор запоминается", async ({ page }) => {
  await open(page, new Date(2026, 11, 20, 12, 0));
  await page.getByRole("tab", { name: "Настройки" }).click();
  const group = page.getByRole("radiogroup", { name: "Зимнее оформление" });
  await expect(group.getByRole("radio", { name: "Авто" })).toHaveAttribute("aria-checked", "true");
  await expect(page.getByText("Сейчас включено, выключится само 21 января")).toBeVisible();

  await group.getByRole("radio", { name: "Выкл" }).click();
  expect(await season(page)).toBe("");
  await expect(page.getByTestId("winter-layer")).toHaveCount(0);

  // Выбор переживает перезапуск окна.
  await page.reload();
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  expect(await season(page)).toBe("");

  await page.getByRole("tab", { name: "Настройки" }).click();
  await page.getByRole("radiogroup", { name: "Зимнее оформление" }).getByRole("radio", { name: "Вкл" }).click();
  expect(await season(page)).toBe("winter");
});

test("трей и уведомления тоже зимние, но без снега", async ({ page }) => {
  await page.clock.setFixedTime(new Date(2026, 11, 20, 12, 0));
  await page.goto("/mock.html?still&view=tray");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  expect(await season(page)).toBe("winter");
  await expect(page.getByTestId("snowfall")).toHaveCount(0);
});
