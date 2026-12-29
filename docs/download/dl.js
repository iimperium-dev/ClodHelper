// Страница скачивания: выбор системы, прямая ссылка на установщик последней версии и «Что нового».
// Данные о версии - из открытого списка выпусков на GitHub (отвечает сайтам напрямую), с кэшем на 30 минут.
// Без ответа кнопка ведёт на страницу последнего выпуска: с неё тоже можно скачать.
(() => {
  const API = "https://api.github.com/repos/iimperium-dev/ClodHelper/releases/latest";
  const KEY = "ch-latest-v1", TTL = 30 * 60 * 1000;
  const $ = (id) => document.getElementById(id);
  const OS = {
    win: { name: "Windows", req: "Windows 10 или 11, 64-бит", kind: "Установщик .exe", re: /_x64-setup\.exe$/i, mark: "Windows: " },
    mac: { name: "macOS", req: "macOS 11 и новее, Apple Silicon и Intel", kind: "Образ .dmg", re: /_universal\.dmg$/i, mark: "macOS: " },
    linux: { name: "Ubuntu", req: "Ubuntu 22.04 и новее, 64-бит", kind: "Пакет .deb", re: /_amd64\.deb$/i, mark: "Linux: " },
  };
  const MARKS = Object.values(OS).map((o) => o.mark);

  // Какая система у посетителя. ?os=win|mac|linux - для проверки руками.
  const n = navigator, ua = n.userAgent, plat = (n.userAgentData && n.userAgentData.platform) || n.platform || "";
  const mobile = /android|iphone|ipad|ipod|mobile/i.test(ua) || (/mac/i.test(plat) && n.maxTouchPoints > 1);
  const q = /[?&]os=(win|mac|linux)\b/.exec(location.search);
  const mine = mobile ? null : /win/i.test(plat + ua) ? "win" : /mac/i.test(plat + ua) ? "mac" : /linux|x11|cros/i.test(plat + ua) ? "linux" : null;
  let cur = q ? q[1] : mine || "win";
  let rel = null;

  const tabs = [...document.querySelectorAll('.seg [role="tab"]')];
  const get = $("get"), went = $("went");

  const size = (b) => (b / 1048576).toFixed(1).replace(".", ",") + " МБ";
  const day = (iso) => new Date(iso).toLocaleDateString("ru-RU", { day: "numeric", month: "long", year: "numeric" }).replace(/\s*г\.?$/, "");

  function paint() {
    const o = OS[cur];
    tabs.forEach((t) => {
      const on = t.dataset.os === cur;
      t.setAttribute("aria-selected", String(on));
      t.tabIndex = on ? 0 : -1;
    });
    $("pan-os").setAttribute("aria-labelledby", "t-" + cur);
    $("os-name").textContent = "Clod Helper для " + o.name;
    $("os-req").textContent = o.req;
    $("you").hidden = cur !== mine;
    document.querySelectorAll(".oss>[data-for]").forEach((el) => el.classList.toggle("on", el.dataset.for === cur));
    went.classList.remove("on");
    const a = rel && rel.files[cur];
    get.classList.remove("off");
    $("get-t").textContent = "Скачать для " + o.name;
    if (a) {
      get.href = a.url;
      $("file").textContent = a.name + " · " + size(a.size);
    } else if (rel) {
      // В выпуске нет файла для этой системы (например, сборка для неё не удалась)
      get.removeAttribute("href");
      get.classList.add("off");
      $("get-t").textContent = "Для " + o.name + " эта версия ещё готовится";
      $("file").textContent = "Загляните чуть позже";
    } else {
      get.href = "https://github.com/iimperium-dev/ClodHelper/releases/latest";
      $("file").textContent = o.kind;
    }
    news();
  }

  function news() {
    if (!rel) return;
    const l = $("news-l"), more = $("news-more");
    const items = rel.notes
      .filter((t) => !MARKS.some((m) => t.startsWith(m)) || t.startsWith(OS[cur].mark))
      .map((t) => MARKS.reduce((s, m) => (s.startsWith(m) ? s.slice(m.length) : s), t));
    $("news-h").textContent = "Что нового в " + rel.version;
    $("news-d").textContent = day(rel.date) + (items.length ? ", для " + OS[cur].name : "");
    $("news-sk").hidden = true;
    l.replaceChildren(...items.map((t, i) => {
      const li = document.createElement("li");
      li.textContent = t.charAt(0).toUpperCase() + t.slice(1);
      li.hidden = i >= 5;
      return li;
    }));
    l.hidden = !items.length;
    const rest = items.length - 5;
    more.hidden = rest <= 0;
    more.textContent = "Ещё " + rest;
    more.onclick = () => { l.querySelectorAll("li[hidden]").forEach((li) => (li.hidden = false)); more.hidden = true; };
    if (!items.length) { $("news-d").textContent = day(rel.date); }
  }

  function fill() {
    $("ver").innerHTML = "";
    const b = document.createElement("b"); b.textContent = "Версия " + rel.version;
    $("ver").append(b);
    $("date").textContent = "от " + day(rel.date);
    document.querySelectorAll("[data-v]").forEach((el) => (el.textContent = rel.version));
    const deb = rel.files.linux;
    if (deb) $("apt").textContent = "sudo apt install ./" + deb.name;
    document.querySelectorAll("[data-size]").forEach((el) => {
      const f = rel.files[el.dataset.size];
      el.textContent = f ? ", " + size(f.size) : "";
    });
    paint();
  }

  function parse(r) {
    const files = {};
    for (const [k, o] of Object.entries(OS)) {
      const a = (r.assets || []).find((x) => o.re.test(x.name));
      if (a) files[k] = { name: a.name, size: a.size, url: a.browser_download_url };
    }
    const body = String(r.body || "").replace(/\r/g, "");
    const part = (body.split(/^##\s+Что нового\s*$/m)[1] || "").split(/^(?:##\s|<details)/m)[0];
    const notes = part.split("\n").filter((s) => /^-\s+/.test(s)).map((s) => s.replace(/^-\s+/, "").replace(/\*\*|`/g, "").trim()).filter(Boolean);
    return { version: String(r.tag_name || "").replace(/^v/, ""), date: r.published_at, files, notes };
  }

  function noNews() {
    $("news").hidden = true;
  }

  async function load() {
    try {
      const c = JSON.parse(localStorage.getItem(KEY) || "null");
      if (c && Date.now() - c.t < TTL && c.rel && c.rel.version) { rel = c.rel; return fill(); }
    } catch (e) { /* без хранилища просто спросим заново */ }
    const ctl = "AbortController" in window ? new AbortController() : null;
    const timer = setTimeout(() => ctl && ctl.abort(), 8000);
    try {
      const res = await fetch(API, { headers: { Accept: "application/vnd.github+json" }, signal: ctl && ctl.signal });
      if (!res.ok) throw new Error(String(res.status));
      const r = parse(await res.json());
      if (!r.version || !Object.keys(r.files).length) throw new Error("пустой выпуск");
      rel = r;
      try { localStorage.setItem(KEY, JSON.stringify({ t: Date.now(), rel })); } catch (e) { /* не страшно */ }
      fill();
    } catch (e) {
      noNews();
    } finally {
      clearTimeout(timer);
    }
  }

  tabs.forEach((t, i) => {
    t.addEventListener("click", () => {
      cur = t.dataset.os;
      paint();
      history.replaceState(null, "", location.pathname + (cur === mine ? "" : "?os=" + cur) + location.hash);
    });
    t.addEventListener("keydown", (e) => {
      const k = { ArrowRight: 1, ArrowLeft: -1, Home: -i, End: tabs.length - 1 - i }[e.key];
      if (k === undefined) return;
      e.preventDefault();
      const nt = tabs[(i + k + tabs.length) % tabs.length];
      nt.focus(); nt.click();
    });
  });

  // После нажатия: подтверждение и ссылка на установку. Переход на чужую страницу (если данных нет) не трогаем.
  get.addEventListener("click", () => {
    if (!rel || !rel.files[cur]) return;
    setTimeout(() => went.classList.add("on"), 400);
  });
  $("again").addEventListener("click", (e) => {
    e.preventDefault();
    if (rel && rel.files[cur]) location.href = rel.files[cur].url;
  });

  $("copy").addEventListener("click", async (e) => {
    const b = e.currentTarget;
    try { await navigator.clipboard.writeText($("apt").textContent); b.textContent = "Скопировано"; }
    catch (err) { getSelection().selectAllChildren($("apt")); b.textContent = "Выделено"; }
    setTimeout(() => (b.textContent = "Копировать"), 2000);
  });

  if (mobile) {
    $("mob").classList.add("on");
    $("share").addEventListener("click", async () => {
      const s = $("share").lastChild, url = location.origin + location.pathname;
      try {
        if (n.share) await n.share({ title: "Скачать Clod Helper", url });
        else { await n.clipboard.writeText(url); s.textContent = "Ссылка скопирована"; }
      } catch (e) { /* отменили */ }
    });
  }

  paint();
  load();
})();
