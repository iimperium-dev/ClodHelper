// Живое окно Clod Helper: разделы и кнопки как в программе, данные подставные, в сеть ничего не уходит.
// Грузится лениво из site.js, когда окно показалось на экране. Экран «Обзор» уже лежит в HTML.
(() => {
  const ico = (d) => '<svg viewBox="0 0 24 24" aria-hidden="true">' + d + "</svg>";
  const I = {
    plus: ico('<path d="M5 12h14"/><path d="M12 5v14"/>'),
    down: ico('<path d="m6 9 6 6 6-6"/>'),
    play: ico('<path d="M7 5v14l11-7z"/>'),
    pause: ico('<rect x="7" y="5" width="3" height="14" rx="1"/><rect x="14" y="5" width="3" height="14" rx="1"/>'),
    tune: ico('<path d="M20 7h-9"/><path d="M14 17H5"/><circle cx="17" cy="17" r="3"/><circle cx="7" cy="7" r="3"/>'),
    list: ico('<path d="M8 6h13"/><path d="M8 12h13"/><path d="M8 18h13"/><path d="M3 6h.01"/><path d="M3 12h.01"/><path d="M3 18h.01"/>'),
    grid: ico('<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/>'),
    pin: ico('<path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>'),
    user: ico('<circle cx="12" cy="8" r="4"/><path d="M20 21a8 8 0 0 0-16 0"/>'),
    box: ico('<rect x="2" y="3" width="20" height="5" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>'),
    scan: ico('<path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/><circle cx="12" cy="12" r="3"/>'),
    erase: ico('<path d="m7 21-4.3-4.3c-1-1-1-2.5 0-3.4l9.6-9.6c1-1 2.5-1 3.4 0l5.6 5.6c1 1 1 2.5 0 3.4L13 21"/><path d="M22 21H7"/><path d="m5 11 9 9"/>'),
    out: ico('<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>'),
    next: ico('<path d="m9 18 6-6-6-6"/>'),
  };
  const tg = (on, label) => '<button class="tg" type="button" role="switch" aria-checked="' + on + '" aria-label="' + label + '"></button>';
  const head = (t, s, r) => '<div class="h"><div><b>' + t + "</b>" + (s ? "<small>" + s + "</small>" : "") + "</div>" + (r ? '<span class="r">' + r + "</span>" : "") + "</div>";
  const proxy = (name, sub, ms, on) => '<button class="rw" type="button" data-a="pm" style="width:100%;text-align:left"><span class="dt' + (on ? "" : " off") + '"></span><div><b>' + name + "</b><small>" + sub + '</small></div><small style="text-align:right">' + ms + " мс<br>скорость -</small></button>";
  const site = (n, d, on) => '<div class="rw' + (on ? "" : " off") + '">' + tg(on, n) + "<div><b>" + n + "</b><small>" + d + '</small></div><button class="sl" type="button" data-a="rt" aria-label="Маршрут для ' + n + '">Авто' + I.down + "</button></div>";
  const app = (n, c, st) => '<div class="rw"><i class="lg" style="--c:' + c + '"></i><div><b>' + n + "</b><small" + (st ? ' class="ok">Через мост · ' + st : ">Откроется через мост") + '</small></div><span class="r" style="display:flex;gap:4px"><button class="bt" type="button" data-a="ao">' + I.play + 'Открыть</button><button class="ib" type="button" aria-label="Настройки ' + n + '">' + I.tune + "</button></span></div>";
  const tool = (ic, n, s, btn) => '<div class="rw"><span class="ib" style="background:var(--surf2)">' + ic + "</span><div><b>" + n + "</b><small>" + s + "</small></div>" + btn + "</div>";
  const scan = new URL("../scan/", document.currentScript.src).href;

  const SCREENS = {
    px: head("Прокси", "Основной - для всего, у чего нет своего прокси. Резервы - по клику на прокси", '<button class="bt" type="button" data-a="pa">' + I.plus + "Добавить</button>") +
      '<div class="in" hidden data-k="pi">' + I.plus + '<input type="text" placeholder="IP:порт:логин:пароль" aria-label="Строка прокси" maxlength="80" spellcheck="false"><button class="bt" type="button" data-a="pd">Добавить</button></div>' +
      '<p class="gl">Основной</p><div class="cd" data-k="pmain">' + proxy("Финляндия", "Финляндия · 203.0.113.25", 74, 1) + "</div>" +
      '<p class="gl">Другие прокси</p><div class="cd" data-k="pres">' + proxy("198.51.100.7", "Нидерланды", 131, 0) + "</div>",
    st: head("Сайты", "Через прокси - только они и AI-сервисы, остальное напрямую", '<button class="bt" type="button" data-a="sa">' + I.plus + "Добавить</button>") +
      '<label class="in">' + I.pin + '<input type="text" data-k="sq" placeholder="Куда пойдёт адрес: вставьте ссылку" aria-label="Проверить адрес" maxlength="120" spellcheck="false"></label><p class="hint" data-k="sh" aria-live="polite" hidden></p>' +
      '<div class="cd" data-k="sites">' + site("YouTube", "youtube.com +2", true) + site("Instagram", "instagram.com +1", true) + site("Spotify", "spotify.com +1", true) + site("Discord", "discord.com +2", false) + "</div>" +
      '<div class="cd"><div class="rw"><div><b>Блокировать рекламу Google</b><small style="white-space:normal">Рекламные сети и счётчики не загружаются. Рекламу внутри роликов это не убирает</small></div>' + tg(true, "Блокировать рекламу Google") + "</div></div>",
    ap: head("Приложения", "Что вы пустили через прокси", '<button class="ib" type="button" data-a="vl" aria-label="Списком" aria-pressed="true">' + I.list + '</button><button class="ib" type="button" data-a="vg" aria-label="Плиткой" aria-pressed="false">' + I.grid + "</button>") +
      '<div data-k="apps"><p class="gl">AI</p><div class="cd">' + app("Claude Desktop", "#d97757", "6 соединений") + app("ChatGPT Codex", "#7ccfb4", "12 соединений") + app("Antigravity", "#8b8cf7") + "</div>" +
      '<p class="gl">Браузеры</p><div class="cd">' + app("Google Chrome", "#9bc25a") + "</div>" +
      '<p class="gl">Мессенджеры</p><div class="cd">' + app("Telegram", "#2aabee", "4 соединения") + "</div>" +
      '<p class="gl">Разработка</p><div class="cd">' + app("VS Code", "#3b9fe8") + "</div></div>",
    tl: head("Инструменты", "Разовые действия для Claude") +
      '<div class="cd">' + tool(I.user, "Очистка локальных данных Claude", "Следующий аккаунт войдёт как с нового компьютера · 1,9 ГБ", '<button class="bt red" type="button" data-a="tc" aria-label="Очистить">' + I.erase + "</button>") + "</div>" +
      '<div class="cd">' + tool(I.box, "Архив локальных чатов", "Чаты Code и Cowork одним ZIP в «Загрузки»", '<button class="bt" type="button" data-a="ta">' + I.box + "Сохранить</button>") + "</div>" +
      '<div class="cd">' + tool(I.scan, "Clod Scan", "Регистрация, телефон и KYC в браузере", '<a class="bt" href="' + scan + '" style="text-decoration:none">' + I.out + "На сайт</a>") + "</div>",
    sg: head("Настройки") +
      '<p class="gl">Запуск</p><div class="cd"><div class="rw"><div><b>Открывать при входе</b><small>Значок в трее. Мост работает и без этого</small></div>' + tg(false, "Открывать при входе") + '</div><div class="rw"><div><b>Мост запускается сам</b><small>Вместе с системой, даже без значка</small></div><small class="ok" style="color:var(--em)">да</small></div></div>' +
      '<p class="gl">Оформление</p><div class="cd"><div class="rw"><div><b>Зимнее оформление</b><small style="white-space:normal">Тихий снег и ледяные блики. Выключится само 21 января</small></div><span class="seg" role="group" aria-label="Зимнее оформление"><button type="button" data-a="sw" aria-pressed="true">Авто</button><button type="button" data-a="sw" aria-pressed="false">Вкл</button><button type="button" data-a="sw" aria-pressed="false">Выкл</button></span></div></div>' +
      '<p class="gl">Обновления и отчёты</p><div class="cd"><div class="rw"><div><b>Версия программы</b><small data-k="vs" aria-live="polite">У вас последняя версия</small></div><button class="bt" type="button" data-a="uv">Проверить</button></div><div class="rw"><div><b>Автообновление и отчёты</b><small>обновляется сама, отчёты отправляются</small></div>' + tg(true, "Автообновление") + "</div></div>" +
      '<p class="gl">Если что-то не так</p><div class="cd"><div class="rw"><div><b>Проверка по шагам</b><small>Найдёт, на каком шаге не работает</small></div>' + I.next + '</div><div class="rw"><div><b>Сообщить о проблеме</b><small>Опишите, что случилось, - мы посмотрим</small></div>' + I.next + "</div></div>",
  };
  const LABEL = { px: "Прокси", st: "Сайты", ap: "Приложения", tl: "Инструменты", sg: "Настройки" };
  const AI = /claude|anthropic/i;
  const calm = matchMedia("(prefers-reduced-motion:reduce)").matches;
  const later = (fn, ms) => setTimeout(fn, calm ? Math.min(ms, 300) : ms);

  document.querySelectorAll("figure.app:not([data-live])").forEach((f) => {
    f.dataset.live = "1";
    const am = f.querySelector(".am");
    const tabs = [...f.querySelectorAll("[role=tab]")];
    const $ = (s) => f.querySelector(s);
    for (const k in SCREENS) {
      const s = document.createElement("section");
      s.dataset.s = k; s.hidden = true; s.setAttribute("role", "tabpanel"); s.setAttribute("aria-label", LABEL[k]);
      s.innerHTML = SCREENS[k];
      am.append(s);
    }
    const id = "app" + Math.random().toString(36).slice(2, 7);
    tabs.forEach((t) => { const p = am.querySelector('section[data-s="' + t.dataset.s + '"]'); p.id = id + t.dataset.s; t.setAttribute("aria-controls", p.id); });

    const show = (k, focus) => {
      tabs.forEach((t) => { const on = t.dataset.s === k; t.setAttribute("aria-selected", on); t.tabIndex = on ? 0 : -1; if (on && focus) t.focus(); });
      am.querySelectorAll("section").forEach((s) => (s.hidden = s.dataset.s !== k));
      am.scrollTop = 0;
    };
    tabs.forEach((t, i) => {
      t.addEventListener("click", () => show(t.dataset.s));
      t.addEventListener("keydown", (e) => {
        const d = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
        const j = d ? (i + d + tabs.length) % tabs.length : e.key === "Home" ? 0 : e.key === "End" ? tabs.length - 1 : -1;
        if (j < 0) return;
        e.preventDefault(); show(tabs[j].dataset.s, true);
      });
    });

    // Обзор: соединения понемногу прибывают, пока окно на экране и мост не на паузе
    const nums = f.querySelectorAll(".sp b"), bar = $(".sp .br i"), chips = f.querySelectorAll(".ch em");
    let via = 412, dir = 288, vis = false, paused = false;
    setInterval(() => {
      if (!vis || paused || document.hidden) return;
      via += 1 + (Math.random() * 3 | 0); if (Math.random() < 0.4) dir++;
      nums[0].textContent = via; nums[1].textContent = dir;
      bar.style.width = (via / (via + dir) * 100).toFixed(1) + "%";
      const c = chips[Math.random() * chips.length | 0]; if (Math.random() < 0.5) c.textContent = +c.textContent + 1;
    }, 3200);
    if ("IntersectionObserver" in window) new IntersectionObserver((es) => (vis = es[0].isIntersecting)).observe(f); else vis = true;

    const status = (b, s, off) => {
      $(".h b").textContent = b; $(".h small").textContent = s;
      $(".dt.big").classList.toggle("off", off); $(".ex .dt").classList.toggle("off", off); $(".sd").classList.toggle("off", off);
    };
    const ck = $(".ck");
    const run = (btn) => {
      if (ck.classList.contains("wait")) return;
      ck.classList.add("wait"); ck.firstElementChild.textContent = "Проверяю…"; btn.disabled = true;
      later(() => { ck.classList.remove("wait"); ck.firstElementChild.textContent = "Всё чисто"; btn.disabled = false; }, 1100);
    };
    const flip = (el, text, back, ms) => { el.textContent = text; later(() => (el.textContent = back), ms); };

    f.addEventListener("click", (e) => {
      const b = e.target.closest("button");
      if (!b || !f.contains(b)) return;
      if (b.getAttribute("role") === "switch") {
        const on = b.getAttribute("aria-checked") !== "true";
        b.setAttribute("aria-checked", on);
        const rw = b.closest("[data-k=sites] .rw"); if (rw) rw.classList.toggle("off", !on);
        return;
      }
      if (b.dataset.go) return show(b.dataset.go);
      const sec = b.closest("section");
      switch (b.dataset.a) {
        case "ck": run(b); break;
        case "ps":
          paused = !paused; b.setAttribute("aria-pressed", paused); b.setAttribute("aria-label", paused ? "Продолжить" : "Пауза");
          b.innerHTML = paused ? I.play : I.pause; f.classList.toggle("paused", paused);
          paused ? status("Мост на паузе", "программы из списка пока идут напрямую", true) : status("Мост активен", "работает 7 ч 46 мин", false);
          break;
        case "rs":
          if (paused) break;
          status("Перезапускаю мост…", "секунду", true);
          later(() => !paused && status("Мост активен", "работает 0 мин", false), 1200);
          break;
        case "op": f.classList.remove("min"); tabs.find((t) => t.tabIndex === 0).focus(); break;
        case "pa": { const r = sec.querySelector("[data-k=pi]"); r.hidden = !r.hidden; if (!r.hidden) r.querySelector("input").focus(); break; }
        case "pd": {
          const r = sec.querySelector("[data-k=pi]"), inp = r.querySelector("input"), host = inp.value.trim().split(/[:@\s]/)[0];
          if (!host) { inp.focus(); break; }
          const tmp = document.createElement("div"); tmp.innerHTML = proxy("", "Новый · проверяю скорость", "-", 0);
          tmp.firstChild.querySelector("b").textContent = host.slice(0, 40);
          sec.querySelector("[data-k=pres]").append(tmp.firstChild); inp.value = ""; r.hidden = true;
          break;
        }
        case "pm": {
          const main = sec.querySelector("[data-k=pmain]"), res = sec.querySelector("[data-k=pres]");
          if (b.parentNode === main) break;
          const cur = main.firstElementChild;
          main.append(b); res.prepend(cur);
          b.querySelector(".dt").classList.remove("off"); cur.querySelector(".dt").classList.add("off");
          break;
        }
        case "sa": sec.querySelector("[data-k=sq]").focus(); break;
        case "rt": b.firstChild.textContent = b.firstChild.textContent === "Авто" ? "198.51.100.7" : "Авто"; break;
        case "vl": case "vg": {
          const g = b.dataset.a === "vg";
          sec.querySelector("[data-k=apps]").classList.toggle("grid", g);
          sec.querySelectorAll("[data-a=vl],[data-a=vg]").forEach((x) => x.setAttribute("aria-pressed", (x.dataset.a === "vg") === g));
          break;
        }
        case "ao": {
          const s = b.closest(".rw").querySelector("small");
          if (!s.classList.contains("ok")) { s.className = "ok"; s.textContent = "Через мост · 1 соединение"; }
          flip(b.lastChild, "Открыто", "Открыть", 1600);
          break;
        }
        case "tc": { const s = b.closest(".rw").querySelector("small"); s.textContent = "Готово: следующий вход как с нового компьютера"; s.className = "ok"; b.disabled = true; break; }
        case "ta": flip(b.closest(".rw").querySelector("small"), "Сохранено в «Загрузки»: claude-chats.zip", "Чаты Code и Cowork одним ZIP в «Загрузки»", 2600); break;
        case "sw": b.parentNode.querySelectorAll("button").forEach((x) => x.setAttribute("aria-pressed", x === b)); break;
        case "uv": { const s = sec.querySelector("[data-k=vs]"); s.textContent = "Проверяю…"; later(() => (s.textContent = "У вас последняя версия"), 900); break; }
      }
    });
    // кнопки рамки: свернуть и закрыть прячут окно в трей, как в программе
    f.querySelectorAll(".ab button").forEach((b) => b.addEventListener("click", () => { f.classList.add("min"); $("[data-a=op]").focus(); }));

    // Сайты: куда пойдёт адрес
    const q = $("[data-k=sq]"), hint = $("[data-k=sh]");
    q.addEventListener("input", () => {
      const v = q.value.trim().toLowerCase();
      hint.hidden = !v; if (!v) return;
      let host = v.replace(/^[a-z]+:\/\//, "").split(/[/?#:\s]/)[0];
      const rows = [...f.querySelectorAll("[data-k=sites] .rw")];
      const hit = rows.find((r) => host.endsWith(r.querySelector("small").textContent.split(" ")[0]));
      hint.innerHTML = "";
      const b = document.createElement("b"), t = document.createTextNode("");
      if (AI.test(host)) { b.textContent = "Через прокси"; t.textContent = ": это AI-сервис, он всегда идёт через мост"; }
      else if (hit && !hit.classList.contains("off")) { b.textContent = "Через прокси"; t.textContent = ": " + host + " есть в списке сайтов"; }
      else { b.textContent = "Напрямую"; b.className = "d"; t.textContent = ": " + (host || v) + " откроется без прокси, как обычно"; }
      hint.append(b, t);
    });
  });
})();
