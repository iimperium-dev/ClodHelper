import { useEffect, useRef } from "react";
import { useReducedMotion } from "framer-motion";
import { useWinter } from "../lib/season";
import { useUiActive } from "../lib/uiLive";

/*
  Зимний слой главного окна. Сдержанно, как хорошая фотография:
  - крупный кристалл тонкой линией в углу, как гравюра; поворачивается
    очень медленно (полный оборот - 6 минут);
  - редкий медленный снег с глубиной резкости: мелкие резкие хлопья
    вдали и крупные размытые вблизи;
  - курсор как фонарик: хлопья рядом с ним чуть светлее.

  Нагрузка: кристалл крутится через CSS transform (класс deco-loop). Снег на canvas не чаще 30 кадров в секунду и
  только пока окно живо (видно, в фокусе, им пользуются - lib/uiLive).
  При «уменьшить движение» снег неподвижен.
*/

function fitCanvas(c: HTMLCanvasElement, ctx: CanvasRenderingContext2D) {
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  const w = c.clientWidth;
  const h = c.clientHeight;
  c.width = Math.round(w * dpr);
  c.height = Math.round(h * dpr);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { w, h, dpr };
}

// ─── Кристалл-гравюра ────────────────────────────────────────────────────

/** Ветка луча: ёлочка из пар отростков под 60 градусов, к концу короче. */
function arm(len: number): string {
  let d = `M0 0 L0 ${-len} `;
  const pairs = 5;
  for (let i = 1; i <= pairs; i++) {
    const y = -len * (0.2 + 0.15 * i);
    const l = len * (0.3 - 0.045 * i);
    const dx = l * Math.sin(Math.PI / 3);
    const dy = l * Math.cos(Math.PI / 3);
    d += `M0 ${y.toFixed(1)} L${(-dx).toFixed(1)} ${(y - dy).toFixed(1)} M0 ${y.toFixed(1)} L${dx.toFixed(1)} ${(y - dy).toFixed(1)} `;
    // Вторичные иглы на двух нижних отростках.
    if (i <= 2) {
      const mx = -dx * 0.55;
      const my = y - dy * 0.55;
      d += `M${mx.toFixed(1)} ${my.toFixed(1)} L${(mx - l * 0.18).toFixed(1)} ${(my - l * 0.3).toFixed(1)} `;
      d += `M${(-mx).toFixed(1)} ${my.toFixed(1)} L${(-mx + l * 0.18).toFixed(1)} ${(my - l * 0.3).toFixed(1)} `;
    }
  }
  return d;
}

function hexagon(r: number): string {
  let d = "";
  for (let i = 0; i < 6; i++) {
    const a = (i * Math.PI) / 3 - Math.PI / 2;
    d += `${i ? "L" : "M"}${(Math.cos(a) * r).toFixed(1)} ${(Math.sin(a) * r).toFixed(1)} `;
  }
  return d + "Z";
}

const ARM = arm(250);
const RINGS = [34, 62, 200].map(hexagon).join(" ");

/** Крупный кристалл тонкой линией в углу окна: водяной знак сезона. */
function Crystal() {
  return (
    <svg
      className="absolute -right-[170px] -top-[150px] h-[600px] w-[600px]"
      viewBox="-300 -300 600 600"
      data-testid="winter-crystal"
    >
      <g className="winter-crystal deco-loop" fill="none" strokeLinecap="round">
        <g stroke="oklch(92% 0.03 225 / 0.11)" strokeWidth="0.9">
          {[0, 60, 120, 180, 240, 300].map((r) => (
            <path key={r} d={ARM} transform={`rotate(${r})`} />
          ))}
        </g>
        <path d={RINGS} stroke="oklch(92% 0.03 225 / 0.06)" strokeWidth="0.7" />
        <circle r="3" fill="oklch(95% 0.03 225 / 0.12)" />
      </g>
    </svg>
  );
}

// ─── Снег ────────────────────────────────────────────────────────────────

interface Flake {
  x: number;
  y: number;
  size: number;
  vy: number;
  sway: number;
  phase: number;
  freq: number;
  alpha: number;
  bokeh: boolean;
}

