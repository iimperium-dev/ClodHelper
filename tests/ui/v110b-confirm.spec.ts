import { expect, test, type Locator, type Page } from "@playwright/test";

/*
  Подтверждение удаления «вопрос прямо в строке» (1.1.0): строка сама
  становится вопросом - приглушённая иконка, «Убрать …?», под ним что
  случится, справа «Отмена» и спокойная кнопка с красным текстом. Ничего не
  выезжает под строкой, высота строки та же. Так же в сетке, в окне
  настроек приложения, у прокси и резервов, у сайтов, в переносе настроек и в
  «Вернуть как было». В сетке вопросом становится ряд плиток - ничего не
  сдвигается.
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
  // Диктор с «Отмена» слышит и сам вопрос, и что случится.
  await expect(q).toHaveAccessibleDescription("Убрать Telegram? Программа останется на компьютере");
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
  // «Меньше движения»: строка возвращается сразу, фокус не теряется и после.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.keyboard.press("Enter");
  await expect(ask(page).getByRole("button", { name: "Отмена" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(ask(page)).toHaveCount(0);
  await expect(minus).toBeFocused();
  await page.waitForTimeout(200);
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

/** Где стоят плитки и папки (без покачивания: по месту в раскладке). */
const places = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>("[data-drop-app], section[data-drop-folder]")].map((el) => {
      const r = el.getBoundingClientRect();
      return `${el.dataset.dropApp ?? el.dataset.dropFolder}:${Math.round(r.x)},${Math.round(r.y)},${Math.round(r.height)}`;
    }),
  );

