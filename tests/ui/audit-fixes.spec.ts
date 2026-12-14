import { expect, test, type Page } from "@playwright/test";

/*
  Правки по аудиту второго круга: «Приложения сейчас», пауза, проверка по шагам,
  «Куда пойдёт адрес», перенос настроек. Блокеры и серьёзные пункты.
*/

async function open(page: Page, query = "", size = { width: 760, height: 600 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?still&platform=win&${query}`);
  await expect(page.locator("main").first()).toBeVisible({ timeout: 20_000 });
  return errors;
}

const dialog = (page: Page) => page.getByRole("dialog", { name: "Проверка по шагам" });
const step = (page: Page, id: string) => dialog(page).locator(`[data-step="${id}"]`);
const who = (page: Page) => page.getByTestId("who-uses-proxy");

async function runChecks(page: Page, query = "") {
  const errors = await open(page, query);
  await page.getByRole("button", { name: "Claude не работает?" }).click();
  await expect(dialog(page)).toBeVisible();
  await expect(dialog(page).getByRole("button", { name: "Проверить ещё раз" })).toBeEnabled({ timeout: 15_000 });
  return errors;
}

// ── 1. «Приложения сейчас» ──────────────────────────────────────────

test("1.1 длинное имя: обрезано, причина не в столбик, «Настроить» в окне", async ({ page }) => {
  const errors = await open(page, "longapp");
  await expect(who(page).getByTestId("who-chip").first()).toBeVisible();
  const btn = who(page).getByRole("button", { name: /^Настроить / });
  await expect(btn).toBeVisible();
  const li = who(page).locator("ul").last().locator("li").first();
  const box = await li.boundingBox();
  expect(box!.height).toBeLessThan(60);
  await expect(btn).toBeInViewport();
  expect(errors).toEqual([]);
});

test("1.2 подпись к числам, 1.3 слова «через прокси»", async ({ page }) => {
  await open(page);
  await expect(who(page).getByText("соединений через прокси")).toBeVisible();
  await expect(who(page).getByTestId("who-chip").filter({ hasText: "Claude Desktop" })).toHaveAccessibleName(/через прокси, 6 соединений/);
});

test("1.5 «Настроить» у Chrome ведёт к его строке и подсвечивает её", async ({ page }) => {
  await open(page);
  await who(page).getByRole("button", { name: "Настроить Google Chrome" }).click();
  await expect(page.getByRole("heading", { name: "Приложения" })).toBeVisible();
  const row = page.locator('[data-app-id="custom-1"]');
  await expect(row).toBeInViewport();
  await expect(row).toHaveClass(/app-flash/);
  await expect(page.getByText("Расширение FoxyProxy в браузере забирает прокси себе").first()).toBeVisible();
});

// ── 2. Пауза ────────────────────────────────────────────────────────

test("2.1 пока мост на паузе, приложения не «через мост», а адрес «пока напрямую»", async ({ page }) => {
  await open(page, "paused=15");
  await page.getByRole("tab", { name: "Приложения" }).click();
  await expect(page.getByRole("heading", { name: "Приложения" })).toBeVisible();
  await expect(page.locator('[data-app-id="claude-desktop"]')).toContainText("Открыт, мост сейчас стоит");
  await expect(page.locator('[data-app-id="claude-desktop"]')).not.toContainText("Через мост");
  await page.getByRole("tab", { name: "Сайты" }).click();
  await page.getByRole("textbox", { name: "Куда пойдёт адрес" }).fill("youtube.com");
  const ans = page.getByTestId("site-route-answer");
  await expect(ans).toContainText("Пока напрямую");
  await expect(ans).toContainText("мост на паузе");
  await expect(ans).not.toContainText("Через прокси");
});

test("2.2 пауза кончилась, мост не включился: заголовок, жёлтая подпись, «Запустить»", async ({ page }) => {
  await open(page, "paused=15&pauseover=1");
  await expect(page.getByRole("heading", { name: "Пауза кончилась" })).toBeVisible({ timeout: 20_000 });
  // На стенде защита от утечек закрывает Claude: без моста он без связи.
  const sub = page.getByText("Claude без связи - запустите мост");
  await expect(sub).toBeVisible();
  await expect(sub).toHaveClass(/text-vb-warn/);
  await expect(page.getByRole("button", { name: "Запустить" })).toBeVisible();
});

test("2.3-2.4 кнопка паузы и «+15 мин» называются понятно", async ({ page }) => {
  await open(page);
  await expect(page.getByRole("button", { name: "Поставить мост на паузу" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Перезапустить мост" })).toBeVisible();
  await page.getByRole("button", { name: "Поставить мост на паузу" }).click();
  // На стенде защита закрывает Claude, Telegram идёт через мост.
  await expect(page.getByText("Claude и Telegram на паузе работать не будут")).toBeVisible();
  await page.getByRole("menuitem", { name: "На 15 минут" }).click();
  const plus = page.getByRole("button", { name: "+15 мин - продлить паузу" });
  await expect(plus).toBeVisible({ timeout: 5000 });
  await expect(plus).toHaveText("+15 мин");
});

// ── 3. Проверка по шагам ────────────────────────────────────────────

test("3.1 VPN включён, всё работает: не причина, всё в порядке", async ({ page }) => {
  await runChecks(page, "vpn=wg&bypass=ok");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "ok");
  await expect(step(page, "vpn")).toContainText("сейчас не мешает");
  await expect(dialog(page).getByRole("status")).toContainText("Всё в порядке");
});

test("3.1 VPN не пускает мост: причина - VPN", async ({ page }) => {
  await runChecks(page, "vpn=wg&bypass=blocked");
  await expect(step(page, "proxy")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await expect(dialog(page).getByRole("status")).toContainText("Нашёл причину: VPN мешает мосту");
});

test("3.2 прокси в России: «Добавить прокси» открывает форму добавления", async ({ page }) => {
  await runChecks(page, "ru");
  await expect(dialog(page)).toContainText("Добавьте прокси в другой стране и сделайте его основным");
  await dialog(page).getByRole("button", { name: "Добавить прокси" }).click();
  await expect(page.getByText("Новый прокси")).toBeVisible();
});

test("3.3 прокси не отвечает: сказано, что делать", async ({ page }) => {
  await runChecks(page, "down=all");
  await expect(dialog(page)).toContainText("выключен, сменил адрес или закончилась оплата");
  await expect(dialog(page).getByRole("status")).toContainText("Нашёл причину: прокси не отвечает");
});

test("3.6 пауза: у пропущенных «мост на паузе»", async ({ page }) => {
  await runChecks(page, "paused=15");
  await expect(step(page, "proxy")).toContainText("Пропущено: мост на паузе");
});

test("3.7 несколько проблем: итог с «и ещё», любую можно раскрыть", async ({ page }) => {
  await runChecks(page, "vpn=sota&claudeblock");
  await expect(step(page, "reach")).toHaveAttribute("data-state", "bad");
  await expect(step(page, "vpn")).toHaveAttribute("data-state", "bad");
  await expect(dialog(page).getByRole("status")).toContainText("и ещё 1 проблема");
  const head = step(page, "vpn").getByRole("button", { expanded: false });
  await head.click();
  await expect(step(page, "vpn").getByRole("button", { expanded: true })).toBeVisible();
  await expect(step(page, "vpn")).toContainText("время от времени стирает");
});

test("3.8 пока идёт проверка, в итоге «Шаг N из 7»", async ({ page }) => {
  await open(page);
  await page.getByRole("button", { name: "Claude не работает?" }).click();
  await expect(dialog(page).getByRole("status")).toContainText(/Шаг \d из 7/);
});

test("3.10 сайт Claude отказал: по-человечески, без кода", async ({ page }) => {
  await runChecks(page, "claudeblock");
  await expect(dialog(page)).toContainText("Сайт Claude не пускает с этого прокси");
  await expect(dialog(page)).not.toContainText("403");
});

test("3.11 в «Настройках» кнопка называется как окно", async ({ page }) => {
  await open(page);
  await page.getByRole("tab", { name: "Настройки" }).click();
  await page.getByRole("button", { name: "Проверка по шагам" }).click();
  await expect(dialog(page)).toBeVisible();
});

// ── 4. Куда пойдёт адрес ────────────────────────────────────────────

async function openSites(page: Page, query = "") {
  const errors = await open(page, query);
  await page.getByRole("tab", { name: "Сайты" }).click();
  await expect(page.getByRole("heading", { name: "Сайты" })).toBeVisible();
  return errors;
}
const field = (page: Page) => page.getByRole("textbox", { name: "Куда пойдёт адрес" });
const answer = (page: Page) => page.getByTestId("site-route-answer");

test("4.1 запасной расчёт: claude.ai - через прокси, AI-сервис", async ({ page }) => {
  await openSites(page, "routefail");
  await field(page).fill("claude.ai");
  await expect(answer(page)).toContainText("Через прокси");
  await expect(answer(page)).toContainText("AI-сервисы всегда идут через прокси");
  await expect(answer(page)).not.toContainText("нет в списке");
});

test("4.3 сайты выключены: коротко, без повтора плашки", async ({ page }) => {
  await openSites(page, "sitesdead");
  await field(page).fill("claude.ai");
  await expect(answer(page)).toContainText("Пока напрямую");
  await expect(answer(page)).toContainText("сайты выключены - см. выше");
});

test("4.6 «Включить Discord» с именем группы", async ({ page }) => {
  await openSites(page);
  await field(page).fill("discord.com");
  await expect(answer(page).getByRole("button", { name: "Включить Discord" })).toBeVisible();
});

test("4.7 адрес домашней сети - напрямую; публичный IP разбирается как адрес", async ({ page }) => {
  await openSites(page);
  await field(page).fill("192.168.1.10");
  await expect(answer(page)).toContainText("адреса домашней сети всегда идут напрямую");
  await field(page).fill("localhost:3000");
  await expect(answer(page)).toContainText("адреса домашней сети всегда идут напрямую");
  await field(page).fill("8.8.8.8");
  await expect(answer(page)).not.toContainText("домашней сети");
  await expect(answer(page)).not.toContainText("Не похоже на адрес");
});

// ── 5. Перенос ──────────────────────────────────────────────────────

async function openTransfer(page: Page, query = "", size = { width: 760, height: 600 }) {
  const errors = await open(page, query, size);
  await page.getByRole("tab", { name: "Настройки" }).click();
  await expect(page.getByRole("button", { name: "Загрузить из файла" })).toBeVisible();
  return errors;
}

test("5.1 «Заменить всё» на 640x480: полоса подтверждения доходит до видимой области", async ({ page }) => {
  await openTransfer(page, "", { width: 640, height: 480 });
  await page.getByRole("button", { name: "Загрузить из файла" }).click();
  await page.getByRole("radio", { name: /Заменить всё/ }).click();
  await page.getByRole("button", { name: "Заменить всё", exact: true }).click();
  const strip = page.getByRole("group", { name: "Подтверждение" });
  await expect(strip).toBeVisible();
  await expect(strip.getByRole("button", { name: "Заменить", exact: true })).toBeInViewport({ timeout: 4000 });
});

test("5.2 после замены: копия, «Показать копию», как вернуть", async ({ page }) => {
  await openTransfer(page);
  await page.getByRole("button", { name: "Загрузить из файла" }).click();
  await page.getByRole("radio", { name: /Заменить всё/ }).click();
  await page.getByRole("button", { name: "Заменить всё", exact: true }).click();
  await page.getByRole("group", { name: "Подтверждение" }).getByRole("button", { name: "Заменить", exact: true }).click();
  await expect(page.getByText("Прежние настройки сохранены в копию")).toBeVisible();
  await expect(page.getByText("Чтобы вернуть, загрузите копию с заменой")).toBeVisible();
  await page.getByRole("button", { name: "Показать копию" }).click();
  const revealed = await page.evaluate(() => (window as unknown as { __revealed: string[] }).__revealed);
  expect(revealed[0]).toContain("before-import");
});

test("5.8 файл от новой версии: рядом кнопка «К обновлению»", async ({ page }) => {
  await openTransfer(page, "importnewer");
  await page.getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(page.getByRole("button", { name: "К обновлению" })).toBeVisible();
});

test("5.9 после «Сохранено» напоминание про пароли", async ({ page }) => {
  await openTransfer(page);
  await page.getByRole("button", { name: "Сохранить в файл" }).click();
  await page.getByRole("button", { name: "Сохранить…" }).click();
  await expect(page.getByText("В файле пароли прокси - храните его как пароль")).toBeVisible();
});

test("SOTA VPN: одна причина без «ещё», пояснение не повторяет подпись", async ({ page }) => {
  await runChecks(page, "vpn=sota");
  const s = dialog(page).getByRole("status");
  await expect(s).toContainText("Нашёл причину: SOTA VPN стирает настройки");
  await expect(s).not.toContainText("ещё");
  await step(page, "apps").getByRole("button", { expanded: false }).click();
  await expect(step(page, "apps")).not.toContainText("Claude Code не подключён:");
});

// ── 6. «Прокси»: сбой чтения пула ───────────────────────────────────

test("6.1 сбой чтения пула - ошибка и «Повторить», а не «Прокси ещё не добавлены»", async ({ page }) => {
  const errors = await open(page, "poolfail");
  await page.getByRole("tab", { name: "Прокси" }).click();
  const alert = page.getByRole("alert").filter({ hasText: "Не удалось прочитать список прокси" });
  await expect(alert).toBeVisible();
  await expect(page.getByText("Прокси ещё не добавлены.")).toHaveCount(0);
  // Чтение снова работает - «Повторить» показывает пул.
  await page.evaluate(() => ((window as unknown as { __poolFailOff: boolean }).__poolFailOff = true));
  await alert.getByRole("button", { name: "Повторить" }).click();
  await expect(page.getByText("Claude main").first()).toBeVisible();
  await expect(alert).toHaveCount(0);
  expect(errors).toEqual([]);
});
