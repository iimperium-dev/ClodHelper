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

/** Первый шаг - Enter, на шаге выбора включить эти строки (или «Пропустить»). */
async function enter(page: Page, query: string, turnOn: string[] = []) {
  await page.goto(`/mock.html?still&fresh${query}`);
  const input = page.getByLabel("Строка прокси");
  await expect(input).toBeVisible({ timeout: 20_000 });
  await input.fill("185.68.187.138:8000:user:pass");
  await input.press("Enter");
  // Прокси в России шаг держит: дальше - только «Всё равно дальше».
  if (query.includes("&ru")) await page.getByRole("button", { name: "Всё равно дальше" }).click();
  // Проверка через мост не прошла: шаг выбора ничего не включает, на «Готово» - «Пропустить».
  if (query.includes("wizfail")) return page.getByRole("button", { name: "Пропустить" }).click({ timeout: 15_000 });
  await expect(page.locator("[data-choice]").first()).toBeVisible({ timeout: 15_000 });
  if (!turnOn.length) return page.getByRole("button", { name: "Пропустить" }).click();
  for (const n of turnOn) await page.getByRole("switch", { name: n, exact: true }).click();
  await page.getByRole("button", { name: /^Включить/ }).click();
}

async function toDone(page: Page, query: string) {
  await enter(page, query, ["Claude Code и терминал"]);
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
  await expect(page.getByText("Значок у часов:")).toBeVisible();
  // Где прячется значок («^»), показывает рисунок справа - отдельной подсказки нет.
  await expect(page.getByText("Значок может спрятаться под")).toHaveCount(0);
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
  await expect(page.getByText("Не вышло. Перетащите значок из-под")).toBeVisible();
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
  await expect(page.getByText("В строке меню:")).toBeVisible();
  await expect(page.getByText("может спрятаться")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Закрепить значок" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeVisible();
  await imagesLoaded(page, '[role="list"][aria-label="Цвет значка"] img', 3);
  await page.screenshot({ path: "test-results/wizard-tray-mac.png" });
  expect(errors).toEqual([]);
});

/** Без прокрутки на окне 700x580 и с воздухом над подвалом (последний блок не вплотную к его кнопкам). */
async function noScroll(page: Page) {
  const m = await page.evaluate(() => {
    const main = document.querySelector("main")!;
    const footer = document.querySelector("main .sticky")!;
    // Верх содержимого подвала: строки и кнопки, без затухания над ним.
    const top = Math.min(
      ...[...footer.children]
        .filter((e) => e.getAttribute("aria-hidden") !== "true" && e.getBoundingClientRect().height > 0)
        .map((e) => e.getBoundingClientRect().top),
    );
    // Последний блок содержимого шага (над подвалом) не уходит под подвал.
    const step = document.querySelector("main .wizard-enter")!;
    const last = [...step.children].filter((e) => !e.classList.contains("sticky") && e.getBoundingClientRect().height > 0).at(-1)!;
    return { sh: main.scrollHeight, ch: main.clientHeight, gap: top - last.getBoundingClientRect().bottom };
  });
  expect(m.sh).toBeLessThanOrEqual(m.ch);
  // Нижний блок стоит над подвалом (распорка отодвигает его вниз), до строк и кнопок подвала - воздух.
  expect(m.gap).toBeGreaterThanOrEqual(4);
}

for (const [name, q] of [["macOS", ""], ["Windows", "&platform=win"]] as const) {
  test(`${name}: «Готово» помещается в 700x580 без прокрутки, легенда в одну строку`, async ({ page }) => {
    const errors = collectErrors(page);
    await page.setViewportSize({ width: 700, height: 580 });
    await toDone(page, q);
    await noScroll(page);
    const legend = page.getByRole("list", { name: "Цвет значка" });
    const rows = await legend.locator("..").evaluate((el) => {
      const kids = [...el.children].map((c) => Math.round(c.getBoundingClientRect().top));
      return new Set(kids).size;
    });
    expect(rows).toBe(1);
    expect(errors).toEqual([]);
  });
}

// Проверка не прошла (прокси молчит, неверный пароль) или прокси в России:
// причина, «Другой прокси» и строка «Автообновление и отчёты» помещаются без
// прокрутки, а строка не уходит под подвал.
for (const [name, q, heading] of [
  ["прокси молчит", "&platform=win&wizfail", "Прокси не прошёл проверку"],
  ["неверный пароль", "&platform=win&wizfail=auth", "Прокси не прошёл проверку"],
  ["прокси в России", "&platform=win&ru", "Почти готово"],
] as const) {
  test(`«Готово» с ошибкой (${name}) помещается в 700x580 без прокрутки`, async ({ page }) => {
    const errors = collectErrors(page);
    await page.setViewportSize({ width: 700, height: 580 });
    await enter(page, q, ["Claude Code и терминал"]);
    await expect(page.getByRole("heading", { name: heading })).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("Ищу причину…")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Сообщить о проблеме" })).toBeVisible();
    await page.waitForTimeout(300);
    await noScroll(page);
    expect(errors).toEqual([]);
  });
}

