import { expect, test, type Locator, type Page } from "@playwright/test";

/*
  Стыки 1.1.0: подтверждение опасного действия везде в одном виде - вопрос
  прямо в строке («вопрос в строке» группы confirm). Здесь места, которых не
  было в той группе: очистка данных в «Инструментах» и остановка моста в трее.
  Никаких красных плашек под строкой и красных заливок у кнопки ответа.
*/

async function open(page: Page, query = "still", size = { width: 700, height: 580 }) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.setViewportSize(size);
  await page.goto(`/mock.html?${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  return errors;
}

/** Кнопка ответа - спокойная кнопка формы: фон и рамка как у secondary, красный - только текст. */
async function expectQuietDanger(btn: Locator) {
  await btn.page().mouse.move(1, 1);
  await expect(btn).toBeVisible();
  const read = () =>
    btn.evaluate((el) => {
      const probe = document.createElement("div");
      probe.className = "bg-vb-surface-2 border border-vb-border text-vb-loss";
      document.body.appendChild(probe);
      const p = getComputedStyle(probe);
      const want = [p.backgroundColor, p.borderTopColor, p.color];
      probe.remove();
      const s = getComputedStyle(el);
      return JSON.stringify([s.backgroundColor, s.borderTopColor, s.color]) === JSON.stringify(want);
    });
  await expect.poll(read).toBe(true);
}

test("очистка данных: заголовок карточки сам становится вопросом, настройки рядом его не снимают", async ({ page }) => {
  const errors = await open(page, "still&platform=win");
  await page.getByRole("tab", { name: "Инструменты" }).click();
  const card = page.locator("section").filter({ hasText: "Очистка локальных данных Claude" });
  const eraser = card.getByRole("button", { name: "Очистить локальные данные Claude" });
  await expect(eraser).toBeEnabled({ timeout: 10_000 });
  await eraser.click();

  const q = card.getByRole("group", { name: "Подтверждение" });
  await expect(q.getByText("Очистить данные Claude?", { exact: true })).toBeVisible();
  // Под вопросом одной строкой - необратимое; что именно будет (и что закроется
  // Claude Code) - строкой под вопросом на всю ширину, не в колонке у кнопок.
  await expect(q.getByText("Отменить это нельзя", { exact: true })).toBeVisible();
  const detail = card.getByText(/Claude Code в терминале или редакторе тоже закроется/);
  await expect(detail).toBeVisible();
  await expect(q.getByText(/Claude Code в терминале/)).toHaveCount(0);
  // Заголовок карточки не растёт: вопрос той же высоты, что строка до него.
  const head = q.locator("xpath=../..");
  expect(Math.round((await head.boundingBox())!.height)).toBeLessThanOrEqual(66);
  expect(await q.getAttribute("aria-describedby")).toContain(await detail.getAttribute("id"));
  // Старой красной плашки под заголовком нет.
  await expect(page.getByText("Точно очистить?")).toHaveCount(0);
  await expect(card.getByRole("button", { name: /Да, очистить/ })).toHaveCount(0);
  await expect(q.getByRole("button", { name: "Отмена" })).toBeFocused();
  await expectQuietDanger(q.getByRole("button", { name: /^Очистить/ }));

  // Первый раз раскрылись подробности: выбор в них меняет последствие, вопрос остаётся.
  await card.getByRole("switch", { name: "Очистить Локальные чаты и проекты" }).click();
  await expect(q).toBeVisible();
  await expect(card.getByText(/Локальные чаты сохранятся архивом/)).toBeVisible();

  // Esc - отмена: заголовок как был.
  await page.keyboard.press("Escape");
  await expect(q).toHaveCount(0);
  await expect(card.getByText("Очистка локальных данных Claude")).toBeVisible();

  // «Очистить» в вопросе запускает очистку.
  await eraser.click();
  await card.getByRole("group", { name: "Подтверждение" }).getByRole("button", { name: /^Очистить/ }).click();
  await expect(card.getByText(/Готово - удалено/)).toBeVisible({ timeout: 15_000 });
  expect(errors).toEqual([]);
});

test("трей: вопрос перед остановкой моста - в том же виде, кнопка ответа без красной заливки", async ({ page }) => {
  const errors = await open(page, "view=tray&guard=all", { width: 332, height: 460 });
  await page.getByRole("button", { name: "Остановить мост" }).click();
  const q = page.getByTestId("tray-stop-confirm");
  await expect(q.getByText("Остановить мост?", { exact: true })).toBeVisible();
  await expect(q.getByText("Claude и Telegram останутся без связи, остальное пойдёт напрямую")).toBeVisible();
  await expect(q.getByRole("button", { name: "Отмена" })).toBeFocused();
  await expectQuietDanger(q.getByRole("button", { name: "Остановить", exact: true }));
  // Плашка без рамки - тот же фон, что у вопроса в строке.
  expect(await q.evaluate((el) => getComputedStyle(el).borderTopWidth)).toBe("0px");
  expect(errors).toEqual([]);
});
