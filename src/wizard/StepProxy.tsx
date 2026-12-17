import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { AlertTriangle, ArrowRight, ArrowUpDown, RotateCw, ShoppingBag } from "lucide-react";
import { PromoBanner } from "../components/PromoBanner";
import { CHIP_LAYOUT_ID, WizardFooter, WizardTitle } from "../components/WizardShell";
import { isParseReject, parseProxyInput, type ParsedProxy } from "../lib/proxyParse";
import { countryName, hostPortOf, openShopKey, shopKeyFrom } from "../lib/shopClaim";
import {
  backupsOf,
  backupUrls,
  quickCheck,
  quickVerdict,
  waitQuickCheck,
  type QuickCheck,
  type QuickVerdict,
} from "../lib/wizardProxy";
import { cn } from "../lib/cn";
import { isLinux, isMac } from "../lib/platform";
import { DrawCheck, Measure, ProxyChip, Spinner, WizButton, WizCheck, blockDelay, chipOf, mainThread, rise, type ChipGeo } from "./ui";

/** Инструкция «Свой прокси» на сайте проекта. */
const OWN_PROXY_GUIDE = "https://clodhelper.com/proxy/";

/** Пауза перед проверкой, пока строку набирают руками. Вставка и Enter - сразу. */
const TYPING_PAUSE_MS = 700;

/**
 * Что было в поле по «Дальше». Вернулись кнопкой «Назад» или «Другой прокси»
 * с тем же адресом - в поле снова исходная строка: без схемы SOCKS5
 * определится заново, запасные из списка и «Поменять местами» на месте.
 */
let lastSubmit: { url: string; input: string; useBackups: boolean; swapped: boolean } | null = null;

interface Props {
  initialUrl: string | null;
  /** Вернулись назад в том же проходе мастера: прежняя строка в поле.
      Мастер открыт заново («Включить снова», купленный прокси) - строка не восстанавливается. */
  restore?: boolean;
  /** backups - остальные прокси из вставленного списка: в пул запасными после установки.
      chip - страна и задержка из проверки (фишка в строке шага 2-3), без IP. */
  onNext: (url: string, backups: string[], chip?: ChipGeo | null) => void;
  /** «Сначала очистка»: открыть программу на «Инструментах» без прокси. */
  onSkipToTools?: () => void;
  /** «Отмена»: мастер открыт «Включить снова» из отключённой программы -
      вернуться в отключённое состояние, ничего не меняя. */
  onCancel?: () => void;
}

const EXPO = [0.16, 1, 0.3, 1] as const;
const QUINT = [0.22, 1, 0.36, 1] as const;

// Новый итог проявляется, прежний уходит быстро (110 мс): кнопки в подвале и
// строка итога меняются почти одновременно. Затухание - в JS (mainThread):
// без кадра со старой прозрачностью в конце.
const fade = {
  initial: { opacity: 0 },
  animate: { opacity: 1 },
  exit: { opacity: 0, transition: { duration: 0.11 } },
  transition: { duration: 0.2, ease: QUINT },
  onUpdate: mainThread,
};
// «Уменьшить движение»: итог меняется сразу, без затуханий.
const still = {
  initial: false as const,
  animate: { opacity: 1 },
  exit: { opacity: 0, transition: { duration: 0 } },
};

/** Что мешает идти дальше: проверка не прошла или прокси в России. */
type Problem = { kind: "fail"; reason: string; hint: string } | { kind: "ru" } | null;

function problemOf(v: QuickVerdict | null): Problem {
  if (v?.kind === "fail") return { kind: "fail", reason: v.reason, hint: v.hint };
  if (v?.kind === "ok" && v.result.country_code?.toUpperCase() === "RU") return { kind: "ru" };
  return null;
}

/** Где, скорее всего, ошибка в строке: по причине провала проверки. */
type Field = "host" | "port" | "user" | "pass";
function suspectsOf(cause: string | undefined): Field[] {
  if (cause === "auth") return ["user", "pass"];
  if (cause === "refused" || cause === "timeout") return ["host", "port"];
  return [];
}

