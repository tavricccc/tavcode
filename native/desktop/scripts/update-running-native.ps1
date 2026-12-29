# Detached self-updater for native Rust + GPUI tavcode installation.
# Run via Task Scheduler (start-native-update.ps1) so it survives stopping tavcode-daemon.exe.
[CmdletBinding()]
param(
  [string]$BundleDir = "",
  [string]$InstallDir = "",
  [string]$RemoteHealth = ""
)
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path "$PSScriptRoot\..\..\..").Path
if (-not $BundleDir) { $BundleDir = Join-Path $repoRoot 'native\desktop\target\bundle' }
if (-not $InstallDir) { $InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\tavcode' }
$BundleDir = [System.IO.Path]::GetFullPath($BundleDir)
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
$log = Join-Path $env:LOCALAPPDATA 'tavcode-native-update.log'
$port = 4380
$url = "http://127.0.0.1:$port"
$desktopExe = Join-Path $InstallDir 'tavcode.exe'
$daemonExe = Join-Path $InstallDir 'tavcode-daemon.exe'

function Write-UpdateLog([string]$Message) {
  Add-Content -LiteralPath $log -Value "$(Get-Date -Format o) [NativeUpdate] $Message"
}

function Wait-TavcodeHealth([string]$Uri, [string]$ExpectedId, [int]$Seconds) {
  $until = (Get-Date).AddSeconds($Seconds)
  $reason = 'unknown'
  do {
    try {
      $health = Invoke-RestMethod -Uri $Uri -TimeoutSec 5 -Headers @{ 'Cache-Control' = 'no-cache' }
      if ($health.ok -and (-not $ExpectedId -or $health.environmentId -eq $ExpectedId)) {
        return $health
      }
      $reason = 'Unexpected environmentId'
    } catch {
      $reason = $_.Exception.Message
    }
    Start-Sleep -Seconds 2
  } while ((Get-Date) -lt $until)
  throw "Health check failed at $Uri - $reason"
}

function Test-TavcodeIdle {
  foreach ($state in 'running', 'waiting_subagent', 'needs_approval') {
    try {
      $threads = Invoke-RestMethod -Uri "$url/api/threads?status=$state&limit=1" -TimeoutSec 5
      if ($threads -and @($threads).Count -gt 0) { return $false }
    } catch {
      return $true
    }
  }
  return $true
}

function Stop-RunningNative {
  $uiProcs = @(Get-Process -Name tavcode -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $desktopExe })
  foreach ($p in $uiProcs) {
    Write-UpdateLog "Stopping desktop UI PID $($p.Id)"
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
  }
  try {
    $null = Invoke-RestMethod -Method Post -Uri "$url/api/shutdown" -TimeoutSec 5
    Write-UpdateLog "Requested graceful daemon shutdown"
  } catch {
    Write-UpdateLog "Graceful shutdown request skipped: $($_.Exception.Message)"
  }
  $deadline = (Get-Date).AddSeconds(20)
  while ((Get-Date) -lt $deadline) {
    $aliveUi = @(Get-Process -Name tavcode -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $desktopExe })
    $aliveDaemon = @(Get-Process -Name tavcode-daemon -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $daemonExe })
    if ($aliveUi.Count -eq 0 -and $aliveDaemon.Count -eq 0) { break }
    Start-Sleep -Milliseconds 300
  }
  foreach ($p in @(Get-Process -Name tavcode-daemon -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $daemonExe })) {
    Write-UpdateLog "Force-stopping lingering daemon PID $($p.Id)"
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
  }
  Start-Sleep -Milliseconds 500
}

function Copy-BundleToInstall([string]$SourceDir, [string]$TargetDir) {
  foreach ($file in '.tavcode-bundle', 'tavcode.exe', 'tavcode-daemon.exe', 'icon.ico', 'icon.png') {
    $src = Join-Path $SourceDir $file
    if (Test-Path -LiteralPath $src -PathType Leaf) {
      Copy-Item -LiteralPath $src -Destination (Join-Path $TargetDir $file) -Force
    }
  }
  $srcWeb = Join-Path $SourceDir 'web-dist'
  $dstWeb = Join-Path $TargetDir 'web-dist'
  if (Test-Path -LiteralPath $srcWeb -PathType Container) {
    if (Test-Path -LiteralPath $dstWeb) {
      Remove-Item -LiteralPath $dstWeb -Recurse -Force
    }
    Copy-Item -LiteralPath $srcWeb -Destination $dstWeb -Recurse -Force
  }
}

$backup = $null
try {
  Write-UpdateLog "Starting native update from $BundleDir -> $InstallDir"
  foreach ($req in '.tavcode-bundle', 'tavcode.exe', 'tavcode-daemon.exe', 'web-dist\index.html', 'icon.ico') {
    if (-not (Test-Path -LiteralPath (Join-Path $BundleDir $req) -PathType Leaf)) {
      throw "Bundle missing required file: $req"
    }
  }
  if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
    throw "Install directory not found: $InstallDir"
  }

  $identity = ''
  try {
    $h = Invoke-RestMethod -Uri "$url/api/health" -TimeoutSec 4 -Headers @{ 'Cache-Control' = 'no-cache' }
    if ($h.ok -and $h.environmentId) { $identity = [string]$h.environmentId }
  } catch {
    Write-UpdateLog "Daemon not currently reachable; proceeding without live identity"
  }

  if ($identity) {
    Write-UpdateLog "Waiting for all threads on $identity to become idle"
    $idleSince = $null
    $deadline = (Get-Date).AddMinutes(15)
    while ($true) {
      if ((Get-Date) -gt $deadline) { throw 'Idle wait expired. No changes made.' }
      if (Test-TavcodeIdle) {
        if ($null -eq $idleSince) { $idleSince = Get-Date }
        if (((Get-Date) - $idleSince).TotalSeconds -ge 6) { break }
      } else {
        $idleSince = $null
      }
      Start-Sleep -Seconds 2
    }
  }

  $backup = Join-Path $env:TEMP ("tavcode-native-backup-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
  New-Item -ItemType Directory -Path $backup -Force | Out-Null
  Copy-BundleToInstall $InstallDir $backup
  Write-UpdateLog "Backed up current install to $backup"

  Stop-RunningNative

  try {
    Copy-BundleToInstall $BundleDir $InstallDir
    Write-UpdateLog "Copied updated native binaries and web-dist into $InstallDir"

    $ui = Start-Process -FilePath $desktopExe -WorkingDirectory $InstallDir -PassThru
    Write-UpdateLog "Launched updated tavcode.exe PID $($ui.Id)"

    $null = Wait-TavcodeHealth "$url/api/health" $identity 30
    if ($RemoteHealth) {
      $null = Wait-TavcodeHealth $RemoteHealth $identity 60
    }
    Write-UpdateLog "Update verified healthy (env=$identity)"
  } catch {
    Write-UpdateLog "Update failed, rolling back: $_"
    Stop-RunningNative
    Copy-BundleToInstall $backup $InstallDir
    $null = Start-Process -FilePath $desktopExe -WorkingDirectory $InstallDir -PassThru
    $null = Wait-TavcodeHealth "$url/api/health" $identity 30
    throw "Rolled back after update failure: $_"
  }
} catch {
  Write-UpdateLog "ERROR: $_"
  throw
} finally {
  if ($backup -and (Test-Path -LiteralPath $backup)) {
    Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction SilentlyContinue
  }
}
