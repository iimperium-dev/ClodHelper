import { expect, test, type Page } from "@playwright/test";

/*
  «Настройки» - «Отключить Clod Helper и вернуть как было»: подтверждение,
  итог по каждой части, что дальше, полоса «Clod Helper отключён» сверху и
  «Включить снова» через мастер. Стенд: ?restorecancel, ?restorefail,
  ?restorepartial, ?off; window.__restoreRuns - вызовы restore_run.
*/

type Win = { __restoreRuns?: number };

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  return errors;
}

async function openSettings(page: Page, query = "", platform = "&platform=win") {
  await page.setViewportSize({ width: 760, height: 640 });
  await page.goto(`/mock.html?still${platform}${query}`);
  await page.getByRole("tab", { name: "Настройки" }).click({ timeout: 20_000 });
  await expect(card(page)).toBeVisible();
}

const card = (page: Page) => page.getByRole("region", { name: "Вернуть как было" });
const banner = (page: Page) => page.getByRole("region", { name: "Clod Helper отключён" });
const strip = (page: Page) => card(page).getByRole("group", { name: "Подтверждение" });
const runs = (page: Page) => page.evaluate(() => (window as unknown as Win).__restoreRuns ?? 0);

async function confirmRestore(page: Page) {
  await card(page).getByRole("button", { name: "Отключить" }).click();
  await expect(strip(page)).toBeVisible();
  await strip(page).getByRole("button", { name: "Отключить" }).click();
}

