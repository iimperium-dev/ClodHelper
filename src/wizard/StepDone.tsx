import { useEffect, useRef, useState } from "react";
import { AlertTriangle, ArrowLeft, ArrowRight, Check, Globe, Loader2, RotateCw, SquareTerminal } from "lucide-react";
import { checkProxy, claudeReach, shimTest } from "../lib/api";
import { causeOf } from "../lib/proxyCause";
import { hostPort, loadGeoCache, saveGeoCache } from "../lib/proxyGeo";
import { countryName } from "../lib/shopClaim";
import { AppIcon } from "../components/AppTile";
import { Button } from "../components/Button";
import { CountryFlag } from "../components/CountryFlag";
import { PrivacySwitches } from "../components/PrivacySwitches";
import { useProgramIcons } from "../components/ProgramIcon";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { TrayLegend, TrayPicture, TrayPinControl, useTrayPin } from "./TrayHint";
import { WizardReport } from "./WizardReport";
import { useFailureCause } from "./failureCause";
import { useRefreshWhenInstalled } from "../lib/wizardInstall";
import { BROWSER_ID, type Outcome } from "../lib/wizardChoices";
import type { AppView, PrivacyKey, ProxyCheckResult, ReachResult, ShimTestResult, WizardInstallResult } from "../lib/types";
import { isMac, osName } from "../lib/platform";

