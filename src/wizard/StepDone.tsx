import { useEffect, useRef, useState } from "react";
import { AlertTriangle, ArrowLeft, ArrowRight, Globe, RotateCw, SquareTerminal } from "lucide-react";
import { checkProxy, claudeReach, shimTest } from "../lib/api";
import { causeOf } from "../lib/proxyCause";
import { hostPort, loadGeoCache, saveGeoCache } from "../lib/proxyGeo";
import { countryName } from "../lib/shopClaim";
import { AppIcon } from "../components/AppTile";
import { CountryFlag } from "../components/CountryFlag";
import { useProgramIcons } from "../components/ProgramIcon";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { PrivacyPeek } from "./PrivacyPeek";
import { TrayLegend, TrayPicture, TrayPinControl, useTrayPin } from "./TrayHint";
import { WizardReport } from "./WizardReport";
import { useFailureCause } from "./failureCause";
import { FallbackOffer } from "./FallbackOffer";
import { useRefreshWhenInstalled } from "../lib/wizardInstall";
import { DrawCheck, Spinner, WizButton, blockDelay, keepDash, rise } from "./ui";
import { ALREADY, BROWSER_ID, OPEN_FROM_APP, TERMINAL_ID, type Outcome } from "../lib/wizardChoices";
import type { AppView, PrivacyKey, ProxyCheckResult, ReachResult, ShimTestResult, WizardInstallResult } from "../lib/types";
import { cn } from "../lib/cn";
import { isWindows, osName } from "../lib/platform";

interface Props {
  result: WizardInstallResult;
  /** Что вышло на шаге «Что пустить через прокси». */
  outcomes: Outcome[];
  /** Прокси из первого шага: по нему ищем причину провала и страну выхода. */
  proxyUrl?: string | null;
  /** Страна и задержка уже видны в строке шага (фишка): в строке здоровья страну не повторяем. */
  chipShown?: boolean;
  /** Автообновление, отчёты и статистика: по умолчанию включены, человек может снять. */
  privacy: Record<PrivacyKey, boolean>;
  onPrivacy: (key: PrivacyKey, on: boolean) => void;
  /** Закончить мастер; to - на какую страницу открыть программу (по умолчанию «Обзор»). */
  onFinish: (to?: AppView) => void;
  /** «Другой прокси»: назад к первому шагу. */
  onBack?: () => void;
  /** Итог «Проверить снова»: не прошла - фишка в строке шага прячется. */
  onTest?: (ok: boolean) => void;
}

export const NOTHING_ON = "Ничего не включено. Включить можно в любой момент в «Приложениях».";

/*
  Заметка справа в списке «Через прокси идут»: без повтора «через прокси»
  (он уже в подписи списка) - только полезное. «Идёт через прокси» - пусто.
*/
export function doneNote(note: string): string {
  if (note === ALREADY) return "Включено раньше";
  if (note === OPEN_FROM_APP) return "Открывайте из Clod Helper";
  if (note === "Откроется через прокси") return "При следующем запуске";
  const t = note.replace(/\s*(?:уже\s+)?(?:идёт|идут|пойдёт|пойдут)?\s*через прокси/i, "").trim();
  return /^[а-яё]/.test(t) ? t[0].toUpperCase() + t.slice(1) : t;
}

/** Порядок появления блоков «Готово»: места постоянные, приходящие позже строки не сдвигают остальных. */
const AT = { health: 0, cause: 1, list: 2, items: 3 } as const;

