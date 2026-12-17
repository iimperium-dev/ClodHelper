import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import { Loader2, Route } from "lucide-react";
import { Button } from "../Button";
import { useDialogFocus } from "../../lib/useDialogFocus";
import { useStatus } from "../../lib/status";
import { happForget, useRouteSnap } from "../../lib/vpnRoute";
import { ROUTE_TEXT } from "../../lib/vpnRouteUi";
import { focusMain, useRouteEase, useRouteExit } from "../../lib/useVpnRoute";

/*
  Окна запасного пути: «Режим TUN» (как включить его в VPN) и «Прокси в
  исключениях Happ» (как убрать старое правило). Одно место на всё окно
  программы, открываются откуда угодно: openTunHelp(), openHappHelp().
  Рамка, шапка и шаги - как у соседнего окна «Исключения VPN» (VpnHelp).
*/

const TUN_EVENT = "clod:route-tun";
const HAPP_EVENT = "clod:route-happ";

/** Окно «Режим TUN». name - VPN без режима TUN; null - VPN не нашли. */
export function openTunHelp(name: string | null) {
  window.dispatchEvent(new CustomEvent(TUN_EVENT, { detail: name }));
}

/** Окно «Прокси в исключениях Happ». */
export function openHappHelp() {
  window.dispatchEvent(new Event(HAPP_EVENT));
}

export function RouteDialogsHost({ onAddProxy }: { onAddProxy: () => void }) {
  const [tun, setTun] = useState<{ name: string | null } | null>(null);
  const [happ, setHapp] = useState(false);
  useEffect(() => {
    const onTun = (e: Event) => setTun({ name: ((e as CustomEvent).detail as string | null) ?? null });
    const onHapp = () => setHapp(true);
    window.addEventListener(TUN_EVENT, onTun);
    window.addEventListener(HAPP_EVENT, onHapp);
    return () => {
      window.removeEventListener(TUN_EVENT, onTun);
      window.removeEventListener(HAPP_EVENT, onHapp);
    };
  }, []);
  return (
    <>
      <TunHelp
        open={tun !== null}
        name={tun?.name ?? null}
        onClose={() => setTun(null)}
        onAddProxy={() => {
          setTun(null);
          onAddProxy();
        }}
      />
      <HappHelp open={happ} onClose={() => setHapp(false)} />
    </>
  );
}

/** Кнопка, откуда открыли окно, исчезла (подпись сменилась): фокус - на страницу. */
const keepFocus = () => window.setTimeout(() => document.activeElement === document.body && focusMain(), 80);

