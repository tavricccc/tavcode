# Run after npm run package:win. The interactive task is independent of Tavcode.
[CmdletBinding()]
param(
  [Parameter(Mandatory)][ValidateSet('Probe','Apply')] [string]$Mode,
  [string]$RemoteHealth
)
$ErrorActionPreference = 'Stop'
if ($Mode -eq 'Apply' -and (!$RemoteHealth -or $RemoteHealth -notmatch '^https://[a-zA-Z0-9.-]+(:[0-9]+)?/api/health$')) {
  throw 'Apply requires an HTTPS /api/health URL'
}
$name = "Tavcode-Update-$Mode"
$existing = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
if ($existing -and $existing.State -eq 'Running') { throw 'Update already running' }
$file = Join-Path $PSScriptRoot 'update-running-tavcode.ps1'
if ($existing -and $existing.Actions.Arguments -notlike "*$file*") { throw 'Task name already used' }
$hash = (Get-FileHash "$PSScriptRoot/../release/win-unpacked/resources/daemon/index.cjs").Hash
$arguments = '-NoProfile -NonInteractive -WindowStyle Hidden -File "{0}" -Mode {1} -DaemonHash {2}' -f $file,$Mode,$hash
if ($Mode -eq 'Apply') { $arguments += " -RemoteHealth $RemoteHealth" }
$action = New-ScheduledTaskAction -Execute (Get-Command pwsh).Source -Argument $arguments
$who = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Hours 7)
Register-ScheduledTask -TaskName $name -Action $action -Principal $who -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName $name
Get-ScheduledTask -TaskName $name | Select-Object TaskName,State