// Установка упала: заголовок и причина видны без прокрутки (на шаге выбора).
for (const q of ["&wizfail=denied", "&wizfail=sac", "&wizfail=bridge"]) {
  test(`ошибка установки (${q.slice(1)}) помещается в 700x580 с заголовком`, async ({ page }) => {
    await page.setViewportSize({ width: 700, height: 580 });
    await page.goto(`/mock.html?still&fresh&platform=win${q}`);
    const input = page.getByLabel("Строка прокси");
    await input.fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
    await input.press("Enter");
    await expect(page.getByRole("alert")).toBeVisible({ timeout: 15_000 });
    await page.waitForTimeout(300);
    const m = await page.evaluate(() => {
      const main = document.querySelector("main")!;
      const h = document.querySelector("main h2")!.getBoundingClientRect();
      return { sh: main.scrollHeight, ch: main.clientHeight, top: h.top, mainTop: main.getBoundingClientRect().top };
    });
    expect(m.sh).toBeLessThanOrEqual(m.ch);
    expect(m.top).toBeGreaterThanOrEqual(m.mainTop);
    await expect(page.getByRole("heading", { name: "Настройка не закончилась" })).toBeInViewport();
    await expect(page.getByRole("button", { name: "Повторить" })).toBeInViewport();
  });
}

test("Windows: «Закреплено» изумрудного цвета", async ({ page }) => {
  await toDone(page, "&platform=win");
  await page.getByRole("button", { name: "Закрепить значок" }).click();
  const done = page.getByRole("button", { name: "Закреплено" });
  await expect(done).toBeVisible();
  const emerald = await page.evaluate(() => {
    const s = document.createElement("span");
    s.style.color = "var(--color-vb-emerald)";
    document.body.append(s);
    const v = getComputedStyle(s).color;
    s.remove();
    return v;
  });
  // Цвет меняется плавно (160 мс) - ждём конца перехода.
  await expect.poll(() => done.evaluate((el) => getComputedStyle(el).color)).toBe(emerald);
});

test("?pinfail и ?pinmissing: в обоих подсказках значок стрелки", async ({ page }) => {
  for (const q of ["&platform=win&pinfail", "&platform=win&pinmissing"]) {
    await toDone(page, q);
    await page.getByRole("button", { name: "Закрепить значок" }).click();
    const note = page.getByText(/из-под/);
    await expect(note).toBeVisible();
    await expect(note.locator("svg")).toHaveCount(1);
  }
});

test("мастер: Claude не подключился - «Почти готово» и кнопка «Открыть» ведёт в «Приложения»", async ({ page }) => {
  const errors = collectErrors(page);
  await enter(page, "&platform=win&claudeerr", ["Claude Desktop"]);
  await page.getByRole("button", { name: "Дальше" }).click({ timeout: 15_000 });
  await expect(page.getByRole("heading", { name: "Почти готово" })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Открыть", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Приложения" })).toBeVisible({ timeout: 10_000 });
  expect(errors).toEqual([]);
});

test("мастер: ошибка установки видна целиком над подвалом и с советом", async ({ page }) => {
  const errors = collectErrors(page);
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&fresh&platform=win&wizfail=denied");
  const input = page.getByLabel("Строка прокси");
  await input.fill("185.68.187.138:8000:user:pass");
  await input.press("Enter");
  const plate = page.getByRole("alert").filter({ hasText: "не хватает прав" });
  await expect(plate).toBeVisible({ timeout: 15_000 });
  await expect(plate.getByText("проверьте его журнал, разрешите Clod Helper")).toBeVisible();
  await expect(plate.getByRole("button", { name: "Безопасность Windows" })).toBeVisible();
  await page.waitForTimeout(300);
  const ok = await page.evaluate(() => {
    const p = document.querySelector('[role="alert"]')!.getBoundingClientRect();
    const f = document.querySelector("main .sticky")!.getBoundingClientRect();
    return p.bottom <= f.top + 0.5;
  });
  expect(ok).toBe(true);
  expect(errors).toEqual([]);
});

test("?pinfail=human: понятный текст из программы показывается вместо «Не вышло»", async ({ page }) => {
  await toDone(page, "&platform=win&pinfail=human");
  await page.getByRole("button", { name: "Закрепить значок" }).click();
  await expect(page.getByText("Windows ещё не запомнила значок программы в трее")).toBeVisible();
  await expect(page.getByText("Не вышло")).toHaveCount(0);
  await expect(page.getByText("Или перетащите значок из-под")).toBeVisible();
});

test("мастер: совет про оплату прокси - только когда не прошла проверка прокси", async ({ page }) => {
  // Установка упала на мосте: прокси ни при чём, про оплату ни слова.
  await page.goto("/mock.html?still&fresh&platform=win&wizfail=bridge");
  const input = page.getByLabel("Строка прокси");
  await input.fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
  await input.press("Enter");
  await expect(page.getByRole("alert").filter({ hasText: "Файл моста занят" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/оплат/)).toHaveCount(0);
  // Проверка через мост не прошла, прокси молчит: совет про оплату на «Готово».
  await enter(page, "&platform=win&wizfail");
  await expect(page.getByText(/закончилась оплата/)).toBeVisible({ timeout: 15_000 });
});
