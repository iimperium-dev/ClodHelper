import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowLeft, ArrowRight, Check, Globe, Loader2, RotateCw, ShieldAlert, SquareTerminal } from "lucide-react";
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
import type { SitesScope } from "../lib/types";
import { AppIcon } from "../components/AppTile";
import { Button } from "../components/Button";
import { ProgramIcon, useProgramIcons } from "../components/ProgramIcon";
import { Toggle } from "../components/Toggle";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { WizardReport } from "./WizardReport";
import { AV_HINT } from "../lib/winSecurity";
import { cn } from "../lib/cn";
import { isMac } from "../lib/platform";

interface Props {
  install: WizardInstaller;
  picks: Picks;
  onPicks: (p: Picks) => void;
  /** «Назад» и «Другой прокси»: к шагу прокси с прежней строкой. */
  onBack: () => void;
  /** Установка упала: запустить её снова с тем же прокси. */
  onRetryInstall: () => void;
  /** Дальше, на «Готово»: что вышло со строками. */
  onDone: (outcomes: Outcome[]) => void;
}

type RowRun = { s: "queue" | "run" | "ok" | "err"; note?: string };

/** Всё включилось: «Готово» само через этот срок, чтобы галочки успели показаться. */
const ADVANCE_MS = 900;

/** Текст ошибки из программы - без «Error:». */
const human = (e: unknown) => String(e).replace(/^Error:\s*/i, "").trim();

