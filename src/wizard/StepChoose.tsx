import { useEffect, useMemo, useRef, useState } from "react";
import { useReducedMotion } from "framer-motion";
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  Check,
  Globe,
  Loader2,
  RotateCw,
  ShieldAlert,
  SquareTerminal,
} from "lucide-react";
import {
  appsList,
  appsRelaunch,
  appsTraffic,
  claudeProxyStatus,
  globalProxyEnv,
  openWindowsSecurity,
  setGlobalProxyEnv,
  sitesScopeGet,
  telegramSetup,
  telegramStatus,
  wizardAppOn,
  wizardBrowser,
  wizardBrowserEnable,
  wizardConnectClaude,
} from "../lib/api";
import {
  BROWSER_ID,
  CLAUDE_ID,
  NO_PICKS,
  OPEN_FROM_APP,
  TELEGRAM_ID,
  TERMINAL_ID,
  buildChoices,
  scopeChoices,
  type Choice,
  type ChoiceFacts,
  type Outcome,
  type Picks,
} from "../lib/wizardChoices";
import type { WizardInstaller } from "../lib/wizardInstall";
import type { SitesScope, WizardBrowser } from "../lib/types";
import { AppIcon } from "../components/AppTile";
import { Button } from "../components/Button";
import { ProgramIcon, useProgramIcons } from "../components/ProgramIcon";
import { Toggle } from "../components/Toggle";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { WizardReport } from "./WizardReport";
import { useFailureCause } from "./failureCause";
import { AV_HINT } from "../lib/winSecurity";
import { cn } from "../lib/cn";
import { isMac } from "../lib/platform";

interface Props {
  install: WizardInstaller;
  /** Прокси с первого шага: по нему ищем причину, если проверка не прошла. */
  proxyUrl: string;
  picks: Picks;
  onPicks: (p: Picks) => void;
  /** «Назад» и «Другой прокси»: к шагу прокси с прежней строкой. */
  onBack: () => void;
  /** Установка упала: запустить её снова с тем же прокси. */
  onRetryInstall: () => void;
  /** Дальше, на «Готово»: что вышло со строками. */
  onDone: (outcomes: Outcome[]) => void;
}

/** note - одна строка в строке списка, full - полный текст ошибки (подсказка и отчёт). */
type RowRun = { s: "queue" | "run" | "ok" | "err"; note?: string; full?: string };

/** Всё включилось: «Готово» само через этот срок, чтобы галочки успели показаться. */
const ADVANCE_MS = 900;

/** Текст ошибки из программы - без «Error:». */
const human = (e: unknown) => String(e).replace(/^Error:\s*/i, "").trim();

/** Ошибка в строке - одной строкой: полный текст программы бывает в три строки. */
const ROW_ERROR_MAX = 52;
const ROW_ERROR: Record<string, string> = {
  [CLAUDE_ID]: "Claude Desktop не подключился",
  [TERMINAL_ID]: "Переменные прокси не записались",
  [BROWSER_ID]: "Браузер не подключился",
  [TELEGRAM_ID]: "Telegram не подключился",
};
export function shortRowError(id: string, full: string): string {
  if (id === TELEGRAM_ID && /«Подключить»/.test(full)) return "Нажмите «Подключить» в окне Telegram и «Повторить»";
  if (/не дали разрешения|не ввели|Разрешение не дано|отменён/i.test(full)) return "Разрешение не дано";
  if (/уже есть другой прокси/i.test(full)) return "В системе уже есть другой прокси";
  const t = full.replace(/\.$/, "");
  return t.length <= ROW_ERROR_MAX ? t : (ROW_ERROR[id] ?? "Не включилась");
}

/** Первое предложение ошибки - отдельно: оно красное, остальное спокойное. */
function splitFirst(text: string): [string, string] {
  const m = /^(.+?[.!?])\s+(.+)$/s.exec(text);
  return m ? [m[1], m[2]] : [text, ""];
}

type Facts = Omit<ChoiceFacts, "mac"> & { scope: SitesScope | null };

/** Браузеры «только в выбранных» по умолчанию: запомненные до отключения, иначе все найденные. */
function defaultBrowsers(browser: WizardBrowser | null, chips: { domain: string }[]): string[] {
  const all = chips.map((b) => b.domain);
  const saved = (browser?.browsers ?? []).filter((d) => all.includes(d));
  return saved.length ? saved : all;
}

