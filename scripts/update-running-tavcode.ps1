# Run under Task Scheduler, independently of the daemon being replaced.
[CmdletBinding()]
param(
  [Parameter(Mandatory)][ValidateSet('Probe','Apply')] [string]$Mode,
  [Parameter(Mandatory)][string]$DaemonHash,
  [string]$RemoteHealth
)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:LOCALAPPDATA 'Programs/tavcode'
$exe = Join-Path $root 'tavcode.exe'
$live = Join-Path $root 'resources'
$stage = (Resolve-Path "$PSScriptRoot/../release/win-unpacked/resources").Path
$log = Join-Path $env:LOCALAPPDATA 'tavcode-update.log'
$pidFile = Join-Path $env:APPDATA '@tavcode/desktop/daemon.pid'
$port = if ($Mode -eq 'Probe') { 54381 } else { 4380 }
$url = "http://127.0.0.1:$port"
function Write-UpdateLog($Message) {
  Add-Content -LiteralPath $log -Value "$(Get-Date -Format o) [$Mode] $Message"
}
function Start-TavcodeService($Resources) {
  $prevHost = $env:TAVCODE_DAEMON_HOST
  $prevPort = $env:TAVCODE_DAEMON_PORT
  $prevWeb = $env:TAVCODE_WEB_DIST_DIR
  $prevRunAsNode = $env:ELECTRON_RUN_AS_NODE
  try {
    $env:TAVCODE_DAEMON_HOST = '127.0.0.1'
    $env:TAVCODE_DAEMON_PORT = "$port"
    $env:TAVCODE_WEB_DIST_DIR = "$Resources/web"
    $env:ELECTRON_RUN_AS_NODE = '1'
    $process = Start-Process -FilePath $exe -ArgumentList ('"{0}/daemon/index.cjs"' -f $Resources) -WorkingDirectory "$Resources/daemon" -WindowStyle Hidden -PassThru
    if ($Mode -eq 'Apply') { Set-Content -LiteralPath $pidFile -Value $process.Id }
    Write-UpdateLog "Launched PID $($process.Id)"
    return $process
  } finally {
    if ($null -eq $prevHost) { Remove-Item Env:TAVCODE_DAEMON_HOST -ErrorAction SilentlyContinue } else { $env:TAVCODE_DAEMON_HOST = $prevHost }
    if ($null -eq $prevPort) { Remove-Item Env:TAVCODE_DAEMON_PORT -ErrorAction SilentlyContinue } else { $env:TAVCODE_DAEMON_PORT = $prevPort }
    if ($null -eq $prevWeb) { Remove-Item Env:TAVCODE_WEB_DIST_DIR -ErrorAction SilentlyContinue } else { $env:TAVCODE_WEB_DIST_DIR = $prevWeb }
    if ($null -eq $prevRunAsNode) { Remove-Item Env:ELECTRON_RUN_AS_NODE -ErrorAction SilentlyContinue } else { $env:ELECTRON_RUN_AS_NODE = $prevRunAsNode }
  }
}
function Restart-TavcodeDesktop($DaemonPid) {
  $uiProcs = @(Get-Process -Name tavcode -ErrorAction SilentlyContinue | Where-Object { $_.Id -ne $DaemonPid -and $_.Path -eq $exe })
  if ($uiProcs.Count -gt 0) {
    Write-UpdateLog "Stopping $($uiProcs.Count) desktop UI process(es)"
    foreach ($p in $uiProcs) {
      Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    }
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline) {
      $remaining = @(Get-Process -Name tavcode -ErrorAction SilentlyContinue | Where-Object { $_.Id -ne $DaemonPid -and $_.Path -eq $exe })
      if ($remaining.Count -eq 0) { break }
      Start-Sleep -Milliseconds 300
    }
  }
  $prevRunAsNode = $env:ELECTRON_RUN_AS_NODE
  try {
    Remove-Item Env:ELECTRON_RUN_AS_NODE -ErrorAction SilentlyContinue
    $ui = Start-Process -FilePath $exe -WorkingDirectory $root -PassThru
    Write-UpdateLog "Relaunched desktop UI PID $($ui.Id)"
  } finally {
    if ($null -ne $prevRunAsNode) { $env:ELECTRON_RUN_AS_NODE = $prevRunAsNode }
  }
}
function Wait-TavcodeHealth($Uri, $ExpectedId, $Seconds) {
  $until = (Get-Date).AddSeconds($Seconds)
  do {
    try {
      $health = Invoke-RestMethod -Uri $Uri -TimeoutSec 5 -Headers @{'Cache-Control'='no-cache'}
      if ($health.ok -and (!$ExpectedId -or $health.environmentId -eq $ExpectedId)) { return $health }
      $reason = 'Unexpected environment'
    } catch { $reason = $_.Exception.Message }
    Start-Sleep -Seconds 2
  } while ((Get-Date) -lt $until)
  throw "Health check failed at $Uri - $reason"
}
function Assert-TavcodeBuild {
  if ((Get-FileHash "$stage/daemon/index.cjs").Hash -ne $DaemonHash) { throw 'Staged daemon changed' }
  node "$PSScriptRoot/verify-desktop-runtime.mjs" "$live/app.asar" "$stage/app.asar"
  if ($LASTEXITCODE) { throw 'Desktop runtime changed. Use installer.' }
  if (!(Test-Path "$stage/web/index.html")) { throw 'Missing web build' }
}
function Stop-TavcodeService($Process) {
  if ($Process.HasExited) { return }
  $listener = Get-NetTCPConnection -LocalPort $port -State Listen
  if ($listener.OwningProcess -ne $Process.Id -or $Process.Path -ne $exe) { throw 'Unexpected listener' }
  $response = Invoke-RestMethod -Method Post -Uri "$url/api/shutdown" -TimeoutSec 5
  if (!$response.ok -or !$Process.WaitForExit(30000)) { throw 'Shutdown did not complete' }
}
function Test-TavcodeIdle {
  foreach ($state in 'running','waiting_subagent','needs_approval') {
    $threads = Invoke-RestMethod -Uri "$url/api/threads?status=$state&limit=1" -TimeoutSec 5
    if ($threads.Count) { return $false }
  }
  return $true
}
try {
  Write-UpdateLog "Starting worker $PID"
  Assert-TavcodeBuild
  if ($Mode -eq 'Probe') {
    $env:TAVCODE_DATA_DIR = Join-Path $env:TEMP "tavcode-probe-$PID"
    $probe = Start-TavcodeService $stage
    $null = Wait-TavcodeHealth "$url/api/health" '' 25
    if ($probe.HasExited -or (Get-NetTCPConnection -LocalPort $port -State Listen).OwningProcess -ne $probe.Id) { throw 'Wrong probe process' }
    Write-UpdateLog "Probe ready at $url with isolated data $env:TAVCODE_DATA_DIR"
    exit 0
  }
  if (!$RemoteHealth -or ([uri]$RemoteHealth).Scheme -ne 'https') { throw 'HTTPS health URL required' }
  $old = Get-Process -Id ([int](Get-Content $pidFile))
  $identity = (Wait-TavcodeHealth "$url/api/health" '' 10).environmentId
  $null = Wait-TavcodeHealth $RemoteHealth $identity 20
  Write-UpdateLog "Waiting for idle on $identity"
  $idleSince = $null
  $deadline = (Get-Date).AddHours(6)
  while ($true) {
    if ((Get-Date) -gt $deadline) { throw 'Idle wait expired. No changes made.' }
    if (Test-TavcodeIdle) {
      $idleSince ??= Get-Date
      if (((Get-Date) - $idleSince).TotalSeconds -ge 10) { break }
    } else { $idleSince = $null }
    Start-Sleep -Seconds 3
  }
  Assert-TavcodeBuild
  $previous = @{}
  $files = Get-ChildItem "$stage/daemon","$stage/web" -File -Recurse
  foreach ($file in $files) {
    $target = Join-Path $live ([IO.Path]::GetRelativePath($stage,$file.FullName))
    if (Test-Path -LiteralPath $target) {
      if ((Get-FileHash -LiteralPath $target).Hash -eq (Get-FileHash -LiteralPath $file.FullName).Hash) { continue }
      $previous[$target] = [IO.File]::ReadAllBytes($target)
    } else {
      $null = New-Item -ItemType Directory -Force -Path (Split-Path $target)
      Copy-Item -LiteralPath $file.FullName -Destination $target
    }
  }
  if (!(Test-TavcodeIdle)) { throw 'New activity before shutdown' }
  Write-UpdateLog "Switching from PID $($old.Id)"
  try {
    Stop-TavcodeService $old
    foreach ($target in $previous.Keys) {
      $source = Join-Path $stage ([IO.Path]::GetRelativePath($live,$target))
      Copy-Item -LiteralPath $source -Destination $target -Force
    }
    if ((Get-FileHash "$live/daemon/index.cjs").Hash -ne $DaemonHash) { throw 'Daemon verification failed' }
    $newProcess = Start-TavcodeService $live
    $null = Wait-TavcodeHealth "$url/api/health" $identity 30
    $null = Wait-TavcodeHealth $RemoteHealth $identity 90
    if ($newProcess.HasExited -or (Get-NetTCPConnection -LocalPort $port -State Listen).OwningProcess -ne $newProcess.Id) { throw 'Wrong service process' }
    Write-UpdateLog "Verified local and remote service PID $($newProcess.Id) SHA256 $DaemonHash"
    Restart-TavcodeDesktop $newProcess.Id
  } catch {
    Write-UpdateLog "Switch failed: $_"
    if (!$old.HasExited) { throw }
    if ($newProcess -and !$newProcess.HasExited) { Stop-TavcodeService $newProcess }
    foreach ($target in $previous.Keys) { [IO.File]::WriteAllBytes($target,$previous[$target]) }
    $null = Start-TavcodeService $live
    $null = Wait-TavcodeHealth "$url/api/health" $identity 30
    $null = Wait-TavcodeHealth $RemoteHealth $identity 90
    throw 'Restored and verified previous service'
  }
} catch {
  Write-UpdateLog "ERROR $_"
  throw
}
