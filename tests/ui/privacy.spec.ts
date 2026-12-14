import { expect, test, type Page } from "@playwright/test";

/*
  Приватность и отчёты на стенде mock.html: три переключателя в мастере и
  настройках, «Сообщить о проблеме», окно для обновившихся со ссылкой
  «в настройках», отправка ошибок интерфейса.
*/

type W = {
  __privacy: () => Record<string, boolean>;
  __reports: { text: string; contact: string | null }[];
  __uiErrors: { msg: string; stack: string }[];
};
const privacy = (page: Page) => page.evaluate(() => (window as unknown as W).__privacy());
const reports = (page: Page) => page.evaluate(() => (window as unknown as W).__reports);

async function openSettings(page: Page, query = "") {
  await page.goto(`/mock.html?still&platform=win${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Настройки" }).click();
}

async function openReport(page: Page, query = "") {
  await openSettings(page, query);
  const btn = page.getByRole("button", { name: "Сообщить о проблеме" });
  await btn.click();
  const dialog = page.getByRole("dialog", { name: "Сообщить о проблеме" });
  await expect(dialog).toBeVisible();
  return { btn, dialog };
}

test("мастер: три переключателя в листе, включены и записаны, выключение пишется", async ({ page }) => {
  await page.goto("/mock.html?still&fresh&platform=win");
  await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass");
  await page.getByRole("button", { name: "Дальше" }).click();
  await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 10_000 });
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeFocused();
  // Переключатели - в листе за строкой «Автообновление и отчёты».
  await page.getByRole("button", { name: "Автообновление и отчёты" }).click();
  for (const n of ["Обновлять автоматически", "Отправлять отчёты об ошибках", "Отправлять анонимную статистику"]) {
    await expect(page.getByRole("switch", { name: n })).toHaveAttribute("aria-checked", "true");
  }
  expect(await privacy(page)).toEqual({ auto_update: true, crash_reports: true, usage_stats: true });
  await page.getByRole("switch", { name: "Отправлять отчёты об ошибках" }).click();
  expect(await privacy(page)).toEqual({ auto_update: true, crash_reports: false, usage_stats: true });
  // Сводка: отчёты ещё уходят (статистика включена).
  await expect(page.getByRole("button", { name: "Автообновление и отчёты" })).toHaveAccessibleDescription(
    "обновляется сама, отчёты отправляются",
  );
  await page.getByRole("switch", { name: "Отправлять анонимную статистику" }).click();
  await expect(page.getByRole("button", { name: "Автообновление и отчёты" })).toHaveAccessibleDescription(
    "обновляется сама, отчёты выключены",
  );
});

test("настройки: группы по порядку, обновление и отчёты в одном блоке", async ({ page }) => {
  await openSettings(page);
  const y = async (name: string) => (await page.getByRole("heading", { name, exact: true }).boundingBox())!.y;
  const order = [await y("Запуск"), await y("Обновления и отчёты"), await y("Если что-то не так"), await y("Перенос на другой компьютер")];
  expect([...order].sort((a, b) => a - b)).toEqual(order);
  const card = page.getByRole("region", { name: "Обновления и отчёты" });
  await expect(card.getByRole("button", { name: /^(Проверить|Обновить|Повторить)$/ })).toBeVisible();
  // Переключатели свёрнуты, в строке видно, что включено.
  const more = card.getByRole("button", { name: "Автообновление и отчёты" });
  await expect(more).toHaveAttribute("aria-expanded", "false");
  await expect(more).toContainText("обновляется сама, отчёты отправляются");
  await expect(card.getByRole("switch")).toHaveCount(0);
  await more.click();
  await expect(card.getByRole("switch", { name: "Обновлять автоматически" })).toBeVisible();
  await expect(card.getByText(/Clod Helper v.+ · мост v/)).toBeVisible();
  // Запуск: обе строки в одном блоке.
  const start = page.getByRole("region", { name: "Запуск" });
  await expect(start.getByText("Открывать при входе")).toBeVisible();
  await expect(start.getByText("Мост запускается сам")).toBeVisible();
  await expect(page.getByText("Что именно отправляется")).toHaveCount(0);
  await page.screenshot({ path: "test-results/settings-groups.png", fullPage: true });
});

test("настройки: три переключателя с пояснениями", async ({ page }) => {
  await openSettings(page);
  await page.getByRole("button", { name: "Автообновление и отчёты" }).click();
  const stats = page.getByRole("switch", { name: "Отправлять анонимную статистику" });
  await expect(page.getByRole("switch", { name: "Обновлять автоматически" })).toBeVisible();
  await expect(page.getByRole("switch", { name: "Отправлять отчёты об ошибках" })).toBeVisible();
  await expect(stats).toHaveAttribute("aria-describedby", /.+/);
  await stats.click();
  await expect(stats).toHaveAttribute("aria-checked", "false");
  expect((await privacy(page)).usage_stats).toBe(false);
  await expect(page.getByText("Раз в день, без адресов и паролей прокси")).toBeVisible();
});

test("отчёт: клик по фону закрывает окно", async ({ page }) => {
  const { dialog } = await openReport(page);
  await page.mouse.click(8, 300);
  await expect(dialog).toHaveCount(0);
});

test("отчёт: успех", async ({ page }) => {
  const { dialog } = await openReport(page);
  const field = dialog.getByLabel("Что случилось");
  await expect(field).toBeFocused();
  const send = dialog.getByRole("button", { name: "Отправить" });
  await expect(send).toBeDisabled();
  await field.fill("Не открывается окно");
  await dialog.getByLabel("Как с вами связаться").fill("@name");
  await send.click();
  await expect(dialog.getByText("Отправлено. Спасибо")).toBeVisible();
  const close = dialog.getByRole("button", { name: "Закрыть" });
  await expect(close).toBeFocused();
  expect(await reports(page)).toEqual([{ text: "Не открывается окно", contact: "@name" }]);
  await close.click();
  await expect(dialog).toHaveCount(0);
});

test("отчёт: ошибка - alert, «Повторить», текст на месте", async ({ page }) => {
  const { dialog } = await openReport(page, "&reportfail");
  await dialog.getByLabel("Что случилось").fill("Сломалось");
  await dialog.getByRole("button", { name: "Отправить" }).click();
  await expect(dialog.getByRole("alert")).toContainText("Не получилось отправить");
  await expect(dialog.getByRole("button", { name: "Повторить" })).toBeEnabled();
  await expect(dialog.getByLabel("Что случилось")).toHaveValue("Сломалось");
  expect(await reports(page)).toEqual([]);
});

test("отчёт: Esc закрывает и возвращает фокус на кнопку", async ({ page }) => {
  const { btn, dialog } = await openReport(page);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(btn).toBeFocused();
});

test("отчёт: двойной клик по «Отправить» - одна отправка", async ({ page }) => {
  const { dialog } = await openReport(page);
  await dialog.getByLabel("Что случилось").fill("Раз");
  await dialog.getByRole("button", { name: "Отправить" }).dblclick();
  await expect(dialog.getByText("Отправлено. Спасибо")).toBeVisible();
  expect(await reports(page)).toHaveLength(1);
});

test("предложение для обновившихся: строка про отчёты, ссылка ведёт в настройки без ответа", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  // Без параметров стенда: ?whatsnew&autooffer показывает строку со ссылкой.
  await page.goto("/mock.html?still&whatsnew&autooffer&platform=win");
  await expect(page.getByText("Clod Helper обновлён")).toBeVisible({ timeout: 20_000 });
  await page.getByRole("button", { name: "Отлично" }).click();
  const dialog = page.getByRole("dialog", { name: "Автообновление. Включить?" });
  await expect(dialog).toBeVisible({ timeout: 20_000 });
  await expect(dialog.getByText(/отправляет отчёты об ошибках и анонимную статистику/)).toBeVisible();
  await expect(dialog.getByRole("switch")).toHaveCount(0);
  expect(await dialog.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(false);
  await dialog.getByRole("button", { name: "в настройках" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Обновления и отчёты" })).toBeVisible();
  await expect(page.getByRole("switch", { name: "Отправлять анонимную статистику" })).toBeVisible();
  // Ответ не записан: auto_update остаётся пустым.
  expect(await page.evaluate(() => (window as unknown as { __autoUpdate: () => boolean | null }).__autoUpdate())).toBeNull();
  // Не трогал - при следующем запуске предложение снова показывается.
  await page.goto("/mock.html?still&autooffer&platform=win");
  await expect(page.getByRole("dialog", { name: "Автообновление. Включить?" })).toBeVisible({ timeout: 20_000 });
});

test("ошибка интерфейса уходит в отчёт", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => {
    setTimeout(() => {
      throw new Error("тестовая ошибка интерфейса");
    }, 0);
  });
  await expect
    .poll(() => page.evaluate(() => (window as unknown as W).__uiErrors.map((e) => e.msg)))
    .toContainEqual(expect.stringContaining("тестовая ошибка интерфейса"));
});

for (const [w, h] of [
  [700, 580],
  [600, 520],
] as const) {
  test(`мастер на ${w}x${h}: лист «Автообновление и отчёты» целиком в окне, без прокрутки`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await page.goto("/mock.html?still&fresh&platform=win");
    await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass");
    await page.getByRole("button", { name: "Дальше" }).click();
    await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 10_000 });
    await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 10_000 });
    const peek = page.getByRole("button", { name: "Автообновление и отчёты" });
    await expect(peek).toBeInViewport({ ratio: 1 });
    await peek.click();
    await expect(peek).toHaveAttribute("aria-expanded", "true");
    const sheet = page.getByRole("group", { name: "Автообновление и отчёты" });
    await expect(sheet).toBeVisible();
    for (const n of ["Обновлять автоматически", "Отправлять отчёты об ошибках", "Отправлять анонимную статистику"]) {
      await expect(sheet.getByRole("switch", { name: n })).toBeInViewport({ ratio: 1 });
    }
    const open = page.getByRole("button", { name: "Открыть Clod Helper" });
    await expect(open).toBeInViewport({ ratio: 1 });
    // Лист растёт вверх от строки и ничего не сдвигает: прокрутки нет, кнопка на месте.
    await page.waitForTimeout(400);
    const box = (await sheet.boundingBox())!;
    const btn = (await peek.boundingBox())!;
    expect(box.y + box.height).toBeLessThan(btn.y);
    expect(await page.evaluate(() => document.querySelector("main")!.scrollHeight <= document.querySelector("main")!.clientHeight)).toBe(true);
    // Щелчок мимо закрывает лист.
    await page.mouse.click(w - 10, 60);
    await expect(sheet).toHaveCount(0);
    await expect(peek).toHaveAttribute("aria-expanded", "false");
  });
}

test("отчёт: лимит 2000 символов и счётчик после 1600", async ({ page }) => {
  const { dialog } = await openReport(page);
  const field = dialog.getByLabel("Что случилось");
  await expect(field).toHaveAttribute("maxlength", "2000");
  await expect(dialog.getByText(/из 2000/)).toHaveCount(0);
  await field.fill("а".repeat(1650));
  await expect(dialog.getByText("1650 из 2000")).toBeVisible();
});

test("колокольчик: подпись кнопки link_label, событие clicked уходит один раз", async ({ page }) => {
  await page.goto("/mock.html?still&notice&platform=win");
  await page.getByRole("button", { name: /Уведомления/ }).click();
  const panel = page.getByRole("dialog", { name: "Уведомления" });
  const link = panel.getByRole("button", { name: "Что нового", exact: true });
  await expect(link).toBeVisible();
  await expect(panel.getByRole("button", { name: "Подробнее", exact: true })).toHaveCount(0);
  await link.click();
  const ev = await page.evaluate(() => (window as unknown as { __noticeEvents?: unknown[] }).__noticeEvents);
  expect(ev).toEqual([{ id: "whats-new-0-9-1", ev: "clicked" }]);
});

// ─── ничего не уходит до согласия (флаг privacy_notice_seen) ─────────────────

type N = { __noticeSeen: () => boolean; __privacyWrites: { key: string; on: boolean }[] };
const noticeSeen = (page: Page) => page.evaluate(() => (window as unknown as N).__noticeSeen());
const writes = (page: Page) => page.evaluate(() => (window as unknown as N).__privacyWrites);

test("мастер: первые шаги не пишут переключатели, «Готово» пишет их и ставит флаг", async ({ page }) => {
  await page.goto("/mock.html?still&fresh&platform=win&wizhold");
  await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass");
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible();
  await expect(page.getByText("Настраиваю Clod Helper…")).toBeVisible();
  expect(await writes(page)).toEqual([]);
  expect(await noticeSeen(page)).toBe(false);
  await page.waitForFunction(() => typeof (window as unknown as { __wizRelease?: () => void }).__wizRelease === "function");
  await page.evaluate(() => (window as unknown as { __wizRelease: () => void }).__wizRelease());
  await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 10_000 });
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 15_000 });
  await expect.poll(() => noticeSeen(page)).toBe(true);
  expect((await writes(page)).map((w) => w.key).sort()).toEqual(["auto_update", "crash_reports", "usage_stats"]);
  // Выбор человека пишется при каждом щелчке.
  await page.getByRole("button", { name: "Автообновление и отчёты" }).click();
  await page.getByRole("switch", { name: "Отправлять анонимную статистику" }).click();
  expect((await writes(page)).at(-1)).toEqual({ key: "usage_stats", on: false });
});

test("окно предложения для обновившихся ставит флаг", async ({ page }) => {
  await page.goto("/mock.html?still&autooffer&platform=win");
  expect(await noticeSeen(page)).toBe(false);
  await expect(page.getByRole("dialog", { name: "Автообновление. Включить?" })).toBeVisible({ timeout: 20_000 });
  await expect.poll(() => noticeSeen(page)).toBe(true);
  // Плашки при этом нет: строка про отчёты уже была в окне.
  await expect(page.getByRole("region", { name: "Отчёты и статистика" })).toHaveCount(0);
});

test("плашка: показ ставит флаг, «Понятно» закрывает, после перезагрузки её нет", async ({ page }) => {
  await page.goto("/mock.html?still&noticebanner&platform=win");
  const banner = page.getByRole("region", { name: "Отчёты и статистика" });
  await expect(banner).toBeVisible({ timeout: 20_000 });
  await expect(banner).toContainText("С этой версии программа отправляет отчёты об ошибках и анонимную статистику");
  await expect.poll(() => noticeSeen(page)).toBe(true);
  await banner.getByRole("button", { name: "Понятно" }).click();
  await expect(banner).toHaveCount(0);
  await page.reload();
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("region", { name: "Отчёты и статистика" })).toHaveCount(0);
});

test("плашка: «Настройки» открывает настройки", async ({ page }) => {
  await page.goto("/mock.html?still&noticebanner&platform=win");
  const banner = page.getByRole("region", { name: "Отчёты и статистика" });
  await banner.getByRole("button", { name: "Настройки" }).click();
  await expect(banner).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Обновления и отчёты" })).toBeVisible();
  await expect(page.getByRole("switch", { name: "Отправлять анонимную статистику" })).toBeVisible();
});

test("плашки нет, если флаг уже стоит", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("region", { name: "Отчёты и статистика" })).toHaveCount(0);
});

test("отчёт: «Посмотреть, что уйдёт» показывает очищенное тело", async ({ page }) => {
  const { dialog } = await openReport(page);
  await dialog.getByLabel("Что случилось").fill("Не открывается окно");
  await dialog.getByRole("button", { name: "Посмотреть, что уйдёт" }).click();
  const pre = dialog.getByLabel("Что уйдёт на сервер");
  await expect(pre).toBeVisible();
  await expect(pre).toContainText('"text": "Не открывается окно"');
  await expect(pre).toContainText('"nonce"');
  expect(await pre.evaluate((el) => getComputedStyle(el).fontFamily.toLowerCase())).toContain("mono");
  expect(await pre.evaluate((el) => getComputedStyle(el).overflowY)).toBe("auto");
  // Отправка по-прежнему доступна, предпросмотр можно скрыть.
  await dialog.getByRole("button", { name: "Скрыть" }).click();
  await expect(pre).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: "Отправить" })).toBeEnabled();
});

// ─── ревизия: окно на виду, выбор человека, номер отчёта, ошибки ───────────────

/** Окно скрыто (--tray, тихий перезапуск): visibilityState hidden и нет фокуса. */
async function hideWindow(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __vis: string };
    w.__vis = "hidden";
    Object.defineProperty(document, "visibilityState", { get: () => w.__vis, configurable: true });
    document.hasFocus = () => w.__vis === "visible";
  });
}
async function showWindow(page: Page) {
  await page.evaluate(() => {
    (window as unknown as { __vis: string }).__vis = "visible";
    document.dispatchEvent(new Event("visibilitychange"));
  });
}

test("скрытое окно: флаг не ставится, пока окно не стало видимым (плашка)", async ({ page }) => {
  await hideWindow(page);
  await page.goto("/mock.html?still&noticebanner&platform=win");
  await expect(page.getByRole("region", { name: "Отчёты и статистика" })).toBeVisible({ timeout: 20_000 });
  await page.waitForTimeout(2500);
  expect(await noticeSeen(page)).toBe(false);
  await showWindow(page);
  await expect.poll(() => noticeSeen(page), { timeout: 5000 }).toBe(true);
});

test("скрытое окно: флаг не ставится и у окна предложения", async ({ page }) => {
  await hideWindow(page);
  await page.goto("/mock.html?still&autooffer&platform=win");
  await expect(page.getByRole("dialog", { name: "Автообновление. Включить?" })).toBeVisible({ timeout: 20_000 });
  await page.waitForTimeout(2500);
  expect(await noticeSeen(page)).toBe(false);
  await showWindow(page);
  await expect.poll(() => noticeSeen(page), { timeout: 5000 }).toBe(true);
});

test("скрытое окно: «Готово» мастера ничего не пишет, пока окно не на виду", async ({ page }) => {
  await hideWindow(page);
  await page.goto("/mock.html?still&fresh&platform=win");
  await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass");
  await page.getByRole("button", { name: "Дальше" }).click();
  await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 10_000 });
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 15_000 });
  await page.waitForTimeout(2500);
  expect(await writes(page)).toEqual([]);
  expect(await noticeSeen(page)).toBe(false);
  await showWindow(page);
  await expect.poll(() => noticeSeen(page), { timeout: 5000 }).toBe(true);
  expect((await writes(page)).map((w) => w.key).sort()).toEqual(["auto_update", "crash_reports", "usage_stats"]);
});

test("мастер не перезаписывает выбор, который человек уже сделал", async ({ page }) => {
  await page.goto("/mock.html?still&fresh&statsoff&platform=win");
  await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass");
  await page.getByRole("button", { name: "Дальше" }).click();
  await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 10_000 });
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 15_000 });
  // Сводка в свёрнутом виде говорит правду: отчёты включены, статистика - нет.
  const peek = page.getByRole("button", { name: "Автообновление и отчёты" });
  await expect(peek).toHaveAccessibleDescription("обновляется сама, отчёты отправляются");
  await peek.click();
  await expect(page.getByRole("switch", { name: "Отправлять анонимную статистику" })).toHaveAttribute("aria-checked", "false");
  await page.waitForTimeout(1800);
  expect(await writes(page)).toEqual([]);
  expect((await privacy(page)).usage_stats).toBe(false);
});

test("плашка для новой установки: без «С этой версии»", async ({ page }) => {
  await page.goto("/mock.html?still&noticebanner&newinstall&platform=win");
  const banner = page.getByRole("region", { name: "Отчёты и статистика" });
  await expect(banner).toBeVisible({ timeout: 20_000 });
  await expect(banner).toContainText("Программа отправляет отчёты об ошибках и анонимную статистику");
  await expect(banner).not.toContainText("С этой версии");
});

test("плашка не показывается, пока видна полоса «Прокси ещё не добавлен»", async ({ page }) => {
  await page.goto("/mock.html?still&fresh&platform=win");
  await page.getByText("Сначала очистка").click();
  await expect(page.getByText(/Прокси ещё не добавлен/)).toBeVisible({ timeout: 10_000 });
  await page.waitForTimeout(1500);
  await expect(page.getByRole("region", { name: "Отчёты и статистика" })).toHaveCount(0);
  expect(await noticeSeen(page)).toBe(false);
});

test("отчёт: один nonce на окно, «Повторить» шлёт тот же", async ({ page }) => {
  const { dialog } = await openReport(page, "&reportfail");
  await dialog.getByLabel("Что случилось").fill("Сломалось");
  await dialog.getByRole("button", { name: "Отправить" }).click();
  await expect(dialog.getByRole("alert")).toBeVisible();
  await dialog.getByRole("button", { name: "Повторить" }).click();
  await expect(dialog.getByRole("alert")).toBeVisible();
  const nonces = await page.evaluate(() => (window as unknown as { __reportNonces: string[] }).__reportNonces);
  expect(nonces).toHaveLength(2);
  expect(nonces[0]).toMatch(/^[0-9a-f]{32}$/);
  expect(nonces[1]).toBe(nonces[0]);
});

test("отчёт: предпросмотр сбрасывается при правке текста и контакта", async ({ page }) => {
  const { dialog } = await openReport(page);
  await dialog.getByLabel("Что случилось").fill("Раз");
  await dialog.getByRole("button", { name: "Посмотреть, что уйдёт" }).click();
  await expect(dialog.getByLabel("Что уйдёт на сервер")).toBeVisible();
  await dialog.getByLabel("Что случилось").fill("Раз два");
  await expect(dialog.getByLabel("Что уйдёт на сервер")).toHaveCount(0);
  await dialog.getByRole("button", { name: "Посмотреть, что уйдёт" }).click();
  await expect(dialog.getByLabel("Что уйдёт на сервер")).toContainText("Раз два");
  await dialog.getByLabel("Как с вами связаться").fill("@me");
  await expect(dialog.getByLabel("Что уйдёт на сервер")).toHaveCount(0);
});

test("отчёт: лимит на сегодня - без «Повторить»", async ({ page }) => {
  const { dialog } = await openReport(page, "&reportlimit");
  await dialog.getByLabel("Что случилось").fill("Сломалось");
  await dialog.getByRole("button", { name: "Отправить" }).click();
  await expect(dialog.getByRole("alert")).toContainText("Лимит отчётов на сегодня исчерпан. Попробуйте завтра");
  await expect(dialog.getByRole("button", { name: "Повторить" })).toHaveCount(0);
  await expect(dialog.getByRole("button", { name: "Закрыть" })).toBeVisible();
});

test("отчёт: сервер не принимает - можно повторить позже", async ({ page }) => {
  const { dialog } = await openReport(page, "&reportbusy");
  await dialog.getByLabel("Что случилось").fill("Сломалось");
  await dialog.getByRole("button", { name: "Отправить" }).click();
  await expect(dialog.getByRole("alert")).toContainText("Сервер сейчас не принимает отчёты. Попробуйте позже");
  await expect(dialog.getByRole("button", { name: "Повторить" })).toBeEnabled();
});

test("отчёт: долгая отправка - строка про запасной путь", async ({ page }) => {
  const { dialog } = await openReport(page, "&reportslow");
  await dialog.getByLabel("Что случилось").fill("Долго");
  await dialog.getByRole("button", { name: "Отправить" }).click();
  await expect(dialog.getByText("Отправляю через запасной путь, это может занять до 40 секунд")).toHaveCount(0);
  await expect(dialog.getByText("Отправляю через запасной путь, это может занять до 40 секунд")).toBeVisible({ timeout: 10_000 });
  await expect(dialog.getByText("Отправлено. Спасибо")).toBeVisible({ timeout: 10_000 });
});

test("настройки: не прочиталось - ошибка и «Повторить», переключателей нет", async ({ page }) => {
  await openSettings(page, "&privacyfail");
  await page.getByRole("button", { name: "Автообновление и отчёты" }).click();
  const card = page.getByRole("region", { name: "Обновления и отчёты" });
  await expect(card.getByRole("alert")).toContainText("Не получилось прочитать настройки");
  await expect(card.getByRole("switch")).toHaveCount(0);
  await page.evaluate(() => ((window as unknown as { __privacyFailOff: boolean }).__privacyFailOff = true));
  await card.getByRole("button", { name: "Повторить" }).click();
  await expect(card.getByRole("switch")).toHaveCount(3);
});

test("плашка: после скрытия окна не возвращается", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __vis: string };
    w.__vis = "visible";
    Object.defineProperty(document, "visibilityState", { get: () => w.__vis, configurable: true });
    document.hasFocus = () => w.__vis === "visible";
  });
  await page.goto("/mock.html?still&noticebanner&platform=win");
  const banner = page.getByRole("region", { name: "Отчёты и статистика" });
  await expect(banner).toBeVisible({ timeout: 20_000 });
  // Окно спрятали в трей, потом открыли снова.
  await page.evaluate(() => {
    (window as unknown as { __vis: string }).__vis = "hidden";
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect(banner).toHaveCount(0);
  await showWindow(page);
  await page.waitForTimeout(1500);
  await expect(banner).toHaveCount(0);
  expect(await noticeSeen(page)).toBe(true);
});

test("плашка: уход на другой раздел убирает её", async ({ page }) => {
  await page.goto("/mock.html?still&noticebanner&platform=win");
  const banner = page.getByRole("region", { name: "Отчёты и статистика" });
  await expect(banner).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Прокси" }).click();
  await expect(banner).toHaveCount(0);
});
