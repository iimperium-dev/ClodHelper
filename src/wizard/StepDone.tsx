import { useEffect, useRef, useState } from "react";
import { AlertTriangle, ArrowLeft, ArrowRight, Check, Globe, Loader2, RotateCw, SquareTerminal } from "lucide-react";
import { checkProxy, claudeReach, proxiesPing, shimTest } from "../lib/api";
import { causeOf } from "../lib/proxyCause";
import { hostPort, loadGeoCache, saveGeoCache } from "../lib/proxyGeo";
import { poolOnly, proxyStatesOf } from "../lib/status";
import { AppIcon } from "../components/AppTile";
import { Button } from "../components/Button";
import { CountryFlag } from "../components/CountryFlag";
import { PrivacySwitches } from "../components/PrivacySwitches";
import { useProgramIcons } from "../components/ProgramIcon";
import { WizardFooter, WizardTitle } from "../components/WizardShell";
import { TrayLegend, TrayPicture, TrayPinControl, useTrayPin } from "./TrayHint";
import { WizardReport } from "./WizardReport";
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

/** Причина не нашлась: что проверить и что сделать (как в «Проверке по шагам»). */
const GENERIC_CAUSE =
  "Прокси выключен, сменил адрес или закончилась оплата. Проверьте у продавца или нажмите «Другой прокси».";

export const NOTHING_ON = "Ничего не включено. Включить можно в любой момент в «Приложениях».";

/*
  Шаг 3: коротко, что включено и что всё работает. «Работает» - по
  настоящей проверке через мост (wizard_install), а не по выбранным
  переключателям. Прошла - флаг страны выхода и открывается ли сайт Claude
  (claude_reach), IP не показываем. Не прошла - причина из проверки прокси
  (proxies_ping) и «Другой прокси», «Проверить снова», «Сообщить о проблеме».
  Что не включилось на прошлом шаге - одной строкой, включить можно в
  «Приложениях». Здесь же - три переключателя (автообновление, отчёты,
  статистика). Окно 700x580 - без прокрутки.
*/
export function StepDone({ result, outcomes, proxyUrl, privacy, onPrivacy, onFinish, onBack }: Props) {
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
    ? "Мост установлен, но проверка не прошла"
    : reachBad || missed.length
      ? "Почти готово"
      : on.length
        ? "Всё работает"
        : "Clod Helper готов";
  const sub = !ok ? (cause ?? "Ищу причину…") : reachText;
  // В отчёт - причина, а пока её ищем - ответ самой проверки.
  const reportText = !ok
    ? `Мастер: проверка через мост не прошла. ${cause ?? test.error ?? ""}`
    : reachBad
      ? `Мастер: сайт Claude через прокси не открывается. ${reachText ?? ""}`
      : `Мастер: не включилось: ${missed.map((m) => `${m.name} - ${m.note}`).join("; ")}`;
  const browserLater = on.some((o) => o.id === BROWSER_ID && /перезапуск/.test(o.note));

  return (
    <>
      <WizardTitle tight sub={sub ?? undefined}>
        {title}
      </WizardTitle>

      {ok && <Health geo={geo} reach={reach} />}

      <section aria-label="Что включено" className="mt-3">
        {on.length ? (
          <>
            <p className="text-[12px] text-vb-silver-dim">Через прокси идут</p>
            {/* Строкой с переносом: семь программ занимают две строки и на 600x520. */}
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
          <div className="mt-2 flex items-center gap-3 rounded-lg border border-vb-warn/25 bg-vb-warn/[0.05] px-3 py-2">
            <AlertTriangle className="h-4 w-4 shrink-0 text-vb-warn" aria-hidden />
            <p className="min-w-0 flex-1 text-[12px] leading-snug text-vb-silver">
              Не включилось: {missed.map((m) => m.name).join(", ")}. Включить можно в «Приложениях»
            </p>
            <Button size="sm" variant="secondary" onClick={() => onFinish("apps")}>
              Открыть
            </Button>
          </div>
        )}
      </section>

      {/* Не вышло - экран о причине: значок в трее покажем, когда всё заработает
          (окно 700x580 без прокрутки, переключатели не уходят под подвал). */}
      {!needOther && (
        <div className="mt-3 flex items-center gap-3 border-t border-vb-border/60 pt-3">
          <div className="min-w-0 flex-1 text-[13px] leading-snug text-vb-silver">
            Мост запускается сам при входе в {osName}
            <TrayLegend />
          </div>
          {/* В узком окне (600 px) картинку убираем: подпись встаёт в одну строку, «Готово» без прокрутки. */}
          <div className="shrink-0 max-[639px]:hidden">
            <TrayPicture mac={isMac} />
          </div>
        </div>
      )}

      <div className="mt-3 border-t border-vb-border/60 pt-2">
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
              {missed.length > 0 && <WizardReport text={reportText.trim()} />}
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

/** Одна строка «работает»: прокси на связи, страна выхода, открывается ли Claude. Без IP. */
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
          {geo.country_name ?? geo.country_code}
        </span>
      )}
      {/* Проверить не вышло - не пугаем и не выдумываем успех: просто молчим. */}
      {reach !== "unknown" && (
        <span className="flex items-center gap-1.5 text-vb-silver-dim">
          <span aria-hidden className="text-vb-silver-faint">·</span>
          {reach === null ? (
            <>
              <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
              Проверяю Claude…
            </>
          ) : reach.ok ? (
            <>
              <Check className="h-3.5 w-3.5 text-vb-emerald" aria-hidden />
              Claude открывается
            </>
          ) : (
            <>
              <AlertTriangle className="h-3.5 w-3.5 text-vb-warn" aria-hidden />
              Claude не открывается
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
