import type { MouseEvent } from "react";
import { cn } from "../../lib/cn";
import { useRouteSnap } from "../../lib/vpnRoute";
import { ROUTE_TEXT, vpnName, type RouteDoes, type RouteLabel } from "../../lib/vpnRouteUi";
import { openHappHelp, openTunHelp } from "./RouteDialogs";
import { RouteTip } from "./RouteTip";

/*
  Подпись у прокси про запасной путь: «до прокси через Happ», «Пробую дойти…»,
  «Через VPN тоже не отвечает · Добавить прокси». Одной строкой; переносится
  как обычный текст, «i» не отрывается от последнего слова. В узкой колонке
  кнопка уходит на свою строку, без висящей точки.
*/

const LINK =
  "rounded text-vb-silver underline decoration-vb-silver-faint/60 underline-offset-2 transition-colors hover:text-vb-fg";

export function RouteLine({
  label,
  onAdd,
  quiet,
  className,
}: {
  label: RouteLabel;
  /** «Добавить прокси»: на «Обзоре» - переход в «Прокси», на «Прокси» - форма. */
  onAdd?: () => void;
  /** Без янтарного цвета: рядом уже есть цветная строка (точка, влияние). */
  quiet?: boolean;
  className?: string;
}) {
  const { fb } = useRouteSnap();
  const run = (does: RouteDoes) => (e: MouseEvent) => {
    e.stopPropagation();
    if (does === "add") onAdd?.();
    else if (does === "happ") openHappHelp();
    else if (label.kind === "needTun") openTunHelp(fb?.need_tun_app ?? null);
    else openTunHelp(null);
  };
  const vpn = vpnName(fb);
  const tone = label.tone === "warn" && !quiet ? "text-vb-warn/90" : label.tone === "warn" ? "text-vb-silver-dim" : "text-vb-silver-faint";
  return (
    <div className={cn("@container", className)}>
      <p data-testid="route-label" data-kind={label.kind} className={cn("text-pretty text-[11px] leading-snug", tone)}>
        <span>{label.text}</span>
        {label.tip && (
          <>
            {/* Неразрывный пробел: «i» не уходит на строку без слова. */}
            {" "}
            <RouteTip
              className="align-[-1px]"
              now={label.kind === "via" ? ROUTE_TEXT.tipNow(vpn) : null}
              extra={label.kind === "failed" && fb?.happ ? ROUTE_TEXT.causeHapp : null}
            />
          </>
        )}
        {label.action && (!label.action.does.startsWith("add") || onAdd) && (
          <>
            <span aria-hidden className="text-vb-silver-faint @max-[260px]:hidden">
              {" · "}
            </span>
            <button
              type="button"
              data-testid="route-label-action"
              onClick={run(label.action.does)}
              onKeyDown={(e) => e.stopPropagation()}
              className={cn(LINK, "whitespace-nowrap @max-[260px]:mt-0.5 @max-[260px]:block @max-[260px]:w-fit")}
            >
              {label.action.text}
            </button>
          </>
        )}
      </p>
    </div>
  );
}
