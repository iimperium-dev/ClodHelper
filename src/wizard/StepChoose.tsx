import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { AlertTriangle, ArrowRight, Globe, RotateCw, ShieldAlert, SquareTerminal } from "lucide-react";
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
import { ProgramIcon, useProgramIcons } from "../components/ProgramIcon";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { WizardReport } from "./WizardReport";
import { useFailureCause } from "./failureCause";
import { BackLink, DrawCheck, Spinner, WizButton, WizSwitch, blockDelay, keepDash, mainThread, rise } from "./ui";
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
  (lib/wizardChoices): значок, имя, что произойдёт, переключатель. Строки
  лежат прямо на фоне, между ними тонкие черты. По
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

  /*
    «Повторить» нажата с клавиатуры: кнопка уступает место кольцу, фокус -
    на список (а не на body). Строка закончила - снова на её «Повторить»
    (или на первую оставшуюся), если человек сам никуда не ушёл.
  */
  const refocus = useRef<string | null>(null);
  const retry = (c: Choice) => {
    const btn = listRef.current?.querySelector(`[data-choice="${c.id}"] [data-retry]`);
    if (btn && btn === document.activeElement) {
      refocus.current = c.id;
      listRef.current?.focus({ preventScroll: true });
    }
    void runOne(c);
  };
  useEffect(() => {
    const id = refocus.current;
    const r = id ? rows[id] : undefined;
    if (!id || !r || r.s === "run" || r.s === "queue") return;
    refocus.current = null;
    const list = listRef.current;
    if (!list || document.activeElement !== list) return;
    (
      list.querySelector<HTMLButtonElement>(`[data-choice="${id}"] [data-retry]`) ??
      list.querySelector<HTMLButtonElement>("[data-retry]")
    )?.focus({ preventScroll: true });
  }, [rows]);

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
    if (rechecking) return;
    setRechecking(true);
    await install.retest();
    if (!alive.current) return;
    setAttempt((a) => a + 1);
    setRechecking(false);
  };

  if (failed) {
    const [first0, rest] = splitFirst(failed);
    // Первое предложение - заголовок причины: без точки в конце, как у других причин.
    const first = first0.replace(/\.$/, "");
    const report = <WizardReport text={`Мастер настройки не закончился: ${failed}`} />;
    return (
      <>
        <WizardTitle sub="Проверьте прокси или повторите">Настройка не закончилась</WizardTitle>
        <div
          role="alert"
          {...rise(blockDelay(0))}
          className="wz-in mt-[22px] rounded-[12px] border border-vb-border bg-vb-surface/60 px-4 py-3.5"
        >
          <p className="flex items-start gap-2 text-[13.5px] leading-[20px]">
            <AlertTriangle className="mt-[2.5px] h-[15px] w-[15px] shrink-0 text-vb-warn" strokeWidth={2} aria-hidden />
            <span>
              <span className="font-medium text-vb-fg">{first}</span>
              {/* «Сообщить о проблеме» - тихой ссылкой сразу за причиной. */}
              <span className="mt-1 block text-[12.5px] leading-[1.5] text-vb-silver-dim [text-wrap:pretty]">
                {rest} {report}
              </span>
            </span>
          </p>
          {/* Антивирус или Smart App Control не дали записать или запустить мост: сразу в «Безопасность Windows». */}
          {!isMac && AV_HINT.test(failed) && (
            <WizButton
              size="sm"
              variant="secondary"
              className="mt-3 ml-[23px]"
              onClick={() => void openWindowsSecurity().catch(() => {})}
            >
              <ShieldAlert className="h-3.5 w-3.5" aria-hidden />
              Безопасность Windows
            </WizButton>
          )}
        </div>
        <WizardFooter left={<BackLink onClick={onBack}>Другой прокси</BackLink>}>
          <WizButton onClick={onRetryInstall}>
            <RotateCw className="h-4 w-4" aria-hidden />
            Повторить
          </WizButton>
        </WizardFooter>
      </>
    );
  }

  if (badTest) {
    return (
      <>
        <WizardTitle
          tone="warn"
          sub={
            cause ? (
              <>
                {/* «Сообщить о проблеме» - тихой ссылкой сразу за причиной. */}
                {cause} <WizardReport text={`Мастер: проверка через мост не прошла. ${cause}`} />
              </>
            ) : (
              "Ищу причину…"
            )
          }
        >
          Прокси не прошёл проверку
        </WizardTitle>
        {/* Та же ширина и интерлиньяж, что у причины выше: у двух абзацев один правый край. */}
        <p {...rise(blockDelay(0))} className="wz-in mt-[22px] max-w-[62ch] text-[13px] leading-[1.5] text-vb-silver-dim [text-wrap:pretty]">
          Пока прокси не работает, ничего не включаю: иначе Claude и сайты остались бы без связи.
        </p>
        <WizardFooter
          left={
            <BackLink onClick={onBack} disabled={rechecking}>
              Другой прокси
            </BackLink>
          }
        >
          <WizButton variant="ghost" onClick={() => onDone(outcomes({}))} disabled={rechecking}>
            Пропустить
          </WizButton>
          {/* soft, а не disabled: фокус остаётся на кнопке, пока идёт проверка. */}
          <WizButton onClick={() => void retest()} soft={rechecking} aria-busy={rechecking}>
            {rechecking ? <Spinner size={15} /> : <RotateCw className="h-4 w-4" aria-hidden />}
            {rechecking ? "Проверяю…" : "Проверить снова"}
          </WizButton>
        </WizardFooter>
      </>
    );
  }

  const retrying = Object.values(rows).some((r) => r.s === "run");
  const nothingToPick = !!choices && offer.length === 0;
  const errors = (choices ?? []).filter((c) => rows[c.id]?.s === "err");
  const reportText = `Мастер: не включилось: ${errors.map((c) => `${c.name} - ${rows[c.id]?.full ?? rows[c.id]?.note}`).join("; ")}`;
  const browserChips = chips.map((b) => ({ id: b.domain, name: b.name, icon: b.exe ? icons[b.exe] : null }));
  // Ход включения в подвале: «1 из 3» - какая по счёту строка сейчас.
  const runList = Object.values(rows);
  const settledCount = runList.filter((r) => r.s === "ok" || r.s === "err").length;
  const progress = runList.length ? Math.min(runList.length, settledCount + (retrying ? 1 : 0)) || 1 : 0;

  return (
    <>
      <WizardTitle sub="Включится только то, что выберете. Остальное останется как есть.">
        Что пустить через прокси
      </WizardTitle>

      {!choices ? (
        <p {...rise(blockDelay(0))} className="wz-in mt-5 flex h-[44px] items-center gap-2.5 text-[13px] text-vb-silver-dim" role="status">
          <Spinner size={14} />
          Ищу программы на компьютере…
        </p>
      ) : (
        <ul
          ref={listRef}
          tabIndex={-1}
          aria-label="Что пустить через прокси"
          className="mt-5 border-t border-vb-border/62 outline-none"
        >
          {choices.map((c, i) => (
            <ChoiceRow
              key={c.id}
              i={i}
              c={c}
              icon={c.location ? (icons[c.location] ?? undefined) : undefined}
              on={isOn(c.id)}
              run={rows[c.id]}
              locked={busy || phase === "finished"}
              dim={phase !== "pick" && !rows[c.id] && c.state !== "on"}
              onToggle={(v) => toggle(c.id, v)}
              onRetry={() => retry(c)}
              retryLocked={retrying}
            >
              <AnimatePresence initial={false}>
                {c.id === BROWSER_ID && c.state === "offer" && isOn(c.id) && !rows[c.id] && phase === "pick" && chips.length > 0 && (
                  <Unfold key="where">
                    <BrowserWhere
                      picks={picks}
                      onPicks={onPicks}
                      chips={browserChips}
                      defaults={() => defaultBrowsers(facts?.browser ?? null, chips)}
                    />
                  </Unfold>
                )}
              </AnimatePresence>
            </ChoiceRow>
          ))}
        </ul>
      )}
      <WizardFooter
        left={
          phase === "finished" && errors.length ? (
            <WizardReport text={reportText} />
          ) : phase === "enabling" || phase === "finished" ? (
            // Вместо «Назад» - ход включения: назад во время включения не ходят.
            <span className="wz-fade tnum text-[12.5px] text-vb-silver-faint">
              {progress} из {runList.length}
            </span>
          ) : (
            // Ход установки - в той же строке, что «Назад»: подвал не меняет высоту.
            <div className="flex min-w-0 items-center gap-3">
              <BackLink onClick={onBack} disabled={busy}>
                Назад
              </BackLink>
              {installing && phase === "pick" && (
                <span className="wz-fade flex min-w-0 items-center gap-2 text-[12px] text-vb-silver-faint" role="status">
                  <Spinner size={12} />
                  <span className="truncate">Настраиваю Clod Helper…</span>
                </span>
              )}
            </div>
          )
        }
      >
        {phase === "finished" ? (
          allOk ? (
            <WizButton disabled>
              <DrawCheck size={15} />
              Готово
            </WizButton>
          ) : (
            <WizButton onClick={() => onDone(outcomes(rows))} disabled={retrying}>
              Дальше
              <ArrowRight className="h-4 w-4" aria-hidden />
            </WizButton>
          )
        ) : nothingToPick ? (
          <WizButton onClick={() => void skip()} disabled={busy} aria-busy={phase === "skipping"}>
            {phase === "skipping" && <Spinner size={15} />}
            Дальше
            {phase !== "skipping" && <ArrowRight className="h-4 w-4" aria-hidden />}
          </WizButton>
        ) : (
          <>
            {phase !== "enabling" && (
              <WizButton variant="ghost" onClick={() => void skip()} disabled={busy || !choices} aria-busy={phase === "skipping"}>
                {phase === "skipping" && <Spinner size={15} />}
                Пропустить
              </WizButton>
            )}
            <WizButton
              onClick={() => void enable()}
              disabled={busy || !chosen.length || browserIncomplete}
              aria-busy={phase === "enabling"}
            >
              {phase === "enabling" ? (
                <>
                  <Spinner size={15} />
                  Включаю…
                </>
              ) : (
                <span className="flex items-center">
                  Включить
                  <CountSlot n={chosen.length} />
                </span>
              )}
            </WizButton>
          </>
        )}
      </WizardFooter>
    </>
  );
}