test("отключить: подтверждение, итог по частям, что дальше и полоса сверху", async ({ page }) => {
  const errors = collectErrors(page);
  await openSettings(page);
  await expect(card(page).getByText("Снимет всё, что программа меняла в системе")).toBeVisible();
  await expect(banner(page)).toHaveCount(0);

  // Сначала - вопрос; «Отмена» ничего не запускает.
  await card(page).getByRole("button", { name: "Отключить" }).click();
  await expect(strip(page).getByText("Отключить Clod Helper и вернуть как было?")).toBeVisible();
  await expect(strip(page).getByText("Windows может спросить разрешение администратора")).toBeVisible();
  await strip(page).getByRole("button", { name: "Отмена" }).click();
  await expect(strip(page)).toHaveCount(0);
  expect(await runs(page)).toBe(0);

  await confirmRestore(page);
  const result = card(page).getByRole("status");
  await expect(result.getByText("Clod Helper отключён", { exact: true })).toBeVisible();
  expect(await runs(page)).toBe(1);

  const rows = result.getByRole("list", { name: "Что сделано" }).getByRole("listitem");
  await expect(rows).toHaveCount(7);
  await expect(rows.filter({ hasText: "Прокси в Claude Desktop" })).toContainText("снято");
  await expect(rows.filter({ hasText: "Защита от утечек" })).toContainText("снято");
  await expect(rows.filter({ hasText: /^Мост/ })).toContainText("остановлен");
  await expect(rows.filter({ hasText: "Автозапуск моста" })).toContainText("снято");

  await expect(result.getByText("Что дальше")).toBeVisible();
  await expect(result.getByText("Перезапустите Claude Desktop: до перезапуска он держит прежнюю настройку")).toBeVisible();
  await expect(result.getByText("Откройте заново терминал и редактор кода")).toBeVisible();
  await expect(result.getByText("Перезапустите браузеры")).toBeVisible();
  await expect(result.getByText(/В Telegram выключите прокси/)).toBeVisible();
  await expect(result.getByText(/Программу можно удалить обычным способом/)).toBeVisible();
  await expect(result.getByRole("button", { name: "Повторить" })).toHaveCount(0);

  // Сверху окна - спокойная полоса с возвратом.
  await expect(banner(page).getByText("Clod Helper отключён и ничего не меняет в системе")).toBeVisible();
  await expect(banner(page).getByRole("button", { name: "Включить снова" })).toBeVisible();

  // Итог живёт и после ухода на другую вкладку.
  await page.getByRole("tab", { name: "Обзор" }).click();
  await page.getByRole("tab", { name: "Настройки" }).click();
  await expect(card(page).getByRole("status").getByText("Clod Helper отключён", { exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

test("отказ в окне разрешения: честно сказано, что политика и защита остались", async ({ page }) => {
  const errors = collectErrors(page);
  await openSettings(page, "&restorecancel");
  await confirmRestore(page);
  const result = card(page).getByRole("status");
  await expect(result.getByText("Разрешение не дано, ничего не снято")).toBeVisible();
  await expect(
    result.getByText("Осталось как было: прокси в Claude Desktop, защита от утечек. Мост работает дальше, иначе эти приложения остались бы без сети"),
  ).toBeVisible();
  await expect(result.getByText("Что дальше")).toHaveCount(0);
  await expect(banner(page)).toHaveCount(0);

  // «Попробовать снова» - сразу команда (окно разрешения и есть подтверждение).
  await result.getByRole("button", { name: "Попробовать снова" }).click();
  await expect.poll(() => runs(page)).toBe(2);
  expect(errors).toEqual([]);
});

test("не снялось то, что требует прав: причина, остальное оставлено", async ({ page }) => {
  await openSettings(page, "&restorefail");
  await confirmRestore(page);
  const result = card(page).getByRole("status");
  await expect(result.getByText("Не всё снялось, отключение остановлено")).toBeVisible();
  await expect(result.getByText(/Мост работает дальше/)).toBeVisible();
  const rows = result.getByRole("list", { name: "Что сделано" }).getByRole("listitem");
  await expect(rows.filter({ hasText: "Прокси в Claude Desktop" })).toContainText("снято");
  await expect(rows.filter({ hasText: "Защита от утечек" })).toContainText("не вышло");
  await expect(rows.filter({ hasText: "Защита от утечек" })).toContainText("Не удалось снять правила брандмауэра.");
  await expect(rows.filter({ hasText: /^Мост/ })).toContainText("оставлено");
  await expect(banner(page)).toHaveCount(0);
});

test("отключено, но не всё: причина и «Повторить»", async ({ page }) => {
  await openSettings(page, "&restorepartial");
  await confirmRestore(page);
  const result = card(page).getByRole("status");
  await expect(result.getByText("Clod Helper отключён, но не всё снято")).toBeVisible();
  const env = result.getByRole("listitem").filter({ hasText: "Прокси для терминала и VS Code" });
  await expect(env).toContainText("не вышло");
  await expect(env).toContainText("Нет доступа к переменным среды");
  // Переменные не сняты - совет открыть терминал заново не нужен.
  await expect(result.getByText("Откройте заново терминал и редактор кода")).toHaveCount(0);
  await expect(banner(page)).toBeVisible();

  await result.getByRole("button", { name: "Повторить" }).click();
  await expect(card(page).getByRole("status").getByText("В системе ничего не было включено")).toBeVisible();
  expect(await runs(page)).toBe(2);
});

test("уже отключена: полоса и «Включить снова» ведут в мастер с прежним прокси", async ({ page }) => {
  const errors = collectErrors(page);
  await openSettings(page, "&off");
  await expect(banner(page)).toBeVisible();
  await expect(card(page).getByText(/^Clod Helper отключён с \d+ \S+$/)).toBeVisible();
  await expect(card(page).getByText(/Программу можно удалить обычным способом/)).toBeVisible();

  await banner(page).getByRole("button", { name: "Включить снова" }).click();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  const input = page.getByLabel("Строка прокси");
  await expect(input).toHaveValue("http://u:p@185.68.187.138:8000");
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.getByRole("heading", { name: "Всё работает" })).toBeVisible({ timeout: 10_000 });
  await page.getByRole("button", { name: "Открыть Clod Helper" }).click();

  // Установка запустила мост - отметка снята, полосы нет.
  await expect(page.getByRole("tab", { name: "Обзор" })).toHaveAttribute("aria-selected", "true");
  await expect(banner(page)).toHaveCount(0);
  await page.getByRole("tab", { name: "Настройки" }).click();
  await expect(card(page).getByRole("button", { name: "Отключить" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("запуск моста снимает отметку; на Mac - про пароль", async ({ page }) => {
  await openSettings(page, "&off", "");
  await expect(banner(page)).toBeVisible();
  await page.evaluate(() =>
    (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string) => Promise<unknown> } }).__TAURI_INTERNALS__.invoke("shim_start"),
  );
  await expect(banner(page)).toHaveCount(0);
  await card(page).getByRole("button", { name: "Отключить" }).click();
  await expect(strip(page).getByText("macOS может спросить пароль")).toBeVisible();
});