/*
  Шаг 1: прокси.
  Одно поле, любой формат (тот же parseProxyInput, что в разделе «Прокси»,
  и ключ из магазина). Проверка начинается сразу: по вставке и Enter без
  паузы, при наборе руками - после паузы. Разбор раскрывается в той же
  панели под полем. Итог - одной строкой под панелью: «Прокси работает» и
  фишка со страной и задержкой (IP не показываем), или одна причина и один
  совет; вероятные виновники в разборе помечены. Пока идёт проверка, по
  нижнему краю панели ползёт тонкая линия, а «Дальше» недоступна: Enter
  ждёт итога и ведёт дальше, только если прокси работает. Не прошла или
  прокси в России - остаёмся на шаге, дальше ведёт только тихая «Всё равно
  дальше» (быстрая проверка бывает неправа, настоящая будет при настройке).
  Схемы в строке нет и по HTTP не вышло - тихо пробует SOCKS5 и подставляет
  его. Вставили список - первый основной, остальные можно взять запасными.
  Ошибки разбора при наборе руками - после паузы, а не на каждом знаке.
*/
export function StepProxy({ initialUrl, restore = false, onNext, onSkipToTools, onCancel }: Props) {
  const [restored] = useState(() => (restore && initialUrl && lastSubmit?.url === initialUrl ? lastSubmit : null));
  const [input, setInput] = useState(restored?.input ?? initialUrl ?? "");
  // С чем шаг открылся («Включить снова» - прокси из настроек): пока строку не меняли,
  // вопрос «Был другой аккаунт Claude?» к месту.
  const [opened] = useState(input);
  const [swapped, setSwapped] = useState(restored?.swapped ?? false);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const edges = useEdgeFade(inputRef, input);
  const reduce = useReducedMotion();
  const fx = reduce ? still : fade;

  // Ключ из магазина: вместо разбора - окно покупки, прокси вернётся в поле.
  const shopKey = useMemo(() => shopKeyFrom(input), [input]);
  const parsedResult = useMemo(() => (shopKey ? null : parseProxyInput(input)), [input, shopKey]);
  const parseError = isParseReject(parsedResult) ? parsedResult.error : null;
  const parsedBase: ParsedProxy | null = isParseReject(parsedResult) ? null : parsedResult;
  const parsed: ParsedProxy | null =
    parsedBase && swapped && parsedBase.alt ? parsedBase.alt : parsedBase;
  const ambiguous = !!parsedBase?.alt;
  const needsReview = ambiguous || parsed?.confidence === "low";

  // Набор руками: ошибки и сомнения разбора - после паузы, по уходу из поля
  // или Enter, а не на каждом знаке. Вставка - сразу.
  const [settled, setSettled] = useState(true);
  const settleTimer = useRef(0);
  useEffect(() => () => window.clearTimeout(settleTimer.current), []);
  const settleNow = () => {
    window.clearTimeout(settleTimer.current);
    setSettled(true);
  };

  // Проверка; устаревший ответ не применяем.
  const [check, setCheck] = useState<
    { state: "idle" } | { state: "checking" } | { state: "done"; url: string; q: QuickCheck }
  >({ state: "idle" });
  const checkUrl = useRef<string | null>(null);
  // Идущая проверка: «Дальше» до её конца ждёт её, а не запускает вторую.
  const running = useRef<{ url: string; promise: Promise<QuickCheck> } | null>(null);
  // Какая проверка правда ушла в сеть (а не ждёт паузы набора): для линии прогресса.
  const [started, setStarted] = useState<{ url: string; n: number } | null>(null);
  const startCheck = (p: ParsedProxy, again = false): Promise<QuickCheck> => {
    let r = running.current;
    if (again || r?.url !== p.url) {
      r = { url: p.url, promise: quickCheck(p) };
      running.current = r;
      setStarted((s) => ({ url: p.url, n: (s?.n ?? 0) + 1 }));
    }
    const mine = r;
    void mine.promise.then((q) => {
      if (checkUrl.current === p.url && running.current === mine) setCheck({ state: "done", url: p.url, q });
    });
    return mine.promise;
  };
  // Строка, которую вставили (а не набрали): её проверка - без паузы. Следующий
  // знак, набранный руками, это снимает, даже если вставку не разобрать.
  const pasted = useRef(false);
  const pastedInput = useRef<string | null>(null);
  const timer = useRef(0);
  useEffect(() => {
    window.clearTimeout(timer.current);
    if (!parsed) {
      checkUrl.current = null;
      setCheck({ state: "idle" });
      return;
    }
    const p = parsed;
    checkUrl.current = p.url;
    setCheck({ state: "checking" });
    const now = pastedInput.current === input || running.current?.url === p.url;
    pastedInput.current = null;
    if (now) void startCheck(p);
    else timer.current = window.setTimeout(() => void startCheck(p), TYPING_PAUSE_MS);
    return () => window.clearTimeout(timer.current);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [parsed?.url]);

  const done = check.state === "done" && check.url === parsed?.url ? check.q : null;
  const verdict = done ? quickVerdict(done, !!parsed?.schemeGiven) : null;
  const geo = verdict?.kind === "ok" ? verdict.result : null;
  const chip = chipOf(geo);
  // Схему не указали, а прокси оказался SOCKS5: дальше идёт его адрес.
  const socksUrl = done?.socksUrl;
  const problem = problemOf(verdict);
  const suspects = problem?.kind === "fail" ? suspectsOf(done?.result?.cause) : [];
  // Проверяем снова адрес, который не прошёл: подвал остаётся подвалом
  // провала, главная кнопка ждёт, а не ведёт дальше.
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  useEffect(() => {
    if (!verdict || !parsed) return;
    setFailedUrl(problem?.kind === "fail" ? parsed.url : null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [done]);
  const checking = !!parsed && !done;
  const recheckingFail = checking && failedUrl === parsed?.url;

  // Вставили список: остальные - запасными (по умолчанию да, в пуле до 5).
  const [useBackups, setUseBackups] = useState(restored?.useBackups ?? true);
  const useBackupsNow = useRef(useBackups);
  useBackupsNow.current = useBackups;
  const rest = parsedBase?.rest ?? [];
  const backups = parsed ? backupUrls(parsed, rest, !!socksUrl) : [];
  const overflow = parsed ? backupsOf(parsed, rest).length > backups.length : false;

  // Enter раньше конца проверки: ждём её (на «Дальше» - кольцо).
  const [waiting, setWaiting] = useState(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  /**
   * Дальше. Проверка ещё идёт - ждём её: без неё SOCKS5-прокси без схемы ушёл
   * бы в установку как http://, а неработающий - на шаг выбора. Не прошла или
   * прокси в России - остаёмся (итог уже на экране). force - «Всё равно дальше».
   */
  const submit = async (force = false) => {
    if (shopKey) return openShopKey(shopKey);
    if (!parsed || waiting) return;
    const p = parsed;
    let q = done;
    if (!q) {
      setWaiting(true);
      q = await waitQuickCheck(startCheck(p));
      if (!alive.current) return;
      setWaiting(false);
      if (checkUrl.current !== p.url) return;
    }
    const v = q ? quickVerdict(q, !!p.schemeGiven) : null;
    if (!force && problemOf(v)) {
      inputRef.current?.focus();
      return;
    }
    const socks = q?.socksUrl;
    const url = socks ?? p.url;
    lastSubmit = { url, input, useBackups: useBackupsNow.current, swapped };
    onNext(url, useBackupsNow.current ? backupUrls(p, rest, !!socks) : [], v?.kind === "ok" ? chipOf(v.result) : null);
  };
  const recheck = () => {
    if (!parsed || checking) return;
    setCheck({ state: "checking" });
    void startCheck(parsed, true);
  };
  /** Enter: не прошла проверка - проверить снова, прокси в России - ничего, иначе дальше. */
  const primary = () => {
    if (shopKey) return void openShopKey(shopKey);
    settleNow();
    if (!parsed || recheckingFail) return;
    if (problem?.kind === "fail") return recheck();
    if (problem?.kind === "ru") return;
    // Enter раньше конца паузы набора: проверка начинается сразу.
    if (checking && running.current?.url !== parsed.url) void startCheck(parsed);
    void submit();
  };
  const hasInput = !!input.trim();
  const unparsed = hasInput && !parsed && !shopKey && settled;
  // Подвал провала: проверка не прошла (или проверяем её снова), прокси в России.
  const held = !waiting && (problem !== null || recheckingFail);
  const warnEdge = problem !== null || unparsed || (needsReview && settled && !!parsed);
  // Линия прогресса по краю панели: идёт - пока проверка правда в сети.
  const line: LinePhase = !parsed
    ? "idle"
    : checking
      ? started?.url === parsed.url
        ? "run"
        : "idle"
      : problem
        ? "end"
        : "ok";

  return (
    <>
      <WizardTitle sub="Строку от продавца - целиком, в любом формате. Проверю её сразу.">Вставьте прокси</WizardTitle>

      <div {...rise(blockDelay(0))} className="wz-in mt-[22px]">
        <label htmlFor="wizard-proxy" className="sr-only">
          Строка прокси
        </label>
        <div
          className={cn(
            "relative overflow-hidden rounded-[12px] border bg-vb-surface shadow-[inset_0_1px_0_oklch(100%_0_0/0.03)]",
            "transition-[border-color] duration-[220ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
            warnEdge ? "border-vb-warn/30" : "border-vb-border hover:border-vb-border-strong focus-within:border-vb-emerald/45 focus-within:hover:border-vb-emerald/45",
          )}
        >
          <div className="flex h-[52px] items-center gap-3 px-4">
            <input
              ref={inputRef}
              id="wizard-proxy"
              type="text"
              spellCheck={false}
              autoCapitalize="off"
              autoCorrect="off"
              autoComplete="off"
              value={input}
              readOnly={waiting}
              onPaste={() => {
                pasted.current = true;
              }}
              onChange={(e) => {
                const value = e.target.value;
                const paste = pasted.current;
                pasted.current = false;
                pastedInput.current = paste ? value : null;
                setInput(value);
                setSwapped(false);
                window.clearTimeout(settleTimer.current);
                if (paste) {
                  setSettled(true);
                } else {
                  setSettled(false);
                  settleTimer.current = window.setTimeout(() => setSettled(true), TYPING_PAUSE_MS);
                }
              }}
              onBlur={(e) => {
                settleNow();
                // Ушли из поля - видно начало строки (адрес), а не её хвост.
                e.currentTarget.scrollLeft = 0;
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") primary();
              }}
              aria-invalid={unparsed}
              aria-describedby="wizard-proxy-parsed wizard-proxy-result"
              placeholder="1.2.3.4:8000:логин:пароль или ключ из магазина"
              // Строка длиннее поля: края мягко гаснут, а не режут знак пополам.
              style={edgeMask(edges)}
              className={cn(
                // Набранное - моно, подсказка - обычным шрифтом: русские слова в моно выглядят как терминал.
                "h-full min-w-0 flex-1 bg-transparent font-mono text-[14.5px] text-vb-fg caret-vb-emerald",
                "outline-none placeholder:font-sans placeholder:text-vb-silver-faint focus-visible:outline-none",
              )}
              autoFocus
            />
            <AnimatePresence initial={false}>
              {!hasInput && (
                <motion.span
                  key="keys"
                  aria-hidden
                  initial={reduce ? false : { opacity: 0 }}
                  animate={{ opacity: 1 }}
                  exit={{ opacity: 0, transition: { duration: reduce ? 0 : 0.12 } }}
                  onUpdate={mainThread}
                  className="flex shrink-0 items-center gap-1"
                >
                  <Kbd>{isMac ? "⌘" : "Ctrl"}</Kbd>
                  <Kbd>V</Kbd>
                </motion.span>
              )}
            </AnimatePresence>
          </div>

          {/* Разбор строки - в той же панели, раскрывается по высоте. Живая область стоит
              всегда: читалка слышит ключ магазина, разбор и сомнения в нём. */}
          <div aria-live="polite">
          <AnimatePresence initial={false}>
            {hasInput && (shopKey || parsed) && (
              <Unfold key="parsed">
                <div id="wizard-proxy-parsed" className="border-t border-vb-border/62 px-4 pt-3 pb-[13px]">
                  {shopKey ? (
                    <div className="flex items-center gap-2.5">
                      <ShoppingBag className="h-4 w-4 shrink-0 text-vb-silver" aria-hidden />
                      <div className="min-w-0">
                        <p className="text-[13px] font-medium text-vb-fg">Ключ из магазина</p>
                        <p className="text-[12px] text-vb-silver-dim">По «Дальше» программа получит купленный прокси</p>
                      </div>
                    </div>
                  ) : parsed ? (
                    <>
                      {/* Неоднозначный формат - подсказка рядом с «Поменять местами», ниже: появляясь
                          при уходе из поля, она не сдвигает кнопку из-под нажатия. */}
                      {needsReview && !ambiguous && settled && (
                        <p className="mb-2 text-[12px] text-vb-warn">Не до конца уверен в разборе - проверьте поля</p>
                      )}
                      {/* Две пары в строке и в узком окне: таблица не вырастает вдвое. */}
                      <dl className="grid grid-cols-[auto_minmax(0,1fr)_auto_minmax(0,1fr)] items-baseline gap-x-3.5 gap-y-[7px]">
                        <Cell i={0} label="Адрес" warn={suspects.includes("host")}>
                          <span className="truncate">{parsed.host}</span>
                        </Cell>
                        <Cell i={1} label="Порт" warn={suspects.includes("port")}>
                          <span className="tnum">{parsed.port}</span>
                        </Cell>
                        {parsed.username !== undefined && (
                          <>
                            <Cell i={2} label="Логин" warn={suspects.includes("user")}>
                              <span className="truncate">{parsed.username}</span>
                            </Cell>
                            <Cell i={3} label="Пароль" warn={suspects.includes("pass")}>
                              {parsed.password ? "····" : <span className="font-sans text-[12px] text-vb-warn">пусто</span>}
                            </Cell>
                          </>
                        )}
                      </dl>
                      {ambiguous && (
                        <div className="mt-2.5 flex flex-wrap items-center gap-x-3 gap-y-1">
                          <WizButton variant="secondary" size="sm" onClick={() => setSwapped((v) => !v)}>
                            <ArrowUpDown className="h-3 w-3" aria-hidden />
                            Поменять местами
                          </WizButton>
                          {settled && (
                            <span className="text-[12px] text-vb-warn">Формат неоднозначный - проверьте, где адрес, а где логин</span>
                          )}
                        </div>
                      )}
                    </>
                  ) : null}
                </div>
              </Unfold>
            )}
          </AnimatePresence>
          </div>

          <ProgressLine phase={line} run={started?.n ?? 0} />
        </div>
      </div>

      {/* Итог проверки - живой ответ под панелью, объявляется читалкой. */}
      <div id="wizard-proxy-result" aria-live="polite" {...rise(blockDelay(1))} className="wz-in mt-3 min-h-[26px]">
        {hasInput && !shopKey && (
          <AnimatePresence mode="wait" initial={false}>
            {parsed ? (
              !verdict ? (
                // «Проверяю…» уходит сразу: итог и «Дальше» появляются в одном кадре.
                <motion.div key="checking" exit={{ opacity: 0, transition: { duration: 0 } }}>
                  <Checking />
                </motion.div>
              ) : problem?.kind === "fail" ? (
                <motion.div key={problem.reason} {...fx}>
                  <Trouble reason={problem.reason} hint={problem.hint} />
                </motion.div>
              ) : problem?.kind === "ru" ? (
                <motion.div key="ru" {...fx}>
                  <Trouble reason="Прокси в России - Claude через него не откроется" hint="Нужен зарубежный прокси" />
                </motion.div>
              ) : verdict.kind === "ok" ? (
                <motion.div key="ok" {...fx}>
                  <div className="flex min-h-[26px] flex-wrap items-center gap-x-3 gap-y-1.5">
                    <span className="flex items-center gap-2 text-[13.5px] font-medium text-vb-fg">
                      <DrawCheck size={16} />
                      Прокси работает
                    </span>
                    {chip && (
                      <ProxyChip
                        chip={chip}
                        name={chip.country_code ? (countryName(chip.country_code) ?? geo?.country_name ?? null) : null}
                        layoutId={CHIP_LAYOUT_ID}
                        enter="appear"
                      />
                    )}
                  </div>
                  {socksUrl && <p className="mt-1 pl-6 text-[12.5px] text-vb-silver-dim">Определил: это SOCKS5-прокси</p>}
                </motion.div>
              ) : (
                <motion.p key="unknown" {...fx} className="pt-1 text-[12.5px] leading-snug text-vb-silver-dim">
                  {verdict.kind === "unknown" ? verdict.text : null}
                </motion.p>
              )
            ) : !settled ? null : parseError ? (
              <motion.div key={`err-${parseError}`} {...fx}>
                <Trouble reason={parseError} />
              </motion.div>
            ) : (
              <motion.div key="unparsed" {...fx}>
                <Trouble
                  reason="Не получилось разобрать"
                  hint={
                    <>
                      Подойдёт, например, <span className="font-mono text-vb-silver">1.2.3.4:8000:login:pass</span> или{" "}
                      <span className="font-mono text-vb-silver">login:pass@1.2.3.4:8000</span>
                    </>
                  }
                />
              </motion.div>
            )}
          </AnimatePresence>
        )}
      </div>

      {/* Остальные прокси из вставленного списка. */}
      {/* Своя галочка мастера, а не системный флажок: одинаковая на Windows и macOS. */}
      {hasInput && !shopKey && backups.length > 0 && (
        <button
          type="button"
          role="checkbox"
          aria-checked={useBackups}
          aria-labelledby="wizard-backups-title"
          aria-describedby="wizard-backups-list"
          onClick={() => setUseBackups((v) => !v)}
          {...rise(blockDelay(2))}
          className="wz-in group -mx-2 mt-2 flex items-start gap-2.5 rounded-[8px] px-2 py-1.5 text-left text-[13px] text-vb-silver transition-colors duration-[160ms] hover:bg-vb-surface-2/40"
        >
          <WizCheck checked={useBackups} className="mt-px" />
          <span className="min-w-0">
            <span id="wizard-backups-title" className="block leading-[18px]">
              {backups.length === 1
                ? "Добавить второй как запасной"
                : overflow
                  ? `Добавить ещё ${backups.length} как запасные`
                  : `Добавить остальные ${backups.length} как запасные`}
            </span>
            <span id="wizard-backups-list" className="block">
              <span className="block truncate font-mono text-[12px] leading-snug text-vb-silver-dim">
                {backups.map(hostPortOf).join(", ")}
              </span>
              {overflow && (
                <span className="block text-[12px] leading-snug text-vb-silver-dim">Всего в программе до 5 прокси</span>
              )}
            </span>
          </span>
        </button>
      )}

      {/* Предложение из админки «в мастере» (например, купить готовый прокси). Нет - ничего. */}
      {!hasInput && (
        <div {...rise(blockDelay(2))} className="wz-in">
          <PromoBanner place="setup" className="mt-4" />
        </div>
      )}

      <WizardFooter
        left={
          <>
            {/* Человек уже вставил строку - вопрос про другой аккаунт лишний: тихо гаснет,
                а «Нет прокси?» плавно встаёт по центру высоты кнопки (не прыгает). */}
            <AnimatePresence initial={false} mode="popLayout">
              {/* Linux: очистки Claude нет - и вопроса про другой аккаунт тоже. */}
              {onSkipToTools && !isLinux && (!hasInput || input === opened) && (
                <motion.div
                  key="clean"
                  initial={reduce ? false : { opacity: 0 }}
                  animate={{ opacity: 1 }}
                  exit={{ opacity: 0, transition: { duration: reduce ? 0 : 0.14, ease: QUINT } }}
                  transition={{ duration: 0.18, ease: QUINT }}
                  onUpdate={mainThread}
                >
                  <FooterLink onClick={onSkipToTools} lead="Был другой аккаунт Claude?">
                    Сначала очистка
                  </FooterLink>
                </motion.div>
              )}
            </AnimatePresence>
            <motion.div layout={reduce ? false : "position"} transition={{ layout: { type: "spring", bounce: 0, duration: 0.32 } }}>
              <FooterLink
                onClick={() => import("@tauri-apps/plugin-opener").then((m) => m.openUrl(OWN_PROXY_GUIDE))}
                lead="Нет прокси?"
              >
                Свой за 15 минут
              </FooterLink>
            </motion.div>
          </>
        }
      >
        {onCancel && (
          <WizButton variant="ghost" onClick={onCancel}>
            Отмена
          </WizButton>
        )}
        {held ? (
          <>
            {/* Быстрая проверка бывает неправа: настоящая пройдёт при настройке. */}
            {/* Прокси в России - это единственное действие: не голый текст, а вторичная кнопка. */}
            <WizButton variant={problem?.kind === "ru" ? "secondary" : "ghost"} onClick={() => void submit(true)}>
              Всё равно дальше
            </WizButton>
            {problem?.kind !== "ru" && (
              // soft, а не disabled: фокус остаётся на кнопке, пока идёт повторная проверка.
              <WizButton onClick={recheck} soft={recheckingFail} aria-busy={recheckingFail}>
                {recheckingFail ? <Spinner size={15} /> : <RotateCw className="h-4 w-4" aria-hidden />}
                Проверить снова
              </WizButton>
            )}
          </>
        ) : (
          <WizButton
            onClick={primary}
            disabled={(!parsed && !shopKey) || ((checking || waiting) && !shopKey)}
            aria-busy={(checking || waiting) && !shopKey}
          >
            Дальше
            {waiting && !shopKey ? <Spinner size={15} /> : <ArrowRight className="h-4 w-4" aria-hidden />}
          </WizButton>
        )}
      </WizardFooter>
    </>
  );
}

/*
  Строка длиннее поля: какой край сейчас обрезан. Слева - только когда
  строку прокрутили (scrollLeft > 0), справа - пока конец не виден.
*/
function useEdgeFade(ref: React.RefObject<HTMLInputElement | null>, value: string) {
  const [edges, setEdges] = useState({ left: false, right: false });
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const update = () => {
      const left = el.scrollLeft > 0.5;
      const right = el.scrollLeft + el.clientWidth < el.scrollWidth - 0.5;
      setEdges((e) => (e.left === left && e.right === right ? e : { left, right }));
    };
    // Меряем в следующем кадре, а не прямо в событии: перерисовка посреди ввода
    // вернула бы управляемому полю прежнее значение. Новое значение - сам эффект.
    let raf = requestAnimationFrame(update);
    const later = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(update);
    };
    // Каретка двигает строку без события scroll у части движков - смотрим и на клавиши и мышь.
    const evs = ["scroll", "keyup", "mouseup", "focus", "blur"] as const;
    for (const ev of evs) el.addEventListener(ev, later);
    const ro = new ResizeObserver(later);
    ro.observe(el);
    return () => {
      for (const ev of evs) el.removeEventListener(ev, later);
      ro.disconnect();
      cancelAnimationFrame(raf);
    };
  }, [ref, value]);
  return edges;
}

const FADE_PX = 14;
/** Маска поля: обрезанный край гаснет на 14 px. */
function edgeMask({ left, right }: { left: boolean; right: boolean }): React.CSSProperties | undefined {
  if (!left && !right) return undefined;
  const from = left ? `transparent, #000 ${FADE_PX}px` : "#000, #000";
  const to = right ? `#000 calc(100% - ${FADE_PX}px), transparent` : "#000";
  const mask = `linear-gradient(to right, ${from}, ${to})`;
  return { maskImage: mask, WebkitMaskImage: mask };
}

/** Клавиши «Ctrl V» в пустом поле: тихая подсказка, как вставить. */
function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="flex h-5 min-w-5 items-center justify-center rounded-[5px] bg-vb-bg/40 px-1.5 font-sans text-[11px] leading-none text-vb-silver-faint shadow-[inset_0_0_0_1px_var(--color-vb-border)]">
      {children}
    </kbd>
  );
}

