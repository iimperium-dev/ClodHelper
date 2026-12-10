import { expect, test, type Page } from "@playwright/test";

/*
  «Что нового» после обновления через несколько выпусков: Mac с 0.9.4 шёл
  сразу на 0.9.8, а всё новое для него было в 0.9.5 (0.9.6 и 0.9.7 - только
  для Windows). Окно показывает пункты всех версий после той, что стояла.
*/

const MAC_UA =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

async function dialog(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(`/mock.html?still&${query}`);
  const d = page.getByRole("dialog", { name: "Что нового" });
  await expect(d).toBeVisible();
  return { d, errors };
}

test.describe("Mac", () => {
  test.use({ userAgent: MAC_UA });

  test("с 0.9.4 на 0.9.8 - новшества 0.9.5 тоже видны, пунктов только для Windows нет", async ({ page }) => {
    const { d, errors } = await dialog(page, "whatsnew=0.9.8&from=0.9.4");
    await expect(d.getByText("v0.9.8")).toBeVisible();
    await expect(d.getByText(/Mac снова получает обновления/)).toBeVisible();
    await expect(d.getByText(/Мост можно поставить на паузу/)).toBeVisible();
    await expect(d.getByText(/только AI-сервисы/)).toBeAttached();
    await expect(d.getByText(/PowerShell/)).toHaveCount(0);
    await expect(d.getByText(/VCRUNTIME140/)).toHaveCount(0);
    // Пункты не повторяются.
    const texts = await d.getByRole("listitem").allInnerTexts();
    expect(new Set(texts).size).toBe(texts.length);
    expect(errors).toEqual([]);
  });

  test("с 0.9.5 на 0.9.8 - только новое после 0.9.5", async ({ page }) => {
    const { d, errors } = await dialog(page, "whatsnew=0.9.8&from=0.9.5");
    await expect(d.getByText(/Mac снова получает обновления/)).toBeVisible();
    await expect(d.getByText(/Мост можно поставить на паузу/)).toHaveCount(0);
    expect(errors).toEqual([]);
  });
});

test("Windows с 0.9.5 на 0.9.8 - пункты 0.9.6-0.9.8 для Windows без повторов", async ({ page }) => {
  const { d, errors } = await dialog(page, "whatsnew=0.9.8&from=0.9.5&platform=win");
  await expect(d.getByText(/PowerShell/)).toBeVisible();
  // В 0.9.6 и 0.9.7 один и тот же пункт про VCRUNTIME140 - показан один раз.
  await expect(d.getByText(/VCRUNTIME140/)).toHaveCount(1);
  await expect(d.getByText(/Mac снова получает обновления/)).toHaveCount(0);
  await expect(d.getByText(/Мост можно поставить на паузу/)).toHaveCount(0);
  expect(errors).toEqual([]);
});
