import { expect, test, type Page } from "@playwright/test";

/*
  Мастер 1.1.0c: три шага.
  1. «Вставьте прокси» - проверка сразу по вставке и Enter, итог одной строкой
     («Прокси работает», страна по-русски и мс, IP не показываем) или одна
     причина и один совет. Enter и «Дальше» ждут проверку; не прошла или прокси
     в России - шаг держится, дальше только «Всё равно дальше».
  2. «Что пустить через прокси» - только то, что есть на компьютере, всё
     выключено. «Включить» включает выбранное прямо в строках, «Пропустить» -
     ничего не включает. Проверка через мост не прошла - ничего не включается.
  3. «Готово» - что включено и что всё работает, окно без прокрутки.
  Стенд: ?wizfound=none|all, ?wizenablefail=<id>, window.__enableHeal,
  ?wizhold (window.__wizRelease), ?wizfail[=bridge|denied|sac|auth], ?wizenv=foreign,
  ?wizbrowser=saved, ?pcheck=<причина>, ?ru.
  Что включалось: __claudeConnects, __envSets, __appsOn, __telegramSetups,
  __browserEnables, __browserPicks, __relaunched, __wizInstalls, __checked.
*/

type W = Window & Record<string, unknown> & { __wizRelease?: () => void };

const PROXY = "185.68.187.138:8000:user:pass";
/** Прокси, у которого адрес выхода (185.68.187.138 на стенде) не совпадает с адресом в строке. */
const OTHER = "1.2.3.4:8000:user:pass";
const EXIT_IP = "185.68.187.138";
const NOTHING_ON = "Ничего не включено. Включить можно в любой момент в «Приложениях».";

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  return errors;
}

async function openWizard(page: Page, query = "&platform=win") {
  await page.goto(`/mock.html?still&fresh${query}`);
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible({ timeout: 20_000 });
}

