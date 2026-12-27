// Общая шапка портала: меню на телефоне и плавающая панель при прокрутке.
(() => {
  const sh = document.querySelector(".sh");
  if (!sh) return;
  const lift = () => sh.classList.toggle("compact", scrollY > 12);
  addEventListener("scroll", lift, { passive: true });
  lift();
  const btn = sh.querySelector(".sh-burger");
  const set = (on) => {
    sh.classList.toggle("open", on);
    btn.setAttribute("aria-expanded", String(on));
  };
  btn.addEventListener("click", () => set(!sh.classList.contains("open")));
  sh.querySelectorAll(".sh-a").forEach((a) => a.addEventListener("click", () => set(false)));
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") set(false); });
  document.addEventListener("click", (e) => { if (!sh.contains(e.target)) set(false); });
  matchMedia("(min-width:921px)").addEventListener("change", (m) => { if (m.matches) set(false); });
})();

// Стопка листов: где лист прилипает и насколько его накрыл следующий (последний накрывает подвал).
(() => {
  const main = document.querySelector("main.stack");
  if (!main || !matchMedia("(min-width:900px)").matches) return;
  const bl = [...main.querySelectorAll(":scope>.sheet")];
  const foot = document.querySelector("footer.sf");
  const tick = () => {
    const H = innerHeight;
    bl.forEach((b, i) => {
      const n = bl[i + 1] || foot;
      if (!n) return;
      const st = bl[i + 1] ? parseFloat(n.style.getPropertyValue("--st")) || 80 : 0;
      const c = Math.max(0, Math.min(1, (H - n.getBoundingClientRect().top) / (H - st)));
      b.style.setProperty("--c", (c * c).toFixed(3));
    });
  };
  const fit = () => { bl.forEach((b) => b.style.setProperty("--st", Math.min(80, innerHeight - b.offsetHeight) + "px")); tick(); };
  let q = 0;
  addEventListener("scroll", () => { if (!q) { q = 1; requestAnimationFrame(() => { q = 0; tick(); }); } }, { passive: true });
  addEventListener("resize", fit); addEventListener("load", fit); fit();
})();

// Наверх: рельс маршрута по разделам (широкие экраны) и круглая кнопка (узкие). Появляются после 35% страницы.
(() => {
  const arrow = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m5 12 7-7 7 7"/><path d="M12 19V5"/></svg>';
  const calm = matchMedia("(prefers-reduced-motion:reduce)").matches;
  const go = (y) => scrollTo({ top: y, behavior: calm ? "auto" : "smooth" });
  const heads = [...document.querySelectorAll("main h2")].filter((h) => h.offsetParent);
  const name = (h) => h.textContent.trim().replace(/\s+/g, " ");
  let rail, ol, as = [];
  if (heads.length >= 2) {
    rail = document.createElement("nav");
    rail.className = "rail"; rail.setAttribute("aria-label", "Разделы страницы");
    rail.innerHTML = '<button class="top" type="button" aria-label="Наверх">' + arrow + "</button><ol>" + heads.map(() => '<li><a href="#"><i></i><span></span></a></li>').join("") + '</ol>';
    ol = rail.querySelector("ol");
    const pk = document.createElement("span"); pk.className = "pk"; ol.append(pk);
    as = [...rail.querySelectorAll("a")];
    as.forEach((a, k) => {
      a.querySelector("span").textContent = name(heads[k]);
      a.addEventListener("click", (e) => { e.preventDefault(); go(heads[k].getBoundingClientRect().top + scrollY - 140); });
    });
    rail.querySelector(".top").addEventListener("click", () => go(0));
    document.body.append(rail);
  }
  const up = document.createElement("button");
  up.type = "button"; up.className = "up"; up.setAttribute("aria-label", "Наверх");
  up.innerHTML = '<svg class="ring" viewBox="0 0 54 54" aria-hidden="true"><circle cx="27" cy="27" r="26"/></svg>' + arrow;
  up.addEventListener("click", () => go(0));
  document.body.append(up);
  const tick = () => {
    const max = document.documentElement.scrollHeight - innerHeight, p = max > 0 ? Math.min(1, scrollY / max) : 0, on = p > 0.35;
    up.style.setProperty("--pg", p.toFixed(4)); up.classList.toggle("on", on); up.tabIndex = on ? 0 : -1;
    if (!rail) return;
    rail.classList.toggle("on", on);
    rail.querySelectorAll("a,button").forEach((x) => (x.tabIndex = on ? 0 : -1));
    const at = scrollY + innerHeight * 0.35, ys = heads.map((h) => h.getBoundingClientRect().top + scrollY);
    let i = -1; ys.forEach((y, k) => { if (y <= at) i = k; });
    const f = i >= 0 && i < ys.length - 1 ? Math.min(1, (at - ys[i]) / (ys[i + 1] - ys[i])) : 0;
    ol.style.setProperty("--rp", Math.max(0, Math.min(1, (i + f) / (ys.length - 1))).toFixed(4));
    as.forEach((a, k) => { a.classList.toggle("done", k <= i); a.classList.toggle("cur", k === i); });
  };
  let q = 0;
  addEventListener("scroll", () => { if (!q) { q = 1; requestAnimationFrame(() => { q = 0; tick(); }); } }, { passive: true });
  addEventListener("resize", tick); addEventListener("load", tick); tick();
})();
// Живое окно программы (главная и /helper/): его скрипт грузится, только когда окно показалось на экране
// или к нему потянулись мышью, пальцем, клавиатурой. До этого видна обычная вёрстка экрана «Обзор».
(() => {
  const f = document.querySelector("figure.app");
  if (!f || !document.currentScript) return;
  const src = new URL("app.js", document.currentScript.src).href;
  const idle = window.requestIdleCallback || ((fn) => setTimeout(fn, 200));
  let io, done = false;
  const go = () => {
    if (done) return;
    done = true; if (io) io.disconnect();
    const s = document.createElement("script"); s.src = src; s.async = true; document.head.append(s);
  };
  ["pointerenter", "focusin", "touchstart"].forEach((t) => f.addEventListener(t, go, { once: true, passive: true }));
  if (!("IntersectionObserver" in window)) return go();
  io = new IntersectionObserver((es) => { if (es[0].isIntersecting) idle(go); });
  io.observe(f);
})();
