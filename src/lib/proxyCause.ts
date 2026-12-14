import type { ProxyState } from "./status";

/*
  Почему прокси не работает и что с этим сделать: к каждой причине одна
  простая фраза и одно действие. Причины приходят строками из проверки
  прокси (proxies_ping) и из моста, здесь они превращаются в совет.
*/

export type CauseAction = "replace" | "recheck" | "restart" | "addSpare";

export interface ProxyCause {
  /** Что случилось и что делать - одной-двумя короткими фразами. */
  text: string;
  action: CauseAction;
  /** Причина неизвестна: общая фраза, а не разбор по тексту ошибки. */
  generic?: boolean;
}

export const ACTION_LABEL: Record<CauseAction, string> = {
  replace: "Заменить пароль",
  recheck: "Проверить снова",
  restart: "Перезапустить мост",
  addSpare: "Добавить запасной прокси",
};

export interface CauseContext {
  /** Прокси в России, а через него ходит Claude. */
  inRussia?: boolean;
  /** В пуле есть место для ещё одного прокси. */
  canAddSpare: boolean;
}

/** Прокси отказал в логине или пароле: тут не поможет ни VPN, ни перезапуск. */
export const isAuthReason = (reason?: string) => /логин или пароль|407/i.test(reason ?? "");

/** В адресе прокси есть логин («http://user:pass@host:port»). */
const hasLogin = (url: string) => /^[a-z0-9+.-]+:\/\/[^/@]+@/i.test(url.trim());

/** Прокси пускает только с разрешённых адресов: без логина ответ 403 или 407
    значит «не тот IP», а не «неверный пароль» - пароля у такого прокси нет. */
export function isIpOnly(p: Pick<ProxyState, "reason"> & { url?: string }): boolean {
  const r = p.reason ?? "";
  if (/разрешённого IP/i.test(r)) return true;
  return !!p.url && !hasLogin(p.url) && (isAuthReason(r) || /отказал в доступе|\b403\b/.test(r));
}

/** Соединение через прокси замирает на первых килобайтах. */
export const isStallReason = (reason?: string) => /замирает/i.test(reason ?? "");

/** Причина двумя-тремя словами - для правой колонки строки прокси. */
export function causeLabel(reason?: string, url?: string): string {
  const r = reason ?? "";
  if (isIpOnly({ reason: r, url })) return "Нет доступа";
  if (isStallReason(r)) return "Замирает";
  if (isAuthReason(r)) return "Неверный пароль";
  if (/отказал в доступе/i.test(r)) return "Нет доступа";
  if (/молчит|блокирует/i.test(r)) return "Молчит";
  if (/порт закрыт|сервер выключен|не удалось подключиться/i.test(r)) return "Сервер недоступен";
  if (/не ответил за/i.test(r)) return "Нет ответа";
  if (/ошибкой 5\d\d/.test(r)) return "Ошибка прокси";
  if (/Мост не может/.test(r)) return "Нет связи с мостом";
  return "Не отвечает";
}

export function causeOf(p: ProxyState, ctx: CauseContext): ProxyCause {
  const spare = (text: string): ProxyCause =>
    ctx.canAddSpare && p.backupOf === undefined ? { text, action: "addSpare" } : { text, action: "recheck" };
  if (ctx.inRussia) {
    return spare("Прокси в России, а Claude из России не работает. Нужен прокси в другой стране.");
  }
  const r = p.reason ?? "";
  // Сменилась сеть, а прокси пускает только с разрешённых адресов: пароля
  // у него нет, совет «возьмите новый пароль» тут не к месту.
  if (isIpOnly(p)) {
    return {
      text: p.homeIp
        ? `Прокси пускает только с разрешённого IP. Ваш IP сейчас ${p.homeIp}: добавьте его в кабинете продавца.`
        : "Прокси пускает только с разрешённого IP. Добавьте ваш IP в кабинете продавца.",
      action: "recheck",
    };
  }
  if (isAuthReason(r)) {
    return { text: "Прокси не принял логин или пароль. Возьмите новые у продавца прокси и вставьте их.", action: "replace" };
  }
  if (/отказал в доступе/i.test(r)) {
    return {
      text: "Прокси отказал в доступе. Проверьте в кабинете продавца оплату и список разрешённых IP.",
      action: "recheck",
    };
  }
  // Сеть хостинга ограничена: новый IP в той же сети не поможет.
  if (isStallReason(r)) {
    return spare("Соединение с сервером замирает: сеть этого хостинга ограничена. Нужен сервер в другой сети или стране.");
  }
  if (p.state === "unstable") {
    return spare("Часть подключений через этот прокси не проходит. Если это повторяется, добавьте запасной прокси.");
  }
  if (/молчит|блокирует/i.test(r)) {
    return spare(
      "Прокси принимает соединение, но молчит. Либо сервер завис, либо ваш провайдер не пропускает к нему данные. Уточните у продавца: если сервер работает, нужен адрес в другой сети.",
    );
  }
  // Полный бан IP у провайдера с одного компьютера не отличить от выключенного
  // сервера - говорим про оба.
  if (/порт закрыт|сервер выключен|не удалось подключиться|не ответил за/i.test(r)) {
    return {
      text: "Сервер прокси не отвечает. Либо он выключен, сменил адрес или закончилась оплата, либо ваш провайдер не пускает к его адресу. Уточните у продавца или проверьте через мобильный интернет.",
      action: "recheck",
    };
  }
  if (/ошибкой 5\d\d/.test(r)) {
    return { text: "Прокси на связи, но сам не смог открыть сайт. Обычно это проходит за несколько минут.", action: "recheck" };
  }
  if (/Мост не может/.test(r)) {
    return { text: "Мост не может подключиться через этот прокси. Обычно помогает перезапуск моста.", action: "restart" };
  }
  return { text: r ? `${r.replace(/\.$/, "")}.` : "Прокси не отвечает.", action: "recheck", generic: !r };
}

/* ── Переход в «Прокси» с готовым действием ── */

export type ProxyIntent = { kind: "replace"; url: string } | { kind: "add" };

let pending: ProxyIntent | null = null;

/** «Обзор» просит «Прокси» сразу открыть замену пароля или добавление. */
export function setProxyIntent(i: ProxyIntent) {
  pending = i;
}

/** Забрать просьбу (один раз). */
export function takeProxyIntent(): ProxyIntent | null {
  const i = pending;
  pending = null;
  return i;
}
