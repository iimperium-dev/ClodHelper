import { expect, test, type Locator, type Page } from "@playwright/test";

/*
  Запасной путь к прокси на стенде mock.html (?fb=..., см. шапку стенда):
  подписи у прокси на «Обзоре» и «Прокси», причины в раскрытых строках, строка
  под выходом, раздел в «Настройках», строка на «Прокси», подсказка «Есть
  запасной путь», окна «Режим TUN» и «Прокси в исключениях Happ», решения
  владельца (уведомление о переходе, нет строки про логин без шифрования,
  на Linux функции нет, на Mac она есть, выключено - экраны как в 1.1.0),
  узкое окно 600x520 с открытой панелью, тексты без тире, стрелок и адресов.
  «Проверка по шагам», трей, журнал, «Исключения VPN» и мастер - в
  vpn-fallback-surfaces.spec.ts; здесь из них только состояния, которых там нет.
*/

test.describe.configure({ timeout: 60_000 });

type Fb = { enabled: boolean; plain_auth: boolean; excluded_in_happ: boolean; happ_rule_maybe: boolean };
type W = Window & {
  __fb?: Fb;
  __fbSets?: boolean[];
  __fbForget?: number;
  __fbVia: () => void;
  __fbDirect: () => void;
  __fbTunOn: () => void;
  __fbReset: () => void;
  __fbViaFail: (i?: number) => void;
  __fbGets?: number;
  __emit: (e: string, p?: unknown) => void;
};

/** Как назвать сценарий стенда в имени теста. happex - точное состояние
    excluded_in_happ: в 1.1.0 его не бывает, к нему ведёт только vpn_happ_added
    (кнопки «Добавил» в окне нет, команда оставлена на потом). */
const named = (fb: string) => (fb === "happex" ? "happex (точное состояние, только после vpn_happ_added)" : fb);

/** Адрес IPv4 - ни в одной подписи, подсказке, окне и озвучке запасного пути. */
const IP = /\b\d{1,3}(?:\.\d{1,3}){3}\b/;

interface Opts {
  width?: number;
  height?: number;
  /** Панель слева раскрыта (как в узком окне 600 px у владельца). */
  sidebar?: boolean;
  /** false - Mac (стенд без ?platform=win). */
  win?: boolean;
}

async function open(page: Page, query: string, o: Opts = {}) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: o.width ?? 700, height: o.height ?? 580 });
  if (o.sidebar !== undefined) {
    await page.addInitScript((v) => localStorage.setItem("clod.sidebar.expanded", v ? "1" : "0"), o.sidebar);
  }
  await page.goto(`/mock.html?still${o.win === false ? "" : "&platform=win"}${query ? `&${query}` : ""}`);
  await expect(page.getByRole("tablist", { name: "Разделы" })).toBeVisible({ timeout: 20_000 });
  await expect(page.locator("main h1").first()).toBeVisible({ timeout: 20_000 });
  return errors;
}

/** Раздел слева; ждём, пока страница правда сменилась (её заголовок). */
async function tab(page: Page, name: "Обзор" | "Прокси" | "Настройки") {
  const t = page.getByRole("tablist", { name: "Разделы" }).getByRole("tab", { name, exact: true });
  await t.click();
  await expect(t).toHaveAttribute("aria-selected", "true");
  if (name !== "Обзор") await expect(page.getByRole("heading", { level: 1, name, exact: true })).toBeVisible();
  else await expect(page.getByRole("heading", { level: 1, name: /^Мост/ })).toBeVisible();
}

const label = (page: Page) => page.getByTestId("route-label");
/** Текст подписи без «i» и кнопки. */
const labelText = (page: Page) => label(page).locator(":scope > span").first();
const labelAction = (page: Page) => page.getByTestId("route-label-action");
const issue = (page: Page) => page.getByTestId("proxy-issue").first();
/** Строки прокси на «Прокси» (первая - основной). */
const poolRow = (page: Page, n = 0) => page.locator("div[role=button][aria-expanded]").nth(n);
const settings = (page: Page) => page.getByTestId("route-settings");
const fold = (page: Page) => settings(page).getByRole("button", { name: /^Если прокси не отвечает напрямую/ });
const summary = (page: Page) => page.getByTestId("route-summary");
const settingsSwitch = (page: Page) => settings(page).getByRole("switch", { name: "Включить запасной путь" });
const proxiesRow = (page: Page) => page.getByTestId("route-proxies");
const proxiesSwitch = (page: Page) => proxiesRow(page).getByRole("switch", { name: "Включить запасной путь" });
const tip = (page: Page) => page.getByTestId("route-tip");
const offer = (page: Page) => page.getByTestId("route-offer");
const tunHelp = (page: Page) => page.getByTestId("tun-help");
const happHelp = (page: Page) => page.getByTestId("happ-help");
const fbState = (page: Page) => page.evaluate(() => (window as unknown as W).__fb);
const fbSets = (page: Page) => page.evaluate(() => (window as unknown as W).__fbSets ?? []);

/** Всё, что видно и что слышит читалка экрана у запасного пути. */
const routeTexts = (page: Page) =>
  page.evaluate(() =>
    [
      ...document.querySelectorAll<HTMLElement>(
        '[data-testid^="route"], [data-testid="tun-help"], [data-testid="happ-help"], [data-testid="vpn-route-on"]',
      ),
    ]
      .flatMap((e) => [e.textContent ?? "", ...[e, ...e.querySelectorAll("*")].flatMap((x) => [x.getAttribute("aria-label") ?? "", x.getAttribute("title") ?? ""])])
      .join(" | "),
  );

/** Подписи видны целиком; окно и страница не прокручиваются вбок. */
const layoutProblems = (page: Page) =>
  page.evaluate(() => {
    const bad: string[] = [];
    const main = document.querySelector("main");
    if (document.documentElement.scrollWidth > innerWidth) bad.push("окно шире экрана");
    if (main && main.scrollWidth > main.clientWidth) bad.push("страница шире окна");
    for (const el of document.querySelectorAll<HTMLElement>('[data-testid="route-label"], [data-testid="route-exit"]')) {
      if (el.scrollWidth > el.clientWidth + 1) bad.push(`${el.dataset.testid}: обрезана`);
      const box = el.getBoundingClientRect();
      for (const c of el.querySelectorAll<HTMLElement>("button, span:not(.sr-only)")) {
        const b = c.getBoundingClientRect();
        if (b.width > 0 && (b.right > box.right + 1 || b.left < box.left - 1)) bad.push(`${el.dataset.testid}: «${c.textContent}» за краем`);
      }
    }
    return bad;
  });

/** Ни одна фраза не говорит, что приложения или трафик идут через VPN. */
function exitsThroughVpn(text: string): string[] {
  return text
    .split(/[.|!?\n]/)
    .filter((s) => /через (VPN|Happ)/.test(s) && /выход|выйд|приложени|трафик|сайт/i.test(s));
}

/* ───────────────────────── Подписи у прокси ───────────────────────── */

const LABELS = [
  { fb: "trying", kind: "trying", text: "Пробую дойти до прокси через Happ…", action: null, tip: true },
  { fb: "failed", kind: "failed", text: "Через Happ тоже не отвечает", action: "Добавить прокси", tip: true },
  { fb: "failedvpn", kind: "failed", text: "Через VPN тоже не отвечает", action: "Добавить прокси", tip: true },
  { fb: "refused", kind: "refused", text: "Через Happ прокси не пускает", action: "Добавить прокси", tip: true },
  { fb: "needtun", kind: "needTun", text: "В Happ нужен режим TUN", action: "Как включить", tip: false },
  { fb: "notun", kind: "noTun", text: "VPN в режиме TUN не найден", action: "Подробнее", tip: false },
  { fb: "happex", kind: "happ", text: "В Happ прокси в исключениях", action: "Как убрать", tip: false },
  // Не вышло и через Happ, а правило Happ могло остаться: «Как убрать» на виду.
  { fb: "maybe", kind: "happ", text: "Возможно, в Happ прокси в исключениях", action: "Как убрать", tip: false },
  // Есть ли интернет, ещё не знаем: «Добавить прокси» не предлагаем.
  { fb: "failed&fbnet=unknown", kind: "failed", text: "Через Happ тоже не отвечает", action: null, tip: true },
  // Напрямую нельзя (fake-ip), а через Happ не отвечает: путь через VPN был единственный.
  { fb: "fakeip", kind: "failed", text: "Через Happ тоже не отвечает", action: "Добавить прокси", tip: true },
] as const;

