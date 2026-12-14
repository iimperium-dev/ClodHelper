import { expect, test, type Page } from "@playwright/test";

/*
  Мастер 1.1.0: браузер - только по просьбе.
  - Установка браузер не трогает: фазы нет.
  - «Готово»: строка «Сайты claude.ai и chatgpt.com в браузере» с кнопкой
    «Включить». Кнопка включает режим «Сайтов»: «Во всех браузерах» или, если он
    выбран, «только в выбранных» (?wizbrowser=selected). Нельзя (чужой прокси) -
    одна строка почему, без кнопки. Ошибка - коротко, кнопка остаётся.
  - «Готово» помещается в окно 700x580 без прокрутки во всех состояниях.
  - «Включить снова» из отключённой программы: на шаге прокси «Отмена» - назад,
    ничего не меняя.
  Стенд: ?wizbrowser=on|foreign|selected|empty|err|cancel|gone|fail, ?wizbrowserslow,
  ?noenv, ?claudeerr=long|bare, window.__browserEnables - режимы нажатий,
  window.__invokes - все вызовы.
*/

type W = Window & { __browserEnables?: string[]; __invokes?: string[]; __restoreRuns?: number; __wizRelease?: () => void };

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
}

const enables = (page: Page) => page.evaluate(() => (window as unknown as W).__browserEnables ?? []);
const enableBtn = (page: Page) => page.getByRole("button", { name: "Включить", exact: true });

test("установка не трогает браузер, «Готово» спрашивает: «Включить» - «Во всех браузерах»", async ({ page }) => {
  const errors = collectErrors(page);
  await start(page, "&platform=win&wizhold");
  await expect(page.getByText("Готовлю профили приложений")).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText(/браузер/i)).toHaveCount(0);
  await page.waitForFunction(() => typeof (window as unknown as W).__wizRelease === "function");
  await page.evaluate(() => (window as unknown as W).__wizRelease!());

  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText("Сайты claude.ai и chatgpt.com в браузере")).toBeVisible();
  expect(await enables(page)).toEqual([]);
  await enableBtn(page).click();
  await expect(page.getByText("Браузер: claude.ai и chatgpt.com идут через мост", { exact: true })).toBeVisible();
  await expect(enableBtn(page)).toHaveCount(0);
  expect(await enables(page)).toEqual(["all"]);
  expect(errors).toEqual([]);
});

test("режим «только в выбранных»: кнопка включает его и честно говорит про перезапуск", async ({ page }) => {
  await start(page, "&platform=win&wizbrowser=selected");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Сайты claude.ai и chatgpt.com в выбранных браузерах")).toBeVisible();
  await enableBtn(page).click();
  await expect(page.getByText("Браузер: claude.ai и chatgpt.com пойдут через мост после перезапуска браузера")).toBeVisible();
  expect(await enables(page)).toEqual(["selected"]);
});

test("уже идут через мост: строка без кнопки", async ({ page }) => {
  await start(page, "&platform=win&wizbrowser=on");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Браузер: claude.ai и chatgpt.com идут через мост", { exact: true })).toBeVisible();
  await expect(enableBtn(page)).toHaveCount(0);
});

for (const [kind, why] of [
  ["foreign", "В системе уже есть другой прокси, браузер не трогаю. Включить можно в «Сайтах»"],
  ["empty", "Браузеры для сайтов не выбраны. Выбрать можно в «Сайтах»"],
  ["fail", "Браузер не подключён. Включить можно в «Сайтах»"],
] as const) {
  test(`включать нельзя (${kind}): одна строка почему, без кнопки`, async ({ page }) => {
    await start(page, `&platform=win&wizbrowser=${kind}`);
    await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText(why)).toBeVisible();
    await expect(enableBtn(page)).toHaveCount(0);
    expect(await enables(page)).toEqual([]);
  });
}

test("не вышло: коротко по-человечески, «Включить» остаётся для повтора", async ({ page }) => {
  await start(page, "&platform=win&wizbrowser=err");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await enableBtn(page).click();
  await expect(page.getByText("Браузер не подключился. Попробуйте ещё раз или включите в «Сайтах»")).toBeVisible();
  await expect(enableBtn(page)).toBeEnabled();
  await enableBtn(page).click();
  await expect.poll(() => enables(page)).toEqual(["all", "all"]);
});

