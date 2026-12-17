import { useEffect, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Loader2 } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { Button } from "./Button";
import { autoUpdateGet, updateCheck } from "../lib/api";
import { openUpdateDialog } from "../lib/updateBus";
import type { UpdateInfo } from "../lib/types";
import { cn } from "../lib/cn";

const SESSION_KEY = "clod.update.checked";

function remember(r: UpdateInfo | null) {
  try {
    sessionStorage.setItem(SESSION_KEY, JSON.stringify(r));
  } catch {
    /* ignore */
  }
}

/** Одна проверка за сеанс приложения (GitHub API не дёргаем на каждый заход).
    Ошибку не кэшируем и не выдаём за «последнюю версию» - показываем её. */
async function checkOnce(force: boolean): Promise<{ info: UpdateInfo | null; error: string | null }> {
  try {
    const cached = sessionStorage.getItem(SESSION_KEY);
    if (!force && cached) return { info: JSON.parse(cached) as UpdateInfo | null, error: null };
  } catch {
    /* нет sessionStorage - просто проверим */
  }
  try {
    const r = await updateCheck();
    remember(r);
    return { info: r, error: null };
  } catch (e) {
    return { info: null, error: String(e) };
  }
}

/*
  Обновление приложения: «Доступна версия X» → «Обновить» открывает окно
  обновления (UpdateDialog): что нового и живой ход установки.
  compact - плашка для Обзора; иначе - блок для Настроек с ручной проверкой.
*/
export function UpdateBanner({ compact, embedded }: { compact?: boolean; embedded?: boolean }) {
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [checked, setChecked] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [auto, setAuto] = useState(false);

  useEffect(() => {
    void autoUpdateGet().then((a) => setAuto(a.enabled)).catch(() => {});
    void checkOnce(false).then((r) => {
      setInfo(r.info);
      setError(r.error);
      setChecked(true);
    });
    // Фоновая проверка (раз в несколько часов) нашла новую версию.
    const un = listen<UpdateInfo>("update:available", (e) => {
      remember(e.payload);
      setInfo(e.payload);
      setError(null);
      setChecked(true);
    });
    return () => void un.then((f) => f());
  }, []);

  const check = async () => {
    setBusy(true);
    setError(null);
    const r = await checkOnce(true);
    setInfo(r.info);
    setError(r.error);
    setChecked(true);
    setBusy(false);
  };

  if (compact && !info) return null;
  // Поставится само: условия - как в auto_update::decide (окно закрыто или свёрнуто, 10 минут
  // без мыши и клавиатуры, мост затих). Текст целиком, без обрезки.
  const silent = !!info && !info.manual_only && auto && !!info.handles_silently;

  return (
    <AnimatePresence>
      <motion.div
        initial={{ opacity: 0, y: 4 }}
        animate={{ opacity: 1, y: 0 }}
        className={compact ? "mt-3" : ""}
      >
        <div
          data-update-card
          className={cn(
            "flex items-center justify-between gap-3 px-4 py-3",
            !embedded && "rounded-xl border border-vb-border bg-vb-surface",
          )}
        >
          <div className="min-w-0">
            <div className="text-[13px] font-medium text-vb-fg">
              {info ? `Доступна версия ${info.version}` : embedded ? "Версия программы" : "Обновления"}
            </div>
            <div
              className={cn(
                "text-[12px]",
                silent ? "text-pretty leading-snug text-vb-silver-faint" : error && !info ? "text-vb-warn" : "truncate text-vb-silver-faint",
              )}
            >
              {info
                ? info.manual_only
                  ? "Поставьте вручную со страницы релиза"
                  : silent
                    ? "Поставится само, когда окно закрыто или свёрнуто, компьютер простаивает и мост не занят"
                    : "Посмотрите, что нового, - обновление в один клик"
                : busy
                  ? "Проверяю…"
                  : error
                    ? `${error.replace(/^Не удалось проверить обновления:\s*/, "Не удалось проверить: ")}`
                    : checked
                      ? "У вас последняя версия"
                      : "Проверяю…"}
            </div>
          </div>
          {info ? (
            <Button variant="primary" size="sm" onClick={() => openUpdateDialog(info)}>
              {info.manual_only ? "Подробнее" : "Обновить"}
            </Button>
          ) : (
            !compact && (
              <Button variant="secondary" size="sm" onClick={check} disabled={busy}>
                {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                {error ? "Повторить" : "Проверить"}
              </Button>
            )
          )}
        </div>
      </motion.div>
    </AnimatePresence>
  );
}
