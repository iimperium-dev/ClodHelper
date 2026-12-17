import { expect, test, type Page } from "@playwright/test";

/*
  Мастер 1.1.0: браузер - только по просьбе.
  - Установка браузер не трогает.
  - Шаг «Что пустить через прокси»: строка «Сайты в браузерах» с переключателем
    (выключен). Включили - режим «Сайтов»: «Во всех браузерах» или «Только в
    выбранных»; уже выбран в «Сайтах» режим «только в выбранных»
    (?wizbrowser=selected|empty) - он и по умолчанию, отмечены найденные браузеры
    (или запомненные, ?wizbrowser=saved). Нельзя (чужой прокси) - одна строка
    почему, переключатель недоступен. Ошибка - коротко в строке и «Повторить».
  - «Включить снова» из отключённой программы: на шаге прокси «Отмена» - назад,
    ничего не меняя.
  Стенд: ?wizbrowser=on|foreign|selected|saved|empty|err|cancel|gone|fail, ?wizbrowserslow,
  window.__browserEnables - режимы нажатий, __browserPicks - браузеры,
  window.__invokes - все вызовы.
*/

type W = Window & { __browserEnables?: string[]; __browserPicks?: string[][]; __invokes?: string[]; __restoreRuns?: number; __wizRelease?: () => void };

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  return errors;
}

async function start(page: Page, query: string) {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto(`/mock.html?still&fresh${query}`);
  const input = page.getByLabel("Строка прокси");
  await input.fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
  await input.press("Enter");
  await expect(page.locator("[data-choice]").first()).toBeVisible({ timeout: 15_000 });
}

const enables = (page: Page) => page.evaluate(() => (window as unknown as W).__browserEnables ?? []);
const row = (page: Page) => page.locator('[data-choice="browser"]');
const browserSwitch = (page: Page) => page.getByRole("switch", { name: "Сайты в браузерах", exact: true });
const enableBtn = (page: Page) => page.getByRole("button", { name: /^Включить/ });

test("установка не трогает браузер; включили строку - «Во всех браузерах»", async ({ page }) => {
  const errors = collectErrors(page);
  await start(page, "&platform=win&wizhold");
  await expect(row(page)).toContainText("claude.ai и chatgpt.com пойдут через прокси");
  await expect(browserSwitch(page)).toHaveAttribute("aria-checked", "false");
  await page.waitForFunction(() => typeof (window as unknown as W).__wizRelease === "function");
  await page.evaluate(() => (window as unknown as W).__wizRelease!());
  expect(await enables(page)).toEqual([]);

  await browserSwitch(page).click();
  await enableBtn(page).click();
  await expect(row(page)).toContainText("claude.ai и chatgpt.com идут через прокси");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByRole("region", { name: "Что включено" }).getByText("Сайты в браузерах")).toBeVisible();
  expect(await enables(page)).toEqual(["all"]);
  expect(errors).toEqual([]);
});

for (const kind of ["selected", "empty"]) {
  test(`в «Сайтах» выбран режим «только в выбранных» (${kind}) - он и по умолчанию, честно про перезапуск`, async ({ page }) => {
    await start(page, `&platform=win&wizbrowser=${kind}`);
    await expect(browserSwitch(page)).toBeEnabled();
    await browserSwitch(page).click();
    await expect(page.getByRole("radio", { name: "Только в выбранных" })).toHaveAttribute("aria-checked", "true");
    // Отмечены найденные браузеры - «Включить» сразу доступна; оставим только Edge.
    await expect(enableBtn(page)).toBeEnabled();
    await page.getByRole("group", { name: "Браузеры" }).getByRole("button", { name: "Google Chrome" }).click();
    await enableBtn(page).click();
    await expect(row(page)).toContainText("Пойдут через прокси после перезапуска браузера");
    await expect(page.getByText("Выбранные браузеры подхватят прокси после перезапуска")).toBeVisible({ timeout: 10_000 });
    expect(await enables(page)).toEqual(["selected"]);
    expect(await page.evaluate(() => (window as unknown as W).__browserPicks)).toEqual([["Microsoft\\Edge"]]);
  });
}

