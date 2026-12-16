import { useId, useRef } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Route } from "lucide-react";
import { Button } from "../Button";
import { setOfferOff } from "../../lib/vpnRoute";
import { ROUTE_TEXT, routeOffer } from "../../lib/vpnRouteUi";
import { focusMain, useRouteEase, useRouteExit, useRouteWorld } from "../../lib/useVpnRoute";

/*
  «Обзор»: запасной путь выключен, а прокси Claude напрямую не отвечает и
  отвечает через VPN. Спокойная подсказка, как «Через прокси сейчас ничего
  не идёт»: открыть настройку или скрыть до следующего обрыва.
*/
export function RouteOfferNotice({ onOpenSettings, className }: { onOpenSettings: () => void; className?: string }) {
  const offer = routeOffer(useRouteWorld());
  const ease = useRouteEase();
  const exit = useRouteExit();
  const titleId = useId();
  const descId = useId();
  const ref = useRef<HTMLElement>(null);
  const T = ROUTE_TEXT;
  const hide = () => {
    if (!offer) return;
    const had = ref.current?.contains(document.activeElement);
    setOfferOff(offer.host);
    if (had) window.setTimeout(focusMain, 0);
  };
  return (
    <AnimatePresence initial={false}>
      {offer && (
        <motion.div
          key="route-offer"
          initial={ease.duration === 0 ? false : { opacity: 0, height: 0 }}
          animate={{ opacity: 1, height: "auto", transition: ease }}
          exit={{ opacity: 0, height: 0, transition: exit }}
          className="overflow-hidden"
        >
          <section
            ref={ref}
            data-testid="route-offer"
            aria-labelledby={titleId}
            aria-describedby={descId}
            className={className ?? "mt-4 flex gap-3 rounded-lg border border-vb-border bg-vb-surface px-4 py-3"}
          >
            <Route aria-hidden className="mt-0.5 h-4 w-4 shrink-0 text-vb-silver-dim" />
            <div className="min-w-0 flex-1">
              <h2 id={titleId} className="text-[13px] font-medium text-vb-fg">
                {T.offerTitle}
              </h2>
              <p id={descId} className="mt-1 text-pretty text-[12px] leading-snug text-vb-silver">
                {T.offerText(offer.vpn)}
              </p>
              <div className="mt-3 flex flex-wrap gap-2">
                <Button size="sm" variant="secondary" aria-label={T.offerOpenSr} onClick={onOpenSettings}>
                  {T.offerOpen}
                </Button>
                <Button size="sm" variant="ghost" aria-label={T.offerHideSr} onClick={hide}>
                  {T.offerHide}
                </Button>
              </div>
            </div>
          </section>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
