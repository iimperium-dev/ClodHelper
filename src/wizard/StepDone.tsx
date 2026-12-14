import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "framer-motion";
import {
  AlertTriangle,
  AppWindow,
  ArrowLeft,
  ArrowRight,
  Check,
  Globe,
  Loader2,
  Monitor,
  Power,
  RotateCw,
  SquareTerminal,
} from "lucide-react";
import {
  appsLaunch,
  appsRelaunch,
  checkProxy,
  claudeReach,
  proxiesPing,
  shimTest,
  wizardBrowser,
  wizardBrowserEnable,
} from "../lib/api";
import { isRestartOffer } from "../lib/launch";
import { causeOf } from "../lib/proxyCause";
import { hostPort, loadGeoCache, saveGeoCache } from "../lib/proxyGeo";
import { poolOnly, proxyStatesOf } from "../lib/status";
import { Button } from "../components/Button";
import { CountryFlag } from "../components/CountryFlag";
import { PrivacySwitches } from "../components/PrivacySwitches";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { TrayLegend, TrayPicture, TrayPinControl, useTrayPin } from "./TrayHint";
import { WizardReport } from "./WizardReport";
import type {
  AppView,
  PrivacyKey,
  ProxyCheckResult,
  ReachResult,
  ShimTestResult,
  WizardBrowser,
  WizardClaude,
  WizardInstallResult,
} from "../lib/types";
import { cn } from "../lib/cn";
import { isMac, osName } from "../lib/platform";

interface Props {
  result: WizardInstallResult;
  /** Прокси из первого шага: по нему ищем причину провала и страну выхода. */
  proxyUrl?: string | null;
  /** Автообновление, отчёты и статистика: по умолчанию включены, человек может снять. */
  privacy: Record<PrivacyKey, boolean>;
  onPrivacy: (key: PrivacyKey, on: boolean) => void;
  /** Закончить мастер; to - на какую страницу открыть программу (по умолчанию «Обзор»). */
  onFinish: (to?: AppView) => void;
  /** «Другой прокси»: назад к первому шагу. */
  onBack?: () => void;
}

/** Причина не нашлась: что проверить и что сделать (как в «Проверке по шагам»). */
const GENERIC_CAUSE =
  "Прокси выключен, сменил адрес или закончилась оплата. Проверьте у продавца или нажмите «Другой прокси».";