const FRAME_MS = 1000 / 30;
const LIGHT_R = 150;

function makeSprite(soft: boolean): HTMLCanvasElement {
  const s = document.createElement("canvas");
  s.width = s.height = 64;
  const g = s.getContext("2d");
  if (g) {
    const grad = g.createRadialGradient(32, 32, 0, 32, 32, 32);
    if (soft) {
      // Размытый «боке»: ровное пятно с мягким краем.
      grad.addColorStop(0, "rgba(235,244,255,0.9)");
      grad.addColorStop(0.55, "rgba(235,244,255,0.75)");
      grad.addColorStop(1, "rgba(235,244,255,0)");
    } else {
      grad.addColorStop(0, "rgba(255,255,255,1)");
      grad.addColorStop(0.35, "rgba(244,249,255,0.85)");
      grad.addColorStop(1, "rgba(235,244,255,0)");
    }
    g.fillStyle = grad;
    g.fillRect(0, 0, 64, 64);
  }
  return s;
}

function spawn(w: number, h: number, anywhere: boolean): Flake {
  const bokeh = Math.random() < 0.12;
  const depth = Math.random();
  return {
    x: Math.random() * w,
    y: anywhere ? Math.random() * h : -30 - Math.random() * 40,
    size: bokeh ? 16 + Math.random() * 16 : 1.6 + depth * 2.6,
    vy: bokeh ? 22 + Math.random() * 10 : 7 + depth * 13,
    sway: bokeh ? 10 + Math.random() * 10 : 4 + Math.random() * 9,
    phase: Math.random() * Math.PI * 2,
    freq: 0.15 + Math.random() * 0.3,
    alpha: bokeh ? 0.05 + Math.random() * 0.05 : 0.22 + depth * 0.4,
    bokeh,
  };
}

function Snowfall({ animate }: { animate: boolean }) {
  const ref = useRef<HTMLCanvasElement | null>(null);
  const flakes = useRef<Flake[]>([]);
  const size = useRef({ w: 0, h: 0 });
  const time = useRef(0);

  useEffect(() => {
    const c = ref.current;
    const ctx = c?.getContext("2d");
    if (!c || !ctx) return;
    const sharp = makeSprite(false);
    const soft = makeSprite(true);
    let pointer: { x: number; y: number } | null = null;

    const draw = () => {
      const { w, h } = size.current;
      ctx.clearRect(0, 0, w, h);
      for (const f of flakes.current) {
        const x = f.x + Math.sin(f.phase + time.current * f.freq) * f.sway;
        let a = f.alpha;
        if (pointer) {
          const d = Math.hypot(x - pointer.x, f.y - pointer.y);
          if (d < LIGHT_R) a = Math.min(0.95, a * (1 + 1.4 * (1 - d / LIGHT_R)));
        }
        ctx.globalAlpha = a;
        ctx.drawImage(f.bokeh ? soft : sharp, x - f.size / 2, f.y - f.size / 2, f.size, f.size);
      }
      ctx.globalAlpha = 1;
    };

    const resize = () => {
      const { w, h } = fitCanvas(c, ctx);
      size.current = { w, h };
      const want = Math.max(18, Math.min(48, Math.round((w * h) / 18000)));
      const list = flakes.current;
      while (list.length < want) list.push(spawn(w, h, true));
      list.length = want;
      draw();
    };
    resize();
    const ro = new ResizeObserver(resize);
    ro.observe(c);
    if (!animate) return () => ro.disconnect();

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
      const dt = Math.min(acc, 100) / 1000;
      acc = 0;
      time.current += dt;
      const { w, h } = size.current;
      const wind = Math.sin(time.current * 0.05) * 6;
      for (const f of flakes.current) {
        f.y += f.vy * dt;
        f.x += wind * dt * (f.bokeh ? 1.6 : 0.6);
        if (f.y > h + 30 || f.x < -40 || f.x > w + 40) Object.assign(f, spawn(w, h, false));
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
      <Crystal />
      <Snowfall animate={active && !reduce} />
    </div>
  );
}
