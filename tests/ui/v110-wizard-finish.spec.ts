import { expect, test, type Page } from "@playwright/test";

/*
  Мастер 1.1.0: конец настройки без тупиков.
  - Браузер мастер сам не включает: фазы нет, на «Готово» - строка с кнопкой
    «Включить» (?wizbrowser=foreign - чужой прокси, без кнопки; подробно - v110b-browser-ask).
  - «Готово» честно: новые окна терминала идут через мост, VS Code - после перезапуска целиком.
  - Проверка через мост не прошла (?wizfail, &wizfail=auth): причина из
    проверки прокси, «Другой прокси», «Проверить снова», «Сообщить о проблеме».
  - Успех: флаг страны выхода и «Claude открывается».
  - Ошибки установки понятные (?wizfail=denied|sac): «Безопасность Windows».
  - «Настройки», отказ Планировщика из-за антивируса (?taskfail=denied): «Безопасность Windows».
  - Не вышло проверить сайт Claude (?reachcmdfail): узла маршрута нет, успех не выдуман.
  - Claude Desktop не подключился (?claudeerr): причина и «Сообщить о проблеме» на «Готово».
  - macOS, «Объекты входа» (?loginapproval): кнопка открывает Системные настройки.
*/

type W = Window & {
  __wizRelease?: () => void;
  __wizHeal?: boolean;
  __winSecurity?: number[];
  __loginItems?: number[];
};

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  return errors;
}

/** ?wizhold: стенд заводит __wizRelease только после последней фазы - ждём его, иначе вызов пропадёт. */
async function release(page: Page) {
  await page.waitForFunction(() => typeof (window as unknown as W).__wizRelease === "function");
  await page.evaluate(() => (window as unknown as W).__wizRelease!());
}

async function start(page: Page, query: string) {
  await page.goto(`/mock.html?still&fresh${query}`);
  const input = page.getByLabel("Строка прокси");
  await input.fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
  await input.press("Enter");
}

const calls = (page: Page, key: "__winSecurity" | "__loginItems") =>
  page.evaluate((k) => ((window as unknown as W)[k] ?? []).length, key);

test("установка: без фазы браузера и честная строка о защите от утечек", async ({ page }) => {
  const errors = collectErrors(page);
  await start(page, "&platform=win&wizhold");
  await expect(page.getByText("Готовлю профили приложений")).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText(/в браузере через мост/)).toHaveCount(0);
  await expect(
    page.getByText("Вместе с ним включается защита от утечек: к Claude все программы ходят только через мост"),
  ).toBeVisible();
  // Совет «прокси оплачен» больше не висит мёртвым текстом.
  await expect(page.getByText("Проверьте, что прокси оплачен")).toHaveCount(0);
  await release(page);
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(errors).toEqual([]);
});