test("сетка: ряд плиток становится вопросом, ничего не сдвигается (700 и 760)", async ({ page }) => {
  for (const size of [
    { width: 700, height: 580 },
    { width: 760, height: 600 },
  ]) {
    const errors = await open(page, "still", size);
    await go(page, "Приложения");
    await page.getByRole("radio", { name: "Сетка" }).click();
    const tile = page.locator('[data-drop-app="codex"]');
    await expect(tile).toBeVisible();
    const before = await places(page);
    // Средняя плитка папки: соседи и слева, и справа.
    await page.getByText("ChatGPT Codex", { exact: true }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Убрать из списка" }).click();
    await expect(ask(page).getByText("Убрать ChatGPT Codex?")).toBeVisible();
    await expect(ask(page).getByText("Программа останется на компьютере")).toBeVisible();
    // Ни плитки, ни папки не сдвинулись: вопрос встал поверх ряда.
    expect(await places(page)).toEqual(before);
    const t = (await tile.boundingBox())!;
    const q = (await ask(page).boundingBox())!;
    expect(q.y).toBeGreaterThanOrEqual(t.y - 1);
    expect(q.y + q.height).toBeLessThanOrEqual(t.y + t.height + 1);
    const folder = page.locator("div[data-drop-folder]").filter({ has: ask(page) });
    expect(Math.abs(q.width - (await folder.boundingBox())!.width)).toBeLessThanOrEqual(4);
    // Плитки ряда спрятаны на своих местах, в вопросе - приглушённая иконка.
    for (const name of ["Claude Desktop", "ChatGPT Codex", "Antigravity"]) {
      await expect(page.getByText(name, { exact: true })).toBeHidden();
    }
    await expect(page.getByText("Google Chrome", { exact: true })).toBeVisible();
    await expect(ask(page).locator("span.opacity-40")).toHaveCount(1);
    await expect(ask(page).getByRole("button", { name: "Отмена" })).toBeFocused();
    await expectQuietDanger(ask(page).getByRole("button", { name: "Убрать" }));
    await page.keyboard.press("Escape");
    await expect(ask(page)).toHaveCount(0);
    for (const name of ["Claude Desktop", "ChatGPT Codex", "Antigravity"]) {
      await expect(page.getByText(name, { exact: true })).toBeVisible();
    }
    expect(await places(page)).toEqual(before);
    expect(errors).toEqual([]);
  }
});

test("сетка: «−» в режиме упорядочивания - после Esc и «Отмена» фокус снова на «−»", async ({ page }) => {
  // Без покачивания плиток: проверяем фокус, а не анимацию.
  await page.emulateMedia({ reducedMotion: "reduce" });
  const errors = await open(page);
  await go(page, "Приложения");
  await page.getByRole("radio", { name: "Сетка" }).click();
  await page.getByText("VS Code", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Выбрать" }).click();
  const minus = page.getByRole("button", { name: "Убрать VS Code" });
  await minus.focus();
  await page.keyboard.press("Enter");
  await expect(ask(page).getByText("Убрать VS Code?")).toBeVisible();
  await expect(ask(page).getByRole("button", { name: "Отмена" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(ask(page)).toHaveCount(0);
  await expect(minus).toBeFocused();
  // И не теряется кадром позже, когда плитки снова видны.
  await page.waitForTimeout(200);
  await expect(minus).toBeFocused();
  // То же через «Отмена»; режим упорядочивания не выключается.
  await page.keyboard.press("Enter");
  await expect(ask(page)).toBeVisible();
  await ask(page).getByRole("button", { name: "Отмена" }).click();
  await expect(ask(page)).toHaveCount(0);
  await expect(minus).toBeFocused();
  await expect(page.getByRole("button", { name: "Готово" })).toBeVisible();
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
  // Сайт Instagram выбран на этом прокси - уйдёт на «Авто» (remap_assignments).
  await expect(ask(page).getByText("Instagram перейдёт на «Авто»")).toBeVisible();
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
  // В строке - одна строка; что Claude уйдёт на «Авто» - в подсказке и для диктора.
  await expect(ask(page).getByText("Основным станет 93.1.2.3", { exact: true })).toBeVisible();
  await expect(ask(page).locator(".sr-only")).toHaveText("Основным станет 93.1.2.3. Claude перейдёт на «Авто»");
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
  await expect(ask(page).getByText("Мост остановится, приложения без сети")).toBeVisible();
  await expect(ask(page).locator('[title="Мост остановится, приложения через него останутся без сети"]')).toHaveCount(1);
  expect(errors).toEqual([]);
});

test("прокси: необратимое первым - «Резервы удалятся» видно и при длинном последствии, строка не растёт", async ({ page }) => {
  await page.addInitScript(() => {
    (window as unknown as { __mockOverrides: unknown }).__mockOverrides = {
      proxy_labels_get: { "http://u:p@185.68.187.138:8000": "Claude main", "socks5://u:p@93.1.2.3:1080": "Резервный немецкий" },
      proxy_assignments_get: { anthropic: 0, openai: 0, telegram: 0 },
      proxy_backups_get: { "http://u:p@185.68.187.138:8000": ["http://u:p@5.6.7.8:1080", "http://u:p@5.6.7.9:1080"] },
    };
  });
  const errors = await open(page);
  await go(page, "Прокси");
  // Строка прокси - клетка InPlaceConfirm: прежнее содержимое держит её высоту, вопрос поверх.
  const row = page.getByText("Claude main", { exact: true }).locator("xpath=ancestor::div[contains(concat(' ', @class, ' '), ' grid ')][1]");
  const before = (await row.boundingBox())!.height;
  await page.getByText("Claude main", { exact: true }).hover();
  await page.getByRole("button", { name: "Удалить", exact: true }).first().click();
  await expect(ask(page).getByText("Удалить прокси «Claude main»?")).toBeVisible();
  // В строке - одна строка, необратимое первым; полный текст - в подсказке и для диктора.
  const full = "Резервы (2) удалятся. Основным станет «Резервный немецкий». Claude и ещё 2 перейдут на «Авто»";
  const note = ask(page).locator(`[title="${full}"]`);
  await expect(note.locator("[aria-hidden]")).toHaveText("Резервы (2) удалятся");
  await expect(note.locator(".sr-only")).toHaveText(full);
  // Не под многоточием и в одну строку: строка прокси той же высоты, что до вопроса.
  expect(await note.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  expect(Math.abs((await row.boundingBox())!.height - before)).toBeLessThanOrEqual(1);
  expect(errors).toEqual([]);
});

test("резерв: строка резерва становится вопросом той же высоты, без красной рамки и пилюли", async ({ page }) => {
  await page.addInitScript(() => {
    (window as unknown as { __mockOverrides: unknown }).__mockOverrides = {
      proxy_backups_get: { "socks5://u:p@93.1.2.3:1080": ["http://u:p@5.6.7.8:1080"] },
    };
  });
  const errors = await open(page);
  await go(page, "Прокси");
  // Резервы - по клику на прокси.
  await page.getByText(/1 резерв/).first().click();
  const ip = page.getByText("5.6.7.8", { exact: true });
  await expect(ip).toBeVisible();
  const row = page.locator('div[class*="group/b"]');
  await expect(row).toHaveCount(1);
  const before = await height(row);
  await ip.hover();
  const trash = page.getByRole("button", { name: "Убрать резерв" });
  await trash.click();
  const q = row.getByRole("group", { name: "Подтверждение" });
  await expect(q.getByText("Убрать резерв 5.6.7.8?")).toBeVisible();
  await expect(q.getByText("Других резервов у прокси нет")).toBeVisible();
  await expect(ip).toBeHidden();
  expect(Math.abs((await height(row)) - before)).toBeLessThanOrEqual(1);
  await expect(row.locator('[class*="border-vb-loss"]')).toHaveCount(0);
  await expect(q.getByRole("button", { name: "Да", exact: true })).toHaveCount(0);
  await expect(q.locator("span.opacity-40")).toHaveCount(1);
  await expect(q.getByRole("button", { name: "Отмена" })).toBeFocused();
  await expectQuietDanger(q.getByRole("button", { name: "Убрать" }));
  // Esc - отмена, фокус - на корзину, с которой спросили.
  await page.keyboard.press("Escape");
  await expect(q).toHaveCount(0);
  await expect(ip).toBeVisible();
  await expect(trash).toBeFocused();
  // Ответили «Убрать» - резерва нет.
  await page.keyboard.press("Enter");
  await q.getByRole("button", { name: "Убрать" }).click();
  await expect(ip).toHaveCount(0);
  await expect(ask(page)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("сайты: «Удалить» - вопрос на месте ряда кнопок, без красной пилюли «Да»", async ({ page }) => {
  const errors = await open(page);
  await go(page, "Сайты");
  const site = page.locator('[data-site-id="s1"]');
  await site.getByRole("button", { name: "YouTube", exact: true }).click();
  const del = site.getByRole("button", { name: "Удалить", exact: true });
  const peek = site.getByRole("button", { name: "Подсмотреть адреса" });
  await expect(peek).toBeVisible();
  await del.click();
  const q = site.getByRole("group", { name: "Подтверждение" });
  await expect(q.getByText("Удалить YouTube?")).toBeVisible();
  await expect(q.getByText("Сайт пойдёт напрямую, мимо прокси")).toBeVisible();
  // Ряд кнопок спрятан - вопрос на его месте.
  await expect(peek).toBeHidden();
  await expect(q.getByRole("button", { name: "Да", exact: true })).toHaveCount(0);
  await expect(q.getByRole("button", { name: "Отмена" })).toBeFocused();
  await expectQuietDanger(q.getByRole("button", { name: "Удалить" }));
  await page.keyboard.press("Escape");
  await expect(q).toHaveCount(0);
  await expect(del).toBeFocused();
  // Ответили «Удалить» - сайта нет.
  await del.click();
  await q.getByRole("button", { name: "Удалить" }).click();
  await expect(site).toHaveCount(0);
  // Выключенный сайт - честно: просто уйдёт из списка. Вопрос не приглушён.
  const off = page.locator('[data-site-id="s4"]');
  await off.getByRole("button", { name: "Discord", exact: true }).click();
  await off.getByRole("button", { name: "Удалить", exact: true }).click();
  await expect(off.getByRole("group", { name: "Подтверждение" }).getByText("Сайт уже выключен и просто уйдёт из списка")).toBeVisible();
  await expect(off).toHaveCSS("opacity", "1");
  await page.keyboard.press("Escape");
  await expect(off.getByRole("group", { name: "Подтверждение" })).toHaveCount(0);
  await expect(off).toHaveCSS("opacity", "0.6");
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
