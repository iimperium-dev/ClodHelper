import { expect, test, type Page } from "@playwright/test";

/*
  1.1.0, мелкие решения владельца:
  - «Прокси»: вставили список в «Новый прокси» - «Добавить ещё N из списка»
    (тот же отбор, что у запасных в мастере); в «Заменить пароль» подсказки
    про список нет (tests/ui/v110-wizard-back.spec.ts);
  - тексты автообновления - как в auto_update::decide и целиком, без обрезки;
  - клик по уведомлению о сроке прокси открывает «Прокси» (Rust шлёт главному
    окну ту же просьбу, что кнопка трея: update_notify::open_from_toast);
  - программа отключена: «Мост не запустится сам · Исправить» не показывается;
    это не авария - «Clod Helper отключён» спокойным цветом, а включают снова
    мастером («Включить снова»), не одним запуском моста: на «Обзоре», в
    трее, в боковой панели и в «Проверке по шагам».
  Напоминания о сроке и подсказка значка в трее при отключённой программе -
  юнит-тесты Rust (shop.rs, monitor.rs).
*/

type W = { __poolWrites?: string[][]; __toastOpened?: string[]; __invokes?: string[]; __emit: (e: string, p: unknown) => void };

const starts = (page: Page) =>
  page.evaluate(() => ((window as unknown as W).__invokes ?? []).filter((c) => c === "shim_start").length);

async function open(page: Page, query = "") {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto(`/mock.html?still&platform=win${query}`);
  await expect(page.getByRole("tab", { name: "Обзор" })).toBeVisible({ timeout: 20_000 });
  return errors;
}

const poolWrites = (page: Page) => page.evaluate(() => (window as unknown as W).__poolWrites ?? []);

async function addForm(page: Page) {
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Прокси" }).click();
  await page.getByRole("button", { name: "Добавить", exact: true }).click();
  return page.getByLabel("Адрес прокси");
}

// В пуле стенда два прокси: 185.68.187.138:8000 и 93.1.2.3:1080. Мест - ещё три.
const LIST4 = "5.6.7.1:8000:a:b 5.6.7.2:8000:a:b 5.6.7.3:8000:a:b 5.6.7.4:8000:a:b";

test("«Прокси»: вставили список - «Добавить ещё N», лишнее сверх пяти не берётся", async ({ page }) => {
  const errors = await open(page);
  const field = await addForm(page);
  await field.fill(LIST4);
  const more = page.getByRole("checkbox", { name: /Добавить ещё 2 из списка/ });
  await expect(more).toBeChecked();
  await expect(page.getByText("5.6.7.2:8000, 5.6.7.3:8000", { exact: true })).toBeVisible();
  await expect(page.getByText("Всего в программе до 5 прокси")).toBeVisible();
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect(field).toHaveCount(0);
  expect((await poolWrites(page)).at(-1)).toEqual([
    "http://u:p@185.68.187.138:8000",
    "socks5://u:p@93.1.2.3:1080",
    "http://a:b@5.6.7.1:8000",
    "http://a:b@5.6.7.2:8000",
    "http://a:b@5.6.7.3:8000",
  ]);
  expect(errors).toEqual([]);
});

test("«Прокси»: галочку сняли - добавляется только первый", async ({ page }) => {
  const errors = await open(page);
  const field = await addForm(page);
  await field.fill("5.6.7.1:8000:a:b 5.6.7.2:8000:a:b");
  const more = page.getByRole("checkbox", { name: /Добавить ещё один из списка/ });
  await expect(more).toBeChecked();
  await expect(page.getByText("Всего в программе до 5 прокси")).toHaveCount(0);
  await more.uncheck();
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect(field).toHaveCount(0);
  expect((await poolWrites(page)).at(-1)).toEqual([
    "http://u:p@185.68.187.138:8000",
    "socks5://u:p@93.1.2.3:1080",
    "http://a:b@5.6.7.1:8000",
  ]);
  // Форма открывается заново - галочка снова по умолчанию.
  await page.getByRole("button", { name: "Добавить", exact: true }).click();
  await page.getByLabel("Адрес прокси").fill("5.6.7.2:8000:a:b 5.6.7.3:8000:a:b");
  await expect(page.getByRole("checkbox", { name: /Добавить ещё один из списка/ })).toBeChecked();
  expect(errors).toEqual([]);
});