const EXPO = [0.16, 1, 0.3, 1] as const;
const QUINT = [0.22, 1, 0.36, 1] as const;

/*
  Место счётчика в «Включить»: выбрали первое - кнопка плавно раздаётся
  вширь (220 мс), «Пропустить» рядом отъезжает, а не прыгает. Ничего не
  выбрано - места нет, читалка слышит просто «Включить».
*/
function CountSlot({ n }: { n: number }) {
  const reduce = useReducedMotion();
  // Пока место схлопывается, в нём остаётся прежнее число, а не ноль.
  const last = useRef(n || 1);
  if (n) last.current = n;
  return (
    <motion.span
      aria-hidden={n ? undefined : true}
      className="flex overflow-hidden"
      initial={false}
      animate={{ width: n ? "auto" : 0, opacity: n ? 1 : 0 }}
      transition={reduce ? { duration: 0 } : { width: { duration: 0.22, ease: EXPO }, opacity: { duration: 0.16, ease: QUINT } }}
      onUpdate={mainThread}
    >
      <span className="flex pl-2">
        <Count n={last.current} />
      </span>
    </motion.span>
  );
}

/*
  Счётчик в «Включить N»: квадрат 20 px, цифра катится вверх, когда выбрали
  больше, и вниз, когда меньше. Читалка слышит только число. «Уменьшить
  движение» - число меняется сразу.
*/
function Count({ n }: { n: number }) {
  const reduce = useReducedMotion();
  const prev = useRef(n);
  const dir = n >= prev.current ? 1 : -1;
  useEffect(() => {
    prev.current = n;
  }, [n]);
  return (
    <>
      <span className="sr-only">{n}</span>
      <span
        aria-hidden
        className="tnum relative grid h-5 min-w-5 place-items-center overflow-hidden rounded-[5px] bg-[oklch(17%_0.03_158/0.16)] px-1 text-[12px] leading-none"
      >
        <AnimatePresence initial={false} mode="popLayout" custom={dir}>
          <motion.span
            key={n}
            custom={dir}
            variants={{
              in: (d: number) => ({ opacity: 0, y: 6 * d }),
              on: { opacity: 1, y: 0 },
              out: (d: number) => ({ opacity: 0, y: -6 * d }),
            }}
            initial={reduce ? false : "in"}
            animate="on"
            exit={reduce ? { opacity: 0, transition: { duration: 0 } } : "out"}
            transition={{ duration: 0.22, ease: EXPO }}
            className="block"
          >
            {n}
          </motion.span>
        </AnimatePresence>
      </span>
    </>
  );
}

