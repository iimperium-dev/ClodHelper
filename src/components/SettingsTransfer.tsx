import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { Check, FileDown, FileUp, FolderOpen, Loader2, TriangleAlert } from "lucide-react";
import { Button } from "./Button";
import { ConfirmRow, InPlaceConfirm } from "./ConfirmStrip";
import { Toggle } from "./Toggle";
import { useStatus } from "../lib/status";
import { reloadRoute } from "../lib/vpnRoute";
import { revealInFolder, settingsExport, settingsImport, settingsImportPreview } from "../lib/api";
import { cn } from "../lib/cn";
import type {
  SettingsExportResult,
  SettingsImportMode,
  SettingsImportPreview,
  SettingsImportResult,
  TransferCounts,
} from "../lib/types";

const EXT = "clodhelper";
const FILTERS = [{ name: "Настройки Clod Helper", extensions: [EXT] }];

const NOT_OURS = "Это не файл настроек Clod Helper. Нужен файл с расширением .clodhelper";
const NO_PASSWORDS = "Логины и пароли прокси придётся ввести заново";
const TOO_NEW = "Файл сохранён более новой версией программы, обновите Clod Helper";
const NOT_YET = "Перенос настроек появится в следующей версии программы";
const GENERIC = "Не получилось, попробуйте ещё раз";

/** Что сказать человеку: свои тексты для известных ошибок, русские от программы - как есть, остальное - общий. */
function humanError(e: unknown): string {
  const s = typeof e === "string" ? e : e instanceof Error ? e.message : "";
  if (s === "bad_file") return NOT_OURS;
  // Команды нет в этой версии программы.
  if (/not found|unknown command|не найден/i.test(s) && /settings_|command|команд/i.test(s)) return NOT_YET;
  // Текст с адресом прокси вместе с логином и паролем человеку не показываем.
  if (/[^\s/@]+:[^\s/@]*@/.test(s)) return GENERIC;
  if (/[а-яё]/i.test(s) && !/os error/i.test(s)) return s;
  return GENERIC;
}

function plural(n: number, one: string, few: string, many: string): string {
  const m10 = n % 10;
  const m100 = n % 100;
  if (m10 === 1 && m100 !== 11) return one;
  if (m10 >= 2 && m10 <= 4 && (m100 < 10 || m100 >= 20)) return few;
  return many;
}

/** «3 прокси, 4 сайта»: нули не пишем. */
function countsText(c: TransferCounts): string {
  const parts: string[] = [];
  if (c.proxies > 0) parts.push(`${c.proxies} ${plural(c.proxies, "прокси", "прокси", "прокси")}`);
  if (c.sites > 0) parts.push(`${c.sites} ${plural(c.sites, "сайт", "сайта", "сайтов")}`);
  if (c.apps > 0) parts.push(`${c.apps} ${plural(c.apps, "приложение", "приложения", "приложений")}`);
  return parts.join(", ");
}

/** Имя файла из пути любой ОС. */
function baseName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

function defaultName(): string {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `clod-helper-настройки-${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}.${EXT}`;
}

/** «28 ноября» (с годом, если файл не этого года); пусто, если дата не читается. */
function savedOn(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const thisYear = d.getFullYear() === new Date().getFullYear();
  return d.toLocaleDateString("ru-RU", thisYear ? { day: "numeric", month: "long" } : { day: "numeric", month: "long", year: "numeric" });
}

/** «Сохранён 20 ноября на компьютере X»; чего нет - пропускается. */
function savedLine(when: string, computer: string | null | undefined): string {
  if (!when && !computer) return "Дата сохранения неизвестна";
  return ["Сохранён", when, computer && `на компьютере ${computer}`].filter(Boolean).join(" ");
}

function skippedText(names: string[]): string {
  const shown = names.slice(0, 3).join(", ");
  const more = names.length - 3;
  return more > 0 ? `${shown} и ещё ${more}` : shown;
}

function importDone(r: SettingsImportResult, mode: SettingsImportMode): string {
  const text = countsText(r.added);
  if (mode === "replace") return text ? `Готово: загружено ${text}` : "Готово: настройки заменены";
  return text ? `Готово: добавлено ${text}` : "Готово: всё из файла уже было, ничего не добавлено";
}