test("«Готово»: браузер спрашивает, честно про открытые окна, флаг страны и «Claude открывается»", async ({ page }) => {
  const errors = collectErrors(page);
  await start(page, "&platform=win");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Новые окна терминала идут через мост. VS Code закройте целиком и откройте снова")).toBeVisible();
  await expect(page.getByText("уже идут через мост")).toHaveCount(0);
  await expect(page.getByText("Сайты claude.ai и chatgpt.com в браузере")).toBeVisible();
  await expect(page.getByRole("button", { name: "Включить" })).toBeVisible();
  await expect(page.getByText("Браузер: claude.ai и chatgpt.com идут через мост")).toHaveCount(0);
  await expect(page.getByText("Claude открывается")).toBeVisible();
  await expect(page.getByRole("img", { name: "FI" })).toBeVisible();
  await expect(page.getByText("185.68.187.138", { exact: true })).toBeVisible();
  // При успехе - без «Другой прокси» и «Проверить снова».
  await expect(page.getByRole("button", { name: "Другой прокси" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Проверить снова" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("чужой прокси в системе: браузер не тронут, на «Готово» сказано почему", async ({ page }) => {
  await start(page, "&platform=win&wizbrowser=foreign");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("В системе уже есть другой прокси, браузер не трогаю. Включить можно в «Сайтах»")).toBeVisible();
  await expect(page.getByRole("button", { name: "Включить" })).toHaveCount(0);
  await expect(page.getByText("Браузер: claude.ai и chatgpt.com идут через мост")).toHaveCount(0);
});

test("проверка не прошла: причина, «Другой прокси» ведёт назад со строкой прокси", async ({ page }) => {
  const errors = collectErrors(page);
  await start(page, "&platform=win&wizfail");
  await expect(page.getByRole("heading", { name: "Мост установлен, но проверка не прошла" })).toBeVisible({ timeout: 15_000 });
  // На тесном «Готово» - та же причина короче, в две строки.
  await expect(page.getByText("Сервер прокси не отвечает: выключен, сменил адрес или закончилась оплата. Уточните у продавца.")).toBeVisible();
  await expect(page.getByText("нет ответа")).toBeVisible();
  await expect(page.getByRole("button", { name: "Проверить снова" })).toBeVisible();
  await page.getByRole("button", { name: "Другой прокси" }).click();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  await expect(page.getByLabel("Строка прокси")).toHaveValue(/185\.68\.187\.138/);
  expect(errors).toEqual([]);
});

test("проверка не прошла из-за пароля: причина про логин и пароль", async ({ page }) => {
  await start(page, "&platform=win&wizfail=auth");
  await expect(page.getByText("Прокси не принял логин или пароль. Возьмите новые у продавца прокси")).toBeVisible({ timeout: 15_000 });
});

test("«Проверить снова»: прокси ожил - «Всё работает» и «Claude открывается»", async ({ page }) => {
  const errors = collectErrors(page);
  await start(page, "&platform=win&wizfail");
  const again = page.getByRole("button", { name: "Проверить снова" });
  await expect(again).toBeVisible({ timeout: 15_000 });
  await page.evaluate(() => ((window as unknown as W).__wizHeal = true));
  await again.click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText("Claude открывается")).toBeVisible();
  await expect(page.getByRole("button", { name: "Другой прокси" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("«Сообщить о проблеме» на «Готово» открывает отчёт с причиной", async ({ page }) => {
  await start(page, "&platform=win&wizfail");
  await expect(page.getByText("Сервер прокси не отвечает")).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Сообщить о проблеме" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("textbox").first()).toHaveValue(/проверка через мост не прошла\. Сервер прокси не отвечает/);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
});

test("прокси в России: «Почти готово», причина и «Другой прокси»", async ({ page }) => {
  await start(page, "&platform=win&ru");
  await expect(page.getByRole("heading", { name: "Почти готово" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Прокси в России, а Claude из России не работает")).toBeVisible();
  await expect(page.getByText("Claude не открывается")).toBeVisible();
  await expect(page.getByRole("button", { name: "Другой прокси" })).toBeVisible();
});

test("установка: антивирус - понятный текст, «Безопасность Windows» и «Сообщить о проблеме»", async ({ page }) => {
  const errors = collectErrors(page);
  await start(page, "&platform=win&wizfail=denied");
  const plate = page.getByRole("alert");
  await expect(plate).toContainText("Windows не дала запустить мост: не хватает прав", { timeout: 15_000 });
  await expect(plate).not.toContainText("os error");
  await plate.getByRole("button", { name: "Безопасность Windows" }).click();
  expect(await calls(page, "__winSecurity")).toBe(1);
  await page.getByRole("button", { name: "Сообщить о проблеме" }).click();
  await expect(page.getByRole("dialog").getByRole("textbox").first()).toHaveValue(/не хватает прав/);
  expect(errors).toEqual([]);
});

test("установка на macOS: без кнопки «Безопасность Windows»", async ({ page }) => {
  await start(page, "&wizfail=denied");
  await expect(page.getByRole("alert")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("button", { name: "Безопасность Windows" })).toHaveCount(0);
});

test("ошибка не про антивирус: без «Безопасность Windows», но с «Сообщить о проблеме»", async ({ page }) => {
  await start(page, "&platform=win&wizfail=bridge");
  await expect(page.getByRole("alert")).toContainText("Файл моста занят", { timeout: 15_000 });
  await expect(page.getByRole("button", { name: "Безопасность Windows" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Сообщить о проблеме" })).toBeVisible();
});

test("Claude Desktop не подключился: на «Готово» видна причина", async ({ page }) => {
  await start(page, "&platform=win&claudeerr");
  await expect(page.getByRole("heading", { name: "Почти готово" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("В окне Windows не дали разрешения, Claude Desktop остался как был")).toBeVisible();
  await page.getByRole("button", { name: "Сообщить о проблеме" }).click();
  await expect(page.getByRole("dialog").getByRole("textbox").first()).toHaveValue(/Claude Desktop не подключился\. В окне Windows не дали разрешения/);
});

test("«Всё работает»: без ссылки «Сообщить о проблеме»", async ({ page }) => {
  await start(page, "&platform=win");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Claude открывается")).toBeVisible();
  await expect(page.getByRole("button", { name: "Сообщить о проблеме" })).toHaveCount(0);
});

test("сайт Claude проверить не вышло: узла «Claude открывается» нет, успех не выдуман", async ({ page }) => {
  const errors = collectErrors(page);
  await start(page, "&platform=win&reachcmdfail");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("185.68.187.138", { exact: true })).toBeVisible();
  await expect(page.getByText("Claude открывается")).toHaveCount(0);
  await expect(page.getByText("Проверяю Claude…")).toHaveCount(0);
  await expect(page.getByText("Claude не открывается")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("установка: Smart App Control - своя причина и «Безопасность Windows»", async ({ page }) => {
  await start(page, "&platform=win&wizfail=sac");
  const plate = page.getByRole("alert");
  await expect(plate).toContainText("его заблокировал Smart App Control или политика организации", { timeout: 15_000 });
  await expect(plate).not.toContainText("0x");
  await plate.getByRole("button", { name: "Безопасность Windows" }).click();
  expect(await calls(page, "__winSecurity")).toBe(1);
});

test("«Настройки»: Планировщику мешает антивирус - «Безопасность Windows»", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win&notask&taskfail=denied");
  const start = await openStart(page);
  await start.getByRole("button", { name: "Исправить" }).click();
  await expect(start.getByRole("alert")).toContainText("её блокирует антивирус");
  await start.getByRole("button", { name: "Безопасность Windows" }).click();
  expect(await calls(page, "__winSecurity")).toBe(1);
});

test("«Настройки»: другая ошибка Планировщика - без «Безопасность Windows»", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win&notask&taskfail");
  const start = await openStart(page);
  await start.getByRole("button", { name: "Исправить" }).click();
  await expect(start.getByRole("alert")).toContainText("Планировщик заданий отказал");
  await expect(page.getByRole("button", { name: "Безопасность Windows" })).toHaveCount(0);
});

/** Раздел «Настройки» грузится лениво: пока он не открылся, на экране «Обзор»
 *  со своей кнопкой «Исправить» (?notask). Ждём заголовок и ищем внутри «Запуска». */
async function openStart(page: Page) {
  await page.getByRole("tab", { name: "Настройки" }).click({ timeout: 20_000 });
  await expect(page.getByRole("heading", { name: "Настройки", level: 1 })).toBeVisible({ timeout: 15_000 });
  return page.getByRole("region", { name: "Запуск" });
}

test("macOS: «Объекты входа» открываются кнопкой из настроек", async ({ page }) => {
  await page.goto("/mock.html?still&loginapproval");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  await expect(page.getByText("Разрешите в Системных настройках, раздел «Объекты входа»")).toBeVisible();
  await page.getByRole("button", { name: "Открыть «Объекты входа»" }).click();
  expect(await calls(page, "__loginItems")).toBe(1);
});

test("Windows: кнопки «Объекты входа» нет", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win&loginapproval");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  await expect(page.getByRole("heading", { name: "Настройки" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Открыть «Объекты входа»" })).toHaveCount(0);
});
