import { expect, test, type Locator, type Page } from "@playwright/test";

/*
  Подтверждение удаления «вопрос прямо в строке» (1.1.0): строка сама
  становится вопросом - приглушённая иконка, «Убрать …?», под ним что
  случится, справа «Отмена» и спокойная кнопка с красным текстом. Ничего не
  выезжает под строкой, высота строки та же. Так же в сетке, в окне
  настроек приложения, у прокси, в переносе настроек и в «Вернуть как было».
*/

async function open(page: Page, query = "still", size = { width: 700, height: 580 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => document.fonts.ready);
  return errors;
}

async function go(page: Page, label: string) {
  await page.getByRole("tab", { name: label }).click();
  await expect(page.getByRole("heading", { level: 1, name: label })).toBeVisible({ timeout: 15_000 });
}

const ask = (page: Page) => page.getByRole("group", { name: "Подтверждение" });
const height = async (l: Locator) => Math.round((await l.boundingBox())!.height);

/** Кнопка ответа - спокойная кнопка формы: фон и рамка как у secondary, красный - только текст. */
async function expectQuietDanger(btn: Locator) {
  // Без наведения: кнопка ответа часто встаёт ровно под курсор.
  await btn.page().mouse.move(1, 1);
  await expect(btn).toBeVisible();
  const read = () => btn.evaluate((el) => {
    const probe = document.createElement("div");
    probe.className = "bg-vb-surface-2 border border-vb-border text-vb-loss";
    document.body.appendChild(probe);
    const p = getComputedStyle(probe);
    const want = [p.backgroundColor, p.borderTopColor, p.color];
    probe.remove();
    const s = getComputedStyle(el);
    return [[s.backgroundColor, s.borderTopColor, s.color], want];
  });
  // Цвета у кнопок меняются плавно - ждём, пока сойдёт наведение.
  await expect.poll(async () => { const [got, want] = await read(); return JSON.stringify(got) === JSON.stringify(want) ? "ok" : JSON.stringify([got, want]); }).toBe("ok");
}