async function toChoose(page: Page, query = "&platform=win", proxy = PROXY) {
  await openWizard(page, query);
  const input = page.getByLabel("Строка прокси");
  await input.fill(proxy);
  await input.press("Enter");
  // Прокси в России шаг держит: дальше - только «Всё равно дальше».
  if (query.includes("&ru")) await page.getByRole("button", { name: "Всё равно дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible({ timeout: 15_000 });
  await expect(rows(page).first()).toBeVisible({ timeout: 10_000 });
}

/** Проверка прокси на стенде дольше обычного (как живая, через сеть). */
async function slowChecks(page: Page, ms = 1200) {
  await page.evaluate((delay) => {
    const T = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const orig = T.invoke.bind(T);
    T.invoke = async (cmd, args, o) => {
      if (cmd === "check_proxy") await new Promise((r) => setTimeout(r, delay));
      return orig(cmd, args, o);
    };
  }, ms);
}

const read = <T,>(page: Page, key: string) => page.evaluate((k) => (window as unknown as W)[k] as T | undefined, key);
const rows = (page: Page) => page.getByRole("list", { name: "Что пустить через прокси" }).locator("[data-choice]");
const row = (page: Page, id: string) => page.locator(`[data-choice="${id}"]`);
const sw = (page: Page, name: string) => page.getByRole("switch", { name, exact: true });
const enableBtn = (page: Page) => page.getByRole("button", { name: /^Включить/ });
const ids = (page: Page) => rows(page).evaluateAll((l) => l.map((e) => e.getAttribute("data-choice")));

async function release(page: Page) {
  await page.waitForFunction(() => typeof (window as unknown as W).__wizRelease === "function");
  await page.evaluate(() => (window as unknown as W).__wizRelease!());
}

async function noScroll(page: Page) {
  const m = await page.evaluate(() => {
    const main = document.querySelector("main")!;
    return { sh: main.scrollHeight, ch: main.clientHeight };
  });
  expect(m.sh).toBeLessThanOrEqual(m.ch);
}

// ─── Шаг 1: прокси ──────────────────────────────────────────────

test("шаг 1: вставка - проверка сразу, «Прокси работает» и мс, IP выхода не показан", async ({ page, context }) => {
  const errors = collectErrors(page);
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await openWizard(page);
  await expect(page.getByText("Шаг 1 из 3")).toBeVisible();
  await expect(page.getByRole("list", { name: "Шаги настройки" }).getByRole("listitem")).toHaveCount(3);
  await page.evaluate((t) => navigator.clipboard.writeText(t), OTHER);
  const input = page.getByLabel("Строка прокси");
  await input.focus();
  await page.keyboard.press("Control+V");
  // По вставке - без паузы набора.
  await expect.poll(() => read<string[]>(page, "__checked"), { timeout: 500 }).toEqual(["http://user:pass@1.2.3.4:8000"]);
  await expect(page.getByText("Прокси работает")).toBeVisible();
  await expect(page.getByText("74 мс")).toBeVisible();
  // Флаг - картинка к названию страны: для читалки он скрыт, на экране виден.
  await expect(page.locator('img[alt="FI"]')).toBeVisible();
  // Страна по-русски.
  await expect(page.getByText("Финляндия")).toBeVisible();
  await expect(page.getByText(EXIT_IP)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Дальше" })).toBeEnabled();
  expect(errors).toEqual([]);
});

test("шаг 1: набор руками - проверка после паузы, Enter - сразу", async ({ page }) => {
  await openWizard(page);
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY);
  await page.waitForTimeout(250);
  expect(await read<string[]>(page, "__checked")).toBeUndefined();
  await expect(page.locator("#wizard-proxy-result").getByText("Проверяю…")).toBeVisible();
  await expect(page.getByText("Прокси работает")).toBeVisible();
  expect(await read<string[]>(page, "__checked")).toHaveLength(1);
});

test("шаг 1: пока идёт проверка, «Дальше» недоступна и занята, «Проверяю…» - в строке итога", async ({ page }) => {
  await openWizard(page);
  await slowChecks(page);
  await page.getByLabel("Строка прокси").fill(PROXY);
  const next = page.getByRole("button", { name: "Дальше" });
  await expect(next).toBeDisabled();
  await expect(next).toHaveAttribute("aria-busy", "true");
  await expect(page.locator("#wizard-proxy-result").getByText("Проверяю…")).toBeVisible();
  await expect(next).toBeEnabled({ timeout: 5_000 });
  await expect(next).toHaveAttribute("aria-busy", "false");
});

test("шаг 1: Enter раньше конца проверки ждёт её; не прошла - остаёмся на шаге с причиной", async ({ page }) => {
  const errors = collectErrors(page);
  await openWizard(page, "&platform=win&pcheck=auth");
  await slowChecks(page, 800);
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY);
  await input.press("Enter");
  await expect(page.getByText("Прокси не принял логин или пароль", { exact: true })).toBeVisible({ timeout: 5_000 });
  await page.waitForTimeout(400);
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  expect(await read<string[]>(page, "__wizInstalls")).toBeUndefined();
  await expect(input).toBeFocused();
  // Дальше - только явно.
  await page.getByRole("button", { name: "Всё равно дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible();
  expect(await read<string[]>(page, "__wizInstalls")).toHaveLength(1);
  expect(errors).toEqual([]);
});

test("шаг 1: повторная проверка - подвал на месте, «Проверить снова» недоступна, пока идёт", async ({ page }) => {
  await openWizard(page, "&platform=win&pcheck=auth");
  await page.getByLabel("Строка прокси").fill(PROXY);
  const again = page.getByRole("button", { name: "Проверить снова" });
  await expect(again).toBeVisible();
  await slowChecks(page);
  await again.click();
  await expect(again).toBeDisabled();
  await expect(again).toHaveAttribute("aria-busy", "true");
  await expect(page.locator("#wizard-proxy-result").getByText("Проверяю…")).toBeVisible();
  await expect(page.getByRole("button", { name: "Всё равно дальше" })).toBeVisible();
  await expect(again).toBeEnabled({ timeout: 5_000 });
});

test("шаг 1: прокси в России - предупреждение и только тихая «Всё равно дальше»", async ({ page }) => {
  await openWizard(page, "&platform=win&ru");
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY);
  await expect(page.getByText("Прокси в России - Claude через него не откроется")).toBeVisible();
  await expect(page.getByText("Нужен зарубежный прокси")).toBeVisible();
  await expect(page.getByRole("button", { name: "Дальше", exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Проверить снова" })).toHaveCount(0);
  await input.press("Enter");
  await page.waitForTimeout(300);
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  await page.getByRole("button", { name: "Всё равно дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible();
});

test("шаг 1: ошибка разбора - после паузы набора, а не на каждом знаке", async ({ page }) => {
  await openWizard(page);
  const input = page.getByLabel("Строка прокси");
  await input.pressSequentially("abc def", { delay: 40 });
  await expect(page.getByText(/Не получилось разобрать/)).toHaveCount(0);
  await expect(page.getByText(/Не получилось разобрать/)).toBeVisible({ timeout: 2_000 });
  // Снова набирают - ошибка уходит до новой паузы.
  await input.press("g");
  await expect(page.getByText(/Не получилось разобрать/)).toHaveCount(0);
  // Уход из поля - сразу.
  await input.blur();
  await expect(page.getByText(/Не получилось разобрать/)).toBeVisible();
});

test("шаг 1: «Сначала очистка» - пока строка пустая", async ({ page }) => {
  await openWizard(page);
  const clean = page.getByRole("button", { name: /Сначала очистка/ });
  await expect(clean).toBeVisible();
  await page.getByLabel("Строка прокси").fill(PROXY);
  await expect(clean).toHaveCount(0);
});

test("шаг 1: не прошла - одна причина, один совет, «Проверить снова», поле можно править", async ({ page }) => {
  const errors = collectErrors(page);
  await openWizard(page, "&platform=win&pcheck=refused");
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY);
  await expect(page.getByText("Сервер не отвечает", { exact: true })).toBeVisible();
  await expect(page.getByText("Проверьте адрес и порт", { exact: true })).toBeVisible();
  await expect(page.getByText("Прокси работает")).toHaveCount(0);
  const again = page.getByRole("button", { name: "Проверить снова" });
  await expect(again).toBeVisible();
  await expect(page.getByRole("button", { name: "Всё равно дальше" })).toBeEnabled();
  await expect(input).toBeEditable();
  await again.click();
  await expect.poll(async () => (await read<string[]>(page, "__checked"))?.length).toBe(2);
  // Enter в поле - тоже «Проверить снова», а не «Дальше».
  await input.press("Enter");
  await expect.poll(async () => (await read<string[]>(page, "__checked"))?.length).toBe(3);
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  expect(await read<string[]>(page, "__wizInstalls")).toBeUndefined();
  expect(errors).toEqual([]);
});

test("шаг 1: «Всё равно дальше» - на шаг выбора", async ({ page }) => {
  await openWizard(page, "&platform=win&pcheck=denied");
  await page.getByLabel("Строка прокси").fill(PROXY);
  await expect(page.getByText("Проверьте оплату и список разрешённых IP")).toBeVisible();
  await page.getByRole("button", { name: "Всё равно дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible();
  await expect(page.getByText("Шаг 2 из 3")).toBeVisible();
});

// ─── Шаг 2: что пустить через прокси ────────────────────────────

test("шаг 2: только то, что есть на компьютере, всё выключено, «Включить» недоступна", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page);
  expect(await ids(page)).toEqual(["claude-desktop", "terminal", "browser", "telegram", "antigravity", "vscode", "codex"]);
  for (const s of await page.getByRole("list", { name: "Что пустить через прокси" }).getByRole("switch").all()) {
    await expect(s).toHaveAttribute("aria-checked", "false");
  }
  await expect(enableBtn(page)).toBeDisabled();
  await expect(page.getByRole("button", { name: "Пропустить" })).toBeEnabled();
  // Настоящие значки программ.
  for (const id of ["claude-desktop", "telegram", "antigravity"]) {
    await expect(row(page, id).locator("img")).toHaveCount(1);
  }
  await expect(row(page, "claude-desktop")).toContainText("Windows спросит разрешение, Claude перезапустится");
  await expect(row(page, "terminal")).toContainText("Новые окна терминала пойдут через прокси");
  await expect(row(page, "telegram")).toContainText("Покажет окно прокси, потом Windows спросит разрешение");
  await expect(row(page, "antigravity")).toContainText("Открывайте из Clod Helper - пойдёт через прокси");
  expect(errors).toEqual([]);
});

test("шаг 2: ?wizfound=none - только терминал и браузеры", async ({ page }) => {
  await toChoose(page, "&platform=win&wizfound=none");
  expect(await ids(page)).toEqual(["terminal", "browser"]);
  await expect(page.getByText("Claude Desktop")).toHaveCount(0);
  await expect(page.getByText("Telegram")).toHaveCount(0);
});

test("шаг 2: ?wizfound=all - Cursor и Devin Desktop тоже, порядок постоянный", async ({ page }) => {
  await toChoose(page, "&platform=win&wizfound=all");
  expect(await ids(page)).toEqual([
    "claude-desktop",
    "terminal",
    "browser",
    "telegram",
    "antigravity",
    "cursor",
    "windsurf",
    "vscode",
    "codex",
  ]);
  await expect(row(page, "windsurf")).toContainText("Devin Desktop");
});

test("шаг 2: Claude Desktop нет на компьютере - строки нет", async ({ page }) => {
  await toChoose(page, "&platform=win&noclaude");
  await expect(row(page, "claude-desktop")).toHaveCount(0);
  await expect(row(page, "terminal")).toBeVisible();
});

test("шаг 2: «Пропустить» ничего не включает, «Готово» так и говорит", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page);
  await page.getByRole("button", { name: "Пропустить" }).click();
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText("Шаг 3 из 3")).toBeVisible();
  await expect(page.getByText(NOTHING_ON, { exact: true })).toBeVisible();
  for (const k of ["__claudeConnects", "__envSets", "__appsOn", "__telegramSetups", "__browserEnables", "__relaunched"]) {
    expect(await read<unknown[]>(page, k), k).toBeUndefined();
  }
  await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeFocused();
  expect(errors).toEqual([]);
});

test("шаг 2: «Включить» со счётом включает только выбранное и само ведёт на «Готово»", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page);
  await sw(page, "Claude Code и терминал").click();
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 1");
  await sw(page, "Antigravity").click();
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 2");
  // Сняли - счёт меньше.
  await sw(page, "Antigravity").click();
  await sw(page, "VS Code").click();
  await enableBtn(page).click();
  await expect(row(page, "terminal")).toContainText("Новые окна терминала идут через прокси");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  const list = page.getByRole("region", { name: "Что включено" });
  await expect(list.getByText("Claude Code и терминал")).toBeVisible();
  await expect(list.getByText("VS Code")).toBeVisible();
  await expect(list.getByText("Antigravity")).toHaveCount(0);
  expect(await read<unknown[]>(page, "__envSets")).toHaveLength(1);
  expect(await read<string[]>(page, "__appsOn")).toEqual(["vscode"]);
  for (const k of ["__claudeConnects", "__telegramSetups", "__browserEnables"]) {
    expect(await read<unknown[]>(page, k), k).toBeUndefined();
  }
  // VS Code не был открыт - его не перезапускали.
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
  await expect(page.getByText("Сайт Claude открывается")).toBeVisible();
  await expect(page.getByText(EXIT_IP)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("шаг 2: Claude Desktop - окно прав Windows и перезапуск прямо в строке", async ({ page }) => {
  const errors = collectErrors(page);
  await page.goto("/mock.html?fresh&platform=win");
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY, { timeout: 20_000 });
  await input.press("Enter");
  await sw(page, "Claude Desktop").click({ timeout: 15_000 });
  await enableBtn(page).click();
  const claude = row(page, "claude-desktop");
  await expect(claude).toContainText("Разрешите в окне Windows", { timeout: 10_000 });
  await expect(page.getByRole("button", { name: "Включаю…" })).toBeDisabled();
  // Итог строки виден 0,9 с до перехода на «Готово» - короче шага опроса expect (1 с),
  // поэтому ловим его каждым кадром, а не опросом.
  await page.waitForFunction(
    () => document.querySelector('[data-choice="claude-desktop"]')?.textContent?.includes("Перезапущен через прокси"),
    null,
    { polling: "raf", timeout: 10_000 },
  );
  expect(await read<string[]>(page, "__relaunched")).toEqual(["claude-desktop"]);
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  // Терминал не трогали: Claude Desktop включается без переменных окружения.
  expect(await read<unknown[]>(page, "__envSets")).toBeUndefined();
  expect(errors).toEqual([]);
});

test("шаг 2, macOS: Claude Desktop спросит пароль; закрытый - без перезапуска", async ({ page }) => {
  await toChoose(page, "&noapps");
  await expect(row(page, "claude-desktop")).toContainText("macOS спросит пароль");
  await expect(row(page, "claude-desktop")).not.toContainText("перезапустится");
  await sw(page, "Claude Desktop").click();
  await enableBtn(page).click();
  await expect(row(page, "claude-desktop")).toContainText("Откроется через прокси");
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<string[]>(page, "__relaunched")).toBeUndefined();
});

test("шаг 2: не вышло - причина в строке и «Повторить»; «Дальше» - «Почти готово»", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win&wizenablefail=telegram");
  await sw(page, "Claude Code и терминал").click();
  await sw(page, "Telegram").click();
  await enableBtn(page).click();
  const tg = row(page, "telegram");
  // Строка - коротко и в одну строку, полный текст - в подсказке и в отчёте.
  await expect(tg).toContainText("Нажмите «Подключить» в окне Telegram и «Повторить»", { timeout: 10_000 });
  await expect(tg.locator("p[title]")).toHaveAttribute("title", /Telegram не подключился к мосту/);
  await expect(tg.getByRole("button", { name: "Повторить" })).toBeVisible();
  await expect(tg.getByRole("button", { name: "Повторить" })).toBeFocused();
  await expect(row(page, "terminal")).toContainText("Готово");
  // Сам не уходит: человек видит, что не вышло.
  await page.waitForTimeout(1500);
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible();
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.getByRole("heading", { name: "Почти готово" })).toBeVisible();
  await expect(page.getByText("Не включилось: Telegram. Включить можно в «Приложениях»")).toBeVisible();
  await expect(page.getByRole("region", { name: "Что включено" }).getByText("Claude Code и терминал")).toBeVisible();
  await page.getByRole("button", { name: "Сообщить о проблеме" }).click();
  await expect(page.getByRole("dialog").getByRole("textbox").first()).toHaveValue(/не включилось: Telegram - Telegram не подключился/);
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Открыть", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Приложения" })).toBeVisible({ timeout: 10_000 });
  expect(errors).toEqual([]);
});

