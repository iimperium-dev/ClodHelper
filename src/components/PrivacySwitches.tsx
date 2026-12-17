import { Toggle } from "./Toggle";
import { cn } from "../lib/cn";
import { isLinux } from "../lib/platform";
import type { PrivacyKey } from "../lib/types";

export const PRIVACY_ITEMS: { key: PrivacyKey; title: string; hint: string; denseHint?: string }[] = [
  {
    key: "auto_update",
    title: "Обновлять автоматически",
    // Как в auto_update::decide: окно закрыто или свёрнуто, 10 минут без мыши и клавиатуры, мост затих.
    hint: "Когда окно закрыто или свёрнуто, компьютер простаивает и мост не занят",
    // Мастер: пояснение в строке с заголовком - полное перенеслось бы, и «Готово» на 700x580 прокручивалось бы.
    denseHint: "Когда окно закрыто, компьютер простаивает и мост не занят",
  },
  {
    key: "crash_reports",
    title: "Отправлять отчёты об ошибках",
    hint: "Только текст ошибки. Без адресов и паролей",
  },
  {
    key: "usage_stats",
    title: "Отправлять анонимную статистику",
    hint: "Раз в день, без адресов и паролей прокси",
  },
];

interface Props {
  values: Record<PrivacyKey, boolean>;
  onChange: (key: PrivacyKey, on: boolean) => void;
  /** Какие переключатели показать (по умолчанию все три). */
  keys?: PrivacyKey[];
  /** Префикс id: на экране может быть несколько списков. */
  idPrefix?: string;
  /** Плотнее: для мастера, где место поделено с кнопкой шага. Пояснение - в той же строке. */
  dense?: boolean;
  /** Размер переключателей (в настройках sm). */
  toggleSize?: "md" | "sm";
  /** Тише и плотнее: каждая строка - в одну строку (пояснение обрезается), переключатели
      маленькие и приглушённые. Для «Готово», где главное - что включено. */
  quiet?: boolean;
  className?: string;
}

/*
  Три переключателя списком: заголовок и пояснение строкой ниже (в мастере,
  dense, - в той же строке после заголовка: «Готово» помещается в окно без
  прокрутки). Вся строка кликабельна (label), пояснение связано через
  aria-describedby.
*/
export function PrivacySwitches({ values, onChange, keys, idPrefix = "privacy", dense, toggleSize = "md", quiet, className }: Props) {
  // Linux: пакет ставится только с паролем, тихого обновления нет - и переключателя тоже.
  const items = PRIVACY_ITEMS.filter((i) => (!keys || keys.includes(i.key)) && !(isLinux && i.key === "auto_update"));
  const tight = dense || quiet;
  return (
    <ul className={cn("divide-y divide-vb-border/60", className)}>
      {items.map((i) => {
        const id = `${idPrefix}-${i.key}`;
        const hint = (tight && i.denseHint) || i.hint;
        return (
          <li key={i.key} className={cn("flex items-center gap-3 first:pt-0 last:pb-0", quiet ? "py-1" : dense ? "py-1.5" : "py-2")}>
            <label
              htmlFor={id}
              title={quiet ? `${i.title}. ${hint}` : undefined}
              className={cn(
                "min-w-0 flex-1 cursor-pointer",
                quiet ? "flex items-baseline gap-x-2" : dense && "flex flex-wrap items-baseline gap-x-2",
              )}
            >
              <span className={cn("text-[13px]", quiet ? "shrink-0 text-vb-silver" : "text-vb-fg", !tight && "block")}>
                {i.title}
              </span>
              <span
                id={`${id}-hint`}
                className={cn("text-[12px] leading-snug text-vb-silver-faint", !tight && "block", quiet && "min-w-0 truncate")}
              >
                {hint}
              </span>
            </label>
            <Toggle
              size={quiet ? "sm" : toggleSize}
              tone={quiet ? "quiet" : undefined}
              id={id}
              describedBy={`${id}-hint`}
              checked={values[i.key]}
              onChange={(on) => onChange(i.key, on)}
            />
          </li>
        );
      })}
    </ul>
  );
}
