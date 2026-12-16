import type { MouseEvent } from "react";
import { cn } from "../../lib/cn";
import { useRouteSnap } from "../../lib/vpnRoute";
import { ROUTE_TEXT, vpnName, type RouteDoes, type RouteLabel } from "../../lib/vpnRouteUi";
import { openHappHelp, openTunHelp } from "./RouteDialogs";
import { RouteTip } from "./RouteTip";

/*
  Подпись у прокси про запасной путь: «до прокси через Happ», «Пробую дойти…»,
  «Через Happ тоже не отвечает · Добавить прокси». Одной строкой; переносится
  как обычный текст, вместе с «i». В узкой колонке (окно 600 px с открытой
  панелью) кнопка уходит на свою строку, без висящей точки.
*/

const LINK =
  "rounded text-vb-silver underline decoration-vb-silver-faint/60 underline-offset-2 transition-colors hover:text-vb-fg";

export function RouteLine({
  label,
  onAdd,
  className,
}: {
  label: RouteLabel;
  /** «Добавить прокси»: на «Обзоре» - переход в «Прокси», на «Прокси» - форма. */
  onAdd?: () => void;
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
  return (
    <div className={cn("@container", className)}>
      <p
        data-testid="route-label"
        data-kind={label.kind}
        className={cn("text-pretty text-[11px] leading-snug", label.tone === "warn" ? "text-vb-warn/90" : "text-vb-silver-faint")}
      >
        <span>{label.text}</span>
        {label.tip && (
          <>
            {" "}
            <RouteTip
              className="align-[-3px]"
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