/** Варианты под строкой раскрываются по высоте, при «Уменьшить движение» - сразу, без затухания. */
function Unfold({ children }: { children: ReactNode }) {
  const reduce = useReducedMotion();
  return (
    <motion.div
      initial={reduce ? false : { height: 0, opacity: 0 }}
      animate={{ height: "auto", opacity: 1 }}
      exit={reduce ? { opacity: 0, transition: { duration: 0 } } : { height: 0, opacity: 0, transition: { duration: 0.2, ease: QUINT } }}
      transition={{ height: { duration: 0.32, ease: EXPO }, opacity: { duration: 0.22, ease: QUINT } }}
      onUpdate={mainThread}
      className="overflow-hidden"
    >
      {children}
    </motion.div>
  );
}

/** Значок строки: настоящая иконка программы или знак для терминала и браузера. */
function RowIcon({ c, icon }: { c: Choice; icon?: string }) {
  if (c.glyph) {
    const G = c.glyph === "terminal" ? SquareTerminal : Globe;
    return (
      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[22%] bg-vb-surface-2 text-vb-silver shadow-[inset_0_0_0_1px_var(--color-vb-border)]">
        <G className="h-[15px] w-[15px]" aria-hidden />
      </span>
    );
  }
  return <AppIcon name={c.name} icon={icon} size={28} />;
}

