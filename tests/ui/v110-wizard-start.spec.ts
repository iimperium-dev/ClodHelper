import { expect, test, type Page } from "@playwright/test";
import {
  BARE_HOST_HINT,
  isParseReject,
  parseProxyInput,
  parseProxyList,
  type ParsedProxy,
} from "../../src/lib/proxyParse";
import { QUICK_UNKNOWN, backupUrls, withBackups } from "../../src/lib/wizardProxy";

/*
  Первый шаг мастера «Вставьте прокси» (1.1.0).
  Разбор строки прокси - чистые тесты парсера (в поле ввода WebView меняет
  переводы строк на пробелы, поэтому каждый список проверяется в обоих видах).
  Быстрая проверка на стенде: ?pcheck=auth|refused|denied|timeout|protocol|other|socks|socksauth -
  причина сбоя (см. mock.html): одна причина и один совет, «Проверить снова» и
  «Всё равно дальше». window.__checked - адреса проверок,
  window.__wizInstalls - с чем запустилась установка, window.__poolWrites - записи пула.
*/

function one(raw: string): ParsedProxy {
  const r = parseProxyInput(raw);
  if (!r || isParseReject(r)) throw new Error(`не разобралось: ${JSON.stringify(raw)} - ${JSON.stringify(r)}`);
  return r;
}

function urls(raw: string): string[] {
  const r = parseProxyList(raw);
  if (!r || isParseReject(r)) throw new Error(`не разобралось: ${JSON.stringify(raw)} - ${JSON.stringify(r)}`);
  return r.map((p) => p.url);
}

/** Строки списка: как пришли (с переводами строк) и как их вставит поле ввода. */
const asPasted = (lines: string[]) => [lines.join("\n"), lines.join("\r\n"), lines.join(" ")];

