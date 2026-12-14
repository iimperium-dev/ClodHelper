import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { AlertTriangle, ArrowRight, ArrowUpDown, Check, Loader2, RotateCw, ShoppingBag } from "lucide-react";
import { Button } from "../components/Button";
import { PromoBanner } from "../components/PromoBanner";
import { CountryFlag } from "../components/CountryFlag";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { isParseReject, parseProxyInput, type ParsedProxy } from "../lib/proxyParse";
import { hostPortOf, openShopKey, shopKeyFrom } from "../lib/shopClaim";
import { backupsOf, backupUrls, quickCheck, quickVerdict, waitQuickCheck, type QuickCheck } from "../lib/wizardProxy";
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

const fade = {
  initial: { opacity: 0, y: 2 },
  animate: { opacity: 1, y: 0 },
  exit: { opacity: 0 },
  transition: { duration: 0.16 },
};

/*
  Шаг 1: прокси.
  Одно поле, любой формат (тот же parseProxyInput, что в разделе «Прокси»,
  и ключ из магазина). Проверка начинается сразу: по вставке и Enter без
  паузы, при наборе руками - после паузы. Итог - одной строкой:
  «Прокси работает» с флагом страны и задержкой (IP не показываем), или
  одна причина и один совет. Не прошла - главная кнопка «Проверить снова»,
  рядом тихая «Всё равно дальше»: быстрая проверка бывает неправа, а
  настоящая пройдёт при настройке. Схемы в строке нет и по HTTP не вышло -
  тихо пробует SOCKS5 и подставляет его, поэтому без схемы «Дальше» ждёт
  конца проверки (до 12 с). Вставили список - первый основной, остальные
  можно взять запасными.
*/
export function StepProxy({ initialUrl, restore = false, onNext, onSkipToTools, onCancel }: Props) {
  const [restored] = useState(() => (restore && initialUrl && lastSubmit?.url === initialUrl ? lastSubmit : null));
  const [input, setInput] = useState(restored?.input ?? initialUrl ?? "");
  const [swapped, setSwapped] = useState(restored?.swapped ?? false);

  // Ключ из магазина: вместо разбора - окно покупки, прокси вернётся в поле.
  const shopKey = useMemo(() => shopKeyFrom(input), [input]);
  const parsedResult = useMemo(() => (shopKey ? null : parseProxyInput(input)), [input, shopKey]);
  const parseError = isParseReject(parsedResult) ? parsedResult.error : null;
  const parsedBase: ParsedProxy | null = isParseReject(parsedResult) ? null : parsedResult;
  const parsed: ParsedProxy | null =
    parsedBase && swapped && parsedBase.alt ? parsedBase.alt : parsedBase;
  const ambiguous = !!parsedBase?.alt;
  const needsReview = ambiguous || parsed?.confidence === "low";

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
  // Строку вставили (а не набирают): проверка без паузы.
  const pasted = useRef(false);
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
    const now = pasted.current || running.current?.url === p.url;
    pasted.current = false;
    if (now) void startCheck(p);
    else timer.current = window.setTimeout(() => void startCheck(p), TYPING_PAUSE_MS);
    return () => window.clearTimeout(timer.current);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [parsed?.url]);

  const done = check.state === "done" && check.url === parsed?.url ? check.q : null;
  const verdict = done ? quickVerdict(done, !!parsed?.schemeGiven) : null;
  const geo = verdict?.kind === "ok" ? verdict.result : null;
  const isRu = geo?.country_code?.toUpperCase() === "RU";
  // Схему не указали, а прокси оказался SOCKS5: дальше идёт его адрес.
  const socksUrl = done?.socksUrl;
  const failed = verdict?.kind === "fail";

  // Вставили список: остальные - запасными (по умолчанию да, в пуле до 5).
  const [useBackups, setUseBackups] = useState(restored?.useBackups ?? true);
  const useBackupsNow = useRef(useBackups);
  useBackupsNow.current = useBackups;
  const rest = parsedBase?.rest ?? [];
  const backups = parsed ? backupUrls(parsed, rest, !!socksUrl) : [];
  const overflow = parsed ? backupsOf(parsed, rest).length > backups.length : false;

  // «Дальше» раньше конца проверки: ждём её («Проверяю…»).
  const [waiting, setWaiting] = useState(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const submit = async () => {
    if (shopKey) return openShopKey(shopKey);
    if (!parsed || waiting) return;
    const p = parsed;
    let q = done;
    // Схемы в строке нет, а проверка ещё не сказала, HTTP это или SOCKS5:
    // без неё SOCKS5-прокси ушёл бы в установку как http:// и не заработал.
    if (!q && !p.schemeGiven) {
      setWaiting(true);
      q = await waitQuickCheck(startCheck(p));
      if (!alive.current) return;
      setWaiting(false);
      if (checkUrl.current !== p.url) return;
    }
    const socks = q?.socksUrl;
    const url = socks ?? p.url;
    lastSubmit = { url, input, useBackups: useBackupsNow.current, swapped };
    onNext(url, useBackupsNow.current ? backupUrls(p, rest, !!socks) : []);
  };
  const recheck = () => {
    if (!parsed) return;
    setCheck({ state: "checking" });
    void startCheck(parsed, true);
  };
  /** Enter и главная кнопка: не прошла проверка - проверить снова, иначе дальше. */
  const primary = () => {
    if (shopKey) return void openShopKey(shopKey);
    if (!parsed) return;
    if (failed) return recheck();
    // Enter раньше конца паузы набора: проверка начинается сразу.
    if (check.state === "checking" && running.current?.url !== parsed.url) void startCheck(parsed);
    void submit();
  };
  const hasInput = !!input.trim();

  return (
    <>
      <WizardTitle sub="Строку от продавца - целиком, в любом формате. Проверю её сразу.">Вставьте прокси</WizardTitle>

      <div className="mt-5">
        <label htmlFor="wizard-proxy" className="sr-only">
          Строка прокси
        </label>
        <input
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
            setInput(e.target.value);
            setSwapped(false);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") primary();
          }}
          aria-invalid={hasInput && !parsed && !shopKey}
          aria-describedby="wizard-proxy-result"
          placeholder="1.2.3.4:8000:логин:пароль или ключ из магазина"
          className={cn(
            "w-full rounded-xl border bg-vb-surface px-4 py-3 font-mono text-[14px] text-vb-fg outline-none",
            "placeholder:text-vb-silver-faint transition-colors duration-150",
            hasInput && !parsed && !shopKey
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
                needsReview ? "border-vb-warn/35 bg-vb-warn/[0.05]" : "border-vb-border bg-vb-surface",
              )}
            >
              {needsReview && (
                <p className="mb-2 text-[12px] text-vb-warn">
                  {ambiguous
                    ? "Формат неоднозначный - проверьте, где адрес, а где логин"
                    : "Не до конца уверен в разборе - проверьте поля"}
                </p>
              )}
              <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-[12px] sm:grid-cols-[auto_1fr_auto_1fr]">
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
                <button
                  type="button"
                  onClick={() => setSwapped((v) => !v)}
                  className="mt-2.5 flex items-center gap-1.5 rounded-lg border border-vb-border px-2.5 py-1 text-[12px] font-medium text-vb-silver transition-[background-color,border-color,transform] duration-150 hover:border-vb-border-strong hover:bg-vb-surface-2 active:scale-[0.97]"
                >
                  <ArrowUpDown className="h-3 w-3" aria-hidden />
                  Поменять местами
                </button>
              )}

              {/* Итог проверки: одна строка, у ошибки - одна причина и один совет. */}
              <div className="mt-3 min-h-[22px] border-t border-vb-border/60 pt-3">
                <AnimatePresence mode="wait" initial={false}>
                  {check.state === "checking" || !verdict ? (
                    <motion.p
                      key="checking"
                      {...fade}
                      className="flex items-center gap-2 text-[13px] text-vb-silver-dim"
                    >
                      <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden />
                      Проверяю…
                    </motion.p>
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
                            {geo.country_name ?? geo.country_code}
                          </span>
                        )}
                        {geo?.latency_ms != null && (
                          <span className="tnum text-vb-silver-faint">{geo.latency_ms} мс</span>
                        )}
                      </p>
                      {socksUrl && <p className="mt-1 pl-[22px] text-[12px] text-vb-silver-dim">Определил: это SOCKS5-прокси</p>}
                      {isRu && (
                        <p className="mt-1 pl-[22px] text-[12px] text-vb-warn">
                          Этот прокси в России. Claude его не примет - нужен зарубежный.
                        </p>
                      )}
                    </motion.div>
                  ) : verdict.kind === "fail" ? (
                    <motion.div key={verdict.reason} {...fade} className="text-[13px]">
                      <p className="flex items-start gap-1.5 font-medium text-vb-warn">
                        <AlertTriangle className="mt-px h-4 w-4 shrink-0" aria-hidden />
                        {verdict.reason}
                      </p>
                      <p className="mt-0.5 pl-[22px] text-[12px] text-vb-silver-dim">{verdict.hint}</p>
                    </motion.div>
                  ) : (
                    <motion.p key="unknown" {...fade} className="text-[12px] text-vb-silver-dim">
                      {verdict.text}
                    </motion.p>
                  )}
                </AnimatePresence>
              </div>
            </div>
          ) : parseError ? (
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
            <button
              type="button"
              onClick={() =>
                import("@tauri-apps/plugin-opener").then((m) => m.openUrl(OWN_PROXY_GUIDE))
              }
              className="rounded text-[12px] text-vb-silver-dim transition-colors hover:text-vb-silver"
            >
              Нет прокси? <span className="text-vb-emerald">Свой за 15 минут</span>
            </button>
            {onSkipToTools && (
              <button
                type="button"
                onClick={onSkipToTools}
                className="rounded text-[12px] text-vb-silver-dim transition-colors hover:text-vb-silver"
              >
                Был другой аккаунт Claude? <span className="text-vb-emerald">Сначала очистка</span>
              </button>
            )}
          </>
        }
      >
        {onCancel && (
          <Button variant="ghost" onClick={onCancel}>
            Отмена
          </Button>
        )}
        {failed && !waiting ? (
          <>
            {/* Быстрая проверка бывает неправа: настоящая пройдёт при настройке. */}
            <Button variant="ghost" onClick={() => void submit()}>
              Всё равно дальше
            </Button>
            <Button onClick={recheck}>
              <RotateCw className="h-4 w-4" aria-hidden />
              Проверить снова
            </Button>
          </>
        ) : (
          <Button onClick={primary} disabled={!parsed && !shopKey} aria-busy={waiting}>
            {waiting ? (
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
