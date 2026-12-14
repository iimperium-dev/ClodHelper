import { expect, test, type Page } from "@playwright/test";

/*
  Мастер 1.1.0: «Другой прокси» и повторный вход без сюрпризов.
  - Пока идёт установка и дописываются запасные, «Назад» на шаге выбора
    недоступна, и мастер сам не перескакивает на «Готово» поверх выбора человека.
  - Запасные прошлой попытки уходят из пула, если в новой их нет.
  - Прежняя строка и «Поменять местами» восстанавливаются только кнопкой
    «Другой прокси», а «Включить снова» начинает с прокси из настроек.
  - «Заменить пароль»: вставили список - без совета вставить остальные.
  __poolWrites - записи пула, __wizInstalls - с чем запускалась установка.
*/

type W = Window & {
  __poolWrites?: string[][];
  __wizInstalls?: string[];
  __R: Record<string, unknown>;
  __TAURI_INTERNALS__: { invoke: (cmd: string, args?: unknown, o?: unknown) => Promise<unknown> };
};

const PROXY = "185.68.187.138:8000:user:pass";
const SPARE = "1.2.3.5:8000:u2:p2";
const FAIL = "Мост установлен, но проверка не прошла";

function collectErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  return errors;
}

async function openWizard(page: Page, query = "") {
  await page.goto(`/mock.html?still&fresh&platform=win${query}`);
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible({ timeout: 20_000 });
}

const poolWrites = (page: Page) => page.evaluate(() => (window as unknown as W).__poolWrites ?? []);

/** Шаг выбора - «Пропустить». */
async function skip(page: Page) {
  await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 10_000 });
}