test("шаг 2: «Повторить» прошло - «Готово» само", async ({ page }) => {
  await toChoose(page, "&platform=win&wizenablefail=claude");
  await sw(page, "Claude Desktop").click();
  await enableBtn(page).click();
  const claude = row(page, "claude-desktop");
  await expect(claude).toContainText("Разрешение не дано", { timeout: 10_000 });
  await expect(claude.locator("p[title]")).toHaveAttribute("title", /В окне Windows не дали разрешения/);
  await page.evaluate(() => ((window as unknown as W).__enableHeal = true));
  await claude.getByRole("button", { name: "Повторить" }).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__claudeConnects")).toHaveLength(2);
});

test("шаг 2: браузер «Только в выбранных» - отмечены найденные; без выбранного не включается", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page);
  await sw(page, "Сайты в браузерах").click();
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 1");
  await page.getByRole("radio", { name: "Только в выбранных" }).click();
  const group = page.getByRole("group", { name: "Браузеры" });
  const chrome = group.getByRole("button", { name: "Google Chrome" });
  const edge = group.getByRole("button", { name: "Microsoft Edge" });
  // По умолчанию - все найденные браузеры.
  await expect(chrome).toHaveAttribute("aria-pressed", "true");
  await expect(edge).toHaveAttribute("aria-pressed", "true");
  await chrome.click();
  await edge.click();
  await expect(page.getByText("Выберите хотя бы один")).toBeVisible();
  await expect(enableBtn(page)).toBeDisabled();
  await chrome.click();
  await expect(chrome).toHaveAttribute("aria-pressed", "true");
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 1");
  await enableBtn(page).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<string[]>(page, "__browserEnables")).toEqual(["selected"]);
  expect(await read<string[][]>(page, "__browserPicks")).toEqual([["Google\\Chrome"]]);
  await expect(page.getByText("Выбранные браузеры подхватят прокси после перезапуска")).toBeVisible();
  expect(errors).toEqual([]);
});