test.describe("разбор строки прокси", () => {
  test("одна строка - как раньше", () => {
    expect(one("185.68.187.138:8000:user:pass")).toMatchObject({
      host: "185.68.187.138",
      port: 8000,
      username: "user",
      password: "pass",
      url: "http://user:pass@185.68.187.138:8000",
      confidence: "high",
    });
    expect(one("185.68.187.138:8000:user:pass").rest).toBeUndefined();
    expect(one("185.68.187.138:8000:user:pass").schemeGiven).toBeFalsy();
    expect(one("user:pass@1.2.3.4:8000").url).toBe("http://user:pass@1.2.3.4:8000");
    expect(one("1.2.3.4:8000@user:pass").url).toBe("http://user:pass@1.2.3.4:8000");
    expect(one("user:pass:1.2.3.4:8000").url).toBe("http://user:pass@1.2.3.4:8000");
    expect(one("1.2.3.4:8000 user:pass").url).toBe("http://user:pass@1.2.3.4:8000");
    expect(one("user:pass 1.2.3.4:8000").url).toBe("http://user:pass@1.2.3.4:8000");
    expect(one("1.2.3.4\t8000\tuser\tpass").url).toBe("http://user:pass@1.2.3.4:8000");
    expect(one("user pass 1.2.3.4 8000").url).toBe("http://user:pass@1.2.3.4:8000");
    expect(one("socks5://u:p@93.1.2.3:1080")).toMatchObject({ url: "socks5://u:p@93.1.2.3:1080", schemeGiven: true });
    expect(one("socks5h://u:p@93.1.2.3:1080").url).toBe("socks5://u:p@93.1.2.3:1080");
    expect(one("https://u:p@1.2.3.4:443").url).toBe("https://u:p@1.2.3.4:443");
    expect(one("http://u:p@185.68.187.138:8000/").url).toBe("http://u:p@185.68.187.138:8000");
    expect(one("1.2.3.4:8000")).toMatchObject({ url: "http://1.2.3.4:8000", username: undefined });
    expect(one("1.2.3.4:8000:user")).toMatchObject({ username: "user", password: "", confidence: "low" });
    // Домен-логин и цифровой пароль: обе трактовки возможны - выбор за человеком.
    const amb = one("proxy.example.com:8000:user.example.com:1234");
    expect(amb.confidence).toBe("low");
    expect(amb.url).toBe("http://user.example.com:1234@proxy.example.com:8000");
    expect(amb.alt?.url).toBe("http://proxy.example.com:8000@user.example.com:1234");
  });

  test("ошибки разбора - как раньше", () => {
    expect(parseProxyInput("185.12.34.56")).toEqual({ error: BARE_HOST_HINT });
    expect(parseProxyInput("http://1.2.3.4")).toEqual({ error: BARE_HOST_HINT });
    expect(parseProxyInput("socks4://u:p@1.2.3.4:1080")).toEqual({
      error: "Протокол socks4:// не поддерживается - нужен http, https или socks5.",
    });
    expect(parseProxyInput("Прокси: vless://abc@host.com:443")).toEqual({
      error: "Протокол vless:// не поддерживается - нужен http, https или socks5.",
    });
    expect(parseProxyInput("abc")).toBeNull();
    expect(parseProxyInput("   ")).toBeNull();
    expect(parseProxyInput("IP: 1.2.3.4")).toBeNull();
  });

  test("две строки «ip:port» - два прокси, а не логин и пароль", () => {
    for (const raw of [...asPasted(["1.2.3.4:8000", "1.2.3.5:8000"]), "1.2.3.4:8000:1.2.3.5:8000"]) {
      expect(urls(raw), raw).toEqual(["http://1.2.3.4:8000", "http://1.2.3.5:8000"]);
      const p = one(raw);
      expect(p.username).toBeUndefined();
      expect(p.alt).toBeUndefined();
      expect(p.rest?.map((r) => r.url)).toEqual(["http://1.2.3.5:8000"]);
    }
  });

  test("список ip:port:login:pass", () => {
    const lines = ["1.2.3.4:8000:u1:p1", "1.2.3.5:8000:u2:p2", "1.2.3.6:8000:u3:p3"];
    for (const raw of [...asPasted(lines), lines.join("\n") + "\n"]) {
      expect(urls(raw), raw).toEqual(["http://u1:p1@1.2.3.4:8000", "http://u2:p2@1.2.3.5:8000", "http://u3:p3@1.2.3.6:8000"]);
      expect(one(raw).url).toBe("http://u1:p1@1.2.3.4:8000");
      expect(one(raw).rest).toHaveLength(2);
    }
    // Тот же прокси дважды - один.
    expect(urls("1.2.3.4:8000:u:p\n1.2.3.4:8000:u:p")).toEqual(["http://u:p@1.2.3.4:8000"]);
    // Нумерованный список.
    expect(urls("1. 1.2.3.4:8000:u:p\n2. 1.2.3.5:8000:u:p")).toEqual(["http://u:p@1.2.3.4:8000", "http://u:p@1.2.3.5:8000"]);
    // Адрес на одной строке, логин и пароль на следующей - один прокси.
    expect(urls("1.2.3.4:8000\nlogin:pass")).toEqual(["http://login:pass@1.2.3.4:8000"]);
  });

  test("поля с подписями", () => {
    for (const raw of asPasted(["IP: 1.2.3.4", "Порт: 8000", "Логин: user", "Пароль: pass"])) {
      expect(urls(raw), raw).toEqual(["http://user:pass@1.2.3.4:8000"]);
    }
    for (const raw of asPasted(["Host: 1.2.3.4", "Port: 8000", "Login: user", "Password: pass"])) {
      expect(urls(raw), raw).toEqual(["http://user:pass@1.2.3.4:8000"]);
    }
    expect(urls("Хост: proxy.example.com Порт: 8000 User: user Pass: pass")).toEqual(["http://user:pass@proxy.example.com:8000"]);
    // Без пробела после двоеточия.
    expect(urls("Host:1.2.3.4 Port:8000 User:user Password:secret")).toEqual(["http://user:secret@1.2.3.4:8000"]);
    // Порядок другой, адрес вместе с портом.
    expect(urls("Логин: u Пароль: p Сервер: 1.2.3.4:8000")).toEqual(["http://u:p@1.2.3.4:8000"]);
    // Протокол из подписи.
    const socks = one("IP-адрес: 1.2.3.4\nПорт: 1080\nИмя пользователя: user\nПароль: pass\nТип: SOCKS5");
    expect(socks).toMatchObject({ url: "socks5://user:pass@1.2.3.4:1080", schemeGiven: true });
    // Два блока - два прокси.
    for (const raw of asPasted(["IP: 1.2.3.4", "Порт: 8000", "Логин: u1", "Пароль: p1", "", "IP: 1.2.3.5", "Порт: 8001", "Логин: u2", "Пароль: p2"])) {
      expect(urls(raw), raw).toEqual(["http://u1:p1@1.2.3.4:8000", "http://u2:p2@1.2.3.5:8001"]);
    }
    // Адрес без подписи, логин и пароль с подписями.
    expect(urls("1.2.3.4:8000\nЛогин: u\nПароль: p")).toEqual(["http://u:p@1.2.3.4:8000"]);
  });

  test("подпись перед строкой", () => {
    expect(urls("Прокси: 1.2.3.4:8000:u:p")).toEqual(["http://u:p@1.2.3.4:8000"]);
    expect(urls("Прокси:1.2.3.4:8000:u:p")).toEqual(["http://u:p@1.2.3.4:8000"]);
    expect(urls("Ваш прокси:\n1.2.3.4:8000:user:pass\nСрок: 30 дней")).toEqual(["http://user:pass@1.2.3.4:8000"]);
    expect(urls("Германия 1.2.3.4:8000:u:p до 22.12.2026 23:59")).toEqual(["http://u:p@1.2.3.4:8000"]);
    expect(urls("«1.2.3.4:8000:u:p»")).toEqual(["http://u:p@1.2.3.4:8000"]);
    expect(one("1.2.3.4:8000 (Germany)").username).toBeUndefined();
    // Протокол в подписи - он и в адресе.
    expect(one("SOCKS5: 1.2.3.4:1080:u:p")).toMatchObject({ url: "socks5://u:p@1.2.3.4:1080", schemeGiven: true });
    for (const raw of asPasted(["SOCKS5", "1.2.3.4:1080:u:p", "1.2.3.5:1080:u:p"])) {
      expect(urls(raw), raw).toEqual(["socks5://u:p@1.2.3.4:1080", "socks5://u:p@1.2.3.5:1080"]);
    }
    expect(urls("HTTP: 1.2.3.4:8000:u:p\nSOCKS5: 1.2.3.4:1080:u:p")).toEqual(["http://u:p@1.2.3.4:8000", "socks5://u:p@1.2.3.4:1080"]);
  });

  test("пароль с двоеточием: всё после третьего двоеточия", () => {
    expect(one("1.2.3.4:8000:user:pa:ss")).toMatchObject({ username: "user", password: "pa:ss", url: "http://user:pa%3Ass@1.2.3.4:8000" });
    expect(one("user:pa:ss:1.2.3.4:8000")).toMatchObject({ username: "user", password: "pa:ss" });
    expect(one("user:pa:ss@1.2.3.4:8000")).toMatchObject({ username: "user", password: "pa:ss" });
    expect(urls("1.2.3.4:8000:u1:a:b\n1.2.3.5:8000:u2:c:d")).toEqual(["http://u1:a%3Ab@1.2.3.4:8000", "http://u2:c%3Ad@1.2.3.5:8000"]);
  });

  test("экранированный пароль в URL не экранируется второй раз", () => {
    expect(one("http://u:p%40ss@1.2.3.4:8000")).toMatchObject({ password: "p@ss", url: "http://u:p%40ss@1.2.3.4:8000" });
  });

  test("«|», «;» и «,» в пароле - часть пароля, а не разделитель", () => {
    for (const pass of ["pa|ss", "pa;ss", "pa,ss"]) {
      for (const raw of [
        `1.2.3.4:8000:user:${pass}`,
        `http://user:${pass}@1.2.3.4:8000`,
        `user:${pass}@1.2.3.4:8000`,
        `1.2.3.4:8000 user:${pass}`,
        `1.2.3.4 8000 user ${pass}`,
        `Логин: user Пароль: ${pass} IP: 1.2.3.4 Порт: 8000`,
      ]) {
        const p = one(raw);
        expect({ raw, user: p.username, pass: p.password, rest: p.rest }).toEqual({ raw, user: "user", pass, rest: undefined });
        expect(p.confidence, raw).toBe("high");
      }
    }
    // Кавычка только с одной стороны - часть пароля; парные - снимаются.
    expect(one('1.2.3.4:8000:user:pass"').password).toBe('pass"');
    expect(one('"1.2.3.4:8000:user:pass"').password).toBe("pass");
    expect(one('"1.2.3.4:8000 user:pass"').url).toBe("http://user:pass@1.2.3.4:8000");
    expect(urls('"1.2.3.4:8000:u:p" "1.2.3.5:8000:u:p"')).toEqual(["http://u:p@1.2.3.4:8000", "http://u:p@1.2.3.5:8000"]);
  });

  test("«|», «;» и «,» как разделители", () => {
    // Поля одной строки.
    expect(urls("1.2.3.4:8000|user|pass")).toEqual(["http://user:pass@1.2.3.4:8000"]);
    expect(urls("1.2.3.4:8000;user;pass")).toEqual(["http://user:pass@1.2.3.4:8000"]);
    // Список через запятую или точку с запятой.
    const two = ["http://u1:p1@1.2.3.4:8000", "http://u2:p2@1.2.3.5:8000"];
    expect(urls("1.2.3.4:8000:u1:p1, 1.2.3.5:8000:u2:p2")).toEqual(two);
    expect(urls("1.2.3.4:8000:u1:p1,1.2.3.5:8000:u2:p2")).toEqual(two);
    expect(urls("1.2.3.4:8000:u1:p1; 1.2.3.5:8000:u2:p2")).toEqual(two);
    expect(urls("1.2.3.4:8000, 1.2.3.5:8000")).toEqual(["http://1.2.3.4:8000", "http://1.2.3.5:8000"]);
    // Поля с подписями через запятую.
    expect(urls("IP: 1.2.3.4, Порт: 8000, Логин: user, Пароль: pass")).toEqual(["http://user:pass@1.2.3.4:8000"]);
  });

  test("протокол из подписи доходит и до «IP: <строка прокси>»", () => {
    expect(urls("SOCKS5: 1.2.3.4:1080:u:p\nIP: 1.2.3.5:1080:u:p")).toEqual(["socks5://u:p@1.2.3.4:1080", "socks5://u:p@1.2.3.5:1080"]);
    expect(one("IP: 1.2.3.4:1080:u:p\nТип: SOCKS5")).toMatchObject({ url: "socks5://u:p@1.2.3.4:1080", schemeGiven: true });
    expect(urls("Тип: SOCKS5 IP: 1.2.3.4:1080:u:p")).toEqual(["socks5://u:p@1.2.3.4:1080"]);
    expect(urls("IP: 1.2.3.4:8000:u:p Тип: HTTP IP: 1.2.3.5:1080:u:p Тип: SOCKS5")).toEqual([
      "http://u:p@1.2.3.4:8000",
      "socks5://u:p@1.2.3.5:1080",
    ]);
  });

  test("запасные: до 4, без того же сервера другим протоколом, SOCKS5 - как у основного", () => {
    const list = (raw: string) => {
      const p = one(raw);
      return { first: p, rest: p.rest ?? [] };
    };
    const six = list(Array.from({ length: 6 }, (_, i) => `1.2.3.${i + 4}:8000:u:p`).join(" "));
    expect(backupUrls(six.first, six.rest, false)).toEqual([
      "http://u:p@1.2.3.5:8000",
      "http://u:p@1.2.3.6:8000",
      "http://u:p@1.2.3.7:8000",
      "http://u:p@1.2.3.8:8000",
    ]);
    const variants = list("HTTP: 1.2.3.4:8000:u:p\nSOCKS5: 1.2.3.4:1080:u:p");
    expect(backupUrls(variants.first, variants.rest, false)).toEqual([]);
    // Шлюз с разными портами (разные выходные IP) - настоящие запасные.
    const gate = list("gate.example.com:10001:u:p\ngate.example.com:10002:u:p");
    expect(backupUrls(gate.first, gate.rest, false)).toEqual(["http://u:p@gate.example.com:10002"]);
    const socks = list("1.2.3.4:1080:u:p 1.2.3.5:1080:u:p https://u:p@1.2.3.6:443");
    expect(backupUrls(socks.first, socks.rest, true)).toEqual(["socks5://u:p@1.2.3.5:1080", "https://u:p@1.2.3.6:443"]);
    // Без логина или пароля программа отклонит весь пул - такие не берём.
    const partial = list("1.2.3.4:8000:u:p 1.2.3.5:8000:u2:p2 1.2.3.6:8000 1.2.3.7:8000:u3");
    expect(backupUrls(partial.first, partial.rest, false)).toEqual(["http://u2:p2@1.2.3.5:8000"]);

    const b = ["http://u:p@1.2.3.5:8000", "http://u:p@1.2.3.6:8000", "http://u:p@1.2.3.7:8000", "http://u:p@1.2.3.8:8000"];
    expect(withBackups(["http://u:p@1.2.3.4:8000"], b)).toEqual(["http://u:p@1.2.3.4:8000", ...b]);
    expect(withBackups(["http://a:b@1.2.3.4:8000", "http://a:b@1.2.3.5:8000", "http://a:b@9.9.9.9:80"], b)).toEqual([
      "http://a:b@1.2.3.4:8000",
      "http://a:b@1.2.3.5:8000",
      "http://a:b@9.9.9.9:80",
      "http://u:p@1.2.3.6:8000",
      "http://u:p@1.2.3.7:8000",
    ]);
  });
});

