import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { AlertTriangle, ArrowRight, ArrowUpDown, Check, Loader2, RotateCw, ShoppingBag } from "lucide-react";
import { Button } from "../components/Button";
import { PromoBanner } from "../components/PromoBanner";
import { CountryFlag } from "../components/CountryFlag";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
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
  /** backups - остальные прокси из вставленного списка: в пул запасными после установки. */
  onNext: (url: string, backups: string[]) => void;
  /** «Сначала очистка»: открыть программу на «Инструментах» без прокси. */
  onSkipToTools?: () => void;
  /** «Отмена»: мастер открыт «Включить снова» из отключённой программы -
      вернуться в отключённое состояние, ничего не меняя. */
  onCancel?: () => void;
}

// Новый итог проявляется сразу, прежний уходит без задержки: кнопки в
// подвале и строка итога меняются одновременно.
const fade = {
  initial: { opacity: 0, y: 2 },
  animate: { opacity: 1, y: 0 },
  exit: { opacity: 0, transition: { duration: 0 } },
  transition: { duration: 0.16 },
};

/** Что мешает идти дальше: проверка не прошла или прокси в России. */
type Problem = { kind: "fail"; reason: string; hint: string } | { kind: "ru" } | null;

function problemOf(v: QuickVerdict | null): Problem {
  if (v?.kind === "fail") return { kind: "fail", reason: v.reason, hint: v.hint };
  if (v?.kind === "ok" && v.result.country_code?.toUpperCase() === "RU") return { kind: "ru" };
  return null;
}