const SIZES = [
  { name: "700x580", width: 700, height: 580, sidebar: false },
  { name: "600x520, панель раскрыта", width: 600, height: 520, sidebar: true },
] as const;

for (const size of SIZES) {
  for (const c of LABELS) {
    test(`${size.name}: ${named(c.fb)} - «${c.text}» у основного на «Обзоре» и «Прокси», целиком`, async ({ page }) => {
      const errors = await open(page, `fb=${c.fb}`, size);
      for (const name of ["Обзор", "Прокси"] as const) {
        await tab(page, name);
        await expect(label(page)).toHaveCount(1, { timeout: 10_000 });
        await expect(label(page)).toHaveAttribute("data-kind", c.kind);
        await expect(labelText(page)).toHaveText(c.text);
        // Подпись - у основного прокси (Claude), а не у соседнего.
        const host = name === "Обзор" ? issue(page) : poolRow(page, 0);
        await expect(host.getByTestId("route-label")).toHaveCount(1);
        if (c.action) await expect(labelAction(page)).toHaveText(c.action);
        else await expect(labelAction(page)).toHaveCount(0);
        await expect(label(page).getByTestId("route-tip-button")).toHaveCount(c.tip ? 1 : 0);
        expect(await layoutProblems(page)).toEqual([]);
        const said = await routeTexts(page);
        expect(said).not.toMatch(IP);
        expect(said).not.toMatch(/[—–→⇒]|\.\.\./);
        expect(exitsThroughVpn(said)).toEqual([]);
      }
      expect(errors).toEqual([]);
    });
  }
}

const CAUSES = [
  {
    fb: "trying",
    text: "Прокси принимает соединение, но молчит. Пробую дойти до него через Happ.",
    button: "Проверить снова",
    link: null,
  },
  {
    fb: "failed",
    text: "Прокси не отвечает ни напрямую, ни через Happ. Похоже, сервер не работает. Уточните у продавца или добавьте другой прокси.",
    button: "Добавить прокси",
    link: null,
  },
  {
    fb: "maybe",
    text:
      "Прокси не отвечает ни напрямую, ни через Happ. Возможно, он в исключениях Happ: тогда уберите его оттуда. " +
      "Если нет, уточните у продавца или добавьте другой прокси.",
    button: "Добавить прокси",
    link: "Как убрать",
  },
  {
    fb: "failedvpn",
    text: "Прокси не отвечает ни напрямую, ни через VPN. Похоже, сервер не работает. Уточните у продавца или добавьте другой прокси.",
    button: "Добавить прокси",
    link: null,
  },
  {
    // Интернет ещё не проверен: о «сервер не работает» молчим.
    fb: "failed&fbnet=unknown",
    text: "Прокси не отвечает ни напрямую, ни через Happ. Проверьте ещё раз через минуту.",
    button: "Проверить снова",
    link: null,
  },
  {
    fb: "refused",
    text: "Через Happ прокси отказывает: похоже, он принимает подключения только с вашего адреса. Уточните у продавца или добавьте другой прокси.",
    button: "Добавить прокси",
    link: null,
  },
  {
    fb: "offline",
    text: "Похоже, пропал интернет. Когда он вернётся, программа сама подключится к прокси.",
    button: "Проверить снова",
    link: null,
  },
  {
    fb: "captive",
    text: "Похоже, сеть просит войти через браузер, как в кафе или гостинице. Откройте любой сайт и войдите.",
    button: "Проверить снова",
    link: null,
  },
  // Подпись говорит, что мешает, - причина ниже с ней согласна (а не «уточните у продавца»).
  {
    fb: "happex",
    text: "Напрямую прокси не отвечает, а через Happ к нему не дойти: он в исключениях Happ. Уберите его оттуда.",
    button: "Проверить снова",
    link: "Как убрать",
  },
  {
    fb: "needtun",
    text: "Напрямую прокси не отвечает, а через Happ программа к нему не пойдёт: Happ работает без режима TUN.",
    button: "Проверить снова",
    link: "Как включить",
  },
] as const;

for (const c of CAUSES) {
  test(`причина в раскрытой строке: ${named(c.fb)}`, async ({ page }) => {
    const errors = await open(page, `fb=${c.fb}`);
    await issue(page).getByRole("button").first().click();
    await expect(issue(page).getByTestId("proxy-cause")).toHaveText(c.text, { timeout: 10_000 });
    // Кнопки - под самой причиной (у подписи может быть своя «Добавить прокси»).
    const advice = issue(page).getByTestId("proxy-cause").locator("..");
    await expect(advice.getByRole("button", { name: c.button, exact: true })).toBeVisible();
    for (const l of ["Как убрать", "Как включить"]) {
      await expect(advice.getByRole("button", { name: l, exact: true })).toHaveCount(c.link === l ? 1 : 0);
    }
    // Раскрыли - подпись ушла: то же самое и та же кнопка дважды не нужны.
    await expect(issue(page).getByTestId("route-label")).toHaveCount(0);
    if (c.link) {
      await advice.getByRole("button", { name: c.link, exact: true }).click();
      await expect(page.getByTestId(c.link === "Как убрать" ? "happ-help" : "tun-help")).toBeVisible();
      await page.keyboard.press("Escape");
    }
    if (c.fb !== "failed" && c.fb !== "failedvpn" && c.fb !== "refused") {
      await expect(issue(page).getByTestId("proxy-cause")).not.toContainText(/сервер не работает/);
    }
    if (c.fb === "offline" || c.fb === "captive") {
      // Нет интернета или нужен вход в сеть: о «сервер не работает» молчим, подписи нет.
      await expect(page.getByText(/сервер не работает|продавц/)).toHaveCount(0);
      await expect(label(page)).toHaveCount(0);
    }
    // «Прокси»: та же фраза в раскрытой строке основного.
    await tab(page, "Прокси");
    // Раскрываем с клавиатуры: нажатие мышью могло бы попасть в кнопку подписи.
    await poolRow(page, 0).focus();
    await page.keyboard.press("Enter");
    await expect(poolRow(page, 0)).toHaveAttribute("aria-expanded", "true");
    await expect(poolRow(page, 0)).toContainText(c.text);
    // Ссылка одна: у подписи или под причиной.
    for (const l of ["Как убрать", "Как включить"]) {
      await expect(poolRow(page, 0).getByRole("button", { name: l, exact: true })).toHaveCount(c.link === l ? 1 : 0);
    }
    expect(errors).toEqual([]);
  });
}

