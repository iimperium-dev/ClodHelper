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

test("«Связь»: итог дня и события по дням, склонения и «не было N мин»", async ({ page }) => {
  const { panel, errors } = await open(page);
  await panel.getByRole("tab", { name: "Связь" }).click();
  // Два сбоя за сегодня: 4 мин у прокси и 5 мин у моста.
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня 2 сбоя, без связи 9 мин");
  await expect(panel.getByRole("region", { name: "Сегодня" })).toBeVisible();
  await expect(panel.getByRole("region", { name: "Вчера" })).toBeVisible();
  await expect(panel.getByRole("region", { name: "26 ноября" })).toBeVisible();
  const today = panel.getByRole("region", { name: "Сегодня" });
  await expect(today.getByText("Связи нет: прокси «Финляндия» не отвечает")).toBeVisible();
  await expect(today.getByText("Прокси «Финляндия» перестал отвечать")).toHaveCount(0);
  await expect(today.getByText("Прокси «Финляндия» отвечает медленно, 2,4 с")).toBeVisible();
  await expect(today.getByText("Мост остановился")).toBeVisible();
  await expect(today.getByText("Снова отвечает")).toHaveCount(1);
  // Связь пропадала на 4 мин (и прокси вместе с ней), мост - на 5 мин, другой прокси - на 6 (в итог он не входит).
  await expect(today.getByText("не было 4 мин")).toHaveCount(1);
  await expect(today.getByText("не работал 5 мин")).toBeVisible();
  await expect(today.getByText("не отвечал 6 мин")).toBeVisible();
  await expect(today.getByText("Связь вернулась")).toBeVisible();
  await expect(today.getByText("VPN включён")).toBeVisible();
  await expect(panel.getByRole("region", { name: "Вчера" }).getByText("не было 1 ч 22 мин").first()).toBeVisible();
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

test("?events=empty: итог «Сегодня связь не пропадала» и спокойное пустое состояние", async ({ page }) => {
  const { panel, errors } = await open(page, "&events=empty");
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня связь не пропадала");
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
  // «Прокси отвечает медленно» тоже про связь: ведёт во вкладку «Связь».
  await emit("proxy-slow");
  await expect(panel.getByRole("tab", { name: "Связь" })).toHaveAttribute("aria-selected", "true");
});

test("?events=ongoing: сбой идёт сейчас - точка у «Связи» и итог со временем", async ({ page }) => {
  const { panel } = await open(page, "&events=ongoing");
  // Точка видна и на вкладке «Уведомления».
  await expect(panel.getByTestId("conn-dot")).toBeVisible();
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сейчас нет связи, сбой идёт 12 мин");
  await expect(panel.getByText("Связи нет: прокси «Финляндия» не отвечает").first()).toBeVisible();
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

test("?events=proxyonly: сбой одного прокси - связь была, но итог это не скрывает, точки нет", async ({ page }) => {
  const { panel } = await open(page, "&events=proxyonly");
  await expect(panel.getByRole("tab", { name: "Связь" })).toBeVisible();
  await expect(panel.getByTestId("conn-dot")).toHaveCount(0);
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByTestId("conn-summary")).toHaveText("Связь не пропадала, отдельные прокси сбоили 1 раз");
  await expect(panel.getByText("Прокси «Германия» перестал отвечать")).toBeVisible();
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
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня связь не пропадала");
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

test("?events=restart: остановка, перезапуск и подъём моста - одна строка", async ({ page }) => {
  const { panel, errors } = await open(page, "&events=restart");
  await panel.getByRole("tab", { name: "Связь" }).click();
  const today = panel.getByRole("region", { name: "Сегодня" });
  await expect(today.getByText("Мост перезапустился")).toHaveCount(1);
  await expect(today.getByText("Мост остановился")).toHaveCount(0);
  await expect(today.getByText("Мост перезапущен", { exact: true })).toHaveCount(0);
  await expect(today.getByText(/не работал/)).toBeVisible();
  // У VPN точка серая, а не пустое место.
  await expect(today.locator("li").filter({ hasText: "VPN включён" }).locator("span.rounded-full")).toHaveClass(/bg-vb-silver-faint/);
  expect(errors).toEqual([]);
});

test("сбой идёт сейчас: на колокольчике жёлтая точка, панель открывается на «Связи»", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/mock.html?still&platform=win&events=ongoing");
  const bell = page.getByRole("button", { name: /^Уведомления/ });
  await expect(bell).toHaveAttribute("aria-label", /сейчас нет связи/, { timeout: 20_000 });
  await expect(page.getByTestId("bell-conn-dot")).toBeVisible();
  await bell.click();
  await expect(page.getByRole("tab", { name: /Связь/ })).toHaveAttribute("aria-selected", "true");
  expect(errors).toEqual([]);
});

test("длинная ссылка и слово в рассылке не выходят за край панели", async ({ page }) => {
  await page.addInitScript(() => {
    (window as unknown as { __mockOverrides: unknown }).__mockOverrides = {
      notices_list: [{
        id: "long", kind: "news", date: "2026-11-11", read: false,
        title: "Оченьдлинныйзаголовокбезпробеловоченьдлинныйзаголовокбезпробелов",
        body: "https://example.com/very/long/path/that/never/ends/and/keeps/going/and/going/and/going/forever",
        link: "https://example.com", link_label: "Очень длинная подпись кнопки со ссылкой которая не помещается в одну строку панели",
      }],
    };
  });
  await page.goto("/mock.html?still");
  await page.getByRole("button", { name: /^Уведомления/ }).click({ timeout: 20_000 });
  const panel = page.getByRole("dialog", { name: "Уведомления" });
  await expect(panel.getByText("Оченьдлинный")).toBeVisible();
  const over = await panel.evaluate((p) => {
    const r = p.getBoundingClientRect();
    return [...p.querySelectorAll("span,p,button")].filter((e) => e.getBoundingClientRect().right > r.right + 0.5).length;
  });
  expect(over).toBe(0);
  const sx = await panel.evaluate((p) => [...p.querySelectorAll("*")].some((e) => e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).overflowX === "visible" && e.clientWidth > 0 && e.tagName !== "SVG" && e.scrollWidth > p.clientWidth));
  expect(sx).toBe(false);
});

test("журнал связи перечитывается по событию connection:changed, панель закрыта", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/mock.html?still&platform=win&events=empty");
  const bell = page.getByRole("button", { name: /^Уведомления/ });
  await expect(bell).toBeVisible({ timeout: 20_000 });
  await expect(bell).not.toHaveAttribute("aria-label", /нет связи/);
  await page.evaluate(() => {
    const w = window as unknown as { __connOverride: unknown; __emit: (e: string, p?: unknown) => void };
    w.__connOverride = [{ t: Math.floor(Date.now() / 1000) - 120, kind: "net_down" }];
    w.__emit("connection:changed");
  });
  await expect(bell).toHaveAttribute("aria-label", /сейчас нет связи/);
  expect(errors).toEqual([]);
});
