import { expect, test, type Page } from "@playwright/test";

/*
  Точная причина, почему прокси не работает (1.1.0):
  - соединение замирает на первых килобайтах (сеть хостинга ограничена) -
    это видит только полная проверка, и только по действию человека;
  - мост с замирающего прокси не уходит: совет - другой основной, а не
    запасной прокси;
  - прокси отказал в доступе (403) - совет проверить оплату и список
    разрешённых IP, с вашим IP напрямую;
  - отказ самого прокси не сваливается на сайт Claude.
*/

type W = { __pingDeep?: boolean[]; __poolWrites?: string[][] };

async function open(page: Page, query: string, size = { width: 700, height: 640 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?still&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  return errors;
}

const deepFlags = (page: Page) => page.evaluate(() => (window as unknown as W).__pingDeep ?? []);
const poolWrites = (page: Page) => page.evaluate(() => (window as unknown as W).__poolWrites ?? []);
const issue = (page: Page) => page.getByTestId("proxy-issue").first();
const cause = (page: Page) => page.getByTestId("proxy-cause");

async function go(page: Page, label: string) {
  await page.getByRole("tab", { name: label }).click();
  if (label !== "Обзор") await expect(page.getByRole("heading", { level: 1, name: label })).toBeVisible({ timeout: 15_000 });
}

const dialog = (page: Page) => page.getByRole("dialog", { name: "Проверка по шагам" });
const step = (page: Page, id: string) => dialog(page).locator(`[data-step="${id}"]`);

async function runSteps(page: Page, query: string) {
  const errors = await open(page, `platform=win&${query}`, { width: 760, height: 600 });
  await page.getByRole("button", { name: "Claude не работает?" }).click();
  await expect(dialog(page)).toBeVisible();
  await expect(dialog(page).getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 15_000 });
  return errors;
}

test("замирание: фоновая проверка его не ищет, «Проверить» находит и объясняет", async ({ page }) => {
  const errors = await open(page, "stall");
  // Фоновые проверки - без скачивания: прокси пока выглядит рабочим.
  await expect.poll(async () => (await deepFlags(page)).length).toBeGreaterThan(0);
  expect(await deepFlags(page)).not.toContain(true);
  await expect(page.getByTestId("proxy-issue")).toHaveCount(0);

  await page.getByRole("button", { name: "Проверить", exact: true }).click();
  await expect(issue(page)).toContainText("замирает");
  expect(await deepFlags(page)).toContain(true);
  // Мост с замирающего прокси на запасной не уходит - так и пишем.
  await expect(issue(page)).toContainText("Через него сейчас выход в интернет");
  await expect(issue(page)).not.toContainText("сейчас идёт через");
  await issue(page).getByRole("button").first().click();
  // Мост считает прокси живым, но окно верит проверке: причина и совет.
  await expect(cause(page)).toContainText("Соединение с сервером замирает: сеть этого хостинга ограничена");
  await expect(cause(page)).toContainText("Нужен прокси в другой сети или стране");
  await expect(cause(page)).not.toContainText("новый IP");
  // Claude закреплён за этим прокси: запасной и смена основного его не переведут.
  await expect(issue(page).getByRole("button", { name: "Добавить запасной прокси" })).toHaveCount(0);
  await expect(issue(page).getByRole("button", { name: "Проверить снова" })).toBeVisible();
  await page.screenshot({ path: "test-results/v110-stall-overview.png" });
  expect(errors).toEqual([]);
});

