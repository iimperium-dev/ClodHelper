import { useEffect, useRef, useState, type ReactNode } from "react";
import { Loader2 } from "lucide-react";
import { Button } from "./Button";
import { PrivacySwitches } from "./PrivacySwitches";
import { privacyGet, privacySet } from "../lib/api";
import type { PrivacyKey, PrivacyState } from "../lib/types";

/** Показать блок при следующем показе настроек: переход по ссылке «в
    настройках» или с плашки про отчёты - человек пришёл именно сюда. */
let openNext = false;
export function openPrivacyNext() {
  openNext = true;
}

/*
  Настройки: «Обновления и отчёты». Сверху - строка обновления (top),
  ниже три переключателя: пишутся сразу, при ошибке записи возвращаются.
  Что именно отправляется - на сайте и в README, не в программе.
*/
export function PrivacyCard({ top, footer }: { top?: ReactNode; footer?: ReactNode }) {
  const ref = useRef<HTMLElement>(null);
  const [state, setState] = useState<PrivacyState | null>(null);

  // Не прочиталось - не рисуем переключатели с выдуманными значениями.
  const [loadError, setLoadError] = useState<string | null>(null);

  const load = () => {
    setLoadError(null);
    setState(null);
    void privacyGet()
      .then(setState)
      .catch((e) => setLoadError(typeof e === "string" && e ? e : "Не получилось прочитать настройки"));
  };
  useEffect(load, []);

  useEffect(() => {
    if (!openNext) return;
    openNext = false;
    ref.current?.scrollIntoView({ block: "start" });
  }, []);

  const change = (key: PrivacyKey, on: boolean) => {
    setState((s) => (s ? { ...s, [key]: on } : s));
    void privacySet(key, on)
      .then(setState)
      .catch(() => setState((s) => (s ? { ...s, [key]: !on } : s)));
  };

  return (
    <section ref={ref} className="mt-6 scroll-mt-4" aria-labelledby="privacy-card-title">
      <h2 id="privacy-card-title" className="mb-1.5 px-1 text-[11px] font-medium text-vb-silver-faint">
        Обновления и отчёты
      </h2>
      <div className="surface-card divide-y divide-vb-border/70">
        {top}
        <div className="px-4 py-3">
          {loadError !== null ? (
            <div role="alert" className="flex items-center gap-3">
              <p className="min-w-0 flex-1 text-[12px] leading-snug text-vb-loss">{loadError}</p>
              <Button variant="secondary" size="sm" onClick={load}>
                Повторить
              </Button>
            </div>
          ) : state === null ? (
            <Loader2 className="h-4 w-4 animate-spin text-vb-silver-dim" role="status" aria-label="Загрузка настроек" />
          ) : (
            <PrivacySwitches idPrefix="settings" toggleSize="sm" values={state} onChange={change} />
          )}
        </div>
        {footer}
      </div>
    </section>
  );
}