interface Props {
  result: WizardInstallResult;
  /** Что вышло на шаге «Что пустить через прокси». */
  outcomes: Outcome[];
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

export const NOTHING_ON = "Ничего не включено. Включить можно в любой момент в «Приложениях».";

/*
  Шаг 3: коротко, что включено и что всё работает. «Работает» - по
  настоящей проверке через мост (wizard_install), а не по выбранным
  переключателям. Прошла - строка «Прокси работает», флаг страны выхода и
  открывается ли сайт Claude (claude_reach), IP не показываем; сайт не
  открывается - причина строкой ниже. Не прошла - причина из проверки прокси
  (proxies_ping) и «Другой прокси», «Проверить снова», «Сообщить о проблеме»;
  ничего нового при этом не включалось (шаг выбора ждёт рабочий прокси).
  Что не включилось на прошлом шаге - одной рамкой: где включить и
  «Сообщить о проблеме». Здесь же - три тихих переключателя (автообновление,
  отчёты, статистика). Окна 700x580 и 600x520 - без прокрутки.
*/
export function StepDone({ result, outcomes, proxyUrl, privacy, onPrivacy, onFinish, onBack }: Props) {
  // Мост и его автозапуск только что поставлены: «Обзор» после «Готово» - со свежим статусом.
  useRefreshWhenInstalled(result);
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

  return (
    <>
      <WizardTitle tone={!ok ? "warn" : undefined} sub={!ok ? (cause ?? "Ищу причину…") : undefined}>
        {title}
      </WizardTitle>

      {ok && <Health geo={geo} reach={reach} />}
      {/* Сначала строка здоровья, под ней - почему сайт Claude не открывается. */}
      {reachText && <p className="mt-1 max-w-[62ch] text-[12px] leading-snug text-vb-silver-dim">{reachText}</p>}

      {/* В узком окне (600x520) отступы плотнее: девять программ и рамка «Не включилось» без прокрутки. */}
      <section aria-label="Что включено" className="mt-4 max-[639px]:mt-3">
        {on.length ? (
          <>
            <p className="text-[12px] text-vb-silver-dim">
              {/* Проверка не прошла: включённое раньше заработает, когда заработает прокси. */}
              {ok ? "Через прокси идут" : "Включено, заработает с рабочим прокси"}
            </p>
            {/* Строкой с переносом: девять программ занимают две строки и на 600x520. */}
            <ul className="mt-1.5 flex flex-wrap gap-x-4 gap-y-1.5">
              {on.map((o) => (
                <li key={o.id} className="flex min-w-0 max-w-full items-center gap-2 text-[13px] text-vb-fg">
                  <ItemIcon o={o} icon={o.location ? (icons[o.location] ?? undefined) : undefined} />
                  <span className="truncate">{o.name}</span>
                </li>
              ))}
            </ul>
            {browserLater && (
              <p className="mt-1.5 text-[12px] text-vb-silver-dim">Выбранные браузеры подхватят прокси после перезапуска</p>
            )}
          </>
        ) : (
          <p className="text-[13px] leading-relaxed text-vb-silver">{NOTHING_ON}</p>
        )}
        {missed.length > 0 && (
          <Missed missed={missed} onOpen={onFinish} report={needOther ? null : reportText.trim()} />
        )}
      </section>

      {/* Не вышло - экран о причине: значок в трее покажем, когда всё заработает. */}
      {!needOther && (
        <div className="mt-4 flex items-center gap-3 border-t border-vb-border/60 pt-3 max-[639px]:mt-2.5 max-[639px]:pt-2">
          <div className="min-w-0 flex-1 text-[13px] leading-snug text-vb-silver">
            Clod Helper включается сам при входе в {osName}
            {/* В узком окне (600 px) - только эта строка: «Готово» без прокрутки. */}
            <div className="max-[639px]:hidden">
              <TrayLegend />
            </div>
          </div>
          <div className="shrink-0 max-[639px]:hidden">
            <TrayPicture mac={isMac} />
          </div>
        </div>
      )}

      <div className="mt-3 border-t border-vb-border/60 pt-2.5 max-[639px]:mt-2 max-[639px]:pt-1.5">
        <PrivacySwitches quiet idPrefix="wizard" values={privacy} onChange={onPrivacy} />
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
            <TrayPinControl pin={tray.pin} run={tray.run} msg={tray.msg} onGone={() => finishRef.current?.focus()} />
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

/**
 * Что не включилось - одной рамкой: где включить (браузер - в «Сайтах»,
 * остальное - в «Приложениях»), «Открыть» и «Сообщить о проблеме».
 */
function Missed({ missed, onOpen, report }: { missed: Outcome[]; onOpen: (to: AppView) => void; report: string | null }) {
  const sites = missed.filter((m) => m.id === BROWSER_ID).length;
  const where = sites === missed.length ? "«Сайтах»" : sites ? "«Приложениях» и «Сайтах»" : "«Приложениях»";
  const to: AppView = sites === missed.length ? "sites" : "apps";
  return (
    <div className="mt-3 flex items-center gap-3 rounded-lg border border-vb-warn/25 bg-vb-warn/[0.05] px-3 py-2 max-[639px]:mt-2 max-[639px]:py-1.5">
      <AlertTriangle className="h-4 w-4 shrink-0 text-vb-warn" aria-hidden />
      <p className="min-w-0 flex-1 text-[12px] leading-snug text-vb-silver">
        Не включилось: {missed.map((m) => m.name).join(", ")}. Включить можно в {where}.
        {report && (
          <>
            {" "}
            <WizardReport text={report} />
          </>
        )}
      </p>
      <Button size="sm" variant="secondary" onClick={() => onOpen(to)}>
        Открыть
      </Button>
    </div>
  );
}

/** Одна строка «работает»: прокси на связи, страна выхода, открывается ли сайт Claude. Без IP. */
function Health({ geo, reach }: { geo: ProxyCheckResult | null; reach: ReachResult | "unknown" | null }) {
  return (
    <p className="mt-2 flex flex-wrap items-center gap-x-2 gap-y-1 text-[12px] text-vb-silver" role="status">
      <span className="flex items-center gap-1.5">
        <span aria-hidden className="h-1.5 w-1.5 rounded-full bg-vb-emerald" />
        Прокси работает
      </span>
      {geo?.country_code && (
        <span className="flex items-center gap-1.5 text-vb-silver-dim">
          <CountryFlag code={geo.country_code} />
          {countryName(geo.country_code) ?? geo.country_name}
        </span>
      )}
      {/* Проверить не вышло - не пугаем и не выдумываем успех: просто молчим. */}
      {reach !== "unknown" && (
        <span className="flex items-center gap-1.5 text-vb-silver-dim">
          <span aria-hidden className="text-vb-silver-faint">·</span>
          {reach === null ? (
            <>
              <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
              Проверяю сайт Claude…
            </>
          ) : reach.ok ? (
            <>
              <Check className="h-3.5 w-3.5 text-vb-emerald" aria-hidden />
              Сайт Claude открывается
            </>
          ) : (
            <>
              <AlertTriangle className="h-3.5 w-3.5 text-vb-warn" aria-hidden />
              Сайт Claude не открывается
            </>
          )}
        </span>
      )}
    </p>
  );
}

function ItemIcon({ o, icon }: { o: Outcome; icon?: string }) {
  if (o.glyph) {
    const G = o.glyph === "terminal" ? SquareTerminal : Globe;
    return (
      <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-[22%] bg-vb-surface-2 text-vb-silver">
        <G className="h-3 w-3" aria-hidden />
      </span>
    );
  }
  return <AppIcon name={o.name} icon={icon} size={20} />;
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
