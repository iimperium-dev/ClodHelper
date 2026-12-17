import { expect, test, type Page } from "@playwright/test";

/*
  1.1.0f: поиск «Своя программа» находит программы из магазина Windows
  (WhatsApp, Калькулятор, магазинный Slack). Ничего не добавляется само:
  только по нажатию. WhatsApp - окно на движке Edge: прокси ему ставит
  настройка Windows, одно окно прав. Его спрашивает сам клик в поиске:
  отказ - ничего не добавлено, строки «добавлен, но не работает» нет.
  Открытый WhatsApp подхватит настройку только после перезапуска - его
  спрашивают, молча не закрывают. Калькулятор закрыт от прокси песочницей
  Windows: строка видна (внизу, только на точный запрос), тихая, по клику -
  спокойная причина. На Mac WhatsApp - честная тихая строка.

  Стенд: ?platform=win - поиск находит WhatsApp, Калькулятор, Камеру,
  Блокнот и Slack; ?wa=ask|ready|direct|closed|conflict|envconflict|forbidden|known|leak -
  WhatsApp уже в списке (custom-2); known - сам WhatsApp ходит к Meta напрямую
  (фото профилей для панелей Windows), строка зелёная; leak - окно чата частично напрямую; ?storefail - отказ в окне прав;
  ?storeconflict - чужая настройка у WhatsApp из поиска; ?storehold - окно
  прав ждёт window.__storeRelease(); ?storeforbidden - первый прокси не
  пускает WhatsApp, добавленный поиском; ?waorphan[=nobridge] - настройка
  WhatsApp осталась без строки.
*/

type W = Window & {
  __storeApplied?: string[];
  __storeAdded?: string[];
  __storeProbed?: string[];
  __relaunched?: string[];
  __storeRelease?: () => void;
};

const WA = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App";
const READY_NOTE = "Сообщения, фото и голосовые идут через прокси. Звонки могут идти напрямую.";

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
const input = (page: Page) => page.getByPlaceholder("Название программы");

async function search(page: Page, q: string) {
  await page.getByRole("button", { name: "Своя программа" }).click();
  await input(page).fill(q);
}

async function settings(page: Page) {
  await row(page).getByRole("button", { name: "Настройки - WhatsApp" }).click();
  return page.getByRole("dialog");
}

test("поиск находит программы из магазина Windows и по-русски", async ({ page }) => {
  const errors = await open(page, "platform=win");
  await search(page, "вацап");
  await expect(option(page, "WhatsApp")).toContainText("Microsoft Store · спросит разрешение Windows");
  await input(page).fill("whats");
  await expect(option(page, "WhatsApp")).toBeVisible();
  await input(page).fill("ватс");
  await expect(option(page, "WhatsApp")).toBeVisible();
  // Поиск сам ничего не добавляет.
  await expect(row(page)).toHaveCount(0);
  expect(await read<string[]>(page, "__storeAdded")).toEqual([]);
  expect(errors).toEqual([]);
});