/*
  Шаг 3: коротко, что включено и что всё работает. «Работает» - по
  настоящей проверке через мост (wizard_install), а не по выбранным
  переключателям. Прошла - галочки «Прокси работает» и «Сайт Claude
  открывается» (claude_reach); страна выхода - в фишке строки шага, IP не
  показываем; сайт не открывается - причина строкой ниже. Не прошла -
  причина из проверки прокси (proxies_ping) с тихой «Сообщить о проблеме»
  следом, под ней - «Другой прокси» и «Проверить снова»; ничего нового при
  этом не включалось.
  Что включено: до 4 программ - столбиком с заметкой справа, 5-6 - в две
  колонки, больше - в три. Что не включилось - одной тихой рамкой.
  Внизу, у подвала, - что будет дальше: автозапуск, значок у часов и
  «Закрепить значок», справа рисунок. Автообновление и отчёты - одна тихая
  строка слева в подвале на всех экранах «Готово», переключатели - в листе
  по нажатию. 700x580 и 600x520 - без прокрутки.
*/
export function StepDone({ result, outcomes, proxyUrl, chipShown, privacy, onPrivacy, onFinish, onBack, onTest }: Props) {
  // Мост и его автозапуск только что поставлены: «Обзор» после «Готово» - со свежим статусом.
  useRefreshWhenInstalled(result);
  const [test, setTest] = useState<ShimTestResult>(result.test);
  const [rechecking, setRechecking] = useState(false);
  // Каждая проверка заново ищет причину и заново спрашивает сайт Claude.
  const [attempt, setAttempt] = useState(0);
  const ok = test.ok;
  // Напрямую прокси не отвечает, а через VPN отвечает: можно включить запасной путь.
  const offer = ok ? null : (result.fallback_offer ?? null);
  const cause = useFailureCause(!ok, proxyUrl ?? null, test.error, attempt, !!offer);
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
  const on = outcomes.filter((o) => o.ok);
  const missed = outcomes.filter((o) => !o.ok);
  const tray = useTrayPin();
  const finishRef = useRef<HTMLButtonElement | null>(null);
  const icons = useProgramIcons(on.map((o) => o.location));

  const recheck = async () => {
    if (rechecking) return;
    setRechecking(true);
    const r = await shimTest().catch((e) => ({ ok: false, error: String(e) }) as ShimTestResult);
    setTest(r);
    onTest?.(r.ok);
    setAttempt((a) => a + 1);
    setRechecking(false);
  };

  const needOther = !ok || reachBad;
  const title = !ok
    ? "Прокси не прошёл проверку"
    : reachBad || missed.length
      ? "Почти готово"
      : on.length
        ? "Всё работает"
        : "Clod Helper готов";
  // В отчёт - причина, а пока её ищем - ответ самой проверки.
  const reportText = !ok
    ? `Мастер: проверка через мост не прошла. ${cause ?? test.error ?? ""}`
    : reachBad
      ? `Мастер: сайт Claude через прокси не открывается. ${reachText ?? ""}`
      : `Мастер: не включилось: ${missed.map((m) => `${m.name} - ${m.note}`).join("; ")}`;
  const browserLater = on.some((o) => o.id === BROWSER_ID && /перезапуск/.test(o.note));
  // Сколько колонок у списка: заметки справа помещаются, только пока программ не больше четырёх.
  const cols = on.length <= 4 ? 1 : on.length <= 6 ? 2 : 3;
  // Блоки после списка - следом за его последней строкой.
  const after = AT.items + on.length;
  // «Сообщить о проблеме» - тихой ссылкой сразу за причиной, как в рамке «Не включилось».
  const report = <WizardReport text={reportText.trim()} />;

  return (
    <>
      <WizardTitle
        id="wizard-done-title"
        tone={!ok ? "warn" : undefined}
        sub={
          !ok ? (
            cause ? (
              <>
                {cause} {report}
              </>
            ) : (
              "Ищу причину…"
            )
          ) : undefined
        }
      >
        {title}
      </WizardTitle>

      {ok && <Health geo={chipShown ? null : geo} reach={reach} />}

      {/* Не вышло: под причиной (подзаголовок или строка про сайт Claude) - что с этим делать.
          Подвал при этом тот же, что у успеха: слева приватность, справа «Открыть Clod Helper». */}
      {needOther && (
        <div {...rise(blockDelay(AT.cause))} className="wz-in">
          {reachText && (
            <p className="mt-1 max-w-[62ch] pl-[23px] text-[12.5px] leading-[1.5] text-vb-silver-dim [text-wrap:pretty]">
              {reachText} {report}
            </p>
          )}
          {/* Запасной путь: включается только этой кнопкой, потом - та же «Проверить снова». */}
          {offer && <FallbackOffer offer={offer} onEnabled={recheck} at={blockDelay(AT.cause)} className="mt-3.5" />}
          <div className={cn("mt-3.5 flex flex-wrap items-center gap-2", reachText && "pl-[23px]")}>
            {onBack && (
              <WizButton size="sm" variant="secondary" onClick={onBack} disabled={rechecking}>
                <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
                Другой прокси
              </WizButton>
            )}
            {/* soft, а не disabled: фокус остаётся на кнопке, пока идёт проверка. */}
            <WizButton size="sm" variant="secondary" onClick={() => void recheck()} soft={rechecking} aria-busy={rechecking}>
              {rechecking ? <Spinner size={13} /> : <RotateCw className="h-3.5 w-3.5" aria-hidden />}
              Проверить снова
            </WizButton>
          </div>
        </div>
      )}

      {/* В узком окне (600x520) отступы плотнее: девять программ и рамка «Не включилось» без прокрутки. */}
      <section aria-label="Что включено" className="mt-[22px] max-[639px]:mt-4">
        {on.length ? (
          <>
            <p
              {...rise(blockDelay(AT.list))}
              className={cn("wz-in", ok ? "text-[12px] text-vb-silver-faint" : "text-[13px] text-vb-silver-dim")}
            >
              {/* Проверка не прошла: включённое раньше заработает, когда заработает прокси. */}
              {ok ? "Через прокси идут" : "Включено, заработает с рабочим прокси"}
            </p>
            <ul
              className={cn(
                "mt-1.5",
                cols === 1 ? "flex flex-col" : cols === 2 ? "grid grid-cols-2 gap-x-6" : "grid grid-cols-3 gap-x-5",
              )}
            >
              {on.map((o, i) => {
                const note = cols === 1 && !(o.id === BROWSER_ID && browserLater) ? keepDash(doneNote(o.note)) : "";
                // Три колонки: «Claude Code и терминал» не помещается - коротко, полное имя в подсказке и для читалки.
                const short = cols === 3 && o.id === TERMINAL_ID ? "Claude Code" : null;
                return (
                  <li
                    key={o.id}
                    {...rise(blockDelay(AT.items + i))}
                    className="wz-in flex h-[30px] min-w-0 items-center gap-2.5 max-[639px]:h-[28px]"
                  >
                    <ItemIcon o={o} icon={o.location ? (icons[o.location] ?? undefined) : undefined} />
                    <span title={cols > 1 ? o.name : undefined} className="truncate text-[13.5px] text-vb-fg">
                      {short ? (
                        <>
                          <span aria-hidden>{short}</span>
                          <span className="sr-only">{o.name}</span>
                        </>
                      ) : (
                        o.name
                      )}
                    </span>
                    {note && (
                      <span title={note} className="ml-auto min-w-0 truncate pl-4 text-[12px] text-vb-silver-faint">
                        {note}
                      </span>
                    )}
                  </li>
                );
              })}
            </ul>
            {browserLater && (
              <p {...rise(blockDelay(after))} className="wz-in mt-1 text-[12px] text-vb-silver-dim">
                Выбранные браузеры подхватят прокси после перезапуска
              </p>
            )}
          </>
        ) : (
          <div {...rise(blockDelay(AT.list))} className="wz-in flex flex-wrap items-center gap-x-3 gap-y-2">
            {/* Не вышло - эта строка второстепенна: тише причины над ней. */}
            <p className={needOther ? "text-[13px] leading-[1.5] text-vb-silver-dim" : "text-[14px] leading-relaxed text-vb-silver"}>
              {NOTHING_ON}
            </p>
            {/* Рядом с рамкой «Не включилось» своя «Открыть» - вторая кнопка была бы лишней. */}
            {!needOther && missed.length === 0 && (
              <WizButton size="sm" variant="secondary" onClick={() => onFinish("apps")}>
                Открыть «Приложения»
              </WizButton>
            )}
          </div>
        )}
        {missed.length > 0 && (
          <Missed missed={missed} onOpen={onFinish} report={needOther ? null : reportText.trim()} at={blockDelay(after + 1)} />
        )}
      </section>

      {/* Что будет дальше - внизу, у подвала. */}
      <div aria-hidden className="min-h-5 flex-1 max-[639px]:min-h-3" />

      {/* Не вышло - экран о причине: значок в трее покажем, когда всё заработает. */}
      {!needOther && (
        <div
          {...rise(blockDelay(after + 2))}
          className="wz-in flex items-center gap-5 border-t border-vb-border/62 pt-3.5 max-[639px]:pt-2.5"
        >
          <div className="min-w-0 flex-1">
            <p className="text-[13px] leading-[18px] text-vb-silver">Clod Helper включается сам при входе в {osName}</p>
            <TrayLegend />
            {/* Windows: тихая «Закрепить значок». Где прячется значок, показывает рисунок справа. */}
            {isWindows && (
              <div className="mt-1.5 max-[639px]:mt-1">
                <TrayPinControl pin={tray.pin} run={tray.run} msg={tray.msg} onGone={() => finishRef.current?.focus()} />
              </div>
            )}
          </div>
          {/* Рисунок угла панели задач или строки меню - справа, по центру блока. В узком окне (600 px) рисунка нет. */}
          <div className="shrink-0 max-[639px]:hidden">
            <TrayPicture mac={!isWindows} />
          </div>
        </div>
      )}

      <WizardFooter left={<PrivacyPeek values={privacy} onChange={onPrivacy} />}>
        {/* Фокус - здесь (Enter закрывает мастер); итог экрана читалка слышит в описании кнопки. */}
        <WizButton
          ref={finishRef}
          onClick={() => onFinish()}
          autoFocus
          aria-describedby="wizard-done-title wizard-done-title-sub wizard-done-health"
        >
          Открыть Clod Helper
          <ArrowRight className="h-4 w-4" aria-hidden />
        </WizButton>
      </WizardFooter>
    </>
  );
}

