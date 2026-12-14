import { expect, test, type Page } from "@playwright/test";

/*
  Точная причина, почему прокси не работает (1.1.0):
  - соединение замирает на первых килобайтах (сеть хостинга ограничена) -
    это видит только полная проверка, и только по действию человека;
  - прокси пускает только с разрешённого IP (403 или 407 без логина) - совет
    добавить IP, а не «возьмите новый пароль»;
  - отказ самого прокси не сваливается на сайт Claude.
*/

type W = { __pingDeep?: boolean[] };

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
  await expect(cause(page)).toContainText("Нужен сервер в другой сети или стране");
  await expect(cause(page)).not.toContainText("новый IP");
  await expect(issue(page).getByRole("button", { name: "Добавить запасной прокси" })).toBeVisible();
  await page.screenshot({ path: "test-results/v110-stall-overview.png" });
  expect(errors).toEqual([]);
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
  await expect(step(page, "proxy")).toContainText("Нужен сервер в другой сети или стране");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "skip");
  await expect(step(page, "reach")).toContainText("Пропущено: соединение с прокси замирает");
  // VPN тут ни при чём: причина - сеть до сервера.
  await expect(dialog(page).getByRole("status")).toContainText("Нашёл причину: соединение с прокси замирает");
  expect(await deepFlags(page)).toContain(true);
  await page.screenshot({ path: "test-results/v110-stall-steps.png" });
  expect(errors).toEqual([]);
});

test("доступ по IP: совет добавить ваш IP, а не новый пароль", async ({ page }) => {
  const errors = await open(page, "cause=ipdenied");
  await issue(page).getByRole("button").first().click();
  await expect(cause(page)).toHaveText(
    "Прокси пускает только с разрешённого IP. Ваш IP сейчас 203.0.113.5: добавьте его в кабинете продавца.",
  );
  await expect(page.getByRole("button", { name: "Заменить пароль" })).toHaveCount(0);
  await expect(issue(page).getByRole("button", { name: "Проверить снова" })).toBeVisible();
  await page.screenshot({ path: "test-results/v110-ipdenied-overview.png" });
  // В «Прокси» - коротко, без «неверный пароль».
  await go(page, "Прокси");
  await expect(page.getByText("нет доступа", { exact: true })).toBeVisible();
  await expect(page.getByText("неверный пароль", { exact: true })).toHaveCount(0);
  await page.screenshot({ path: "test-results/v110-ipdenied-proxies.png" });
  expect(errors).toEqual([]);
});

test("«Проверка по шагам»: доступ по IP - не «прокси не отвечает», а что сделать", async ({ page }) => {
  const errors = await runSteps(page, "cause=ipdenied&pin2");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "proxy")).toContainText("Не пускает с вашего IP");
  await expect(step(page, "proxy")).toContainText("Ваш IP сейчас 203.0.113.5: добавьте его в кабинете продавца");
  await expect(dialog(page).getByRole("status")).toContainText("Нашёл причину: прокси не пускает с вашего IP");
  await expect(dialog(page)).not.toContainText("Сайт Claude не пускает");
  expect(errors).toEqual([]);
});

test("прокси с логином отказал (403): не «работает» и не «неверный пароль»", async ({ page }) => {
  await open(page, "cause=denied");
  await issue(page).getByRole("button").first().click();
  await expect(cause(page)).toContainText("Прокси отказал в доступе");
  await expect(cause(page)).toContainText("оплату и список разрешённых IP");
  await expect(page.getByRole("button", { name: "Заменить пароль" })).toHaveCount(0);
});

test("трей: замирание - подпись и совет", async ({ page }) => {
  await page.setViewportSize({ width: 332, height: 404 });
  await page.goto("/mock.html?still&platform=win&view=tray&cause=stall");
  await expect(page.getByRole("button", { name: "Тест соединения" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText(": соединение замирает")).toBeVisible();
  await expect(page.getByTestId("tray-cause")).toContainText("Нужен сервер в другой сети или стране");
});

test("«Проверка по шагам»: к Claude не пустил сам прокси - сайт Claude не виноват", async ({ page }) => {
  const errors = await runSteps(page, "reachproxy");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "reach")).toContainText("Сам Claude тут ни при чём");
  await expect(dialog(page)).not.toContainText("Сайт Claude не пускает");
  await expect(dialog(page).getByRole("status")).toContainText("Нашёл причину: прокси не пускает к Claude");
  expect(errors).toEqual([]);
});

test("причины по тексту проверки: доступ по IP узнаётся и по старому тексту у прокси без логина", async ({ page }) => {
  await open(page, "");
  const r = await page.evaluate(async () => {
    const m = await import("/src/lib/proxyCause.ts");
    const of = (url: string, reason: string, homeIp?: string) =>
      m.causeOf({ url, host: "", state: "down", reason, homeIp }, { canAddSpare: false });
    return {
      noLogin407: of("http://1.2.3.4:8000", "Прокси не принял логин или пароль").text,
      withLogin407: of("http://u:p@1.2.3.4:8000", "Прокси не принял логин или пароль").action,
      noLogin403: of("socks5://1.2.3.4:1080", "Прокси отказал в доступе (403)").text,
      label: m.causeLabel("Прокси не принял логин или пароль", "http://1.2.3.4:8000"),
      silent: of("http://u:p@1.2.3.4:8000", "Порт открыт, но прокси молчит: сервер завис или ваш провайдер не пропускает к нему данные").text,
      closed: of("http://u:p@1.2.3.4:8000", "Прокси не отвечает - порт закрыт, сервер выключен или провайдер не пускает к нему").text,
    };
  });
  expect(r.noLogin407).toBe("Прокси пускает только с разрешённого IP. Добавьте ваш IP в кабинете продавца.");
  expect(r.withLogin407).toBe("replace");
  expect(r.noLogin403).toContain("разрешённого IP");
  expect(r.label).toBe("Нет доступа");
  // «Молчит» и «порт закрыт» - честно про оба варианта, без одного «попросите новый IP».
  expect(r.silent).not.toContain("Попросите у продавца новый IP");
  expect(r.silent).toContain("сервер завис");
  expect(r.closed).toContain("выключен");
  expect(r.closed).toContain("провайдер не пускает");
});
