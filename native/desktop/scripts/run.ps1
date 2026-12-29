param(
    [switch]$Background,
    [string]$DaemonUrl = "",
    [int]$Port = 0,
    [string]$DataDir = "",
    [string]$WebDistDir = "",
    [switch]$Isolated
)
$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
$BundleExe = Join-Path $RepoRoot "native\desktop\target\bundle\tavcode.exe"
$ReleaseExe = Join-Path $RepoRoot "native\desktop\target\release\tavcode.exe"
$Exe = if (Test-Path -LiteralPath $BundleExe) { $BundleExe } else { $ReleaseExe }

if (-not (Test-Path -LiteralPath $Exe)) {
    & (Join-Path $PSScriptRoot "build.ps1")
    $Exe = $ReleaseExe
}

function Get-FreeLoopbackPort {
    $l = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
    $l.Start()
    $p = $l.LocalEndpoint.Port
    $l.Stop()
    return $p
}

# When -Isolated is used without explicit port/URL/DataDir, auto-assign a free loopback port
# and temp data directory so we NEVER touch the user's running default daemon or real data.
if ($Isolated) {
    $env:TAVCODE_ISOLATED = "1"
    $env:TAVCODE_NO_TRAY = "1"
    if ($Port -le 0 -and -not $DaemonUrl) {
        $Port = Get-FreeLoopbackPort
    }
    if (-not $DataDir) {
        $DataDir = Join-Path ([System.IO.Path]::GetTempPath()) ("tavcode-isolated-" + [System.Guid]::NewGuid().ToString("N").Substring(0, 8))
    }
}

if ($Port -gt 0) {
    $env:TAVCODE_DAEMON_HOST = "127.0.0.1"
    $env:TAVCODE_DAEMON_PORT = "$Port"
    if (-not $DaemonUrl) {
        $DaemonUrl = "http://127.0.0.1:$Port"
    }
}
if ($DaemonUrl) {
    $env:TAVCODE_DAEMON_URL = $DaemonUrl
}
if ($DataDir) {
    $DesktopData = Join-Path $DataDir "desktop"
    $DaemonData = Join-Path $DataDir "daemon"
    New-Item -ItemType Directory -Force -Path $DesktopData, $DaemonData | Out-Null
    $env:TAVCODE_DESKTOP_DATA_DIR = $DesktopData
    $env:TAVCODE_DATA_DIR = $DaemonData
}
if ($WebDistDir) {
    $env:TAVCODE_WEB_DIST_DIR = $WebDistDir
}

$ArgsList = @()
if ($Background) {
    $ArgsList += "--background"
}

if ($ArgsList.Count -gt 0) {
    Start-Process -FilePath $Exe -ArgumentList $ArgsList
} else {
    Start-Process -FilePath $Exe
}
