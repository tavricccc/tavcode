# Schedules a detached native self-update via Task Scheduler (waits until idle, swaps binaries + web-dist, relaunches).
[CmdletBinding()]
param(
  [string]$BundleDir = "",
  [string]$RemoteHealth = ""
)
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path "$PSScriptRoot\..\..\..").Path
if (-not $BundleDir) { $BundleDir = Join-Path $repoRoot 'native\desktop\target\bundle' }
$BundleDir = [System.IO.Path]::GetFullPath($BundleDir)
foreach ($req in '.tavcode-bundle', 'tavcode.exe', 'tavcode-daemon.exe', 'web-dist\index.html', 'icon.ico') {
  if (-not (Test-Path -LiteralPath (Join-Path $BundleDir $req) -PathType Leaf)) {
    throw "Missing $req in bundle: $BundleDir. Run package.ps1 first."
  }
}
$name = 'Tavcode-Native-Update'
$existing = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
if ($existing -and $existing.State -eq 'Running') {
  throw 'Native update task is already running'
}
$scriptFile = Join-Path $PSScriptRoot 'update-running-native.ps1'
$launcher = Join-Path $repoRoot 'scripts\run-hidden.vbs'
$pwsh = (Get-Command pwsh).Source
$wscript = Join-Path $env:SystemRoot 'System32\wscript.exe'
$argsStr = '//B //Nologo "{0}" "{1}" -NoProfile -NonInteractive -WindowStyle Hidden -File "{2}" -BundleDir "{3}"' -f $launcher, $pwsh, $scriptFile, $BundleDir
if ($RemoteHealth) {
  $argsStr += (' -RemoteHealth "{0}"' -f $RemoteHealth)
}
$action = New-ScheduledTaskAction -Execute $wscript -Argument $argsStr
$principal = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Hours 1)
Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName $name
Get-ScheduledTask -TaskName $name | Select-Object TaskName, State