test("шаг 2: браузер «Во всех браузерах» - режим all", async ({ page }) => {
  await toChoose(page);
  await sw(page, "Сайты в браузерах").click();
  await expect(page.getByRole("radio", { name: "Во всех браузерах" })).toHaveAttribute("aria-checked", "true");
  await enableBtn(page).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<string[]>(page, "__browserEnables")).toEqual(["all"]);
  expect(await read<unknown>(page, "__browserPicks")).toBeUndefined();
});

test("шаг 2: мост ставится фоном - «Включить» ждёт конца установки", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win&wizhold");
  await expect(page.getByText("Настраиваю Clod Helper…")).toBeVisible();
  // Установка фоном выбору и «Назад» не мешает.
  await expect(page.getByRole("button", { name: "Назад" })).toBeEnabled();
  await sw(page, "Claude Code и терминал").click();
  await sw(page, "Telegram").click();
  await enableBtn(page).click();
  await expect(page.getByRole("button", { name: "Включаю…" })).toBeVisible();
  // Первая выбранная строка говорит, чего ждём, остальные - в очереди.
  await expect(row(page, "terminal")).toContainText("Готовлю Clod Helper…");
  await expect(row(page, "telegram")).toContainText("В очереди");
  await expect(row(page, "antigravity")).toHaveCSS("opacity", "0.36");
  await page.waitForTimeout(300);
  expect(await read<unknown[]>(page, "__envSets")).toBeUndefined();
  await release(page);
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__envSets")).toHaveLength(1);
  expect(await read<unknown[]>(page, "__telegramSetups")).toHaveLength(1);
  expect(errors).toEqual([]);
});