test("пока дописываются запасные, «Другой прокси» недоступна, а выбор человека не перебивается", async ({ page }) => {
  const errors = collectErrors(page);
  await openWizard(page, "&wizfail");
  // Запись пула как в программе: задача и перезапуск моста - секунды.
  await page.evaluate(() => {
    const T = (window as unknown as W).__TAURI_INTERNALS__;
    const orig = T.invoke.bind(T);
    T.invoke = async (cmd, args, o) => {
      if (cmd === "proxies_set") await new Promise((r) => setTimeout(r, 1500));
      return orig(cmd, args, o);
    };
  });
  await page.getByLabel("Строка прокси").fill(`${PROXY} ${SPARE}`);
  await expect(page.getByRole("checkbox", { name: /Добавить второй как запасной/ })).toBeChecked();
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible({ timeout: 10_000 });
  // Вся установка, вместе с записью запасных, - «Назад» недоступна.
  const enabledOnInstall = await page.evaluate(async () => {
    const until = Date.now() + 8000;
    while (Date.now() < until) {
      const busy = [...document.querySelectorAll('[role="status"]')].some((x) => x.textContent?.includes("Настраиваю Clod Helper"));
      const b = [...document.querySelectorAll("button")].find((x) => x.textContent?.trim() === "Назад");
      if (!busy) return null;
      if (b && !(b as HTMLButtonElement).disabled) return true;
      await new Promise((r) => setTimeout(r, 30));
    }
    return false;
  });
  expect(enabledOnInstall).toBe(null);
  expect((await poolWrites(page)).at(-1)).toContain("http://u2:p2@1.2.3.5:8000");
  await skip(page);
  await expect(page.getByRole("heading", { name: FAIL })).toBeVisible({ timeout: 10_000 });
  const back = page.getByRole("button", { name: "Другой прокси" });

  // «Другой прокси» на «Готово»: шаг прокси держится, сам никуда не уходит.
  await back.click();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  await page.waitForTimeout(2500);
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("«Другой прокси» без запасных: запасной прошлой попытки уходит из пула", async ({ page }) => {
  const errors = collectErrors(page);
  await openWizard(page, "&wizfail");
  await page.getByLabel("Строка прокси").fill(`${PROXY} ${SPARE}`);
  await page.getByRole("button", { name: "Дальше" }).click();
  await skip(page);
  await expect(page.getByRole("heading", { name: FAIL })).toBeVisible({ timeout: 15_000 });
  expect((await poolWrites(page)).at(-1)).toContain("http://u2:p2@1.2.3.5:8000");

  await page.getByRole("button", { name: "Другой прокси" }).click();
  const spare = page.getByRole("checkbox", { name: /Добавить второй как запасной/ });
  await expect(spare).toBeChecked();
  await spare.uncheck();
  await page.getByRole("button", { name: "Дальше" }).click();
  await skip(page);
  await expect(page.getByRole("heading", { name: FAIL })).toBeVisible({ timeout: 15_000 });
  const last = (await poolWrites(page)).at(-1)!;
  expect(last).not.toContain("http://u2:p2@1.2.3.5:8000");
  // Прочие прокси пула на месте.
  expect(last).toEqual(["http://u:p@185.68.187.138:8000", "socks5://u:p@93.1.2.3:1080"]);
  expect(errors).toEqual([]);
});

test("«Другой прокси» помнит «Поменять местами»", async ({ page }) => {
  await openWizard(page, "&wizfail");
  await page.getByLabel("Строка прокси").fill("proxy.com:8000:user.name:12345");
  const host = page.locator("#wizard-proxy-result dd").first();
  const before = await host.textContent();
  await page.getByRole("button", { name: "Поменять местами" }).click();
  const swapped = await host.textContent();
  expect(swapped).not.toBe(before);
  await page.getByRole("button", { name: "Дальше" }).click();
  await skip(page);
  await expect(page.getByRole("heading", { name: FAIL })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Другой прокси" }).click();
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  await expect(host).toHaveText(swapped!);
});

test("«Включить снова» после мастера: в поле прокси из настроек, не прежний список", async ({ page }) => {
  await page.setViewportSize({ width: 760, height: 640 });
  await openWizard(page);
  await page.getByLabel("Строка прокси").fill(`${PROXY} ${SPARE} 1.2.3.6:8000:u3:p3`);
  await page.getByRole("button", { name: "Дальше" }).click();
  await skip(page);
  await expect(page.getByRole("heading", { name: "Clod Helper готов" })).toBeVisible({ timeout: 15_000 });
  const installed = await page.evaluate(() => (window as unknown as W).__wizInstalls![0]);
  // Как настоящая установка: адрес основного - в настройках.
  await page.evaluate((u) => ((window as unknown as W).__R.settings_get = { proxy_url: u }), installed);
  await page.getByRole("button", { name: "Открыть Clod Helper" }).click();
  await page.getByRole("tab", { name: "Настройки" }).click({ timeout: 20_000 });
  const card = page.getByRole("region", { name: "Вернуть как было" });
  await card.getByRole("button", { name: "Отключить" }).click();
  await card.getByRole("group", { name: "Подтверждение" }).getByRole("button", { name: "Отключить" }).click();
  await page.getByRole("region", { name: "Clod Helper отключён" }).getByRole("button", { name: "Включить снова" }).click({ timeout: 15_000 });
  await expect(page.getByRole("heading", { name: "Вставьте прокси" })).toBeVisible();
  await expect(page.getByLabel("Строка прокси")).toHaveValue(installed);
  await expect(page.getByRole("checkbox", { name: /как запасн/ })).toHaveCount(0);
});

test("«Заменить пароль»: вставили список - берётся первый, без подсказки про список", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win&cause=auth");
  const issue = page.getByTestId("proxy-issue").first();
  await expect(issue).toContainText("не отвечает", { timeout: 30_000 });
  await issue.getByRole("button").first().click();
  await page.getByRole("button", { name: "Заменить пароль" }).click();
  const card = page.getByTestId("proxy-replace");
  await expect(card).toBeVisible();
  await card.getByRole("textbox").fill("93.1.2.3:1080:u:newpass 5.6.7.8:8000:u2:p2");
  await expect(card.getByText(/^93\.1\.2\.3:1080$/)).toBeVisible();
  await expect(card.getByText(/из списка|вставьте отдельно|вставьте по одному/)).toHaveCount(0);
});
