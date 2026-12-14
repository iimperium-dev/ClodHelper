import { expect, test, type Page } from "@playwright/test";

/*
  Анимации без утечек и лишних кадров.
  - Бесконечные петли (дыхание орба, волны и свечение окна обновления) - CSS:
    петля framer-motion после снятия элемента крутилась дальше вхолостую, и
    окно без фокуса просило кадры всё чаще.
*/

test.use({ deviceScaleFactor: 2 });

type Win = { __focus: boolean; __setFocus: (f: boolean) => void; __raf: number };

/** Фокус окна под управлением теста и счётчик запросов кадров. */
async function instrument(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as Win;
    w.__focus = true;
    document.hasFocus = () => w.__focus;
    w.__setFocus = (f) => {
      w.__focus = f;
      window.dispatchEvent(new Event(f ? "focus" : "blur"));
    };
    w.__raf = 0;
    const raf = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (cb) => {
      w.__raf++;
      return raf(cb);
    };
  });
}

async function open(page: Page, query: string) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await instrument(page);
  await page.goto(`/mock.html?${query}`);
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  return errors;
}

const setFocus = (page: Page, f: boolean) => page.evaluate((v) => (window as unknown as Win).__setFocus(v), f);
const rafCount = (page: Page) => page.evaluate(() => (window as unknown as Win).__raf);

/** Сколько кадров страница просит за ms миллисекунд. */
async function framesDuring(page: Page, ms: number) {
  const a = await rafCount(page);
  await page.waitForTimeout(ms);
  return (await rafCount(page)) - a;
}

/** Окно без фокуса: проверить, что все петли встали и страница не просит кадров. */
async function expectAsleepWithoutFrames(page: Page) {
  await setFocus(page, false);
  await expect(page.locator("html")).toHaveClass(/ui-asleep/);
  // Разовые анимации (закрытие окна, появление) успевают доиграть.
  await page.waitForTimeout(1200);
  expect(await framesDuring(page, 1500)).toBe(0);
}

const cssAnimations = (page: Page, name: string) =>
  page.evaluate(
    (n) =>
      document
        .getAnimations()
        .filter((a) => (a as CSSAnimation).animationName === n)
        .map((a) => ({ duration: a.effect?.getTiming().duration, iterations: a.effect?.getTiming().iterations })),
    name,
  );

test("орб: дыхание - CSS-петля с прежним ритмом, после 20 циклов фокуса в покое кадров нет", async ({ page }) => {
  const errors = await open(page, "nowinter");
  // Два орба на «Обзоре»: в боковой панели и в заголовке.
  await expect.poll(() => cssAnimations(page, "orb-breathe-scale").then((a) => a.length)).toBe(2);
  expect(await cssAnimations(page, "orb-breathe-fade")).toEqual([
    { duration: 3200, iterations: Infinity },
    { duration: 3200, iterations: Infinity },
  ]);

  for (let i = 0; i < 20; i++) {
    await setFocus(page, true);
    await expect(page.locator(".orb-breathe")).toHaveCount(2);
    await setFocus(page, false);
    await expect(page.locator(".orb-breathe")).toHaveCount(0);
  }
  await expectAsleepWithoutFrames(page);
  expect(await cssAnimations(page, "orb-breathe-scale")).toEqual([]);
  expect(errors).toEqual([]);
});

test("окно обновления: волны и свечение - CSS-петли, после закрытий окна в покое кадров нет", async ({ page }) => {
  const errors = await open(page, "nowinter");
  const dialog = page.getByRole("dialog", { name: "Обновление Clod Helper" });
  for (let i = 0; i < 5; i++) {
    await page.getByRole("button", { name: "Обновить", exact: true }).click();
    await expect(dialog).toBeVisible();
    expect(await cssAnimations(page, "update-wave")).toEqual([
      { duration: 2200, iterations: Infinity },
      { duration: 2200, iterations: Infinity },
    ]);
    await dialog.getByRole("button", { name: "Позже" }).click();
    await expect(dialog).toHaveCount(0);
    expect(await cssAnimations(page, "update-wave")).toEqual([]);
  }
  await expectAsleepWithoutFrames(page);

  // Установка: свечение за кольцом прогресса тоже на CSS.
  await setFocus(page, true);
  await page.getByRole("button", { name: "Обновить", exact: true }).click();
  await dialog.getByRole("button", { name: "Обновить", exact: true }).click();
  await expect(dialog.getByText("Обновляю до 0.7.0")).toBeVisible();
  expect(await cssAnimations(page, "update-glow-fade")).toEqual([{ duration: 2400, iterations: Infinity }]);
  expect(errors).toEqual([]);
});

test("окно обновления при «уменьшить движение»: волн нет, свечение ровное", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const errors = await open(page, "nowinter");
  await page.getByRole("button", { name: "Обновить", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Обновление Clod Helper" });
  await expect(dialog).toBeVisible();
  expect(await cssAnimations(page, "update-wave")).toEqual([]);
  const waves = dialog.locator(".update-wave");
  await expect(waves).toHaveCount(2);
  for (const w of await waves.all()) await expect(w).toHaveCSS("opacity", "0");

  await dialog.getByRole("button", { name: "Обновить", exact: true }).click();
  await expect(dialog.getByText("Обновляю до 0.7.0")).toBeVisible();
  expect(await cssAnimations(page, "update-glow-fade")).toEqual([]);
  await expect(dialog.locator(".update-glow")).toHaveCSS("opacity", "0.75");
  expect(errors).toEqual([]);
});