test("уже идут через прокси: «Включено» без переключателя", async ({ page }) => {
  await start(page, "&platform=win&wizbrowser=on");
  await expect(row(page)).toContainText("claude.ai и chatgpt.com уже идут через прокси");
  await expect(row(page)).toContainText("Включено");
  await expect(browserSwitch(page)).toHaveCount(0);
});

for (const [kind, why] of [
  ["foreign", "В системе уже есть другой прокси, браузер не трогаю. Включить можно в «Сайтах»"],
  ["fail", "Браузер не подключён. Включить можно в «Сайтах»"],
] as const) {
  test(`включать нельзя (${kind}): одна строка почему, переключатель недоступен`, async ({ page }) => {
    await start(page, `&platform=win&wizbrowser=${kind}`);
    await expect(row(page)).toContainText(why);
    await expect(browserSwitch(page)).toBeDisabled();
    await page.getByRole("button", { name: "Пропустить" }).click();
    await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 10_000 });
    expect(await enables(page)).toEqual([]);
  });
}

test("не вышло: коротко по-человечески в строке, «Повторить»", async ({ page }) => {
  await start(page, "&platform=win&wizbrowser=err");
  await browserSwitch(page).click();
  await enableBtn(page).click();
  await expect(row(page)).toContainText("Браузер не подключился");
  await expect(row(page).locator("p[title]")).toHaveAttribute("title", "Браузер не подключился. Попробуйте ещё раз или включите в «Сайтах»");
  const again = row(page).getByRole("button", { name: "Повторить" });
  await expect(again).toBeEnabled();
  await again.click();
  await expect.poll(() => enables(page)).toEqual(["all", "all"]);
});

test("отказ в окне прав и чужой прокси, появившийся после показа строки", async ({ page }) => {
  await start(page, "&platform=win&wizbrowser=cancel");
  await browserSwitch(page).click();
  // Режим «только в выбранных» из «Сайтов»: найденные браузеры уже отмечены.
  await enableBtn(page).click();
  await expect(row(page)).toContainText("Разрешение не дано");
  await expect(row(page).locator("p[title]")).toHaveAttribute("title", "Разрешение не дано, браузеры остались как были");

  await start(page, "&platform=win&wizbrowser=gone");
  await browserSwitch(page).click();
  await enableBtn(page).click();
  await expect(row(page)).toContainText("В системе уже есть другой прокси");
  await expect(row(page).locator("p[title]")).toHaveAttribute("title", "В системе уже есть другой прокси, браузер не трогаю. Включить можно в «Сайтах»");
});

test("клавиатура: пробел включает строку, Enter на «Включить» - и повтор не включает дважды", async ({ page }) => {
  await start(page, "&platform=win");
  await browserSwitch(page).focus();
  await page.keyboard.press("Space");
  await expect(browserSwitch(page)).toHaveAttribute("aria-checked", "true");
  await enableBtn(page).focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeFocused();
  expect(await enables(page)).toEqual(["all"]);
});

test("пока браузер не ответил, список не показан: строки не прыгают", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&fresh&platform=win&wizbrowserslow");
  const input = page.getByLabel("Строка прокси");
  await input.fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
  await input.press("Enter");
  await expect(page.getByText("Ищу программы на компьютере…")).toBeVisible();
  await expect(page.locator("[data-choice]")).toHaveCount(0);
  await expect(row(page)).toBeVisible({ timeout: 5_000 });
  const claude = page.locator('[data-choice="claude-desktop"]');
  const before = (await claude.boundingBox())!.y;
  await page.waitForTimeout(300);
  expect((await claude.boundingBox())!.y).toBe(before);
});

