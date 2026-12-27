!macro customCheckAppRunning
  ; 32-bit PowerShell cannot read the image path of x64 Electron processes.
  IfFileExists "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" 0 +2
    StrCpy $PowerShellPath "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  InitPluginsDir
  File /oname=$PLUGINSDIR\close-app.ps1 "${BUILD_RESOURCES_DIR}\close-app.ps1"
  Push $0
  StrCpy $0 "Check"
  tavCheck:
    nsExec::ExecToLog '"$PowerShellPath" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\close-app.ps1" "$INSTDIR\${APP_EXECUTABLE_FILENAME}" "$0"'
    Pop $0
    StrCmp $0 0 tavDone
    StrCmp $0 10 0 tavFailed
    ${ifNot} ${isUpdated}
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$(appRunning)" /SD IDOK IDOK tavClose
      Quit
    ${endIf}
  tavClose:
    DetailPrint "$(appClosing)"
    StrCpy $0 "Close"
    Goto tavCheck
  tavFailed:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(appCannotBeClosed)" /SD IDCANCEL IDRETRY tavClose
    Quit
  tavDone:
  Pop $0
!macroend

