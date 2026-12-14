import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Check, Loader2, Route } from "lucide-react";
import { Button } from "./Button";
import { appsAddBuiltin, claudeProxyEnable, proxyUsage } from "../lib/api";
import { easeExit, easeQuint } from "../lib/motion";
import { useStatus } from "../lib/status";
import type { ProxyUsage } from "../lib/types";

/*
  Мост работает, но ни Claude Desktop, ни приложения, ни браузеры, ни сайты, ни
  переменные терминала не включены: всё идёт напрямую, и человеку кажется, что
  прокси сломан. Спокойная карточка объясняет это и ведёт к нужным кнопкам.
  Пока данных нет или запрос упал - молчим. Включено хоть что-то - карточки нет.
*/
export function IdleNotice({ onNavigate }: { onNavigate: (view: "apps" | "sites") => void }) {
  const reduce = !!useReducedMotion();
  const { refresh } = useStatus();
  const [usage, setUsage] = useState<ProxyUsage | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Что ответил бэкенд после «Включить Claude Desktop»: остаётся до ухода со страницы.
  const [done, setDone] = useState<string | null>(null);
  // Номер последнего запроса: поздний старый ответ не должен вернуть карточку.
  const lastReq = useRef(0);
  const busyRef = useRef(false);
  const lastLoad = useRef(0);

  const load = useCallback(async () => {
    const id = ++lastReq.current;
    lastLoad.current = Date.now();
    let next: ProxyUsage | null = null;
    try {
      next = await proxyUsage();
    } catch {
      next = null;
    }
    if (id === lastReq.current) setUsage(next);
  }, []);

  // При открытии Обзора и при возврате фокуса окну (пока включаем - не трогаем).
  useEffect(() => {
    // На Mac запрос запускает несколько программ: по фокусу не чаще раза в 10 секунд.
    const onFocus = () => {
      if (busyRef.current || Date.now() - lastLoad.current < 10_000) return;
      void load();
    };
    void load();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [load]);

  const enableClaude = async () => {
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      const r = await claudeProxyEnable();
      // Включил - значит выбрал: Claude Desktop - в список «Приложений», на
      // «Обзор» и в трей (тот же выбор, что «Добавить» в «Есть на компьютере»).
      await appsAddBuiltin("claude-desktop").catch(() => {});
      setDone(r.policy.notice ?? "Claude Desktop теперь ходит через прокси. Если он открыт, перезапустите его.");
      await Promise.all([load(), refresh()]);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const show = usage !== null && usage.nothing;
  const claude = usage?.claude_desktop_installed ?? false;

  return (
    <>
    <AnimatePresence initial={false}>
      {show && (
        <motion.div
          key="idle"
          initial={reduce ? false : { opacity: 0, height: 0 }}
          animate={{ opacity: 1, height: "auto", transition: reduce ? { duration: 0 } : easeQuint }}
          exit={{ opacity: 0, height: 0, transition: reduce ? { duration: 0 } : easeExit }}
          className="overflow-hidden"
        >
          <section
            data-testid="idle-notice"
            aria-labelledby="idle-notice-title"
            className="mt-4 flex gap-3 rounded-lg border border-vb-border bg-vb-surface px-4 py-3"
          >
            <Route aria-hidden className="mt-0.5 h-4 w-4 shrink-0 text-vb-silver-dim" />
            <div className="min-w-0 flex-1">
              <h2 id="idle-notice-title" className="text-[13px] font-medium text-vb-fg">Через прокси сейчас ничего не идёт</h2>
              <p className="mt-1 text-[12px] leading-snug text-vb-silver">
                Ни одно приложение, браузер или сайт не включены, поэтому весь трафик идёт напрямую, мимо прокси.
              </p>
              <div className="mt-3 flex flex-wrap gap-2">
                {claude && (
                  <Button size="sm" onClick={enableClaude} disabled={busy} aria-busy={busy}>
                    {busy && <Loader2 aria-hidden className="h-3.5 w-3.5 animate-spin" />}
                    Включить Claude Desktop
                  </Button>
                )}
                <Button variant={claude ? "secondary" : "primary"} size="sm" onClick={() => onNavigate("apps")}>
                  Добавить браузер
                </Button>
                {!claude && (
                  <Button variant="secondary" size="sm" onClick={() => onNavigate("sites")}>
                    Выбрать сайты
                  </Button>
                )}
              </div>
              {error && <p role="alert" className="mt-2 text-[11px] text-vb-loss">{error}</p>}
            </div>
          </section>
        </motion.div>
      )}
    </AnimatePresence>
    {done && !show && (
      <p data-testid="idle-done" role="status" className="mt-4 flex items-center gap-2 px-1 text-[12px] text-vb-silver-dim">
        <Check aria-hidden className="h-3.5 w-3.5 shrink-0 text-vb-emerald" />
        {done}
      </p>
    )}
    </>
  );
}