/** Разбор раскрывается по высоте из поля (320 мс), при «Уменьшить движение» - сразу, без затухания. */
function Unfold({ children }: { children: ReactNode }) {
  const reduce = useReducedMotion();
  return (
    <motion.div
      initial={reduce ? false : { height: 0, opacity: 0 }}
      animate={{ height: "auto", opacity: 1 }}
      exit={reduce ? { opacity: 0, transition: { duration: 0 } } : { height: 0, opacity: 0, transition: { duration: 0.2, ease: QUINT } }}
      transition={{ height: { duration: 0.32, ease: EXPO }, opacity: { duration: 0.2, ease: QUINT } }}
      onUpdate={mainThread}
      className="overflow-hidden"
    >
      {children}
    </motion.div>
  );
}

/** Пара «подпись - значение» разбора. warn - вероятный виновник провала: значение и точка цвета warn. */
function Cell({ i, label, warn, children }: { i: number; label: string; warn?: boolean; children: ReactNode }) {
  const reduce = useReducedMotion();
  // «Уменьшить движение»: ячейки сразу на месте.
  const enter = {
    initial: reduce ? (false as const) : { opacity: 0, y: 4 },
    animate: { opacity: 1, y: 0 },
    transition: { duration: 0.24, delay: i * 0.044, ease: QUINT },
  };
  return (
    <>
      <motion.dt {...enter} className="flex items-center gap-1.5 text-[12px] text-vb-silver-faint">
        {label}
        <span
          aria-hidden
          className={cn("h-1 w-1 rounded-full bg-vb-warn transition-opacity duration-[220ms]", warn ? "opacity-100" : "opacity-0")}
        />
      </motion.dt>
      <motion.dd
        {...enter}
        transition={{ ...enter.transition, delay: i * 0.044 + 0.022 }}
        className={cn(
          "flex min-w-0 font-mono text-[12.5px] transition-colors duration-[220ms]",
          warn ? "text-vb-warn" : "text-vb-fg",
        )}
      >
        {children}
      </motion.dd>
    </>
  );
}

