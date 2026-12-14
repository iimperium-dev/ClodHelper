import { expect, test, type Locator, type Page } from "@playwright/test";

/*
  «Настройки» - «Отключить Clod Helper и вернуть как было»: подтверждение,
  итог по каждой части, что дальше, полоса «Clod Helper отключён» сверху и
  «Включить снова» через мастер. Стенд: ?restorecancel, ?restorefail,
  ?restorepartial, ?restoreleft, ?off, ?offleft; window.__restoreRuns - вызовы
  restore_run.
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
/** Строка итога по точному названию части. */
const row = (result: Locator, label: string) =>
  result.getByRole("list", { name: "Что сделано" }).getByRole("listitem").filter({ has: result.page().getByText(label, { exact: true }) });

async function confirmRestore(page: Page) {
  await card(page).getByRole("button", { name: "Отключить" }).click();
  await expect(strip(page)).toBeVisible();
  await strip(page).getByRole("button", { name: "Отключить" }).click();
}

test("отключить: подтверждение, итог по частям, что дальше и полоса сверху", async ({ page }) => {
  const errors = collectErrors(page);
  await openSettings(page);
  await expect(card(page).getByText(/Снимет настройки прокси и защиту, которые программа ставила в систему/)).toBeVisible();
  await expect(banner(page)).toHaveCount(0);

  // Сначала - вопрос; «Отмена» ничего не запускает.
  await card(page).getByRole("button", { name: "Отключить" }).click();
  await expect(strip(page).getByText("Отключить Clod Helper?")).toBeVisible();
  await expect(strip(page).getByText("Windows может спросить разрешение администратора")).toBeVisible();
  await strip(page).getByRole("button", { name: "Отмена" }).click();
  await expect(strip(page)).toHaveCount(0);
  expect(await runs(page)).toBe(0);

  await confirmRestore(page);
  const result = card(page).getByRole("status");
  await expect(result.getByText("Clod Helper отключён", { exact: true })).toBeVisible();
  expect(await runs(page)).toBe(1);

  await expect(result.getByRole("list", { name: "Что сделано" }).getByRole("listitem")).toHaveCount(7);
  await expect(row(result, "Прокси в Claude Desktop")).toContainText("снято");
  await expect(row(result, "Защита от утечек")).toContainText("снято");
  await expect(row(result, "Мост")).toContainText("остановлен");
  await expect(row(result, "Мост запускается сам")).toContainText("снято");
  await expect(row(result, "Открывать при входе")).toContainText("снято");

  await expect(result.getByText("Что дальше")).toBeVisible();
  await expect(result.getByText("Перезапустите Claude Desktop: до перезапуска он держит прежнюю настройку")).toBeVisible();
  await expect(result.getByText("Откройте заново терминал и редактор кода")).toBeVisible();
  await expect(result.getByText("Перезапустите браузеры")).toBeVisible();
  await expect(result.getByText(/В Telegram выключите прокси/)).toBeVisible();
  await expect(result.getByText("Ярлыки с «(proxy)» в названии без программы не работают, их можно удалить")).toBeVisible();
  await expect(result.getByText("Программу можно удалить обычным способом")).toBeVisible();
  // Мастер возвращает не всё - сказано честно. Браузер он сам не включает, а спрашивает на «Готово».
  await expect(result.getByText("«Включить снова» откроет мастер: он вернёт мост, терминал и Claude Desktop")).toBeVisible();
  await expect(
    result.getByText("Сайты в браузере мастер сам не включает: если всё заработает, в конце спросит, и «Включить» вернёт режим, выбранный в «Сайтах». Иначе включите их там же"),
  ).toBeVisible();
  await expect(result.getByText("Открытие при входе мастер не включает: оно в «Настройках»")).toBeVisible();
  // Политик браузеров не было - и про «Всегда через мост» ни слова.
  await expect(result.getByText(/Всегда через мост/)).toHaveCount(0);
  await expect(result.getByText(/Мастер не включает сайты/)).toHaveCount(0);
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

test("сняты политики браузеров: про «Всегда через мост» - с «если» (режим «только в выбранных» вернёт «Включить»)", async ({ page }) => {
  await openSettings(page, "&restorebrowsers");
  await confirmRestore(page);
  const result = card(page).getByRole("status");
  await expect(row(result, "Прокси в настройках браузеров")).toContainText("снято");
  await expect(result.getByText("Если у браузеров было «Всегда через мост», включите его снова в «Приложениях»")).toBeVisible();
  await expect(result.getByText(/мастер не возвращает/)).toHaveCount(0);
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
  await expect(result.getByText("Мост работает дальше, иначе приложения с прокси остались бы без сети")).toBeVisible();
  await expect(row(result, "Прокси в Claude Desktop")).toContainText("снято");
  await expect(row(result, "Защита от утечек")).toContainText("не вышло");
  await expect(row(result, "Защита от утечек")).toContainText("Не удалось снять правила брандмауэра.");
  await expect(row(result, "Мост")).toContainText("оставлено");
  await expect(banner(page)).toHaveCount(0);
});

test("переменные прокси не снялись: мост оставлен ради терминала, программа не отключена", async ({ page }) => {
  await openSettings(page, "&restorepartial");
  await confirmRestore(page);
  const result = card(page).getByRole("status");
  await expect(result.getByText("Не всё снялось, отключение остановлено")).toBeVisible();
  await expect(result.getByText("Мост работает дальше, иначе терминал и редактор кода остались бы без сети")).toBeVisible();
  const env = row(result, "Прокси для терминала и VS Code");
  await expect(env).toContainText("не вышло");
  await expect(env).toContainText("Нет доступа к переменным среды");
  await expect(row(result, "Сайты во всех браузерах")).toContainText("снято");
  await expect(row(result, "Мост")).toContainText("оставлено");
  await expect(row(result, "Мост запускается сам")).toContainText("оставлено");
  await expect(row(result, "Открывать при входе")).toContainText("оставлено");
  await expect(result.getByText("Что дальше")).toHaveCount(0);
  await expect(banner(page)).toHaveCount(0);
  await expect(result.getByRole("button", { name: "Попробовать снова" })).toBeVisible();
});

test("отключено, но задача осталась: причина, полоса «не всё снято» и «Повторить»", async ({ page }) => {
  const errors = collectErrors(page);
  await openSettings(page, "&restoreleft");
  await confirmRestore(page);
  const result = card(page).getByRole("status");
  await expect(result.getByText("Clod Helper отключён, но не всё снято")).toBeVisible();
  const task = row(result, "Мост запускается сам");
  await expect(task).toContainText("не вышло");
  await expect(task).toContainText("Не получилось подтвердить: настройка осталась");
  // Пока что-то осталось, не советуем удалять программу.
  await expect(result.getByText("Программу можно удалить обычным способом")).toHaveCount(0);
  await expect(banner(page).getByText("Clod Helper отключён, но не всё снято")).toBeVisible();
  await expect(banner(page).getByRole("button", { name: "Подробнее" })).toBeVisible();

  // Повтор снимает только то, что осталось.
  await result.getByRole("button", { name: "Повторить" }).click();
  const again = card(page).getByRole("status");
  await expect(again.getByText("Clod Helper отключён", { exact: true })).toBeVisible();
  await expect(again.getByRole("list", { name: "Что сделано" }).getByRole("listitem")).toHaveCount(1);
  await expect(row(again, "Мост запускается сам")).toContainText("снято");
  await expect(banner(page).getByText("Clod Helper отключён и ничего не меняет в системе")).toBeVisible();
  expect(await runs(page)).toBe(2);
  expect(errors).toEqual([]);
});

test("уже отключена, но не всё: «Подробнее» ведёт к разделу, «Снять остатки»", async ({ page }) => {
  const errors = collectErrors(page);
  await page.setViewportSize({ width: 760, height: 640 });
  await page.goto("/mock.html?still&platform=win&offleft");
  await expect(banner(page).getByText("Clod Helper отключён, но не всё снято")).toBeVisible({ timeout: 20_000 });
  await banner(page).getByRole("button", { name: "Подробнее" }).click();
  await expect(page.getByRole("tab", { name: "Настройки" })).toHaveAttribute("aria-selected", "true");
  await expect(card(page)).toBeInViewport();
  await expect(card(page).getByText(/^Clod Helper отключён с \d+ \S+, но не всё снято$/)).toBeVisible();
  await expect(card(page).getByText("Осталось: мост запускается сам")).toBeVisible();
  await expect(card(page).getByText("Программу можно удалить обычным способом")).toHaveCount(0);

  await card(page).getByRole("button", { name: "Снять остатки" }).click();
  const result = card(page).getByRole("status");
  await expect(result.getByText("Clod Helper отключён", { exact: true })).toBeVisible();
  await expect(banner(page).getByText("Clod Helper отключён и ничего не меняет в системе")).toBeVisible();
  expect(await runs(page)).toBe(1);
  expect(errors).toEqual([]);
});

test("уже отключена: полоса и «Включить снова» ведут в мастер с прежним прокси", async ({ page }) => {
  const errors = collectErrors(page);
  await openSettings(page, "&off");
  await expect(banner(page)).toBeVisible();
  await expect(card(page).getByText(/^Clod Helper отключён с \d+ \S+$/)).toBeVisible();
  await expect(card(page).getByText("Ничего не меняет в системе, мост не запускается")).toBeVisible();
  await expect(card(page).getByText("Программу можно удалить обычным способом")).toBeVisible();
  await expect(card(page).getByText("Ярлыки с «(proxy)» в названии без программы не работают, их можно удалить")).toBeVisible();
  await expect(card(page).getByText("«Включить снова» откроет мастер: он вернёт мост, терминал и Claude Desktop")).toBeVisible();
  await expect(card(page).getByText(/Сайты в браузере мастер сам не включает: если всё заработает, в конце спросит/)).toBeVisible();
  await expect(card(page).getByText("Открытие при входе мастер не включает: оно в «Настройках»")).toBeVisible();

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

test("мастер из отключённой программы: «Сначала очистка» не говорит, что прокси нет", async ({ page }) => {
  await openSettings(page, "&off");
  await banner(page).getByRole("button", { name: "Включить снова" }).click();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  await page.getByRole("button", { name: /Сначала очистка/ }).click();
  await expect(banner(page).getByText("Clod Helper отключён и ничего не меняет в системе")).toBeVisible();
  await expect(page.getByText(/Прокси ещё не добавлен/)).toHaveCount(0);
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
