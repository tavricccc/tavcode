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

!macro customInstall
  ; Run one-time version-detected DB compaction when upgrading an existing installation.
  IfFileExists "$PROFILE\.tavcode\tavcode.db" 0 tavMigrateSkip
  IfFileExists "$INSTDIR\resources\daemon\index.cjs" 0 tavMigrateSkip
  IfFileExists "$INSTDIR\${APP_EXECUTABLE_FILENAME}" 0 tavMigrateSkip
    DetailPrint "Optimizing existing tavcode database..."
    Push $0
    System::Call 'Kernel32::SetEnvironmentVariable(t "ELECTRON_RUN_AS_NODE", t "1")'
    nsExec::ExecToLog '"$INSTDIR\${APP_EXECUTABLE_FILENAME}" "$INSTDIR\resources\daemon\index.cjs" --migrate-only'
    Pop $0
    System::Call 'Kernel32::SetEnvironmentVariable(t "ELECTRON_RUN_AS_NODE", i 0)'
    Pop $0
  tavMigrateSkip:
!macroend