test("шаг 2: «Назад» во время установки и снова «Дальше» - установки по одной", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win&wizhold");
  await page.getByRole("button", { name: "Назад" }).click();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible();
  // Вторая ждёт конца первой.
  await page.waitForTimeout(300);
  expect(await read<string[]>(page, "__wizInstalls")).toHaveLength(1);
  // Отпустить первую и забыть её ключ: вторая заведёт свой.
  await page.waitForFunction(() => typeof (window as unknown as W).__wizRelease === "function");
  await page.evaluate(() => {
    const w = window as unknown as W;
    const r = w.__wizRelease!;
    w.__wizRelease = undefined;
    r();
  });
  await expect.poll(async () => (await read<string[]>(page, "__wizInstalls"))?.length).toBe(2);
  await release(page);
  await expect(page.getByText("Настраиваю Clod Helper…")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("шаг 2: проверка через мост не прошла - ничего не включается, причина и выход", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win&wizhold&wizfail");
  await sw(page, "Claude Code и терминал").click();
  await enableBtn(page).click();
  await release(page);
  await expect(page.getByRole("heading", { name: "Прокси не прошёл проверку" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText("Сервер прокси не отвечает")).toBeVisible();
  await expect(page.getByText("Пока прокси не работает, ничего не включаю")).toBeVisible();
  expect(await read<unknown[]>(page, "__envSets")).toBeUndefined();
  await expect(page.getByRole("button", { name: "Другой прокси" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Сообщить о проблеме" })).toBeVisible();
  // Прокси ожил - снова список, выбор на месте, «Включить» включает.
  await page.evaluate(() => ((window as unknown as W).__wizHeal = true));
  await page.getByRole("button", { name: "Проверить снова" }).click();
  await expect(sw(page, "Claude Code и терминал")).toHaveAttribute("aria-checked", "true", { timeout: 10_000 });
  await enableBtn(page).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__envSets")).toHaveLength(1);
  expect(errors).toEqual([]);
});

test("шаг 2: проверка не прошла, «Пропустить» - «Готово» с причиной", async ({ page }) => {
  await openWizard(page, "&platform=win&wizfail");
  const input = page.getByLabel("Строка прокси");
  await input.fill(PROXY);
  await input.press("Enter");
  await expect(page.getByRole("heading", { name: "Прокси не прошёл проверку" })).toBeVisible({ timeout: 10_000 });
  await page.getByRole("button", { name: "Пропустить" }).click();
  await expect(page.getByText("Шаг 3 из 3")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Прокси не прошёл проверку" })).toBeVisible();
  await expect(page.getByText(NOTHING_ON)).toBeVisible();
  for (const k of ["__claudeConnects", "__envSets", "__appsOn"]) {
    expect(await read<unknown[]>(page, k), k).toBeUndefined();
  }
});

test("шаг 2: свои переменные прокси в системе - строка терминала без переключателя", async ({ page }) => {
  await toChoose(page, "&platform=win&wizenv=foreign");
  await expect(row(page, "terminal")).toContainText("В системе свои переменные прокси, Clod Helper их не трогает");
  await expect(sw(page, "Claude Code и терминал")).toBeDisabled();
});

test("шаг 2: Claude Desktop настроен, но открыт до настройки - перезапуск без окна прав", async ({ page }) => {
  await toChoose(page, "&platform=win&wizclaude=early");
  const claude = row(page, "claude-desktop");
  await expect(claude).toContainText("Открыт до настройки, перезапустится через прокси");
  await sw(page, "Claude Desktop").click();
  await enableBtn(page).click();
  await expect(claude).toContainText("Перезапущен через прокси", { timeout: 10_000 });
  await expect(claude).not.toContainText("Разрешите в окне Windows");
  expect(await read<string[]>(page, "__relaunched")).toEqual(["claude-desktop"]);
});

test("шаг 2: браузер - запомненный выбор «Сайтов» отмечен сам", async ({ page }) => {
  await toChoose(page, "&platform=win&wizbrowser=saved");
  await sw(page, "Сайты в браузерах").click();
  await expect(page.getByRole("radio", { name: "Только в выбранных" })).toHaveAttribute("aria-checked", "true");
  const group = page.getByRole("group", { name: "Браузеры" });
  await expect(group.getByRole("button", { name: "Microsoft Edge" })).toHaveAttribute("aria-pressed", "true");
  await expect(group.getByRole("button", { name: "Google Chrome" })).toHaveAttribute("aria-pressed", "false");
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 1");
});

test("шаг 2: «Где включить» - стрелки переключают режим", async ({ page }) => {
  await toChoose(page);
  await sw(page, "Сайты в браузерах").click();
  const all = page.getByRole("radio", { name: "Во всех браузерах" });
  await expect(all).toHaveAttribute("tabindex", "0");
  await expect(page.getByRole("radio", { name: "Только в выбранных" })).toHaveAttribute("tabindex", "-1");
  await all.focus();
  await page.keyboard.press("ArrowRight");
  const sel = page.getByRole("radio", { name: "Только в выбранных" });
  await expect(sel).toHaveAttribute("aria-checked", "true");
  await expect(sel).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(all).toHaveAttribute("aria-checked", "true");
});

test("шаг 2: установка упала - причина и «Повторить» запускает её заново", async ({ page }) => {
  await toChoose(page, "&platform=win&wizfail=bridge").catch(() => {});
  await expect(page.getByRole("heading", { name: "Настройка не закончилась" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByRole("alert")).toContainText("Файл моста занят другой программой");
  await expect(page.getByText("Шаг 2 из 3")).toBeVisible();
  await page.getByRole("button", { name: "Повторить" }).click();
  await expect.poll(async () => (await read<string[]>(page, "__wizInstalls"))?.length).toBe(2);
});

test("шаг 2: «Назад» и снова «Дальше» - выбор на месте", async ({ page }) => {
  await toChoose(page);
  await sw(page, "Claude Code и терминал").click();
  await sw(page, "Сайты в браузерах").click();
  await page.getByRole("radio", { name: "Только в выбранных" }).click();
  // Отмечены оба - оставим только Edge.
  await page.getByRole("group", { name: "Браузеры" }).getByRole("button", { name: "Google Chrome" }).click();
  const back = page.getByRole("button", { name: "Назад" });
  await expect(back).toBeEnabled({ timeout: 10_000 });
  await back.click();
  await expect(page.getByLabel("Строка прокси")).toHaveValue(PROXY);
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(sw(page, "Claude Code и терминал")).toHaveAttribute("aria-checked", "true", { timeout: 10_000 });
  await expect(page.getByRole("radio", { name: "Только в выбранных" })).toHaveAttribute("aria-checked", "true");
  await expect(page.getByRole("button", { name: "Microsoft Edge" })).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByRole("button", { name: "Google Chrome" })).toHaveAttribute("aria-pressed", "false");
  await expect(enableBtn(page)).toHaveAccessibleName("Включить 2");
});

test("шаг 2: уже включённое - «Включено» без переключателя и в итоге", async ({ page }) => {
  // ?off: программа была настроена - Claude Desktop и терминал уже через мост.
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&platform=win&off");
  await page.getByRole("region", { name: "Clod Helper отключён" }).getByRole("button", { name: "Включить снова" }).click({ timeout: 20_000 });
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(rows(page).first()).toBeVisible({ timeout: 15_000 });
  await expect(row(page, "claude-desktop")).toContainText("Включено");
  await expect(row(page, "claude-desktop").getByRole("switch")).toHaveCount(0);
  await page.getByRole("button", { name: "Пропустить" }).click();
  await expect(page.getByRole("region", { name: "Что включено" }).getByText("Claude Desktop")).toBeVisible({ timeout: 10_000 });
  expect(await read<unknown[]>(page, "__claudeConnects")).toBeUndefined();
});

test("prefers-reduced-motion: шаги без движения, мастер проходится", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/mock.html?fresh&platform=win");
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible({ timeout: 20_000 });
  const d = await page.locator(".wizard-enter").evaluate((el) => parseFloat(getComputedStyle(el).animationDuration));
  expect(d).toBeLessThan(0.01);
  await page.getByLabel("Строка прокси").fill(PROXY);
  await page.getByRole("button", { name: "Дальше" }).click();
  await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 15_000 });
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 10_000 });
});

// ─── Шаг 3: «Готово» без прокрутки ──────────────────────────────

const ALL_WIN = ["Claude Desktop", "Claude Code и терминал", "Сайты в браузерах", "Telegram", "Antigravity", "VS Code", "ChatGPT Codex"];

for (const [w, h] of [
  [700, 580],
  [600, 520],
] as const) {
  test(`«Готово» на ${w}x${h} без прокрутки: включено всё`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await toChoose(page);
    for (const n of ALL_WIN) await sw(page, n).click();
    await expect(enableBtn(page)).toHaveAccessibleName(`Включить ${ALL_WIN.length}`);
    await enableBtn(page).click();
    await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("Сайт Claude открывается")).toBeVisible();
    await noScroll(page);
    await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeInViewport({ ratio: 1 });
  });

  test(`«Готово» на ${w}x${h} без прокрутки: стоит всё, включено всё девять`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await toChoose(page, "&platform=win&wizfound=all");
    const all = await page.getByRole("list", { name: "Что пустить через прокси" }).getByRole("switch").all();
    expect(all).toHaveLength(9);
    for (const s of all) await s.click();
    await enableBtn(page).click();
    await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 20_000 });
    await page.waitForTimeout(300);
    await noScroll(page);
    await expect(page.getByRole("button", { name: "Открыть Clod Helper" })).toBeInViewport({ ratio: 1 });
  });

  test(`«Готово» на ${w}x${h} без прокрутки: не включились Telegram и VS Code`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await toChoose(page, "&platform=win&wizenablefail=telegram,vscode");
    for (const n of await page.getByRole("list", { name: "Что пустить через прокси" }).getByRole("switch").all()) await n.click();
    await enableBtn(page).click();
    await page.getByRole("button", { name: "Дальше" }).click({ timeout: 15_000 });
    await expect(page.getByRole("heading", { name: "Почти готово" })).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText(/Не включилось: Telegram, VS Code/)).toBeVisible();
    await page.waitForTimeout(300);
    await noScroll(page);
  });

  test(`«Готово» на ${w}x${h} без прокрутки: ничего не включено`, async ({ page }) => {
    await page.setViewportSize({ width: w, height: h });
    await toChoose(page);
    await page.getByRole("button", { name: "Пропустить" }).click();
    await expect(page.getByText(NOTHING_ON)).toBeVisible({ timeout: 10_000 });
    await noScroll(page);
  });
}

