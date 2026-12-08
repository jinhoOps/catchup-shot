; Catchup NSIS 설치 프로그램 훅 (tauri.conf.json > bundle.windows.nsis.installerHooks)
;
; 앱 데이터(%LOCALAPPDATA%\Catchup)는 설치 폴더와 같은 곳에 있습니다. 기본 제거 과정은 설치한 파일만 지우고
; 앱 데이터는 남깁니다. 사용자가 제거 화면에서 "앱 데이터 삭제"를 골랐을 때만, 그리고 업데이트 중이 아닐 때만
; 앱이 만든 파일(색인 DB, 설정, 썸네일, 끌기용 PNG 사본)을 지웁니다.
;
; 사용자의 스크린샷은 감시 폴더(사진\Screenshots 등)에 있고 여기서는 절대 건드리지 않습니다.
; 폴더 통째로 지우지(RMDir /r) 않고 이름을 아는 항목만 지운 뒤, 비었을 때만 폴더를 치웁니다.

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RMDir /r "$LOCALAPPDATA\Catchup\thumbs"
    RMDir /r "$LOCALAPPDATA\Catchup\drag"
    Delete "$LOCALAPPDATA\Catchup\catchup.db"
    Delete "$LOCALAPPDATA\Catchup\catchup.db-wal"
    Delete "$LOCALAPPDATA\Catchup\catchup.db-shm"
    Delete "$LOCALAPPDATA\Catchup\catchup.db-journal"
    Delete "$LOCALAPPDATA\Catchup\settings.json"
    Delete "$LOCALAPPDATA\Catchup\settings.json.tmp"
    Delete "$LOCALAPPDATA\Catchup\settings.json.bad"
    Delete "$LOCALAPPDATA\Catchup\update-check.json"
    RMDir "$LOCALAPPDATA\Catchup"
  ${EndIf}
!macroend
