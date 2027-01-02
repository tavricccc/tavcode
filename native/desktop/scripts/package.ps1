param([string]$OutDir = "")
$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
if (-not $OutDir) {
    $OutDir = Join-Path $RepoRoot "native\target\bundle"
}
$OutDir = [System.IO.Path]::GetFullPath($OutDir).TrimEnd('\', '/')
$RepoRootNorm = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd('\', '/')

# Reject root, repo root, or source directories as OutDir
$Forbidden = @(
    $RepoRootNorm,
    (Join-Path $RepoRootNorm "archived"),
    (Join-Path $RepoRootNorm "native"),
    (Join-Path $RepoRootNorm "native\client-core"),
    (Join-Path $RepoRootNorm "native\client-ui"),
    (Join-Path $RepoRootNorm "native\desktop"),
    (Join-Path $RepoRootNorm "native\desktop\src"),
    (Join-Path $RepoRootNorm "native\daemon"),
    (Join-Path $RepoRootNorm "native\daemon\src"),
    (Join-Path $RepoRootNorm "native\web-dist")
)
foreach ($f in $Forbidden) {
    if ($OutDir.Equals($f, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to package into protected source/repo directory: $OutDir"
    }
}
if ($OutDir.Length -le 3) {
    throw "Refusing to package into drive root: $OutDir"
}

function Assert-NotReparsePoint([string]$PathToCheck) {
    if (Test-Path -LiteralPath $PathToCheck) {
        $item = Get-Item -LiteralPath $PathToCheck -Force
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Refusing to operate on symlink/junction path: $PathToCheck"
        }
    }
}

Assert-NotReparsePoint $OutDir
$MarkerFile = Join-Path $OutDir ".tavcode-bundle"
if (Test-Path -LiteralPath $OutDir) {
    $existing = Get-ChildItem -LiteralPath $OutDir -Force -ErrorAction SilentlyContinue
    if ($existing.Count -gt 0 -and -not (Test-Path -LiteralPath $MarkerFile)) {
        throw "Refusing to overwrite non-empty unmanaged directory (missing .tavcode-bundle marker): $OutDir"
    }
}

$env:_LINK_ = "/DEBUG:NONE"

# 1. Build the program, the installer and the background service
& (Join-Path $PSScriptRoot "build.ps1")

$ReleaseDir = Join-Path $RepoRootNorm "native\target\release"
$DesktopExe = Join-Path $ReleaseDir "tavcode.exe"
$DaemonExe = Join-Path $ReleaseDir "tavcode-daemon.exe"

# 2. Assemble clean portable bundle directory with marker guard
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
Set-Content -LiteralPath $MarkerFile -Value "tavcode-native-bundle-v1" -Encoding ASCII

Copy-Item -LiteralPath $DesktopExe -Destination (Join-Path $OutDir "tavcode.exe") -Force
Copy-Item -LiteralPath $DaemonExe -Destination (Join-Path $OutDir "tavcode-daemon.exe") -Force

# The web page is already built: its source in archived/ is frozen.
$WebDistDest = Join-Path $OutDir "web-dist"
Assert-NotReparsePoint $WebDistDest
if (Test-Path -LiteralPath $WebDistDest) {
    Remove-Item -LiteralPath $WebDistDest -Recurse -Force
}
Copy-Item -LiteralPath (Join-Path $RepoRootNorm "native\web-dist") -Destination $WebDistDest -Recurse -Force

$IconPng = Join-Path $RepoRootNorm "native\desktop\assets\icon.png"
if (Test-Path -LiteralPath $IconPng) {
    Copy-Item -LiteralPath $IconPng -Destination (Join-Path $OutDir "icon.png") -Force
}
$IconIco = Join-Path $RepoRootNorm "native\desktop\assets\icon.ico"
if (Test-Path -LiteralPath $IconIco) {
    Copy-Item -LiteralPath $IconIco -Destination (Join-Path $OutDir "icon.ico") -Force
}

# 3. Final completeness check
foreach ($required in @(
    (Join-Path $OutDir "tavcode.exe"),
    (Join-Path $OutDir "tavcode-daemon.exe"),
    (Join-Path $OutDir "web-dist\index.html")
)) {
    if (-not (Test-Path -LiteralPath $required)) {
        throw "Portable bundle verification failed: missing $required"
    }
}

Write-Host "Packaged portable bundle at $OutDir"
Get-ChildItem -LiteralPath $OutDir | Format-Table Name, Length -AutoSize
