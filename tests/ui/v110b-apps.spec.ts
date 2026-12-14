import { expect, test, type Page } from "@playwright/test";

/*
  1.1.0: встроенные приложения - только установленные. Строки VS Code,
  Antigravity, Codex, Telegram, Claude Desktop и других встроенных
  показываются, только если программа стоит на компьютере. Свои приложения -
  как были. Строки, сохранённые в настройках прежней версией, остаются там же,
  но в интерфейс не попадают (apps::shown_profiles). Без Claude Desktop
  «Claude Code в терминале» - отдельной строкой на странице.
  Стенд: ?gone - VS Code и Antigravity не установлены, хотя сохранены
  включёнными и со своим прокси; ?gone=claude - и Claude Desktop не установлен.
*/

const SHOTS = process.env.V110B_APPS_SHOTS;

async function open(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto(`/mock.html?still&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => document.fonts.ready);
  return errors;
}

async function go(page: Page, label: string) {
  await page.getByRole("tab", { name: label }).click();
  await expect(page.getByRole("heading", { level: 1, name: label })).toBeVisible({ timeout: 15_000 });
}

const row = (page: Page, id: string) => page.locator(`[data-app-id="${id}"]`);

for (const platform of ["win", "mac"] as const) {
  test(`${platform}: не установленных встроенных строк нет ни в списке, ни в сетке; Claude Desktop есть`, async ({ page }) => {
    const errors = await open(page, `gone${platform === "win" ? "&platform=win" : ""}`);
    await go(page, "Приложения");
    for (const id of ["claude-desktop", "codex", "telegram", "custom-1"]) {
      await expect(row(page, id)).toBeVisible();
    }
    await expect(row(page, "vscode")).toHaveCount(0);
    await expect(row(page, "antigravity")).toHaveCount(0);
    await expect(page.getByText("Не установлен")).toHaveCount(0);
    if (SHOTS && platform === "win") await page.screenshot({ path: `${SHOTS}/apps-list-win.png` });

    await page.getByRole("radio", { name: "Сетка" }).click();
    await expect(row(page, "claude-desktop")).toBeVisible();
    await expect(row(page, "vscode")).toHaveCount(0);
    await expect(row(page, "antigravity")).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

test("Claude Desktop не установлен: его строки нет, как и остальных без программы", async ({ page }) => {
  const errors = await open(page, "gone=claude&platform=win");
  await go(page, "Приложения");
  await expect(row(page, "codex")).toBeVisible();
  await expect(row(page, "claude-desktop")).toHaveCount(0);
  await expect(page.locator('[data-found-id="claude-desktop"]')).toHaveCount(0);
  await expect(page.getByText("Не установлен")).toHaveCount(0);
  await expect(row(page, "vscode")).toHaveCount(0);
  await expect(row(page, "antigravity")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("Claude Desktop не установлен: «Claude Code в терминале» - строкой на странице, режим меняется", async ({ page }) => {
  const errors = await open(page, "gone=claude&platform=win");
  await go(page, "Приложения");
  const code = page.getByTestId("code-mode-row");
  await expect(code).toBeVisible();
  await expect(code.getByRole("radio", { name: "Только AI" })).toBeChecked();
  await code.getByRole("radio", { name: "Всё" }).click();
  await expect(code.getByRole("radio", { name: "Всё" })).toBeChecked();
  await expect(code).toContainText("Сохранено");
  expect(errors).toEqual([]);
});

test("«Выбрать» в списке: «−» спокойный серый, как у плиток, без красной заливки", async ({ page }) => {
  await open(page, "platform=win");
  await go(page, "Приложения");
  await page.getByText("VS Code", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Выбрать" }).click();
  const minus = page.getByRole("button", { name: "Убрать VS Code" });
  await expect(minus).toBeVisible();
  const same = await minus.evaluate((el) => {
    const probe = document.createElement("div");
    probe.className = "bg-vb-silver-dim";
    document.body.appendChild(probe);
    const want = getComputedStyle(probe).backgroundColor;
    probe.remove();
    return getComputedStyle(el).backgroundColor === want;
  });
  expect(same).toBe(true);
});

test("без ?gone всё как раньше: VS Code и Antigravity стоят - их строки есть", async ({ page }) => {
  await open(page, "platform=win");
  await go(page, "Приложения");
  await expect(row(page, "vscode")).toBeVisible();
  await expect(row(page, "antigravity")).toBeVisible();
});

/*
  Трей сам не показывает не установленные (TrayLaunch.launchable), поэтому по
  ряду значков новый фильтр не отличить. Проверяем и то, что трей получает:
  в apps_list строк без программы нет, и Claude Desktop тоже.
*/
test("трей: в ряду запуска и в списке, который он получает, нет программ, которых нет на компьютере", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize({ width: 332, height: 460 });
  await page.goto("/mock.html?still&platform=win&view=tray&gone=claude");
  const launch = page.getByTestId("tray-launch");
  await expect(launch).toBeVisible({ timeout: 20_000 });
  const names = await launch.getByRole("button").evaluateAll((b) => b.map((x) => x.getAttribute("aria-label")));
  expect(names).toContain("Открыть ChatGPT Codex через мост");
  expect(names.join(" ")).not.toMatch(/VS Code|Antigravity|Claude Desktop/);

  type Row = { id: string; installed: boolean };
  type Ipc = { __TAURI_INTERNALS__: { invoke: (cmd: string) => Promise<Row[]> } };
  const list = await page.evaluate(() => (window as unknown as Ipc).__TAURI_INTERNALS__.invoke("apps_list"));
  const ids = list.map((a) => a.id);
  expect(ids).not.toContain("vscode");
  expect(ids).not.toContain("antigravity");
  expect(ids).not.toContain("claude-desktop");
  expect(errors).toEqual([]);
});

test("«Обзор» и «Прокси»: сохранённый за прокси VS Code и Antigravity нигде не назван", async ({ page }) => {
  const errors = await open(page, "gone&platform=win");
  const who = page.getByTestId("who-uses-proxy");
  await expect(who.getByTestId("who-chip").first()).toBeVisible();
  await expect(who.getByText(/VS Code|Antigravity/)).toHaveCount(0);
  await go(page, "Прокси");
  await expect(page.getByText("93.1.2.3").first()).toBeVisible();
  await expect(page.getByText(/Antigravity|VS Code/)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("мастер: на шаге выбора - только стоящие программы (Codex есть, Claude Desktop нет)", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 580 });
  await page.goto("/mock.html?still&fresh&platform=win&noclaude");
  await page.getByLabel("Строка прокси").fill("185.68.187.138:8000:user:pass", { timeout: 20_000 });
  await page.getByRole("button", { name: "Дальше" }).click();
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible({ timeout: 15_000 });
  await expect(page.locator('[data-choice="codex"]')).toBeVisible({ timeout: 10_000 });
  await expect(page.locator('[data-choice="claude-desktop"]')).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Установить" })).toHaveCount(0);
  await page.evaluate(() => document.fonts.ready);
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/wizard-choose-no-claude.png` });
});