/*
  Шаг 3: честный итог. Маршрут «компьютер → мост → внешний IP → Claude» -
  из РЕАЛЬНОЙ проверки через мост, а не из выбранных галочек. Проверка не
  прошла - причина из проверки прокси (proxies_ping) и кнопки «Другой
  прокси», «Проверить снова», «Сообщить о проблеме». Прошла - флаг страны
  выхода и открывается ли сайт Claude (claude_reach).
  Здесь же - три переключателя (автообновление, отчёты, статистика), все включены.
*/
export function StepDone({ result, proxyUrl, privacy, onPrivacy, onFinish, onBack }: Props) {
  const [test, setTest] = useState<ShimTestResult>(result.test);
  const [rechecking, setRechecking] = useState(false);
  // Каждая проверка заново ищет причину и заново спрашивает сайт Claude.
  const [attempt, setAttempt] = useState(0);
  const ok = test.ok;
  const cause = useFailureCause(!ok, proxyUrl ?? null, test.error, attempt);
  const reach = useClaudeReach(ok, attempt);
  const geo = useExitGeo(ok ? (proxyUrl ?? null) : null);
  // Мост работает, а сайт Claude через прокси не открывается: в России -
  // понятная причина, иначе - ответ проверки.
  const reachBad = ok && reach !== null && reach !== "unknown" && !reach.ok;
  const reachText = reachBad
    ? geo?.country_code?.toUpperCase() === "RU"
      ? causeOf({ url: proxyUrl ?? "", host: "", state: "ok" }, { inRussia: true, canAddSpare: false }).text
      : (reach.error ?? "Сайт Claude через прокси не открывается.")
    : null;
  // Мост работает, но Claude Desktop не подключился: «всё работает» было бы неправдой.
  const claudeErr = ok && result.claude === "err";
  const reduce = useReducedMotion();
  const tray = useTrayPin();
  const finishRef = useRef<HTMLButtonElement | null>(null);

  const recheck = async () => {
    setRechecking(true);
    const r = await shimTest().catch((e) => ({ ok: false, error: String(e) }) as ShimTestResult);
    setTest(r);
    setAttempt((a) => a + 1);
    setRechecking(false);
  };

  const failText = !ok ? (cause ?? "Ищу причину…") : reachText;
  const needOther = !ok || reachBad;
  // В отчёт - причина, а пока её ищем - ответ самой проверки.
  const reportText = !ok
    ? `Мастер: проверка через мост не прошла. ${cause ?? test.error ?? ""}`
    : `Мастер: сайт Claude через прокси не открывается. ${reachText ?? ""}`;

  return (
    <>
      <WizardTitle tight sub={failText ?? undefined /* успех виден по маршруту; место нужно переключателям */}>
        {!ok ? "Мост установлен, но проверка не прошла" : claudeErr || reachBad ? "Почти готово" : "Всё работает"}
      </WizardTitle>

      {/* Маршрут: этот компьютер → мост → выход в интернет → сайт Claude. */}
      <div className="mt-2.5 flex items-center gap-2 rounded-xl border border-vb-border bg-vb-surface px-4 py-2">
        <RouteNode icon={<Monitor className="h-3.5 w-3.5" aria-hidden />} label="Этот компьютер" />
        <RouteLine ok reduce={!!reduce} delay={0.1} />
        <RouteNode icon={<Power className="h-3.5 w-3.5" aria-hidden />} label="Мост" />
        <RouteLine ok={ok} reduce={!!reduce} delay={0.35} />
        <span className="flex min-w-0 shrink items-center gap-1.5">
          <span
            aria-hidden
            className={cn("h-2 w-2 shrink-0 rounded-full", ok ? "bg-vb-emerald" : "bg-vb-warn")}
          />
          {ok && geo?.country_code && <CountryFlag code={geo.country_code} />}
          {/* Время проверочного запроса не показываем: это не пинг прокси (как и на «Обзоре»).
              Место нужно узлу «Claude открывается». */}
          <span className="min-w-0 truncate font-mono text-[12px] text-vb-fg">
            {ok ? (test.external_ip ?? "выход через прокси") : "нет ответа"}
          </span>
        </span>
        {ok && reach !== "unknown" && (
          <>
            <RouteLine ok={reach?.ok ?? false} pending={reach === null} reduce={!!reduce} delay={0} />
            <ReachNode reach={reach} />
          </>
        )}
      </div>

      {/* Не вышло - экран о причине: значок в трее и браузер покажем, когда всё заработает
          (окно 700x580 без прокрутки, переключатели не уходят под подвал). */}
      <ul className="mt-2">
        {!needOther && (
          <Row icon={<Check className="h-4 w-4 text-vb-emerald" aria-hidden />} action={<TrayPicture mac={isMac} />}>
            Мост запускается сам при входе в {osName}
            <TrayLegend />
          </Row>
        )}
        <Row icon={<SquareTerminal className={cn("h-4 w-4", result.env_on ? "text-vb-emerald" : "text-vb-warn")} aria-hidden />}>
          {result.env_on
            ? // VS Code и его терминалы помнят старое окружение, пока не закрыть его целиком.
              "Новые окна терминала идут через мост. VS Code закройте целиком и откройте снова"
            : // Настройки Claude Desktop открываются и без установленного Claude (раздел про терминал).
              "Терминал пока идёт напрямую. Включите в «Приложениях», в настройках Claude Desktop"}
        </Row>
        {!needOther && <BrowserRow onGone={() => finishRef.current?.focus()} />}
        <ClaudeRow
          claude={result.claude}
          error={result.claude_error ?? null}
          running={result.claude_running}
          broken={needOther}
          onConnect={() => onFinish("apps")}
        />
      </ul>

      <div className="mt-1.5 border-t border-vb-border/60 pt-2">
        <PrivacySwitches dense idPrefix="wizard" values={privacy} onChange={onPrivacy} />
      </div>

      <WizardFooter
        left={
          needOther && onBack ? (
            <>
              <Button variant="ghost" size="sm" onClick={onBack} disabled={rechecking} className="-ml-3">
                <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
                Другой прокси
              </Button>
              <WizardReport text={reportText.trim()} />
            </>
          ) : (
            <>
              <TrayPinControl pin={tray.pin} run={tray.run} msg={tray.msg} onGone={() => finishRef.current?.focus()} />
              {/* «Почти готово» из-за Claude Desktop: причину тоже можно отправить. */}
              {claudeErr && (
                <WizardReport
                  text={
                    result.claude_error?.startsWith("Claude Desktop не подключился")
                      ? `Мастер: ${result.claude_error}`
                      : `Мастер: Claude Desktop не подключился. ${result.claude_error ?? ""}`.trim()
                  }
                />
              )}
            </>
          )
        }
      >
        {needOther && (
          <Button variant="secondary" onClick={() => void recheck()} disabled={rechecking}>
            {rechecking ? (
              <Loader2 className="h-4 w-4 animate-spin" aria-hidden />
            ) : (
              <RotateCw className="h-4 w-4" aria-hidden />
            )}
            Проверить снова
          </Button>
        )}
        <Button ref={finishRef} onClick={() => onFinish()} autoFocus>
          Открыть Clod Helper
          <ArrowRight className="h-4 w-4" aria-hidden />
        </Button>
      </WizardFooter>
    </>
  );
}

