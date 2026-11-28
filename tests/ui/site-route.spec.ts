import { expect, test, type Page } from "@playwright/test";

/*
  «Сайты»: строка «Куда пойдёт адрес» - ответ по ссылке: через прокси (в списке / AI /
  весь трафик), напрямую (нет в списке / выключен), мусор, сайты не работают.
*/

async function open(page: Page, query = "") {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize({ width: 760, height: 600 });
  await page.goto(`/mock.html?still&platform=win&${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Сайты" }).click();
  await expect(page.getByRole("heading", { name: "Сайты" })).toBeVisible();
  return errors;
}

const field = (page: Page) => page.getByRole("textbox", { name: "Куда пойдёт адрес" });
const answer = (page: Page) => page.getByTestId("site-route-answer");

test("ссылка с путём на поддомен входит в YouTube, прокси с флагом", async ({ page }) => {
  const errors = await open(page);
  await field(page).fill("https://m.youtube.com/watch?v=dQw4w9WgXcQ");
  await expect(answer(page)).toContainText("Через прокси");
  await expect(answer(page)).toContainText("входит в YouTube");
  await expect(answer(page).locator("img")).toHaveCount(1); // флаг страны прокси
  await expect(answer(page)).toContainText("m.youtube.com");
  expect(errors).toEqual([]);
});

test("ответ приходит после паузы ввода, по Enter - сразу", async ({ page }) => {
  await open(page);
  // Буквы идут подряд быстрее паузы ввода: по буквам мост не спрашивают.
  await field(page).pressSequentially("chatgpt.com");
  await expect(answer(page)).toContainText("AI-сервисы всегда идут через прокси");
  const calls = await page.evaluate(() => (window as unknown as { __routeCalls: string[] }).__routeCalls);
  expect(calls).toEqual(["chatgpt.com"]); // по буквам не спрашивали
  await field(page).fill("claude.ai");
  await field(page).press("Enter");
  await expect(answer(page)).toContainText("AI-сервис");
});

test("сайта нет в списке: «В список» добавляет его", async ({ page }) => {
  await open(page);
  await field(page).fill("example.org");
  await expect(answer(page)).toContainText("Напрямую");
  await expect(answer(page)).toContainText("этого сайта нет в списке");
  await answer(page).getByRole("button", { name: "В список" }).click();
  await expect(page.getByRole("switch", { name: "example.org через прокси" })).toBeVisible();
  await expect(answer(page)).toContainText("Через прокси");
  await expect(answer(page)).toContainText("example.org в вашем списке");
});

test("сайт выключен: «Включить» включает", async ({ page }) => {
  await open(page);
  await field(page).fill("discord.com/channels/1");
  await expect(answer(page)).toContainText("сайт в списке, но выключен");
  await answer(page).getByRole("button", { name: "Включить" }).click();
  await expect(answer(page)).toContainText("входит в Discord");
  await expect(page.getByRole("switch", { name: "Discord через прокси" })).toBeChecked();
});

test("мусор: «Не похоже на адрес сайта»; очистка прячет ответ", async ({ page }) => {
  await open(page);
  await field(page).fill("привет, как дела");
  await expect(answer(page)).toContainText("Не похоже на адрес сайта");
  await expect(answer(page).getByRole("button")).toHaveCount(0);
  await page.getByRole("button", { name: "Очистить адрес" }).click();
  await expect(field(page)).toHaveValue("");
  await expect(answer(page)).toHaveCount(0);
});

test("режим «весь трафик»", async ({ page }) => {
  await open(page, "sitesall");
  await field(page).fill("example.org");
  await expect(answer(page)).toContainText("весь трафик идёт через прокси");
});

test("сайты не работают: честно, без «через прокси»", async ({ page }) => {
  await open(page, "sitesdead");
  await field(page).fill("youtube.com");
  await expect(answer(page)).toContainText("Пока напрямую");
  await expect(answer(page)).toContainText("сайты выключены - см. выше");
  await expect(answer(page)).not.toContainText("в мосте не запущен");
  await expect(answer(page)).toContainText("Когда сайты заработают");
  await expect(answer(page)).not.toContainText("Через прокси");
});

test("команда site_route не ответила: ответ по списку сайтов с пометкой, без обвинения моста", async ({ page }) => {
  const errors = await open(page, "routefail");
  await field(page).fill("m.youtube.com/x");
  await expect(answer(page)).toContainText("Через прокси");
  await expect(answer(page)).toContainText("входит в YouTube");
  await expect(answer(page)).toContainText("режим «весь трафик» тут не учтён");
  await expect(answer(page)).not.toContainText("мост не ответил");
  await field(page).fill("example.org");
  await expect(answer(page)).toContainText("этого сайта нет в списке");
  await answer(page).getByRole("button", { name: "В список" }).click();
  await expect(answer(page)).toContainText("example.org в вашем списке");
  await field(page).fill("discord.com");
  await expect(answer(page)).toContainText("сайт в списке, но выключен");
  expect(errors).toEqual([]);
});

test("пока статус сайтов не прочитан, ответа нет: «Проверяю…», потом честный ответ", async ({ page }) => {
  const errors = await open(page, "sitesdead&statusslow");
  await field(page).fill("youtube.com");
  await expect(answer(page)).toContainText("Проверяю…");
  await expect(answer(page)).not.toContainText("Через прокси");
  await expect(answer(page)).toContainText("Пока напрямую");
  await expect(answer(page)).not.toContainText("Проверяю…");
  expect(errors).toEqual([]);
});

test("имя с буквой «s» тоже понимается как сайт из списка", async ({ page }) => {
  await open(page);
  await field(page).fill("disc");
  await expect(answer(page)).toContainText("Discord - discord.com");
  await expect(answer(page)).toContainText("сайт в списке, но выключен");
});

test("часть имени сайта из списка понимается как этот сайт", async ({ page }) => {
  await open(page);
  await field(page).fill("you");
  await expect(answer(page)).toContainText("входит в YouTube");
  await expect(answer(page)).toContainText("YouTube - youtube.com");
  await field(page).fill("zzzz");
  await expect(answer(page)).toContainText("Не похоже на адрес сайта");
  await expect(answer(page)).toContainText("например youtube.com");
});

test("высота ответа одна для всех видов: список ниже не прыгает", async ({ page }) => {
  await open(page);
  const list = page.getByRole("switch", { name: "YouTube через прокси" });
  const ys: number[] = [];
  const cases: [string, string][] = [
    ["https://m.youtube.com/x", "входит в YouTube"],
    ["chatgpt.com", "AI-сервисы всегда"],
    ["example.org", "этого сайта нет в списке"],
    ["discord.com", "сайт в списке, но выключен"],
    ["мусор мусор", "Не похоже на адрес сайта"],
  ];
  for (const [v, text] of cases) {
    await field(page).fill(v);
    await expect(answer(page)).toContainText(text);
    if (ys.length === 0) ys.push(Math.round((await list.boundingBox())!.y));
    // Высота ответа постоянная: список остаётся на месте.
    else await expect.poll(async () => Math.round((await list.boundingBox())!.y)).toBe(ys[0]);
  }
});
