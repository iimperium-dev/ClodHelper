import { useId, useRef, useState } from "react";
import { Check } from "lucide-react";
import { vpnFallbackSet } from "../lib/api";
import { reloadRoute } from "../lib/vpnRoute";
import { ROUTE_TEXT } from "../lib/vpnRouteUi";
import type { VpnFallbackOffer } from "../lib/types";
import { Spinner, WizButton, rise } from "./ui";
import { cn } from "../lib/cn";

/*
  Мастер: проверка через мост не прошла, а через VPN прокси отвечает
  (WizardInstallResult.fallback_offer). Карточка «Есть запасной путь» с одной
  кнопкой: она включает запасной путь и проверяет заново тем же путём, что
  «Проверить снова». Сама настройка не включается никогда.
*/
export function FallbackOffer({
  offer,
  onEnabled,
  at,
  className,
}: {
  offer: VpnFallbackOffer;
  /** Запасной путь включён: проверить ещё раз (как «Проверить снова»). */
  onEnabled: () => Promise<unknown> | void;
  /** Когда появиться (rise). */
  at: number;
  className?: string;
}) {
  const [phase, setPhase] = useState<"idle" | "busy" | "on">("idle");
  const [error, setError] = useState<string | null>(null);
  const busy = useRef(false);
  const titleId = useId();
  // Имя VPN, который нашла программа; не узнала - просто «VPN».
  const vpn = offer.vpn_name?.trim() || "VPN";

  const enable = async () => {
    if (busy.current || phase === "on") return;
    busy.current = true;
    setPhase("busy");
    setError(null);
    try {
      await vpnFallbackSet(true);
    } catch {
      busy.current = false;
      setPhase("idle");
      setError(ROUTE_TEXT.saveError);
      return;
    }
    // Окно программы (после мастера) прочитает настройку заново.
    reloadRoute();
    setPhase("on");
    busy.current = false;
    await onEnabled();
  };

  return (
    <section
      aria-labelledby={titleId}
      data-testid="wizard-fallback"
      {...rise(at)}
      className={cn("wz-in rounded-[12px] border border-vb-border bg-vb-surface/60 px-4 py-3.5", className)}
    >
      <h2 id={titleId} className="text-[13.5px] font-medium leading-[20px] text-vb-fg">
        {ROUTE_TEXT.wizTitle}
      </h2>
      <p className="mt-1 max-w-[62ch] text-[12.5px] leading-[1.5] text-vb-silver-dim [text-wrap:pretty]">
        {ROUTE_TEXT.wizText(vpn)}
      </p>
      {/* Высота кнопки и после «Запасной путь включён»: карточка не прыгает. */}
      <div className="mt-3 flex min-h-7 flex-wrap items-center gap-x-3 gap-y-2">
        {phase === "on" ? (
          <p role="status" className="flex items-center gap-1.5 text-[12.5px] text-vb-silver">
            <Check className="h-3.5 w-3.5 text-vb-emerald" aria-hidden />
            {ROUTE_TEXT.wizOn}
          </p>
        ) : (
          // soft, а не disabled: фокус остаётся на кнопке, пока идёт запись.
          <WizButton size="sm" variant="secondary" onClick={() => void enable()} soft={phase === "busy"} aria-busy={phase === "busy"}>
            {phase === "busy" && <Spinner size={13} />}
            {ROUTE_TEXT.toggle}
          </WizButton>
        )}
        {error && (
          <p role="alert" className="text-[12px] leading-snug text-vb-loss">
            {error}
          </p>
        )}
      </div>
    </section>
  );
}