/*
  Почему не прошла проверка: свежая проверка прокси (proxies_ping) и та же
  разборка причин, что на «Обзоре» (causeOf). Прокси на связи, а мост не
  прошёл - причина из самой проверки моста. undefined - ещё ищем.
*/
function useFailureCause(failed: boolean, proxyUrl: string | null, testError: string | null | undefined, attempt: number) {
  const [cause, setCause] = useState<string | undefined>(undefined);
  useEffect(() => {
    if (!failed) return;
    let alive = true;
    setCause(undefined);
    void (async () => {
      const ping = await proxiesPing().catch(() => null);
      const pool = ping ? poolOnly(proxyStatesOf(ping, null, [])) : [];
      const key = proxyUrl ? hostPort(proxyUrl) : null;
      const carrier = pool.find((p) => key !== null && hostPort(p.url) === key) ?? pool[0];
      let text: string;
      if (carrier?.state === "down") {
        const c = causeOf(carrier, { canAddSpare: false });
        // Голое «Прокси не отвечает» ничего не объясняет - говорим, что делать.
        // Длинную причину - в две строки: экран итога тесный.
        text = c.generic || /^Прокси не отвечает.?$/.test(c.text) ? GENERIC_CAUSE : (c.short ?? c.text);
      } else {
        text = testError ? `${testError.replace(/\.$/, "")}.` : GENERIC_CAUSE;
      }
      if (alive) setCause(text);
    })();
    return () => {
      alive = false;
    };
  }, [failed, proxyUrl, testError, attempt]);
  return failed ? cause : undefined;
}

/** Открывается ли сайт Claude через мост. null - ещё проверяем, "unknown" - проверить не вышло. */
function useClaudeReach(enabled: boolean, attempt: number) {
  const [reach, setReach] = useState<ReachResult | "unknown" | null>(null);
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    setReach(null);
    // Команды нет или она упала - не пугаем и не выдумываем успех: просто не показываем узел.
    void claudeReach()
      .then((r) => alive && setReach(r))
      .catch(() => alive && setReach("unknown"));
    return () => {
      alive = false;
    };
  }, [enabled, attempt]);
  return enabled ? reach : null;
}

