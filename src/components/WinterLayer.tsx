import { useEffect, useRef } from "react";
import { useReducedMotion } from "framer-motion";
import { useWinter } from "../lib/season";
import { useUiActive } from "../lib/uiLive";

/*
  Зимний слой главного окна: северное сияние вверху, снег и сугроб внизу.
  Лежит под содержимым (карточки непрозрачные, снег виден в промежутках) и
  не ловит мышь.

  Нагрузка: снег рисуется на canvas не чаще 30 кадров в секунду и только
  пока окно живо (видно, в фокусе, им пользуются - lib/uiLive). В простое
  кадр замирает, и окно не тратит процессор. При «уменьшить движение» -
  неподвижные снежинки без анимации.
*/

interface Flake {
  x: number;
  y: number;
  r: number;
  vy: number;
  sway: number;
  phase: number;
  freq: number;
  alpha: number;
  /** Сдвиг от курсора: снежинки мягко расходятся вокруг него. */
  push: number;
}

const FRAME_MS = 1000 / 30;

/** Мягкая снежинка: заранее нарисованный круг с размытым краем. */
function makeSprite(): HTMLCanvasElement {
  const s = document.createElement("canvas");
  s.width = s.height = 32;
  const g = s.getContext("2d");
  if (g) {
    const grad = g.createRadialGradient(16, 16, 0, 16, 16, 16);
    grad.addColorStop(0, "rgba(255,255,255,1)");
    grad.addColorStop(0.45, "rgba(235,245,255,0.85)");
    grad.addColorStop(1, "rgba(220,235,255,0)");
    g.fillStyle = grad;
    g.fillRect(0, 0, 32, 32);
  }
  return s;
}

function spawn(w: number, h: number, anywhere: boolean): Flake {
  // Три слоя глубины: дальние мелкие и медленные, ближние крупнее и быстрее.
  const depth = Math.random();
  const r = 0.9 + depth * depth * 2.6;
  return {
    x: Math.random() * w,
    y: anywhere ? Math.random() * h : -10 - Math.random() * 40,
    r,
    vy: 14 + depth * 34,
    sway: 6 + Math.random() * 18,
    phase: Math.random() * Math.PI * 2,
    freq: 0.25 + Math.random() * 0.5,
    alpha: 0.35 + depth * 0.5,
    push: 0,
  };
}

function Snowfall({ animate }: { animate: boolean }) {
  const ref = useRef<HTMLCanvasElement | null>(null);
  const flakes = useRef<Flake[]>([]);
  const sprite = useRef<HTMLCanvasElement | null>(null);
  const size = useRef({ w: 0, h: 0 });
  const time = useRef(0);

  useEffect(() => {
    const c = ref.current;
    const ctx = c?.getContext("2d");
    if (!c || !ctx) return;
    sprite.current ??= makeSprite();

    const draw = () => {
      const { w, h } = size.current;
      ctx.clearRect(0, 0, w, h);
      const img = sprite.current;
      if (!img) return;
      for (const f of flakes.current) {
        const x = f.x + Math.sin(f.phase + time.current * f.freq) * f.sway + f.push;
        const d = f.r * 4;
        ctx.globalAlpha = f.alpha;
        ctx.drawImage(img, x - d / 2, f.y - d / 2, d, d);
      }
      ctx.globalAlpha = 1;
    };

    const resize = () => {
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      const w = c.clientWidth;
      const h = c.clientHeight;
      size.current = { w, h };
      c.width = Math.round(w * dpr);
      c.height = Math.round(h * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      // Плотность - по площади окна, без перебора на больших экранах.
      const want = Math.max(36, Math.min(110, Math.round((w * h) / 9500)));
      const list = flakes.current;
      while (list.length < want) list.push(spawn(w, h, true));
      list.length = want;
      draw();
    };
    resize();
    const ro = new ResizeObserver(resize);
    ro.observe(c);

    if (!animate) return () => ro.disconnect();

    let pointer: { x: number; y: number } | null = null;
    const onMove = (e: PointerEvent) => {
      pointer = { x: e.clientX, y: e.clientY };
    };
    const onLeave = () => {
      pointer = null;
    };
    window.addEventListener("pointermove", onMove, { passive: true });
    document.addEventListener("pointerleave", onLeave);

    let raf = 0;
    let last = performance.now();
    let acc = 0;
    const tick = (now: number) => {
      raf = requestAnimationFrame(tick);
      acc += now - last;
      last = now;
      if (acc < FRAME_MS) return;
      // После паузы (окно спало) не прыгаем вперёд.
      const dt = Math.min(acc, 100) / 1000;
      acc = 0;
      time.current += dt;
      const { w, h } = size.current;
      // Лёгкий ветер, медленно меняющий направление.
      const wind = Math.sin(time.current * 0.07) * 9;
      for (const f of flakes.current) {
        f.y += f.vy * dt;
        f.x += wind * dt * (f.r / 2);
        if (pointer) {
          const dx = f.x + f.push - pointer.x;
          const dy = f.y - pointer.y;
          const dist2 = dx * dx + dy * dy;
          if (dist2 < 90 * 90) {
            const dist = Math.sqrt(dist2) || 1;
            f.push += (dx / dist) * (90 - dist) * 0.06;
          }
        }
        f.push *= 0.96;
        if (f.y > h + 12 || f.x < -40 || f.x > w + 40) Object.assign(f, spawn(w, h, false));
      }
      draw();
    };
    raf = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
      window.removeEventListener("pointermove", onMove);
      document.removeEventListener("pointerleave", onLeave);
    };
  }, [animate]);

  return <canvas ref={ref} className="absolute inset-0 h-full w-full" data-testid="snowfall" />;
}

export function WinterLayer() {
  const winter = useWinter();
  const active = useUiActive();
  const reduce = useReducedMotion();
  if (!winter) return null;
  return (
    <div className="pointer-events-none fixed inset-0 z-0 overflow-hidden" aria-hidden data-testid="winter-layer">
      <div className="winter-aurora deco-loop" />
      <Snowfall animate={active && !reduce} />
      <svg
        className="absolute inset-x-0 bottom-0 h-[46px] w-full"
        viewBox="0 0 1200 46"
        preserveAspectRatio="none"
      >
        <path
          d="M0 30 C120 18 210 26 320 22 C450 17 520 30 650 26 C780 22 860 12 980 18 C1080 23 1140 20 1200 16 V46 H0 Z"
          fill="oklch(96% 0.012 240 / 0.07)"
        />
        <path
          d="M0 38 C140 30 260 36 380 33 C520 29 600 38 740 35 C880 32 980 27 1100 31 C1150 33 1180 32 1200 30 V46 H0 Z"
          fill="oklch(96% 0.012 240 / 0.07)"
        />
      </svg>
    </div>
  );
}