/*
  Шаг 1: прокси.
  Одно поле, любой формат (тот же parseProxyInput, что в разделе «Прокси»,
  и ключ из магазина). Проверка начинается сразу: по вставке и Enter без
  паузы, при наборе руками - после паузы. Итог - одной строкой:
  «Прокси работает» с флагом страны и задержкой (IP не показываем), или
  одна причина и один совет. Пока идёт проверка, главная кнопка - тихая
  «Проверяю…»: Enter и «Дальше» ждут итога и ведут дальше, только если
  прокси работает. Не прошла или прокси в России - остаёмся на шаге, дальше
  ведёт только тихая «Всё равно дальше» (быстрая проверка бывает неправа,
  настоящая будет при настройке). Схемы в строке нет и по HTTP не вышло -
  тихо пробует SOCKS5 и подставляет его. Вставили список - первый основной,
  остальные можно взять запасными. Ошибки разбора при наборе руками - после
  паузы, а не на каждом знаке.
*/
export function StepProxy({ initialUrl, restore = false, onNext, onSkipToTools, onCancel }: Props) {
  const [restored] = useState(() => (restore && initialUrl && lastSubmit?.url === initialUrl ? lastSubmit : null));
  const [input, setInput] = useState(restored?.input ?? initialUrl ?? "");
  // С чем шаг открылся («Включить снова» - прокси из настроек): пока строку не меняли,
  // вопрос «Был другой аккаунт Claude?» к месту.
  const [opened] = useState(input);
  const [swapped, setSwapped] = useState(restored?.swapped ?? false);
  const inputRef = useRef<HTMLInputElement | null>(null);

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
  const startCheck = (p: ParsedProxy, again = false): Promise<QuickCheck> => {
    let r = running.current;
    if (again || r?.url !== p.url) {
      r = { url: p.url, promise: quickCheck(p) };
      running.current = r;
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
  // Схему не указали, а прокси оказался SOCKS5: дальше идёт его адрес.
  const socksUrl = done?.socksUrl;
  const problem = problemOf(verdict);
  // Проверяем снова адрес, который не прошёл: подвал остаётся подвалом
  // провала, главная кнопка ждёт («Проверяю…»), а не ведёт дальше.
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

  // Enter раньше конца проверки: ждём её («Проверяю…»).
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
    if (!force && q && problemOf(quickVerdict(q, !!p.schemeGiven))) {
      inputRef.current?.focus();
      return;
    }
    const socks = q?.socksUrl;
    const url = socks ?? p.url;
    lastSubmit = { url, input, useBackups: useBackupsNow.current, swapped };
    onNext(url, useBackupsNow.current ? backupUrls(p, rest, !!socks) : []);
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

  return (
    <>
      <WizardTitle sub="Строку от продавца - целиком, в любом формате. Проверю её сразу.">Вставьте прокси</WizardTitle>

      <div className="mt-5">
        <label htmlFor="wizard-proxy" className="sr-only">
          Строка прокси
        </label>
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
          onBlur={settleNow}
          onKeyDown={(e) => {
            if (e.key === "Enter") primary();
          }}
          aria-invalid={unparsed}
          aria-describedby="wizard-proxy-result"
          placeholder="1.2.3.4:8000:логин:пароль или ключ из магазина"
          className={cn(
            "w-full rounded-xl border bg-vb-surface px-4 py-3 font-mono text-[14px] text-vb-fg outline-none",
            "placeholder:text-vb-silver-faint transition-colors duration-150",
            unparsed
              ? "border-vb-warn/50 focus:border-vb-warn/70"
              : "border-vb-border hover:border-vb-border-strong focus:border-vb-emerald/60",
          )}
          autoFocus
        />
      </div>

      {/* Разбор строки и итог проверки - живой ответ под полем, объявляется читалкой. */}
      <div id="wizard-proxy-result" aria-live="polite" className="mt-3 min-h-[20px]">
        {hasInput &&
          (shopKey ? (
            <div className="flex items-center gap-2.5 rounded-xl border border-vb-border bg-vb-surface px-4 py-3">
              <ShoppingBag className="h-4 w-4 shrink-0 text-vb-emerald" aria-hidden />
              <div className="min-w-0">
                <p className="text-[13px] font-medium text-vb-fg">Ключ из магазина</p>
                <p className="text-[12px] text-vb-silver-dim">По «Дальше» программа получит купленный прокси</p>
              </div>
            </div>
          ) : parsed ? (
            <div
              className={cn(
                "rounded-xl border px-4 py-3",
                needsReview && settled ? "border-vb-warn/35 bg-vb-warn/[0.05]" : "border-vb-border bg-vb-surface",
              )}
            >
              {/* Неоднозначный формат - подсказка рядом с «Поменять местами», ниже: появляясь
                  при уходе из поля, она не сдвигает кнопку из-под нажатия. */}
              {needsReview && !ambiguous && settled && (
                <p className="mb-2 text-[12px] text-vb-warn">Не до конца уверен в разборе - проверьте поля</p>
              )}
              {/* Две пары в строке и в узком окне: таблица не вырастает вдвое. */}
              <dl className="grid grid-cols-[auto_minmax(0,1fr)_auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-[12px]">
                <dt className="text-vb-silver-faint">Адрес</dt>
                <dd className="truncate font-mono text-vb-fg">{parsed.host}</dd>
                <dt className="text-vb-silver-faint">Порт</dt>
                <dd className="tnum font-mono text-vb-fg">{parsed.port}</dd>
                {parsed.username !== undefined && (
                  <>
                    <dt className="text-vb-silver-faint">Логин</dt>
                    <dd className="truncate font-mono text-vb-fg">{parsed.username}</dd>
                    <dt className="text-vb-silver-faint">Пароль</dt>
                    <dd>
                      {parsed.password ? (
                        <span className="font-mono text-vb-fg">····</span>
                      ) : (
                        <span className="text-vb-warn">пусто</span>
                      )}
                    </dd>
                  </>
                )}
              </dl>
              {ambiguous && (
                <div className="mt-2.5 flex flex-wrap items-center gap-x-3 gap-y-1">
                  <button
                    type="button"
                    onClick={() => setSwapped((v) => !v)}
                    className="flex items-center gap-1.5 rounded-lg border border-vb-border px-2.5 py-1 text-[12px] font-medium text-vb-silver transition-[background-color,border-color,transform] duration-150 hover:border-vb-border-strong hover:bg-vb-surface-2 active:scale-[0.97]"
                  >
                    <ArrowUpDown className="h-3 w-3" aria-hidden />
                    Поменять местами
                  </button>
                  {settled && (
                    <span className="text-[12px] text-vb-warn">Формат неоднозначный - проверьте, где адрес, а где логин</span>
                  )}
                </div>
              )}

              {/* Итог проверки: одна строка, у ошибки - одна причина и один совет. */}
              <div className="mt-3 min-h-[22px] border-t border-vb-border/60 pt-3">
                <AnimatePresence mode="wait" initial={false}>
                  {!verdict ? (
                    <motion.p
                      key="checking"
                      {...fade}
                      className="flex items-center gap-2 text-[13px] text-vb-silver-dim"
                    >
                      <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />
                      Проверяю…
                    </motion.p>
                  ) : problem?.kind === "fail" ? (
                    <motion.div key={problem.reason} {...fade} className="text-[13px]">
                      <p className="flex items-start gap-1.5 font-medium text-vb-warn">
                        <AlertTriangle className="mt-px h-4 w-4 shrink-0" aria-hidden />
                        {problem.reason}
                      </p>
                      <p className="mt-0.5 pl-[22px] text-[12px] text-vb-silver-dim">{problem.hint}</p>
                    </motion.div>
                  ) : problem?.kind === "ru" ? (
                    <motion.div key="ru" {...fade} className="text-[13px]">
                      <p className="flex items-start gap-1.5 font-medium text-vb-warn">
                        <AlertTriangle className="mt-px h-4 w-4 shrink-0" aria-hidden />
                        Прокси в России - Claude через него не откроется
                      </p>
                      <p className="mt-0.5 pl-[22px] text-[12px] text-vb-silver-dim">Нужен зарубежный прокси</p>
                    </motion.div>
                  ) : verdict.kind === "ok" ? (
                    <motion.div key="ok" {...fade} className="text-[13px]">
                      <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
                        <span className="flex items-center gap-1.5 font-medium text-vb-fg">
                          <Check className="h-4 w-4 text-vb-emerald" strokeWidth={2.5} aria-hidden />
                          Прокси работает
                        </span>
                        {geo?.country_code && (
                          <span className="flex items-center gap-1.5 text-vb-silver">
                            <CountryFlag code={geo.country_code} />
                            {countryName(geo.country_code) ?? geo.country_name}
                          </span>
                        )}
                        {geo?.latency_ms != null && (
                          <span className="tnum text-vb-silver-faint">{geo.latency_ms} мс</span>
                        )}
                      </p>
                      {socksUrl && <p className="mt-1 pl-[22px] text-[12px] text-vb-silver-dim">Определил: это SOCKS5-прокси</p>}
                    </motion.div>
                  ) : (
                    <motion.p key="unknown" {...fade} className="text-[12px] text-vb-silver-dim">
                      {verdict.kind === "unknown" ? verdict.text : null}
                    </motion.p>
                  )}
                </AnimatePresence>
              </div>
            </div>
          ) : !settled ? null : parseError ? (
            <p className="text-[12px] text-vb-warn">{parseError}</p>
          ) : (
            <p className="text-[12px] text-vb-warn">
              Не получилось разобрать. Подойдёт, например,{" "}
              <span className="font-mono text-vb-silver">1.2.3.4:8000:login:pass</span> или{" "}
              <span className="font-mono text-vb-silver">login:pass@1.2.3.4:8000</span>
            </p>
          ))}
      </div>

      {/* Остальные прокси из вставленного списка. */}
      {hasInput && !shopKey && backups.length > 0 && (
        <label className="mt-3 flex cursor-pointer items-start gap-2.5 rounded-lg px-1 py-1 text-[13px] text-vb-silver">
          <input
            type="checkbox"
            checked={useBackups}
            onChange={(e) => setUseBackups(e.target.checked)}
            className="mt-0.5 h-4 w-4 shrink-0 accent-[var(--color-vb-emerald)]"
          />
          <span className="min-w-0">
            {backups.length === 1
              ? "Добавить второй как запасной"
              : overflow
                ? `Добавить ещё ${backups.length} как запасные`
                : `Добавить остальные ${backups.length} как запасные`}
            <span className="block truncate font-mono text-[12px] leading-snug text-vb-silver-dim">
              {backups.map(hostPortOf).join(", ")}
            </span>
            {overflow && (
              <span className="block text-[12px] leading-snug text-vb-silver-dim">Всего в программе до 5 прокси</span>
            )}
          </span>
        </label>
      )}

      {/* Предложение из админки «в мастере» (например, купить готовый прокси). Нет - ничего. */}
      {!hasInput && <PromoBanner place="setup" className="mt-4" />}

      <WizardFooter
        left={
          <>
            <FooterLink
              onClick={() => import("@tauri-apps/plugin-opener").then((m) => m.openUrl(OWN_PROXY_GUIDE))}
              lead="Нет прокси?"
            >
              Свой за 15 минут
            </FooterLink>
            {/* Человек уже вставил строку - вопрос про другой аккаунт лишний. */}
            {onSkipToTools && (!hasInput || input === opened) && (
              <FooterLink onClick={onSkipToTools} lead="Был другой аккаунт Claude?">
                Сначала очистка
              </FooterLink>
            )}
          </>
        }
      >
        {onCancel && (
          <Button variant="ghost" onClick={onCancel}>
            Отмена
          </Button>
        )}
        {held ? (
          <>
            {/* Быстрая проверка бывает неправа: настоящая пройдёт при настройке. */}
            <Button variant="ghost" onClick={() => void submit(true)}>
              Всё равно дальше
            </Button>
            {problem?.kind !== "ru" && (
              <Button onClick={recheck} disabled={recheckingFail} aria-busy={recheckingFail}>
                {recheckingFail ? (
                  <Loader2 className="h-4 w-4 animate-spin" aria-hidden />
                ) : (
                  <RotateCw className="h-4 w-4" aria-hidden />
                )}
                {recheckingFail ? "Проверяю…" : "Проверить снова"}
              </Button>
            )}
          </>
        ) : (
          <Button
            onClick={primary}
            disabled={(!parsed && !shopKey) || ((checking || waiting) && !shopKey)}
            aria-busy={checking || waiting}
          >
            {(checking || waiting) && !shopKey ? (
              <>
                <Loader2 className="h-4 w-4 animate-spin" aria-hidden />
                Проверяю…
              </>
            ) : (
              <>
                Дальше
                <ArrowRight className="h-4 w-4" aria-hidden />
              </>
            )}
          </Button>
        )}
      </WizardFooter>
    </>
  );
}

/** Тихая ссылка подвала: вопрос серым, ответ серебром, подчёркивание - при наведении. */
function FooterLink({ lead, children, onClick }: { lead: string; children: React.ReactNode; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="group rounded text-left text-[12px] text-vb-silver-dim transition-colors hover:text-vb-silver"
    >
      {lead} <span className="text-vb-silver underline-offset-2 group-hover:underline">{children}</span>
    </button>
  );
}
