param(
    [string]$OutDir = ""
)
$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
if (-not $OutDir) {
    $OutDir = Join-Path $RepoRoot "native\desktop\target\bundle"
}

& (Join-Path $PSScriptRoot "build.ps1")

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
Copy-Item -Force (Join-Path $RepoRoot "native\desktop\target\release\tavcode.exe") (Join-Path $OutDir "tavcode.exe")

$DaemonExe = Join-Path $RepoRoot "native\daemon\target\release\tavcode-daemon.exe"
if (Test-Path $DaemonExe) {
    Copy-Item -Force $DaemonExe (Join-Path $OutDir "tavcode-daemon.exe")
    Write-Host "Bundled colocated tavcode-daemon.exe"
} else {
    Write-Warning "native\daemon\target\release\tavcode-daemon.exe not found; copy it next to tavcode.exe before distributing."
}

$IconPng = Join-Path $RepoRoot "apps\desktop\build\icon.png"
if (Test-Path $IconPng) {
    Copy-Item -Force $IconPng (Join-Path $OutDir "icon.png")
}

Write-Host "Packaged bundle at $OutDir"
Get-ChildItem $OutDir | Format-Table Name, Length -AutoSize