/** Проблема одной строкой: знак warn, причина (fg 500) и совет ниже, с отступом. */
function Trouble({ reason, hint }: { reason: string; hint?: ReactNode }) {
  const reduce = useReducedMotion();
  return (
    <div className="pt-0.5">
      <p className="flex items-start gap-2 text-[13.5px] font-medium leading-[20px] text-vb-fg">
        <AlertTriangle className="mt-[2.5px] h-[15px] w-[15px] shrink-0 text-vb-warn" strokeWidth={2} aria-hidden />
        {reason}
      </p>
      {hint && (
        <motion.p
          initial={reduce ? false : { opacity: 0 }}
          animate={{ opacity: 1 }}
          transition={{ duration: 0.2, delay: 0.06, ease: QUINT }}
          onUpdate={mainThread}
          className="mt-0.5 pl-[23px] text-[12.5px] leading-snug text-vb-silver-dim [text-wrap:pretty]"
        >
          {hint}
        </motion.p>
      )}
    </div>
  );
}

/*
  «Проверяю…»: появляется через 120 мс (быстрые проверки не мигают, и при
  «Уменьшить движение» тоже - это таймер, а не задержка анимации). Дольше
  1,5 с - справа тихий счётчик секунд: меняется только текст, читалка его
  не слышит (иначе живая область объявляла бы каждую десятую секунды).
*/
function Checking() {
  const [t0] = useState(() => performance.now());
  const [shown, setShown] = useState(false);
  const [secs, setSecs] = useState<number | null>(null);
  useEffect(() => {
    const t = window.setTimeout(() => setShown(true), 120);
    return () => window.clearTimeout(t);
  }, []);
  useEffect(() => {
    let tick = 0;
    const start = window.setTimeout(() => {
      const upd = () => setSecs((performance.now() - t0) / 1000);
      upd();
      tick = window.setInterval(upd, 100);
    }, 1500);
    return () => {
      window.clearTimeout(start);
      window.clearInterval(tick);
    };
  }, [t0]);
  if (!shown) return <p className="min-h-[26px]" />;
  return (
    <p className="wz-fade flex min-h-[26px] items-center gap-2 text-[13.5px] text-vb-silver-dim">
      <Spinner size={14} />
      Проверяю…
      {secs !== null && (
        <span aria-hidden className="ml-auto">
          <Measure value={secs.toFixed(1).replace(".", ",")} unit="с" />
        </span>
      )}
    </p>
  );
}

