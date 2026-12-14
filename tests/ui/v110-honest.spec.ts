import { expect, test, type Page } from "@playwright/test";

/*
  1.1.0, честные тексты и запасные кнопки.
  - Пауза: Claude Desktop держит фиксированный прокси моста, защита от утечек
    закрывает прямой выход к Claude и Telegram. Им «напрямую» не обещаем.
    Стенд по умолчанию: политика Claude стоит, защита закрывает Claude,
    Telegram идёт через мост; ?guard=off|tg|all|leaky, ?nopolicy, ?tg=other
    (Telegram не через мост), ?cutfail - другие сочетания.
  - Отчёт о проблеме: отправка не прошла - «Скопировать отчёт».
  - Предложение автообновления: когда оно правда ставится.
*/

async function open(page: Page, query = "", size = { width: 800, height: 600 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?still&platform=win&${query}`);
  return errors;
}

const pauseButton = (page: Page) => page.getByRole("button", { name: "Поставить мост на паузу" });
const menu = (page: Page) => page.getByRole("menu", { name: "Пауза моста" });

async function pauseUntilOn(page: Page) {
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 5000 });
}

// ── Пауза ────────────────────────────────────────────────────────────

test("пауза: Claude под защитой - меню честно говорит, что он не будет работать", async ({ page }) => {
  // Telegram ходит через другой прокси, не через мост: его не называем.
  const errors = await open(page, "tg=other");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText(
    "Claude на паузе работать не будет - он настроен только через мост. Остальное пойдёт напрямую",
  );
  await expect(menu(page)).not.toContainText("Telegram");
  await expect(menu(page)).not.toContainText("Приложения пойдут напрямую");
  expect(errors).toEqual([]);
});

test("пауза: Claude и Telegram под защитой - оба в меню, в шапке и без «напрямую»", async ({ page }) => {
  const errors = await open(page, "guard=all");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText(
    "Claude и Telegram на паузе работать не будут - они настроены только через мост. Остальное пойдёт напрямую",
  );
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 5000 });
  const sub = page.getByText("Claude и Telegram без связи", { exact: true });
  await expect(sub).toBeVisible();
  // Одной строкой под заголовком.
  expect((await sub.boundingBox())!.height).toBeLessThan(22);
  await expect(page.getByText("Приложения идут напрямую")).toHaveCount(0);
  // Боковая панель тоже не обещает «напрямую».
  await page.getByRole("button", { name: "Развернуть панель" }).click();
  await expect(page.getByText("пока не включите")).toBeVisible();
  await expect(page.getByText("приложения напрямую")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("пауза: Telegram подключён к мосту (без защиты) - тоже называем, и после паузы", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText(
    "Claude и Telegram на паузе работать не будут - они настроены только через мост. Остальное пойдёт напрямую",
  );
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост на паузе" })).toBeVisible({ timeout: 5000 });
  // Через стоящий мост соединений у Telegram уже нет, но прокси в нём остался.
  await expect(page.getByText("Claude и Telegram без связи", { exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

test("пауза: только Telegram подключён к мосту - называем только его", async ({ page }) => {
  const errors = await open(page, "guard=off&nopolicy");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Telegram на паузе работать не будет - он настроен только через мост. Остальное пойдёт напрямую");
  await expect(menu(page)).not.toContainText("Claude");
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByText("Telegram без связи", { exact: true })).toBeVisible({ timeout: 5000 });
  expect(errors).toEqual([]);
});

test("пауза: мост стоит с запуска - Telegram через мост не видели, не называем", async ({ page }) => {
  const errors = await open(page, "paused=15&pauseover=1&guard=off&nopolicy");
  await expect(page.getByRole("heading", { name: "Пауза кончилась" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Приложения идут без прокси - запустите мост")).toBeVisible();
  await expect(page.getByText("Telegram без связи")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("пауза: защита Claude стоит, но не держит - Claude Code не называем, только Claude Desktop", async ({ page }) => {
  const errors = await open(page, "guard=leaky&tg=other");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Claude Desktop на паузе работать не будет - он настроен только через мост");
  expect(errors).toEqual([]);
});

test("пауза: защита не держит и политики нет - прежнее «напрямую»", async ({ page }) => {
  const errors = await open(page, "guard=leaky&nopolicy&tg=other");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Приложения пойдут напрямую, без прокси");
  expect(errors).toEqual([]);
});

test("пауза: только политика Claude Desktop (без защиты) - называем именно его", async ({ page }) => {
  const errors = await open(page, "guard=off&tg=other");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Claude Desktop на паузе работать не будет - он настроен только через мост");
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByText("Claude Desktop без связи", { exact: true })).toBeVisible({ timeout: 5000 });
  expect(errors).toEqual([]);
});

test("пауза: только Telegram под защитой", async ({ page }) => {
  // Через мост он сейчас не идёт - называем по защите.
  const errors = await open(page, "guard=tg&nopolicy&tg=other");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Telegram на паузе работать не будет - он настроен только через мост");
  await expect(menu(page)).not.toContainText("Claude");
  expect(errors).toEqual([]);
});

test("пауза: ничего не настроено только через мост - прежнее «напрямую»", async ({ page }) => {
  const errors = await open(page, "guard=off&nopolicy&tg=other");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Приложения пойдут напрямую, без прокси");
  await expect(menu(page)).not.toContainText("работать не будет");
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByText("Приложения идут напрямую")).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("без связи")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("пауза: статусы не читаются - подписи прежние, без ошибок", async ({ page }) => {
  const errors = await open(page, "cutfail");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Приложения пойдут напрямую, без прокси");
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByText("Приложения идут напрямую")).toBeVisible({ timeout: 5000 });
  expect(errors).toEqual([]);
});

test("пауза: пока мост работает и к паузе не тянутся, защиту не опрашиваем", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  const calls = () => page.evaluate(() => ((window as unknown as { __cutCalls?: string[] }).__cutCalls ?? []).length);
  // Окно снова в фокусе - тоже не повод: живая проверка защиты стучится к Claude.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.waitForTimeout(400);
  expect(await calls()).toBe(0);
  // Навели на паузу - спросили заранее, к открытию меню ответ готов.
  await pauseButton(page).hover();
  await expect.poll(calls).toBeGreaterThan(0);
  await pauseButton(page).click();
  await expect(menu(page)).toContainText("Claude и Telegram на паузе работать не будут");
  expect(errors).toEqual([]);
});

test("пауза кончилась, мост не поднялся: кто без связи, жёлтым", async ({ page }) => {
  const errors = await open(page, "paused=15&pauseover=1&guard=all");
  await expect(page.getByRole("heading", { name: "Пауза кончилась" })).toBeVisible({ timeout: 20_000 });
  const sub = page.getByText("Claude и Telegram без связи - запустите мост");
  await expect(sub).toBeVisible();
  await expect(sub).toHaveClass(/text-vb-warn/);
  expect(errors).toEqual([]);
});

test("пауза с таймером: в шапке отсчёт, а не «без связи»", async ({ page }) => {
  const errors = await open(page, "guard=all");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "На 15 минут" }).click();
  await expect(page.getByText("Включится сам через 15 мин")).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("без связи")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("мост остановлен (не пауза): та же честная подпись", async ({ page }) => {
  const errors = await open(page, "nopause&guard=all");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await pauseButton(page).click();
  await page.getByRole("menuitem", { name: "Пока не включу" }).click();
  await expect(page.getByRole("heading", { name: "Мост остановлен" })).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("Claude и Telegram без связи", { exact: true })).toBeVisible();
  expect(errors.filter((e) => !/unknown command|Failed to load resource/.test(e))).toEqual([]);
});

// ── Трей ─────────────────────────────────────────────────────────────

const TRAY = { width: 332, height: 460 };

test("трей: вопрос перед остановкой и подпись после - кто без связи", async ({ page }) => {
  const errors = await open(page, "view=tray&guard=all", TRAY);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  const q = page.getByTestId("tray-stop-confirm");
  await expect(q).toContainText("Остановить мост? Claude и Telegram останутся без связи, остальное пойдёт напрямую.");
  await q.getByRole("button", { name: "Остановить", exact: true }).click();
  await expect(page.getByText("Мост остановлен")).toBeVisible({ timeout: 5000 });
  const sub = page.getByText("Claude и Telegram без связи");
  await expect(sub).toBeVisible();
  // Не обрезана: переносится целиком.
  expect(await sub.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  await expect(page.getByText("приложения без прокси")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("трей: ничего не настроено только через мост - прежние тексты", async ({ page }) => {
  const errors = await open(page, "view=tray&guard=off&nopolicy&tg=other", TRAY);
  await page.getByRole("button", { name: "Остановить мост" }).click();
  const q = page.getByTestId("tray-stop-confirm");
  await expect(q).toContainText("Claude и другие приложения останутся без прокси");
  await q.getByRole("button", { name: "Остановить", exact: true }).click();
  await expect(page.getByText("Мост остановлен")).toBeVisible({ timeout: 5000 });
  await expect(page.getByText("приложения без прокси")).toBeVisible();
  expect(errors).toEqual([]);
});

// ── Проверка по шагам ────────────────────────────────────────────────

async function runChecks(page: Page, query: string) {
  const errors = await open(page, query, { width: 760, height: 600 });
  await page.getByRole("button", { name: "Claude не работает?" }).click({ timeout: 20_000 });
  const dialog = page.getByRole("dialog", { name: "Проверка по шагам" });
  await expect(dialog.getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 15_000 });
  return { errors, bridge: dialog.locator('[data-step="bridge"]') };
}

test("проверка по шагам: мост на паузе, Claude под защитой - «без связи», а не «без прокси»", async ({ page }) => {
  const { errors, bridge } = await runChecks(page, "paused=15");
  await expect(bridge).toHaveAttribute("data-state", "bad");
  await expect(bridge).toContainText("а Claude настроен только через мост, поэтому сейчас он без связи");
  await expect(bridge).not.toContainText("идёт без прокси");
  expect(errors).toEqual([]);
});

test("проверка по шагам: мост на паузе, ничего не настроено - прежняя причина", async ({ page }) => {
  const { errors, bridge } = await runChecks(page, "paused=15&guard=off&nopolicy");
  await expect(bridge).toContainText("Вы поставили мост на паузу, поэтому Claude идёт без прокси.");
  expect(errors).toEqual([]);
});

// ── Отчёт о проблеме ─────────────────────────────────────────────────

/**
 * Буфер обмена стенда: что скопировали и каким способом. inClick - запись
 * началась прямо в обработчике щелчка: WebKit (macOS) иначе её не пускает.
 */
async function stubClipboard(page: Page, fail = false) {
  await page.addInitScript((fail) => {
    const w = window as unknown as { __copied: string[]; __copyCalls: { how: string; inClick: boolean }[]; __inClick: boolean };
    w.__copied = [];
    w.__copyCalls = [];
    w.__inClick = false;
    // Щелчок идёт: от перехвата на window до всплытия обратно на window.
    window.addEventListener("click", () => (w.__inClick = true), true);
    window.addEventListener("click", () => (w.__inClick = false));
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (t: string) => {
          w.__copyCalls.push({ how: "writeText", inClick: w.__inClick });
          if (fail) throw new Error("нет доступа к буферу");
          w.__copied.push(t);
        },
        write: async (items: ClipboardItem[]) => {
          w.__copyCalls.push({ how: "write", inClick: w.__inClick });
          if (fail) throw new Error("нет доступа к буферу");
          for (const it of items) w.__copied.push(await (await it.getType("text/plain")).text());
        },
        readText: async () => "",
      },
    });
  }, fail);
}
const copied = (page: Page) => page.evaluate(() => (window as unknown as { __copied: string[] }).__copied);
const copyCalls = (page: Page) =>
  page.evaluate(() => (window as unknown as { __copyCalls: { how: string; inClick: boolean }[] }).__copyCalls);

async function failedReport(page: Page, query: string) {
  const errors = await open(page, query, { width: 700, height: 580 });
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  await page.getByRole("button", { name: "Сообщить о проблеме" }).click();
  const dialog = page.getByRole("dialog", { name: "Сообщить о проблеме" });
  await dialog.getByLabel("Что случилось").fill("Claude не открывается с утра");
  await dialog.getByLabel(/Как с вами связаться/).fill("@me_in_tg");
  await dialog.getByRole("button", { name: "Отправить" }).click();
  await expect(dialog.getByRole("alert")).toBeVisible({ timeout: 5000 });
  return { errors, dialog };
}

test("отчёт: отправка не прошла - «Скопировать отчёт» кладёт очищенный текст без номера", async ({ page }) => {
  await stubClipboard(page);
  const { errors, dialog } = await failedReport(page, "reportfail");
  // Главное действие по-прежнему «Повторить», копирование - запасной путь рядом с ошибкой.
  await expect(dialog.getByRole("button", { name: "Повторить" })).toBeFocused();
  await dialog.getByRole("button", { name: "Скопировать отчёт" }).click();
  await expect(dialog.getByRole("button", { name: "Скопировано" })).toBeVisible();
  await expect(dialog.getByRole("status")).toHaveText("Отчёт скопирован");
  const [text] = await copied(page);
  expect(text).toContain("Clod Helper 0.9.1, Windows");
  expect(text).toContain("Что случилось:\nClaude не открывается с утра");
  expect(text).toContain("Как связаться: @me_in_tg");
  expect(text).toContain("Состояние программы:\nВерсия: 0.9.1\nПрокси: <proxy>");
  // Номер обращения не показываем: по нему ничего не найти.
  const [nonce] = await page.evaluate(() => (window as unknown as { __reportNonces: string[] }).__reportNonces);
  expect(text).not.toContain(nonce);
  expect(text).not.toContain("nonce");
  expect(text).not.toContain("{");
  // Текст готов заранее: в буфер пишем прямо в щелчке, без ожидания программы.
  expect(await copyCalls(page)).toEqual([{ how: "writeText", inClick: true }]);
  // Надпись возвращается.
  await expect(dialog.getByRole("button", { name: "Скопировать отчёт" })).toBeVisible({ timeout: 4000 });
  // «Повторить» на месте.
  await expect(dialog.getByRole("button", { name: "Повторить" })).toBeEnabled();
  expect(errors).toEqual([]);
});

test("отчёт: лимит на сегодня - «Повторить» нет, фокус на «Скопировать отчёт»", async ({ page }) => {
  await stubClipboard(page);
  const { errors, dialog } = await failedReport(page, "reportlimit");
  await expect(dialog.getByRole("button", { name: "Повторить" })).toHaveCount(0);
  const copy = dialog.getByRole("button", { name: "Скопировать отчёт" });
  await expect(copy).toBeFocused();
  await page.keyboard.press("Enter");
  const done = dialog.getByRole("button", { name: "Скопировано" });
  await expect(done).toBeVisible();
  expect(await copied(page)).toHaveLength(1);
  // Фокус не теряется: кнопка на время копирования не выключается.
  await expect(done).toBeFocused();
  expect(errors).toEqual([]);
});

test("отчёт: текст ещё готовится - запись всё равно начинается в щелчке", async ({ page }) => {
  await stubClipboard(page);
  // Программа готовит отчёт 800 мс: щёлкаем раньше.
  const { errors, dialog } = await failedReport(page, "reportfail&previewslow");
  await dialog.getByRole("button", { name: "Скопировать отчёт" }).click();
  await expect(dialog.getByRole("button", { name: "Скопировано" })).toBeVisible({ timeout: 3000 });
  expect(await copyCalls(page)).toEqual([{ how: "write", inClick: true }]);
  const [text] = await copied(page);
  expect(text).toContain("Что случилось:\nClaude не открывается с утра");
  expect(errors).toEqual([]);
});

test("отчёт: текст поправили после ошибки - копируется новый", async ({ page }) => {
  await stubClipboard(page);
  const { errors, dialog } = await failedReport(page, "reportfail");
  await dialog.getByLabel("Что случилось").fill("Claude не открывается с утра, и Telegram тоже");
  // Дать подготовить текст заново, как будто человек дописал и потянулся к кнопке.
  await page.waitForTimeout(600);
  await dialog.getByRole("button", { name: "Скопировать отчёт" }).click();
  await expect(dialog.getByRole("button", { name: "Скопировано" })).toBeVisible();
  const [text] = await copied(page);
  expect(text).toContain("Что случилось:\nClaude не открывается с утра, и Telegram тоже");
  expect(await copyCalls(page)).toEqual([{ how: "writeText", inClick: true }]);
  expect(errors).toEqual([]);
});

test("отчёт: буфер обмена недоступен - честно говорим", async ({ page }) => {
  await stubClipboard(page, true);
  const { errors, dialog } = await failedReport(page, "reportfail");
  await dialog.getByRole("button", { name: "Скопировать отчёт" }).click();
  await expect(dialog.getByRole("button", { name: "Не получилось скопировать" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("отчёт: пока отправка не падала, «Скопировать отчёт» нет", async ({ page }) => {
  const errors = await open(page, "", { width: 700, height: 580 });
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  await page.getByRole("button", { name: "Сообщить о проблеме" }).click();
  const dialog = page.getByRole("dialog", { name: "Сообщить о проблеме" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Скопировать отчёт" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

// ── Автообновление ───────────────────────────────────────────────────

test("предложение автообновления: когда ставится само - как в коде", async ({ page }) => {
  const errors = await open(page, "autooffer", { width: 700, height: 580 });
  const dialog = page.getByRole("dialog", { name: "Автообновление. Включить?" });
  await expect(dialog).toBeVisible({ timeout: 20_000 });
  await expect(
    dialog.getByText("Ставится само, когда окно закрыто или свёрнуто, компьютер простаивает и мост не занят. Если мост занят, ждёт до 2 часов"),
  ).toBeVisible();
  await expect(dialog.getByText("когда программа свёрнута")).toHaveCount(0);
  // Окно целиком помещается без прокрутки.
  expect(await dialog.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(false);
  expect(errors).toEqual([]);
});