test("список: строка сама становится вопросом той же высоты, ничего не выезжает", async ({ page }) => {
  const errors = await open(page);
  await go(page, "Приложения");
  const row = page.locator('[data-drop-app="telegram"]');
  const before = await height(row);
  const rowsBefore = await page.locator("[data-drop-app]").count();

  await page.getByText("Telegram", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Убрать из списка" }).click();
  // Вопрос - внутри самой строки, а не полосой под ней.
  const q = row.getByRole("group", { name: "Подтверждение" });
  await expect(q.getByText("Убрать Telegram?")).toBeVisible();
  await expect(q.getByText("Программа останется на компьютере")).toBeVisible();
  await expect(ask(page)).toHaveCount(1);
  expect(await height(row)).toBe(before);
  expect(await page.locator("[data-drop-app]").count()).toBe(rowsBefore);
  // Имя и кнопки строки на время вопроса спрятаны, иконка приглушена.
  await expect(page.getByText("Telegram", { exact: true })).toBeHidden();
  await expect(row.getByRole("button", { name: "Открыть" })).toHaveCount(0);
  const iconOpacity = await q.locator("span.opacity-40").evaluate((el) => getComputedStyle(el).opacity);
  expect(Number(iconOpacity)).toBeCloseTo(0.4, 2);
  // Фон строки чуть светлее, без красной рамки и заливки.
  const bg = await row.evaluate((el) => getComputedStyle(el).backgroundColor);
  expect(bg).not.toBe("rgba(0, 0, 0, 0)");
  await expect(q.getByRole("button", { name: "Отмена" })).toBeFocused();
  await expectQuietDanger(q.getByRole("button", { name: "Убрать" }));

  // Esc - отмена: строка как была.
  await page.keyboard.press("Escape");
  await expect(ask(page)).toHaveCount(0);
  await expect(page.getByText("Telegram", { exact: true })).toBeVisible();
  expect(await height(row)).toBe(before);
  expect(errors).toEqual([]);
});

test("список: «−» в режиме упорядочивания - вопрос на месте строки, фокус возвращается на «−»", async ({ page }) => {
  const errors = await open(page);
  await go(page, "Приложения");
  await page.getByText("VS Code", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Выбрать" }).click();
  const minus = page.getByRole("button", { name: "Убрать VS Code" });
  await minus.click();
  await expect(ask(page).getByText("Убрать VS Code?")).toBeVisible();
  // Нажатие в вопросе не выключает режим упорядочивания.
  await ask(page).getByText("Убрать VS Code?").click();
  await expect(page.getByRole("button", { name: "Готово" })).toBeVisible();
  await expect(ask(page)).toBeVisible();
  await ask(page).getByRole("button", { name: "Отмена" }).click();
  await expect(ask(page)).toHaveCount(0);
  await expect(minus).toBeFocused();
  expect(errors).toEqual([]);
});

test("список: длинное имя обрезается, строка не растёт и кнопки на месте (700 и 760)", async ({ page }) => {
  for (const size of [
    { width: 700, height: 580 },
    { width: 760, height: 600 },
  ]) {
    await open(page, "still&longapp", size);
    await go(page, "Приложения");
    const row = page.locator('[data-drop-app="custom-1"]');
    const before = await height(row);
    await page.getByText(/^Google Chrome Beta/).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Убрать из списка" }).click();
    const title = ask(page).getByText(/^Убрать Google Chrome Beta/);
    await expect(title).toBeVisible();
    // Вопрос обрезан многоточием, полный текст - в подсказке.
    const cut = await title.evaluate((el) => el.scrollWidth > el.clientWidth);
    expect(cut).toBe(true);
    await expect(title).toHaveAttribute("title", /для тестирования расширений\?$/);
    expect(await height(row)).toBe(before);
    // Обе кнопки целиком внутри строки.
    const r = (await row.boundingBox())!;
    for (const name of ["Отмена", "Убрать"]) {
      const b = (await ask(page).getByRole("button", { name }).boundingBox())!;
      expect(b.x + b.width).toBeLessThanOrEqual(r.x + r.width);
      expect(b.y).toBeGreaterThanOrEqual(r.y);
    }
  }
});

test("список: Claude - что снимется, ошибка на месте последствия, «Убрать» со спиннером без прыжка", async ({ page }) => {
  const errors = await open(page, "still&removefail");
  await go(page, "Приложения");
  await page.getByText("Claude Desktop", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Убрать из списка" }).click();
  await expect(ask(page).getByText("Снимется «Не пускать мимо прокси»")).toBeVisible();
  await ask(page).getByRole("button", { name: "Убрать" }).click();
  await expect(ask(page).getByRole("alert")).toHaveText("Нет прав, чтобы снять защиту от прямого соединения");
  // Ошибка встала вместо последствия, вопрос остался.
  await expect(ask(page).getByText("Снимется «Не пускать мимо прокси»")).toHaveCount(0);
  await expect(ask(page).getByRole("button", { name: "Убрать" })).toBeEnabled();
  expect(errors).toEqual([]);
});

test("сетка: на месте плитки - строка-вопрос во всю ширину папки, «Отмена» возвращает плитку", async ({ page }) => {
  const errors = await open(page);
  await go(page, "Приложения");
  await page.getByRole("radio", { name: "Сетка" }).click();
  const tile = page.locator('[data-drop-app="vscode"]');
  await expect(tile).toBeVisible();
  await page.getByText("VS Code", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Убрать из списка" }).click();
  await expect(ask(page).getByText("Убрать VS Code?")).toBeVisible();
  // Плитки нет, вопрос - во всю ширину папки (не под ней).
  await expect(tile).toHaveCount(0);
  const folder = page.locator('div[data-drop-folder]').filter({ has: ask(page) });
  const f = (await folder.boundingBox())!;
  const q = (await ask(page).boundingBox())!;
  expect(Math.abs(q.width - f.width)).toBeLessThanOrEqual(4);
  expect(q.y + q.height).toBeLessThanOrEqual(f.y + f.height + 1);
  // В вопросе - приглушённая иконка приложения.
  await expect(ask(page).locator("span.opacity-40")).toHaveCount(1);
  await ask(page).getByRole("button", { name: "Отмена" }).click();
  await expect(ask(page)).toHaveCount(0);
  await expect(tile).toBeVisible();
  expect(errors).toEqual([]);
});

test("окно настроек: пункт «Убрать из списка» становится вопросом, Esc снимает только его", async ({ page }) => {
  // Без плавной докрутки: меряем положение вопроса, а не кадр прокрутки.
  await page.emulateMedia({ reducedMotion: "reduce" });
  const errors = await open(page);
  await go(page, "Приложения");
  await page.getByText("Telegram", { exact: true }).first().hover();
  await page.getByRole("button", { name: "Настройки - Telegram" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.locator(".overflow-y-auto").evaluate((el) => el.scrollTo(0, el.scrollHeight));
  const item = dialog.getByRole("button", { name: "Убрать из списка" });
  await item.click();
  const q = dialog.getByRole("group", { name: "Подтверждение" });
  await expect(q.getByText("Убрать Telegram?")).toBeVisible();
  // Вопрос - на месте пункта, среди действий, а не отдельной полосой ниже.
  await expect(item).toBeHidden();
  const actions = dialog.locator("div.divide-y").filter({ has: ask(page) });
  await expect(actions.getByRole("button", { name: "Перезапустить через мост" })).toBeVisible();
  const [qb, ab] = [(await q.boundingBox())!, (await actions.boundingBox())!];
  expect(Math.abs(qb.y + qb.height - (ab.y + ab.height))).toBeLessThanOrEqual(1);
  await expectQuietDanger(q.getByRole("button", { name: "Убрать" }));
  await page.keyboard.press("Escape");
  await expect(q).toHaveCount(0);
  await expect(dialog).toBeVisible();
  await expect(item).toBeFocused();
  expect(errors).toEqual([]);
});

test("прокси: строка становится вопросом с адресом, при удалении спиннер, вопрос не прыгает на соседа", async ({ page }) => {
  // Без still: запись пула идёт 0,4 с - видно спиннер.
  const errors = await open(page, "platform=win");
  await go(page, "Прокси");
  await page.getByText("93.1.2.3", { exact: true }).first().hover();
  await page.getByRole("button", { name: "Удалить", exact: true }).last().click();
  await expect(ask(page).getByText("Удалить прокси 93.1.2.3?")).toBeVisible();
  await expect(ask(page).getByText("Мост перезапустится без него")).toBeVisible();
  await expect(ask(page).getByRole("button", { name: "Отмена" })).toBeFocused();
  const btn = ask(page).getByRole("button", { name: "Удалить" });
  await expectQuietDanger(btn);
  const w = (await btn.boundingBox())!.width;
  await btn.click();
  await expect(ask(page)).toHaveAttribute("aria-busy", "true");
  expect(Math.round((await btn.boundingBox())!.width)).toBe(Math.round(w));
  // Удалили - вопроса нет нигде (и на прокси, вставшем на это место).
  await expect(page.getByText("Другие прокси")).toHaveCount(0);
  await expect(ask(page)).toHaveCount(0);
  await expect(page.getByText("Claude main", { exact: true })).toBeVisible();
  expect(errors).toEqual([]);
});

test("прокси: основной - кто станет основным; последний - мост остановится", async ({ page }) => {
  const errors = await open(page);
  await go(page, "Прокси");
  await page.getByText("Claude main", { exact: true }).hover();
  await page.getByRole("button", { name: "Удалить", exact: true }).first().click();
  await expect(ask(page).getByText("Удалить прокси «Claude main»?")).toBeVisible();
  await expect(ask(page).getByText(/^Основным станет 93\.1\.2\.3/)).toBeVisible();
  // Клик мимо - отмена.
  await page.getByRole("heading", { name: "Прокси" }).click();
  await expect(ask(page)).toHaveCount(0);

  // Остался один - другой вопрос.
  await page.getByText("93.1.2.3", { exact: true }).first().hover();
  await page.getByRole("button", { name: "Удалить", exact: true }).last().click();
  await ask(page).getByRole("button", { name: "Удалить" }).click();
  await expect(ask(page)).toHaveCount(0);
  await page.getByText("Claude main", { exact: true }).hover();
  await page.getByRole("button", { name: "Удалить", exact: true }).first().click();
  await expect(ask(page).getByText("Удалить последний прокси?")).toBeVisible();
  await expect(ask(page).getByText("Мост остановится, приложения через него останутся без сети")).toBeVisible();
  expect(errors).toEqual([]);
});

test("перенос: «Заменить всё» - вопрос на месте ряда кнопок, спиннер без прыжка", async ({ page }) => {
  // Без плавной докрутки: меряем положение вопроса, а не кадр прокрутки.
  await page.emulateMedia({ reducedMotion: "reduce" });
  const errors = await open(page, "still&platform=win&importslow", { width: 760, height: 600 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  const card = page.getByRole("region", { name: "Перенос на другой компьютер" });
  await card.getByRole("button", { name: "Загрузить из файла" }).click();
  await card.getByRole("radio", { name: /Заменить всё/ }).click();
  const replaceBtn = card.getByRole("button", { name: "Заменить всё" });
  // Где ряд кнопок - от верха карточки (вопрос может докрутить страницу).
  const offset = async (l: Locator) => (await l.boundingBox())!.y - (await card.boundingBox())!.y;
  const at = await offset(replaceBtn);
  await replaceBtn.click();
  const q = card.getByRole("group", { name: "Подтверждение" });
  await expect(q.getByText("Заменить всё?")).toBeVisible();
  await expect(q.getByText("Перед заменой программа сохранит копию")).toBeVisible();
  // Ряд кнопок спрятан, вопрос - на его месте.
  await expect(replaceBtn).toBeHidden();
  await expect(card.getByRole("button", { name: "Отмена" })).toHaveCount(1);
  expect(Math.abs((await offset(q)) - at)).toBeLessThanOrEqual(2);
  const btn = q.getByRole("button", { name: "Заменить", exact: true });
  await expectQuietDanger(btn);
  const w = (await btn.boundingBox())!.width;
  await btn.click();
  await expect(q).toHaveAttribute("aria-busy", "true");
  expect(Math.round((await btn.boundingBox())!.width)).toBe(Math.round(w));
  // Пока идёт, Esc и клик мимо вопрос не снимают.
  await page.keyboard.press("Escape");
  await expect(q).toBeVisible();
  await expect(card.getByText(/Готово: загружено/)).toBeVisible({ timeout: 5000 });
  expect(errors).toEqual([]);
});

test("«Вернуть как было»: строка «Отключить Clod Helper» становится вопросом", async ({ page }) => {
  const errors = await open(page, "still&platform=win", { width: 760, height: 600 });
  await page.getByRole("tab", { name: "Настройки" }).click();
  const card = page.getByRole("region", { name: "Вернуть как было" });
  await card.scrollIntoViewIfNeeded();
  const off = card.getByRole("button", { name: "Отключить" });
  await off.click();
  const q = card.getByRole("group", { name: "Подтверждение" });
  await expect(q.getByText("Отключить Clod Helper?")).toBeVisible();
  await expect(q.getByText(/Windows может спросить разрешение администратора/)).toBeVisible();
  // Описание и кнопка строки спрятаны - вопрос на их месте.
  await expect(card.getByText(/Снимет настройки прокси и защиту/)).toBeHidden();
  await expectQuietDanger(q.getByRole("button", { name: "Отключить" }));
  await page.keyboard.press("Escape");
  await expect(q).toHaveCount(0);
  await expect(off).toBeFocused();
  expect(errors).toEqual([]);
});