test("замирание при «Авто»: есть другой рабочий прокси - сделать основным его", async ({ page }) => {
  const errors = await open(page, "stall&auto");
  await page.getByRole("button", { name: "Проверить", exact: true }).click();
  await expect(issue(page)).toContainText("замирает");
  await issue(page).getByRole("button").first().click();
  await expect(cause(page)).toHaveText("Соединение с сервером замирает: сеть этого хостинга ограничена. Сделайте основным другой прокси.");
  await expect(issue(page).getByRole("button", { name: "Добавить запасной прокси" })).toHaveCount(0);
  await issue(page).getByRole("button", { name: "Открыть прокси" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Прокси" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Новый прокси")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("замирают все прокси: новый добавляется основным, а не в конец", async ({ page }) => {
  const errors = await open(page, "stall=all&auto");
  await expect(issue(page)).toContainText("замирает");
  await issue(page).getByRole("button").first().click();
  await expect(cause(page)).toHaveText(
    "Соединение с сервером замирает: сеть этого хостинга ограничена. Нужен прокси в другой сети или стране: добавьте его, и он станет основным.",
  );
  await issue(page).getByRole("button", { name: "Добавить прокси" }).click();
  await expect(page.getByText("Новый прокси")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Станет основным: через него пойдёт всё, у чего нет своего прокси.")).toBeVisible();
  await page.screenshot({ path: "test-results/v110-stall-add-primary.png" });
  await page.getByPlaceholder("Прокси в любом формате или ключ из магазина").fill("http://n:pw@198.51.100.7:8000");
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect.poll(async () => (await poolWrites(page)).at(-1)?.[0]).toBe("http://n:pw@198.51.100.7:8000");
  expect((await poolWrites(page)).at(-1)).toEqual([
    "http://n:pw@198.51.100.7:8000",
    "http://u:p@185.68.187.138:8000",
    "socks5://u:p@93.1.2.3:1080",
  ]);
  expect(errors).toEqual([]);
});

test("обычное «Добавить» в «Прокси» - по-прежнему в конец", async ({ page }) => {
  await open(page, "");
  await go(page, "Прокси");
  await page.getByRole("button", { name: "Добавить", exact: true }).click();
  await expect(page.getByText("Новый прокси")).toBeVisible();
  await expect(page.getByText("Станет основным", { exact: false })).toHaveCount(0);
  await page.getByPlaceholder("Прокси в любом формате или ключ из магазина").fill("http://n:pw@198.51.100.7:8000");
  await page.getByRole("button", { name: "Добавить", exact: true }).last().click();
  await expect.poll(async () => (await poolWrites(page)).at(-1)?.at(-1)).toBe("http://n:pw@198.51.100.7:8000");
});

test("полная проверка во время обычной идёт следом, а не теряется", async ({ page }) => {
  await open(page, "stall&pinghold");
  // Обычная проверка висит - просим полную: она ждёт обычную, а не подменяется ею.
  await expect.poll(async () => (await deepFlags(page)).length).toBeGreaterThan(0);
  await page.getByRole("button", { name: "Проверить", exact: true }).click();
  await page.waitForTimeout(300);
  expect(await deepFlags(page)).not.toContain(true);
  await page.evaluate(() => (window as unknown as { __pingRelease: () => void }).__pingRelease());
  await expect(issue(page)).toContainText("замирает");
  const flags = await deepFlags(page);
  expect(flags[0]).toBe(false);
  expect(flags.indexOf(true)).toBeGreaterThan(0);
});

test("замирание: найденное помнится, обычная проверка его не стирает", async ({ page }) => {
  await open(page, "stall");
  await page.getByRole("button", { name: "Проверить", exact: true }).click();
  await expect(issue(page)).toContainText("замирает");
  // Переход в «Прокси» и обратно: строка на месте, причина - короткой меткой.
  await go(page, "Прокси");
  await expect(page.getByText("замирает", { exact: true })).toBeVisible();
  await go(page, "Обзор");
  await expect(issue(page)).toContainText("замирает");
});

test("«Проверить снова» в «Прокси» - полная проверка", async ({ page }) => {
  await open(page, "stall");
  await go(page, "Прокси");
  await expect(page.getByText("Claude main").first()).toBeVisible();
  expect(await deepFlags(page)).not.toContain(true);
  await page.getByText("Claude main").first().hover();
  await page.getByRole("button", { name: "Проверить снова", exact: true }).first().click();
  await expect(page.getByText("замирает", { exact: true })).toBeVisible();
  expect(await deepFlags(page)).toContain(true);
});

test("«Проверка по шагам»: соединение замирает - причина на шаге прокси, Claude не проверяем", async ({ page }) => {
  const errors = await runSteps(page, "stall");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "proxy")).toContainText("Соединение замирает");
  await expect(step(page, "proxy")).toContainText("Нужен прокси в другой сети или стране");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "skip");
  await expect(step(page, "reach")).toContainText("Пропущено: соединение с прокси замирает");
  // VPN тут ни при чём: причина - сеть до сервера.
  await expect(dialog(page).getByRole("status")).toContainText("Нашёл причину: соединение с прокси замирает");
  expect(await deepFlags(page)).toContain(true);
  await page.screenshot({ path: "test-results/v110-stall-steps.png" });
  expect(errors).toEqual([]);
});

test("«Проверка по шагам»: замирают все, Claude на «Авто» - «Добавить прокси» добавляет основным", async ({ page }) => {
  const errors = await runSteps(page, "stall=all&auto");
  await expect(step(page, "proxy")).toContainText("добавьте его, и он станет основным");
  await dialog(page).getByRole("button", { name: "Добавить прокси" }).click();
  await expect(page.getByText("Станет основным: через него пойдёт всё, у чего нет своего прокси.")).toBeVisible({ timeout: 15_000 });
  expect(errors).toEqual([]);
});

test("прокси отказал в доступе (403): оплата и разрешённые IP, с вашим IP; не «неверный пароль»", async ({ page }) => {
  const errors = await open(page, "cause=denied");
  await expect(issue(page)).toContainText("нет доступа");
  await issue(page).getByRole("button").first().click();
  await expect(cause(page)).toHaveText(
    "Прокси отказал в доступе. Проверьте в кабинете продавца оплату и список разрешённых IP. Ваш IP сейчас 203.0.113.5.",
  );
  await expect(page.getByRole("button", { name: "Заменить пароль" })).toHaveCount(0);
  await expect(issue(page).getByRole("button", { name: "Проверить снова" })).toBeVisible();
  await page.screenshot({ path: "test-results/v110-denied-overview.png" });
  // В «Прокси» - коротко, без «неверный пароль».
  await go(page, "Прокси");
  await expect(page.getByText("нет доступа", { exact: true })).toBeVisible();
  await expect(page.getByText("неверный пароль", { exact: true })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("«Проверка по шагам»: прокси отказал в доступе - не «прокси не отвечает», а что сделать", async ({ page }) => {
  const errors = await runSteps(page, "cause=denied&pin2");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "proxy")).toContainText("Не пускает");
  await expect(step(page, "proxy")).toContainText("Ваш IP сейчас 203.0.113.5");
  await expect(dialog(page).getByRole("status")).toContainText("Нашёл причину: прокси не пускает");
  await expect(dialog(page).getByRole("status")).not.toContainText("не отвечает");
  await expect(dialog(page)).not.toContainText("Сайт Claude не пускает");
  expect(errors).toEqual([]);
});

test("трей: замирание - подпись и совет", async ({ page }) => {
  await page.setViewportSize({ width: 332, height: 404 });
  await page.goto("/mock.html?still&platform=win&view=tray&cause=stall");
  await expect(page.getByRole("button", { name: "Тест соединения" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText(": соединение замирает")).toBeVisible();
  await expect(page.getByTestId("tray-cause")).toContainText("Нужен прокси в другой сети или стране");
  await expect(page.getByTestId("tray-cause").getByRole("button", { name: "Добавить запасной прокси" })).toHaveCount(0);
});

test("трей: замирают все - заголовок не спорит с причиной, кнопка добавляет основной", async ({ page }) => {
  await page.setViewportSize({ width: 332, height: 404 });
  await page.goto("/mock.html?still&platform=win&view=tray&stall=all&auto");
  await expect(page.getByText("Соединение замирает", { exact: true })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Прокси не отвечают", { exact: true })).toHaveCount(0);
  await expect(page.getByTestId("tray-cause")).toContainText("добавьте его, и он станет основным");
  await expect(page.getByTestId("tray-cause").getByRole("button", { name: "Добавить прокси" })).toBeVisible();
  await page.screenshot({ path: "test-results/v110-stall-tray.png" });
});

test("трей: отказ в доступе - «нет доступа», а не «не отвечает»", async ({ page }) => {
  await page.setViewportSize({ width: 332, height: 404 });
  await page.goto("/mock.html?still&platform=win&view=tray&cause=denied");
  await expect(page.getByRole("button", { name: "Тест соединения" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText(": нет доступа")).toBeVisible();
  await expect(page.getByTestId("tray-cause")).toContainText("Ваш IP сейчас 203.0.113.5");
});

test("«Проверка по шагам»: к Claude не пустил сам прокси - сайт Claude не виноват", async ({ page }) => {
  const errors = await runSteps(page, "reachproxy");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "reach")).toContainText("Сам Claude тут ни при чём");
  await expect(dialog(page)).not.toContainText("Сайт Claude не пускает");
  await expect(dialog(page).getByRole("status")).toContainText("Нашёл причину: прокси не пускает к Claude");
  expect(errors).toEqual([]);
});

test("причины по тексту проверки: отказ, замирание, молчание", async ({ page }) => {
  await open(page, "");
  const r = await page.evaluate(async () => {
    const m = await import("/src/lib/proxyCause.ts");
    type P = { url: string; host: string; state: "ok" | "down"; reason?: string; homeIp?: string; stalled?: boolean; backupOf?: number };
    const of = (reason: string, homeIp?: string) =>
      m.causeOf({ url: "http://u:p@1.2.3.4:8000", host: "", state: "down", reason, homeIp }, { canAddSpare: false });
    const STALL = "Соединение с сервером замирает: сеть этого хостинга ограничена";
    const ok: P = { url: "http://u:p@5.6.7.8:8000", host: "", state: "ok" };
    const st: P = { url: "http://u:p@1.2.3.4:8000", host: "", state: "down", reason: STALL, stalled: true };
    const stall = (pool: P[], i: number, canAddSpare: boolean, opts?: { exit?: number | null; pinned?: boolean }) =>
      m.causeOf(pool[i], { canAddSpare, ...m.stallContext(pool, i, opts) }).action;
    return {
      denied: of("Прокси отказал в доступе (403)").text,
      deniedIp: of("Прокси отказал в доступе (403)", "203.0.113.5").text,
      deniedLabel: m.causeLabel("Прокси отказал в доступе (403)"),
      bad407: of("Прокси не принял логин или пароль").action,
      silent: of("Порт открыт, но прокси молчит: сервер завис или ваш провайдер не пропускает к нему данные").text,
      closed: of("Прокси не отвечает - порт закрыт, сервер выключен или провайдер не пускает к нему").text,
      // Основной замирает, второй работает - сделать основным второй.
      otherWorks: stall([st, ok], 0, true),
      // Замирают все - добавить новый основным; места нет - открыть «Прокси».
      allStall: stall([st, { ...st, url: "http://u:p@9.9.9.9:8000" }], 0, true),
      allStallFull: stall([st, { ...st, url: "http://u:p@9.9.9.9:8000" }], 0, false),
      // Выход не через него или за ним закреплено - только совет.
      notExit: stall([ok, st], 1, true),
      pinned: stall([st, ok], 0, true, { pinned: true }),
      backup: m.causeOf({ ...st, backupOf: 0 }, { canAddSpare: true, carries: true, otherWorks: false }).action,
    };
  });
  expect(r.denied).toBe("Прокси отказал в доступе. Проверьте в кабинете продавца оплату и список разрешённых IP.");
  expect(r.deniedIp).toBe(
    "Прокси отказал в доступе. Проверьте в кабинете продавца оплату и список разрешённых IP. Ваш IP сейчас 203.0.113.5.",
  );
  expect(r.deniedLabel).toBe("Нет доступа");
  expect(r.bad407).toBe("replace");
  // «Молчит» и «порт закрыт» - честно про оба варианта, без одного «попросите новый IP».
  expect(r.silent).not.toContain("Попросите у продавца новый IP");
  expect(r.silent).toContain("сервер завис");
  expect(r.closed).toContain("выключен");
  expect(r.closed).toContain("провайдер не пускает");
  // Замирание: запасной прокси не поможет никогда - мост с замирающего не уходит.
  expect(r.otherWorks).toBe("openProxies");
  expect(r.allStall).toBe("addPrimary");
  expect(r.allStallFull).toBe("openProxies");
  expect(r.notExit).toBe("recheck");
  expect(r.pinned).toBe("recheck");
  expect(r.backup).toBe("recheck");
});
