import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { FolderOpen, Loader2, Search } from "lucide-react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { appsIcons, appsSearch } from "../lib/api";
import type { FoundApp } from "../lib/types";
import { cn } from "../lib/cn";
import { isMac, isLinux, isWindows } from "../lib/platform";
import { NoIcon } from "./AppTile";

interface Props {
  /** Пути приложений, уже видных в списке, - их не предлагаем. Убранные
   *  (в том числе встроенные) находятся: выбор возвращает их в список. */
  existing: string[];
  onAdd: (name: string, path: string) => Promise<void>;
  onClose: () => void;
}

/*
  Добавление приложения: пишете название - поиск среди установленных
  программ (macOS - Spotlight, Windows - меню «Пуск» и «Приложения и
  возможности»; русские имена и транслит: «телег» → Telegram). Выбор подсказки сразу добавляет. Папка
  справа - ручной выбор .app / .exe, если программы нет в поиске.
  Клавиатура: ↑/↓, Enter, Esc.
*/
/** Ключ сравнения путей: на Windows регистр и «/» против «\» не важны. */
const pathKey = (p: string) => (isWindows ? p.replace(/\//g, "\\").toLowerCase() : p);

/** Подпись под найденной программой: папка, магазин Windows и что будет. */
function subtitle(r: FoundApp): string {
  if (r.why === "mac") return "Пока нельзя пустить через прокси";
  const store = /^[^\\/]+![^\\/]+$/.test(r.path);
  if (!store) return r.path.replace(/[\\/][^\\/]+$/, "") || "/";
  if (r.store === "no") return "Microsoft Store · пока нельзя через прокси";
  if (r.store === "ask") return "Microsoft Store · спросит разрешение Windows";
  return "Microsoft Store";
}

/** Почему программу пока нельзя добавить: спокойной строкой по клику. */
function whyHint(r: FoundApp): string | undefined {
  if (r.store !== "no") return undefined;
  if (r.why === "container") return "Windows не даёт этой программе подключиться к мосту";
  if (r.why === "mac") return "На Mac эту программу пока нельзя пустить через прокси";
  return "Для этой программы пока нет способа";
}

export function AppSearchAdd({ existing, onAdd, onClose }: Props) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<FoundApp[]>([]);
  const [searching, setSearching] = useState(false);
  const [active, setActive] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Программа из магазина ждёт окна прав Windows. */
  const [asking, setAsking] = useState(false);
  /** Почему выбранную программу пока нельзя добавить (тихая строка). */
  const [reason, setReason] = useState<string | null>(null);
  const [icons, setIcons] = useState<Record<string, string>>({});
  const seq = useRef(0);
  // Список приложений перерисовывается от опросов статуса - в зависимости
  // эффекта поиска его не берём, иначе поиск перезапускался бы сам.
  const known = useRef(new Set<string>());
  known.current = new Set(existing.map(pathKey));
  /** Пути, за иконками которых уже ходили (удачно или нет) - не повторяем. */
  const asked = useRef(new Set<string>());

  // Настоящие иконки найденных программ: на Windows приходят в самом ответе,
  // на macOS - подгружаются после подсказок.
  useEffect(() => {
    const need = results.filter((r) => !r.icon).map((r) => r.path).filter((p) => !asked.current.has(p));
    if (need.length === 0) return;
    need.forEach((p) => asked.current.add(p));
    appsIcons(need)
      .then((got) => setIcons((old) => ({ ...old, ...got })))
      .catch(() => {});
  }, [results]);

  useEffect(() => {
    const q = query.trim();
    if (q.length < 2) {
      setResults([]);
      return;
    }
    const id = ++seq.current;
    setSearching(true);
    const t = window.setTimeout(async () => {
      const found = await appsSearch(q).catch(() => [] as FoundApp[]);
      if (id !== seq.current) return; // ответ на устаревший запрос
      setResults(found.filter((f) => !known.current.has(pathKey(f.path))));
      setReason(null);
      setActive(0);
      setSearching(false);
    }, 140);
    return () => window.clearTimeout(t);
  }, [query]);

  const add = async (name: string, path: string, ask = false) => {
    setBusy(true);
    setError(null);
    setReason(null);
    // Окно на движке Edge: строка появится только после разрешения Windows.
    setAsking(ask);
    try {
      await onAdd(name, path);
    } catch (e) {
      setError(String(e).replace(/^Error:\s*/i, ""));
    } finally {
      setBusy(false);
      setAsking(false);
    }
  };

  /** Выбор подсказки: добавить или сказать, почему пока нельзя. */
  const pick = (r: FoundApp) => {
    if (r.store === "no") {
      setError(null);
      setReason(whyHint(r) ?? null);
      return;
    }
    void add(r.name, r.path, r.store === "ask");
  };

  const pickManually = async () => {
    const selected = await openDialog({
      multiple: false,
      // macOS: .app - это папка-бандл, но диалог выбирает её как файл.
      // Linux: у программ нет расширения - без фильтра.
      filters: isLinux ? undefined : [{ name: "Программа", extensions: [isMac ? "app" : "exe"] }],
      defaultPath: isMac ? "/Applications" : isLinux ? "/usr/bin" : undefined,
    });
    if (typeof selected === "string") {
      const name =
        selected
          .replace(/[\\/]+$/, "")
          .split(/[\\/]/)
          .pop()
          ?.replace(/\.(app|exe)$/i, "") ?? "";
      await add(name, selected);
    }
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") onClose();
    if (results.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((a) => (a + 1) % results.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((a) => (a - 1 + results.length) % results.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const r = results[active];
      if (r && !busy) pick(r);
    }
  };

  const q = query.trim();
  return (
    <div className="surface-card mt-4 overflow-hidden">
      <div className="flex items-center gap-2 px-3">
        {searching || busy ? (
          <Loader2 className="h-4 w-4 shrink-0 animate-spin text-vb-silver-faint" />
        ) : (
          <Search className="h-4 w-4 shrink-0 text-vb-silver-faint" />
        )}
        <input
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={onKey}
          placeholder="Название программы"
          // Без автодополнения macOS: подсказка «Wec ×» над полем мешала.
          autoComplete="off"
          autoCorrect="off"
          autoCapitalize="off"
          spellCheck={false}
          {...{ writingsuggestions: "false" }}
          className="h-11 min-w-0 flex-1 bg-transparent text-[14px] text-vb-fg outline-none placeholder:text-vb-silver-faint"
        />
        <button
          type="button"
          onClick={pickManually}
          title="Выбрать вручную"
          aria-label="Выбрать программу вручную"
          className="rounded-md p-1.5 text-vb-silver-faint transition-colors hover:bg-vb-surface-2 hover:text-vb-silver active:scale-[0.94]"
        >
          <FolderOpen className="h-4 w-4" strokeWidth={1.9} />
        </button>
      </div>

      <AnimatePresence initial={false}>
        {(results.length > 0 || (q.length >= 2 && !searching)) && (
          <motion.ul
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
            className="overflow-hidden border-t border-vb-border/70 py-1"
            role="listbox"
          >
            {results.length === 0 ? (
              <li className="px-4 py-2.5 text-[12px] text-vb-silver-faint">
                Не нашлось - выберите вручную через папку справа
              </li>
            ) : (
              results.map((r, i) => {
                const icon = r.icon ?? icons[r.path];
                // Пока нельзя пустить через прокси: строка видна, но тихая.
                const off = r.store === "no";
                return (
                  <li key={r.path} role="option" aria-selected={i === active} aria-disabled={off || undefined}>
                    <button
                      type="button"
                      onMouseEnter={() => setActive(i)}
                      onClick={() => pick(r)}
                      disabled={busy}
                      title={whyHint(r)}
                      data-store={r.store}
                      className={cn(
                        "flex w-full items-center gap-3 px-3 py-2 text-left transition-colors",
                        off
                          ? "cursor-default hover:bg-vb-surface-2/30"
                          : i === active
                            ? "bg-vb-surface-2"
                            : "hover:bg-vb-surface-2/60",
                      )}
                    >
                      {icon ? (
                        <img
                          src={icon}
                          alt=""
                          className={cn("h-8 w-8 shrink-0", off && "opacity-40 grayscale")}
                          draggable={false}
                        />
                      ) : (
                        <NoIcon size={32} />
                      )}
                      <span className="min-w-0 flex-1">
                        <span
                          className={cn(
                            "block truncate text-[13px] font-medium",
                            off ? "text-vb-silver-faint" : "text-vb-fg",
                          )}
                        >
                          {r.name}
                        </span>
                        <span className="block truncate text-[11px] text-vb-silver-faint">{subtitle(r)}</span>
                      </span>
                    </button>
                  </li>
                );
              })
            )}
          </motion.ul>
        )}
      </AnimatePresence>
      {asking && !error && (
        <p className="border-t border-vb-border/70 px-4 py-2 text-[12px] text-vb-silver-dim" data-testid="search-asking">
          Сейчас Windows спросит разрешение…
        </p>
      )}
      {reason && !error && (
        <p className="border-t border-vb-border/70 px-4 py-2 text-[12px] text-vb-silver-dim" data-testid="search-reason">
          {reason}
        </p>
      )}
      {error && <p className="border-t border-vb-border/70 px-4 py-2 text-[12px] text-vb-loss">{error}</p>}
    </div>
  );
}
