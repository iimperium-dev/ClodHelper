import { getCurrentWindow } from "@tauri-apps/api/window";
import { Minus, Square, X } from "lucide-react";
import type { ReactNode } from "react";
import { isLinux, isMac, isWindows } from "../lib/platform";
import { BrandMark } from "./BrandMark";
import { NotificationBell } from "./NotificationBell";

/*
  Кастомный titlebar вместо нативной «брови» Windows (decorations: false).
  - data-tauri-drag-region - перетаскивание окна (тянуть можно за бар и
    за заголовок; кнопки без атрибута - клики работают как клики).
  - Крестик прячет в трей (CloseRequested перехватывается в lib.rs) -
    полный выход по-прежнему через меню трея.
  - Кнопки в стиле Windows 11: широкие зоны, ховер; close - красный.

  macOS: окно с нативным «светофором» поверх контента (titleBarStyle
  Overlay в tauri.macos.conf.json) - свои кнопки не рисуем, бар остаётся
  только drag-областью той же высоты.
  title - подпись слева (мастер): знак программы и «Настройка Clod Helper»;
  на Mac - после «светофора». Подпись не ловит мышь: тянуть окно можно и за неё.

  Linux: у окна родная рамка (tauri.linux.conf.json): кнопки, заголовок и
  перетаскивание - её, здесь только колокольчик, как на macOS. Без
  колокольчика (мастер) полосы нет совсем: пустая была бы лишней.
*/
export function Titlebar({ bell = true, title }: { bell?: boolean; title?: ReactNode }) {
  const win = getCurrentWindow();
  const caption = title ? (
    <span className="pointer-events-none flex min-w-0 items-center gap-2 text-[12px] text-vb-silver-dim">
      <BrandMark size={14} withStatus={false} />
      <span className="truncate">{title}</span>
    </span>
  ) : null;

  if (isLinux && !bell) return null;

  if (!isWindows) {
    return (
      <header
        data-tauri-drag-region
        className="z-sticky flex h-9 shrink-0 select-none items-stretch justify-end border-b border-vb-border/60 bg-vb-bg/90"
      >
        {caption && (
          <div data-tauri-drag-region className={`flex min-w-0 flex-1 items-center ${isMac ? "pl-20" : "pl-3.5"}`}>
            {caption}
          </div>
        )}
        {bell && <NotificationBell />}
      </header>
    );
  }

  return (
    <header
      data-tauri-drag-region
      className="z-sticky flex h-9 shrink-0 select-none items-center justify-between border-b border-vb-border/60 bg-vb-bg/90"
    >
      {/* Слева пусто: имя приложения живёт в бренд-блоке сайдбара (в мастере -
          подпись). Пустая зона остаётся drag-областью. */}
      <div data-tauri-drag-region className="flex h-full min-w-0 flex-1 items-center pl-3.5">
        {caption}
      </div>

      <div className="flex h-full items-stretch">
        {bell && <NotificationBell />}
        <button
          type="button"
          aria-label="Свернуть"
          onClick={() => void win.minimize()}
          className="flex w-11 items-center justify-center text-vb-silver-dim transition-colors duration-150 hover:bg-white/[0.06] hover:text-vb-fg"
        >
          <Minus className="h-3.5 w-3.5" strokeWidth={2.25} />
        </button>
        <button
          type="button"
          aria-label="Развернуть"
          onClick={() => void win.toggleMaximize()}
          className="flex w-11 items-center justify-center text-vb-silver-dim transition-colors duration-150 hover:bg-white/[0.06] hover:text-vb-fg"
        >
          <Square className="h-3 w-3" strokeWidth={2.25} />
        </button>
        <button
          type="button"
          aria-label="Закрыть (в трей)"
          onClick={() => void win.close()}
          className="flex w-11 items-center justify-center text-vb-silver-dim transition-colors duration-150 hover:bg-vb-loss hover:text-white"
        >
          <X className="h-3.5 w-3.5" strokeWidth={2.25} />
        </button>
      </div>
    </header>
  );
}
