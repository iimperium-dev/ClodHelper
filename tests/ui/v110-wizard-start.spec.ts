import { expect, test } from "@playwright/test";
import {
  BARE_HOST_HINT,
  isParseReject,
  parseProxyInput,
  parseProxyList,
  type ParsedProxy,
} from "../../src/lib/proxyParse";

/*
  Первый шаг мастера «Вставьте прокси» (1.1.0).
  Разбор строки прокси - чистые тесты парсера (в поле ввода WebView меняет
  переводы строк на пробелы, поэтому каждый список проверяется в обоих видах).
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
});
