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

/*
  1.1.0: главное - карточками. Сначала свёрнуты (заголовок и строка),
  по клику раскрываются: картинка, подробности, «Где найти». Открыта одна.
  Пункты без title - коротким списком «И ещё».
*/
test("1.1.0 на Windows: карточки свёрнуты, раскрываются по одной, картинки грузятся", async ({ page }) => {
  const { d, errors } = await dialog(page, "whatsnew=1.1.0&from=1.0.0&platform=win");
  await expect(d.getByText("Главное")).toBeVisible();
  const vpn = d.getByRole("button", { name: /Прокси через VPN/ });
  const noProxy = d.getByRole("button", { name: /Запуск программы без прокси/ });
  await expect(vpn).toHaveAttribute("aria-expanded", "false");
  await expect(d.getByText(/Где найти/)).toHaveCount(0);

  await vpn.click();
  await expect(vpn).toHaveAttribute("aria-expanded", "true");
  await expect(d.getByText(/Где найти: Настройки/)).toBeVisible();
  const img = d.locator("img").first();
  await expect(img).toBeVisible();
  await expect.poll(() => img.evaluate((i: HTMLImageElement) => i.complete && i.naturalWidth > 0)).toBe(true);

  // Открыли другую - первая свернулась.
  await noProxy.click();
  await expect(noProxy).toHaveAttribute("aria-expanded", "true");
  await expect(vpn).toHaveAttribute("aria-expanded", "false");
  await noProxy.click();
  await expect(noProxy).toHaveAttribute("aria-expanded", "false");

  // Только Windows: своя карточка про Store; про Mac и Linux - нет.
  await expect(d.getByRole("button", { name: /Видно, как обновляется Claude Desktop/ })).toBeAttached();
  await expect(d.getByText("И ещё")).toBeAttached();
  await expect(d.getByText(/Microsoft Store можно найти/)).toBeAttached();
  expect(errors).toEqual([]);
});

test("1.1.0: у каждой карточки есть картинка, и она на месте", async ({ page }) => {
  const { d } = await dialog(page, "whatsnew=1.1.0&from=1.0.0&platform=win");
  const cards = d.locator("button[aria-expanded]");
  const n = await cards.count();
  expect(n).toBeGreaterThanOrEqual(5);
  for (let i = 0; i < n; i++) {
    await cards.nth(i).click();
    const img = d.locator("img").first();
    await expect(img).toBeVisible();
    await expect.poll(() => img.evaluate((el: HTMLImageElement) => el.complete && el.naturalWidth > 0)).toBe(true);
  }
});

test("1.1.0 на Linux: карточки про VPN нет, обновление Claude - своё", async ({ page }) => {
  const { d, errors } = await dialog(page, "whatsnew=1.1.0&from=1.0.0&platform=linux");
  await expect(d.getByText("Главное")).toBeVisible();
  await expect(d.getByRole("button", { name: /Прокси через VPN/ })).toHaveCount(0);
  await expect(d.getByRole("button", { name: /Запуск программы без прокси/ })).toBeVisible();
  await expect(d.getByText(/Microsoft Store/)).toHaveCount(0);
  expect(errors).toEqual([]);
});