/*
  Шаг 2: что пустить через прокси. Одна строка на то, что есть на компьютере
  (lib/wizardChoices): значок, имя, что произойдёт, переключатель. По
  умолчанию всё выключено - включается только выбранное. «Включить» включает
  выбранное по очереди прямо в строках: окно прав Windows (пароль macOS),
  перезапуск программ, окно прокси в Telegram - здесь. Не вышло - причина в
  строке и «Повторить». Всё вышло - «Готово» само.
  Мост в это время ставится фоном (lib/wizardInstall): включение его ждёт.
  Установка упала - вместо списка причина и «Повторить».
*/
export function StepChoose({ install, picks, onPicks, onBack, onRetryInstall, onDone }: Props) {
  const picksNow = useRef(picks);
  picksNow.current = picks;
  const onPicksNow = useRef(onPicks);
  onPicksNow.current = onPicks;
  const [facts, setFacts] = useState<(Omit<ChoiceFacts, "mac"> & { scope: SitesScope | null }) | null>(null);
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
      // В «Сайтах» уже выбран режим «Только в выбранных» - он и по умолчанию,
      // с теми браузерами, где сайты уже идут через прокси. Выбор человека не перебиваем.
      const list = scopeChoices(scope);
      if (browser?.mode === "selected" && list.length && picksNow.current === NO_PICKS) {
        onPicksNow.current({
          ...picksNow.current,
          browserMode: "selected",
          browsers: list.filter((b) => b.state === "pac").map((b) => b.domain),
        });
      }
    });
    return () => {
      alive = false;
    };
  }, []);
  const choices = useMemo(() => (facts ? buildChoices({ ...facts, mac: isMac }) : null), [facts]);
  const chips = scopeChoices(facts?.scope ?? null);
  const icons = useProgramIcons([...(choices ?? []).map((c) => c.location), ...chips.map((b) => b.exe)]);

  const [rows, setRows] = useState<Record<string, RowRun>>({});
  const setRow = (id: string, r: RowRun) => setRows((all) => ({ ...all, [id]: r }));
  const [phase, setPhase] = useState<"pick" | "enabling" | "skipping" | "finished">("pick");

  const isOn = (id: string) => picks.on.includes(id);
  const browserReady = picks.browserMode === "all" || picks.browsers.length > 0;
  const offer = choices?.filter((c) => c.state === "offer") ?? [];
  const chosen = offer.filter((c) => isOn(c.id) && (c.id !== BROWSER_ID || browserReady));
  const toggle = (id: string, on: boolean) =>
    onPicks({ ...picks, on: on ? [...picks.on.filter((x) => x !== id), id] : picks.on.filter((x) => x !== id) });

  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  /** Включить одну строку. Ответ - итог одной строкой; ошибка - причина. */
  const enableOne = async (c: Choice): Promise<string> => {
    const note = (n: string) => setRow(c.id, { s: "run", note: n });
    switch (c.id) {
      case TERMINAL_ID:
        await setGlobalProxyEnv();
        // VS Code и его терминалы помнят старое окружение, пока не закрыть его целиком.
        return "Новые окна терминала идут через прокси";
      case CLAUDE_ID: {
        note(isMac ? "Введите пароль Mac в окне системы" : "Разрешите в окне Windows");
        const r = await wizardConnectClaude();
        if (!r.ok) throw r.error ?? "Claude Desktop не подключился. Подключить можно в «Приложениях»";
        if (!r.running) return "Откроется через прокси";
        note("Перезапускаю Claude…");
        await appsRelaunch(CLAUDE_ID);
        return "Перезапущен через прокси";
      }
      case BROWSER_ID: {
        const selected = picks.browserMode === "selected";
        if (selected) note(isMac ? "Введите пароль Mac в окне системы" : "Разрешите в окне Windows");
        const p = await wizardBrowserEnable(picks.browserMode, selected ? picks.browsers : undefined);
        if (p.state !== "on") throw p.note ?? "Браузер не подключён. Включить можно в «Сайтах»";
        return selected ? "Пойдут через прокси после перезапуска браузера" : "claude.ai и chatgpt.com идут через прокси";
      }
      case TELEGRAM_ID:
        note("В окне Telegram нажмите «Подключить»");
        await telegramSetup();
        return "Идёт через прокси";
      default:
        await wizardAppOn(c.id);
        if (!c.running) return "Откроется через прокси из Clod Helper";
        note("Перезапускаю…");
        await appsRelaunch(c.id);
        return "Перезапущен через прокси";
    }
  };

  const runOne = async (c: Choice) => {
    setRow(c.id, { s: "run", note: "Включаю…" });
    try {
      const done = await enableOne(c);
      setRow(c.id, { s: "ok", note: done });
      return true;
    } catch (e) {
      setRow(c.id, { s: "err", note: human(e) });
      return false;
    }
  };

  const outcomes = (all: Record<string, RowRun>): Outcome[] =>
    (choices ?? []).flatMap((c): Outcome[] => {
      const r = all[c.id];
      const base = { id: c.id, name: c.name, location: c.location, glyph: c.glyph };
      if (c.state === "on") return [{ ...base, ok: true, note: c.line }];
      if (r?.s === "ok") return [{ ...base, ok: true, note: r.note ?? "" }];
      if (r?.s === "err") return [{ ...base, ok: false, note: r.note ?? "" }];
      return [];
    });
  const rowsNow = useRef(rows);
  rowsNow.current = rows;

  const enable = async () => {
    if (phase !== "pick" || !chosen.length) return;
    const list = chosen;
    setPhase("enabling");
    setRows(Object.fromEntries(list.map((c) => [c.id, { s: "queue" } as RowRun])));
    // Включать можно, когда мост поставлен: Claude Desktop, браузер и Telegram идут через него.
    const ready = await install.wait();
    if (!alive.current) return;
    if (!ready) {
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

  const skip = async () => {
    if (phase !== "pick") return;
    setPhase("skipping");
    const ready = await install.wait();
    if (!alive.current) return;
    if (!ready) return setPhase("pick");
    onDone(outcomes({}));
  };

  const installing = install.state.kind === "run";
  const busy = phase === "enabling" || phase === "skipping";
  const failed = install.state.kind === "err" && !busy ? install.state.error : null;

  if (failed) {
    return (
      <>
        <WizardTitle sub="Причина - ниже. Проверьте прокси или просто повторите.">Настройка не закончилась</WizardTitle>
        <div
          role="alert"
          className="mt-5 rounded-xl border border-vb-loss/35 bg-vb-loss/[0.06] px-4 py-3 text-[13px] leading-relaxed text-vb-loss"
        >
          <p>{failed}</p>
          {/* Антивирус или Smart App Control не дали записать или запустить мост: сразу в «Безопасность Windows». */}
          {!isMac && AV_HINT.test(failed) && (
            <Button
              size="sm"
              variant="secondary"
              className="mt-2"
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

  const retrying = Object.values(rows).some((r) => r.s === "run");
  const nothingToPick = !!choices && offer.length === 0;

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
          aria-label="Что пустить через прокси"
          className="mt-4 mb-4 divide-y divide-vb-border/60 overflow-hidden rounded-xl border border-vb-border bg-vb-surface"
        >
          {choices.map((c) => (
            <ChoiceRow
              key={c.id}
              c={c}
              icon={c.location ? (icons[c.location] ?? undefined) : undefined}
              on={isOn(c.id)}
              run={rows[c.id]}
              locked={busy || phase === "finished"}
              onToggle={(v) => toggle(c.id, v)}
              onRetry={() => void runOne(c)}
              retryLocked={retrying}
            >
              {c.id === BROWSER_ID && c.state === "offer" && isOn(c.id) && !rows[c.id] && phase === "pick" && (
                <BrowserWhere
                  picks={picks}
                  onPicks={onPicks}
                  chips={chips.map((b) => ({ id: b.domain, name: b.name, icon: b.exe ? icons[b.exe] : null }))}
                />
              )}
            </ChoiceRow>
          ))}
        </ul>
      )}

      <WizardFooter
        left={
          <>
            <Button
              variant="ghost"
              size="sm"
              onClick={onBack}
              disabled={installing || busy || phase === "finished"}
              className="-ml-3"
            >
              <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
              Назад
            </Button>
            {installing && (
              <span className="flex items-center gap-1.5 text-[12px] text-vb-silver-faint" role="status">
                <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
                Настраиваю Clod Helper…
              </span>
            )}
          </>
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
            <Button onClick={() => void enable()} disabled={busy || !chosen.length} aria-busy={phase === "enabling"}>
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
      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[22%] bg-vb-surface-2 text-vb-silver">
        <G className="h-4 w-4" aria-hidden />
      </span>
    );
  }
  return <AppIcon name={c.name} icon={icon} size={28} />;
}

function ChoiceRow({
  c,
  icon,
  on,
  run,
  locked,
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
    <li data-choice={c.id} className="flex items-start gap-3 px-4 py-2">
      <span className="mt-0.5">
        <RowIcon c={c} icon={icon} />
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate text-[13px] font-medium leading-5 text-vb-fg">{c.name}</p>
        <p
          id={`${id}-line`}
          aria-live="polite"
          className={cn(
            "text-[12px] leading-[18px]",
            run?.s === "err" ? "text-vb-warn" : c.state === "blocked" ? "text-vb-silver-faint" : "text-vb-silver-dim",
          )}
        >
          {line}
        </p>
        {children}
      </div>
      <div className="flex min-h-[32px] shrink-0 items-center">
        {run?.s === "run" ? (
          <Loader2 className="h-4 w-4 animate-spin text-vb-silver" aria-label="Включаю" />
        ) : done ? (
          <span className="flex items-center gap-1 text-[12px] text-vb-emerald">
            <Check className="h-4 w-4" strokeWidth={2.5} aria-hidden />
            {already ? "Включено" : "Готово"}
          </span>
        ) : run?.s === "err" ? (
          <Button size="sm" variant="secondary" onClick={onRetry} disabled={retryLocked}>
            Повторить
          </Button>
        ) : (
          <Toggle
            label={c.name}
            describedBy={`${id}-line`}
            checked={c.state === "offer" && (on || run?.s === "queue")}
            disabled={c.state !== "offer" || locked}
            onChange={onToggle}
          />
        )}
      </div>
    </li>
  );
}

/** Сайты в браузерах: во всех или только в выбранных (политикой браузера). */
function BrowserWhere({
  picks,
  onPicks,
  chips,
}: {
  picks: Picks;
  onPicks: (p: Picks) => void;
  chips: { id: string; name: string; icon: string | null }[];
}) {
  const selected = picks.browserMode === "selected";
  const mode = (m: Picks["browserMode"]) => onPicks({ ...picks, browserMode: m });
  const flip = (id: string) =>
    onPicks({
      ...picks,
      browsers: picks.browsers.includes(id) ? picks.browsers.filter((x) => x !== id) : [...picks.browsers, id],
    });
  // Выбирать не из чего (macOS без браузеров с политикой и т. п.): только «во всех».
  if (!chips.length) return null;
  return (
    <div className="mt-2">
      <div role="radiogroup" aria-label="Где включить" className="inline-flex rounded-lg border border-vb-border bg-vb-bg p-0.5">
        {(
          [
            ["all", "Во всех браузерах"],
            ["selected", "Только в выбранных"],
          ] as const
        ).map(([m, label]) => (
          <button
            key={m}
            type="button"
            role="radio"
            aria-checked={picks.browserMode === m}
            onClick={() => mode(m)}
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
        <div className="mt-2 flex flex-wrap gap-1.5" role="group" aria-label="Браузеры">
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
          {!picks.browsers.length && (
            <span className="self-center text-[12px] text-vb-silver-faint">Выберите хотя бы один</span>
          )}
        </div>
      )}
    </div>
  );
}