test("«пока нельзя»: тихая строка внизу, только на точный запрос, по клику - причина", async ({ page }) => {
  const errors = await open(page, "platform=win");
  await search(page, "ка");
  // Две буквы: тихие строки не забивают подсказки.
  await expect(option(page, "Калькулятор")).toHaveCount(0);
  await input(page).fill("Калькул");
  const calc = option(page, "Калькулятор");
  await expect(calc).toContainText("Microsoft Store · пока нельзя через прокси");
  await expect(calc).toHaveAttribute("aria-disabled", "true");
  await calc.getByRole("button").click({ force: true });
  await expect(page.getByTestId("search-reason")).toHaveText("Windows не даёт этой программе подключиться к мосту");
  await input(page).press("Enter");
  await page.waitForTimeout(300);
  expect(await read<string[]>(page, "__storeAdded")).toEqual([]);
  await expect(page.locator('[data-app-id^="custom-"]')).toHaveCount(1);
  await input(page).fill("Блок");
  await option(page, "Блокнот").getByRole("button").click({ force: true });
  await expect(page.getByTestId("search-reason")).toHaveText("Для этой программы пока нет способа");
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

test("WhatsApp из поиска: сначала окно прав, строка - только после согласия, затем вопрос о перезапуске", async ({ page }) => {
  const errors = await open(page, "platform=win&storehold");
  await search(page, "вацап");
  await option(page, "WhatsApp").getByRole("button").click();
  await expect(page.getByTestId("search-asking")).toHaveText("Сейчас Windows спросит разрешение…");
  // Пока окно прав открыто, строки нет.
  await expect(row(page)).toHaveCount(0);
  expect(await read<string[]>(page, "__storeAdded")).toEqual([]);
  await page.evaluate(() => (window as unknown as W).__storeRelease?.());
  // Открытый WhatsApp не закрывается молча: сразу вопрос.
  await expect(row(page)).toContainText("Перезапустить WhatsApp?");
  await expect(row(page)).toContainText("Закроется и откроется снова. Идущий звонок прервётся");
  expect(await read<string[]>(page, "__storeAdded")).toEqual([WA]);
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
  await row(page).getByRole("button", { name: "Перезапустить", exact: true }).click();
  await expect(row(page)).toContainText("Через мост");
  await expect(row(page).getByTestId("row-note")).toHaveText("Звонки могут идти напрямую");
  expect(await read<string[]>(page, "__relaunched")).toEqual(["custom-2"]);
  expect(errors).toEqual([]);
});

test("WhatsApp из поиска: отказ в окне прав - ничего не добавлено, причина в поиске", async ({ page }) => {
  const errors = await open(page, "platform=win&storefail");
  await search(page, "whats");
  await option(page, "WhatsApp").getByRole("button").click();
  await expect(page.getByText("Разрешение не дано")).toBeVisible();
  await expect(row(page)).toHaveCount(0);
  expect(await read<string[]>(page, "__storeAdded")).toEqual([]);
  // Поиск открыт: можно попробовать ещё раз.
  await expect(option(page, "WhatsApp")).toBeVisible();
  expect(errors).toEqual([]);
});

test("WhatsApp из поиска: чужая настройка - понятный отказ с именем программы", async ({ page }) => {
  const errors = await open(page, "platform=win&storeconflict");
  await search(page, "whats");
  await option(page, "WhatsApp").getByRole("button").click();
  await expect(
    page.getByText("Другая программа уже задала WhatsApp свою настройку. Clod Helper её не трогает, поэтому прокси не включится"),
  ).toBeVisible();
  await expect(row(page)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("«Разрешить» в строке: окно прав, вопрос о перезапуске; отказ - честный статус", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ask&storehold");
  await expect(row(page)).toContainText("Нужно разрешение Windows");
  await row(page).getByRole("button", { name: "Разрешить" }).click();
  await expect(row(page)).toContainText("Разрешите в окне Windows");
  await page.evaluate(() => (window as unknown as W).__storeRelease?.());
  await expect(row(page)).toContainText("Перезапустить WhatsApp?");
  await row(page).getByRole("button", { name: "Отмена" }).click();
  await expect(row(page)).toContainText("Открыт до настройки - идёт мимо моста");
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
  // «Перезапустить» в строке - тоже с вопросом.
  await row(page).getByRole("button", { name: "Перезапустить" }).click();
  await expect(row(page)).toContainText("Перезапустить WhatsApp?");
  await row(page).getByRole("button", { name: "Перезапустить", exact: true }).click();
  await expect(row(page)).toContainText("Через мост");
  expect(await read<string[]>(page, "__storeApplied")).toEqual(["custom-2"]);
  expect(errors).toEqual([]);
});

test("WhatsApp закрыт: после разрешения - «Готово», перезапуск не нужен", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ask&noapps");
  await row(page).getByRole("button", { name: "Разрешить" }).click();
  await expect(row(page)).toContainText("Готово");
  await expect(row(page)).toContainText("Настроен · откроется через мост");
  await expect(row(page)).not.toContainText("Перезапустить WhatsApp?");
  expect(errors).toEqual([]);
});

test("отказ в окне прав из строки: «Разрешение не дано», строка ждёт разрешения", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ask&storefail");
  await row(page).getByRole("button", { name: "Разрешить" }).click();
  await expect(row(page)).toContainText("Разрешение не дано");
  await expect(row(page)).toContainText("Нужно разрешение Windows");
  await expect(row(page).getByRole("button", { name: "Разрешить" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("настройки WhatsApp: «Разрешить», перезапуск с вопросом, без «через мост»", async ({ page }) => {
  let errors = await open(page, "platform=win&wa=ask&noapps");
  let d = await settings(page);
  await expect(d.getByRole("button", { name: "Перезапустить через мост" })).toHaveCount(0);
  await d.getByRole("button", { name: "Разрешить" }).click();
  await expect(d.getByText("Готово", { exact: true })).toBeVisible();
  expect(await read<string[]>(page, "__storeApplied")).toEqual(["custom-2"]);
  expect(errors).toEqual([]);

  errors = await open(page, "platform=win&wa=ready");
  d = await settings(page);
  await expect(d.getByRole("button", { name: "Разрешить" })).toHaveCount(0);
  await expect(d.getByRole("button", { name: "Перезапустить через мост" })).toHaveCount(0);
  await d.getByRole("button", { name: "Перезапустить WhatsApp" }).click();
  await expect(d).toContainText("Идущий звонок прервётся");
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
  await d.getByRole("button", { name: "Перезапустить", exact: true }).click();
  await expect(d.getByText("Перезапущено")).toBeVisible();
  expect(await read<string[]>(page, "__relaunched")).toEqual(["custom-2"]);
  expect(errors).toEqual([]);
});

test("прокси не пускает WhatsApp (403): без «Авто», пометка после «основной», смена и проверка", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=forbidden");
  await expect(row(page)).toContainText("Этот прокси не пускает WhatsApp");
  await row(page).getByRole("button", { name: "Выбрать другой" }).click();
  const d = page.getByRole("dialog");
  await expect(d.getByTestId("store-forbidden")).toHaveText("Выберите прокси, который пускает WhatsApp");
  // «Авто» взял бы самый быстрый прокси - а он может не пускать.
  await expect(d.getByRole("radio").filter({ hasText: "Авто" })).toHaveCount(0);
  await expect(d.getByRole("radio").filter({ hasText: "Claude main" })).toContainText(/основной·\s*не пускает/);
  await expect(d.getByRole("radio").filter({ hasText: "Прокси 2" })).not.toContainText("не пускает");
  // Пока прокси не пускает, про звонки не говорим.
  await expect(d.getByText("Звонки могут идти напрямую")).toHaveCount(0);
  await expect(d.getByText("Не пускать мимо прокси")).toHaveCount(0);
  await expect(d.getByText("Весь трафик через прокси")).toHaveCount(0);
  await d.getByRole("radio").filter({ hasText: "Прокси 2" }).click();
  await d.getByRole("button", { name: "Сохранить" }).click();
  // Прокси WhatsApp мост берёт на ходу: ответы Claude и звонки не рвутся.
  await expect(d.getByText("Сохранено", { exact: true })).toBeVisible();
  await expect(d.getByText("мост перезапущен")).toHaveCount(0);
  expect(await read<string[]>(page, "__storeProbed")).toEqual(["custom-2"]);
  await expect(d.getByTestId("store-forbidden")).toHaveCount(0);
  await expect(d.getByText(READY_NOTE)).toBeVisible();
  await d.getByRole("button", { name: "Закрыть" }).first().click();
  await expect(row(page)).not.toContainText("не пускает");
  await expect(row(page).getByRole("button", { name: "Выбрать другой" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("смена прокси сервиса (Telegram) - «мост перезапущен», только когда мост перезапустился", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ready");
  await page.getByText("Telegram", { exact: true }).first().hover();
  await page.getByRole("button", { name: "Настройки - Telegram" }).click();
  const d = page.getByRole("dialog");
  await d.getByRole("radio").filter({ hasText: "Прокси 2" }).click();
  await d.getByRole("button", { name: "Сохранить" }).click();
  await expect(d.getByText("Сохранено - мост перезапущен")).toBeVisible();
  expect(errors).toEqual([]);
});

test("чужая настройка и переменная Windows: прокси не включается, кнопок нет, текст с именем", async ({ page }) => {
  let errors = await open(page, "platform=win&wa=conflict");
  await expect(row(page)).toContainText("Мешает настройка другой программы");
  await expect(row(page).getByRole("button", { name: "Разрешить" })).toHaveCount(0);
  let d = await settings(page);
  await expect(d.getByTestId("store-conflict")).toHaveText(
    "Другая программа уже задала WhatsApp свою настройку. Clod Helper её не трогает, поэтому прокси не включится",
  );
  await expect(d.getByRole("button", { name: "Разрешить" })).toHaveCount(0);
  await expect(d.getByRole("button", { name: /^Перезапустить/ })).toHaveCount(0);
  expect(errors).toEqual([]);

  errors = await open(page, "platform=win&wa=envconflict");
  await expect(row(page)).toContainText("Мешает настройка Windows");
  d = await settings(page);
  await expect(d.getByTestId("store-conflict")).toHaveText(
    "В Windows задана настройка, которая перебивает прокси для WhatsApp. Clod Helper её не трогает",
  );
  expect(errors).toEqual([]);
});

test("WhatsApp закрыт: тихо «Настроен · откроется через мост»", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=closed");
  await expect(row(page)).toContainText("Настроен · откроется через мост");
  await expect(row(page).getByTestId("row-note")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("сам WhatsApp к Meta напрямую (фото профилей для панелей Windows): строка зелёная, без «мимо моста»", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=known");
  await expect(row(page)).toContainText("Через мост · 5 соединений");
  await expect(row(page)).not.toContainText("мимо");
  await expect(row(page).locator(".text-vb-warn")).toHaveCount(0);
  await expect(row(page).getByTestId("row-note")).toHaveText("Звонки могут идти напрямую");
  await expect(row(page).getByRole("button", { name: "Перезапустить" })).toHaveCount(0);
  const d = await settings(page);
  await expect(d.getByText(READY_NOTE)).toBeVisible();
  expect(errors).toEqual([]);
});

test("окно чата WhatsApp частично напрямую: «Открыт до настройки», как и без единого соединения через мост", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=leak");
  await expect(row(page)).toContainText("Открыт до настройки - идёт мимо моста");
  await expect(row(page)).not.toContainText("Частично");
  await expect(row(page).locator(".text-vb-warn").first()).toBeVisible();
  await row(page).getByRole("button", { name: "Перезапустить" }).click();
  await expect(row(page)).toContainText("Перезапустить WhatsApp?");
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
  expect(errors).toEqual([]);
});

test("подпись в настройках WhatsApp: не больше двух строк на 600x520 и 700x580, без длинных тире", async ({ page }) => {
  for (const size of [{ width: 600, height: 520 }, { width: 700, height: 580 }]) {
    const errors = await open(page, "platform=win&wa=known", size);
    const d = await settings(page);
    const note = d.getByText(READY_NOTE);
    await expect(note).toBeVisible();
    const m = await note.evaluate((el) => {
      const cs = getComputedStyle(el);
      const inner = el.clientHeight - parseFloat(cs.paddingTop) - parseFloat(cs.paddingBottom);
      return { lines: Math.round(inner / parseFloat(cs.lineHeight)), clipped: el.scrollWidth > el.clientWidth + 1 };
    });
    expect(m.clipped).toBe(false);
    expect(m.lines).toBeLessThanOrEqual(2);
    expect(await d.textContent()).not.toMatch(/[—–→]/);
    expect(await row(page).textContent()).not.toMatch(/[—–→]/);
    expect(errors).toEqual([]);
  }
});

test("пауза: WhatsApp без связи - в строке и в меню паузы", async ({ page }) => {
  let errors = await open(page, "platform=win&wa=ready&paused=15");
  await expect(row(page)).toContainText("На паузе WhatsApp без связи");
  expect(errors).toEqual([]);

  // Telegram ходит другим прокси (tg=other): в меню - Claude и WhatsApp.
  errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/mock.html?still&platform=win&wa=ready&tg=other");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("button", { name: "Поставить мост на паузу" }).click();
  await expect(page.getByRole("menu", { name: "Пауза моста" })).toContainText(
    "Claude и WhatsApp на паузе работать не будут - они настроены только через мост",
  );
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByText("Claude и WhatsApp без связи", { exact: true })).toBeVisible({ timeout: 5000 });
  expect(errors).toEqual([]);
});

test("убрать WhatsApp: окно прав и просьба перезапустить открытый", async ({ page }) => {
  const errors = await open(page, "platform=win&wa=ready");
  const d = await settings(page);
  await d.getByRole("button", { name: "Убрать из списка" }).click();
  await expect(d).toContainText("Windows спросит разрешение, чтобы убрать настройку прокси. WhatsApp потом перезапустите");
  expect(errors).toEqual([]);
});

test("настройка осталась без строки: плашка и «Снять настройку»", async ({ page }) => {
  let errors = await open(page, "platform=win&waorphan");
  const note = page.getByTestId("store-orphans");
  await expect(note).toContainText("Осталась настройка прокси для WhatsApp, а в списке его нет");
  await note.getByRole("button", { name: "Снять настройку" }).click();
  await expect(note).toHaveCount(0);
  expect(errors).toEqual([]);

  errors = await open(page, "platform=win&waorphan=nobridge&storefail");
  await expect(note).toContainText("WhatsApp без связи: настройка ведёт в мост, а моста нет");
  await note.getByRole("button", { name: "Снять настройку" }).click();
  await expect(note).toContainText("Разрешение не дано");
  expect(errors).toEqual([]);
});

test("Mac: WhatsApp находится, но честно - пока нельзя", async ({ page }) => {
  const errors = await open(page, "");
  await search(page, "wh");
  await expect(option(page, "WhatsApp")).toHaveCount(0);
  await input(page).fill("whats");
  const wa = option(page, "WhatsApp");
  await expect(wa).toContainText("Пока нельзя пустить через прокси");
  await expect(wa).toHaveAttribute("aria-disabled", "true");
  await wa.getByRole("button").click({ force: true });
  await expect(page.getByTestId("search-reason")).toHaveText("На Mac эту программу пока нельзя пустить через прокси");
  await page.waitForTimeout(300);
  await expect(page.locator('[data-app-id^="custom-"]')).toHaveCount(1);
  expect(errors).toEqual([]);
});

test("600x520: подписи про звонки и паузу не обрезаются", async ({ page }) => {
  for (const q of ["wa=ready", "wa=ready&paused=15", "wa=direct", "wa=known", "wa=leak"]) {
    await open(page, `platform=win&${q}`, { width: 600, height: 520 });
    const clipped = await row(page).evaluate((el) =>
      [...el.querySelectorAll<HTMLElement>("span, div")]
        .filter((s) => s.scrollWidth > s.clientWidth + 1 && /(прокси|мост|связи|Звонки)/.test(s.textContent ?? ""))
        .filter((s) => s.children.length === 0)
        .map((s) => s.textContent),
    );
    expect(clipped).toEqual([]);
  }
});