/** Страна выхода: из кэша гео-проверок, иначе одна проверка прокси. */
function useExitGeo(proxyUrl: string | null) {
  const [geo, setGeo] = useState<ProxyCheckResult | null>(() =>
    proxyUrl ? (loadGeoCache()[hostPort(proxyUrl)] ?? null) : null,
  );
  useEffect(() => {
    if (!proxyUrl) return;
    const key = hostPort(proxyUrl);
    const cached = loadGeoCache()[key];
    if (cached?.country_code) {
      setGeo(cached);
      return;
    }
    let alive = true;
    void checkProxy(proxyUrl)
      .then((r) => {
        if (!r.country_code) return;
        saveGeoCache({ ...loadGeoCache(), [key]: r });
        if (alive) setGeo(r);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [proxyUrl]);
  return proxyUrl ? geo : null;
}

/** Последний узел маршрута: сайт Claude. */
function ReachNode({ reach }: { reach: ReachResult | null }) {
  const icon =
    reach === null ? (
      <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />
    ) : reach.ok ? (
      <Check className="h-3.5 w-3.5 text-vb-emerald" aria-hidden />
    ) : (
      <AlertTriangle className="h-3.5 w-3.5 text-vb-warn" aria-hidden />
    );
  const label = reach === null ? "Проверяю Claude…" : reach.ok ? "Claude открывается" : "Claude не открывается";
  return (
    <span className="flex shrink-0 items-center gap-1.5 text-[12px] text-vb-silver" role="status">
      <span className="flex h-6 w-6 items-center justify-center rounded-md bg-vb-surface-2 text-vb-silver-dim">{icon}</span>
      {label}
    </span>
  );
}

/** Браузер не подключить, а причина неизвестна (команда не ответила). */
const BROWSER_LATER = "Браузер не подключён. Включить можно в «Сайтах»";
const BROWSER_FAILED = "Браузер не подключился. Попробуйте ещё раз или включите в «Сайтах»";

/** Текст ошибки из программы - как есть, если он для человека; иначе общий. */
function browserError(e: unknown): string {
  const t = String(e).replace(/^Error:\s*/i, "").trim();
  return /[а-яё]/i.test(t) && !/os error|not found|command/i.test(t) ? t : BROWSER_FAILED;
}

/*
  Браузер: сайты claude.ai и chatgpt.com через мост. Мастер его сам не
  включает, а спрашивает. «Включить» - тот же режим, что в «Сайтах»: только
  в выбранных браузерах, если он выбран там (вернёт те же браузеры, что были
  до «Вернуть как было»), иначе «Во всех браузерах». Включать нельзя (в
  системе чужой прокси) - одна строка почему, без кнопки. Все тексты - в одну
  строку: экран «Готово» тесный.
  Пока ответа нет (на macOS опрос каждой сети), место под кнопку занято
  невидимой копией: строки ниже не прыгают. Кнопка ушла (включили или стало
  нельзя) - фокус клавиатуры переходит на onGone, а не теряется.
*/
function BrowserRow({ onGone }: { onGone?: () => void }) {
  const [plan, setPlan] = useState<WizardBrowser | null>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const btnRef = useRef<HTMLButtonElement | null>(null);
  const [err, setErr] = useState<string | null>(null);
  // Включили сейчас: выбранным браузерам нужен перезапуск, системную настройку браузеры подхватывают сами.
  const [justOn, setJustOn] = useState(false);
  // Кнопка была и ушла: строка держит прежнюю высоту, строки ниже не прыгают вверх.
  const [hold, setHold] = useState(false);
  useEffect(() => {
    let alive = true;
    void wizardBrowser()
      .then((p) => alive && setPlan(p))
      .catch(() => alive && setPlan({ state: "blocked", mode: "all", note: BROWSER_LATER }));
    return () => {
      alive = false;
    };
  }, []);
  const enable = async () => {
    // aria-disabled, а не disabled: фокус остаётся на кнопке, повторное нажатие - здесь.
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setErr(null);
    try {
      const p = await wizardBrowserEnable();
      const focused = document.activeElement === btnRef.current;
      setPlan(p);
      setJustOn(p.state === "on");
      if (p.state !== "offer") setHold(true);
      if (p.state !== "offer" && focused) onGone?.();
    } catch (e) {
      setErr(browserError(e));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };
  const on = plan?.state === "on";
  const offer = plan?.state === "offer";
  const selected = plan?.mode === "selected";
  const text = !plan
    ? "Сайты claude.ai и chatgpt.com в браузере"
    : on
      ? justOn && selected
        ? "Браузер: claude.ai и chatgpt.com пойдут через мост после перезапуска браузера"
        : "Браузер: claude.ai и chatgpt.com идут через мост"
      : offer
        ? (err ?? (selected ? "Сайты claude.ai и chatgpt.com в выбранных браузерах" : "Сайты claude.ai и chatgpt.com в браузере"))
        : (plan.note ?? BROWSER_LATER);
  return (
    <Row
      icon={<Globe className={cn("h-4 w-4", on ? "text-vb-emerald" : err ? "text-vb-warn" : "text-vb-silver-dim")} aria-hidden />}
      holdAction={hold && !offer}
      action={
        !plan ? (
          <span className="invisible" aria-hidden>
            <Button size="sm" variant="secondary" tabIndex={-1}>
              Включить
            </Button>
          </span>
        ) : (
          offer && (
            <Button
              ref={btnRef}
              size="sm"
              variant="secondary"
              onClick={() => void enable()}
              aria-disabled={busy}
              className={cn(busy && "cursor-default opacity-60 active:scale-100")}
            >
              {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
              Включить
            </Button>
          )
        )
      }
    >
      <span aria-live="polite" className={cn(!plan && "text-vb-silver-faint", err && offer && "text-vb-warn")}>
        {text}
      </span>
    </Row>
  );
}

function RouteNode({ icon, label }: { icon: React.ReactNode; label: string }) {
  return (
    <span className="flex shrink-0 items-center gap-1.5 text-[12px] text-vb-silver">
      <span className="flex h-6 w-6 items-center justify-center rounded-md bg-vb-surface-2 text-vb-silver-dim">
        {icon}
      </span>
      <span className="hidden sm:inline">{label}</span>
      <span className="sr-only sm:hidden">{label}</span>
    </span>
  );
}

/** Отрезок маршрута: прорисовывается слева направо (transform), обрыв - пунктир, ожидание - тихий пунктир. */
function RouteLine({ ok, pending, reduce, delay }: { ok: boolean; pending?: boolean; reduce: boolean; delay: number }) {
  return (
    <span aria-hidden className="relative h-px min-w-4 flex-1 overflow-hidden">
      {pending ? (
        <span className="absolute inset-0 border-t border-dashed border-vb-border-strong" />
      ) : ok ? (
        <motion.span
          className="absolute inset-0 origin-left bg-vb-emerald-dim"
          initial={reduce ? false : { scaleX: 0 }}
          animate={{ scaleX: 1 }}
          transition={{ delay, duration: 0.4, ease: [0.22, 1, 0.36, 1] }}
        />
      ) : (
        <span className="absolute inset-0 border-t border-dashed border-vb-warn/60" />
      )}
    </span>
  );
}

function Row({
  icon,
  children,
  action,
  holdAction,
}: {
  icon: React.ReactNode;
  children: React.ReactNode;
  action?: React.ReactNode;
  /** Кнопка ушла (включили): высота и зазор как с кнопкой, а ширина - тексту. */
  holdAction?: boolean;
}) {
  const withAction = !!action || !!holdAction;
  return (
    <li
      // Кнопка занимает всю высоту строки: две строки с кнопками подряд
      // разведены зазором, иначе кнопки слипаются.
      data-action={withAction ? "" : undefined}
      className={cn(
        "flex items-start gap-2.5 px-1 py-1 text-[13px] leading-snug text-vb-silver",
        withAction && "[[data-action]+&]:mt-1.5",
      )}
    >
      <span className="mt-px shrink-0">{icon}</span>
      <span className="min-w-0 flex-1">{children}</span>
      {action ? (
        <span className="-my-1 shrink-0 self-center">{action}</span>
      ) : (
        holdAction && (
          // Невидимая копия кнопки нулевой ширины: держит только высоту строки.
          <span aria-hidden className="invisible -my-1 -ml-2.5 w-0 shrink-0 self-center overflow-hidden">
            <Button size="sm" variant="secondary" tabIndex={-1}>
              Включить
            </Button>
          </span>
        )
      )}
    </li>
  );
}

const CLAUDE_ID = "claude-desktop";

/*
  Claude Desktop - честно: подключён, не вышло или его нет. Был открыт во
  время подключения - старое окно ходит мимо моста, пока его не перезапустить:
  кнопка «Перезапустить Claude». Не был открыт - «Открыть Claude», он сразу
  пойдёт через мост. Проверка не прошла или сайт Claude через этот прокси не
  открывается (broken) - открывать его некуда: без кнопок, спокойным цветом.
*/
function ClaudeRow({
  claude,
  error,
  running: wasRunning,
  broken,
  onConnect,
}: {
  claude: WizardClaude;
  /** Почему не подключился - вместо общей строки. */
  error: string | null;
  running: boolean;
  /** Через этот прокси Claude сейчас не заработает. */
  broken?: boolean;
  onConnect: () => void;
}) {
  // Открыли его уже после подключения, мимо моста: «Открыть» ответит
  // предложением перезапуска - кнопка становится «Перезапустить Claude».
  const [running, setRunning] = useState(wasRunning);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  if (claude === "absent") {
    return (
      <Row icon={<AppWindow className="h-4 w-4 text-vb-silver-dim" aria-hidden />}>
        Claude Desktop нет на компьютере. Поставите позже - подключите в «Приложениях»
      </Row>
    );
  }
  if (claude === "err") {
    return (
      <Row
        icon={<AppWindow className="h-4 w-4 text-vb-warn" aria-hidden />}
        action={
          // Ведёт туда же, где Claude Desktop подключают сами: в «Приложения».
          <Button size="sm" variant="secondary" onClick={onConnect}>
            Подключить
          </Button>
        }
      >
        {/* Причина сама называет Claude Desktop (claude_error_text): одна строка вместо двух. */}
        {error ?? "Claude Desktop пока идёт напрямую. Подключите его в «Приложениях»"}
      </Row>
    );
  }
  if (broken) {
    return (
      <Row icon={<AppWindow className="h-4 w-4 text-vb-silver-dim" aria-hidden />}>
        Claude Desktop подключён к мосту, заработает с рабочим прокси
      </Row>
    );
  }
  const run = async () => {
    setBusy(true);
    setErr(null);
    try {
      await (running ? appsRelaunch(CLAUDE_ID) : appsLaunch(CLAUDE_ID));
      setDone(true);
    } catch (e) {
      if (isRestartOffer(e)) setRunning(true);
      else setErr(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Row
      icon={<AppWindow className={cn("h-4 w-4", running && !done ? "text-vb-warn" : "text-vb-emerald")} aria-hidden />}
      action={
        done ? (
          <span className="flex items-center gap-1 py-1.5 text-[12px] text-vb-emerald">
            <Check className="h-3.5 w-3.5" aria-hidden />
            {running ? "Перезапущен" : "Открыт"}
          </span>
        ) : (
          <Button size="sm" variant="secondary" onClick={() => void run()} disabled={busy}>
            {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />}
            {running ? "Перезапустить Claude" : "Открыть Claude"}
          </Button>
        )
      }
    >
      {running && !done
        ? "Claude Desktop подключён, нужен перезапуск"
        : done
          ? "Claude Desktop подключён и идёт через мост"
          : "Claude Desktop подключён и откроется уже через мост"}
      {err && <span className="mt-0.5 block text-[12px] text-vb-loss">{err}</span>}
    </Row>
  );
}