/**
 * Что не включилось - одной тихой рамкой: где включить (браузер - в «Сайтах»,
 * остальное - в «Приложениях»), «Открыть» и «Сообщить о проблеме».
 */
function Missed({
  missed,
  onOpen,
  report,
  at,
}: {
  missed: Outcome[];
  onOpen: (to: AppView) => void;
  report: string | null;
  /** Когда появиться: следом за списком включённого. */
  at: number;
}) {
  const sites = missed.filter((m) => m.id === BROWSER_ID).length;
  const where = sites === missed.length ? "«Сайтах»" : sites ? "«Приложениях» и «Сайтах»" : "«Приложениях»";
  const to: AppView = sites === missed.length ? "sites" : "apps";
  return (
    <div
      {...rise(at)}
      className="wz-in mt-3 flex items-center gap-3 rounded-[10px] border border-vb-border px-3 py-2 max-[639px]:mt-2 max-[639px]:py-1.5"
    >
      <AlertTriangle className="h-[15px] w-[15px] shrink-0 text-vb-warn" strokeWidth={2} aria-hidden />
      <p className="min-w-0 flex-1 text-[12.5px] leading-snug text-vb-silver">
        Не включилось: {missed.map((m) => m.name).join(", ")}. Включить можно в {where}.
        {report && (
          <>
            {" "}
            <WizardReport text={report} />
          </>
        )}
      </p>
      <WizButton size="sm" variant="secondary" onClick={() => onOpen(to)}>
        Открыть
      </WizButton>
    </div>
  );
}