type Panel = "idle" | "save" | "load";
type Busy = null | "dialog" | "read" | "save" | "import";
type Done =
  | { kind: "saved"; res: SettingsExportResult }
  | { kind: "imported"; res: SettingsImportResult; mode: SettingsImportMode };

/** Куда показывать итог: у живой панели. Ушли на другую вкладку - итог ждёт возвращения. */
let liveSetDone: ((d: Done | null) => void) | null = null;
let pendingDone: Done | null = null;
function showDone(d: Done | null) {
  if (liveSetDone) liveSetDone(d);
  else pendingDone = d;
}

const MODES: SettingsImportMode[] = ["merge", "replace"];

/*
  Настройки: «Перенос на другой компьютер». В покое - заголовок, строка и две
  кнопки; предупреждение и предпросмотр раскрываются по действию. Отмена
  системного окна (путь не выбран) - не ошибка, ничего не меняется.
  «Заменить всё» удаляет текущее - сначала полоса подтверждения.
*/
export function SettingsTransfer() {
  const { refresh } = useStatus();
  const reduce = !!useReducedMotion();
  const titleId = useId();
  const secretsId = useId();

  const [panel, setPanel] = useState<Panel>("idle");
  const [busy, setBusy] = useState<Busy>(null);
  const [error, setError] = useState<string | null>(null);
  /** Файл от более новой версии: рядом с ошибкой кнопка «К обновлению». */
  const [tooNew, setTooNew] = useState(false);
  const [done, setDone] = useState<Done | null>(() => pendingDone);
  const [confirm, setConfirm] = useState(false);

  const [withoutSecrets, setWithoutSecrets] = useState(false);
  const [file, setFile] = useState<{ path: string; info: SettingsImportPreview } | null>(null);
  const [mode, setMode] = useState<SettingsImportMode>("merge");

  useEffect(() => {
    liveSetDone = setDone;
    pendingDone = null;
    return () => {
      if (liveSetDone === setDone) liveSetDone = null;
    };
  }, []);

  const panelRef = useRef<HTMLDivElement | null>(null);
  const resultRef = useRef<HTMLDivElement>(null);
  const opener = useRef<"save" | "load">("save");
  const wasPanel = useRef(false);
  const wantFocus = useRef<"save" | "load" | null>(null);
  const saveBtn = useRef<HTMLButtonElement | null>(null);
  const loadBtn = useRef<HTMLButtonElement | null>(null);
  const choiceRefs = useRef<(HTMLButtonElement | null)[]>([]);

  /** Вернуть фокус кнопке, которой открывали панель: когда она есть и не заблокирована. */
  const tryFocus = useCallback(() => {
    const want = wantFocus.current;
    const el = want === "save" ? saveBtn.current : want === "load" ? loadBtn.current : null;
    if (el && !el.disabled) {
      wantFocus.current = null;
      el.focus();
    }
  }, []);
  const saveRef = useRefCb(saveBtn, tryFocus);
  const loadRef = useRefCb(loadBtn, tryFocus);

  // Панель закрылась - фокус вернётся на кнопку, которой её открыли, как только она появится и разблокируется.
  useEffect(() => {
    if (panel === "idle" && wasPanel.current) wantFocus.current = opener.current;
    wasPanel.current = panel !== "idle";
    tryFocus();
  }, [panel, busy, tryFocus]);
  // Панель раскрылась ниже края окна - после ухода кнопок и роста высоты плавно докручиваем.
  useEffect(() => {
    if (panel === "idle") return;
    const t = window.setTimeout(
      () => panelRef.current?.scrollIntoView({ block: "nearest", behavior: reduce ? "auto" : "smooth" }),
      reduce ? 60 : 400,
    );
    return () => window.clearTimeout(t);
  }, [panel, reduce]);
  // Итог или ошибка появились под краем окна - тоже докручиваем.
  useEffect(() => {
    if (!error && !done) return;
    const t = window.setTimeout(
      () => resultRef.current?.scrollIntoView({ block: "nearest", behavior: reduce ? "auto" : "smooth" }),
      reduce ? 60 : 300,
    );
    return () => window.clearTimeout(t);
  }, [error, done, reduce]);
  /** Панель появилась - фокус на первый элемент выбора. */
  const panelMount = useCallback((el: HTMLDivElement | null) => {
    panelRef.current = el;
    el?.querySelector<HTMLElement>('[role="switch"], [role="radio"][aria-checked="true"]')?.focus({ preventScroll: true });
  }, []);

  const fail = (e: unknown) => {
    setTooNew(false);
    setError(humanError(e));
  };

  const cancel = () => {
    if (busy === "save" || busy === "import") return;
    setError(null);
    setTooNew(false);
    setConfirm(false);
    setPanel("idle");
  };
  // Esc - на окне, пока панель открыта (фокус может быть где угодно). Полоса подтверждения забирает Esc себе.
  const latest = useRef({ cancel, confirm });
  latest.current = { cancel, confirm };
  useEffect(() => {
    if (panel === "idle") return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || latest.current.confirm) return;
      e.stopPropagation();
      latest.current.cancel();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [panel]);

  const openSave = () => {
    opener.current = "save";
    setError(null);
    showDone(null);
    setWithoutSecrets(false);
    setPanel("save");
  };

  const doSave = async () => {
    setError(null);
    setBusy("dialog");
    let path: string | null = null;
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      path = await save({ defaultPath: defaultName(), filters: FILTERS });
    } catch (e) {
      fail(e);
    }
    if (typeof path !== "string") {
      setBusy(null);
      return;
    }
    setBusy("save");
    try {
      const res = await settingsExport(path, !withoutSecrets);
      showDone({ kind: "saved", res });
      setPanel("idle");
    } catch (e) {
      fail(e);
    } finally {
      setBusy(null);
    }
  };

  const doPick = async () => {
    opener.current = "load";
    setError(null);
    setTooNew(false);
    showDone(null);
    setBusy("dialog");
    let path: string | string[] | null = null;
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      path = await open({ multiple: false, filters: FILTERS });
    } catch (e) {
      fail(e);
    }
    if (typeof path !== "string") {
      setBusy(null);
      return;
    }
    setBusy("read");
    try {
      const info = await settingsImportPreview(path);
      if (info.newer) {
        setTooNew(true);
        setError(TOO_NEW);
      } else {
        setFile({ path, info });
        setMode("merge");
        setConfirm(false);
        setPanel("load");
      }
    } catch (e) {
      fail(e);
    } finally {
      setBusy(null);
    }
  };

  const doImport = async () => {
    if (!file) return;
    setError(null);
    setBusy("import");
    try {
      const res = await settingsImport(file.path, mode);
      showDone({ kind: "imported", res, mode });
      setConfirm(false);
      setPanel("idle");
      // Статус обновится сам; если не вышло - загрузка от этого не «не получилась».
      void refresh().catch(() => {});
      // Сама настройка запасного пути не переносится (она про этот компьютер), но
      // новый список прокси сбрасывает правило Happ: подписи и заметки - заново.
      reloadRoute();
    } catch (e) {
      setConfirm(false);
      fail(e);
    } finally {
      setBusy(null);
    }
  };

  const pickMode = (m: SettingsImportMode, focus = false) => {
    setMode(m);
    setError(null);
    setConfirm(false);
    if (focus) choiceRefs.current[MODES.indexOf(m)]?.focus();
  };
  const onGroupKey = (e: React.KeyboardEvent) => {
    const fwd = e.key === "ArrowDown" || e.key === "ArrowRight";
    if (!fwd && e.key !== "ArrowUp" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    if (busy !== null) return;
    pickMode(MODES[(MODES.indexOf(mode) + (fwd ? 1 : -1) + MODES.length) % MODES.length], true);
  };

  // Появление и уход: высота и прозрачность, уход быстрее. Reduced motion - только прозрачность.
  const swap = reduce
    ? { initial: { opacity: 0 }, animate: { opacity: 1 }, exit: { opacity: 0 }, transition: { duration: 0.15 } }
    : {
        initial: { height: 0, opacity: 0 },
        animate: { height: "auto", opacity: 1, transition: { duration: 0.22, ease: [0.22, 1, 0.36, 1] as const } },
        exit: { height: 0, opacity: 0, transition: { duration: 0.14, ease: [0.22, 1, 0.36, 1] as const } },
      };

  const info = file?.info;
  const when = info ? savedOn(info.saved_at) : "";
  const empty = !!info && countsText(info.counts) === "";

  return (
    <section aria-labelledby={titleId} className="mt-6">
      <h2 id={titleId} className="mb-1.5 px-1 text-[11px] font-medium text-vb-silver-faint">
        Перенос на другой компьютер
      </h2>
      <div className="surface-card p-4">
      <p className="text-[12px] text-vb-silver-faint">Прокси, сайты и приложения - одним файлом</p>

      <AnimatePresence initial={false} mode="wait">
        {panel === "idle" && (
          <motion.div key="idle" {...swap} className="-mx-1 -mb-1 scroll-my-4 overflow-hidden px-1 pb-1">
            <div className="flex gap-2 pt-3">
              <Button ref={saveRef} variant="secondary" size="sm" onClick={openSave} disabled={busy !== null}>
                <FileDown className="h-3.5 w-3.5" aria-hidden />
                Сохранить в файл
              </Button>
              <Button ref={loadRef} variant="secondary" size="sm" onClick={() => void doPick()} disabled={busy !== null}>
                {busy === "dialog" || busy === "read" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />
                ) : (
                  <FileUp className="h-3.5 w-3.5" aria-hidden />
                )}
                Загрузить из файла
              </Button>
            </div>
          </motion.div>
        )}

        {panel === "save" && (
          <motion.div
            key="save"
            {...swap}
            ref={panelMount}
            className="-mx-1 -mb-1 scroll-my-4 overflow-hidden px-1 pb-1"
          >
            <div className="pt-3">
              <AnimatePresence initial={false} mode="wait">
                {withoutSecrets ? (
                  <motion.p
                    key="plain"
                    initial={{ opacity: 0 }}
                    animate={{ opacity: 1, transition: { duration: 0.15 } }}
                    exit={{ opacity: 0, transition: { duration: 0.1 } }}
                    className="text-[12px] leading-snug text-vb-silver-dim"
                  >
                    {NO_PASSWORDS}
                  </motion.p>
                ) : (
                  <motion.p
                    key="warn"
                    initial={{ opacity: 0 }}
                    animate={{ opacity: 1, transition: { duration: 0.15 } }}
                    exit={{ opacity: 0, transition: { duration: 0.1 } }}
                    className="flex items-start gap-2 text-[12px] leading-snug text-vb-warn"
                  >
                    <TriangleAlert className="mt-px h-3.5 w-3.5 shrink-0" aria-hidden />
                    <span>В файле будут логины и пароли прокси. Храните его как пароль и не отправляйте в чаты</span>
                  </motion.p>
                )}
              </AnimatePresence>
              <div className="mt-3 flex items-start justify-between gap-3">
                <div id={secretsId} className="min-w-0 text-[13px] text-vb-silver">
                  Без паролей прокси
                  <span className="block text-[12px] leading-snug text-vb-silver-faint">
                    В файл попадут только адреса. {NO_PASSWORDS}
                  </span>
                </div>
                <Toggle
                  checked={withoutSecrets}
                  onChange={setWithoutSecrets}
                  disabled={busy !== null}
                  label="Без паролей прокси"
                  size="sm"
                  describedBy={secretsId}
                />
              </div>
              <div className="mt-3 flex gap-2">
                <Button variant="primary" size="sm" onClick={() => void doSave()} disabled={busy !== null}>
                  {(busy === "dialog" || busy === "save") && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
                  Сохранить…
                </Button>
                <Button variant="ghost" size="sm" onClick={cancel} disabled={busy === "save"}>
                  Отмена
                </Button>
              </div>
            </div>
          </motion.div>
        )}

        {panel === "load" && info && (
          <motion.div
            key="load"
            {...swap}
            ref={panelMount}
            className="-mx-1 -mb-1 scroll-my-4 overflow-hidden px-1 pb-1"
          >
            <div className="pt-3">
              <p className="text-[13px] text-vb-silver">
                {empty ? "В файле нет настроек" : `В файле: ${countsText(info.counts)}`}
              </p>
              <p className="text-[12px] text-vb-silver-faint">{savedLine(when, info.computer)}</p>
              {!info.has_secrets && !empty && (
                <p className="mt-2 text-[12px] leading-snug text-vb-warn">
                  В файле нет логинов и паролей прокси. {NO_PASSWORDS}
                </p>
              )}

              {!empty && (
                <div role="radiogroup" aria-label="Как загрузить" onKeyDown={onGroupKey} className="mt-3 flex flex-col gap-2">
                  <Choice
                    refCb={(el) => {
                      choiceRefs.current[0] = el;
                    }}
                    checked={mode === "merge"}
                    onPick={() => pickMode("merge")}
                    disabled={busy !== null}
                    title="Добавить к текущим"
                    hint="Новое добавится, совпадающее не повторится"
                  />
                  <Choice
                    refCb={(el) => {
                      choiceRefs.current[1] = el;
                    }}
                    checked={mode === "replace"}
                    onPick={() => pickMode("replace")}
                    disabled={busy !== null}
                    title="Заменить всё"
                    hint="Текущие прокси, сайты и выбор прокси для приложений будут удалены"
                    warn={mode === "replace"}
                  />
                </div>
              )}

              {/* «Заменить всё» спрашивает: вопрос встаёт на место ряда кнопок. Что в
                  файле нет паролей, уже сказано выше - строка остаётся видна. */}
              <InPlaceConfirm
                className="mt-3"
                ask={
                  confirm &&
                  mode === "replace" && (
                    <ConfirmRow
                      text="Заменить всё?"
                      note="Перед заменой программа сохранит копию"
                      wrap
                      confirmLabel="Заменить"
                      busy={busy === "import"}
                      onConfirm={() => void doImport()}
                      onCancel={() => setConfirm(false)}
                      className="rounded-xl bg-vb-surface-2/50 px-3.5 py-2.5"
                    />
                  )
                }
              >
                <div className="flex gap-2">
                  <Button
                    variant={mode === "replace" ? "danger" : "primary"}
                    size="sm"
                    onClick={() => (mode === "replace" ? setConfirm(true) : void doImport())}
                    disabled={busy !== null || empty}
                  >
                    {busy === "import" && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
                    {mode === "replace" ? "Заменить всё" : "Загрузить"}
                  </Button>
                  <Button variant="ghost" size="sm" onClick={cancel} disabled={busy === "import"}>
                    Отмена
                  </Button>
                </div>
              </InPlaceConfirm>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      <AnimatePresence initial={false}>
        {(error || done) && (
          <motion.div
            key={error ? "error" : done?.kind}
            ref={resultRef}
            {...swap}
            role={error ? "alert" : "status"}
            className="-mx-1 -mb-1 scroll-my-4 overflow-hidden px-1 pb-1"
          >
            <div className="pt-3">
              {error ? (
                <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
                  <p className="min-w-0 flex-[1_1_14rem] text-[12px] leading-snug text-vb-loss">{error}</p>
                  {tooNew && (
                    <Button
                      variant="secondary"
                      size="sm"
                      className="shrink-0"
                      onClick={() => {
                        const el = document.querySelector("[data-update-card]");
                        el?.scrollIntoView({ block: "center", behavior: reduce ? "auto" : "smooth" });
                        if (el) {
                          el.classList.remove("app-flash");
                          void (el as HTMLElement).offsetWidth;
                          el.classList.add("app-flash");
                          window.setTimeout(() => el.classList.remove("app-flash"), 1600);
                        }
                      }}
                    >
                      К обновлению
                    </Button>
                  )}
                </div>
              ) : done?.kind === "saved" ? (
                <Saved res={done.res} />
              ) : done ? (
                <Imported res={done.res} mode={done.mode} />
              ) : null}
            </div>
          </motion.div>
        )}
      </AnimatePresence>
      </div>
    </section>
  );
}

/** Ссылка на кнопку: запоминает её и сообщает, что она появилась (чтобы вернуть фокус). Одна на всё время жизни. */
function useRefCb(store: { current: HTMLButtonElement | null }, onMount: () => void) {
  return useCallback(
    (el: HTMLButtonElement | null) => {
      store.current = el;
      if (el) onMount();
    },
    [store, onMount],
  );
}

function Saved({ res }: { res: SettingsExportResult }) {
  const [revealErr, setRevealErr] = useState(false);
  const text = countsText(res.counts);
  return (
    <div className="flex flex-wrap items-start justify-between gap-x-3 gap-y-1">
      <div className="min-w-0 flex-[1_1_16rem]">
        <p className="flex items-start gap-2 text-[13px] text-vb-silver">
          <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-vb-emerald" aria-hidden />
          <span className="min-w-0 truncate" title={res.path}>
            Сохранено: {baseName(res.path)}
          </span>
        </p>
        {(text || !res.with_secrets) && (
          <p className="pl-[22px] text-[12px] text-vb-silver-faint">
            {[text, !res.with_secrets && "без паролей прокси"].filter(Boolean).join(", ")}
          </p>
        )}
        <p className="pl-[22px] text-[12px] leading-snug text-vb-silver-faint">
          {res.with_secrets ? "В файле пароли прокси - храните его как пароль" : NO_PASSWORDS}
        </p>
        {revealErr && <p className="pl-[22px] text-[12px] text-vb-loss">Не получилось открыть папку</p>}
      </div>
      <Button
        variant="ghost"
        size="sm"
        className="shrink-0"
        onClick={() => void revealInFolder(res.path).catch(() => setRevealErr(true))}
      >
        <FolderOpen className="h-3.5 w-3.5" aria-hidden />
        Показать в папке
      </Button>
    </div>
  );
}

function Imported({ res, mode }: { res: SettingsImportResult; mode: SettingsImportMode }) {
  const [revealErr, setRevealErr] = useState(false);
  const backup = mode === "replace" ? (res.backup_path ?? null) : null;
  return (
    <div>
      <div className="flex flex-wrap items-start justify-between gap-x-3 gap-y-1">
        <p className="flex min-w-0 flex-[1_1_16rem] items-start gap-2 text-[13px] text-vb-silver">
          <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-vb-emerald" aria-hidden />
          <span>{importDone(res, mode)}</span>
        </p>
        {backup && (
          <Button
            variant="ghost"
            size="sm"
            className="shrink-0"
            onClick={() => void revealInFolder(backup).catch(() => setRevealErr(true))}
          >
            <FolderOpen className="h-3.5 w-3.5" aria-hidden />
            Показать копию
          </Button>
        )}
      </div>
      {backup && (
        <p className="pl-[22px] text-[12px] leading-snug text-vb-silver-faint">
          Прежние настройки сохранены в копию. Чтобы вернуть, загрузите копию с заменой
        </p>
      )}
      {revealErr && <p className="pl-[22px] text-[12px] text-vb-loss">Не получилось открыть папку</p>}
      {res.skipped_apps.length > 0 && (
        <p className="pl-[22px] text-[12px] leading-snug text-vb-silver-faint">
          Приложения из файла, которых нет на этом компьютере, пропущены: {skippedText(res.skipped_apps)}
        </p>
      )}
    </div>
  );
}

/** Вариант загрузки: свой радио-ряд (кружок vb-emerald), стрелки ходят по группе. */
function Choice({
  checked,
  onPick,
  disabled,
  title,
  hint,
  warn,
  refCb,
}: {
  checked: boolean;
  onPick: () => void;
  disabled: boolean;
  title: string;
  hint: ReactNode;
  warn?: boolean;
  refCb: (el: HTMLButtonElement | null) => void;
}) {
  return (
    <button
      ref={refCb}
      type="button"
      role="radio"
      aria-checked={checked}
      tabIndex={checked ? 0 : -1}
      disabled={disabled}
      onClick={onPick}
      className="flex w-full items-start gap-2 rounded-md text-left text-[13px] text-vb-silver outline-none focus-visible:ring-1 focus-visible:ring-vb-emerald/60 disabled:cursor-default disabled:opacity-60"
    >
      <span
        className={cn(
          "mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full border transition-colors",
          checked ? "border-vb-emerald bg-vb-emerald/15" : "border-vb-border-strong",
        )}
        aria-hidden
      >
        {checked && <span className="h-1.5 w-1.5 rounded-full bg-vb-emerald" />}
      </span>
      <span>
        <span className={checked ? "text-vb-fg" : undefined}>{title}</span>
        <span className={cn("block text-[12px] leading-snug transition-colors duration-150", warn ? "text-vb-warn" : "text-vb-silver-faint")}>
          {hint}
        </span>
      </span>
    </button>
  );
}
