import { expect, test, type Page } from "@playwright/test";

/*
  «Настройки» - «Перенос на другой компьютер»: сохранить в файл (предупреждение про
  пароли, итог, «Показать в папке») и загрузить из файла (предпросмотр, способ,
  итог, результат на «Прокси» и «Сайтах»). Окна выбора файла на стенде подменены.
*/

type Win = {
  __exports?: { path: string; withSecrets: boolean }[];
  __imports?: { path: string; mode: string }[];
  __revealed?: string[];
  __dialogs?: number;
};

async function open(page: Page, query = "") {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize({ width: 760, height: 600 });
  await page.goto(`/mock.html?still&platform=win&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  await expect(page.getByRole("heading", { name: "Перенос на другой компьютер" })).toBeVisible();
  return errors;
}

const card = (page: Page) => page.getByRole("region", { name: "Перенос на другой компьютер" });
const sent = <K extends keyof Win>(page: Page, key: K) => page.evaluate((k) => (window as unknown as Win)[k], key);
const toggle = (page: Page) => card(page).getByRole("switch", { name: /Без паролей прокси/ });

test("сохранить: предупреждение про пароли, итог и «Показать в папке»", async ({ page }) => {
  const errors = await open(page);
  // В покое - только строка пояснения и две кнопки.
  await expect(card(page).getByText("Прокси, сайты и приложения - одним файлом")).toBeVisible();
  await expect(card(page).getByText("В файле будут логины и пароли прокси")).toHaveCount(0);

  await card(page).getByRole("button", { name: "Сохранить в файл" }).click();
  await expect(card(page).getByText("В файле будут логины и пароли прокси. Храните его как пароль и не отправляйте в чаты")).toBeVisible();
  await expect(toggle(page)).toHaveAttribute("aria-checked", "false");

  await card(page).getByRole("button", { name: "Сохранить…" }).click();
  await expect(card(page).getByText(/Сохранено: clod-helper-настройки-\d{4}-\d{2}-\d{2}\.clodhelper/)).toBeVisible();
  await expect(card(page).getByText("В файле будут логины и пароли прокси")).toHaveCount(0);
  const exports = await sent(page, "__exports");
  expect(exports).toHaveLength(1);
  expect(exports![0].withSecrets).toBe(true);

  await card(page).getByRole("button", { name: "Показать в папке" }).click();
  await expect.poll(async () => (await sent(page, "__revealed"))?.[0]).toMatch(/\.clodhelper$/);
  expect(errors).toEqual([]);
});

test("сохранить без паролей: в команду уходит withSecrets=false", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Сохранить в файл" }).click();
  await toggle(page).click();
  // С галочкой предупреждение про пароли другое и не янтарное.
  await expect(card(page).getByText("В файле будут логины и пароли прокси")).toHaveCount(0);
  await expect(card(page).getByText("Логины и пароли прокси придётся ввести заново").first()).toBeVisible();
  await card(page).getByRole("button", { name: "Сохранить…" }).click();
  await expect(card(page).getByText(/Сохранено:/)).toBeVisible();
  await expect(card(page).getByText(/без паролей прокси/)).toBeVisible();
  const exports = await sent(page, "__exports");
  expect(exports![0].withSecrets).toBe(false);
});

test("загрузить: предпросмотр с числами, итог и прокси из файла на странице «Прокси»", async ({ page }) => {
  const errors = await open(page);
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByText("В файле: 3 прокси, 4 сайта, 5 приложений")).toBeVisible();
  await expect(card(page).getByText(/Сохранён .* на компьютере DESKTOP-4K7M2/)).toBeVisible();
  await expect(card(page).getByRole("radio", { name: /Добавить к текущим/ })).toBeChecked();

  await card(page).getByRole("button", { name: "Загрузить", exact: true }).click();
  await expect(card(page).getByText("Готово: добавлено 2 прокси, 3 сайта")).toBeVisible();
  await expect(card(page).getByText(/пропущены: Cursor/)).toBeVisible();
  const imports = await sent(page, "__imports");
  expect(imports![0].mode).toBe("merge");

  await page.getByRole("tab", { name: "Прокси" }).click();
  await expect(page.getByText("Работа").first()).toBeVisible();
  await page.getByRole("tab", { name: "Сайты" }).click();
  await expect(page.getByText("Twitch").first()).toBeVisible();
  expect(errors).toEqual([]);
});

test("загрузить с заменой: способ уходит в команду", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByRole("button", { name: "Загрузить", exact: true })).toBeVisible();
  await card(page).getByRole("radio", { name: /Заменить всё/ }).click();
  // Замена удаляет текущее: подпись кнопки меняется, обратно на «Добавить» - снова «Загрузить».
  await expect(card(page).getByRole("button", { name: "Загрузить", exact: true })).toHaveCount(0);
  await card(page).getByRole("radio", { name: /Добавить к текущим/ }).click();
  await expect(card(page).getByRole("button", { name: "Загрузить", exact: true })).toBeVisible();
  await card(page).getByRole("radio", { name: /Заменить всё/ }).click();
  await card(page).getByRole("button", { name: "Заменить всё" }).click();
  // Без подтверждения ничего не уходит.
  const strip = card(page).getByRole("group", { name: "Подтверждение" });
  await expect(strip).toContainText("Заменить всё?");
  await expect(strip).toContainText("Перед заменой программа сохранит копию");
  expect(await sent(page, "__imports")).toBeUndefined();
  await strip.getByRole("button", { name: "Заменить", exact: true }).click();
  await expect(card(page).getByText(/Готово: загружено 3 прокси, 4 сайта/)).toBeVisible();
  const imports = await sent(page, "__imports");
  expect(imports![0].mode).toBe("replace");
  // «Прокси» после замены - новый пул.
  await page.getByRole("tab", { name: "Прокси" }).click();
  await expect(page.getByText("Работа").first()).toBeVisible();
});

test("замена: полосу можно отменить (Esc и «Отмена»), ничего не загружено", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await card(page).getByRole("radio", { name: /Заменить всё/ }).click();
  await card(page).getByRole("button", { name: "Заменить всё" }).click();
  const strip = card(page).getByRole("group", { name: "Подтверждение" });
  await expect(strip.getByRole("button", { name: "Отмена" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(strip).toHaveCount(0);
  // Esc снял только вопрос: предпросмотр остался.
  await expect(card(page).getByText(/В файле:/)).toBeVisible();
  await card(page).getByRole("button", { name: "Заменить всё" }).click();
  await strip.getByRole("button", { name: "Отмена" }).click();
  await expect(strip).toHaveCount(0);
  expect(await sent(page, "__imports")).toBeUndefined();
});

test("?importnosecrets: при замене отдельная строка про пароли", async ({ page }) => {
  await open(page, "importnosecrets");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByText(/В файле нет логинов и паролей прокси/)).toBeVisible();
  await card(page).getByRole("radio", { name: /Заменить всё/ }).click();
  await card(page).getByRole("button", { name: "Заменить всё" }).click();
  // Вопрос встал на место кнопок, а строка про пароли выше осталась видна.
  await expect(card(page).getByRole("group", { name: "Подтверждение" })).toBeVisible();
  await expect(card(page).getByText(/В файле нет логинов и паролей прокси/)).toBeVisible();
});

test("выбор способа: стрелки переключают, смена способа снимает ошибку", async ({ page }) => {
  await open(page, "importfail");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  const merge = card(page).getByRole("radio", { name: /Добавить к текущим/ });
  const replace = card(page).getByRole("radio", { name: /Заменить всё/ });
  await expect(merge).toBeFocused();
  await card(page).getByRole("button", { name: "Загрузить", exact: true }).click();
  await expect(card(page).getByRole("alert")).toBeVisible();
  await merge.focus();
  await page.keyboard.press("ArrowDown");
  await expect(replace).toHaveAttribute("aria-checked", "true");
  await expect(replace).toBeFocused();
  await expect(card(page).getByRole("alert")).toHaveCount(0);
  await page.keyboard.press("ArrowUp");
  await expect(merge).toHaveAttribute("aria-checked", "true");
});

test("?transfercmdmissing: команд нет - спокойный текст, без «not found»", async ({ page }) => {
  const errors = await open(page, "transfercmdmissing");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByRole("alert")).toHaveText("Перенос настроек появится в следующей версии программы");
  await card(page).getByRole("button", { name: "Сохранить в файл" }).click();
  await card(page).getByRole("button", { name: "Сохранить…" }).click();
  await expect(card(page).getByRole("alert")).toHaveText("Перенос настроек появится в следующей версии программы");
  expect(errors).toEqual([]);
});

test("?importleak: текст с адресом прокси и паролем не показывается", async ({ page }) => {
  await open(page, "importleak");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await card(page).getByRole("button", { name: "Загрузить", exact: true }).click();
  await expect(card(page).getByRole("alert")).toHaveText("Не получилось, попробуйте ещё раз");
  await expect(page.getByText("secret")).toHaveCount(0);
});

test("после загрузки фокус возвращается на «Загрузить из файла»", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await card(page).getByRole("button", { name: "Загрузить", exact: true }).click();
  await expect(card(page).getByText(/Готово: добавлено/)).toBeVisible();
  await expect(card(page).getByRole("button", { name: "Загрузить из файла" })).toBeFocused();
});

test("итог загрузки не пропадает, если сходить на другую вкладку и вернуться", async ({ page }) => {
  await open(page, "importslow");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await card(page).getByRole("button", { name: "Загрузить", exact: true }).click();
  await page.getByRole("tab", { name: "Прокси" }).click();
  await page.getByRole("tab", { name: "Настройки" }).click();
  await expect(card(page).getByText(/Готово: добавлено/)).toBeVisible({ timeout: 8000 });
});

test("?importbad: файл не тот - понятная ошибка, предпросмотра нет", async ({ page }) => {
  await open(page, "importbad");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByRole("alert")).toHaveText("Это не файл настроек Clod Helper. Нужен файл с расширением .clodhelper");
  await expect(card(page).getByText(/В файле:/)).toHaveCount(0);
  await expect(card(page).getByRole("button", { name: "Загрузить из файла" })).toBeEnabled();
});

test("?importnewer: файл от более новой версии", async ({ page }) => {
  await open(page, "importnewer");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByRole("alert")).toContainText("Файл сохранён более новой версией программы, обновите Clod Helper");
  await expect(card(page).getByText(/В файле:/)).toHaveCount(0);
});

test("?importfail: загрузка не вышла - ошибка, предпросмотр остаётся", async ({ page }) => {
  await open(page, "importfail");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await card(page).getByRole("button", { name: "Загрузить", exact: true }).click();
  await expect(card(page).getByRole("alert")).toContainText("Не получилось записать настройки");
  await expect(card(page).getByRole("button", { name: "Загрузить", exact: true })).toBeEnabled();
});

test("?dialogcancel: окно закрыли - ничего не случилось", async ({ page }) => {
  const errors = await open(page, "dialogcancel");
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  // Окно открывали и закрыли без выбора: ждём, что клик обработан, и только потом смотрим, что ничего не случилось.
  await expect.poll(() => sent(page, "__dialogs")).toBe(1);
  await expect(card(page).getByRole("button", { name: "Загрузить из файла" })).toBeEnabled();
  await expect(card(page).getByRole("alert")).toHaveCount(0);
  await expect(card(page).getByText(/В файле:/)).toHaveCount(0);

  await card(page).getByRole("button", { name: "Сохранить в файл" }).click();
  await card(page).getByRole("button", { name: "Сохранить…" }).click();
  await expect.poll(() => sent(page, "__dialogs")).toBe(2);
  await expect(card(page).getByRole("button", { name: "Сохранить…" })).toBeEnabled();
  await expect(card(page).getByText(/Сохранено:/)).toHaveCount(0);
  await expect(card(page).getByRole("alert")).toHaveCount(0);
  expect(await sent(page, "__exports")).toBeUndefined();
  expect(errors).toEqual([]);
});

test("«Отмена» в предпросмотре: ничего не загружено", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByText(/В файле:/)).toBeVisible();
  await card(page).getByRole("button", { name: "Отмена" }).click();
  await expect(card(page).getByText(/В файле:/)).toHaveCount(0);
  await expect(card(page).getByRole("button", { name: "Загрузить из файла" })).toBeVisible();
  expect(await sent(page, "__imports")).toBeUndefined();
});

test("Esc закрывает предупреждение при сохранении", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Сохранить в файл" }).click();
  await expect(toggle(page)).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(card(page).getByText("В файле будут логины и пароли прокси")).toHaveCount(0);
  await expect(card(page).getByRole("button", { name: "Сохранить в файл" })).toBeFocused();
});

test("Esc закрывает предпросмотр, даже если фокус не в панели", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByText(/В файле:/)).toBeVisible();
  await page.getByRole("heading", { name: "Перенос на другой компьютер" }).click();
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Escape");
  await expect(card(page).getByText(/В файле:/)).toHaveCount(0);
  await expect(card(page).getByRole("button", { name: "Загрузить из файла" })).toBeFocused();
});

test("галочка «Без паролей» сбрасывается при каждом открытии панели", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Сохранить в файл" }).click();
  await toggle(page).click();
  await expect(toggle(page)).toHaveAttribute("aria-checked", "true");
  await card(page).getByRole("button", { name: "Отмена" }).click();
  await card(page).getByRole("button", { name: "Сохранить в файл" }).click();
  await expect(toggle(page)).toHaveAttribute("aria-checked", "false");
});

test("на маленьком окне панели докручиваются: кнопки действия в видимой области", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Сохранить в файл" }).click();
  await expect(card(page).getByRole("button", { name: "Сохранить…" })).toBeInViewport();
  await card(page).getByRole("button", { name: "Отмена" }).click();
  await card(page).getByRole("button", { name: "Загрузить из файла" }).click();
  await expect(card(page).getByRole("button", { name: "Загрузить", exact: true })).toBeInViewport();
  await card(page).getByRole("button", { name: "Загрузить", exact: true }).click();
  await expect(card(page).getByText(/Готово: добавлено/)).toBeInViewport();
});
