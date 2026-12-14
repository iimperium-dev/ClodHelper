import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { AlertTriangle, ArrowRight, ArrowUpDown, Loader2, ShoppingBag } from "lucide-react";
import { Button } from "../components/Button";
import { PromoBanner } from "../components/PromoBanner";
import { CountryFlag } from "../components/CountryFlag";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { isParseReject, parseProxyInput, type ParsedProxy } from "../lib/proxyParse";
import { hostPortOf, openShopKey, shopKeyFrom } from "../lib/shopClaim";
import { backupsOf, backupUrls, quickCheck, quickCheckNote, waitQuickCheck, type QuickCheck } from "../lib/wizardProxy";
import { cn } from "../lib/cn";

/** Инструкция «Свой прокси» на сайте проекта. */
const OWN_PROXY_GUIDE = "https://clodhelper.com/proxy/";

/**
 * Что было в поле по «Дальше». Вернулись с установки («Другой прокси») с тем
 * же адресом - в поле снова исходная строка: без схемы SOCKS5 определится
 * заново, запасные из списка и выбор «Поменять местами» на месте.
 */
let lastSubmit: { url: string; input: string; useBackups: boolean; swapped: boolean } | null = null;

interface Props {
  initialUrl: string | null;
  /** Вернулись кнопкой «Другой прокси» в том же проходе мастера: прежняя строка в поле.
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
  initial: { opacity: 0 },
  animate: { opacity: 1 },
  exit: { opacity: 0 },
  transition: { duration: 0.16 },
};

/*
  Шаг 1: умный ввод прокси.
  Парсер - тот же parseProxyInput, что в разделе «Прокси» (любые форматы
  шопов, эскалация при неоднозначности). Гео-проверка информативная, НЕ
  блокирует «Дальше»: настоящая проверка соединения - на шаге настройки.
  Но причину она называет: неверный пароль, закрытый порт, таймаут. Схемы в
  строке нет и по HTTP не вышло - тихо пробует SOCKS5 и подставляет его.
  Поэтому без схемы «Дальше» до конца проверки ждёт её (до 12 с).
  Вставили список - первый прокси основной, остальные можно взять запасными.
  Enter в поле = «Дальше». Ссылки «Нет прокси?» и «Сначала очистка» - тихо
  в подвале слева, чтобы не спорить с полем ввода.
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

  // Гео-проверка с дебаунсом; устаревший ответ не применяем.
  const [check, setCheck] = useState<
    { state: "idle" } | { state: "checking" } | { state: "done"; url: string; q: QuickCheck }
  >({ state: "idle" });
  const checkUrl = useRef<string | null>(null);
  // Идущая проверка: «Дальше» до её конца ждёт её, а не запускает вторую.
  const running = useRef<{ url: string; promise: Promise<QuickCheck> } | null>(null);
  const startCheck = (p: ParsedProxy): Promise<QuickCheck> => {
    let r = running.current;
    if (r?.url !== p.url) {
      r = { url: p.url, promise: quickCheck(p) };
      running.current = r;
    }
    void r.promise.then((q) => {
      if (checkUrl.current === p.url) setCheck({ state: "done", url: p.url, q });
    });
    return r.promise;
  };
  useEffect(() => {
    if (!parsed) {
      checkUrl.current = null;
      setCheck({ state: "idle" });
      return;
    }
    const p = parsed;
    checkUrl.current = p.url;
    setCheck({ state: "checking" });
    const t = window.setTimeout(() => void startCheck(p), 700);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [parsed?.url]);

  const done = check.state === "done" && check.url === parsed?.url ? check.q : null;
  const geo = done?.result ?? null;
  const isRu = geo?.country_code?.toUpperCase() === "RU";
  // Схему не указали, а прокси оказался SOCKS5: дальше идёт его адрес.
  const socksUrl = done?.socksUrl;
  const note = done ? quickCheckNote(done, !!parsed?.schemeGiven) : null;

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
  const hasInput = !!input.trim();

  return (
    <>
      <WizardTitle sub="Строку от продавца - целиком, в любом формате. Дальше всё настроится само.">
        Вставьте прокси
      </WizardTitle>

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
          onChange={(e) => {
            setInput(e.target.value);
            setSwapped(false);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") void submit();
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

      {/* Разбор строки - живой ответ под полем, объявляется читалкой. */}
      <div id="wizard-proxy-result" aria-live="polite" className="mt-3 min-h-[20px]">
        {hasInput &&
          (shopKey ? (
            <div className="flex items-center gap-2.5 rounded-xl border border-vb-emerald/30 bg-vb-emerald/[0.05] px-4 py-3">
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

              {/* Гео-строка: информация, не блокировка */}
              <div className="mt-2.5 flex min-h-[20px] items-center border-t border-vb-border/60 pt-2.5">
                <AnimatePresence mode="wait" initial={false}>
                  {check.state === "checking" ? (
                    <motion.div key="checking" {...fade} className="flex items-center gap-2 text-[12px] text-vb-silver-dim">
                      <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
                      Проверяю, где он находится…
                    </motion.div>
                  ) : geo?.country_code ? (
                    <motion.div key="geo" {...fade} className="text-[12px]">
                      <div className="flex items-center gap-2 text-vb-silver">
                        <CountryFlag code={geo.country_code} />
                        {geo.country_name ?? geo.country_code}
                        {geo.latency_ms != null && (
                          <span className="tnum text-vb-silver-faint">· {geo.latency_ms} мс</span>
                        )}
                      </div>
                      {socksUrl && <p className="mt-1 text-vb-silver-dim">Определил: это SOCKS5-прокси</p>}
                    </motion.div>
                  ) : note ? (
                    <motion.div
                      key={note.text}
                      {...fade}
                      className={cn("text-[12px]", note.warn ? "text-vb-warn" : "text-vb-silver-dim")}
                    >
                      {note.text}
                    </motion.div>
                  ) : null}
                </AnimatePresence>
              </div>
              {isRu && (
                <div className="mt-2 flex items-start gap-2 rounded-lg border border-vb-warn/30 bg-vb-warn/5 px-3 py-2 text-[12px] text-vb-warn">
                  <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden />
                  Этот прокси в России. Claude его не примет - нужен зарубежный.
                </div>
              )}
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
        <Button onClick={() => void submit()} disabled={!parsed && !shopKey} aria-busy={waiting}>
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
      </WizardFooter>
    </>
  );
}