// ─── Мастер на стенде ─────────────────────────────────────────────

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

const read = <T,>(page: Page, key: string) => page.evaluate((k) => (window as unknown as Record<string, T>)[k], key);
const PROXY = "185.68.187.138:8000:user:pass";
const NOT_SCARY = QUICK_UNKNOWN;

/** «Дальше» на первом шаге привела на шаг выбора: установка уже запущена с этим адресом. */
async function installedWith(page: Page, url: string) {
  await expect(page.getByRole("heading", { name: "Что пустить через прокси" })).toBeVisible({ timeout: 10_000 });
  await expect.poll(() => read<string[]>(page, "__wizInstalls")).toEqual([url]);
}

/** Шаг выбора - «Пропустить», ничего не включая. */
async function skipToDone(page: Page, heading = "Clod Helper готов") {
  await page.getByRole("button", { name: "Пропустить" }).click({ timeout: 10_000 });
  await expect(page.getByRole("heading", { name: heading })).toBeVisible({ timeout: 10_000 });
}

for (const [kind, reason, hint] of [
  ["auth", "Прокси не принял логин или пароль", "Сверьте их со строкой от продавца"],
  ["refused", "Сервер не отвечает", "Проверьте адрес и порт"],
  ["denied", "Прокси отказал в доступе", "Проверьте оплату и список разрешённых IP"],
  ["timeout", "Прокси не ответил за 10 секунд", "Проверьте адрес или попробуйте позже"],
] as const) {
  test(`мастер: быстрая проверка называет причину и совет (${kind}), «Всё равно дальше» доступна`, async ({ page }) => {
    const errors = collectErrors(page);
    await openWizard(page, `&pcheck=${kind}`);
    await page.getByLabel("Строка прокси").fill(PROXY);
    await expect(page.getByText(reason, { exact: true })).toBeVisible();
    await expect(page.getByText(hint, { exact: true })).toBeVisible();
    await expect(page.getByText(NOT_SCARY)).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Проверить снова" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Всё равно дальше" })).toBeEnabled();
    // Такую причину SOCKS5 не исправит - его не пробуем.
    expect(await read<string[]>(page, "__checked")).toEqual(["http://user:pass@185.68.187.138:8000"]);
    expect(errors).toEqual([]);
  });
}