for (const [why, q, text] of [
  ["замирает", "fb=trying&fbcause=stall", /замирает/],
  ["отказ 403", "fb=trying&fbcause=denied", /отказ|доступ/i],
  ["неверный пароль", "fb=failed&fbcause=auth", /логин|пароль/i],
] as const) {
  test(`запасной путь не берётся за чужую беду (${why}): подписи нет, совет 1.1.0`, async ({ page }) => {
    const errors = await open(page, q);
    await issue(page).getByRole("button").first().click();
    await expect(issue(page).getByTestId("proxy-cause")).toHaveText(text, { timeout: 10_000 });
    await expect(issue(page).getByTestId("proxy-cause")).not.toContainText("VPN");
    await expect(label(page)).toHaveCount(0);
    await tab(page, "Прокси");
    await expect(poolRow(page, 0)).toBeVisible();
    await page.waitForTimeout(500);
    await expect(label(page)).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

test("до второго прокси через Happ: подпись у его строки, без «i» и кнопок; у основного ничего", async ({ page }) => {
  const errors = await open(page, "fb=via2");
  await tab(page, "Прокси");
  await expect(label(page)).toHaveCount(1, { timeout: 10_000 });
  await expect(poolRow(page, 1).getByTestId("route-label")).toHaveAttribute("data-kind", "via");
  await expect(poolRow(page, 1).getByTestId("route-label")).toHaveText("до прокси через Happ");
  await expect(poolRow(page, 0).getByTestId("route-label")).toHaveCount(0);
  await expect(label(page).getByTestId("route-tip-button")).toHaveCount(0);
  await expect(labelAction(page)).toHaveCount(0);
  // «Обзор»: выход идёт через основной напрямую - строки под выходом нет.
  await tab(page, "Обзор");
  await page.waitForTimeout(500);
  await expect(page.getByTestId("route-exit")).toHaveCount(0);
  await expect(label(page)).toHaveCount(0);
  expect(errors).toEqual([]);
});

/* ───────────────────────── Выход на «Обзоре» ───────────────────────── */

for (const size of SIZES) {
  test(`${size.name}: до основного через Happ - своя тихая строка под выходом, «Выход» и Happ не в одной строке`, async ({ page }) => {
    const errors = await open(page, "fb=via", size);
    const exit = page.getByTestId("route-exit");
    await expect(exit).toBeVisible({ timeout: 10_000 });
    await expect(exit.locator(":scope > span").first()).toHaveText("до прокси через Happ");
    await expect(exit).not.toContainText("Выход");
    const exitRow = page.getByRole("button", { name: /Выход через мост/ });
    await expect(exitRow).not.toContainText(/Happ|VPN/);
    const row = (await exitRow.boundingBox())!;
    const line = (await exit.boundingBox())!;
    expect(line.y).toBeGreaterThanOrEqual(row.y + row.height - 1);
    expect(await layoutProblems(page)).toEqual([]);
    // Подсказка «i»: что сейчас и что куда идёт; адресов нет.
    await exit.getByTestId("route-tip-button").click();
    await expect(tip(page)).toBeVisible();
    await expect(tip(page)).toContainText("Сейчас программа подключается к прокси через Happ.");
    await expect(tip(page)).toContainText("Если прокси не отвечает напрямую, программа подключится к нему через VPN, который вы включили.");
    await expect(tip(page)).toContainText("VPN только помогает дойти до прокси. Приложения, как и раньше, выходят в интернет через прокси.");
    expect(await tip(page).textContent()).not.toMatch(IP);
    expect(
      await tip(page).evaluate((e) => {
        const b = e.getBoundingClientRect();
        return b.left >= 0 && b.top >= 36 && b.right <= innerWidth && b.bottom <= innerHeight;
      }),
    ).toBe(true);
    await page.keyboard.press("Escape");
    await expect(tip(page)).toHaveCount(0);
    // Читалка экрана слышит пояснение и без открытой подсказки.
    const desc = await exit.getByTestId("route-tip-button").evaluate((b) => document.getElementById(b.getAttribute("aria-describedby") ?? "")?.textContent ?? "");
    expect(desc).toContain("VPN только помогает дойти до прокси.");
    expect(errors).toEqual([]);
  });
}

test("мост перешёл на VPN и вернулся: подпись и строка под выходом меняются сами, озвучка без адреса", async ({ page }) => {
  const errors = await open(page, "fb=trying");
  await expect(label(page)).toHaveAttribute("data-kind", "trying", { timeout: 10_000 });
  await page.evaluate(() => (window as unknown as W).__fbVia());
  await expect(page.getByTestId("route-exit")).toBeVisible({ timeout: 20_000 });
  // Озвучка: что за строка, без имени и адреса прокси.
  await expect(page.getByTestId("route-live")).toHaveText("Запасной путь: до прокси через Happ");
  await expect(label(page)).toHaveCount(0);
  await tab(page, "Прокси");
  await expect(poolRow(page, 0).getByTestId("route-label")).toHaveAttribute("data-kind", "via");
  await page.evaluate(() => (window as unknown as W).__fbDirect());
  await expect(label(page)).toHaveCount(0, { timeout: 20_000 });
  await tab(page, "Обзор");
  await expect(page.getByTestId("route-exit")).toHaveCount(0);
  expect(await page.getByTestId("route-live").textContent()).not.toMatch(IP);
  expect(errors).toEqual([]);
});

/* ───────────────────────── «Настройки» ───────────────────────── */

test("раздел - своя группа между «Если что-то не так» и «Перенос на другой компьютер», свёрнут", async ({ page }) => {
  const errors = await open(page, "fb=off");
  await tab(page, "Настройки");
  await expect(settings(page).getByRole("heading", { level: 2, name: "Запасной путь к прокси" })).toBeVisible();
  await expect(fold(page)).toHaveAttribute("aria-expanded", "false");
  await expect(summary(page)).toHaveText("Выключен");
  await expect(settingsSwitch(page)).toHaveCount(0);
  const y = async (l: Locator) => (await l.boundingBox())!.y;
  const help = page.getByRole("heading", { level: 2, name: "Если что-то не так" });
  const transfer = page.getByRole("heading", { level: 2, name: "Перенос на другой компьютер" });
  await transfer.scrollIntoViewIfNeeded();
  const [a, b, c] = [await y(help), await y(settings(page)), await y(transfer)];
  expect(a).toBeLessThan(b);
  expect(b).toBeLessThan(c);
  // Между ними - ничего другого.
  const between = await page.evaluate(() => {
    const s = document.querySelector('[data-testid="route-settings"]')!;
    const groups = [...document.querySelectorAll("main h2")].map((h) => h.textContent?.trim());
    return [groups.indexOf("Если что-то не так"), groups.indexOf(s.querySelector("h2")!.textContent!.trim()), groups.indexOf("Перенос на другой компьютер")];
  });
  expect(between[1] - between[0]).toBe(1);
  expect(between[2] - between[1]).toBe(1);
  expect(errors).toEqual([]);
});

test("раздел раскрыт: пояснение, схема, что куда идёт, без VPN, переключатель - по порядку", async ({ page }) => {
  const errors = await open(page, "fb=off");
  await tab(page, "Настройки");
  await fold(page).click();
  await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
  const body = settings(page);
  const parts = [
    // «Если прокси не отвечает напрямую» - уже в строке раздела: тело начинается с «Тогда…».
    body.getByText("Тогда программа подключится к нему через VPN, который вы включили.", { exact: true }),
    body.getByRole("img", { name: "Вы - VPN - прокси - Claude" }),
    body.getByText("VPN только помогает дойти до прокси. Приложения, как и раньше, выходят в интернет через прокси.", { exact: true }),
    body.getByText("Если VPN отключится, программа снова пойдёт к прокси напрямую.", { exact: true }),
    settingsSwitch(page),
  ];
  let last = -1;
  for (const p of parts) {
    await expect(p).toBeVisible();
    const top = (await p.boundingBox())!.y;
    expect(top).toBeGreaterThan(last);
    last = top;
  }
  // Переключатель описан пояснением; заметок нет - мешать нечему.
  const described = await settingsSwitch(page).evaluate((s) =>
    (s.getAttribute("aria-describedby") ?? "").split(" ").map((id) => document.getElementById(id)?.textContent ?? "").join(" "),
  );
  // Читалка слышит фразу целиком.
  expect(described).toContain("Если прокси не отвечает напрямую, программа подключится к нему через VPN, который вы включили.");
  await expect(body.locator('[data-testid^="route-note-"]')).toHaveCount(0);
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "false");
  // Раздел целиком в окне.
  await expect.poll(() => settingsSwitch(page).evaluate((e) => e.getBoundingClientRect().bottom <= innerHeight)).toBe(true);
  expect(errors).toEqual([]);
});

for (const [fb, text] of [
  ["off", "Выключен"],
  ["on", "Включён"],
  ["via", "Включён, до прокси через Happ"],
  ["via2", "Включён, до прокси через Happ"],
  ["work", "Включён, но сейчас на паузе"],
  ["stopped", "Включится, когда мост заработает"],
  // Включён, а работать не может: видно и в свёрнутом виде.
  ["needtun", "Включён, но в Happ нужен режим TUN"],
  ["happex", "Включён, но прокси в исключениях Happ"],
] as const) {
  test(`свёрнутая строка: ${named(fb)} - «${text}»`, async ({ page }) => {
    const errors = await open(page, `fb=${fb}`);
    await tab(page, "Настройки");
    await expect(summary(page)).toHaveText(text, { timeout: 10_000 });
    // «через Happ» - только вместе с «до прокси».
    expect(exitsThroughVpn(text)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("свёрнутая строка: пока настройка не прочитана - «Узнаю…», потом ответ", async ({ page }) => {
  const errors = await open(page, "fb=on&fbslow=5000");
  await tab(page, "Настройки");
  await expect(summary(page)).toHaveText("Узнаю…");
  await expect(summary(page)).toHaveText("Включён", { timeout: 10_000 });
  expect(errors).toEqual([]);
});

test("мост стоит: раздел есть и показывает сохранённое значение", async ({ page }) => {
  const errors = await open(page, "fb=stopped");
  await tab(page, "Настройки");
  await expect(summary(page)).toHaveText("Включится, когда мост заработает");
  await fold(page).click();
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "true");
  expect(errors).toEqual([]);
});

for (const c of [
  {
    fb: "needtun",
    kind: "needTun",
    text: "Сейчас Happ работает без режима TUN. Запасной путь заработает, когда вы включите в Happ режим TUN.",
    link: "Как включить",
    opens: "tun-help",
  },
  { fb: "work", kind: "work", text: "Сейчас включён рабочий VPN. Через него программа к прокси не пойдёт.", link: null, opens: null },
  { fb: "happex", kind: "happ", text: "В Happ прокси в исключениях.", link: "Как убрать", opens: "happ-help" },
  { fb: "maybe", kind: "happ", text: "Возможно, в Happ прокси в исключениях.", link: "Как убрать", opens: "happ-help" },
] as const) {
  test(`раздел раскрыт, ${named(c.fb)}: тихая строка «${c.text}»`, async ({ page }) => {
    const errors = await open(page, `fb=${c.fb}`);
    await tab(page, "Настройки");
    await fold(page).click();
    const note = page.getByTestId(`route-note-${c.kind}`);
    await expect(note).toBeVisible({ timeout: 10_000 });
    const own = await note.evaluate((e) => [...e.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent).join("").trim());
    expect(own).toBe(c.text);
    if (c.link && c.opens) {
      await note.getByRole("button", { name: c.link, exact: true }).click();
      await expect(page.getByTestId(c.opens)).toBeVisible();
    } else {
      await expect(note.getByRole("button")).toHaveCount(0);
    }
    expect(errors).toEqual([]);
  });
}

test("переключатель: двигается сразу, сохраняется; на «Прокси» появляется строка с тем же переключателем", async ({ page }) => {
  const errors = await open(page, "fb=off");
  await tab(page, "Прокси");
  await expect(poolRow(page, 0)).toBeVisible();
  await page.waitForTimeout(500);
  await expect(proxiesRow(page)).toHaveCount(0);
  await tab(page, "Настройки");
  await fold(page).click();
  await settingsSwitch(page).click();
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "true");
  await expect.poll(() => fbSets(page)).toEqual([true]);
  await expect(summary(page)).toHaveText("Включён");
  await expect.poll(async () => (await fbState(page))!.enabled).toBe(true);
  // «Прокси»: строка после списка; выключили здесь - строка остаётся, пока не уйдёте.
  await tab(page, "Прокси");
  await expect(proxiesRow(page)).toContainText("Запасной путь к прокси");
  await expect(proxiesRow(page)).toContainText("Включён");
  await expect(proxiesSwitch(page)).toHaveAttribute("aria-checked", "true");
  await proxiesSwitch(page).click();
  await expect.poll(() => fbSets(page)).toEqual([true, false]);
  await expect(proxiesSwitch(page)).toHaveAttribute("aria-checked", "false");
  await expect(proxiesRow(page)).toBeVisible();
  await tab(page, "Обзор");
  await tab(page, "Прокси");
  await expect(poolRow(page, 0)).toBeVisible();
  await page.waitForTimeout(500);
  await expect(proxiesRow(page)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("переключатель: побеждает последнее нажатие, первый ответ его не перебивает", async ({ page }) => {
  const errors = await open(page, "fb=off");
  await tab(page, "Настройки");
  await fold(page).click();
  // Каждая смена переключателя - с отметкой времени: ловим и короткий откат от первого ответа.
  await settingsSwitch(page).evaluate((el) => {
    const log: [number, string | null][] = [];
    (window as unknown as { __flips: typeof log }).__flips = log;
    new MutationObserver(() => log.push([performance.now(), el.getAttribute("aria-checked")])).observe(el, {
      attributes: true,
      attributeFilter: ["aria-checked"],
    });
  });
  // Вкл, выкл, вкл, выкл - быстрее, чем стенд сохраняет (0,25 с).
  for (let i = 0; i < 4; i++) await settingsSwitch(page).click({ delay: 0 });
  const lastClick = await page.evaluate(() => performance.now());
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "false");
  await expect.poll(async () => (await fbSets(page)).at(-1), { timeout: 5000 }).toBe(false);
  await page.waitForTimeout(1000);
  const after = await page.evaluate((t) => (window as unknown as { __flips: [number, string | null][] }).__flips.filter(([at]) => at > t), lastClick);
  expect(after.map(([, v]) => v).filter((v) => v !== "false")).toEqual([]);
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "false");
  await expect(summary(page)).toHaveText("Выключен");
  expect((await fbState(page))!.enabled).toBe(false);
  expect(errors).toEqual([]);
});

test("не сохранилось: переключатель возвращается, под ним фраза; нажатие на фразу не переключает", async ({ page }) => {
  const errors = await open(page, "fb=off&fbsetfail");
  await tab(page, "Настройки");
  await fold(page).click();
  await settingsSwitch(page).click();
  const alert = settings(page).getByRole("alert");
  await expect(alert).toHaveText("Не получилось сохранить. Попробуйте ещё раз.");
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "false");
  expect((await fbState(page))!.enabled).toBe(false);
  // Фраза описывает переключатель.
  const described = await settingsSwitch(page).getAttribute("aria-describedby");
  expect(described?.split(" ")).toContain(await alert.getAttribute("id"));
  await alert.click();
  await page.waitForTimeout(400);
  expect(await fbSets(page)).toEqual([true]);
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "false");
  expect(errors.filter((e) => !/Не получилось записать правила моста/.test(e))).toEqual([]);
});

test("не сохранилось на «Прокси»: переключатель возвращается, фраза под строкой", async ({ page }) => {
  const errors = await open(page, "fb=on&fbsetfail");
  await tab(page, "Прокси");
  await proxiesSwitch(page).click();
  await expect(proxiesRow(page).getByRole("alert")).toHaveText("Не получилось сохранить. Попробуйте ещё раз.");
  await expect(proxiesSwitch(page)).toHaveAttribute("aria-checked", "true");
  expect((await fbState(page))!.enabled).toBe(true);
  expect(errors.filter((e) => !/Не получилось записать правила моста/.test(e))).toEqual([]);
});

test("переключили в другом окне: видно сразу, без своих сохранений", async ({ page }) => {
  const errors = await open(page, "fb=on");
  await tab(page, "Настройки");
  await fold(page).click();
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "true");
  await page.evaluate(() => {
    const w = window as unknown as W;
    w.__emit("vpn-fallback", { ...w.__fb, enabled: false, active: false });
  });
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "false");
  await expect(summary(page)).toHaveText("Выключен");
  expect(await fbSets(page)).toEqual([]);
  expect(errors).toEqual([]);
});

/* ───────────────────────── «Прокси»: строка и «i» ───────────────────────── */

for (const size of [
  { name: "1100x720", width: 1100, height: 720, sidebar: true },
  { name: "600x520, панель раскрыта", width: 600, height: 520, sidebar: true },
]) {
  test(`${size.name}: «i» у подписи и у строки - подсказка в окне, строка прокси не раскрывается`, async ({ page }) => {
    const errors = await open(page, "fb=failed", size);
    await tab(page, "Прокси");
    await expect(label(page)).toBeVisible({ timeout: 10_000 });
    for (const b of [poolRow(page, 0).getByTestId("route-tip-button"), proxiesRow(page).getByTestId("route-tip-button")]) {
      await b.scrollIntoViewIfNeeded();
      await b.click();
      await expect(tip(page)).toBeVisible();
      await expect(tip(page)).toContainText("VPN только помогает дойти до прокси.");
      expect(
        await tip(page).evaluate((e) => {
          const r = e.getBoundingClientRect();
          return r.left >= 0 && r.top >= 36 && r.right <= innerWidth && r.bottom <= innerHeight;
        }),
      ).toBe(true);
      await b.click();
      await expect(tip(page)).toHaveCount(0);
    }
    // У подписи «не вышло и так» и Happ - строка про исключения в подсказке.
    await poolRow(page, 0).getByTestId("route-tip-button").click();
    await expect(tip(page)).toContainText("Если в Happ прокси стоит в исключениях, уберите его оттуда.");
    await page.keyboard.press("Escape");
    await expect(tip(page)).toHaveCount(0);
    await expect(poolRow(page, 0)).toHaveAttribute("aria-expanded", "false");
    // Клавиатура: фокус на «i» открывает, Escape закрывает.
    await proxiesSwitch(page).focus();
    await page.keyboard.press("Shift+Tab");
    await expect(proxiesRow(page).getByTestId("route-tip-button")).toBeFocused();
    await expect(tip(page)).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(tip(page)).toHaveCount(0);
    expect(await layoutProblems(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

/* ───────────────────────── Действия у подписи ───────────────────────── */

test("«Добавить прокси» у подписи: с «Обзора» и с «Прокси» - форма нового основного", async ({ page }) => {
  const errors = await open(page, "fb=failed");
  await labelAction(page).click();
  await expect(page.getByRole("heading", { level: 1, name: "Прокси", exact: true })).toBeVisible();
  await expect(page.getByText("Станет основным: через него пойдёт всё, у чего нет своего прокси.")).toBeVisible();
  await open(page, "fb=failedvpn");
  await tab(page, "Прокси");
  await labelAction(page).click();
  await expect(page.getByText("Станет основным: через него пойдёт всё, у чего нет своего прокси.")).toBeVisible();
  // Строка прокси от нажатия не раскрылась.
  await expect(poolRow(page, 0)).toHaveAttribute("aria-expanded", "false");
  expect(errors).toEqual([]);
});

test("«Как включить»: окно «Режим TUN в Happ» с честной ценой; включили TUN - окно уходит само", async ({ page }) => {
  test.setTimeout(90_000);
  const errors = await open(page, "fb=needtun");
  await labelAction(page).click();
  const d = tunHelp(page);
  await expect(d.getByRole("heading", { name: "Режим TUN в Happ" })).toBeVisible();
  await expect(d).toContainText("Без этого режима программа не может дойти через Happ до прокси.");
  await expect(d).toContainText(
    "В режиме TUN через Happ пойдут все программы компьютера. Так работает сам Happ. Приложения из списка по-прежнему выходят через прокси.",
  );
  const steps = d.locator("ol > li");
  await expect(steps).toHaveCount(3);
  await expect(steps.nth(0)).toHaveText(/Откройте Happ\.$/);
  await expect(steps.nth(1)).toContainText(
    "Включите режим TUN. Обычно переключатель на главном экране или в настройках Happ. Системный прокси в Happ выключите.",
  );
  await expect(steps.nth(1)).toContainText("Windows может попросить разрешение администратора. Согласитесь.");
  await expect(steps.nth(2)).toContainText("Подключите Happ. Если он уже был подключён, отключите и подключите снова. Программа заметит это сама.");
  await expect(d).toContainText("Не хотите менять режим - добавьте другой прокси.");
  await expect(d.getByRole("button", { name: "Понятно" })).toBeFocused();
  await expect(d.getByRole("button", { name: "Добавить прокси" })).toBeVisible();
  expect(await d.textContent()).not.toMatch(IP);
  // В Happ включили TUN: окно закрывается само (а не когда Happ на миг пропал).
  await page.evaluate(() => (window as unknown as W).__fbTunOn());
  await expect(d).toHaveCount(0, { timeout: 30_000 });
  await expect(label(page)).toHaveAttribute("data-kind", "trying", { timeout: 15_000 });
  expect(errors).toEqual([]);
});

test("окно «Режим TUN» не уходит, пока VPN без режима TUN пропал и вернулся (перезапуск)", async ({ page }) => {
  const errors = await open(page, "fb=needtun");
  await labelAction(page).click();
  await expect(tunHelp(page)).toBeVisible();
  // Полное обновление статуса - как при возврате к окну.
  const kick = () => page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  const setVpn = (v: unknown) => page.evaluate((x) => ((window as unknown as { __R: { vpn_status: unknown } }).__R.vpn_status = x), v);
  await setVpn({ active: false, name: null, sota: false });
  await kick();
  await page.waitForTimeout(1500);
  await setVpn({ active: false, name: null, sota: false, need_tun: true, need_tun_app: "Happ" });
  await kick();
  await page.waitForTimeout(1500);
  await expect(tunHelp(page)).toBeVisible();
  expect(errors).toEqual([]);
});

test("окно «Режим TUN»: «Добавить прокси» ведёт к форме нового основного", async ({ page }) => {
  const errors = await open(page, "fb=needtun");
  await tab(page, "Прокси");
  await labelAction(page).click();
  await tunHelp(page).getByRole("button", { name: "Добавить прокси" }).click();
  await expect(tunHelp(page)).toHaveCount(0);
  await expect(page.getByText("Станет основным: через него пойдёт всё, у чего нет своего прокси.")).toBeVisible();
  expect(errors).toEqual([]);
});

test("VPN в режиме TUN не найден: «Подробнее» - окно без шагов, с выходом", async ({ page }) => {
  const errors = await open(page, "fb=notun");
  await labelAction(page).click();
  const d = tunHelp(page);
  await expect(d.getByRole("heading", { name: "Запасной путь к прокси" })).toBeVisible();
  for (const t of [
    "Программа не нашла VPN в режиме TUN.",
    "Если VPN включён, включите в нём режим TUN. Без него программа не может дойти через VPN до прокси.",
    "Запасному пути нужен VPN на этом компьютере: VPN на роутере или телефоне ему не поможет.",
    "Если VPN нет, запасной путь не поможет. Добавьте другой прокси.",
  ]) {
    await expect(d.getByText(t, { exact: true })).toBeVisible();
  }
  // Последним человек читает выход: другой прокси.
  await expect(d.locator("p").last()).toHaveText("Если VPN нет, запасной путь не поможет. Добавьте другой прокси.");
  await expect(d.locator("ol")).toHaveCount(0);
  await d.getByRole("button", { name: "Понятно" }).click();
  await expect(d).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("исключения Happ, точное состояние (только после vpn_happ_added): «Как убрать» - окно; «Убрал» забывает правило, подпись снова «пробую»", async ({ page }) => {
  const errors = await open(page, "fb=happex");
  await tab(page, "Прокси");
  await expect(label(page)).toHaveAttribute("data-kind", "happ", { timeout: 10_000 });
  await labelAction(page).click();
  const d = happHelp(page);
  await expect(d.getByRole("heading", { name: "Прокси в исключениях Happ" })).toBeVisible();
  await expect(d).toContainText("Раньше программа добавила прокси в исключения Happ. Пока он там, Happ не поможет дойти до прокси.");
  await expect(d.locator("ol > li")).toHaveText([
    /Откройте Happ\.$/,
    /В маршрутизации уберите правило Clod Helper или верните прежние правила\.$/,
    /Переподключите Happ\.$/,
  ]);
  // Фокус - на «Понятно»: «Убрал» жмут осознанно.
  await expect(d.getByRole("button", { name: "Понятно" })).toBeFocused();
  expect(await page.evaluate(() => (window as unknown as W).__fbForget)).toBe(0);
  await d.getByRole("button", { name: "Убрал" }).click();
  await expect(d).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as W).__fbForget)).toBe(1);
  // «Как убрать», откуда открыли окно, пропал вместе с подписью: фокус не теряется.
  await expect.poll(() => page.evaluate(() => document.activeElement?.tagName)).not.toBe("BODY");
  expect((await fbState(page))!.excluded_in_happ).toBe(false);
  await expect(label(page)).toHaveAttribute("data-kind", "trying", { timeout: 15_000 });
  // В «Настройках» строки про исключения больше нет.
  await tab(page, "Настройки");
  await fold(page).click();
  await expect(settingsSwitch(page)).toBeVisible();
  await expect(page.getByTestId("route-note-happ")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("исключения Happ, только «возможно»: окно говорит «Возможно, раньше…», «Понятно» ничего не забывает", async ({ page }) => {
  const errors = await open(page, "fb=maybe");
  await issue(page).getByRole("button").first().click();
  await expect(issue(page).getByTestId("route-label")).toHaveCount(0);
  await issue(page).getByRole("button", { name: "Как убрать", exact: true }).click();
  const d = happHelp(page);
  // Заголовок тоже не утверждает того, чего программа не знает.
  await expect(d.getByRole("heading", { name: "Возможно, прокси в исключениях Happ" })).toBeVisible();
  await expect(d).toContainText("Возможно, раньше программа добавила прокси в исключения Happ. Пока он там, Happ не поможет дойти до прокси.");
  await d.getByRole("button", { name: "Понятно" }).click();
  await expect(d).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as W).__fbForget)).toBe(0);
  expect((await fbState(page))!.happ_rule_maybe).toBe(true);
  expect(errors).toEqual([]);
});

test("исключения Happ, точное состояние (только после vpn_happ_added): забыть не вышло - фраза в окне, окно остаётся", async ({ page }) => {
  const errors = await open(page, "fb=happex&fbforgetfail");
  await labelAction(page).click();
  const d = happHelp(page);
  await d.getByRole("button", { name: "Убрал" }).click();
  await expect(d.getByRole("alert")).toHaveText("Не получилось. Попробуйте ещё раз.");
  await expect(d).toBeVisible();
  expect((await fbState(page))!.excluded_in_happ).toBe(true);
  await expect(label(page)).toHaveAttribute("data-kind", "happ");
  expect(errors.filter((e) => !/Не получилось записать правила моста/.test(e))).toEqual([]);
});

test("«Убрал» при догадке про Happ: «возможно» и «тоже не отвечает» уходят до новой неудачи через VPN", async ({ page }) => {
  const errors = await open(page, "fb=maybe&fbreset=never");
  await tab(page, "Прокси");
  await expect(label(page)).toHaveAttribute("data-kind", "happ", { timeout: 10_000 });
  await expect(labelText(page)).toHaveText("Возможно, в Happ прокси в исключениях");
  await labelAction(page).click();
  await happHelp(page).getByRole("button", { name: "Убрал" }).click();
  await expect(happHelp(page)).toHaveCount(0);
  // Мост ещё не взял правила: прежняя неудача и догадка у программы остались, а
  // подписи - нет: мост снова пробует через Happ.
  expect((await fbState(page))!.happ_rule_maybe).toBe(true);
  await expect(label(page)).toHaveAttribute("data-kind", "trying");
  await page.waitForTimeout(6000);
  await expect(label(page)).toHaveAttribute("data-kind", "trying");
  await tab(page, "Настройки");
  await fold(page).click();
  await expect(settingsSwitch(page)).toBeVisible();
  await expect(page.getByTestId("route-note-happ")).toHaveCount(0);
  // Мост забыл прошлые неудачи - всё ещё «пробую».
  await page.evaluate(() => (window as unknown as W).__fbReset());
  await tab(page, "Прокси");
  await expect(label(page)).toHaveAttribute("data-kind", "trying", { timeout: 15_000 });
  // Через Happ снова не вышло: догадка снова на виду.
  await page.evaluate(() => (window as unknown as W).__fbViaFail());
  await expect(label(page)).toHaveAttribute("data-kind", "happ", { timeout: 20_000 });
  await expect(labelText(page)).toHaveText("Возможно, в Happ прокси в исключениях");
  expect(errors).toEqual([]);
});

test("«Убрал» при догадке про Happ: неудача через VPN у другого прокси догадку у основного не возвращает", async ({ page }) => {
  const errors = await open(page, "fb=maybe&fbreset=never&fbspare");
  await tab(page, "Прокси");
  const primary = poolRow(page, 0).getByTestId("route-label");
  await expect(primary).toHaveAttribute("data-kind", "happ", { timeout: 10_000 });
  await poolRow(page, 0).getByTestId("route-label-action").click();
  await happHelp(page).getByRole("button", { name: "Убрал" }).click();
  await expect(happHelp(page)).toHaveCount(0);
  await expect(primary).toHaveAttribute("data-kind", "trying");
  // Мост ещё не взял правила, а через VPN не вышло у запасного прокси (счётчик
  // неудач у моста общий): у основного по-прежнему «пробую».
  await page.evaluate(() => (window as unknown as W).__fbViaFail(1));
  await page.waitForTimeout(6000);
  await expect(primary).toHaveAttribute("data-kind", "trying");
  // Свежая неудача у самого основного после «Убрал» - догадка снова на виду.
  await page.evaluate(() => (window as unknown as W).__fbViaFail());
  await expect(primary).toHaveAttribute("data-kind", "happ", { timeout: 20_000 });
  expect(errors).toEqual([]);
});

test("путь через Happ доказан, а прокси молчит (stage site): подпись пути, совет 1.1.0, без «Пробую…»", async ({ page }) => {
  const errors = await open(page, "fb=site");
  await expect(label(page)).toHaveAttribute("data-kind", "via", { timeout: 10_000 });
  await expect(labelText(page)).toHaveText("до прокси через Happ");
  await issue(page).getByRole("button").first().click();
  await expect(issue(page).getByTestId("proxy-cause")).toContainText("молчит", { timeout: 10_000 });
  await expect(issue(page)).not.toContainText("Пробую");
  await tab(page, "Прокси");
  await expect(poolRow(page, 0).getByTestId("route-label")).toHaveAttribute("data-kind", "via");
  await expect(page.locator("main")).not.toContainText("Пробую");
  expect(errors).toEqual([]);
});

for (const [fb, why] of [
  ["directok", "прямой путь доказан (stage site): беда не в пути"],
  ["ipv6", "второго пути нет (IPv6)"],
] as const) {
  test(`${why}: подписи нет, без «Пробую…», совет 1.1.0`, async ({ page }) => {
    const errors = await open(page, `fb=${fb}`);
    await issue(page).getByRole("button").first().click();
    await expect(issue(page).getByTestId("proxy-cause")).toContainText("молчит", { timeout: 10_000 });
    await expect(issue(page).getByTestId("proxy-cause")).not.toContainText("Happ");
    await page.waitForTimeout(800);
    await expect(label(page)).toHaveCount(0);
    await expect(page.locator("main")).not.toContainText("Пробую");
    await tab(page, "Прокси");
    await expect(poolRow(page, 0)).toBeVisible();
    await page.waitForTimeout(500);
    await expect(label(page)).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

test("«Пробую…» у прокси: настройка перечитывается раз в 30 с, пока подпись есть; ушла - перестаёт", async ({ page }) => {
  test.setTimeout(120_000);
  const errors = await open(page, "fb=trying");
  await expect(label(page)).toHaveAttribute("data-kind", "trying", { timeout: 10_000 });
  await page.waitForTimeout(1500);
  const gets = () => page.evaluate(() => (window as unknown as W).__fbGets ?? 0);
  const before = await gets();
  await page.waitForTimeout(31_500);
  expect(await gets()).toBeGreaterThan(before);
  await page.evaluate(() => (window as unknown as W).__fbVia());
  await expect(page.getByTestId("route-exit")).toBeVisible({ timeout: 20_000 });
  await page.waitForTimeout(1500);
  const settled = await gets();
  await page.waitForTimeout(31_500);
  expect(await gets()).toBe(settled);
  expect(errors).toEqual([]);
});

test("мост стоит, а установлен старый мост (на паузе его не обновить): раздела нет", async ({ page }) => {
  const errors = await open(page, "fb=stoppedold");
  expect((await fbState(page))!.enabled).toBe(true);
  await tab(page, "Настройки");
  await page.waitForTimeout(700);
  await expect(settings(page)).toHaveCount(0);
  await expect(page.locator("main").getByText(/запасн[а-яё]* пут/i)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("мост запущен, но на миг не ответил: раздел в «Настройках» не пропадает", async ({ page }) => {
  const errors = await open(page, "fb=on");
  await tab(page, "Настройки");
  await expect(summary(page)).toHaveText("Включён", { timeout: 10_000 });
  await fold(page).click();
  await page.evaluate(() => {
    const w = window as unknown as W & { __R: Record<string, unknown> };
    // structuredClone бросит: мост не отвечает; программа без /healthz не знает про запасной путь.
    w.__R.bridge_health = { broken() {} };
    Object.assign(w.__fb!, { supported: false, bridge: false, active: false });
    w.__emit("vpn-fallback", { ...w.__fb });
  });
  for (let i = 0; i < 4; i++) {
    await page.waitForTimeout(2500);
    await expect(settings(page)).toBeVisible();
  }
  await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "true");
  expect(errors).toEqual([]);
});

test("запасной прокси без трафика молчит: «Пробую…» у него нет, мост к нему не ходит", async ({ page }) => {
  const errors = await open(page, "fb=via&fbspare");
  await tab(page, "Прокси");
  await expect(poolRow(page, 0).getByTestId("route-label")).toHaveAttribute("data-kind", "via", { timeout: 10_000 });
  await expect(poolRow(page, 1)).toBeVisible();
  await page.waitForTimeout(800);
  await expect(poolRow(page, 1).getByTestId("route-label")).toHaveCount(0);
  await poolRow(page, 1).focus();
  await page.keyboard.press("Enter");
  await expect(poolRow(page, 1)).toHaveAttribute("aria-expanded", "true");
  await expect(poolRow(page, 1)).not.toContainText("Пробую");
  expect(errors).toEqual([]);
});

/* ───────────────────────── «Есть запасной путь» ───────────────────────── */

for (const size of SIZES) {
  test(`${size.name}: подсказка «Есть запасной путь» открывает раскрытый раздел, сама ничего не включает`, async ({ page }) => {
    const errors = await open(page, "fb=offer", size);
    await expect(offer(page)).toBeVisible({ timeout: 10_000 });
    await expect(offer(page).getByRole("heading", { name: "Есть запасной путь" })).toBeVisible();
    await expect(offer(page)).toContainText("Напрямую прокси не отвечает, а через Happ отвечает.");
    expect(await layoutProblems(page)).toEqual([]);
    // Пока подсказка есть, совета «выключите VPN» рядом нет.
    await expect(page.getByTestId("vpn-notice")).toHaveCount(0);
    await offer(page).getByRole("button", { name: "Есть запасной путь. Открыть настройку" }).click();
    await expect(page.getByRole("heading", { level: 1, name: "Настройки", exact: true })).toBeVisible();
    await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
    await expect(fold(page)).toBeFocused();
    await expect(settingsSwitch(page)).toHaveAttribute("aria-checked", "false");
    await expect.poll(() => settingsSwitch(page).evaluate((e) => e.getBoundingClientRect().bottom <= innerHeight)).toBe(true);
    expect(await fbSets(page)).toEqual([]);
    // Включили здесь - на «Обзоре» подсказки больше нет.
    await settingsSwitch(page).click();
    await expect.poll(() => fbSets(page)).toEqual([true]);
    await tab(page, "Обзор");
    await page.waitForTimeout(600);
    await expect(offer(page)).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

test("подсказку скрыли: её нет и после перезапуска; прокси заработал и снова замолчал - она вернулась", async ({ page }) => {
  const errors = await open(page, "fb=offer");
  await expect(offer(page)).toBeVisible({ timeout: 10_000 });
  await offer(page).getByRole("button", { name: "Скрыть подсказку про запасной путь" }).click();
  await expect(offer(page)).toHaveCount(0);
  // Фокус не потерялся вместе с кнопкой.
  expect(await page.evaluate(() => document.activeElement?.tagName)).toBe("MAIN");
  await open(page, "fb=offer");
  await expect(issue(page)).toBeVisible();
  await page.waitForTimeout(2500);
  await expect(offer(page)).toHaveCount(0);
  expect(await page.evaluate(() => localStorage.getItem("clod.vpn-offer-off"))).not.toBeNull();
  // Прокси снова отвечает напрямую (стенд fb=off) - отметка снята.
  await open(page, "fb=off");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("clod.vpn-offer-off")), { timeout: 20_000 }).toBeNull();
  // Новый обрыв - подсказка снова на месте.
  await open(page, "fb=offer");
  await expect(offer(page)).toBeVisible({ timeout: 10_000 });
  expect(errors).toEqual([]);
});

/* ───────────────────────── Решения владельца ───────────────────────── */

test("решение 3: строки «логин увидит владелец VPN» нет нигде, хотя прокси без шифрования", async ({ page }) => {
  test.setTimeout(120_000);
  for (const fb of ["off", "on", "via", "trying", "offer"]) {
    const errors = await open(page, `fb=${fb}`);
    // Условие правда есть: http-прокси с логином.
    expect((await fbState(page))!.plain_auth).toBe(true);
    const seen: string[] = [];
    if (fb === "via" || fb === "trying") {
      await expect(page.getByTestId("route-tip-button").first()).toBeVisible({ timeout: 10_000 });
      await page.getByTestId("route-tip-button").first().click();
      seen.push((await tip(page).textContent()) ?? "");
      await page.keyboard.press("Escape");
    }
    await tab(page, "Прокси");
    if (fb !== "off" && fb !== "offer") {
      await proxiesRow(page).getByTestId("route-tip-button").click();
      seen.push((await tip(page).textContent()) ?? "");
      await page.keyboard.press("Escape");
    }
    await tab(page, "Настройки");
    await fold(page).click();
    await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
    seen.push((await page.locator("body").textContent()) ?? "");
    for (const t of seen) expect(t).not.toMatch(/без шифрования|логин увидит|увидит и владелец/i);
    expect(errors).toEqual([]);
  }
});

for (const [fb, why] of [
  ["linux", "Linux: системы нет"],
  ["oldbridge", "мост без запасного пути"],
] as const) {
  test(`${why}: ни раздела, ни строки, ни подписей, хотя настройка включена`, async ({ page }) => {
    const errors = await open(page, `fb=${fb}`);
    expect((await fbState(page))!.enabled).toBe(true);
    for (const name of ["Обзор", "Прокси", "Настройки"] as const) {
      await tab(page, name);
      await page.waitForTimeout(700);
      await expect(page.locator('[data-testid^="route-"]:not([data-testid="route-live"])')).toHaveCount(0);
      await expect(page.locator("main").getByText(/запасн[а-яё]* пут/i)).toHaveCount(0);
    }
    expect(await fbSets(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("Mac: функция не спрятана - раздел, подписи и окно «Режим TUN» с паролем администратора", async ({ page }) => {
  const errors = await open(page, "fb=needtun", { win: false });
  await expect(label(page)).toHaveAttribute("data-kind", "needTun", { timeout: 10_000 });
  await labelAction(page).click();
  await expect(tunHelp(page)).toContainText("Система может попросить пароль администратора. Введите его.");
  await expect(tunHelp(page)).not.toContainText("Windows");
  await tunHelp(page).getByRole("button", { name: "Понятно" }).click();
  await tab(page, "Настройки");
  await expect(summary(page)).toHaveText("Включён, но в Happ нужен режим TUN");
  await open(page, "fb=via", { win: false });
  await tab(page, "Прокси");
  await expect(poolRow(page, 0).getByTestId("route-label")).toHaveAttribute("data-kind", "via", { timeout: 10_000 });
  await expect(labelText(page)).toHaveText("до прокси через Happ");
  expect(errors).toEqual([]);
});

/** Текст страницы без цифр (счётчики стенда идут сами) и лишних пробелов. */
const pageText = (page: Page) =>
  page.evaluate(() => {
    const main = document.querySelector("main")!.cloneNode(true) as HTMLElement;
    main.querySelectorAll('[data-testid="route-settings"]').forEach((e) => e.remove());
    return (main.textContent ?? "").replace(/\d+/g, "#").replace(/\s+/g, " ").trim();
  });

/** Ждём, пока страница перестанет меняться (данные стенда приходят по очереди). */
async function settled(page: Page) {
  let prev = "";
  let same = 0;
  for (let i = 0; i < 30 && same < 3; i++) {
    await page.waitForTimeout(400);
    const now = await pageText(page);
    same = now === prev ? same + 1 : 0;
    prev = now;
  }
  return prev;
}

for (const extra of ["", "&vpn=happ&down=all"]) {
  test(`решение: выключено - экраны как в 1.1.0${extra ? " (VPN включён, прокси не отвечает)" : ""}`, async ({ page }) => {
    test.setTimeout(150_000);
    const before: Record<string, string> = {};
    let errors = await open(page, extra.slice(1));
    for (const name of ["Обзор", "Прокси", "Настройки"] as const) {
      await tab(page, name);
      before[name] = await settled(page);
    }
    // Без ?fb функции нет вовсе (vpn_fallback_get не отвечает) - это и есть 1.1.0.
    await expect(page.getByTestId("route-settings")).toHaveCount(0);
    expect(errors).toEqual([]);
    errors = await open(page, `fb=off${extra}`);
    for (const name of ["Обзор", "Прокси", "Настройки"] as const) {
      await tab(page, name);
      expect(await settled(page), name).toBe(before[name]);
      if (name !== "Настройки") await expect(page.locator('[data-testid^="route-"]:not([data-testid="route-live"])')).toHaveCount(0);
    }
    // Отличие одно: свёрнутый раздел в «Настройках».
    await expect(page.getByTestId("route-settings")).toBeVisible();
    await expect(fold(page)).toHaveAttribute("aria-expanded", "false");
    expect(errors).toEqual([]);
  });
}

test("решение 2: уведомление о переходе на VPN - «До прокси через Happ», приложения через прокси", async ({ page }) => {
  const t = encodeURIComponent("До прокси через Happ");
  const s = encodeURIComponent("Приложения по-прежнему выходят через прокси.");
  await page.goto(`/mock.html?view=toast&n=vpn-route&t=${t}&s=${s}`);
  await expect(page.getByText("До прокси через Happ", { exact: true })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Приложения по-прежнему выходят через прокси.", { exact: true })).toBeVisible();
  // Это не тревога: без кнопок проверки и продления.
  await expect(page.getByRole("button", { name: /Проверить|Продлить|Обновить/ })).toHaveCount(0);
});

/* ─────────── «Проверка по шагам»: состояния, которых нет в vpn-fallback-surfaces ─────────── */

async function checks(page: Page, query: string) {
  const errors = await open(page, query, { width: 760, height: 600 });
  await page.getByRole("button", { name: "Claude не работает?" }).click({ timeout: 20_000 });
  const d = page.getByRole("dialog", { name: "Проверка по шагам" });
  await expect(d).toBeVisible();
  await expect(d.getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 20_000 });
  return { d, errors };
}

test("проверка: через VPN прокси не пускает - шаг VPN говорит это и предлагает другой прокси", async ({ page }) => {
  const { d, errors } = await checks(page, "fb=refused");
  const vpn = d.locator('[data-step="vpn"]');
  await expect(vpn).toHaveAttribute("data-state", "bad");
  await expect(vpn).toContainText("Через Happ прокси не пускает");
  await expect(vpn).toContainText("Через Happ прокси отказывает: похоже, он принимает подключения только с вашего адреса.");
  await expect(vpn.getByRole("button", { name: "Добавить прокси" })).toBeVisible();
  // Шаг прокси - коротко и без своей кнопки: причину и выход говорит шаг VPN.
  const proxy = d.locator('[data-step="proxy"]');
  await proxy.locator("[aria-expanded]").first().click();
  await expect(proxy).toContainText("Напрямую прокси не отвечает.");
  await expect(proxy).not.toContainText("отказывает");
  await expect(proxy.getByRole("button", { name: "Добавить прокси" })).toHaveCount(0);
  await expect(d.getByText(/исключения VPN|выключите VPN/i)).toHaveCount(0);
  expect(await d.textContent()).not.toMatch(IP);
  expect(errors).toEqual([]);
});

test("проверка: шаг «Интернет» прошёл, а запасной путь думает, что сети нет - не спорим, без «сервер не работает»", async ({ page }) => {
  for (const fb of ["captive", "offline"]) {
    const { d, errors } = await checks(page, `fb=${fb}`);
    await expect(d.locator('[data-step="net"]')).toHaveAttribute("data-state", "ok");
    await expect(d.getByText(/пропал интернет|просит войти|сервер не работает|исключения VPN|выключите VPN/i)).toHaveCount(0);
    await expect(d.locator('[data-step="vpn"]')).toContainText("Прокси не отвечает ни напрямую, ни через Happ. Проверьте ещё раз через минуту.");
    expect(errors).toEqual([]);
  }
});

test("проверка: настройка запасного пути ответила позже 6 с - берём известную, без «выключите VPN»", async ({ page }) => {
  test.setTimeout(90_000);
  const errors = await open(page, "fb=trying&fbslow=7000", { width: 760, height: 600 });
  // Программа уже знает настройку (подпись есть), а свежий ответ в проверку не успеет.
  await expect(label(page)).toHaveAttribute("data-kind", "trying", { timeout: 20_000 });
  await page.getByRole("button", { name: "Claude не работает?" }).click();
  const d = page.getByRole("dialog", { name: "Проверка по шагам" });
  await expect(d.getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 40_000 });
  await expect(d.locator('[data-step="vpn"]')).toContainText("Пробую дойти до прокси через Happ…");
  await expect(d.getByText(/исключения VPN|выключите/i)).toHaveCount(0);
  expect(errors).toEqual([]);
});

/* ───────────────────────── Тексты ───────────────────────── */

/** Исходники с текстами запасного пути (стенд отдаёт их как есть: ?raw). */
const TEXT_FILES = [
  "/src/lib/vpnRouteUi.ts",
  "/src/wizard/FallbackOffer.tsx",
  ...["RouteDialogs", "RouteLine", "RouteOffer", "RouteSettings", "RouteTip", "RouteWatch"].map((f) => `/src/components/vpnRoute/${f}.tsx`),
];

test("тексты запасного пути: без длинных тире, стрелок, эмодзи; «…» только у действия в процессе", async ({ page }) => {
  await page.goto("/mock.html?still");
  const sources = await page.evaluate(
    (files) => Promise.all(files.map(async (f) => [f, ((await import(/* @vite-ignore */ `${f}?raw`)) as { default: string }).default] as const)),
    TEXT_FILES,
  );
  const bad: string[] = [];
  let strings = 0;
  for (const [f, src] of sources) {
    // Строки в кавычках и текст между тегами JSX - то, что видит человек.
    const lits = [
      ...[...src.matchAll(/"((?:[^"\\\n]|\\.)*)"|`((?:[^`\\]|\\.)*)`/g)].map((m) => m[1] ?? m[2] ?? ""),
      ...[...src.matchAll(/>\s*([^<>{}\n]*[А-Яа-яЁё][^<>{}\n]*)\s*</g)].map((m) => m[1]),
    ].filter((s) => /[А-Яа-яЁё]/.test(s));
    strings += lits.length;
    for (const s of lits) {
      if (/[—–→⇒]|\.\.\./.test(s) || /\p{Extended_Pictographic}/u.test(s)) bad.push(`${f}: ${s}`);
      if (s.includes("…") && !/^(Узнаю…|Пробую дойти до прокси через \$\{vpn\}…)$/.test(s)) bad.push(`${f}: «…» не у действия: ${s}`);
      if (IP.test(s)) bad.push(`${f}: адрес: ${s}`);
      for (const p of exitsThroughVpn(s.replace(/\$\{vpn\}|\$\{name\}/g, "Happ"))) bad.push(`${f}: «через VPN» рядом с выходом: ${p}`);
    }
  }
  expect(strings).toBeGreaterThan(60);
  expect(bad).toEqual([]);
});
