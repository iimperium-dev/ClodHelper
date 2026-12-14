import { expect, test, type Page } from "@playwright/test";

/*
  1.1.0f: поиск «Своя программа» находит программы из магазина Windows
  (WhatsApp, Калькулятор, магазинный Slack). Ничего не добавляется само:
  только по нажатию. WhatsApp - окно на движке Edge: прокси ему ставит
  настройка Windows, одно окно прав («Разрешить»). Открытый WhatsApp
  подхватит её только после перезапуска - строка спрашивает, молча не
  закрывает. Калькулятор закрыт от прокси песочницей Windows: строка
  видна, но тихая и не добавляется. На Mac WhatsApp - честная тихая строка.

  Стенд: ?platform=win - поиск находит WhatsApp, Калькулятор и Slack;
  ?wa=ask|ready|direct|closed|conflict|forbidden - WhatsApp уже в списке
  (custom-2); ?storefail - отказ в окне прав; ?storehold - окно прав ждёт
  window.__storeRelease(); ?storeforbidden - первый прокси не пускает
  WhatsApp, добавленный поиском.
*/

type W = Window & {
  __storeApplied?: string[];
  __storeAdded?: string[];
  __relaunched?: string[];
  __storeRelease?: () => void;
  __mockApps?: { id: string; hidden: boolean }[];
};

