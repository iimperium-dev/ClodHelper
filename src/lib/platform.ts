/*
  Платформа, на которой запущено приложение. WebView macOS (WKWebView)
  отдаёт «Macintosh» в userAgent, WebKitGTK на Linux - «X11; Linux» (и под
  Wayland тоже). Отдельный плагин ради одного флага не нужен.
*/
export const isMac = /Macintosh|Mac OS X/.test(navigator.userAgent);
export const isLinux = !isMac && /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent);
export const isWindows = !isMac && !isLinux;

/** Название ОС для текстов интерфейса («при входе в Windows/macOS/Linux»). */
export const osName = isMac ? "macOS" : isLinux ? "Linux" : "Windows";