test("мастер: причина неизвестна - «не страшно»", async ({ page }) => {
  await openWizard(page, "&pcheck=other");
  await page.getByLabel("Строка прокси").fill(PROXY);
  await expect(page.getByText(NOT_SCARY)).toBeVisible();
  await expect(page.getByRole("button", { name: "Дальше" })).toBeEnabled();
});

test("мастер: схемы нет, по HTTP не вышло - тихо пробует SOCKS5 и настраивает его", async ({ page }) => {
  const errors = collectErrors(page);
  await openWizard(page, "&pcheck=socks");
  await page.getByLabel("Строка прокси").fill(PROXY);
  await expect(page.getByText("Finland")).toBeVisible();
  await expect(page.getByText("Определил: это SOCKS5-прокси")).toBeVisible();
  expect(await read<string[]>(page, "__checked")).toEqual([
    "http://user:pass@185.68.187.138:8000",
    "socks5://user:pass@185.68.187.138:8000",
  ]);
  await page.getByRole("button", { name: "Дальше" }).click();
  await installedWith(page, "socks5://user:pass@185.68.187.138:8000");
  expect(errors).toEqual([]);
});

test("мастер: «Дальше» сразу после вставки - ждёт проверку и всё равно находит SOCKS5", async ({ page }) => {
  const errors = collectErrors(page);
  await openWizard(page, "&pcheck=socks");
  await page.getByLabel("Строка прокси").fill(PROXY);
  // Не ждём «Finland»: человек нажал «Дальше», пока проверка ещё не началась.
  await page.getByRole("button", { name: "Дальше" }).click();
  await installedWith(page, "socks5://user:pass@185.68.187.138:8000");
  expect(errors).toEqual([]);
});

