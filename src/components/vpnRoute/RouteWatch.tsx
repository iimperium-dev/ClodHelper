import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useStatus } from "../../lib/status";
import { loadRoute, routeChanged, setOfferOff, useRouteSnap } from "../../lib/vpnRoute";
import { ROUTE_TEXT, routeLabelAt } from "../../lib/vpnRouteUi";
import { useRouteWorld } from "../../lib/useVpnRoute";
import type { VpnFallback } from "../../lib/types";

/*
  Невидимая часть запасного пути, одна на окно. Читает настройку при запуске
  и когда вокруг что-то сменилось (мост, VPN, состав прокси, путь к прокси);
  слышит смену из другого окна (событие "vpn-fallback"); после смены пути
  сразу перепроверяет прокси; озвучивает смену подписи у прокси Claude.
*/

const SETTLE_MS = 400;
/** Сколько после запуска первая подпись у прокси Claude считается исходной, а не переменой. */
const FIRST_LABEL_MS = 15_000;

export function RouteWatch() {
  const { vpn, route, proxies, status, refreshPoolPing } = useStatus();
  const snap = useRouteSnap();
  const w = useRouteWorld();

  // Когда перечитать настройку: всё, от чего зависят её поля (туннель, имя
  // VPN, режим TUN, рабочий VPN, номер прокси Claude, исключения Happ, интернет).
  const ups = route.ups.map((u) => `${u.path}${+u.viaFailed}${+u.viaRefused}${+u.directDown}${+u.excludedInHapp}`).join(",");
  const key = [
    route.bridge,
    route.enabled,
    route.tunnel,
    ups,
    status?.running,
    vpn ? `${vpn.active}|${vpn.name ?? ""}|${vpn.work ?? ""}|${vpn.need_tun ?? ""}|${vpn.need_tun_app ?? ""}` : "",
    proxies.map((p) => p.url).join("\n"),
  ].join(";");
  useEffect(() => {
    const t = window.setTimeout(() => void loadRoute(), SETTLE_MS);
    return () => window.clearTimeout(t);
  }, [key]);

  useEffect(() => {
    const on = () => !document.hidden && void loadRoute();
    document.addEventListener("visibilitychange", on);
    return () => document.removeEventListener("visibilitychange", on);
  }, []);

  useEffect(() => {
    const un = listen<VpnFallback>("vpn-fallback", (e) => routeChanged(e.payload));
    return () => void un.then((f) => f()).catch(() => {});
  }, []);

  // Мост сменил путь к прокси: проверка, которая уже идёт, начата по старому
  // пути - ждём её и проверяем заново.
  const paths = route.ups.map((u) => u.path).join(",");
  const last = useRef(paths);
  useEffect(() => {
    const changed = last.current !== paths && last.current !== "";
    last.current = paths;
    if (!changed || !route.enabled) return;
    void refreshPoolPing()
      .then(() => refreshPoolPing())
      .catch(() => {});
  }, [paths, route.enabled, refreshPoolPing]);

  // Прокси снова работает напрямую (или его убрали из списка): скрытая
  // подсказка вернётся при новом обрыве. Пока список прокси не пришёл (запуск
  // программы), судить не по чему - отметку не трогаем.
  const offHost = snap.offerOff;
  const offIdx = offHost ? proxies.findIndex((p) => p.host === offHost) : -1;
  const offP = offIdx >= 0 ? proxies[offIdx] : undefined;
  const healed =
    offHost !== null &&
    proxies.length > 0 &&
    (offIdx < 0 || (!!offP && (offP.state === "ok" || offP.state === "slow") && !offP.viaVpn && route.ups[offIdx]?.failing === false));
  useEffect(() => {
    if (healed) setOfferOff(null);
  }, [healed]);

  // Озвучка: подпись у прокси Claude сменилась (сама, без действий человека).
  // Первую подпись после запуска не говорим: это не перемена, а то, что есть.
  // Имени прокси нет (оно бывает адресом) - вместо него «Запасной путь: …».
  const primary = snap.fb?.upstream ?? 0;
  const label = routeLabelAt(w, primary);
  const said = label ? ROUTE_TEXT.announce(label.text) : "";
  const ready = snap.state === "ready" && route.bridge !== null && proxies.length > 0;
  const [live, setLive] = useState("");
  const prev = useRef("");
  const startedAt = useRef<number | null>(null);
  const seeded = useRef(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (!ready) return;
    if (startedAt.current === null) startedAt.current = Date.now();
    if (!seeded.current && Date.now() - startedAt.current < FIRST_LABEL_MS) {
      // Проверки прокси после запуска приходят не сразу: первая подпись - не новость.
      if (said) seeded.current = true;
      prev.current = said;
      return;
    }
    seeded.current = true;
    if (said === prev.current) return;
    prev.current = said;
    if (!said) return;
    // Тот же текст ещё раз (подпись пропадала): очистить, чтобы его сказали снова.
    setLive("");
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setLive(said), 60);
  }, [said, ready]);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  return (
    <div role="status" aria-live="polite" className="sr-only" data-testid="route-live">
      {live}
    </div>
  );
}
