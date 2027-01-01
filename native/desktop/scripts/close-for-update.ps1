# Used by the detached developer updater. The installer does the same in src/installer/processes.rs.
param(
    [Parameter(Mandatory)][string]$InstallDir,
    [int]$Port = 4380,
    [string]$EnvironmentId = ''
)
$ErrorActionPreference = 'Stop'
$desktopExe = Join-Path $InstallDir 'tavcode.exe'
$daemonExe = Join-Path $InstallDir 'tavcode-daemon.exe'
if (!(Test-Path -LiteralPath $daemonExe -PathType Leaf)) { return } # Electron has its own shutdown protocol.
$daemons = @(Get-Process -Name tavcode-daemon -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $daemonExe })
if ($daemons.Count) {
    $daemon = $daemons[0]
    $owners = @(Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction Stop |
        Select-Object -ExpandProperty OwningProcess -Unique)
    if ($daemons.Count -ne 1 -or $owners.Count -ne 1 -or $owners[0] -ne $daemon.Id) {
        throw 'Unexpected daemon or port owner'
    }
    $base = "http://127.0.0.1:$Port/api"
    $health = Invoke-RestMethod -Uri "$base/health" -TimeoutSec 5
    if (!$health.ok -or !$health.supportsIdleShutdown -or ($health.pid -and $health.pid -ne $daemon.Id) -or
        ($EnvironmentId -and $health.environmentId -ne $EnvironmentId)) {
        throw 'Cannot verify idle shutdown support'
    }
    try {
        $response = Invoke-RestMethod -Method Post -Uri "$base/shutdown?forUpdate=1" -TimeoutSec 5
    } catch {
        if ($_.Exception.Response -and [int]$_.Exception.Response.StatusCode -eq 409) {
            return 'busy'
        }
        throw
    }
    if (!$response.ok -or !$daemon.WaitForExit(30000)) { throw 'Daemon shutdown did not complete' }
}
foreach ($ui in @(Get-Process -Name tavcode -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $desktopExe })) {
    if ($ui.HasExited) { continue }
    $signal = $null
    if ([Threading.EventWaitHandle]::TryOpenExisting("Local\tavcode.update.$($ui.Id)", [ref]$signal)) {
        try { [void]$signal.Set() } finally { $signal.Dispose() }
    } elseif ((Test-Path -LiteralPath (Join-Path $InstallDir '.tavcode-bundle') -PathType Leaf) -and
              !(Get-Process -Name tavcode-daemon -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $daemonExe })) {
        # Old native builds can only hide to tray. Never terminate Electron or the daemon.
        [void]$ui.CloseMainWindow()
        if (!$ui.WaitForExit(2000)) { $ui.Kill() }
    }
    if (!$ui.WaitForExit(10000)) { throw 'Desktop shutdown did not complete' }
}
