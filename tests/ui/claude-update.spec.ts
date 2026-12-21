import { expect, test, type Page } from "@playwright/test";

/*
  «Обновить Claude» в окне Claude Desktop (только macOS): встроенный обновлятор
  Claude на Маке идёт мимо прокси, и защита от утечек его сбрасывает. Clod
  Helper качает новую версию через мост и ставит сам, но не закрывает Claude
  посреди работы: пока идёт загрузка, смотрит на сессии и чат.
  Мок: по умолчанию Claude открыт и тихо, ?claudebusy - идёт работа,
  ?claudeclosed - закрыт, ?claudebecamebusy - работа началась к концу отсчёта.
*/

type W = Window & { __claudeApplied?: string[]; __claudeWaitHold?: boolean };

async function openClaude(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto(`/mock.html?still${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Приложения" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Приложения" })).toBeVisible({ timeout: 15_000 });
  await page.getByText("Claude Desktop", { exact: true }).first().hover();
  await page.getByRole("button", { name: "Настройки - Claude Desktop" }).click();
  return { errors, section: page.getByRole("dialog").getByTestId("claude-update") };
}

const applied = (page: Page) => page.evaluate(() => (window as unknown as W).__claudeApplied ?? []);

test("тихо: отсчёт 10 секунд, потом закрыть, поставить и открыть", async ({ page }) => {
  const { errors, section } = await openClaude(page, "");
  await expect(section.getByText("Есть новая версия")).toBeVisible();
  await expect(section.getByText("19.28495.1, у вас 4.16336.0")).toBeVisible();
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText(/Скачиваю обновление|Проверяю подпись Anthropic/).first()).toBeVisible();
  const countdown = section.getByRole("status");
  await expect(countdown).toHaveText(/Закрою Claude через \d+ с/);
  await expect(section.getByText("Сейчас в нём тихо. Поставлю 19.28495.1 и открою снова")).toBeVisible();
  await section.screenshot({ path: "test-results/claude-update-countdown.png" });
  // До конца отсчёта Claude не тронут.
  expect(await applied(page)).toEqual([]);
  await expect(section.getByText("19.28495.1, открыт через прокси")).toBeVisible({ timeout: 15_000 });
  // Закрыть - только если всё ещё тихо.
  expect(await applied(page)).toEqual(["if_quiet"]);
  expect(errors).toEqual([]);
});

test("тихо, но «Отмена»: Claude не закрывается, обновление ждёт решения", async ({ page }) => {
  const { section } = await openClaude(page, "");
  await section.getByRole("button", { name: "Обновить" }).click();
  await section.getByRole("button", { name: "Отмена" }).click();
  await expect(section.getByText("Обновление скачано и проверено")).toBeVisible();
  await expect(section.getByText("Версия 19.28495.1")).toBeVisible();
  await page.waitForTimeout(11_000);
  expect(await applied(page)).toEqual([]);
  await expect(section.getByRole("button", { name: "Обновить сейчас" })).toBeVisible();
  await expect(section.getByRole("button", { name: "Подождать" })).toBeVisible();
});

test("идёт работа: вопрос, «Обновить сейчас» закрывает только после согласия", async ({ page }) => {
  const { errors, section } = await openClaude(page, "&claudebusy");
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByRole("status")).toHaveText("В Claude идёт работа");
  await expect(
    section.getByText("Работает 1 сессия Claude Code, идёт ответ в чате. Если обновить сейчас, работа прервётся, переписка сохранится"),
  ).toBeVisible();
  await section.screenshot({ path: "test-results/claude-update-ask.png" });
  await page.waitForTimeout(1_500);
  expect(await applied(page)).toEqual([]);
  await section.getByRole("button", { name: "Обновить сейчас" }).click();
  await expect(section.getByText("19.28495.1, открыт через прокси")).toBeVisible();
  expect(await applied(page)).toEqual(["now"]);
  expect(errors).toEqual([]);
});

test("идёт работа: «Подождать» ставит, когда станет тихо; ожидание можно отменить", async ({ page }) => {
  const { section } = await openClaude(page, "&claudebusy");
  await section.getByRole("button", { name: "Обновить" }).click();
  await section.getByRole("button", { name: "Подождать" }).click();
  await expect(section.getByText(/Поставлю, когда в Claude станет тихо/)).toBeVisible();
  await expect(section.getByText("19.28495.1, открыт через прокси")).toBeVisible();
  expect(await applied(page)).toEqual(["wait"]);

  // Отмена ожидания.
  const second = await openClaude(page, "&claudebusy");
  await page.evaluate(() => ((window as unknown as W).__claudeWaitHold = true));
  await second.section.getByRole("button", { name: "Обновить" }).click();
  await second.section.getByRole("button", { name: "Подождать" }).click();
  await second.section.getByRole("button", { name: "Отменить" }).click();
  await expect(second.section.getByText("Обновление скачано и проверено")).toBeVisible();
  await page.waitForTimeout(800);
  expect(await applied(page)).toEqual([]);
  await expect(second.section.getByText("Ожидание отменено")).toHaveCount(0);
});

test("работа началась к концу отсчёта: не ставим, предлагаем выбор", async ({ page }) => {
  const { section } = await openClaude(page, "&claudebecamebusy");
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText("В Claude началась работа - обновление не ставлю, чтобы её не прервать")).toBeVisible({
    timeout: 15_000,
  });
  await expect(section.getByRole("button", { name: "Подождать" })).toBeVisible();
  expect(await applied(page)).toEqual(["if_quiet"]);
});

test("Claude закрыт: ставим сразу и сами не открываем", async ({ page }) => {
  const { section } = await openClaude(page, "&claudeclosed");
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText("Claude обновлён", { exact: true })).toBeVisible();
  await expect(section.getByText("19.28495.1", { exact: true })).toBeVisible();
  expect(await applied(page)).toEqual(["closed"]);
});

test("уже последняя версия - кнопки нет, версия мелко под строкой", async ({ page }) => {
  const { errors, section } = await openClaude(page, "&claudeupdated");
  await expect(section.getByText("Последняя версия", { exact: true })).toBeVisible();
  await expect(section.getByText("19.28495.1", { exact: true })).toBeVisible();
  await expect(section.getByRole("button")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("подпись не прошла - причина видна, Claude не тронут", async ({ page }) => {
  const { section } = await openClaude(page, "&claudeupdatefail");
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText("Обновление не прошло проверку")).toBeVisible();
  await expect(section.getByText("Подписан не Anthropic. Ничего не ставлю, Claude не тронут")).toBeVisible();
  // Сорвался этап «Подпись», «Скачать» пройден.
  await expect(section.getByRole("listitem").nth(1)).toHaveAttribute("aria-current", "step");
  await expect(section.getByRole("button", { name: "Повторить" })).toBeEnabled();
  expect(await applied(page)).toEqual([]);
});

test("windows: скачивания с проверкой подписи нет - только своя строка про Store", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&platform=win");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Приложения" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Приложения" })).toBeVisible({ timeout: 15_000 });
  await page.getByText("Claude Desktop", { exact: true }).first().hover();
  await page.getByRole("button", { name: "Настройки - Claude Desktop" }).click();
  await expect(page.getByRole("dialog").getByText("Claude Code в терминале и VS Code")).toBeVisible();
  const section = page.getByTestId("claude-update");
  await expect(section).toHaveCount(1);
  await expect(section.getByText(/скачает новую версию через мост/)).toHaveCount(0);
});

/* ───────── Windows и Ubuntu: то же место, без своей установки ───────── */

test("Windows, Claude из Store: обновляет Store - кнопка открывает его обновления", async ({ page }) => {
  const { errors, section } = await openClaude(page, "&platform=win");
  await expect(section.getByText("Обновляет Microsoft Store")).toBeVisible();
  await section.getByRole("button", { name: "Открыть Store" }).click();
  expect(await page.evaluate(() => (window as unknown as { __claudeStore?: string[] }).__claudeStore)).toEqual(["store"]);
  await section.screenshot({ path: "test-results/claude-update-win-store.png" });
  expect(errors).toEqual([]);
});

test("Windows, установщик с сайта: обновления мимо прокси - предлагаем версию из Store", async ({ page }) => {
  const { errors, section } = await openClaude(page, "&platform=win&cupd=installer");
  await expect(section.getByText("Обновления до Claude не доходят")).toBeVisible();
  await section.getByRole("button", { name: "Найти в Store" }).click();
  expect(await page.evaluate(() => (window as unknown as { __claudeStore?: string[] }).__claudeStore)).toEqual(["installer"]);
  expect(errors).toEqual([]);
});

test("Ubuntu: обновление через мост, итог с версией; отказ от пароля - понятная строка", async ({ page }) => {
  const { errors, section } = await openClaude(page, "&platform=linux");
  await expect(section.getByText("Обновление через мост")).toBeVisible();
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText("Claude обновлён")).toBeVisible();
  await expect(section.getByText("0.14.10")).toBeVisible();
  await section.screenshot({ path: "test-results/claude-update-linux.png" });
  expect(errors).toEqual([]);
  const fail = await openClaude(page, "&platform=linux&cupd=aptfail");
  await fail.section.getByRole("button", { name: "Обновить" }).click();
  await expect(fail.section.getByText("Обновление отменено")).toBeVisible();
  await expect(fail.section.getByText("Пароль не введён")).toBeVisible();
  await expect(fail.section.getByRole("button", { name: "Повторить" })).toBeVisible();
});

/* ───────── macOS: ошибки и вид A+B ───────── */

test("мост не отвечает при проверке: понятная строка и «Повторить»", async ({ page }) => {
  const { errors, section } = await openClaude(page, "&claudecheckfail");
  await expect(section.getByText("Не удалось проверить обновления")).toBeVisible();
  await expect(section.getByText(/Мост Claude не отвечает/)).toBeVisible();
  await expect(section.getByRole("button", { name: "Повторить" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("скачивание: этапы и полоска с мегабайтами; обрыв загрузки - сорвался этап «Скачать»", async ({ page }) => {
  const { section } = await openClaude(page, "&claudehold=download");
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText("Скачиваю обновление")).toBeVisible();
  await expect(section.getByText("213 из 427 МБ")).toBeVisible();
  await expect(section.getByRole("list", { name: "Этапы обновления" })).toBeVisible();
  await section.screenshot({ path: "test-results/claude-update-download.png" });

  const fail = await openClaude(page, "&claudedlfail");
  await fail.section.getByRole("button", { name: "Обновить" }).click();
  await expect(fail.section.getByText("Обновление не скачалось")).toBeVisible();
  await expect(fail.section.getByRole("listitem").first()).toHaveAttribute("aria-current", "step");
});

test("готово - этапы сворачиваются в одну строку; не открылся - видно", async ({ page }) => {
  const { section } = await openClaude(page, "&claudeclosed");
  await section.getByRole("button", { name: "Обновить" }).click();
  await expect(section.getByText("Claude обновлён", { exact: true })).toBeVisible();
  await expect(section.getByRole("list", { name: "Этапы обновления" })).toHaveCount(0);

  const bad = await openClaude(page, "&claudelaunchfail");
  await bad.section.getByRole("button", { name: "Обновить" }).click();
  await expect(bad.section.getByText("Claude обновлён, но не открылся")).toBeVisible({ timeout: 15_000 });
});
