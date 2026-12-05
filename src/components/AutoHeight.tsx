import { useEffect, useRef, useState, type ReactNode } from "react";
import { motion, useReducedMotion } from "framer-motion";

/*
  Контейнер, который плавно подстраивает высоту под содержимое (смена вкладки,
  загрузка данных) и прокручивается, если места не хватает. Родитель должен быть
  flex-колонкой с ограничением высоты: контейнер сжимается вместе с ним.
*/
export function AutoHeight({ children, className }: { children: ReactNode; className?: string }) {
  const inner = useRef<HTMLDivElement | null>(null);
  const [h, setH] = useState<number | "auto">("auto");
  const reduced = !!useReducedMotion();

  useEffect(() => {
    const el = inner.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setH(el.offsetHeight));
    ro.observe(el);
    setH(el.offsetHeight);
    return () => ro.disconnect();
  }, []);

  return (
    <motion.div
      initial={false}
      animate={{ height: h }}
      transition={reduced ? { duration: 0 } : { duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
      className={`min-h-0 shrink overflow-y-auto overscroll-contain ${className ?? ""}`}
    >
      <div ref={inner}>{children}</div>
    </motion.div>
  );
}
