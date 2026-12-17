import { useEffect, useState } from "react";
import { proxiesPing } from "../lib/api";
import { causeOf } from "../lib/proxyCause";
import { hostPort } from "../lib/proxyGeo";
import { poolOnly, proxyStatesOf } from "../lib/status";
import { ROUTE_TEXT } from "../lib/vpnRouteUi";

/** Причина не нашлась: что проверить и что сделать (как в «Проверке по шагам»). */
export const GENERIC_CAUSE =
  "Прокси выключен, сменил адрес или закончилась оплата. Проверьте у продавца или нажмите «Другой прокси».";

/*
  Почему не прошла проверка через мост: свежая проверка прокси (proxies_ping)
  и та же разборка причин, что на «Обзоре» (causeOf). Прокси на связи, а мост
  не прошёл - причина из самой проверки моста. undefined - ещё ищем.
  Нужна шагу выбора (проверка не прошла - ничего не включаем) и «Готово».
  viaVpn - напрямую прокси не ответил, а через VPN ответил (мастер предлагает
  запасной путь): «выключен или закончилась оплата» было бы неправдой.
*/
export function useFailureCause(
  failed: boolean,
  proxyUrl: string | null,
  testError: string | null | undefined,
  attempt: number,
  viaVpn = false,
) {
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
      if (viaVpn && carrier?.state !== "down") {
        text = testError ? `${testError.replace(/\.$/, "")}.` : ROUTE_TEXT.wizCause;
      } else if (carrier?.state === "down") {
        const c = causeOf(carrier, { canAddSpare: false });
        // Голое «Прокси не отвечает» ничего не объясняет - говорим, что делать.
        // Длинную причину - в две строки: экран тесный.
        text = c.generic || /^Прокси не отвечает.?$/.test(c.text) ? GENERIC_CAUSE : (c.short ?? c.text);
      } else {
        text = testError ? `${testError.replace(/\.$/, "")}.` : GENERIC_CAUSE;
      }
      if (alive) setCause(text);
    })();
    return () => {
      alive = false;
    };
  }, [failed, proxyUrl, testError, attempt, viaVpn]);
  return failed ? cause : undefined;
}