for (const [name, query, heading] of [
  ["часть не включилась", "&platform=win&wizenablefail=telegram,vscode", "Почти готово"],
  ["проверка через мост не прошла", "&platform=win&wizfail", "Прокси не прошёл проверку"],
  ["прокси в России", "&platform=win&ru", "Почти готово"],
  ["macOS, включено всё", "", "Всё работает"],
] as const) {
  test(`«Готово» на 700x580 без прокрутки: ${name}`, async ({ page }) => {
    await page.setViewportSize({ width: 700, height: 580 });
    if (query.includes("wizfail")) {
      // Проверка не прошла: шаг выбора ничего не включает, на «Готово» - «Пропустить».
      await openWizard(page, query);
      const input = page.getByLabel("Строка прокси");
      await input.fill(PROXY);
      await input.press("Enter");
      await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 15_000 });
      await expect(page.getByText("Шаг 3 из 3")).toBeVisible({ timeout: 10_000 });
    } else {
      await toChoose(page, query);
      for (const n of await page.getByRole("list", { name: "Что пустить через прокси" }).getByRole("switch").all()) await n.click();
      await enableBtn(page).click();
    }
    const next = page.getByRole("button", { name: "Дальше" });
    const title = page.getByRole("heading", { name: heading });
    await expect(next.or(title)).toBeVisible({ timeout: 15_000 });
    if (await next.isVisible()) await next.click();
    await expect(title).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText("Ищу причину…")).toHaveCount(0);
    await page.waitForTimeout(300);
    await noScroll(page);
  });
}

