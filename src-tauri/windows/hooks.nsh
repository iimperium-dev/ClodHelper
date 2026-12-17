; Хуки установщика Clod Helper (tauri.conf.json, bundle.windows.nsis.installerHooks).

; Удаление (не обновление): снять настройки прокси программ из магазина
; Windows (WhatsApp), пока мост ещё на месте. Иначе программа так и ходила
; бы в мост, а без моста осталась бы без связи. Нечего снимать - сразу
; выход, без окна прав.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --store-apps-cleanup'
  ${EndIf}
!macroend
