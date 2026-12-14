import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import { TRAY_PROXY_INTENT } from "./api";
import { setProxyIntent, type ProxyIntent } from "./proxyCause";

/*
  Трей - отдельное окно: кнопка «Заменить пароль», «Добавить запасной
  прокси», «Добавить прокси» или «Открыть прокси» шлёт сюда событие, а главное окно делает то же, что «Обзор» по
  такой кнопке: кладёт просьбу для «Прокси» и открывает этот раздел.
*/
export function useTrayProxyIntent(onIntent: () => void, accepts: () => boolean = () => true) {
  const cb = useRef(onIntent);
  cb.current = onIntent;
  const ok = useRef(accepts);
  ok.current = accepts;
  useEffect(() => {
    const un = listen<ProxyIntent>(TRAY_PROXY_INTENT, (e) => {
      const i = e.payload;
      if (i?.kind !== "add" && i?.kind !== "open" && !(i?.kind === "replace" && typeof i.url === "string")) return;
      // Пока нельзя (например, идёт мастер) - просьбу не запоминаем совсем.
      if (!ok.current()) return;
      setProxyIntent(i);
      cb.current();
    });
    return () => void un.then((f) => f()).catch(() => {});
  }, []);
}