/*
  Строка здоровья: прокси на связи и открывается ли сайт Claude - галочки
  рисуются по очереди. Страна - только если её нет в фишке строки шага. Без IP.
*/
function Health({ geo, reach }: { geo: ProxyCheckResult | null; reach: ReachResult | "unknown" | null }) {
  return (
    <div
      id="wizard-done-health"
      role="status"
      {...rise(blockDelay(AT.health))}
      className="wz-in mt-3 flex flex-wrap items-center gap-x-5 gap-y-1 text-[13.5px] text-vb-silver"
    >
      <span className="flex items-center gap-2">
        <DrawCheck size={15} delay={200} />
        Прокси работает
      </span>
      {geo?.country_code && (
        <span className="flex items-center gap-1.5 text-vb-silver-dim [&_img]:!h-[11px] [&_img]:!w-[15px]">
          {/* Флаг - к названию страны: читалка слышит только страну. */}
          <span aria-hidden className="flex">
            <CountryFlag code={geo.country_code} />
          </span>
          {countryName(geo.country_code) ?? geo.country_name}
        </span>
      )}
      {/* Проверить не вышло - не пугаем и не выдумываем успех: просто молчим. */}
      {reach !== "unknown" &&
        (reach === null ? (
          <span className="flex items-center gap-2 text-vb-silver-dim">
            <Spinner size={13} />
            Проверяю сайт Claude…
          </span>
        ) : reach.ok ? (
          <span className="flex items-center gap-2">
            <DrawCheck size={15} delay={260} />
            Сайт Claude открывается
          </span>
        ) : (
          <span className="flex items-center gap-2">
            <AlertTriangle className="h-[15px] w-[15px] text-vb-warn" strokeWidth={2} aria-hidden />
            Сайт Claude не открывается
          </span>
        ))}
    </div>
  );
}

function ItemIcon({ o, icon }: { o: Outcome; icon?: string }) {
  if (o.glyph) {
    const G = o.glyph === "terminal" ? SquareTerminal : Globe;
    return (
      <span className="flex h-[22px] w-[22px] shrink-0 items-center justify-center rounded-[22%] bg-vb-surface-2 text-vb-silver shadow-[inset_0_0_0_1px_var(--color-vb-border)]">
        <G className="h-3 w-3" aria-hidden />
      </span>
    );
  }
  return <AppIcon name={o.name} icon={icon} size={22} />;
}

/** Открывается ли сайт Claude через мост. null - ещё проверяем, "unknown" - проверить не вышло. */
function useClaudeReach(enabled: boolean, attempt: number) {
  const [reach, setReach] = useState<ReachResult | "unknown" | null>(null);
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    setReach(null);
    // Команды нет или она упала - не пугаем и не выдумываем успех: просто не показываем.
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