test("отказ в окне прав и чужой прокси, появившийся после показа кнопки", async ({ page }) => {
  await start(page, "&platform=win&wizbrowser=cancel");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await enableBtn(page).click();
  await expect(page.getByText("Разрешение не дано, браузеры остались как были")).toBeVisible();

  await start(page, "&platform=win&wizbrowser=gone");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await enableBtn(page).click();
  await expect(page.getByText("В системе уже есть другой прокси, браузер не трогаю. Включить можно в «Сайтах»")).toBeVisible();
  await expect(enableBtn(page)).toHaveCount(0);
});

test("клавиатура: кнопка ушла - фокус на «Открыть Clod Helper», ошибка - фокус остаётся на «Включить»", async ({ page }) => {
  await start(page, "&platform=win");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await enableBtn(page).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Браузер: claude.ai и chatgpt.com идут через мост", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeFocused();

  await start(page, "&platform=win&wizbrowser=err");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await enableBtn(page).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Браузер не подключился. Попробуйте ещё раз или включите в «Сайтах»")).toBeVisible();
  await expect(enableBtn(page)).toBeFocused();
  // Пока идёт включение, повторное нажатие ничего не делает.
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect.poll(() => enables(page)).toEqual(["all", "all"]);
});

test("кнопки «Включить» и строки Claude Desktop не слипаются", async ({ page }) => {
  for (const [query, other] of [
    ["&platform=win", "Открыть Claude"],
    ["&platform=win&claudeerr", "Подключить"],
    ["&platform=win&claudeopen", "Перезапустить Claude"],
  ] as const) {
    await start(page, query);
    await expect(enableBtn(page)).toBeVisible({ timeout: 15_000 });
    const a = (await enableBtn(page).boundingBox())!;
    const b = (await page.getByRole("button", { name: other, exact: true }).boundingBox())!;
    expect(b.y - (a.y + a.height), query).toBeGreaterThanOrEqual(4);
  }
});

test("пока браузер не ответил, место под кнопку занято: строки ниже не прыгают", async ({ page }) => {
  await start(page, "&platform=win&wizbrowserslow");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  const claude = page.getByRole("button", { name: "Открыть Claude", exact: true });
  await expect(enableBtn(page)).toHaveCount(0);
  const before = (await claude.boundingBox())!.y;
  await expect(enableBtn(page)).toBeVisible();
  expect((await claude.boundingBox())!.y).toBe(before);
});

test("после «Включить» кнопка уходит, а строки ниже стоят на месте и текст в одну строку", async ({ page }) => {
  for (const query of ["&platform=win", "&platform=win&wizbrowser=selected"]) {
    await start(page, query);
    await expect(enableBtn(page)).toBeVisible({ timeout: 15_000 });
    const claude = page.getByRole("button", { name: "Открыть Claude", exact: true });
    const before = (await claude.boundingBox())!.y;
    await enableBtn(page).click();
    await expect(page.getByText(/^Браузер: claude\.ai и chatgpt\.com/)).toBeVisible();
    await expect(enableBtn(page)).toHaveCount(0);
    expect((await claude.boundingBox())!.y, query).toBe(before);
    const line = page.getByText(/^Браузер: claude\.ai и chatgpt\.com/);
    const h = await line.evaluate((el) => el.getBoundingClientRect().height);
    expect(h, query).toBeLessThan(25);
  }
});

test("проверка не прошла: у Claude Desktop нет кнопки «Открыть Claude», текст честный", async ({ page }) => {
  for (const [query, heading] of [
    ["&platform=win&wizfail=auth", /проверка не прошла/],
    ["&platform=win&ru", /Почти готово/],
  ] as const) {
    await start(page, query);
    await expect(page.getByRole("heading", { name: heading })).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("Claude Desktop подключён к мосту, заработает с рабочим прокси")).toBeVisible();
    await expect(page.getByRole("button", { name: /Открыть Claude$|Перезапустить Claude/ })).toHaveCount(0);
    await expect(page.getByText("Claude Desktop подключён и откроется уже через мост")).toHaveCount(0);
  }
});

test("терминал напрямую: подсказка - простой фразой, куда идти", async ({ page }) => {
  for (const query of ["&platform=win&noenv", "&platform=win&noenv&noclaude"]) {
    await start(page, query);
    // Без Claude Desktop мастер сначала предлагает его поставить - пропускаем.
    if (query.includes("noclaude")) await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 15_000 });
    const hint = page.getByText("Терминал пока идёт напрямую. Включите в «Приложениях», в настройках Claude Desktop");
    await expect(hint).toBeVisible({ timeout: 15_000 });
    expect(await hint.evaluate((el) => el.getBoundingClientRect().height), query).toBeLessThan(25);
  }
});

