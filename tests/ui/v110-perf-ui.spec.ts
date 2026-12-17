import { expect, test, type Page } from "@playwright/test";

/*
  Анимации без утечек и лишних кадров.
  - Бесконечные петли (дыхание орба, волны и свечение окна обновления) - CSS:
    петля framer-motion после снятия элемента крутилась дальше вхолостую, и
    окно без фокуса просило кадры всё чаще.
  - Снег: около 30 кадров в секунду, холст и спрайты живут между циклами
    «активно - простой», плотность холста не выше 1.5 и следует за масштабом экрана.
  - Кристалл поворачивается шагами: раскладка не на каждом кадре монитора.
*/

test.use({ deviceScaleFactor: 2 });

type Win = { __focus: boolean; __setFocus: (f: boolean) => void; __raf: number; __canvases: number; __canvasSizes: number };

/** Фокус окна под управлением теста, счётчики запросов кадров и холстов. */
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
    w.__canvases = 0;
    const create = document.createElement.bind(document);
    document.createElement = ((tag: string, opts?: ElementCreationOptions) => {
      if (tag.toLowerCase() === "canvas") w.__canvases++;
      return create(tag, opts);
    }) as typeof document.createElement;
    // Присвоение размера холсту заново выделяет его буфер.
    w.__canvasSizes = 0;
    for (const prop of ["width", "height"] as const) {
      const d = Object.getOwnPropertyDescriptor(HTMLCanvasElement.prototype, prop)!;
      Object.defineProperty(HTMLCanvasElement.prototype, prop, {
        ...d,
        set(v: number) {
          w.__canvasSizes++;
          d.set!.call(this, v);
        },
      });
    }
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

test("орб: пульс загрузки - CSS-петля, после циклов фокуса и загрузки в покое кадров нет", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await instrument(page);
  // Статус моста приходит, только когда тест разрешит: до этого орб в загрузке.
  await page.addInitScript(() => {
    type Invoke = (cmd: string, ...rest: unknown[]) => Promise<unknown>;
    const w = window as unknown as { __statusGate: Promise<void>; __releaseStatus: () => void };
    w.__statusGate = new Promise((r) => (w.__releaseStatus = r));
    let internals: { invoke: Invoke } | undefined;
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      configurable: true,
      get: () => internals,
      set(v: { invoke: Invoke }) {
        const invoke = v.invoke;
        v.invoke = async (cmd, ...rest) => {
          if (cmd === "shim_status") await w.__statusGate;
          return invoke.call(v, cmd, ...rest);
        };
        internals = v;
      },
    });
  });
  // Главное окно без статуса показывает заставку, а попап у трея - орб в загрузке.
  await page.goto("/mock.html?nowinter&view=tray");
  const loading = () => cssAnimations(page, "orb-loading");
  await expect.poll(() => loading().then((a) => a.length), { timeout: 20_000 }).toBe(1);
  expect(await loading()).toEqual([{ duration: 1400, iterations: Infinity }]);

  for (let i = 0; i < 20; i++) {
    await setFocus(page, false);
    await expect(page.locator(".orb-loading")).toHaveCount(0);
    await setFocus(page, true);
    await expect(page.locator(".orb-loading")).toHaveCount(1);
  }

  // Статус пришёл: пульс сменился дыханием.
  await page.evaluate(() => (window as unknown as { __releaseStatus: () => void }).__releaseStatus());
  await expect(page.locator(".orb-breathe")).toHaveCount(1);
  expect(await loading()).toEqual([]);

  await expectAsleepWithoutFrames(page);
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

test("снег: около 30 кадров в секунду, холст не пересоздаётся, в покое кадров нет", async ({ page }) => {
  const errors = await open(page, "winter&still");
  const canvas = page.getByTestId("snowfall");
  await expect(canvas).toBeVisible();

  // Плотность холста не выше 1.5 (окно в масштабе 200%).
  const size = await canvas.evaluate((el) => {
    const c = el as HTMLCanvasElement;
    return { w: c.width, h: c.height, cw: c.clientWidth, ch: c.clientHeight };
  });
  expect(size.w).toBe(Math.round(size.cw * 1.5));
  expect(size.h).toBe(Math.round(size.ch * 1.5));

  // Петля идёт, но кадры просит не на каждом кадре монитора (было 60 в секунду).
  await page.mouse.move(300, 300);
  const frames = await framesDuring(page, 2000);
  expect(frames).toBeGreaterThan(10);
  expect(frames).toBeLessThanOrEqual(75);

  // Циклы «активно - простой» только останавливают и запускают петлю.
  const before = await page.evaluate(() => {
    const w = window as unknown as Win;
    return { canvases: w.__canvases, sizes: w.__canvasSizes };
  });
  for (let i = 0; i < 5; i++) {
    await setFocus(page, false);
    await page.waitForTimeout(80);
    await setFocus(page, true);
    await page.waitForTimeout(80);
  }
  const after = await page.evaluate(() => {
    const w = window as unknown as Win;
    return { canvases: w.__canvases, sizes: w.__canvasSizes };
  });
  expect(after).toEqual(before);
  expect(await framesDuring(page, 500)).toBeGreaterThan(0);

  await expectAsleepWithoutFrames(page);
  expect(errors).toEqual([]);
});

test("снег: перенос окна на экран с другим масштабом подгоняет плотность холста", async ({ page }) => {
  const errors = await open(page, "winter&still");
  const canvas = page.getByTestId("snowfall");
  await expect(canvas).toBeVisible();
  const size = () =>
    canvas.evaluate((el) => {
      const c = el as HTMLCanvasElement;
      return { w: c.width, h: c.height };
    });
  const css = await canvas.evaluate((el) => ({ w: el.clientWidth, h: el.clientHeight }));
  expect(await size()).toEqual({ w: Math.round(css.w * 1.5), h: Math.round(css.h * 1.5) });

  // Размер окна в CSS-пикселях тот же, фокус не меняется - меняется только масштаб.
  const view = page.viewportSize()!;
  const cdp = await page.context().newCDPSession(page);
  const scale = (deviceScaleFactor: number) =>
    cdp.send("Emulation.setDeviceMetricsOverride", { ...view, deviceScaleFactor, mobile: false });
  await scale(1);
  await expect.poll(size).toEqual(css);
  await scale(2);
  await expect.poll(size).toEqual({ w: Math.round(css.w * 1.5), h: Math.round(css.h * 1.5) });
  expect(errors).toEqual([]);
});

test("кристалл поворачивается шагами: раскладка не на каждом кадре", async ({ page }) => {
  const errors = await open(page, "winter&still");
  const crystal = page.getByTestId("winter-crystal").locator(".winter-crystal");
  await expect(crystal).toHaveCSS("animation-timing-function", /^steps\(2880/);
  expect(await cssAnimations(page, "winter-crystal")).toEqual([{ duration: 360_000, iterations: Infinity }]);

  // Снег и поллинг не мешают счёту: снег прячем, мышь двигаем (окно активно).
  await page.addStyleTag({ content: "[data-testid=snowfall]{display:none}" });
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Performance.enable");
  const layouts = async () =>
    (await cdp.send("Performance.getMetrics")).metrics.find((m) => m.name === "LayoutCount")?.value ?? 0;
  await page.mouse.move(300, 300);
  const a = await layouts();
  await page.waitForTimeout(2000);
  const n = (await layouts()) - a;
  // Плавный поворот давал раскладку на каждом кадре (около 120 за 2 с при 60 Гц),
  // шагами - 8 в секунду.
  expect(n).toBeLessThanOrEqual(40);
  expect(errors).toEqual([]);
});
