import { expect, test, type Page } from "@playwright/test";

/*
  Запасной путь к прокси: остальные поверхности 1.1.0 с ним согласны.
  - «Проверка по шагам»: шаг VPN говорит «до прокси через Happ», «пробую»,
    «не отвечает ни напрямую, ни через VPN», что мешает (режим TUN,
    исключения Happ) или предлагает включить запасной путь. Пока он включён -
    ни слова про исключения VPN и «выключите VPN».
  - Трей: пока программа пробует через VPN, «напишите продавцу» рано.
  - Журнал связи: переходы на VPN и обратно - тексты для людей.
  - Окно «Исключения VPN» и подсказка на «Обзоре»: пока включён - «исключения не нужны».
  - Мастер: проверка не прошла, а через VPN прокси отвечает - карточка
    «Есть запасной путь», включается только кнопкой, потом проверка заново.
  Стенд: ?fb=... (см. шапку mock.html), мастер - ?fresh&wizfail=vpn.
*/

type W = Window & { __fbSets?: boolean[]; __mainShown?: number; __wizHeal?: boolean };

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  return errors;
}

const dialog = (page: Page) => page.getByRole("dialog", { name: "Проверка по шагам" });
const step = (page: Page, id: string) => dialog(page).locator(`[data-step="${id}"]`);

async function checks(page: Page, query: string) {
  const errors = collectErrors(page);
  await page.setViewportSize({ width: 760, height: 600 });
  await page.goto(`/mock.html?still&platform=win&${query}`);
  await page.getByRole("button", { name: "Claude не работает?" }).click({ timeout: 20_000 });
  await expect(dialog(page)).toBeVisible();
  await expect(dialog(page).getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 20_000 });
  return errors;
}

/** Совет 1.1.0 «исключения или выключите VPN» - пока запасной путь включён, его нет. */
async function noVpnOffAdvice(page: Page) {
  await expect(dialog(page).getByText(/исключени|выключите/i)).toHaveCount(0);
  await expect(dialog(page).getByRole("button", { name: "Как добавить исключение" })).toHaveCount(0);
}

test("проверка: до прокси через Happ - шаг VPN зелёный, приложения - через прокси", async ({ page }) => {
  const errors = await checks(page, "fb=via");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "ok");
  // Коротко, как у других шагов.
  await expect(step(page, "vpn")).toContainText("До прокси через Happ");
  await expect(step(page, "vpn")).not.toContainText("Приложения");
  await expect(dialog(page).getByRole("status")).toContainText("Всё в порядке");
  await noVpnOffAdvice(page);
  expect(errors).toEqual([]);
});

test("проверка: пробую через VPN - причина у прокси без «продавца», шаг VPN без советов", async ({ page }) => {
  const errors = await checks(page, "fb=trying");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "proxy")).toContainText("Пробую дойти до него через Happ.");
  await expect(step(page, "proxy")).not.toContainText("продавц");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "ok");
  await expect(step(page, "vpn")).toContainText("Пробую дойти до прокси через Happ…");
  await noVpnOffAdvice(page);
  expect(errors).toEqual([]);
});

