import { useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { AlertTriangle, Loader2, Plus, RefreshCw, Trash2, X } from "lucide-react";
import { Button } from "./Button";
import { ConfirmRow, InPlaceConfirm } from "./ConfirmStrip";
import { CountryFlag } from "./CountryFlag";
import { ProxyInputField, useProxyInput } from "./ProxyInput";
import { checkProxy } from "../lib/api";
import { cn } from "../lib/cn";
import { useStatus, type ProxyState } from "../lib/status";
import { MutedLine } from "./ProxyPoolViews";
import type { ProxyCheckResult } from "../lib/types";
import { CopyIp } from "./CopyIp";
import { hostOnly, hostPort } from "../lib/proxyGeo";
import { countryName } from "../lib/shopClaim";

/** Сколько резервов можно привязать к одному прокси (как в Rust). */
export const MAX_BACKUPS = 5;

interface Props {
  /** Прокси пула, к которому привязаны резервы. */
  parent: string;
  /** Его индекс (в пуле и в списке моста - совпадают). */
  parentIndex: number;
  backups: string[];
  /** Состояния всех прокси моста (пул и резервы). */
  states: ProxyState[];
  geo: Record<string, ProxyCheckResult>;
  geoBusy: Record<string, boolean>;
  onRecheck: (url: string) => void;
  /** Гео нового прокси, проверенного перед добавлением, - в общий кэш. */
  onGeo: (url: string, r: ProxyCheckResult) => void;
  /** Кто работает через этот прокси (сервисы ИИ, закреплённые приложения). */
  users: string[];
  /** Все адреса пула и резервов - дубли не добавляем. */
  existing: string[];
  busy: boolean;
  onSave: (backups: string[]) => Promise<boolean>;
}

interface Warning {
  /** loss - опасно (другая страна, прокси мёртв), warn - будьте аккуратны. */
  tone: "loss" | "warn";
  title: React.ReactNode;
  text: string;
}

const dotOf = (s?: ProxyState) =>
  s?.state === "down"
    ? "bg-vb-loss"
    : s?.state === "unstable" || s?.state === "slow"
      ? "bg-vb-warn"
      : s?.state === "ok"
        ? "bg-vb-emerald"
        : "bg-vb-silver-faint";

/** Флаг и страна одной строкой. */
function Country({ g }: { g?: ProxyCheckResult }) {
  if (!g?.country_code) return null;
  return (
    <span className="inline-flex shrink-0 items-center gap-1.5">
      <CountryFlag code={g.country_code} />
      {(g.country_code ? countryName(g.country_code) : null) ?? g.country_name ?? g.country_code}
    </span>
  );
}

/*
  Резервы прокси - «веточка» под строкой прокси: если он упадёт, всё, что
  через него шло (закреплённые сервисы, сайты, приложения), подхватит
  первый живой резерв по порядку, а когда прокси оживёт - трафик вернётся
  на него. Добавление - тем же полем, что и в пул, с проверкой до
  сохранения и предупреждением, если через прокси работают сервисы ИИ:
  смена IP (а тем более страны) для них опасна.
*/
export function ProxyBackups({
  parent,
  parentIndex,
  backups,
  states,
  geo,
  geoBusy,
  onRecheck,
  onGeo,
  users,
  existing,
  busy,
  onSave,
}: Props) {
  const [adding, setAdding] = useState(false);
  const input = useProxyInput();
  const [phase, setPhase] = useState<"input" | "checking" | "confirm" | "saving">("input");
  const [warnings, setWarnings] = useState<Warning[]>([]);
  const [pending, setPending] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmDel, setConfirmDel] = useState<string | null>(null);
  const [delBusy, setDelBusy] = useState(false);
  const { setAlertMuted } = useStatus();

  /** Убрать резерв: вопрос стоит со спиннером, пока мост перезапускается. */
  const removeBackup = async (url: string) => {
    setDelBusy(true);
    // Не вышло - ошибку покажет страница, вопрос уходит.
    await onSave(backups.filter((b) => b !== url));
    setDelBusy(false);
    setConfirmDel(null);
  };

  const parentState = states[parentIndex];
  const parentGeo = geo[hostPort(parent)];

  const close = () => {
    setAdding(false);
    setPhase("input");
    setWarnings([]);
    setPending(null);
    setError(null);
    input.reset();
  };

  const save = async (url: string) => {
    setPhase("saving");
    if (await onSave([...backups, url])) close();
    else setPhase("input");
  };

  /** Проверить прокси до сохранения: живой ли, какая страна, кого заденет. */
  const submit = async () => {
    const url = input.parsed?.url;
    if (!url) return;
    setError(null);
    if (existing.includes(url)) {
      setError("Этот прокси уже есть в списке");
      return;
    }
    setPhase("checking");
    const r = await checkProxy(url).catch(() => null);
    if (r?.country_code) onGeo(url, r);
    const list: Warning[] = [];
    if (!r?.reachable) {
      list.push({
        tone: "loss",
        title: "Прокси не ответил",
        text: `${r?.error ?? "Проверка не прошла"}. Нерабочий резерв не подстрахует - проверьте адрес и данные.`,
      });
    }
    if (users.length) {
      const who = users.slice(0, 4).join(", ") + (users.length > 4 ? "…" : "");
      const from = parentGeo?.country_code?.toLowerCase();
      const to = r?.country_code?.toLowerCase();
      if (from && to && from !== to) {
        list.push({
          tone: "loss",
          title: (
            <span className="inline-flex flex-wrap items-center gap-1.5">
              Другая страна: <Country g={parentGeo} />, у резерва <Country g={r ?? undefined} />
            </span>
          ),
          text: `Через этот прокси работают ${who}. Если он упадёт, они продолжат с IP другой страны - Claude и другие сервисы ИИ считают такие скачки подозрительными и могут заблокировать аккаунт. Берите резерв из той же страны.`,
        });
      } else {
        list.push({
          tone: "warn",
          title: from && to ? (
            <span className="inline-flex flex-wrap items-center gap-1.5">
              Та же страна: <Country g={parentGeo} />
            </span>
          ) : (
            "Страну не удалось сравнить"
          ),
          text: `Через этот прокси работают ${who}. При переключении на резерв у них сменится IP - сервисы ИИ к этому чувствительны. ${
            from && to
              ? "Страна та же - так безопаснее всего; прокси других стран для них не добавляйте."
              : "Убедитесь, что резерв из той же страны, что и основной."
          }`,
        });
      }
    }
    if (!list.length) {
      await save(url);
      return;
    }
    setWarnings(list);
    setPending(url);
    setPhase("confirm");
  };

  const danger = warnings.some((w) => w.tone === "loss");
  const reduce = useReducedMotion();
  // Веточка - только когда есть резервы (или открыта форма добавления).
  const tree = backups.length > 0;
  // Ветка «растёт» при раскрытии: ствол тянется вниз, отводы выдвигаются
  // вбок, строки проявляются по очереди. Без анимаций - сразу на месте.
  const grow = (k: number) =>
    reduce
      ? {}
      : {
          initial: { opacity: 0, x: -6 },
          animate: { opacity: 1, x: 0 },
          transition: { duration: 0.24, delay: 0.1 + k * 0.05, ease: [0.22, 1, 0.36, 1] as const },
        };
  const tick = (k: number) =>
    reduce
      ? {}
      : {
          initial: { scaleX: 0 },
          animate: { scaleX: 1 },
          transition: { duration: 0.18, delay: 0.08 + k * 0.05, ease: "easeOut" as const },
        };

  return (
    <div className={cn("relative pb-2.5 pr-4", tree ? "pl-[34px]" : adding ? "pl-[26px]" : "-mt-1.5 pl-[26px]")}>
      {/* Ствол «веточки»: от точки прокси вниз, к резервам. Без резервов
          веточки нет - только тихая строка «Добавить резервный прокси». */}
      {tree && (
        <motion.span
          aria-hidden
          className="absolute bottom-[19px] left-[19px] top-0 w-px origin-top bg-vb-border-strong/80"
          {...(reduce ? {} : { initial: { scaleY: 0 }, animate: { scaleY: 1 }, transition: { duration: 0.3, ease: [0.22, 1, 0.36, 1] } })}
        />
      )}

      {backups.map((url, k) => {
        const j = states.findIndex((s) => s.url === url);
        const st = j >= 0 ? states[j] : undefined;
        const serving = j >= 0 && parentState?.coveredBy === j;
        const g = geo[hostPort(url)];
        const host = hostOnly(url);
        const live = st?.state;
        return (
          <motion.div key={url} {...grow(k)} className="group/b relative rounded-lg transition-colors hover:bg-vb-surface-2/60">
            {/* Отвод от ствола */}
            <motion.span {...tick(k)} aria-hidden className="absolute -left-[15px] top-1/2 h-px w-[15px] origin-left bg-vb-border-strong/80" />
            {/* Строка резерва сама становится вопросом - как строка прокси над ней. */}
            <InPlaceConfirm
              ask={
                confirmDel === url && (
                  <ConfirmRow
                    compact
                    icon={<span className={cn("h-1.5 w-1.5 rounded-full", dotOf(st))} />}
                    text={`Убрать резерв ${host}?`}
                    note={
                      serving
                        ? "Сейчас он работает вместо основного"
                        : backups.length === 1
                          ? "Других резервов у прокси нет"
                          : "Остальные резервы останутся"
                    }
                    confirmLabel="Убрать"
                    busy={delBusy}
                    disabled={busy}
                    onConfirm={() => void removeBackup(url)}
                    onCancel={() => setConfirmDel(null)}
                    className="rounded-lg bg-vb-surface-2/50 px-2.5 py-2"
                  />
                )
              }
            >
              <div className="flex items-center gap-2.5 px-2.5 py-2">
                <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", dotOf(st))} />
                <div className="min-w-0 flex-1">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span className="tnum shrink-0 text-[10px] font-medium text-vb-silver-faint">№{k + 1}</span>
                    <CopyIp text={host} copy={host} className="text-[12px] text-vb-fg" />
                    {serving && (
                      <span className="shrink-0 rounded-md border border-vb-warn/35 bg-vb-warn/[0.08] px-1.5 py-[3px] text-[10px] font-medium leading-none text-vb-warn">
                        работает вместо основного
                      </span>
                    )}
                  </div>
                  <div className="mt-1 flex min-w-0 items-center gap-1.5 whitespace-nowrap text-[11px] leading-none text-vb-silver-faint">
                    {geoBusy[hostPort(url)] && !g ? <Loader2 className="h-3 w-3 animate-spin" /> : <Country g={g} />}
                    {live === "down" ? (
                      <span className="truncate text-vb-loss">
                        {g?.country_code && "· "}не работает{st?.reason ? `: ${st.reason.charAt(0).toLowerCase()}${st.reason.slice(1)}` : ""}
                      </span>
                    ) : (
                      typeof st?.ms === "number" && (
                        <span className={cn("tnum font-mono", live === "slow" || live === "unstable" ? "text-vb-warn" : "")}>
                          {g?.country_code && "· "}
                          {st.ms} мс
                        </span>
                      )
                    )}
                  </div>
                  {st?.muted && live === "down" && <MutedLine onUnmute={() => void setAlertMuted(url, false).catch(() => {})} />}
                </div>
                <div className="flex shrink-0 items-center opacity-0 transition-opacity focus-within:opacity-100 group-hover/b:opacity-100">
                  <button
                    type="button"
                    onClick={() => onRecheck(url)}
                    disabled={busy || geoBusy[hostPort(url)]}
                    title="Перепроверить гео и доступность"
                    className="rounded-lg p-1.5 text-vb-silver-faint transition-colors hover:bg-vb-surface-2 hover:text-vb-silver disabled:opacity-35"
                  >
                    {geoBusy[hostPort(url)] ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <RefreshCw className="h-3.5 w-3.5" />}
                  </button>
                  <button
                    type="button"
                    onClick={() => setConfirmDel(url)}
                    disabled={busy}
                    title="Убрать резерв"
                    className="rounded-lg p-1.5 text-vb-silver-faint transition-colors hover:bg-vb-loss/10 hover:text-vb-loss disabled:opacity-35"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            </InPlaceConfirm>
          </motion.div>
        );
      })}

      <AnimatePresence initial={false} mode="wait">
        {adding ? (
          <motion.div
            key="form"
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}
            className="relative -mx-1 -mb-1 overflow-hidden"
          >
            {/* Без рамки и заголовка: поле и кнопки одной строкой под именем.
                Запас 4 px вокруг - чтобы подсветку поля не резало. */}
            <div className="p-1 pl-3.5 pt-1.5">
              {phase === "confirm" ? (
                <div className="space-y-2">
                  {warnings.map((w, k) => (
                    <div
                      key={k}
                      className={cn(
                        "rounded-lg border p-2.5",
                        w.tone === "loss" ? "border-vb-loss/40 bg-vb-loss/[0.06]" : "border-vb-warn/35 bg-vb-warn/[0.06]",
                      )}
                    >
                      <div
                        className={cn(
                          "flex items-center gap-1.5 text-[12px] font-medium",
                          w.tone === "loss" ? "text-vb-loss" : "text-vb-warn",
                        )}
                      >
                        <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                        {w.title}
                      </div>
                      <p className="mt-1 text-[11px] leading-snug text-vb-silver">{w.text}</p>
                    </div>
                  ))}
                </div>
              ) : null}
              {error && <p className="mb-1.5 text-[12px] text-vb-loss">{error}</p>}
              <div className={cn("flex items-center gap-2", phase === "confirm" && "mt-2")}>
                {phase !== "confirm" && (
                  <div className="min-w-0 flex-1">
                    <ProxyInputField input={input} autoFocus compact onEnter={() => void submit()} />
                  </div>
                )}
                {phase === "confirm" ? (
                  <Button
                    variant={danger ? "danger" : "primary"}
                    size="sm"
                    onClick={() => pending && void save(pending)}
                  >
                    {danger ? "Всё равно добавить" : "Добавить резерв"}
                  </Button>
                ) : (
                  <Button
                    variant="primary"
                    size="sm"
                    onClick={() => void submit()}
                    disabled={!input.parsed || phase !== "input" || busy}
                  >
                    {phase !== "input" && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                    {phase === "checking" ? "Проверяю…" : phase === "saving" ? "Добавляю…" : "Добавить"}
                  </Button>
                )}
                <button
                  type="button"
                  onClick={close}
                  disabled={phase === "saving"}
                  title="Отмена"
                  aria-label="Отмена"
                  className="shrink-0 rounded-lg p-1.5 text-vb-silver-faint transition-colors hover:bg-vb-surface-2 hover:text-vb-silver disabled:opacity-40"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          </motion.div>
        ) : (
          backups.length < MAX_BACKUPS && (
            <motion.button
              key="plus"
              type="button"
              initial={reduce ? { opacity: 0 } : { opacity: 0, x: -6 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, transition: { duration: 0.12 } }}
              transition={{ duration: 0.24, delay: reduce ? 0 : 0.1 + backups.length * 0.05, ease: [0.22, 1, 0.36, 1] }}
              onClick={() => setAdding(true)}
              disabled={busy}
              aria-label="Добавить резервный прокси"
              className="relative mt-0.5 flex items-center gap-1.5 rounded-md px-2.5 py-1 text-[12px] text-vb-silver-faint transition-colors hover:text-vb-emerald disabled:opacity-40"
            >
              {tree && <motion.span {...tick(backups.length)} aria-hidden className="absolute -left-[15px] top-1/2 h-px w-[15px] origin-left bg-vb-border-strong/80" />}
              <Plus className="h-3 w-3" aria-hidden />
              {backups.length ? "Добавить ещё резервный прокси" : "Добавить резервный прокси"}
            </motion.button>
          )
        )}
      </AnimatePresence>
    </div>
  );
}
