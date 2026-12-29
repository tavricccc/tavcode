param(
    [switch]$Background,
    [string]$DaemonUrl = "",
    [string]$DataDir = ""
)
$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
$Exe = Join-Path $RepoRoot "native\desktop\target\release\tavcode.exe"
if (-not (Test-Path $Exe)) {
    & (Join-Path $PSScriptRoot "build.ps1")
}

if ($DaemonUrl) { $env:TAVCODE_DAEMON_URL = $DaemonUrl }
if ($DataDir) { $env:TAVCODE_DESKTOP_DATA_DIR = $DataDir }

$ArgsList = @()
if ($Background) { $ArgsList += "--background" }

Start-Process -FilePath $Exe -ArgumentList $ArgsList