test("Claude Desktop не подключился без причины: запасной текст, куда идти", async ({ page }) => {
  await start(page, "&platform=win&claudeerr=bare");
  await expect(page.getByRole("heading", { name: "Почти готово" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Claude Desktop пока идёт напрямую. Подключите его в «Приложениях»")).toBeVisible();
  await expect(page.getByRole("button", { name: "Подключить" })).toBeVisible();
});

// «Готово» без прокрутки на 700x580: успех, кнопка браузера, провал проверки,
// Россия, Claude Desktop не подключился (короткая и самая длинная причина).
const NO_SCROLL: [string, string, RegExp, boolean?][] = [
  ["Windows, успех и «Включить»", "&platform=win", /Всё работает/, true],
  ["macOS, успех и «Включить»", "", /Всё работает/, true],
  ["Windows, браузер уже через мост", "&platform=win&wizbrowser=on", /Всё работает/],
  ["Windows, чужой прокси", "&platform=win&wizbrowser=foreign", /Всё работает/],
  ["Windows, «только в выбранных» после «Включить»", "&platform=win&wizbrowser=selected", /Всё работает/, true],
  ["Windows, ошибка браузера", "&platform=win&wizbrowser=err", /Всё работает/, true],
  ["проверка прокси не прошла", "&platform=win&wizfail", /проверка не прошла/],
  ["прокси не принял пароль", "&platform=win&wizfail=auth", /проверка не прошла/],
  ["Россия", "&platform=win&ru", /Почти готово/],
  ["Windows, Claude Desktop не подключился", "&platform=win&claudeerr", /Почти готово/, true],
  ["Windows, самая длинная причина Claude Desktop", "&platform=win&claudeerr=long", /Почти готово/, true],
  ["macOS, Claude Desktop не подключился", "&claudeerr", /Почти готово/, true],
  ["Windows, Claude Desktop не подключился и ошибка браузера", "&platform=win&claudeerr=long&wizbrowser=err", /Почти готово/, true],
  // Самое тесное: терминал напрямую, причина Claude Desktop и отчёт в подвале, ошибка браузера.
  ["Windows, терминал напрямую, Claude Desktop и ошибка браузера", "&platform=win&noenv&claudeerr=long&wizbrowser=err", /Почти готово/, true],
  ["macOS, терминал напрямую, Claude Desktop и ошибка браузера", "&noenv&claudeerr=long&wizbrowser=err", /Почти готово/, true],
  ["Windows, терминал напрямую и проверка не прошла", "&platform=win&noenv&wizfail=auth", /проверка не прошла/],
];

for (const [name, query, heading, click] of NO_SCROLL) {
  test(`«Готово» без прокрутки на 700x580: ${name}`, async ({ page }) => {
    await start(page, query);
    await expect(page.getByRole("heading", { name: heading })).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("Ищу причину…")).toHaveCount(0);
    if (click) {
      // После нажатия строка браузера меняется: итог или ошибка - тоже в одну строку.
      await enableBtn(page).click();
      await expect.poll(() => enables(page)).toHaveLength(1);
      await expect(page.locator("main svg.animate-spin")).toHaveCount(0);
    }
    const m = await page.evaluate(() => {
      const main = document.querySelector("main")!;
      return { sh: main.scrollHeight, ch: main.clientHeight };
    });
    expect(m.ch).toBeGreaterThan(400);
    expect(m.sh).toBe(m.ch);
  });
}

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

test("отключили и включили снова: «Готово» спрашивает про браузер, а не включает сам", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&platform=win&off");
  await page.getByRole("region", { name: "Clod Helper отключён" }).getByRole("button", { name: "Включить снова" }).click({ timeout: 20_000 });
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Сайты claude.ai и chatgpt.com в браузере")).toBeVisible();
  expect(await enables(page)).toEqual([]);
  await enableBtn(page).click();
  await expect(page.getByText("Браузер: claude.ai и chatgpt.com идут через мост", { exact: true })).toBeVisible();
  // Мастер прошли - «Отмены» больше нет: программа включена.
  await page.getByRole("button", { name: "Открыть Clod Helper" }).click();
  await expect(page.getByRole("region", { name: "Clod Helper отключён" })).toHaveCount(0);
});