type LinePhase = "idle" | "run" | "ok" | "end";

/*
  Тонкая линия прогресса по нижнему краю панели. Не петля: растёт по
  p = 0.9(1 - e^(-t/1.2 с)) и не доходит до конца раньше ответа. Ответ -
  дотягивается до конца за 180 мс и гаснет. «Уменьшить движение» - линии нет.
*/
const ASYMPTOTE = (x: number) => (1 - Math.exp(-10 * x)) / (1 - Math.exp(-10));
function ProgressLine({ phase, run }: { phase: LinePhase; run: number }) {
  const reduce = useReducedMotion();
  if (reduce) return null;
  const target =
    phase === "run"
      ? { scaleX: 0.9, opacity: 1 }
      : phase === "idle"
        ? { scaleX: 0, opacity: 0 }
        : { scaleX: 1, opacity: 0 };
  const transition =
    phase === "run"
      ? { scaleX: { duration: 12, ease: ASYMPTOTE }, opacity: { duration: 0.16 } }
      : phase === "idle"
        ? { duration: 0 }
        : { scaleX: { duration: 0.18, ease: QUINT }, opacity: { duration: 0.4, delay: 0.38, ease: "linear" as const } };
  return (
    <motion.span
      key={run}
      aria-hidden
      className={cn(
        "pointer-events-none absolute inset-x-0 bottom-0 block h-px origin-left",
        phase === "end" ? "bg-vb-warn" : "bg-vb-emerald",
      )}
      initial={{ scaleX: 0, opacity: 0 }}
      animate={target}
      transition={transition}
    />
  );
}

/** Тихая ссылка подвала: вопрос серым, ответ серебром, при наведении светлеет. */
function FooterLink({ lead, children, onClick }: { lead: string; children: ReactNode; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="group rounded text-left text-[12px] leading-[18px] text-vb-silver-faint transition-colors duration-[160ms] hover:text-vb-silver-dim"
    >
      {lead} <span className="text-vb-silver transition-colors duration-[160ms] group-hover:text-vb-fg">{children}</span>
    </button>
  );
}
