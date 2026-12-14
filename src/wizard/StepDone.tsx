import { useEffect, useRef, useState } from "react";
import { AlertTriangle, ArrowRight, Globe, RotateCw, SquareTerminal } from "lucide-react";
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
import { BackLink, DrawCheck, Spinner, WizButton, blockDelay, keepDash, rise } from "./ui";
import { BROWSER_ID, type Outcome } from "../lib/wizardChoices";
import type { AppView, PrivacyKey, ProxyCheckResult, ReachResult, ShimTestResult, WizardInstallResult } from "../lib/types";
import { cn } from "../lib/cn";
import { isMac, osName } from "../lib/platform";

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
}

export const NOTHING_ON = "Ничего не включено. Включить можно в любой момент в «Приложениях».";

/*
  Шаг 3: коротко, что включено и что всё работает. «Работает» - по
  настоящей проверке через мост (wizard_install), а не по выбранным
  переключателям. Прошла - галочки «Прокси работает» и «Сайт Claude
  открывается» (claude_reach); страна выхода - в фишке строки шага, IP не
  показываем; сайт не открывается - причина строкой ниже. Не прошла -
  причина из проверки прокси (proxies_ping) и «Другой прокси», «Проверить
  снова», «Сообщить о проблеме»; ничего нового при этом не включалось.
  Что включено: до 4 программ - столбиком с заметкой справа, 5-6 - в две
  колонки, больше - в три. Что не включилось - одной тихой рамкой.
  Внизу, у подвала, - что будет дальше: автозапуск, значок у часов и
  «Закрепить значок». Автообновление и отчёты - одна тихая строка в
  подвале, переключатели - в листе по нажатию. 700x580 и 600x520 - без
  прокрутки.
*/
export function StepDone({ result, outcomes, proxyUrl, chipShown, privacy, onPrivacy, onFinish, onBack }: Props) {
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
  const on = outcomes.filter((o) => o.ok);
  const missed = outcomes.filter((o) => !o.ok);
  const tray = useTrayPin();
  const finishRef = useRef<HTMLButtonElement | null>(null);
  const icons = useProgramIcons(on.map((o) => o.location));

  const recheck = async () => {
    setRechecking(true);
    const r = await shimTest().catch((e) => ({ ok: false, error: String(e) }) as ShimTestResult);
    setTest(r);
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

  return (
    <>
      <WizardTitle tone={!ok ? "warn" : undefined} sub={!ok ? (cause ?? "Ищу причину…") : undefined}>
        {title}
      </WizardTitle>

      {ok && <Health geo={chipShown ? null : geo} reach={reach} />}
      {/* Сначала строка здоровья, под ней - почему сайт Claude не открывается. */}
      {reachText && (
        <p className="wz-fade mt-1 max-w-[62ch] pl-[23px] text-[12.5px] leading-snug text-vb-silver-dim">{reachText}</p>
      )}

      {/* В узком окне (600x520) отступы плотнее: девять программ и рамка «Не включилось» без прокрутки. */}
      <section aria-label="Что включено" className="mt-[22px] max-[639px]:mt-4">
        {on.length ? (
          <>
            <p {...rise(blockDelay(1))} className="wz-in text-[12px] text-vb-silver-faint">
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
                const note = cols === 1 && !(o.id === BROWSER_ID && browserLater) ? keepDash(o.note) : "";
                return (
                  <li
                    key={o.id}
                    {...rise(blockDelay(2 + i))}
                    className="wz-in flex h-[30px] min-w-0 items-center gap-2.5 max-[639px]:h-[28px]"
                  >
                    <ItemIcon o={o} icon={o.location ? (icons[o.location] ?? undefined) : undefined} />
                    <span title={cols > 1 ? o.name : undefined} className="truncate text-[13.5px] text-vb-fg">
                      {o.name}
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
              <p className="mt-1 text-[12px] text-vb-silver-dim">Выбранные браузеры подхватят прокси после перезапуска</p>
            )}
          </>
        ) : (
          <div {...rise(blockDelay(1))} className="wz-in flex flex-wrap items-center gap-x-3 gap-y-2">
            <p className="text-[14px] leading-relaxed text-vb-silver">{NOTHING_ON}</p>
            {!needOther && (
              <WizButton size="sm" variant="secondary" onClick={() => onFinish("apps")}>
                Открыть «Приложения»
              </WizButton>
            )}
          </div>
        )}
        {missed.length > 0 && (
          <Missed missed={missed} onOpen={onFinish} report={needOther ? null : reportText.trim()} />
        )}
      </section>

      {/* Что будет дальше - внизу, у подвала. */}
      <div aria-hidden className="min-h-5 flex-1 max-[639px]:min-h-3" />

      {/* Не вышло - экран о причине: значок в трее покажем, когда всё заработает. */}
      {!needOther ? (
        <div {...rise(blockDelay(3 + on.length))} className="wz-in border-t border-vb-border/62 pt-3.5 max-[639px]:pt-2.5">
          <div className="flex items-start gap-5">
            <div className="min-w-0 flex-1">
              <p className="text-[13px] leading-[18px] text-vb-silver">Clod Helper включается сам при входе в {osName}</p>
              <TrayLegend />
            </div>
            {/* macOS: рисунок строки меню - справа от текста. В узком окне (600 px) рисунка нет. */}
            {isMac && (
              <div className="shrink-0 pt-0.5 max-[639px]:hidden">
                <TrayPicture mac />
              </div>
            )}
          </div>
          {/* Windows: «Закрепить значок» и рисунок угла панели задач - одной строкой. */}
          {!isMac && (
            <div className="mt-2 flex items-center justify-between gap-5 max-[639px]:mt-1.5">
              <TrayPinControl pin={tray.pin} run={tray.run} msg={tray.msg} onGone={() => finishRef.current?.focus()} />
              <div className="shrink-0 max-[639px]:hidden">
                <TrayPicture mac={false} />
              </div>
            </div>
          )}
        </div>
      ) : (
        // Подвал занят «Другой прокси» и «Сообщить о проблеме»: строка приватности - над ним.
        <PrivacyPeek values={privacy} onChange={onPrivacy} className="wz-fade self-start" />
      )}

      <WizardFooter
        left={
          needOther && onBack ? (
            <>
              <BackLink onClick={onBack} disabled={rechecking}>
                Другой прокси
              </BackLink>
              <WizardReport text={reportText.trim()} />
            </>
          ) : needOther ? null : (
            <PrivacyPeek values={privacy} onChange={onPrivacy} />
          )
        }
      >
        {needOther && (
          <WizButton variant="secondary" onClick={() => void recheck()} disabled={rechecking} aria-busy={rechecking}>
            {rechecking ? <Spinner size={15} /> : <RotateCw className="h-4 w-4" aria-hidden />}
            Проверить снова
          </WizButton>
        )}
        <WizButton ref={finishRef} onClick={() => onFinish()} autoFocus>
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
function Missed({ missed, onOpen, report }: { missed: Outcome[]; onOpen: (to: AppView) => void; report: string | null }) {
  const sites = missed.filter((m) => m.id === BROWSER_ID).length;
  const where = sites === missed.length ? "«Сайтах»" : sites ? "«Приложениях» и «Сайтах»" : "«Приложениях»";
  const to: AppView = sites === missed.length ? "sites" : "apps";
  return (
    <div className="wz-fade mt-3 flex items-center gap-3 rounded-[10px] border border-vb-border px-3 py-2 max-[639px]:mt-2 max-[639px]:py-1.5">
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
      role="status"
      {...rise(blockDelay(0))}
      className="wz-in mt-3 flex flex-wrap items-center gap-x-5 gap-y-1 text-[13.5px] text-vb-silver"
    >
      <span className="flex items-center gap-2">
        <DrawCheck size={15} delay={200} />
        Прокси работает
      </span>
      {geo?.country_code && (
        <span className="flex items-center gap-1.5 text-vb-silver-dim [&_img]:!h-[11px] [&_img]:!w-[15px]">
          <CountryFlag code={geo.country_code} />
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
