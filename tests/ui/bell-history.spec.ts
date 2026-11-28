import { expect, test, type Page } from "@playwright/test";

/*
  Колокольчик, вкладка «Связь»: итог дня и лента по дням (журнал монитора).
  Стенд: ?events=empty|fail|slow. Время фиксируем, чтобы «сегодня» и «вчера» не плыли.
*/

async function open(page: Page, query = "", fixed = true) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  if (fixed) await page.clock.setFixedTime(new Date(2026, 10, 28, 15, 30));
  await page.goto(`/mock.html?still${query}`);
  await page.getByRole("button", { name: /^Уведомления/ }).click({ timeout: 20_000 });
  return { panel: page.getByRole("dialog", { name: "Уведомления" }), errors };
}

test("«Связь»: итог дня и события по дням, склонения и «через N мин»", async ({ page }) => {
  const { panel, errors } = await open(page);
  await panel.getByRole("tab", { name: "Связь" }).click();
  // Два сбоя за сегодня: 4 мин у прокси и 5 мин у моста.
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня 2 сбоя, без связи 9 мин");
  await expect(panel.getByRole("region", { name: "Сегодня" })).toBeVisible();
  await expect(panel.getByRole("region", { name: "Вчера" })).toBeVisible();
  await expect(panel.getByRole("region", { name: "26 ноября" })).toBeVisible();
  const today = panel.getByRole("region", { name: "Сегодня" });
  await expect(today.getByText("Связи нет: прокси Финляндия не отвечает")).toBeVisible();
  await expect(today.getByText("Прокси Финляндия перестал отвечать")).toHaveCount(0);
  await expect(today.getByText("Прокси Финляндия отвечает медленно, 2,4 с")).toBeVisible();
  await expect(today.getByText("Мост остановился")).toBeVisible();
  await expect(today.getByText("Снова отвечает")).toHaveCount(1);
  // Связь пропадала на 4 мин (и прокси вместе с ней), мост - на 5 мин, другой прокси - на 6 (в итог он не входит).
  await expect(today.getByText("через 4 мин")).toHaveCount(1);
  await expect(today.getByText("через 5 мин")).toBeVisible();
  await expect(today.getByText("через 6 мин")).toBeVisible();
  await expect(today.getByText("Связь вернулась")).toBeVisible();
  await expect(today.getByText("VPN включён")).toBeVisible();
  await expect(panel.getByRole("region", { name: "Вчера" }).getByText("через 1 ч 22 мин").first()).toBeVisible();
  // Новые сверху.
  const texts = await today.locator("li").allInnerTexts();
  expect(texts[0]).toContain("14:07");
  expect(texts.at(-1)).toContain("08:30");
  // Кнопки уведомлений на этой вкладке не нужны.
  await expect(panel.getByRole("button", { name: "Не беспокоить" })).toHaveCount(0);
  await expect(panel.getByRole("button", { name: "Прочитать все" })).toHaveCount(0);
  await panel.getByRole("tab", { name: "Уведомления" }).click();
  await expect(panel.getByRole("button", { name: "Не беспокоить" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("вкладки переключаются стрелками, вкладка помнится, пока окно живо", async ({ page }) => {
  const { panel } = await open(page, "", false);
  const notices = panel.getByRole("tab", { name: "Уведомления" });
  await expect(notices).toHaveAttribute("aria-selected", "true");
  await notices.focus();
  await page.keyboard.press("ArrowRight");
  await expect(panel.getByRole("tab", { name: "Связь" })).toHaveAttribute("aria-selected", "true");
  await expect(panel.getByTestId("conn-summary")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(panel).toHaveCount(0);
  await page.getByRole("button", { name: /^Уведомления/ }).click();
  await expect(page.getByRole("dialog", { name: "Уведомления" }).getByRole("tab", { name: "Связь" })).toHaveAttribute("aria-selected", "true");
});

test("?events=empty: итог «Сегодня без сбоев» и спокойное пустое состояние", async ({ page }) => {
  const { panel, errors } = await open(page, "&events=empty");
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня без сбоев");
  await expect(panel.getByText("Пока всё спокойно. Здесь появятся сбои связи и когда она вернулась.")).toBeVisible();
  expect(errors).toEqual([]);
});

test("?events=fail: ошибка и «Повторить»", async ({ page }) => {
  const { panel } = await open(page, "&events=fail");
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByText("Не удалось загрузить историю связи.")).toBeVisible();
  await panel.getByRole("button", { name: "Повторить" }).click();
  // Стенд по-прежнему отвечает ошибкой - кнопка на месте.
  await expect(panel.getByRole("button", { name: "Повторить" })).toBeVisible();
});

test("?events=slow: пока грузится - строки-скелеты", async ({ page }) => {
  const { panel } = await open(page, "&events=slow");
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByLabel("Загрузка")).toBeVisible();
  await expect(panel.getByTestId("conn-summary")).toBeVisible({ timeout: 5_000 });
  await expect(panel.getByLabel("Загрузка")).toHaveCount(0);
});

test("notices:open с proxy-down открывает «Связь», с другим id - «Уведомления»", async ({ page }) => {
  await page.clock.setFixedTime(new Date(2026, 10, 28, 15, 30));
  await page.goto("/mock.html?still&notice");
  await expect(page.getByRole("button", { name: /^Уведомления/ })).toBeVisible({ timeout: 20_000 });
  const emit = (id: string) => page.evaluate((x) => (window as unknown as { __emit: (e: string, p: string) => void }).__emit("notices:open", x), id);
  await emit("proxy-down");
  const panel = page.getByRole("dialog", { name: "Уведомления" });
  await expect(panel.getByRole("tab", { name: "Связь" })).toHaveAttribute("aria-selected", "true");
  await expect(panel.getByTestId("conn-summary")).toBeVisible();
  await emit("whats-new-0-9-1");
  await expect(panel.getByRole("tab", { name: "Уведомления" })).toHaveAttribute("aria-selected", "true");
  await expect(panel.getByText("Вышла версия 0.9.1")).toBeVisible();
});

test("?events=ongoing: сбой идёт сейчас - точка у «Связи» и итог со временем", async ({ page }) => {
  const { panel } = await open(page, "&events=ongoing");
  // Точка видна и на вкладке «Уведомления».
  await expect(panel.getByTestId("conn-dot")).toBeVisible();
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сейчас нет связи, сбой идёт 12 мин");
  await expect(panel.getByText("Связи нет: прокси Финляндия не отвечает").first()).toBeVisible();
});

test("без сбоя точки у «Связи» нет", async ({ page }) => {
  const { panel } = await open(page);
  await expect(panel.getByRole("tab", { name: "Связь" })).toBeVisible();
  await expect(panel.getByTestId("conn-dot")).toHaveCount(0);
});

test("?events=missing: команды нет - вкладок нет, колокольчик как раньше", async ({ page }) => {
  const { panel, errors } = await open(page, "&events=missing");
  await expect(panel.getByText("Пока ничего нового")).toBeVisible();
  await expect(panel.getByRole("tablist")).toHaveCount(0);
  await expect(panel.getByRole("tab")).toHaveCount(0);
  // Просьба открыть «Связь» не ломает панель.
  await page.evaluate(() => (window as unknown as { __emit: (e: string, p: string) => void }).__emit("notices:open", "proxy-down"));
  await expect(panel.getByTestId("conn-summary")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("?events=proxyonly: сбой одного прокси - итог обычный, точки нет", async ({ page }) => {
  const { panel } = await open(page, "&events=proxyonly");
  await expect(panel.getByRole("tab", { name: "Связь" })).toBeVisible();
  await expect(panel.getByTestId("conn-dot")).toHaveCount(0);
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня без сбоев");
  await expect(panel.getByText("Прокси Германия перестал отвечать")).toBeVisible();
});

test("?events=midnight: считается только часть сбоя, попавшая в сегодня", async ({ page }) => {
  const { panel } = await open(page, "&events=midnight");
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня 1 сбой, без связи 20 мин");
});

test("?events=overlap: перекрывающиеся простои не складываются", async ({ page }) => {
  const { panel } = await open(page, "&events=overlap");
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня 1 сбой, без связи 15 мин");
});

test("?events=twoproxies: сбой связи и сбои прокси рядом - одна строка без имён", async ({ page }) => {
  const { panel } = await open(page, "&events=twoproxies");
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByText("Связи нет: прокси не отвечают")).toBeVisible();
  await expect(panel.getByText("Связь вернулась")).toBeVisible();
  await expect(panel.getByText(/перестал отвечать|Снова отвечает/)).toHaveCount(0);
  await expect(panel.locator("li")).toHaveCount(2);
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня 1 сбой, без связи 4 мин");
});

test("?events=stale: сбой без пары старше суток не «идёт сейчас»", async ({ page }) => {
  const { panel } = await open(page, "&events=stale");
  await expect(panel.getByTestId("conn-dot")).toHaveCount(0);
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня без сбоев");
});

test("журнал читается одним вызовом на открытие, «Повторить» идёт тем же путём", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.clock.setFixedTime(new Date(2026, 10, 28, 15, 30));
  await page.goto("/mock.html?still");
  const bell = page.getByRole("button", { name: /^Уведомления/ });
  await expect(bell).toBeVisible({ timeout: 20_000 });
  const calls = () => page.evaluate(() => (window as unknown as { __connCalls?: number }).__connCalls ?? 0);
  await expect.poll(calls).toBeGreaterThan(0);
  const before = await calls();
  await bell.click();
  const panel = page.getByRole("dialog", { name: "Уведомления" });
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toBeVisible();
  expect((await calls()) - before).toBe(1);
  expect(errors).toEqual([]);
});

test("у точки есть скрытый текст для чтения с экрана", async ({ page }) => {
  const { panel } = await open(page, "&events=ongoing");
  await expect(panel.getByRole("tab", { name: /Связь.*сбой идёт сейчас/ })).toBeVisible();
});
