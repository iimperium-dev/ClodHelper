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