async function open(page: Page, query: string, size = { width: 700, height: 580 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?still&${query}`);
  await expect(page.getByRole("tab", { name: "Приложения" })).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Приложения" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Приложения" })).toBeVisible({ timeout: 15_000 });
  return errors;
}

const row = (page: Page, id = "custom-2") => page.locator(`[data-app-id="${id}"]`);
const read = <T,>(page: Page, key: keyof W) => page.evaluate((k) => (window as unknown as W)[k] as T | undefined, key);
const option = (page: Page, name: string) => page.getByRole("option").filter({ hasText: name });

async function search(page: Page, q: string) {
  await page.getByRole("button", { name: "Своя программа" }).click();
  await page.getByPlaceholder("Название программы").fill(q);
}

test("поиск находит программы из магазина Windows и по-русски", async ({ page }) => {
  const errors = await open(page, "platform=win");
  await search(page, "вацап");
  await expect(option(page, "WhatsApp")).toContainText("Microsoft Store. Спросит разрешение Windows");
  await page.getByPlaceholder("Название программы").fill("whats");
  await expect(option(page, "WhatsApp")).toBeVisible();
  await page.getByPlaceholder("Название программы").fill("ватс");
  await expect(option(page, "WhatsApp")).toBeVisible();
  // Поиск сам ничего не добавляет.
  await expect(row(page)).toHaveCount(0);
  expect(await read<string[]>(page, "__storeAdded")).toEqual([]);
  expect(errors).toEqual([]);
});

test("Калькулятор: тихая строка «пока нельзя», нажатие ничего не добавляет", async ({ page }) => {
  const errors = await open(page, "platform=win");
  await search(page, "Калькул");
  const calc = option(page, "Калькулятор");
  await expect(calc).toContainText("Microsoft Store. Пока нельзя пустить через прокси");
  await expect(calc).toHaveAttribute("aria-disabled", "true");
  // Строка недоступна (aria-disabled): даже нажатие силой ничего не добавляет.
  await calc.getByRole("button").click({ force: true });
  await page.getByPlaceholder("Название программы").press("Enter");
  await page.waitForTimeout(300);
  expect(await read<string[]>(page, "__storeAdded")).toEqual([]);
  await expect(page.locator('[data-app-id^="custom-"]')).toHaveCount(1);
  expect(errors).toEqual([]);
});

test("магазинная программа на Electron добавляется сразу, как своя", async ({ page }) => {
  const errors = await open(page, "platform=win");
  await search(page, "Slack");
  await expect(option(page, "Slack")).toContainText("Microsoft Store");
  await expect(option(page, "Slack")).not.toContainText("разрешение");
  await option(page, "Slack").getByRole("button").click();
  await expect(row(page)).toContainText("Slack");
  await expect(row(page)).toContainText("Откроется через мост");
  await expect(row(page).getByRole("button", { name: "Разрешить" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("WhatsApp: «Разрешить» - окно прав, затем вопрос о перезапуске", async ({ page }) => {
  const errors = await open(page, "platform=win&storehold");
  await search(page, "вацап");
  await option(page, "WhatsApp").getByRole("button").click();
  await expect(row(page)).toContainText("Нужно разрешение Windows");
  expect(await read<string[]>(page, "__storeAdded")).toEqual(["5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"]);
  // До разрешения ничего не применялось.
  expect(await read<string[]>(page, "__storeApplied")).toEqual([]);
  await row(page).getByRole("button", { name: "Разрешить" }).click();
  await expect(row(page)).toContainText("Разрешите в окне Windows");
  await page.evaluate(() => (window as unknown as W).__storeRelease?.());
  // Открытый WhatsApp не закрывается молча: сначала вопрос.
  await expect(row(page)).toContainText("Перезапустить WhatsApp?");
  await expect(row(page)).toContainText("Окно закроется и сразу откроется через прокси");
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
  await row(page).getByRole("button", { name: "Перезапустить", exact: true }).click();
  await expect(row(page)).toContainText("Сообщения через прокси. Звонки могут идти напрямую");
  expect(await read<string[]>(page, "__relaunched")).toEqual(["custom-2"]);
  expect(await read<string[]>(page, "__storeApplied")).toEqual(["custom-2"]);
  expect(errors).toEqual([]);
});

test("WhatsApp: от перезапуска можно отказаться - строка честно пишет «Открыт без прокси»", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ask");
  await row(page).getByRole("button", { name: "Разрешить" }).click();
  await expect(row(page)).toContainText("Перезапустить WhatsApp?");
  await row(page).getByRole("button", { name: "Отмена" }).click();
  await expect(row(page)).toContainText("Открыт без прокси");
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
  // «Перезапустить» в строке - тоже с вопросом.
  await row(page).getByRole("button", { name: "Перезапустить" }).click();
  await expect(row(page)).toContainText("Перезапустить WhatsApp?");
  await row(page).getByRole("button", { name: "Перезапустить", exact: true }).click();
  await expect(row(page)).toContainText("Сообщения через прокси");
  expect(errors).toEqual([]);
});

test("WhatsApp закрыт: после разрешения перезапуск не нужен", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ask&noapps");
  await row(page).getByRole("button", { name: "Разрешить" }).click();
  await expect(row(page)).toContainText("Готово. WhatsApp пойдёт через прокси при любом запуске");
  await expect(row(page)).toContainText("Через прокси при любом запуске");
  await expect(row(page)).not.toContainText("Перезапустить WhatsApp?");
  expect(errors).toEqual([]);
});

test("отказ в окне прав: «Разрешение не дано», строка ждёт разрешения", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ask&storefail");
  await row(page).getByRole("button", { name: "Разрешить" }).click();
  await expect(row(page)).toContainText("Разрешение не дано");
  await expect(row(page)).toContainText("Нужно разрешение Windows");
  await expect(row(page).getByRole("button", { name: "Разрешить" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("прокси не пускает WhatsApp (403): «Выбрать другой» и смена прокси", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=forbidden");
  await expect(row(page)).toContainText("Этот прокси не пускает WhatsApp");
  await row(page).getByRole("button", { name: "Выбрать другой" }).click();
  const d = page.getByRole("dialog");
  await expect(d.getByTestId("store-forbidden")).toContainText("Этот прокси не пускает WhatsApp. Выберите другой");
  await expect(d.getByRole("radio").filter({ hasText: "Claude main" })).toContainText("не пускает");
  await expect(d.getByRole("radio").filter({ hasText: "Прокси 2" })).not.toContainText("не пускает");
  // Переключателей защиты и «Весь трафик» у такой программы нет.
  await expect(d.getByText("Не пускать мимо прокси")).toHaveCount(0);
  await expect(d.getByText("Весь трафик через прокси")).toHaveCount(0);
  await d.getByRole("radio").filter({ hasText: "Прокси 2" }).click();
  await d.getByRole("button", { name: "Сохранить" }).click();
  await expect(d.getByText("Сохранено - мост перезапущен")).toBeVisible();
  await expect(d.getByTestId("store-forbidden")).toHaveCount(0);
  await d.getByRole("button", { name: "Закрыть" }).first().click();
  await expect(row(page)).not.toContainText("не пускает");
  await expect(row(page).getByRole("button", { name: "Выбрать другой" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("чужая настройка Windows: прокси не включается, кнопки «Разрешить» нет", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=conflict");
  await expect(row(page)).toContainText("Мешает настройка другой программы");
  await expect(row(page).getByRole("button", { name: "Разрешить" })).toHaveCount(0);
  await row(page).getByRole("button", { name: "Настройки - WhatsApp" }).click();
  await expect(page.getByRole("dialog")).toContainText(
    "Другая программа уже задала настройки для таких приложений. Прокси не включится",
  );
  expect(errors).toEqual([]);
});

test("пауза: WhatsApp без связи, так и написано", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ready&paused=15");
  await expect(row(page)).toContainText("Пока прокси на паузе, WhatsApp без связи");
  expect(errors).toEqual([]);
});

test("убрать WhatsApp: предупреждение про окно прав", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ready");
  await row(page).getByRole("button", { name: "Настройки - WhatsApp" }).click();
  const d = page.getByRole("dialog");
  await d.getByRole("button", { name: "Убрать из списка" }).click();
  await expect(d).toContainText("Windows спросит разрешение, чтобы убрать настройку прокси");
  expect(errors).toEqual([]);
});

test("Mac: WhatsApp находится, но честно - пока нельзя", async ({ page }) => {
  const errors = await open(page, "");
  await search(page, "whats");
  const wa = option(page, "WhatsApp");
  await expect(wa).toContainText("На Mac эту программу пока нельзя пустить через прокси");
  await expect(wa).toHaveAttribute("aria-disabled", "true");
  await wa.getByRole("button").click({ force: true });
  await page.waitForTimeout(300);
  await expect(page.locator('[data-app-id^="custom-"]')).toHaveCount(1);
  expect(errors).toEqual([]);
});

test("600x520: подписи про звонки и паузу не обрезаются", async ({ page }) => {
  for (const q of ["wa=ready", "wa=ready&paused=15"]) {
    await open(page, `platform=win&${q}`, { width: 600, height: 520 });
    const clipped = await row(page).evaluate((el) =>
      [...el.querySelectorAll<HTMLElement>("span")]
        .filter((s) => s.scrollWidth > s.clientWidth + 1 && /прокси/.test(s.textContent ?? ""))
        .map((s) => s.textContent),
    );
    expect(clipped).toEqual([]);
  }
});
