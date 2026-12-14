import type { ProxyState } from "./status";

/*
  Почему прокси не работает и что с этим сделать: к каждой причине одна
  простая фраза и одно действие. Причины приходят строками из проверки
  прокси (proxies_ping) и из моста, здесь они превращаются в совет.
*/

export type CauseAction = "replace" | "recheck" | "restart" | "addSpare" | "addPrimary" | "openProxies";

export interface ProxyCause {
  /** Что случилось и что делать - одной-двумя короткими фразами. */
  text: string;
  action: CauseAction;
  /** Причина неизвестна: общая фраза, а не разбор по тексту ошибки. */
  generic?: boolean;
  /** Та же причина в две строки - для тесных экранов (итог мастера). */
  short?: string;
}

export const ACTION_LABEL: Record<CauseAction, string> = {
  replace: "Заменить пароль",
  recheck: "Проверить снова",
  restart: "Перезапустить мост",
  addSpare: "Добавить запасной прокси",
  addPrimary: "Добавить прокси",
  openProxies: "Открыть прокси",
};

export interface CauseContext {
  /** Прокси в России, а через него ходит Claude. */
  inRussia?: boolean;
  /** В пуле есть место для ещё одного прокси. */
  canAddSpare: boolean;
  /** Через этот прокси идёт выход «Авто», и за ним ничего не закреплено:
      смена основного прокси всё исправит (для причины «замирает»). */
  carries?: boolean;
  /** В пуле есть другой рабочий прокси. */
  otherWorks?: boolean;
}

/** Прокси отказал в логине или пароле: тут не поможет ни VPN, ни перезапуск. */
export const isAuthReason = (reason?: string) => /логин или пароль|407/i.test(reason ?? "");

/** Прокси ответил отказом (403): не оплачен или пускает только с
    разрешённых адресов, а человек сменил сеть. */
export const isRefusedReason = (reason?: string) => /отказал в доступе/i.test(reason ?? "");

/** Соединение через прокси замирает на первых килобайтах. */
export const isStallReason = (reason?: string) => /замирает/i.test(reason ?? "");

/** Причина двумя-тремя словами - для правой колонки строки прокси. */
export function causeLabel(reason?: string): string {
  const r = reason ?? "";
  if (isStallReason(r)) return "Замирает";
  if (isAuthReason(r)) return "Неверный пароль";
  if (isRefusedReason(r)) return "Нет доступа";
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
  if (isAuthReason(r)) {
    return { text: "Прокси не принял логин или пароль. Возьмите новые у продавца прокси и вставьте их.", action: "replace" };
  }
  // Не оплачен или доступ по IP, а сеть сменилась: ваш IP - чтобы было что вписать.
  if (isRefusedReason(r)) {
    const text = "Прокси отказал в доступе. Проверьте в кабинете продавца оплату и список разрешённых IP.";
    return { text: p.homeIp ? `${text} Ваш IP сейчас ${p.homeIp}.` : text, action: "recheck" };
  }
  if (isStallReason(r)) return stallCause(p, ctx);
  if (p.state === "unstable") {
    return spare("Часть подключений через этот прокси не проходит. Если это повторяется, добавьте запасной прокси.");
  }
  if (/молчит|блокирует/i.test(r)) {
    return {
      ...spare(
        "Прокси принимает соединение, но молчит. Либо сервер завис, либо ваш провайдер не пропускает к нему данные. Уточните у продавца: если сервер работает, нужен адрес в другой сети.",
      ),
      short: "Прокси принимает соединение, но молчит: сервер завис или провайдер не пропускает данные. Уточните у продавца.",
    };
  }
  // Полный бан IP у провайдера с одного компьютера не отличить от выключенного
  // сервера - говорим про оба.
  if (/порт закрыт|сервер выключен|не удалось подключиться|не ответил за/i.test(r)) {
    return {
      text: "Сервер прокси не отвечает. Либо он выключен, сменил адрес или закончилась оплата, либо ваш провайдер не пускает к его адресу. Уточните у продавца или проверьте через мобильный интернет.",
      short: "Сервер прокси не отвечает: выключен, сменил адрес или закончилась оплата. Уточните у продавца.",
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

/** Соединение замирает. Сеть хостинга ограничена: новый IP в той же сети не
    поможет. Мост с такого прокси не уходит (подключения открываются), поэтому
    и запасной не поможет: нужен другой основной. */
function stallCause(p: ProxyState, ctx: CauseContext): ProxyCause {
  const why = "Соединение с сервером замирает: сеть этого хостинга ограничена.";
  const need = "Нужен прокси в другой сети или стране";
  // Выход не через него или за ним что-то закреплено: смена основного не
  // всё исправит - только совет, разобраться поможет «Все прокси».
  if (!ctx.carries || p.backupOf !== undefined) return { text: `${why} ${need}.`, action: "recheck" };
  if (ctx.otherWorks) return { text: `${why} Сделайте основным другой прокси.`, action: "openProxies" };
  if (ctx.canAddSpare) return { text: `${why} ${need}: добавьте его, и он станет основным.`, action: "addPrimary" };
  return { text: `${why} ${need}.`, action: "openProxies" };
}

/** Для причины «замирает»: поможет ли смена основного прокси №i и есть ли
    в пуле другой рабочий. exit - индекс выхода, если он уже известен; иначе -
    как «Авто» у моста: первый живой по порядку (замирающий мост считает
    живым). pinned - за прокси что-то закреплено: оно останется на нём. */
export function stallContext(
  proxies: ProxyState[],
  i: number,
  { exit, pinned = false }: { exit?: number | null; pinned?: boolean } = {},
): Pick<CauseContext, "carries" | "otherWorks"> {
  const pool = proxies.map((p, j) => ({ p, j })).filter(({ p }) => p.backupOf === undefined);
  const auto = pool.find(({ p }) => p.state !== "down" || p.stalled || p.coveredBy !== undefined)?.j;
  return {
    carries: !pinned && (exit === undefined ? auto : exit) === i,
    otherWorks: pool.some(({ p, j }) => j !== i && p.state !== "down"),
  };
}

/* ── Переход в «Прокси» с готовым действием ── */

/** add с primary - новый прокси встаёт основным; open - просто открыть раздел. */
export type ProxyIntent = { kind: "replace"; url: string } | { kind: "add"; primary?: boolean } | { kind: "open" };

/** Кнопка причины ведёт в «Прокси»: с какой просьбой. null - действие на месте. */
export function intentOf(action: CauseAction, url: string): ProxyIntent | null {
  if (action === "replace") return { kind: "replace", url };
  if (action === "addSpare") return { kind: "add" };
  if (action === "addPrimary") return { kind: "add", primary: true };
  if (action === "openProxies") return { kind: "open" };
  return null;
}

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
