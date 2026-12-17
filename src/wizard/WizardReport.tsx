import { useRef, useState } from "react";
import { ReportDialog } from "../components/ReportDialog";

/*
  «Сообщить о проблеме» в подвале мастера. Окно отчёта в программе живёт в
  «Настройках» и «Проверке по шагам», а их в мастере нет. Текст отчёта
  заполнен причиной, которую человек видит на экране.
*/
export function WizardReport({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement | null>(null);
  return (
    <>
      <button
        ref={btn}
        type="button"
        onClick={() => setOpen(true)}
        className="rounded text-[12px] text-vb-silver-faint underline-offset-2 transition-colors hover:text-vb-silver hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-vb-emerald/50"
      >
        Сообщить о проблеме
      </button>
      <ReportDialog open={open} onClose={() => setOpen(false)} returnFocusTo={btn} initialText={text} />
    </>
  );
}