/*
  Шаг 2: что пустить через прокси. Одна строка на то, что есть на компьютере
  (lib/wizardChoices): значок, имя, что произойдёт, переключатель. По
  умолчанию всё выключено - включается только выбранное. «Включить» включает
  выбранное по очереди прямо в строках: окно прав Windows (пароль macOS),
  перезапуск программ, окно прокси в Telegram - здесь. Невыбранные строки
  в это время приглушены, ждущие - «В очереди». Не вышло - причина одной
  строкой и «Повторить». Всё вышло - «Готово» само.
  Мост в это время ставится фоном (lib/wizardInstall): включение его ждёт.
  Установка упала - причина и «Повторить». Проверка через мост не прошла -
  ничего не включаем (иначе Claude и сайты остались бы без связи): причина,
  «Другой прокси» и «Проверить снова».
*/
export function StepChoose({ install, proxyUrl, picks, onPicks, onBack, onRetryInstall, onDone }: Props) {
  const picksNow = useRef(picks);
  picksNow.current = picks;
  const onPicksNow = useRef(onPicks);
  onPicksNow.current = onPicks;
  const [facts, setFacts] = useState<Facts | null>(null);
  useEffect(() => {
    let alive = true;
    void Promise.all([
      appsList().catch(() => null),
      appsTraffic().catch(() => null),
      claudeProxyStatus().catch(() => null),
      globalProxyEnv().catch(() => null),
      wizardBrowser().catch(() => null),
      telegramStatus().catch(() => null),
      sitesScopeGet().catch(() => null),
    ]).then(([apps, traffic, claude, env, browser, telegram, scope]) => {
      if (!alive) return;
      setFacts({ apps, traffic, claude, env, browser, telegram, scope });
      // В «Сайтах» выбран режим «Только в выбранных» - он и по умолчанию,
      // с запомненными браузерами (или со всеми). Выбор человека не перебиваем.
      const list = scopeChoices(scope);
      if (browser?.mode === "selected" && list.length && picksNow.current === NO_PICKS) {
        onPicksNow.current({ ...picksNow.current, browserMode: "selected", browsers: defaultBrowsers(browser, list) });
      }
    });
    return () => {
      alive = false;
    };
  }, []);
  // Мост встал: строку браузера и браузеры спрашиваем заново - система могла
  // измениться (отключённая программа снова включена, мост принимает сайты).
  const installOk = install.state.kind === "ok";
  useEffect(() => {
    if (!installOk) return;
    let alive = true;
    void Promise.all([wizardBrowser().catch(() => null), sitesScopeGet().catch(() => null)]).then(([browser, scope]) => {
      if (alive && browser) setFacts((f) => (f ? { ...f, browser, scope: scope ?? f.scope } : f));
    });
    return () => {
      alive = false;
    };
  }, [installOk]);
  const choices = useMemo(() => (facts ? buildChoices({ ...facts, mac: isMac }) : null), [facts]);
  const chips = scopeChoices(facts?.scope ?? null);
  const icons = useProgramIcons([...(choices ?? []).map((c) => c.location), ...chips.map((b) => b.exe)]);

  const [rows, setRows] = useState<Record<string, RowRun>>({});
  const setRow = (id: string, r: RowRun) => setRows((all) => ({ ...all, [id]: r }));
  const [phase, setPhase] = useState<"pick" | "enabling" | "skipping" | "finished">("pick");

  const isOn = (id: string) => picks.on.includes(id);
  const offer = choices?.filter((c) => c.state === "offer") ?? [];
  const chosen = offer.filter((c) => isOn(c.id));
  // «Только в выбранных», а браузер не выбран: «Включить» ждёт выбора, а не пропускает строку молча.
  const browserIncomplete =
    chosen.some((c) => c.id === BROWSER_ID) && picks.browserMode === "selected" && !picks.browsers.length && chips.length > 0;
  const toggle = (id: string, on: boolean) =>
    onPicks({ ...picks, on: on ? [...picks.on.filter((x) => x !== id), id] : picks.on.filter((x) => x !== id) });

  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  /** Программа открыта сейчас (перечитываем перед включением: её могли открыть или закрыть). */
  const trafficNow = async (id: string, fallback?: boolean) => {
    const t = (await appsTraffic().catch(() => null))?.find((x) => x.id === id);
    if (!t) return { running: !!fallback, through: false };
    return { running: t.running, through: t.running && t.via_bridge > 0 && t.direct === 0 };
  };

  /** Включить одну строку. Ответ - итог одной строкой; ошибка - причина. */
  const enableOne = async (c: Choice): Promise<string> => {
    const note = (n: string) => setRow(c.id, { s: "run", note: n });
    switch (c.id) {
      case TERMINAL_ID:
        await setGlobalProxyEnv();
        // VS Code и его терминалы помнят старое окружение, пока не закрыть его целиком.
        return "Новые окна терминала идут через прокси";
      case CLAUDE_ID: {
        // Подключение Claude Desktop включает и защиту от утечек - говорим честно.
        if (!c.configured) {
          note(`${isMac ? "Введите пароль Mac" : "Разрешите в окне Windows"}. Включится и защита от утечек`);
        }
        const r = await wizardConnectClaude();
        if (!r.ok) throw r.error ?? "Claude Desktop не подключился. Подключить можно в «Приложениях»";
        if (!r.running) return "Откроется через прокси";
        note("Перезапускаю Claude…");
        await appsRelaunch(CLAUDE_ID);
        return "Перезапущен через прокси";
      }
      case BROWSER_ID: {
        const selected = picks.browserMode === "selected" && chips.length > 0;
        if (selected) note(isMac ? "Введите пароль Mac в окне системы" : "Разрешите в окне Windows");
        const p = await wizardBrowserEnable(selected ? "selected" : "all", selected ? picks.browsers : undefined);
        if (p.state !== "on") throw p.note ?? "Браузер не подключён. Включить можно в «Сайтах»";
        return selected ? "Пойдут через прокси после перезапуска браузера" : "claude.ai и chatgpt.com идут через прокси";
      }
      case TELEGRAM_ID:
        note("В окне Telegram нажмите «Подключить»");
        await telegramSetup();
        return "Идёт через прокси";
      default: {
        await wizardAppOn(c.id);
        const now = await trafficNow(c.id, c.running);
        if (!now.running) return OPEN_FROM_APP;
        if (now.through) return "Идёт через прокси";
        note("Перезапускаю…");
        await appsRelaunch(c.id);
        return "Перезапущен через прокси";
      }
    }
  };

  const runOne = async (c: Choice) => {
    setRow(c.id, { s: "run", note: "Включаю…" });
    try {
      const done = await enableOne(c);
      setRow(c.id, { s: "ok", note: done });
      return true;
    } catch (e) {
      const full = human(e);
      setRow(c.id, { s: "err", note: shortRowError(c.id, full), full });
      return false;
    }
  };

  const outcomes = (all: Record<string, RowRun>): Outcome[] =>
    (choices ?? []).flatMap((c): Outcome[] => {
      const r = all[c.id];
      const base = { id: c.id, name: c.name, location: c.location, glyph: c.glyph };
      if (c.state === "on") return [{ ...base, ok: true, note: c.line }];
      if (r?.s === "ok") return [{ ...base, ok: true, note: r.note ?? "" }];
      if (r?.s === "err") return [{ ...base, ok: false, note: r.full ?? r.note ?? "" }];
      return [];
    });
  const rowsNow = useRef(rows);
  rowsNow.current = rows;
  const listRef = useRef<HTMLUListElement | null>(null);

  const enable = async () => {
    if (phase !== "pick" || !chosen.length || browserIncomplete) return;
    const list = chosen;
    const ready0 = install.state.kind === "ok";
    setPhase("enabling");
    // Кнопка станет недоступной: фокус - на список, читалка слышит строки.
    listRef.current?.focus({ preventScroll: true });
    // Мост ещё ставится: первая строка говорит, что ждём, остальные - в очереди.
    setRows(
      Object.fromEntries(
        list.map((c, i) => [c.id, (i === 0 && !ready0 ? { s: "run", note: "Готовлю Clod Helper…" } : { s: "queue" }) as RowRun]),
      ),
    );
    // Включать можно, когда мост поставлен и прокси через него работает:
    // иначе Claude Desktop, браузер и терминал остались бы без связи.
    const ready = await install.wait();
    if (!alive.current) return;
    if (!ready || !ready.test.ok) {
      setRows({});
      setPhase("pick");
      return;
    }
    for (const c of list) {
      if (!alive.current) return;
      await runOne(c);
    }
    if (alive.current) setPhase("finished");
  };

  // Всё включилось (сразу или после «Повторить») - на «Готово» само.
  const allOk = phase === "finished" && Object.values(rows).every((r) => r.s === "ok");
  useEffect(() => {
    if (!allOk) return;
    const t = window.setTimeout(() => onDone(outcomes(rowsNow.current)), ADVANCE_MS);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [allOk]);

  // Не всё вышло: фокус - на первую «Повторить».
  useEffect(() => {
    if (phase !== "finished" || allOk) return;
    listRef.current?.querySelector<HTMLButtonElement>("[data-retry]")?.focus({ preventScroll: true });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [phase]);

  // Строка, что сейчас включается (или первая с ошибкой), - в окне: ниже края
  // её «Включаю…» и указания (окно Telegram) никто бы не увидел.
  const reduce = useReducedMotion();
  const focusRow =
    Object.entries(rows).find(([, r]) => r.s === "run")?.[0] ??
    (phase === "finished" ? Object.entries(rows).find(([, r]) => r.s === "err")?.[0] : undefined);
  useEffect(() => {
    if (!focusRow) return;
    listRef.current
      ?.querySelector(`[data-choice="${focusRow}"]`)
      ?.scrollIntoView({ block: "nearest", behavior: reduce ? "auto" : "smooth" });
  }, [focusRow, reduce]);

  const skip = async () => {
    if (phase !== "pick") return;
    setPhase("skipping");
    const ready = await install.wait();
    if (!alive.current) return;
    if (!ready) return setPhase("pick");
    onDone(outcomes({}));
  };

  // Проверка через мост не прошла: «Проверить снова» - только проверка, без переустановки.
  const [rechecking, setRechecking] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const installing = install.state.kind === "run";
  const busy = phase === "enabling" || phase === "skipping";
  const failed = install.state.kind === "err" && !busy ? install.state.error : null;
  const badTest = install.state.kind === "ok" && !install.state.result.test.ok && !busy ? install.state.result.test : null;
  const cause = useFailureCause(!!badTest, proxyUrl, badTest?.error, attempt);
  const retest = async () => {
    setRechecking(true);
    await install.retest();
    if (!alive.current) return;
    setAttempt((a) => a + 1);
    setRechecking(false);
  };

  if (failed) {
    const [first, rest] = splitFirst(failed);
    return (
      <>
        <WizardTitle sub="Проверьте прокси или повторите">Настройка не закончилась</WizardTitle>
        <div role="alert" className="mt-5 rounded-xl border border-vb-border bg-vb-surface px-4 py-3 text-[13px] leading-relaxed">
          <p className="flex items-start gap-2.5">
            <AlertTriangle className="mt-[3px] h-4 w-4 shrink-0 text-vb-loss" aria-hidden />
            <span>
              <span className="text-vb-loss">{first}</span>
              {rest && <span className="text-vb-silver"> {rest}</span>}
            </span>
          </p>
          {/* Антивирус или Smart App Control не дали записать или запустить мост: сразу в «Безопасность Windows». */}
          {!isMac && AV_HINT.test(failed) && (
            <Button
              size="sm"
              variant="secondary"
              className="mt-2.5 ml-[26px]"
              onClick={() => void openWindowsSecurity().catch(() => {})}
            >
              <ShieldAlert className="h-3.5 w-3.5" aria-hidden />
              Безопасность Windows
            </Button>
          )}
        </div>
        <WizardFooter
          left={
            <>
              <Button variant="ghost" size="sm" onClick={onBack} className="-ml-3">
                <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
                Другой прокси
              </Button>
              <WizardReport text={`Мастер настройки не закончился: ${failed}`} />
            </>
          }
        >
          <Button onClick={onRetryInstall}>
            <RotateCw className="h-4 w-4" aria-hidden />
            Повторить
          </Button>
        </WizardFooter>
      </>
    );
  }

  if (badTest) {
    return (
      <>
        <WizardTitle tone="warn" sub={cause ?? "Ищу причину…"}>
          Прокси не прошёл проверку
        </WizardTitle>
        <p className="mt-4 max-w-[62ch] text-[13px] leading-relaxed text-vb-silver">
          Пока прокси не работает, ничего не включаю: иначе Claude и сайты остались бы без связи.
        </p>
        <WizardFooter
          left={
            <>
              <Button variant="ghost" size="sm" onClick={onBack} disabled={rechecking} className="-ml-3">
                <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
                Другой прокси
              </Button>
              <WizardReport text={`Мастер: проверка через мост не прошла. ${cause ?? badTest.error ?? ""}`.trim()} />
            </>
          }
        >
          <Button variant="ghost" onClick={() => onDone(outcomes({}))} disabled={rechecking}>
            Пропустить
          </Button>
          <Button onClick={() => void retest()} disabled={rechecking} aria-busy={rechecking}>
            {rechecking ? <Loader2 className="h-4 w-4 animate-spin" aria-hidden /> : <RotateCw className="h-4 w-4" aria-hidden />}
            {rechecking ? "Проверяю…" : "Проверить снова"}
          </Button>
        </WizardFooter>
      </>
    );
  }

  const retrying = Object.values(rows).some((r) => r.s === "run");
  const nothingToPick = !!choices && offer.length === 0;
  const errors = (choices ?? []).filter((c) => rows[c.id]?.s === "err");
  const reportText = `Мастер: не включилось: ${errors.map((c) => `${c.name} - ${rows[c.id]?.full ?? rows[c.id]?.note}`).join("; ")}`;
  const browserChips = chips.map((b) => ({ id: b.domain, name: b.name, icon: b.exe ? icons[b.exe] : null }));

  return (
    <>
      <WizardTitle sub="Включится только то, что выберете. Остальное останется как есть.">
        Что пустить через прокси
      </WizardTitle>

      {!choices ? (
        <p className="mt-5 flex items-center gap-2 text-[13px] text-vb-silver-dim" role="status">
          <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />
          Ищу программы на компьютере…
        </p>
      ) : (
        <ul
          ref={listRef}
          tabIndex={-1}
          aria-label="Что пустить через прокси"
          className="mt-4 divide-y divide-vb-border/60 overflow-hidden rounded-xl border border-vb-border bg-vb-surface outline-none"
        >
          {choices.map((c) => (
            <ChoiceRow
              key={c.id}
              c={c}
              icon={c.location ? (icons[c.location] ?? undefined) : undefined}
              on={isOn(c.id)}
              run={rows[c.id]}
              locked={busy || phase === "finished"}
              dim={phase !== "pick" && !rows[c.id] && c.state !== "on"}
              onToggle={(v) => toggle(c.id, v)}
              onRetry={() => void runOne(c)}
              retryLocked={retrying}
            >
              {c.id === BROWSER_ID && c.state === "offer" && isOn(c.id) && !rows[c.id] && phase === "pick" && (
                <BrowserWhere
                  picks={picks}
                  onPicks={onPicks}
                  chips={browserChips}
                  defaults={() => defaultBrowsers(facts?.browser ?? null, chips)}
                />
              )}
            </ChoiceRow>
          ))}
        </ul>
      )}
      {/* Отступ под списком - внутри прокрутки, над подвалом. */}
      <div className="h-2 shrink-0" aria-hidden />

      <WizardFooter
        left={
          phase === "finished" && errors.length ? (
            <WizardReport text={reportText} />
          ) : (
            // Ход установки - в той же строке, что «Назад»: подвал не меняет высоту.
            <div className="flex min-w-0 items-center gap-3">
              <Button
                variant="ghost"
                size="sm"
                onClick={onBack}
                disabled={busy || phase === "finished"}
                className="-ml-3 shrink-0"
              >
                <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
                Назад
              </Button>
              {installing && phase === "pick" && (
                <span className="flex min-w-0 items-center gap-1.5 text-[12px] text-vb-silver-faint" role="status">
                  <Loader2 className="h-3 w-3 shrink-0 animate-spin" aria-hidden />
                  <span className="truncate">Настраиваю Clod Helper…</span>
                </span>
              )}
            </div>
          )
        }
      >
        {phase === "finished" ? (
          allOk ? (
            <Button disabled>
              <Check className="h-4 w-4" aria-hidden />
              Готово
            </Button>
          ) : (
            <Button onClick={() => onDone(outcomes(rows))} disabled={retrying}>
              Дальше
              <ArrowRight className="h-4 w-4" aria-hidden />
            </Button>
          )
        ) : nothingToPick ? (
          <Button onClick={() => void skip()} disabled={busy} aria-busy={phase === "skipping"}>
            {phase === "skipping" && <Loader2 className="h-4 w-4 animate-spin" aria-hidden />}
            Дальше
            {phase !== "skipping" && <ArrowRight className="h-4 w-4" aria-hidden />}
          </Button>
        ) : (
          <>
            {phase !== "enabling" && (
              <Button variant="ghost" onClick={() => void skip()} disabled={busy || !choices} aria-busy={phase === "skipping"}>
                {phase === "skipping" && <Loader2 className="h-4 w-4 animate-spin" aria-hidden />}
                Пропустить
              </Button>
            )}
            <Button
              onClick={() => void enable()}
              disabled={busy || !chosen.length || browserIncomplete}
              aria-busy={phase === "enabling"}
            >
              {phase === "enabling" ? (
                <>
                  <Loader2 className="h-4 w-4 animate-spin" aria-hidden />
                  Включаю…
                </>
              ) : chosen.length ? (
                <>
                  Включить
                  <span className="tnum rounded-md bg-black/15 px-1.5 text-[12px] leading-5">{chosen.length}</span>
                </>
              ) : (
                "Включить"
              )}
            </Button>
          </>
        )}
      </WizardFooter>
    </>
  );
}

/** Значок строки: настоящая иконка программы или знак для терминала и браузера. */
function RowIcon({ c, icon }: { c: Choice; icon?: string }) {
  if (c.glyph) {
    const G = c.glyph === "terminal" ? SquareTerminal : Globe;
    return (
      <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-[22%] bg-vb-surface-2 text-vb-silver">
        <G className="h-3.5 w-3.5" aria-hidden />
      </span>
    );
  }
  return <AppIcon name={c.name} icon={icon} size={24} />;
}

function ChoiceRow({
  c,
  icon,
  on,
  run,
  locked,
  dim,
  retryLocked,
  onToggle,
  onRetry,
  children,
}: {
  c: Choice;
  icon?: string;
  on: boolean;
  run?: RowRun;
  locked: boolean;
  /** Строку не выбрали, а выбранное уже включается: приглушена. */
  dim: boolean;
  retryLocked: boolean;
  onToggle: (on: boolean) => void;
  onRetry: () => void;
  children?: React.ReactNode;
}) {
  const id = `choice-${c.id}`;
  const already = c.state === "on";
  const done = already || run?.s === "ok";
  const line = run?.s === "run" || run?.s === "ok" || run?.s === "err" ? (run.note ?? c.line) : c.line;
  return (
    <li
      data-choice={c.id}
      // Прокрутка к строке оставляет место под подвалом.
      className={cn(
        "flex scroll-mt-4 scroll-mb-28 items-start gap-3 px-4 py-[5px] transition-opacity duration-200",
        dim && "opacity-40",
      )}
    >
      <span className="mt-[5px]">
        <RowIcon c={c} icon={icon} />
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate text-[13px] font-medium leading-[18px] text-vb-fg">{c.name}</p>
        <p
          id={`${id}-line`}
          aria-live="polite"
          title={run?.s === "err" ? run.full : undefined}
          className={cn(
            "truncate text-[12px] leading-4",
            run?.s === "err" ? "text-vb-warn" : c.state === "blocked" ? "text-vb-silver-faint" : "text-vb-silver-dim",
          )}
        >
          {line}
        </p>
        {children}
      </div>
      <div className="flex min-h-[34px] shrink-0 items-center">
        {run?.s === "run" ? (
          <Loader2 role="img" className="h-4 w-4 animate-spin text-vb-silver" aria-label="Включаю" />
        ) : done ? (
          <span className="flex items-center gap-1 text-[12px] text-vb-emerald">
            <Check className="h-4 w-4" strokeWidth={2.5} aria-hidden />
            {already ? "Включено" : "Готово"}
          </span>
        ) : run?.s === "err" ? (
          <Button size="sm" variant="secondary" data-retry onClick={onRetry} disabled={retryLocked}>
            Повторить
          </Button>
        ) : run?.s === "queue" ? (
          <span className="text-[12px] text-vb-silver-faint">В очереди</span>
        ) : (
          <Toggle
            label={c.name}
            describedBy={`${id}-line`}
            checked={c.state === "offer" && on}
            disabled={c.state !== "offer" || locked}
            onChange={onToggle}
          />
        )}
      </div>
    </li>
  );
}

const WHERE = [
  ["all", "Во всех браузерах"],
  ["selected", "Только в выбранных"],
] as const;

/** Сайты в браузерах: во всех или только в выбранных (политикой браузера). */
function BrowserWhere({
  picks,
  onPicks,
  chips,
  defaults,
}: {
  picks: Picks;
  onPicks: (p: Picks) => void;
  chips: { id: string; name: string; icon: string | null }[];
  /** Какие браузеры отметить, когда выбрали «Только в выбранных», а отмеченных нет. */
  defaults: () => string[];
}) {
  const selected = picks.browserMode === "selected";
  const radios = useRef<(HTMLButtonElement | null)[]>([]);
  // Сразу отмечаем браузеры: число на «Включить» совпадает с переключателями.
  const mode = (m: Picks["browserMode"]) =>
    onPicks({ ...picks, browserMode: m, browsers: m === "selected" && !picks.browsers.length ? defaults() : picks.browsers });
  const flip = (id: string) =>
    onPicks({
      ...picks,
      browsers: picks.browsers.includes(id) ? picks.browsers.filter((x) => x !== id) : [...picks.browsers, id],
    });
  // Стрелки двигают выбор, Tab - одна остановка на группу (как у радиокнопок).
  const onKey = (e: React.KeyboardEvent, i: number) => {
    const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const next = (i + step + WHERE.length) % WHERE.length;
    mode(WHERE[next][0]);
    radios.current[next]?.focus();
  };
  // Выбирать не из чего (macOS без браузеров с политикой и т. п.): только «во всех».
  if (!chips.length) return null;
  return (
    <div className="mt-1.5 mb-1">
      <div role="radiogroup" aria-label="Где включить" className="inline-flex rounded-lg border border-vb-border bg-vb-bg p-0.5">
        {WHERE.map(([m, label], i) => (
          <button
            key={m}
            ref={(el) => {
              radios.current[i] = el;
            }}
            type="button"
            role="radio"
            aria-checked={picks.browserMode === m}
            tabIndex={picks.browserMode === m ? 0 : -1}
            onClick={() => mode(m)}
            onKeyDown={(e) => onKey(e, i)}
            className={cn(
              "rounded-md px-2.5 py-1 text-[12px] transition-colors duration-150",
              picks.browserMode === m ? "bg-vb-surface-2 text-vb-fg" : "text-vb-silver-dim hover:text-vb-silver",
            )}
          >
            {label}
          </button>
        ))}
      </div>
      {selected && (
        <div className="mt-1.5 flex flex-wrap gap-1.5" role="group" aria-label="Браузеры">
          {chips.map((b) => {
            const on = picks.browsers.includes(b.id);
            return (
              <button
                key={b.id}
                type="button"
                aria-pressed={on}
                onClick={() => flip(b.id)}
                className={cn(
                  "flex items-center gap-1.5 rounded-lg border px-2 py-1 text-[12px] transition-colors duration-150",
                  on
                    ? "border-vb-emerald/50 bg-vb-emerald/[0.08] text-vb-fg"
                    : "border-vb-border text-vb-silver-dim hover:border-vb-border-strong hover:text-vb-silver",
                )}
              >
                <ProgramIcon name={b.name} icon={b.icon} size={14} />
                {b.name}
              </button>
            );
          })}
          {!picks.browsers.length && <span className="self-center text-[12px] text-vb-warn">Выберите хотя бы один</span>}
        </div>
      )}
    </div>
  );
}