test("«Включить снова»: «Отмена» на шаге прокси возвращает в отключённую программу, ничего не меняя", async ({ page }) => {
  const errors = collectErrors(page);
  await page.setViewportSize({ width: 760, height: 640 });
  await page.goto("/mock.html?still&platform=win&off");
  await page.getByRole("tab", { name: "Настройки" }).click({ timeout: 20_000 });
  const banner = page.getByRole("region", { name: "Clod Helper отключён" });
  await expect(banner).toBeVisible();
  const before = await page.evaluate(() => (window as unknown as W).__invokes!.length);

  await banner.getByRole("button", { name: "Включить снова" }).click();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  await expect(page.getByLabel("Строка прокси")).toHaveValue("http://u:p@185.68.187.138:8000");
  await page.getByRole("button", { name: "Отмена", exact: true }).click();

  // Назад туда, откуда открыли, программа так и отключена.
  await expect(page.getByRole("tab", { name: "Настройки" })).toHaveAttribute("aria-selected", "true");
  await expect(banner.getByText("Clod Helper отключён и ничего не меняет в системе")).toBeVisible();
  await expect(banner.getByRole("button", { name: "Включить снова" })).toBeVisible();
  const calls = await page.evaluate((n) => (window as unknown as W).__invokes!.slice(n), before);
  // Чтение (…_get, …_status) можно, менять - ничего.
  expect(calls.length).toBeGreaterThan(0);
  const changing = calls.filter((c) =>
    /^(wizard_install|wizard_browser_enable|restore_run|shim_start|shim_stop)$|_(set|enable|disable|apply|add|remove|save|start|stop)$/.test(c),
  );
  expect(changing).toEqual([]);
  expect(await page.evaluate(() => (window as unknown as W).__restoreRuns)).toBe(0);
  expect(errors).toEqual([]);
});

test("«Отмена» только у мастера из отключённой программы", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&fresh&platform=win");
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("button", { name: "Отмена", exact: true })).toHaveCount(0);
});

test("«Включить снова», затем ссылка на купленный прокси: прокси в поле, «Отмены» больше нет", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&platform=win&off");
  await page.getByRole("region", { name: "Clod Helper отключён" }).getByRole("button", { name: "Включить снова" }).click({ timeout: 20_000 });
  await expect(page.getByRole("button", { name: "Отмена", exact: true })).toBeVisible();
  await page.evaluate(() => (window as unknown as { __shopLink: () => void }).__shopLink());
  const d = page.getByRole("dialog", { name: "Добавить купленный прокси?" });
  await d.getByRole("button", { name: "Добавить" }).click();
  await expect(d).toBeHidden();
  await expect(page.getByLabel("Строка прокси")).toHaveValue("http://buyer:s3cret@45.142.7.19:8000");
  await expect(page.getByRole("button", { name: "Отмена", exact: true })).toHaveCount(0);
});

test("отключили и включили снова: браузер спрашивают, а не включают сами", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&platform=win&off");
  await page.getByRole("region", { name: "Clod Helper отключён" }).getByRole("button", { name: "Включить снова" }).click({ timeout: 20_000 });
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(row(page)).toContainText("claude.ai и chatgpt.com пойдут через прокси", { timeout: 15_000 });
  await expect(browserSwitch(page)).toHaveAttribute("aria-checked", "false");
  expect(await enables(page)).toEqual([]);
  await browserSwitch(page).click();
  await enableBtn(page).click();
  await expect(page.getByRole("heading", { name: /Всё работает|Почти готово/ })).toBeVisible({ timeout: 15_000 });
  expect(await enables(page)).toEqual(["all"]);
  // Мастер прошли - «Отмены» больше нет: программа включена.
  await page.getByRole("button", { name: "Открыть Clod Helper" }).click();
  await expect(page.getByRole("region", { name: "Clod Helper отключён" })).toHaveCount(0);
});