/*
  Строка выбора: значок, имя, что произойдёт, справа переключатель. Пока
  включается - справа кольцо, под строкой бежит тонкая линия, указание
  (окно Windows, окно Telegram) - живым текстом. Готово - галочка, линия
  остаётся тонкой изумрудной. Не вышло - причина цвета warn и «Повторить».
*/
function ChoiceRow({
  i,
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
  i: number;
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
  children?: ReactNode;
}) {
  const reduce = useReducedMotion();
  const id = `choice-${c.id}`;
  const already = c.state === "on";
  const done = already || run?.s === "ok";
  const live = run?.s === "run" || run?.s === "ok" || run?.s === "err";
  const line = live ? (run.note ?? c.line) : c.line;
  const lit = done || run?.s === "run" || (c.state === "offer" && on);
  const edge = run?.s === "run" ? "run" : done ? "ok" : run?.s === "queue" ? "queue" : run?.s === "err" ? "err" : already ? "on" : "toggle";
  return (
    <li
      data-choice={c.id}
      {...rise(blockDelay(i))}
      // Прокрутка к строке оставляет место под подвалом.
      // Сетка, а не flex: переключатель стоит в DOM раньше вариантов под строкой
      // («Где включить») - Tab идёт от переключателя к ним, а не мимо.
      className={cn(
        "wz-in relative grid min-h-[44px] scroll-mt-4 scroll-mb-28 grid-cols-[auto_minmax(0,1fr)_auto] items-start gap-x-3 border-b border-vb-border/62 py-1",
        "transition-opacity duration-[220ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
        dim && "opacity-[0.36]",
      )}
    >
      <span className="mt-[3px]">
        <RowIcon c={c} icon={icon} />
      </span>
      <div className="min-w-0 flex-1">
        <p
          className={cn(
            "truncate text-[14px] font-medium leading-[18px] transition-colors duration-[160ms]",
            lit ? "text-vb-fg" : "text-vb-silver",
          )}
        >
          {c.name}
        </p>
        <p
          id={`${id}-line`}
          aria-live="polite"
          title={run?.s === "err" ? run.full : undefined}
          className={cn(
            "text-[12.5px] leading-4",
            run?.s === "err" || run?.s === "run" ? "line-clamp-2" : "truncate",
            run?.s === "err"
              ? "text-vb-warn"
              : run?.s === "run"
                ? "text-vb-silver"
                : c.state === "blocked"
                  ? "text-vb-silver-faint"
                  : "text-vb-silver-dim",
          )}
        >
          {keepDash(line)}
        </p>
      </div>
      <div className="flex min-h-[34px] shrink-0 items-center justify-end">
        {edge === "toggle" ? (
          <WizSwitch
            label={c.name}
            describedBy={`${id}-line`}
            checked={c.state === "offer" && on}
            disabled={c.state !== "offer" || locked}
            onChange={onToggle}
          />
        ) : (
          <motion.span
            key={edge}
            initial={reduce ? false : { opacity: 0, scale: 0.96 }}
            animate={{ opacity: 1, scale: 1 }}
            transition={{ duration: 0.18, ease: QUINT }}
            className="flex items-center"
          >
            {edge === "run" ? (
              <Spinner size={15} label="Включаю" />
            ) : edge === "ok" || edge === "on" ? (
              <span className="flex items-center gap-1.5 text-[12.5px] text-vb-emerald">
                <DrawCheck size={15} />
                {already ? "Включено" : "Готово"}
              </span>
            ) : edge === "err" ? (
              <WizButton size="sm" variant="secondary" data-retry onClick={onRetry} disabled={retryLocked}>
                Повторить
              </WizButton>
            ) : (
              <span className="text-[12.5px] text-vb-silver-faint">В очереди</span>
            )}
          </motion.span>
        )}
      </div>
      {/* Варианты под строкой - под колонкой текста. */}
      <div className="col-start-2 min-w-0">{children}</div>
      {/* Нижняя черта строки - индикатор: бежит, пока включается; изумрудная, когда готово. */}
      {run?.s === "run" && (
        <span aria-hidden className="pointer-events-none absolute inset-x-0 -bottom-px h-px overflow-hidden">
          <span className="wz-sweep block h-full w-[30%] bg-vb-emerald" />
        </span>
      )}
      {run?.s === "ok" && (
        <span aria-hidden className="wz-line-in pointer-events-none absolute inset-x-0 -bottom-px h-px bg-vb-emerald/28" />
      )}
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
  const reduce = useReducedMotion();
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
    <div className="pt-2 pb-1.5">
      <div
        role="radiogroup"
        aria-label="Где включить"
        className="relative inline-flex h-7 rounded-[8px] bg-vb-surface p-0.5 shadow-[inset_0_0_0_1px_var(--color-vb-border)]"
      >
        {WHERE.map(([m, label], i) => {
          const on = picks.browserMode === m;
          return (
            <button
              key={m}
              ref={(el) => {
                radios.current[i] = el;
              }}
              type="button"
              role="radio"
              aria-checked={on}
              tabIndex={on ? 0 : -1}
              onClick={() => mode(m)}
              onKeyDown={(e) => onKey(e, i)}
              className={cn(
                "relative rounded-[6px] px-2.5 text-[12px] transition-colors duration-[160ms]",
                on ? "text-vb-fg" : "text-vb-silver-dim hover:text-vb-silver",
              )}
            >
              {on && (
                // «Уменьшить движение»: подложка не едет, а сразу на месте.
                <motion.span
                  layoutId={reduce ? undefined : "wizard-browser-where"}
                  aria-hidden
                  transition={{ type: "spring", bounce: 0, duration: 0.36 }}
                  className="absolute inset-0 rounded-[6px] bg-vb-surface-2 shadow-[inset_0_0_0_1px_var(--color-vb-border-strong)]"
                />
              )}
              <span className="relative">{label}</span>
            </button>
          );
        })}
      </div>
      <AnimatePresence initial={false}>
        {selected && (
          <Unfold key="browsers">
            <div className="flex flex-wrap items-center gap-1.5 pt-2" role="group" aria-label="Браузеры">
              {chips.map((b) => {
                const on = picks.browsers.includes(b.id);
                return (
                  <button
                    key={b.id}
                    type="button"
                    aria-pressed={on}
                    onClick={() => flip(b.id)}
                    className={cn(
                      "flex h-[26px] items-center gap-1.5 rounded-[7px] border px-2 text-[12px] transition-[color,background-color,border-color,transform] duration-[160ms] active:scale-[0.97]",
                      on
                        ? "border-vb-emerald/45 bg-vb-emerald/[0.08] text-vb-fg"
                        : "border-vb-border text-vb-silver-dim hover:border-vb-border-strong hover:text-vb-silver",
                    )}
                  >
                    <ProgramIcon name={b.name} icon={b.icon} size={14} />
                    {b.name}
                  </button>
                );
              })}
              {!picks.browsers.length && <span className="ml-1 text-[12px] text-vb-warn">Выберите хотя бы один</span>}
            </div>
          </Unfold>
        )}
      </AnimatePresence>
    </div>
  );
}