test("«Прокси»: первый из списка уже в пуле - добавляются остальные, без ошибки", async ({ page }) => {
  const errors = await open(page);
  const field = await addForm(page);
  // Тот же список от продавца: первый и второй уже в пуле, без логина - не берём.
  await field.fill("185.68.187.138:8000:u:p 93.1.2.3:1080:u:p 5.6.7.1:8000 5.6.7.2:8000:a:b");
  await expect(page.getByRole("checkbox", { name: /Добавить ещё один из списка/ })).toBeChecked();
  await expect(page.getByText("5.6.7.2:8000", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect(field).toHaveCount(0);
  await expect(page.getByText("Этот прокси уже в пуле")).toHaveCount(0);
  expect((await poolWrites(page)).at(-1)).toEqual([
    "http://u:p@185.68.187.138:8000",
    "socks5://u:p@93.1.2.3:1080",
    "http://a:b@5.6.7.2:8000",
  ]);
  // Нового в списке нет - честная ошибка, пул не трогаем.
  await page.getByRole("button", { name: "Добавить", exact: true }).click();
  await page.getByLabel("Адрес прокси").fill("185.68.187.138:8000:u:p");
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect(page.getByText("Этот прокси уже в пуле")).toBeVisible();
  expect(await poolWrites(page)).toHaveLength(1);
  expect(errors).toEqual([]);
});

test("«Прокси»: мест нет - честно говорит, что добавит только первый", async ({ page }) => {
  const errors = await open(page, "&down=1");
  const field = await addForm(page);
  // В пуле три, свободно два: первый и ещё один.
  await field.fill(LIST4);
  await expect(page.getByRole("checkbox", { name: /Добавить ещё один из списка/ })).toBeVisible();
  // Пул из четырёх: место только для первого.
  await page.evaluate(() => {
    const w = window as unknown as { __R: { proxies_get: string[] } };
    w.__R.proxies_get = [...w.__R.proxies_get, "http://u:p@9.9.9.9:8000"];
  });
  await page.getByRole("button", { name: "Отмена" }).click();
  await page.getByRole("tab", { name: "Обзор" }).click();
  await page.getByRole("tab", { name: "Прокси" }).click();
  await page.getByRole("button", { name: "Добавить", exact: true }).click();
  await page.getByLabel("Адрес прокси").fill(LIST4);
  await expect(page.getByText("Добавлю только первый: всего в программе до 5 прокси")).toBeVisible();
  await expect(page.getByRole("checkbox", { name: /из списка/ })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("«Прокси»: из списка больше ничего не подошло - говорит почему, добавляет первый", async ({ page }) => {
  const errors = await open(page);
  const field = await addForm(page);
  const note = page.getByText(/^Добавлю только первый/);
  // Второй без логина и пароля - в пул не берём.
  await field.fill("5.6.7.1:8000:a:b 5.6.7.2:8000");
  await expect(note).toHaveText("Добавлю только первый: остальные из списка не подошли");
  await expect(page.getByRole("checkbox", { name: /из списка/ })).toHaveCount(0);
  // Второй уже в пуле (тот же адрес и порт).
  await field.fill("5.6.7.1:8000:a:b 93.1.2.3:1080:u:p");
  await expect(note).toHaveText("Добавлю только первый: остальные уже в пуле");
  // Не список - подсказки нет.
  await field.fill("5.6.7.1:8000:a:b");
  await expect(note).toHaveCount(0);
  // Первый сам уже в пуле - не «добавлю первый», а ошибка по «Добавить».
  await field.fill("185.68.187.138:8000:u:p 5.6.7.2:8000");
  await expect(note).toHaveCount(0);

  await field.fill("5.6.7.1:8000:a:b 5.6.7.2:8000");
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect(field).toHaveCount(0);
  expect((await poolWrites(page)).at(-1)).toEqual([
    "http://u:p@185.68.187.138:8000",
    "socks5://u:p@93.1.2.3:1080",
    "http://a:b@5.6.7.1:8000",
  ]);
  expect(errors).toEqual([]);
});

test("«Прокси»: «Станет основным», а первый из списка уже в пуле - ошибка, основной не подменяется", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  // Так «Обзор» и трей просят новый основной, когда соединение через основной замирает.
  await page.evaluate(() => (window as unknown as W).__emit("tray:proxy-intent", { kind: "add", primary: true }));
  await expect(page.getByText("Станет основным: через него пойдёт всё, у чего нет своего прокси.")).toBeVisible();
  const field = page.getByLabel("Адрес прокси");
  await field.fill("185.68.187.138:8000:u:p 5.6.7.2:8000:a:b");
  // Добавить остальные без нового основного нельзя - галочку не предлагаем.
  await expect(page.getByRole("checkbox", { name: /из списка/ })).toHaveCount(0);
  await expect(page.getByText(/^Добавлю только первый/)).toHaveCount(0);
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect(page.getByText("Этот прокси уже в пуле. Вставьте другой - он станет основным")).toBeVisible();
  await expect(field).toBeVisible();
  expect(await poolWrites(page)).toEqual([]);

  // Новый первый - встаёт основным, остальные из списка - в конец.
  await field.fill("5.6.7.1:8000:a:b 5.6.7.2:8000:a:b");
  await expect(page.getByRole("checkbox", { name: /Добавить ещё один из списка/ })).toBeChecked();
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect(field).toHaveCount(0);
  await expect(page.getByText(/Этот прокси уже в пуле/)).toHaveCount(0);
  expect((await poolWrites(page)).at(-1)).toEqual([
    "http://a:b@5.6.7.1:8000",
    "http://u:p@185.68.187.138:8000",
    "socks5://u:p@93.1.2.3:1080",
    "http://a:b@5.6.7.2:8000",
  ]);
  expect(errors).toEqual([]);
});

// ── Автообновление: честно и целиком ───────────────────────────────

const AUTO = "Поставится само, когда окно закрыто или свёрнуто, компьютер простаивает и мост не занят";

test("автообновление: на «Обзоре» и в «Настройках» условие видно целиком, в окне - то же", async ({ page }) => {
  const errors = await open(page);
  const line = page.getByText(AUTO, { exact: true });
  await expect(line).toBeVisible({ timeout: 20_000 });
  // Не обрезано многоточием: текст помещается по ширине.
  expect(await line.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  await page.getByRole("button", { name: "Обновить", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Обновление Clod Helper" });
  await expect(dialog.getByTestId("update-auto-note")).toHaveText(`${AUTO}.`);
  await dialog.getByRole("button", { name: "Позже" }).click();

  await page.getByRole("tab", { name: "Настройки" }).click();
  const card = page.getByRole("region", { name: "Обновления и отчёты" });
  const inSettings = card.getByText(AUTO, { exact: true });
  await expect(inSettings).toBeVisible();
  expect(await inSettings.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  await card.getByRole("button", { name: "Автообновление и отчёты" }).click();
  await expect(card.getByText("Когда окно закрыто или свёрнуто, компьютер простаивает и мост не занят", { exact: true })).toBeVisible();
  // Старых формулировок нигде нет.
  await expect(page.getByText(/программа свёрнута|отойдёте от компьютера|не за компьютером/)).toHaveCount(0);
  expect(errors).toEqual([]);
});

// ── Уведомление о сроке прокси ─────────────────────────────────────

test("срок прокси: клик по уведомлению просит открыть главное окно с этим уведомлением", async ({ page }) => {
  const enc = encodeURIComponent;
  await page.setViewportSize({ width: 372, height: 180 });
  await page.goto(
    `/mock.html?view=toast&n=proxy-expiring&t=${enc("Пора продлить прокси")}&s=${enc("Прокси Финляндия работает до 22 декабря")}&a=45.142.7.19:8000`,
  );
  await page.getByText("Пора продлить прокси").click();
  await expect.poll(() => page.evaluate(() => (window as unknown as W).__toastOpened ?? [])).toEqual(["proxy-expiring"]);
});

test("срок прокси: главное окно по просьбе из уведомления открывает «Прокси»", async ({ page }) => {
  const errors = await open(page);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  await expect(page.getByRole("heading", { name: "Настройки", level: 1 })).toBeVisible();
  // Так Rust отвечает на клик по «proxy-expiring» и «proxy-expired».
  await page.evaluate(() => (window as unknown as W).__emit("tray:proxy-intent", { kind: "open" }));
  await expect(page.getByRole("heading", { name: "Прокси", level: 1 })).toBeVisible();
  // Просто раздел: ни формы добавления, ни замены.
  await expect(page.getByLabel("Адрес прокси")).toHaveCount(0);
  expect(errors).toEqual([]);
});

// ── Программа отключена ────────────────────────────────────────────

test("отключена: «Мост не запустится сам · Исправить» нет ни на «Обзоре», ни в «Настройках»", async ({ page }) => {
  const errors = await open(page, "&off");
  await expect(page.getByRole("region", { name: "Clod Helper отключён" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("heading", { name: "Clod Helper отключён", level: 1 })).toBeVisible();
  await expect(page.getByText("Мост остановлен")).toHaveCount(0);
  await expect(page.getByText("Мост не запустится сам после перезагрузки")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Исправить" })).toHaveCount(0);

  await page.getByRole("tab", { name: "Настройки" }).click();
  const row = page.getByText("Мост запускается сам").locator("xpath=../..");
  await expect(row.getByText("нет", { exact: true })).toBeVisible();
  await expect(row.getByRole("button", { name: "Исправить" })).toHaveCount(0);
  // «нет» без жёлтого: так и задумано.
  expect(await row.getByText("нет", { exact: true }).evaluate((el) => el.className)).not.toContain("text-vb-warn");
  expect(errors).toEqual([]);
});

test("отключена: «Обзор» спокойно, без «Запустить» - включают мастером из полосы сверху", async ({ page }) => {
  const errors = await open(page, "&off");
  const hero = page.getByRole("heading", { name: "Clod Helper отключён", level: 1 });
  await expect(hero).toBeVisible({ timeout: 20_000 });
  // Ни «Запустить», ни второй «Включить снова» под заголовком: она уже в полосе прямо над ним.
  await expect(page.locator("main").getByRole("button", { name: /^Запустить$|Включить снова/ })).toHaveCount(0);
  // Боковая панель и знак программы - то же, без красной точки.
  await expect(page.getByRole("button", { name: "Clod Helper отключён - открыть Обзор" })).toBeVisible();
  await expect(page.locator(".bg-vb-loss")).toHaveCount(0);
  // «Включить снова» - мастер; мост сама не запускает.
  await page.getByRole("region", { name: "Clod Helper отключён" }).getByRole("button", { name: "Включить снова" }).click();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  expect(await starts(page)).toBe(0);
  expect(errors).toEqual([]);
});

test("отключена, но не всё снято: на «Обзоре» кнопки нет - «Подробнее» в полосе сверху", async ({ page }) => {
  await open(page, "&offleft");
  await expect(page.getByRole("heading", { name: "Clod Helper отключён", level: 1 })).toBeVisible({ timeout: 20_000 });
  await expect(page.locator("main").getByRole("button", { name: /Включить снова|Запустить/ })).toHaveCount(0);
  await expect(page.getByRole("region", { name: "Clod Helper отключён" }).getByRole("button", { name: "Подробнее" })).toBeVisible();
});

test("отключена: трей не зовёт «Запустить» и не пишет «Сначала запустите мост»", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 332, height: 460 });
  await page.goto("/mock.html?still&platform=win&off&view=tray");
  await expect(page.getByText("Clod Helper отключён", { exact: true })).toBeVisible({ timeout: 20_000 });
  // Под заголовком - кто без связи (на стенде политика Claude остаётся включённой), иначе - где включить.
  await expect(page.getByText(/^Включить снова можно в окне программы$|без\s+связи$/)).toBeVisible();
  await expect(page.getByText("Мост остановлен")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Запустить" })).toHaveCount(0);
  await expect(page.getByText("Сначала запустите мост")).toHaveCount(0);
  await expect(page.getByRole("button", { name: /Открыть приложение/ })).toBeVisible();
  expect(errors).toEqual([]);
});

test("отключена: «Проверка по шагам» - «Clod Helper отключён», «Включить снова» открывает мастер", async ({ page }) => {
  const errors = await open(page, "&off");
  await page.getByRole("button", { name: "Claude не работает?" }).click({ timeout: 20_000 });
  const dialog = page.getByRole("dialog", { name: "Проверка по шагам" });
  await expect(dialog.getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 15_000 });
  const bridge = dialog.locator('[data-step="bridge"]');
  await expect(bridge).toHaveAttribute("data-state", "bad");
  await expect(dialog.getByText("Вы отключили программу, поэтому мост не работает. Включить снова можно кнопкой ниже.")).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Запустить мост" })).toHaveCount(0);
  await dialog.getByRole("button", { name: "Включить снова" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  expect(await starts(page)).toBe(0);
  expect(errors).toEqual([]);
});

test("не отключена, задача пропала: предупреждение и «Исправить» на месте", async ({ page }) => {
  const errors = await open(page, "&notask");
  await expect(page.getByText("Мост не запустится сам после перезагрузки")).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  const row = page.getByText("Мост запускается сам").locator("xpath=../..");
  await expect(row.getByRole("button", { name: "Исправить" })).toBeVisible();
  expect(await row.getByText("нет", { exact: true }).evaluate((el) => el.className)).toContain("text-vb-warn");
  expect(errors).toEqual([]);
});
