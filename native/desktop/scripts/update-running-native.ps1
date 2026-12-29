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
      Write-UpdateLog "Could not confirm idle state: $($_.Exception.Message)"
      return $false
    }
  }
  return $true
}

function Get-InstalledDaemon {
  $daemon = @(Get-Process -Name tavcode-daemon -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $daemonExe })
  if (!$daemon.Count) { return }
  $owners = @(Get-NetTCPConnection -LocalPort $port -State Listen -ErrorAction Stop |
    Select-Object -ExpandProperty OwningProcess -Unique)
  if ($daemon.Count -ne 1 -or $owners.Count -ne 1 -or $owners[0] -ne $daemon[0].Id) {
    throw "Unexpected service on port $port"
  }
  return $daemon[0]
}

function Stop-RunningNative {
  $daemon = Get-InstalledDaemon
  if ($daemon) {
    $health = Wait-TavcodeHealth "$url/api/health" $identity 5
    if (!$health.supportsIdleShutdown) { throw 'Daemon does not support safe update shutdown' }
    # Check again at the point of shutdown. A new turn can start while copying the backup.
    $response = Invoke-RestMethod -Method Post -Uri "$url/api/shutdown?forUpdate=1" -TimeoutSec 5
    if (!$response.ok -or !$daemon.WaitForExit(30000)) { throw 'Daemon shutdown did not complete' }
    Write-UpdateLog "Daemon stopped after idle check"
  }
  foreach ($p in @(Get-Process -Name tavcode -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $desktopExe })) {
    Write-UpdateLog "Stopping desktop UI PID $($p.Id)"
    Stop-Process -InputObject $p -Force
    if (!$p.WaitForExit(10000)) { throw 'Desktop shutdown did not complete' }
  }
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
$keepBackup = $false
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

  foreach ($req in 'tavcode.exe', 'tavcode-daemon.exe', 'web-dist\index.html') {
    if (!(Test-Path -LiteralPath (Join-Path $InstallDir $req) -PathType Leaf)) {
      throw "Cannot back up incomplete installation: $req"
    }
  }
  if ($BundleDir.TrimEnd('\') -eq $InstallDir.TrimEnd('\')) { throw 'Bundle and installation must be separate' }
  foreach ($dir in $BundleDir, $InstallDir) {
    foreach ($path in $dir, (Join-Path $dir 'web-dist')) {
      if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Refusing to replace linked directory: $path"
      }
    }
  }

  $identity = ''
  if (Get-InstalledDaemon) {
    $h = Wait-TavcodeHealth "$url/api/health" '' 10
    if (!$h.environmentId -or !$h.supportsIdleShutdown) { throw 'Cannot confirm safe update support' }
    $identity = [string]$h.environmentId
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
    $keepBackup = $true
    Copy-BundleToInstall $BundleDir $InstallDir
    Write-UpdateLog "Copied updated native binaries and web-dist into $InstallDir"

    $ui = Start-Process -FilePath $desktopExe -WorkingDirectory $InstallDir -PassThru
    Write-UpdateLog "Launched updated tavcode.exe PID $($ui.Id)"

    $null = Wait-TavcodeHealth "$url/api/health" $identity 30
    if ($RemoteHealth) {
      $null = Wait-TavcodeHealth $RemoteHealth $identity 60
    }
    if ($ui.HasExited -or !(Get-InstalledDaemon)) { throw 'Updated app did not stay running' }
    $keepBackup = $false
    Write-UpdateLog "Update verified healthy (env=$identity)"
  } catch {
    Write-UpdateLog "Update failed, rolling back: $_"
    Stop-RunningNative
    Copy-BundleToInstall $backup $InstallDir
    $null = Start-Process -FilePath $desktopExe -WorkingDirectory $InstallDir -PassThru
    $null = Wait-TavcodeHealth "$url/api/health" $identity 30
    $keepBackup = $false
    throw "Rolled back after update failure: $_"
  }
} catch {
  Write-UpdateLog "ERROR: $_"
  throw
} finally {
  if ($keepBackup) {
    Write-UpdateLog "Rollback incomplete. Previous installation kept at $backup"
  } elseif ($backup -and (Test-Path -LiteralPath $backup)) {
    Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction SilentlyContinue
  }
}