test("мастер: «Дальше» со схемой в строке - проверку не ждёт", async ({ page }) => {
  await openWizard(page, "&pcheck=socks");
  await page.getByLabel("Строка прокси").fill("http://user:pass@185.68.187.138:8000");
  await page.getByRole("button", { name: "Дальше" }).click();
  await installedWith(page, "http://user:pass@185.68.187.138:8000");
});

test("мастер: ни HTTP, ни SOCKS5 не ответили - не «не страшно», а про порт", async ({ page }) => {
  await openWizard(page, "&pcheck=protocol");
  await page.getByLabel("Строка прокси").fill(PROXY);
  await expect(page.getByText("На этом порту не отвечает ни HTTP-, ни SOCKS5-прокси", { exact: true })).toBeVisible();
  await expect(page.getByText("Проверьте порт", { exact: true })).toBeVisible();
  await expect(page.getByText(NOT_SCARY)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Всё равно дальше" })).toBeEnabled();
});

test("мастер: вернулись с установки - в поле исходная строка, SOCKS5 и запасные на месте", async ({ page }) => {
  await openWizard(page, "&pcheck=socks&wizfail");
  const raw = `${PROXY} 1.2.3.5:8000:u2:p2`;
  await page.getByLabel("Строка прокси").fill(raw);
  await expect(page.getByText("Определил: это SOCKS5-прокси")).toBeVisible();
  await page.getByRole("checkbox", { name: /Добавить второй как запасной/ }).uncheck();
  await page.getByRole("button", { name: "Дальше" }).click();
  await skipToDone(page, "Мост установлен, но проверка не прошла");
  await page.getByRole("button", { name: "Другой прокси" }).click();
  await expect(page.getByLabel("Строка прокси")).toHaveValue(raw);
  await expect(page.getByText("Определил: это SOCKS5-прокси")).toBeVisible();
  await expect(page.getByRole("checkbox", { name: /Добавить второй как запасной/ })).not.toBeChecked();
});

test("мастер: SOCKS5 не принял пароль - так и пишет, адрес socks5", async ({ page }) => {
  await openWizard(page, "&pcheck=socksauth");
  await page.getByLabel("Строка прокси").fill(PROXY);
  await expect(page.getByText("Это SOCKS5-прокси, но он не принял логин или пароль")).toBeVisible();
  await page.getByRole("button", { name: "Всё равно дальше" }).click();
  await installedWith(page, "socks5://user:pass@185.68.187.138:8000");
});

test("мастер: схема указана - SOCKS5 не подставляет, пишет про протокол", async ({ page }) => {
  await openWizard(page, "&pcheck=socks");
  await page.getByLabel("Строка прокси").fill(`http://user:pass@185.68.187.138:8000`);
  await expect(page.getByText("Прокси отвечает по другому протоколу", { exact: true })).toBeVisible();
  await expect(page.getByText("Проверьте, HTTP это или SOCKS5", { exact: true })).toBeVisible();
  expect(await read<string[]>(page, "__checked")).toEqual(["http://user:pass@185.68.187.138:8000"]);
  await expect(page.getByText("Определил: это SOCKS5-прокси")).toHaveCount(0);
});

test("мастер: список - первый основной, остальные запасными в пул после установки", async ({ page }) => {
  const errors = collectErrors(page);
  await openWizard(page);
  // Поле ввода при вставке меняет переводы строк на пробелы.
  await page.getByLabel("Строка прокси").fill(`${PROXY} 1.2.3.5:8000:u2:p2 1.2.3.6:8000:u3:p3`);
  const result = page.locator("#wizard-proxy-result");
  await expect(result.getByText("185.68.187.138")).toBeVisible();
  await expect(result.getByText("user", { exact: true })).toBeVisible();
  await expect(page.getByText("Формат неоднозначный")).toHaveCount(0);
  const backups = page.getByRole("checkbox", { name: /Добавить остальные 2 как запасные/ });
  await expect(backups).toBeChecked();
  await expect(page.getByText("1.2.3.5:8000, 1.2.3.6:8000")).toBeVisible();
  await page.getByRole("button", { name: "Дальше" }).click();
  await installedWith(page, "http://user:pass@185.68.187.138:8000");
  await skipToDone(page);
  const writes = await read<string[][]>(page, "__poolWrites");
  expect(writes.at(-1)).toEqual(expect.arrayContaining(["http://u2:p2@1.2.3.5:8000", "http://u3:p3@1.2.3.6:8000"]));
  expect(writes.at(-1)!.length).toBeLessThanOrEqual(5);
  expect(errors).toEqual([]);
});

test("мастер: галочку «запасные» сняли - пул не трогает", async ({ page }) => {
  await openWizard(page);
  await page.getByLabel("Строка прокси").fill(`${PROXY} 1.2.3.5:8000:u2:p2`);
  const backups = page.getByRole("checkbox", { name: /Добавить второй как запасной/ });
  await backups.uncheck();
  await page.getByRole("button", { name: "Дальше" }).click();
  await skipToDone(page);
  expect(await read<string[][] | undefined>(page, "__poolWrites")).toBeUndefined();
});

test("мастер: две строки «ip:port» - два прокси, не логин с паролем", async ({ page }) => {
  await openWizard(page);
  await page.getByLabel("Строка прокси").fill("1.2.3.4:8000 1.2.3.5:8000");
  const result = page.locator("#wizard-proxy-result");
  await expect(result.getByText("1.2.3.4")).toBeVisible();
  await expect(result.getByText("Логин")).toHaveCount(0);
  await expect(page.getByText("Формат неоднозначный")).toHaveCount(0);
  // Второй без логина и пароля - в запасные его не взять.
  await expect(page.getByRole("checkbox")).toHaveCount(0);
});

test("мастер: запасной без пароля не предлагается, остальные - да", async ({ page }) => {
  await openWizard(page);
  await page.getByLabel("Строка прокси").fill(`${PROXY} 1.2.3.5:8000:u2:p2 1.2.3.6:8000`);
  await expect(page.getByRole("checkbox", { name: /Добавить второй как запасной/ })).toBeChecked();
  await expect(page.getByText("1.2.3.5:8000", { exact: true })).toBeVisible();
  await expect(page.getByText("1.2.3.6:8000")).toHaveCount(0);
});

test("мастер: вставка списка из буфера (переводы строк поле меняет на пробелы)", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await openWizard(page);
  await page.evaluate(() => navigator.clipboard.writeText("IP: 185.68.187.138\nПорт: 8000\nЛогин: user\nПароль: pass\n"));
  const input = page.getByLabel("Строка прокси");
  await input.focus();
  await page.keyboard.press("Control+V");
  await expect(input).toHaveValue("IP: 185.68.187.138 Порт: 8000 Логин: user Пароль: pass");
  await expect(page.locator("#wizard-proxy-result").getByText("185.68.187.138")).toBeVisible();
  await expect(page.getByText("Finland")).toBeVisible();
});

test("страница «Прокси»: вставили список - предлагает добавить и остальные", async ({ page }) => {
  await page.goto("/mock.html?still&platform=win");
  await expect(page.getByText("Мост активен").first()).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Прокси" }).click();
  await page.getByRole("button", { name: "Добавить" }).click();
  const field = page.getByLabel("Адрес прокси");
  await field.fill("185.12.34.56:8000:u:p");
  await expect(page.getByRole("checkbox", { name: /из списка/ })).toHaveCount(0);
  await field.fill("185.12.34.56:8000:u:p 185.12.34.57:8000:u:p");
  await expect(page.getByRole("checkbox", { name: /Добавить ещё один из списка/ })).toBeChecked();
  await field.fill("185.12.34.56:8000:u:p 185.12.34.57:8000:u:p 185.12.34.58:8000:u:p");
  await expect(page.getByRole("checkbox", { name: /Добавить ещё 2 из списка/ })).toBeChecked();
  // Совета «вставьте по одному» больше нет: остальные добавит сама форма.
  await expect(page.getByText(/добавлю первый/)).toHaveCount(0);
});