test("«Готово»: не включился только браузер - «Открыть» ведёт в «Сайты»", async ({ page }) => {
  const errors = collectErrors(page);
  await toChoose(page, "&platform=win&wizenablefail=browser");
  await sw(page, "Сайты в браузерах").click();
  await enableBtn(page).click();
  await page.getByRole("button", { name: "Дальше" }).click({ timeout: 15_000 });
  await expect(page.getByText("Не включилось: Сайты в браузерах. Включить можно в «Сайтах».")).toBeVisible({ timeout: 10_000 });
  await page.getByRole("button", { name: "Открыть", exact: true }).click();
  await expect(page.getByRole("tab", { name: "Сайты" })).toHaveAttribute("aria-selected", "true", { timeout: 10_000 });
  expect(errors).toEqual([]);
});

test("«Готово»: не включились браузер и программа - сказано про оба раздела", async ({ page }) => {
  await toChoose(page, "&platform=win&wizenablefail=browser,telegram");
  await sw(page, "Сайты в браузерах").click();
  await sw(page, "Telegram").click();
  await enableBtn(page).click();
  await page.getByRole("button", { name: "Дальше" }).click({ timeout: 15_000 });
  await expect(page.getByText(/Включить можно в «Приложениях» и «Сайтах»/)).toBeVisible({ timeout: 10_000 });
});

test("«Готово» на 600 px: без рисунка панели задач и подсказки у кнопки, легенда и «Закрепить значок» на месте", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 520 });
  await toChoose(page);
  await sw(page, "Claude Code и терминал").click();
  await enableBtn(page).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByText("Clod Helper включается сам при входе в Windows")).toBeVisible();
  await expect(page.getByRole("list", { name: "Цвет значка" })).toBeVisible();
  await expect(page.getByRole("img", { name: /Угол панели задач Windows/ })).toBeHidden();
  await expect(page.getByText("Значок может спрятаться под")).toBeHidden();
  await expect(page.getByRole("button", { name: "Закрепить значок" })).toBeInViewport({ ratio: 1 });
  // Переключатели приватности спрятаны в строку подвала; лист - в окне целиком.
  await expect(page.getByRole("switch")).toHaveCount(0);
  await page.getByRole("button", { name: "Автообновление и отчёты" }).click();
  const rows = page.getByRole("group", { name: "Автообновление и отчёты" }).getByRole("listitem");
  await expect(rows).toHaveCount(3);
  for (const r of await rows.all()) await expect(r).toBeInViewport({ ratio: 1 });
  await noScroll(page);
});
