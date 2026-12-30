; Never force-close a live agent session. The existing checker also detects
; the Electron daemon, which runs under the desktop executable name.
!macro customCheckAppRunning
  IfFileExists "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" 0 +2
    StrCpy $PowerShellPath "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  InitPluginsDir
  File /oname=$PLUGINSDIR\close-app.ps1 "${BUILD_RESOURCES_DIR}\close-app.ps1"
  Push $0
  Push $1
  StrCpy $1 0
  tavCheck:
    nsExec::ExecToLog '"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\close-app.ps1" "$INSTDIR\${APP_EXECUTABLE_FILENAME}" Check'
    Pop $0
    StrCmp $0 0 0 tavBusy
    nsExec::ExecToLog '"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\close-app.ps1" "$INSTDIR\tavcode-daemon.exe" Check'
    Pop $0
    StrCmp $0 0 tavReady
  tavBusy:
    ; Electron starts this installer just before it exits, after its daemon has
    ; stopped safely. Wait for it, and speak up even in a silent update.
    ${if} ${isUpdated}
      IntOp $1 $1 + 1
      ${if} $1 < 60
        Sleep 500
        Goto tavCheck
      ${endIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "tavcode 還沒完全關閉，無法更新。請從系統匣選擇「結束並停止背景服務」，然後按「重試」。" IDRETRY tavCheck
      SetErrorLevel 2
      Quit
    ${endIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "請先等工作完成，再從系統匣選擇「結束並停止背景服務」，然後按「重試」。" /SD IDCANCEL IDRETRY tavCheck
    SetErrorLevel 2
    Quit
  tavReady:
  Pop $1
  Pop $0
!macroend

!define TAV_RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!macro customInstall
  ReadRegStr $0 HKCU "${TAV_RUN}" "${APP_ID}"
  StrCmp $0 '"$INSTDIR\${APP_EXECUTABLE_FILENAME}" --background' 0 tavDone
  WriteRegStr HKCU "${TAV_RUN}" "tavcode" "$0"
  IfErrors tavDone
  DeleteRegValue HKCU "${TAV_RUN}" "${APP_ID}"
  tavDone:
!macroend

!macro customUnInstall
  ${ifNot} ${isUpdated}
    ReadRegStr $0 HKCU "${TAV_RUN}" "tavcode"
    StrCmp $0 '"$INSTDIR\${APP_EXECUTABLE_FILENAME}" --background' 0 +2
    DeleteRegValue HKCU "${TAV_RUN}" "tavcode"
  ${endif}
!macroend