/** Общая рамка окна: как «Исключения VPN» (VpnHelp) - плитка с иконкой, заголовок и вводный текст рядом. */
function Shell({
  open,
  onClose,
  label,
  intro,
  testId,
  initialRef,
  children,
  footer,
}: {
  open: boolean;
  onClose: () => void;
  label: string;
  intro: ReactNode;
  testId: string;
  initialRef: React.RefObject<HTMLButtonElement | null>;
  children?: ReactNode;
  footer: ReactNode;
}) {
  const dialogRef = useRef<HTMLDivElement>(null);
  useDialogFocus(open, dialogRef, initialRef, onClose);
  const ease = useRouteEase();
  const exit = useRouteExit();
  const titleId = useId();
  return createPortal(
    <AnimatePresence>
      {open && (
        <motion.div
          key={testId}
          initial={{ opacity: 0 }}
          animate={{ opacity: 1, transition: ease }}
          exit={{ opacity: 0, transition: exit }}
          onMouseDown={onClose}
          className="fixed inset-x-0 bottom-0 top-9 z-[85] flex items-center justify-center bg-black/50 p-5 backdrop-blur-[6px]"
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.97, y: 8 }}
            animate={{ opacity: 1, scale: 1, y: 0, transition: ease }}
            exit={{ opacity: 0, scale: 0.98, y: 4, transition: exit }}
            onMouseDown={(e) => e.stopPropagation()}
            ref={dialogRef}
            role="dialog"
            aria-modal="true"
            aria-labelledby={titleId}
            data-testid={testId}
            className="flex max-h-full w-full max-w-[440px] flex-col overflow-hidden rounded-2xl border border-vb-border bg-vb-surface shadow-[0_24px_64px_rgba(0,0,0,0.6)]"
          >
            <div className="min-h-0 overflow-y-auto px-6 pt-5">
              <div className="flex items-start gap-3.5">
                <span className="grid h-10 w-10 shrink-0 place-items-center rounded-xl border border-vb-border bg-vb-surface-2">
                  <Route aria-hidden className="h-5 w-5 text-vb-silver" />
                </span>
                <div className="min-w-0">
                  <h2 id={titleId} className="text-[16px] font-semibold tracking-[-0.01em] text-vb-fg">
                    {label}
                  </h2>
                  <div className="mt-1 space-y-1 text-[12.5px] leading-snug text-vb-silver">{intro}</div>
                </div>
              </div>
              {children}
            </div>
            <div className="flex flex-wrap justify-end gap-2 px-6 pb-5 pt-3.5">{footer}</div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

/** Шаг как в «Исключения VPN»: первая фраза - заголовком, остальное - пояснением. */
function Steps({ items }: { items: string[] }) {
  return (
    <ol className="mt-3.5 space-y-2.5">
      {items.map((t, i) => {
        const m = /^(.+?\.)\s+(.+)$/.exec(t);
        const title = m ? m[1] : t;
        const rest = m ? m[2] : null;
        return (
          <li key={i} className="flex gap-3">
            <span
              aria-hidden
              className="mt-px grid h-5 w-5 shrink-0 place-items-center rounded-full bg-vb-surface-2 font-mono text-[11px] text-vb-silver"
            >
              {i + 1}
            </span>
            <div className="min-w-0 flex-1">
              <div className="text-[13px] font-medium text-vb-fg">{title}</div>
              {rest && (
                <>
                  {" "}
                  <div className="mt-0.5 text-[12px] leading-snug text-vb-silver-dim">{rest}</div>
                </>
              )}
            </div>
          </li>
        );
      })}
    </ol>
  );
}

/*
  Как включить режим TUN. Шаги 1 и 3 у всех одинаковые, второй - по программе.
  Окно закрывается само, только когда VPN заработал в режиме TUN (а не когда
  программа VPN на миг пропала, перезапускаясь с правами администратора).
*/
function TunHelp({
  open,
  name,
  onClose,
  onAddProxy,
}: {
  open: boolean;
  name: string | null;
  onClose: () => void;
  onAddProxy: () => void;
}) {
  const okRef = useRef<HTMLButtonElement>(null);
  const { vpn } = useStatus();
  const active = vpn?.active === true;
  const was = useRef(active);
  useEffect(() => {
    if (!open) {
      was.current = active;
      return;
    }
    if (active && !was.current) {
      onClose();
      keepFocus();
    }
    was.current = active;
  }, [open, active, onClose]);
  const T = ROUTE_TEXT;
  const intro = name ? T.tunNamed(name) : T.tunUnknown;
  return (
    <Shell
      open={open}
      onClose={onClose}
      label={T.tunTitle(name)}
      intro={intro.map((t) => (
        <p key={t}>{t}</p>
      ))}
      testId="tun-help"
      initialRef={okRef}
      footer={
        <>
          <Button variant="ghost" size="sm" onClick={onAddProxy}>
            {T.addProxy}
          </Button>
          <Button ref={okRef} variant="secondary" size="sm" onClick={onClose}>
            {T.ok}
          </Button>
        </>
      }
    >
      {name && (
        <>
          <Steps items={[T.tunStep1(name), `${T.tunStep2(name)} ${T.tunAdmin}`, T.tunStep3(name)]} />
          <p className="mt-2.5 text-[12px] leading-snug text-vb-silver-dim">{T.tunWayOut}</p>
        </>
      )}
    </Shell>
  );
}

/*
  Прокси в правиле Happ «напрямую»: пока правило там, через Happ к прокси не
  дойти. «Убрал» - программа забывает правило и прошлые неудачи через VPN
  (vpn_reset в правилах моста), мост снова пробует через Happ. Подписи
  «тоже не отвечает» и «Возможно, в Happ…» до новой неудачи не показываются
  (vpnRoute.ts, happHold).
*/
function HappHelp({ open, onClose }: { open: boolean; onClose: () => void }) {
  const okRef = useRef<HTMLButtonElement>(null);
  const { fb } = useRouteSnap();
  const { refresh } = useStatus();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (open) setError(null);
  }, [open]);
  const maybe = !!fb && !fb.excluded_in_happ && fb.happ_rule_maybe;
  const done = async () => {
    setBusy(true);
    setError(null);
    try {
      await happForget();
      onClose();
      // «Как убрать», откуда открыли окно, пропадёт вместе с подписью: до
      // новой неудачи через VPN её нет (happHold).
      keepFocus();
      void refresh().catch(() => {});
    } catch {
      setError(ROUTE_TEXT.happError);
    } finally {
      setBusy(false);
    }
  };
  const T = ROUTE_TEXT;
  return (
    <Shell
      open={open}
      onClose={onClose}
      label={T.happTitle(maybe)}
      intro={<p>{T.happText(maybe)}</p>}
      testId="happ-help"
      initialRef={okRef}
      footer={
        <>
          {/* Фокус - на «Понятно»: «Убрал» говорит о сделанном, его жмут осознанно. */}
          <Button ref={okRef} variant="ghost" size="sm" onClick={onClose}>
            {T.ok}
          </Button>
          <Button variant="secondary" size="sm" onClick={() => void done()} disabled={busy} aria-busy={busy}>
            {busy && <Loader2 aria-hidden className="h-3.5 w-3.5 animate-spin" />}
            {T.happDone}
          </Button>
        </>
      }
    >
      <Steps items={[...T.happSteps]} />
      {error && (
        <p role="alert" className="mt-3 text-[12px] leading-snug text-vb-loss">
          {error}
        </p>
      )}
    </Shell>
  );
}
