import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import { Loader2 } from "lucide-react";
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

/** Общая рамка окна: как «Исключения VPN» (VpnHelp). */
function Shell({
  open,
  onClose,
  label,
  testId,
  initialRef,
  children,
  footer,
}: {
  open: boolean;
  onClose: () => void;
  label: string;
  testId: string;
  initialRef: React.RefObject<HTMLButtonElement | null>;
  children: ReactNode;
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
            className="flex max-h-full w-full max-w-[420px] flex-col overflow-hidden rounded-2xl border border-vb-border bg-vb-surface shadow-[0_24px_64px_rgba(0,0,0,0.6)]"
          >
            <div className="min-h-0 overflow-y-auto px-6 pb-2 pt-6">
              <h2 id={titleId} className="text-[16px] font-semibold tracking-[-0.01em] text-vb-fg">
                {label}
              </h2>
              {children}
            </div>
            <div className="flex flex-wrap justify-end gap-2 px-6 pb-5 pt-4">{footer}</div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

function Steps({ items }: { items: string[] }) {
  return (
    <ol className="mt-4 space-y-3">
      {items.map((t, i) => (
        <li key={i} className="flex gap-3">
          <span
            aria-hidden
            className="mt-px grid h-5 w-5 shrink-0 place-items-center rounded-full bg-vb-surface-2 font-mono text-[11px] text-vb-silver"
          >
            {i + 1}
          </span>
          <p className="min-w-0 flex-1 text-[13px] leading-snug text-vb-silver">{t}</p>
        </li>
      ))}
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
      window.setTimeout(() => document.activeElement === document.body && focusMain(), 80);
    }
    was.current = active;
  }, [open, active, onClose]);
  const T = ROUTE_TEXT;
  return (
    <Shell
      open={open}
      onClose={onClose}
      label={T.tunTitle(name)}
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
      {name ? (
        <>
          {T.tunNamed(name).map((t) => (
            <p key={t} className="mt-2 text-[13px] leading-snug text-vb-silver-dim">
              {t}
            </p>
          ))}
          <Steps items={[T.tunStep1(name), `${T.tunStep2(name)} ${T.tunAdmin}`, T.tunStep3(name)]} />
          <p className="mt-4 text-[12px] leading-snug text-vb-silver-dim">{T.tunWayOut}</p>
        </>
      ) : (
        T.tunUnknown.map((t) => (
          <p key={t} className="mt-2 text-[13px] leading-snug text-vb-silver-dim">
            {t}
          </p>
        ))
      )}
    </Shell>
  );
}

/*
  Прокси в правиле Happ «напрямую»: пока правило там, через Happ к прокси не
  дойти. «Убрал» - программа забывает правило, мост снова пробует через Happ.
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
      label={T.happTitle}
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
      <p className="mt-2 text-[13px] leading-snug text-vb-silver-dim">{T.happText(maybe)}</p>
      <Steps items={[...T.happSteps]} />
      {error && (
        <p role="alert" className="mt-3 text-[12px] leading-snug text-vb-loss">
          {error}
        </p>
      )}
    </Shell>
  );
}
