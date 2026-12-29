; Never force-close a live agent session. The existing checker also detects
; the Electron daemon, which runs under the desktop executable name.
!macro customCheckAppRunning
  IfFileExists "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" 0 +2
    StrCpy $PowerShellPath "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  InitPluginsDir
  File /oname=$PLUGINSDIR\close-app.ps1 "${BUILD_RESOURCES_DIR}\close-app.ps1"
  Push $0
  tavCheck:
    nsExec::ExecToLog '"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\close-app.ps1" "$INSTDIR\${APP_EXECUTABLE_FILENAME}" Check'
    Pop $0
    StrCmp $0 0 0 tavBusy
    nsExec::ExecToLog '"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\close-app.ps1" "$INSTDIR\tavcode-daemon.exe" Check'
    Pop $0
    StrCmp $0 0 tavReady
  tavBusy:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "請先等工作完成，再從系統匣選擇「結束並停止背景服務」，然後按「重試」。" /SD IDCANCEL IDRETRY tavCheck
    SetErrorLevel 2
    Quit
  tavReady:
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