test("проверка: не отвечает ни так, ни так - одна причина и «Добавить прокси» основным", async ({ page }) => {
  const errors = await checks(page, "fb=failed");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "vpn")).toContainText("Через Happ тоже не отвечает");
  await expect(step(page, "vpn")).toContainText("Прокси не отвечает ни напрямую, ни через Happ. Похоже, сервер не работает.");
  // Шаг прокси - та же беда: коротко, без повтора; в итоге одна причина.
  await step(page, "proxy").locator("[aria-expanded]").first().click();
  await expect(step(page, "proxy")).toContainText("Напрямую прокси не отвечает.");
  await expect(step(page, "proxy")).not.toContainText("ни через");
  await expect(step(page, "proxy").getByRole("button", { name: "Добавить прокси" })).toHaveCount(0);
  await expect(dialog(page).getByRole("status")).toHaveText(/Нашёл причину: прокси не отвечает ни напрямую, ни через Happ$/);
  await expect(dialog(page).getByText(/выключите VPN|исключения VPN/i)).toHaveCount(0);
  await step(page, "vpn").getByRole("button", { name: "Добавить прокси" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(page.getByRole("heading", { name: "Прокси", exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

test("проверка: правило Happ могло остаться - «Как убрать» в шаге VPN, без «Добавить прокси» дважды", async ({ page }) => {
  const errors = await checks(page, "fb=maybe");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "vpn")).toContainText("Возможно, в Happ прокси в исключениях");
  await expect(dialog(page).getByRole("status")).toHaveText(/Нашёл причину: прокси не отвечает ни напрямую, ни через Happ$/);
  await expect(dialog(page).getByRole("button", { name: "Добавить прокси" })).toHaveCount(0);
  await step(page, "vpn").getByRole("button", { name: "Как убрать" }).click();
  await expect(page.getByTestId("happ-help")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Возможно, прокси в исключениях Happ" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("проверка: в интернете пусто - без «сервер не работает»", async ({ page }) => {
  await checks(page, "fb=offline");
  await expect(dialog(page).getByText(/сервер не работает/)).toHaveCount(0);
});

test("проверка: прокси в исключениях Happ, точное состояние (только после vpn_happ_added) - «Как убрать» открывает окно", async ({ page }) => {
  const errors = await checks(page, "fb=happex");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "vpn")).toContainText("В Happ прокси в исключениях");
  await step(page, "vpn").getByRole("button", { name: "Как убрать" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(page.getByTestId("happ-help")).toBeVisible();
  await expect(page.getByTestId("happ-help").getByRole("button", { name: "Убрал" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("проверка: Happ без режима TUN - «Как включить» открывает окно «Режим TUN»", async ({ page }) => {
  const errors = await checks(page, "fb=needtun");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "vpn")).toContainText("В Happ нужен режим TUN");
  // Без TUN нет выхода через VPN, но причина - прокси не отвечает: итог не про режим TUN.
  await expect(dialog(page).getByRole("status")).toHaveText(/Нашёл причину: прокси не отвечает/);
  // Шаг прокси (раскрыт - он и есть причина) говорит, почему VPN не помог, и ведёт к окну.
  await expect(step(page, "proxy")).toContainText("Напрямую прокси не отвечает, а через Happ программа к нему не пойдёт");
  await step(page, "proxy").getByRole("button", { name: "Как включить" }).click();
  await expect(page.getByTestId("tun-help")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Режим TUN в Happ" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("проверка: выключено, а через VPN прокси отвечает - предложение и «Открыть настройку»", async ({ page }) => {
  const errors = await checks(page, "fb=offer");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "vpn")).toContainText(
    "Есть запасной путь. Напрямую прокси не отвечает, через Happ отвечает. Включите запасной путь в «Настройках».",
  );
  await expect(dialog(page).getByRole("status")).toHaveText(/Нашёл причину: VPN мешает мосту$/);
  await step(page, "vpn").getByRole("button", { name: "Открыть настройку" }).click();
  await expect(dialog(page)).toBeHidden();
  const row = page.getByTestId("route-settings").getByRole("button", { name: /Если прокси не отвечает напрямую/ });
  await expect(row).toHaveAttribute("aria-expanded", "true");
  await expect(row).toBeFocused();
  // Сама настройка не включилась.
  expect(await page.evaluate(() => (window as unknown as W).__fbSets)).toEqual([]);
  expect(errors).toEqual([]);
});

test("проверка: запасного пути нет - шаг VPN как в 1.1.0", async ({ page }) => {
  await checks(page, "vpn=wg&bypass=blocked");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "vpn")).toContainText("Добавьте адреса прокси в исключения VPN или выключите его");
  await expect(step(page, "vpn").getByRole("button", { name: "Как добавить исключение" })).toBeVisible();
});

/* ───────────── Трей ───────────── */

async function tray(page: Page, query: string) {
  const errors = collectErrors(page);
  await page.setViewportSize({ width: 332, height: 404 });
  await page.goto(`/mock.html?still&platform=win&view=tray&${query}`);
  await expect(page.getByRole("button", { name: "Тест соединения" })).toBeVisible({ timeout: 20_000 });
  return errors;
}

test("трей: пробую через VPN - та же причина, что на «Обзоре», без «напишите продавцу»", async ({ page }) => {
  const errors = await tray(page, "fb=trying");
  const card = page.getByTestId("tray-cause");
  await expect(card).toContainText("Прокси принимает соединение, но молчит. Пробую дойти до него через Happ.");
  await expect(card).not.toContainText("продавц");
  await expect(card.getByRole("button", { name: "Проверить снова" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("трей: не отвечает ни так, ни так - «Добавить прокси» ведёт в главное окно", async ({ page }) => {
  const errors = await tray(page, "fb=failed");
  const card = page.getByTestId("tray-cause");
  await expect(card).toContainText("Прокси не отвечает ни напрямую, ни через Happ.");
  await card.getByRole("button", { name: "Добавить прокси" }).click();
  await expect.poll(() => page.evaluate(() => (window as unknown as W).__mainShown ?? 0)).toBeGreaterThan(0);
  expect(errors).toEqual([]);
});

test("трей: без запасного пути причина как в 1.1.0", async ({ page }) => {
  await tray(page, "down=all");
  await expect(page.getByTestId("tray-cause")).toContainText("без связи");
});

/* ───────────── Журнал связи ───────────── */

test("журнал: переходы на VPN и обратно - понятными словами", async ({ page }) => {
  const errors = collectErrors(page);
  const now = Math.floor(Date.now() / 1000);
  await page.addInitScript((t) => {
    (window as unknown as { __connOverride: unknown }).__connOverride = [
      { t: t - 3600, kind: "route_vpn", proxy: "Финляндия", vpn: "Happ", stage: "silent" },
      { t: t - 3000, kind: "route_vpn", proxy: "Германия", vpn: "Happ", stage: "vpn_blocks_direct" },
      { t: t - 2400, kind: "route_refused", proxy: "Германия", vpn: "Happ" },
      { t: t - 1800, kind: "route_direct", proxy: "Финляндия", vpn: "Happ", stage: "probe" },
      { t: t - 600, kind: "vpn_gone_proxy_down", proxy: "Финляндия" },
      { t: t - 300, kind: "route_vpn" },
      // Прокси без подписи: вместо имени программа знает только адрес - его в строке нет.
      { t: t - 200, kind: "route_direct", proxy: "proxy.example.com:8000", vpn: "Happ", stage: "probe" },
    ];
  }, now);
  await page.goto("/mock.html?still");
  await page.getByRole("button", { name: /^Уведомления/ }).click({ timeout: 20_000 });
  const panel = page.getByRole("dialog", { name: "Уведомления" });
  await panel.getByRole("tab", { name: "Связь" }).click();
  for (const t of [
    "До прокси «Финляндия» через Happ: напрямую прокси не отвечает",
    "До прокси «Германия» через Happ: Happ не пускает к нему напрямую",
    "Через Happ прокси «Германия» не пускает",
    "До прокси «Финляндия» снова напрямую",
    "VPN выключен, а напрямую прокси «Финляндия» не отвечает",
    "До прокси через VPN: напрямую прокси не отвечает",
    "До прокси снова напрямую",
  ]) {
    await expect(panel.getByText(t, { exact: true })).toBeVisible();
  }
  await expect(panel.getByText(/proxy\.example\.com/)).toHaveCount(0);
  // Переходы пути - не сбои связи.
  await expect(panel.getByTestId("conn-summary")).toHaveText("Сегодня связь не пропадала");
  expect(errors).toEqual([]);
});

test("журнал: выключили VPN - одна строка, а не четыре; включили и пошли через него - тоже одна", async ({ page }) => {
  const errors = collectErrors(page);
  const now = Math.floor(Date.now() / 1000);
  await page.addInitScript((t) => {
    (window as unknown as { __connOverride: unknown }).__connOverride = [
      { t: t - 1200, kind: "vpn_on" },
      { t: t - 1190, kind: "route_vpn", proxy: "GPT", vpn: "Happ", stage: "vpn_blocks_direct" },
      { t: t - 900, kind: "vpn_off" },
      { t: t - 880, kind: "proxy_down", proxy: "GPT" },
      { t: t - 870, kind: "route_direct", proxy: "GPT", vpn: "Happ", stage: "vpn_gone" },
      { t: t - 869, kind: "vpn_gone_proxy_down", proxy: "GPT" },
      { t: t - 600, kind: "proxy_up", proxy: "GPT" },
    ];
  }, now);
  await page.goto("/mock.html?still");
  await page.getByRole("button", { name: /^Уведомления/ }).click({ timeout: 20_000 });
  const panel = page.getByRole("dialog", { name: "Уведомления" });
  await panel.getByRole("tab", { name: "Связь" }).click();
  await expect(panel.getByText("До прокси «GPT» через Happ: Happ не пускает к нему напрямую", { exact: true })).toBeVisible();
  await expect(panel.getByText("VPN выключен, а напрямую прокси «GPT» не отвечает", { exact: true })).toBeVisible();
  // Строка сбоя свёрнута - восстановление называет прокси сам.
  await expect(panel.getByText("Прокси «GPT» снова отвечает")).toBeVisible();
  await expect(panel.getByText(/^VPN (включён|выключен)$/)).toHaveCount(0);
  await expect(panel.getByText(/перестал отвечать|снова напрямую/)).toHaveCount(0);
  await expect(panel.locator("li")).toHaveCount(3);
  expect(errors).toEqual([]);
});

/* ───────────── «Исключения VPN» и подсказка на «Обзоре» ───────────── */

test("окно «Исключения VPN» при включённом запасном пути: исключения не нужны, «Как убрать»", async ({ page }) => {
  const errors = collectErrors(page);
  await page.goto("/mock.html?still&fb=maybe");
  await page.getByRole("button", { name: /^Уведомления/ }).waitFor({ timeout: 20_000 });
  await page.evaluate(() => (window as unknown as { __emit: (e: string, p?: unknown) => void }).__emit("vpn:help", null));
  const help = page.getByRole("dialog", { name: "Запасной путь к прокси" });
  await expect(help).toBeVisible();
  await expect(help).toContainText(
    "Запасной путь включён: если напрямую прокси не ответит, программа сама попробует дойти до него через VPN. Исключения не нужны.",
  );
  await expect(help.getByText("Добавьте туда адреса прокси")).toHaveCount(0);
  await expect(help.getByTestId("vpn-happ")).toHaveCount(0);
  await help.getByRole("button", { name: "Как убрать" }).click();
  await expect(page.getByTestId("happ-help")).toBeVisible();
  expect(errors).toEqual([]);
});

test("окно «Исключения VPN» без запасного пути - как в 1.1.0", async ({ page }) => {
  await page.goto("/mock.html?still&vpn=wg&bypass=blocked");
  await page.getByRole("button", { name: /^Уведомления/ }).waitFor({ timeout: 20_000 });
  await page.evaluate(() => (window as unknown as { __emit: (e: string, p?: unknown) => void }).__emit("vpn:help", null));
  const help = page.getByRole("dialog", { name: "Исключения VPN" });
  await expect(help).toBeVisible();
  await expect(help.getByText("Добавьте туда адреса прокси")).toBeVisible();
  await expect(help.getByText("Исключения не нужны")).toHaveCount(0);
});

test("«Обзор»: запасной путь включён, прокси не отвечает - вместо «выключите VPN» одна тихая строка", async ({ page }) => {
  const errors = collectErrors(page);
  await page.goto("/mock.html?still&fb=trying");
  await expect(page.getByTestId("vpn-route-on")).toHaveText(
    "Запасной путь включён: если напрямую прокси не ответит, программа сама попробует дойти до него через VPN. Исключения не нужны.",
    { timeout: 20_000 },
  );
  await expect(page.getByTestId("vpn-notice")).toHaveCount(0);
  await expect(page.getByText(/Выключите VPN/)).toHaveCount(0);
  expect(errors).toEqual([]);
});

for (const fb of ["failed", "offline", "happex"]) {
  test(`«Обзор»: запасной путь не помог (${fb === "happex" ? "happex, точное состояние после vpn_happ_added" : fb}) - строки «исключения не нужны» нет, и совета 1.1.0 тоже`, async ({ page }) => {
    const errors = collectErrors(page);
    await page.goto(`/mock.html?still&fb=${fb}`);
    await expect(page.getByTestId("proxy-issue").first()).toBeVisible({ timeout: 20_000 });
    await page.waitForTimeout(1500);
    await expect(page.getByTestId("vpn-route-on")).toHaveCount(0);
    await expect(page.getByTestId("vpn-notice")).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

test("«Обзор»: подсказку «Есть запасной путь» скрыли - совет «выключите VPN» не выскакивает на её месте", async ({ page }) => {
  const errors = collectErrors(page);
  await page.goto("/mock.html?still&fb=offer");
  const offer = page.getByTestId("route-offer");
  await expect(offer).toBeVisible({ timeout: 20_000 });
  // С клавиатуры: фокус уходит на страницу, и рамку фокуса было бы видно.
  await offer.getByRole("button", { name: "Скрыть подсказку про запасной путь" }).focus();
  await page.keyboard.press("Enter");
  await expect(offer).toHaveCount(0);
  await page.waitForTimeout(1000);
  expect(await page.evaluate(() => document.activeElement?.tagName)).toBe("MAIN");
  await expect(page.getByTestId("vpn-notice")).toHaveCount(0);
  // Фокус ушёл на страницу, но без рамки вокруг неё.
  expect(await page.evaluate(() => getComputedStyle(document.activeElement!).outlineStyle)).toBe("none");
  expect(errors).toEqual([]);
});

test("«Обзор»: без запасного пути предупреждение про VPN как в 1.1.0", async ({ page }) => {
  await page.goto("/mock.html?still&vpn=wg&bypass=blocked");
  await expect(page.getByTestId("vpn-notice")).toContainText("Выключите VPN или добавьте адрес прокси в исключения VPN.", {
    timeout: 20_000,
  });
  await expect(page.getByTestId("vpn-route-on")).toHaveCount(0);
});

/* ───────────── Мастер ───────────── */

async function wizard(page: Page, query: string) {
  const errors = collectErrors(page);
  await page.goto(`/mock.html?still&fresh&platform=win&${query}`);
  const input = page.getByLabel("Строка прокси");
  await input.fill("proxy.example.com:8000:user:pass", { timeout: 20_000 });
  await input.press("Enter");
  await expect(page.getByRole("heading", { name: "Прокси не прошёл проверку" })).toBeVisible({ timeout: 15_000 });
  return errors;
}

const card = (page: Page) => page.getByTestId("wizard-fallback");

test("мастер: через VPN прокси отвечает - карточка, кнопка включает и проверяет заново", async ({ page }) => {
  const errors = await wizard(page, "wizfail=vpn");
  await expect(card(page)).toContainText("Есть запасной путь");
  await expect(card(page)).toContainText(
    "Напрямую прокси не отвечает, а через Happ отвечает. Программа может подключаться к нему через VPN. Приложения всё равно выходят в интернет через прокси.",
  );
  // Причина - из проверки моста, а не «выключен или закончилась оплата».
  await expect(page.getByText("Мост не смог открыть соединение через прокси.")).toBeVisible();
  await expect(page.getByText(/закончилась оплата/)).toHaveCount(0);
  // Сама не включается.
  expect(await page.evaluate(() => (window as unknown as W).__fbSets ?? [])).toEqual([]);
  await card(page).getByRole("button", { name: "Включить запасной путь" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible({ timeout: 10_000 });
  expect(await page.evaluate(() => (window as unknown as W).__fbSets)).toEqual([true]);
  expect(errors).toEqual([]);
});

test("мастер: VPN без имени - «через VPN отвечает»", async ({ page }) => {
  await wizard(page, "wizfail=vpn&wizvpn=none");
  await expect(card(page)).toContainText("Напрямую прокси не отвечает, а через VPN отвечает.");
});

test("мастер: включилось, а проверка всё равно не прошла - «Запасной путь включён», «Проверить снова» на месте", async ({ page }) => {
  await wizard(page, "wizfail=vpn&fbnoheal");
  await card(page).getByRole("button", { name: "Включить запасной путь" }).click();
  await expect(card(page).getByRole("status")).toHaveText("Запасной путь включён");
  await expect(card(page).getByRole("button", { name: "Включить запасной путь" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Проверить снова" })).toBeEnabled({ timeout: 10_000 });
  await expect(page.getByRole("heading", { name: "Прокси не прошёл проверку" })).toBeVisible();
});

test("мастер: включить не вышло - фраза, кнопка остаётся", async ({ page }) => {
  await wizard(page, "wizfail=vpn&fbsetfail");
  await card(page).getByRole("button", { name: "Включить запасной путь" }).click();
  await expect(card(page).getByRole("alert")).toHaveText("Не получилось сохранить. Попробуйте ещё раз.");
  await expect(card(page).getByRole("button", { name: "Включить запасной путь" })).toBeVisible();
});

test("мастер, «Готово»: та же карточка, после включения - «Clod Helper готов»", async ({ page }) => {
  const errors = await wizard(page, "wizfail=vpn");
  await page.getByRole("button", { name: "Пропустить" }).click();
  await expect(page.getByText("Шаг 3 из 3")).toBeVisible();
  await card(page).getByRole("button", { name: "Включить запасной путь" }).click();
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 10_000 });
  await expect(card(page)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("мастер: прокси правда не отвечает - карточки нет", async ({ page }) => {
  await wizard(page, "wizfail");
  await expect(page.getByText("Сервер прокси не отвечает")).toBeVisible();
  await expect(card(page)).toHaveCount(0);
});

test("мастер в узком окне 600x520: карточка и подвал без прокрутки", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 520 });
  await wizard(page, "wizfail=vpn");
  await expect(card(page)).toBeInViewport({ ratio: 1 });
  await expect(page.getByRole("button", { name: "Проверить снова" })).toBeInViewport({ ratio: 1 });
});
