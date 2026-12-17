import { expect, test, type Page } from "@playwright/test";

/*
  «Запускать без прокси» в настройках приложения. Программы вроде
  антидетект-браузеров не запускаются с переменными прокси: человек
  включает режим, и Clod Helper открывает программу без них (кнопка
  «Открыть» и ярлык «<Имя> (без прокси)» на рабочем столе). Выключение
  убирает ярлык. Остальные программы работают через мост как прежде.

  Стенд: apps_no_proxy_set пишет вызовы в window.__noProxy;
  ?noproxyfail - ярлык не создался, режим не меняется.
*/

type W = Window & { __noProxy?: [string, boolean][]; __launched?: string[] };

const HINT = "Откроется без настроек прокси. Остальные программы работают как прежде.";

async function open(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.goto(`/mock.html?still&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => document.fonts.ready);
  await page.getByRole("tab", { name: "Приложения" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Приложения" })).toBeVisible({ timeout: 15_000 });
  return errors;
}

const read = <T,>(page: Page, key: keyof W) => page.evaluate((k) => (window as unknown as W)[k] as T | undefined, key);

for (const platform of ["win", "mac", "linux"]) {
  test(`без прокси: включить, открыть, выключить (${platform})`, async ({ page }) => {
    const errors = await open(page, `apps=some&platform=${platform}`);
    const row = page.locator('[data-app-id="custom-1"]');
    // На стенде браузер открыт, расширение забирает прокси - строка предупреждает.
    await expect(row.getByText("Расширение FoxyProxy в браузере забирает прокси себе")).toBeVisible();

    await page.getByRole("button", { name: "Настройки - Google Chrome" }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByText("Запускать без прокси", { exact: true })).toBeVisible();
    await expect(dialog.getByText(HINT, { exact: true })).toBeVisible();
    const toggle = dialog.getByRole("switch", { name: "Запускать без прокси" });
    await expect(toggle).not.toBeChecked();
    await expect(dialog.getByRole("radiogroup", { name: "Прокси" })).toBeVisible();

    await dialog.getByTestId("no-proxy-row").scrollIntoViewIfNeeded();
    await page.screenshot({ path: `test-results/v110k-no-proxy-off-${platform}.png` });

    await toggle.click();
    await expect(toggle).toBeChecked();
    await expect(dialog.getByText("На рабочем столе ярлык «Google Chrome (без прокси)»")).toBeVisible();
    expect(await read(page, "__noProxy")).toEqual([["custom-1", true]]);
    // Выбирать прокси и перезапускать через мост нечего.
    await expect(dialog.getByRole("radiogroup", { name: "Прокси" })).toHaveCount(0);
    await expect(dialog.getByText("Весь трафик через прокси")).toHaveCount(0);
    await expect(dialog.getByText("Перезапустить через мост")).toHaveCount(0);
    await expect(dialog.getByText("Всегда через мост")).toHaveCount(0);
    await expect(dialog.getByRole("button", { name: "Ярлык на рабочий стол" })).toBeVisible();
    await expect(dialog.getByRole("button", { name: /Ярлык в / })).toHaveCount(0);
    // Типографика: без длинных тире и стрелок.
    expect(await dialog.innerText()).not.toMatch(/[—–→]/);
    await page.screenshot({ path: `test-results/v110k-no-proxy-on-${platform}.png` });

    await dialog.getByRole("button", { name: "Закрыть" }).click();
    await expect(dialog).toHaveCount(0);
    // Открыт без прокси - это не утечка: предупреждения и «Перезапустить» нет.
    await expect(row.getByText(/^(Открыт|Откроется) без прокси$/)).toBeVisible();
    await expect(row.getByText(/FoxyProxy/)).toHaveCount(0);
    await row.getByRole("button", { name: "Открыть" }).click();
    await expect.poll(() => read<string[]>(page, "__launched")).toContain("custom-1");
    await page.screenshot({ path: `test-results/v110k-no-proxy-row-${platform}.png` });

    // Выключить: ярлык убирается, прокси снова выбирается.
    await page.getByRole("button", { name: "Настройки - Google Chrome" }).click();
    await dialog.getByRole("switch", { name: "Запускать без прокси" }).click();
    await expect(dialog.getByText("Ярлык без прокси убран с рабочего стола")).toBeVisible();
    await expect(dialog.getByRole("radiogroup", { name: "Прокси" })).toBeVisible();
    expect(await read(page, "__noProxy")).toEqual([
      ["custom-1", true],
      ["custom-1", false],
    ]);
    await dialog.getByRole("button", { name: "Закрыть" }).click();
    await expect(row.getByText("Расширение FoxyProxy в браузере забирает прокси себе")).toBeVisible();
    expect(errors).toEqual([]);
  });
}

test("без прокси: есть у программ со своим файлом, нет у Claude Desktop", async ({ page }) => {
  const errors = await open(page, "apps=some&platform=win");
  const dialog = page.getByRole("dialog");
  await page.getByRole("button", { name: "Настройки - VS Code" }).click();
  await expect(dialog.getByRole("switch", { name: "Запускать без прокси" })).toBeVisible();
  await dialog.getByRole("button", { name: "Закрыть" }).click();
  await expect(dialog).toHaveCount(0);
  await page.getByRole("button", { name: "Настройки - Claude Desktop" }).click();
  await expect(dialog.getByText("Прокси", { exact: true })).toBeVisible();
  await expect(dialog.getByText("Запускать без прокси")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("без прокси: ярлык не создался - режим не включён, причина в окне", async ({ page }) => {
  const errors = await open(page, "apps=some&platform=win&noproxyfail");
  await page.getByRole("button", { name: "Настройки - Google Chrome" }).click();
  const dialog = page.getByRole("dialog");
  const toggle = dialog.getByRole("switch", { name: "Запускать без прокси" });
  await toggle.click();
  await expect(dialog.getByText("Не удалось создать ярлык: нет доступа к рабочему столу")).toBeVisible();
  await expect(toggle).not.toBeChecked();
  await expect(dialog.getByRole("radiogroup", { name: "Прокси" })).toBeVisible();
  expect(errors).toEqual([]);
});
