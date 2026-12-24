//! Спрятать окно вместе со страницей.
//!
//! Windows: `hide()` у окна Tauri прячет только рамку. WebView2 внутри об этом
//! не знает: страница остаётся `visible`, кадры и анимации идут (замер: около
//! 80% одного ядра на оба скрытых окна), а проверки `document.hidden` в
//! интерфейсе не срабатывают. Свёрнутое окно - то же самое. Поэтому вместе с
//! окном прячем и сам webview (`Webview::hide`: ShowWindow + SetIsVisible у
//! WebView2), а при показе возвращаем его до показа окна.
//!
//! macOS: окна не трогаем. Меню значка и уведомление там - подменённые
//! панели (см. `mac_popup_window`), а WebKit и так считает скрытое окно
//! скрытым. Там функции - обычные `hide()`/`show()`.

use tauri::{Manager, WebviewWindow};

/// Окна, у которых webview сейчас спрятан (метки). Нужен, чтобы частые
/// события (Resized при перетаскивании) не гоняли лишние вызовы.
#[cfg(windows)]
static PARKED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Отметить окно спрятанным (`true`) или показанным. Возвращает `true`, если
/// отметка сменилась - тогда и нужно звать webview.
#[cfg(windows)]
fn mark(label: &str, parked: bool) -> bool {
    let mut list = PARKED.lock().unwrap_or_else(|e| e.into_inner());
    let pos = list.iter().position(|l| l == label);
    match (parked, pos) {
        (true, None) => {
            list.push(label.to_string());
            true
        }
        (false, Some(i)) => {
            list.swap_remove(i);
            true
        }
        _ => false,
    }
}

/// Окно закрыто насовсем (пересоздаётся после сбоя WebView2): забыть
/// отметку, иначе новое окно с той же меткой считалось бы уже спрятанным.
#[cfg(windows)]
pub fn forget(label: &str) {
    mark(label, false);
}

/// Спрятать только страницу (окно уже скрыто или свёрнуто).
pub fn park(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        // Не вышло - снять отметку, чтобы следующая попытка повторила вызов.
        if mark(win.label(), true) && AsRef::<tauri::Webview>::as_ref(win).hide().is_err() {
            mark(win.label(), false);
        }
    }
    #[cfg(not(windows))]
    let _ = win;
}

/// Вернуть страницу (перед показом окна или после разворачивания).
pub fn unpark(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        if mark(win.label(), false) && AsRef::<tauri::Webview>::as_ref(win).show().is_err() {
            mark(win.label(), true);
        }
    }
    #[cfg(not(windows))]
    let _ = win;
}

/// Спрятать окно и страницу.
pub fn hide(win: &WebviewWindow) {
    let _ = win.hide();
    park(win);
}

/// Показать окно: сначала страницу, потом окно - так окно появляется уже с
/// содержимым, а не пустым.
pub fn show(win: &WebviewWindow) {
    unpark(win);
    let _ = win.show();
}

/// То же для `tauri::Window` из `on_window_event`.
pub fn hide_by_label(app: &tauri::AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        hide(&w);
    }
}

/// Привести страницу в соответствие с окном: свёрнутое - без страницы,
/// видимое - со страницей. Зовётся при сворачивании и разворачивании
/// (Resized) и при получении фокуса (страховка от показа в обход `show`).
/// Скрытое в трей окно не трогаем: его страницу вернёт `show`.
pub fn on_resized(app: &tauri::AppHandle, label: &str) {
    #[cfg(windows)]
    {
        if let Some(w) = app.get_webview_window(label) {
            if w.is_minimized().unwrap_or(false) {
                park(&w);
            } else if w.is_visible().unwrap_or(false) {
                unpark(&w);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (app, label);
}

/// Из `on_window_event` - не сразу, а следующим шагом цикла окна.
///
/// Windows: обработчик события окна выполняется внутри цикла сообщений
/// библиотеки окна (tao). Спрятать или показать webview - это ShowWindow у
/// окна WebView2, а он синхронно шлёт сообщения тому же потоку. Библиотека
/// окна получает их, пока её обработчик ещё не вернулся, и падает: «either
/// event handler is re-entrant» (сбой rs-a75c9, 1.0.0 и 1.1.0, стек через
/// SendMessageW). `run_on_main_thread` ставит действие в очередь цикла:
/// оно выполнится, когда текущий обработчик уже закончился.
pub fn defer_hide(app: &tauri::AppHandle, label: &str) {
    let (handle, label) = (app.clone(), label.to_string());
    // Ошибка - цикл уже останавливается (выход): прятать нечего.
    let _ = app.run_on_main_thread(move || hide_by_label(&handle, &label));
}

/// `on_resized` следующим шагом цикла окна (см. `defer_hide`).
pub fn defer_sync(app: &tauri::AppHandle, label: &str) {
    let (handle, label) = (app.clone(), label.to_string());
    let _ = app.run_on_main_thread(move || on_resized(&handle, &label));
}

/// Кнопки трей-попапа прячут его сами (вместо `getCurrentWindow().hide()`,
/// который прятал только рамку).
#[tauri::command]
pub fn window_hide_self(window: WebviewWindow) {
    hide(&window);
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn mark_changes_only_on_transition() {
        assert!(mark("t-a", true));
        assert!(!mark("t-a", true));
        assert!(mark("t-b", true));
        assert!(mark("t-a", false));
        assert!(!mark("t-a", false));
        assert!(mark("t-b", false));
    }
}
