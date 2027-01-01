param(
    [string]$OutDir = "",
    [switch]$RebuildDaemon,
    [switch]$RebuildWeb
)
$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
if (-not $OutDir) {
    $OutDir = Join-Path $RepoRoot "native\desktop\target\bundle"
}
$OutDir = [System.IO.Path]::GetFullPath($OutDir).TrimEnd('\', '/')
$RepoRootNorm = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd('\', '/')

# Reject root, repo root, or source directories as OutDir
$Forbidden = @(
    $RepoRootNorm,
    (Join-Path $RepoRootNorm "apps"),
    (Join-Path $RepoRootNorm "apps\web"),
    (Join-Path $RepoRootNorm "apps\web\dist"),
    (Join-Path $RepoRootNorm "apps\desktop"),
    (Join-Path $RepoRootNorm "native"),
    (Join-Path $RepoRootNorm "native\client-core"),
    (Join-Path $RepoRootNorm "native\client-ui"),
    (Join-Path $RepoRootNorm "native\desktop"),
    (Join-Path $RepoRootNorm "native\desktop\src"),
    (Join-Path $RepoRootNorm "native\daemon"),
    (Join-Path $RepoRootNorm "native\daemon\src")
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

function Test-OutputStale([string]$OutputFile, [string[]]$SourcePaths) {
    if (-not (Test-Path -LiteralPath $OutputFile)) { return $true }
    $outTime = (Get-Item -LiteralPath $OutputFile).LastWriteTimeUtc
    foreach ($sp in $SourcePaths) {
        if (-not (Test-Path -LiteralPath $sp)) { continue }
        $it = Get-Item -LiteralPath $sp
        if ($it.PSIsContainer) {
            $newest = Get-ChildItem -LiteralPath $sp -Recurse -File -ErrorAction SilentlyContinue |
                Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
            if ($newest -and $newest.LastWriteTimeUtc -gt $outTime) { return $true }
        } else {
            if ($it.LastWriteTimeUtc -gt $outTime) { return $true }
        }
    }
    return $false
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

# 0. The interface carries the desktop version, and a new revision whenever it changed.
#    This comes first because the program embeds the same files.
#    Without the key, as on GitHub, the committed bundle.signed.json has to match them.
$UiKey = if ($env:TAVCODE_UI_SIGNING_KEY) { $env:TAVCODE_UI_SIGNING_KEY } else { Join-Path $env:USERPROFILE ".tavcode-signing\ui-release.key" }
$HasUiKey = Test-Path -LiteralPath $UiKey -PathType Leaf
if ($env:TAVCODE_UI_SIGNING_KEY -and -not $HasUiKey) {
    throw "Interface signing key not found at $UiKey"
}
$UiCrate = Join-Path $RepoRootNorm "native\ui-bundle"
$UiSource = Join-Path $UiCrate "bundle"
$Version = (Get-Content (Join-Path $RepoRootNorm "apps\desktop\package.json") -Raw | ConvertFrom-Json).version
& cargo build --locked --release --manifest-path (Join-Path $UiCrate "Cargo.toml")
if ($LASTEXITCODE -ne 0) { throw "cargo build failed for native/ui-bundle (exit code $LASTEXITCODE)" }
$UiTool = Join-Path $UiCrate "target\release\tavcode-ui.exe"
if ($HasUiKey) {
    & $UiTool stamp $UiSource --version $Version
} else {
    $UiVersion = (Get-Content (Join-Path $UiSource "bundle.json") -Raw | ConvertFrom-Json).bundleVersion
    if ($UiVersion -ne $Version) { throw "The interface is stamped $UiVersion, not $Version" }
    & $UiTool validate $UiSource
}
if ($LASTEXITCODE -ne 0) { throw "The interface bundle is not valid" }

# 1. Ensure fresh native Rust daemon release binary (auto-build if missing, stale, or -RebuildDaemon)
$DaemonManifest = Join-Path $RepoRootNorm "native\daemon\Cargo.toml"
$DaemonExe = Join-Path $RepoRootNorm "native\daemon\target\release\tavcode-daemon.exe"
$DaemonStale = Test-OutputStale $DaemonExe @(
    (Join-Path $RepoRootNorm "native\daemon\src"),
    (Join-Path $RepoRootNorm "native\daemon\Cargo.toml"),
    (Join-Path $RepoRootNorm "native\daemon\Cargo.lock")
)
# It shares nothing with the rest, so it builds while the next steps run.
$DaemonBuild = $null
if ($RebuildDaemon -or $DaemonStale) {
    Write-Host "Building fresh native Rust daemon release binary..."
    $DaemonBuild = Start-Process cargo -NoNewWindow -PassThru -ArgumentList @(
        "build", "--locked", "--release", "--manifest-path", "`"$DaemonManifest`"")
    # Without the handle the exit code is lost.
    $null = $DaemonBuild.Handle
}

try {

# 2. Ensure fresh apps/web/dist (auto-build if missing, stale, or -RebuildWeb)
$WebDistSrc = Join-Path $RepoRootNorm "apps\web\dist"
$WebIndexSrc = Join-Path $WebDistSrc "index.html"
$WebStale = Test-OutputStale $WebIndexSrc @(
    (Join-Path $RepoRootNorm "apps\web\src"),
    (Join-Path $RepoRootNorm "apps\web\public"),
    (Join-Path $RepoRootNorm "apps\web\index.html"),
    (Join-Path $RepoRootNorm "apps\web\package.json")
)
if ($RebuildWeb -or $WebStale) {
    Write-Host "Building fresh apps/web production bundle..."
    Push-Location $RepoRootNorm
    try {
        & npm run build --workspace=@tavcode/web
        if ($LASTEXITCODE -ne 0) {
            throw "Failed to build @tavcode/web (exit code $LASTEXITCODE)"
        }
    } finally {
        Pop-Location
    }
}
if (-not (Test-Path -LiteralPath $WebIndexSrc)) {
    throw "Web dist missing after build: $WebIndexSrc"
}

# 3. Build native desktop release binary (fail fast on any error)
& (Join-Path $PSScriptRoot "build.ps1")

$DesktopExe = Join-Path $RepoRootNorm "native\desktop\target\release\tavcode.exe"
if (-not (Test-Path -LiteralPath $DesktopExe)) {
    throw "Desktop binary missing after build: $DesktopExe"
}

if ($DaemonBuild) {
    $DaemonBuild.WaitForExit()
    if ($DaemonBuild.ExitCode -ne 0) {
        throw "cargo build --release failed for native/daemon (exit code $($DaemonBuild.ExitCode))"
    }
}

} finally {
    if ($DaemonBuild -and -not $DaemonBuild.HasExited) { $DaemonBuild.Kill($true) }
}
if (-not (Test-Path -LiteralPath $DaemonExe)) {
    throw "Native Rust daemon binary not found at $DaemonExe"
}

# 4. Assemble clean portable bundle directory with marker guard
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
Set-Content -LiteralPath $MarkerFile -Value "tavcode-native-bundle-v1" -Encoding ASCII

Copy-Item -LiteralPath $DesktopExe -Destination (Join-Path $OutDir "tavcode.exe") -Force
Copy-Item -LiteralPath $DaemonExe -Destination (Join-Path $OutDir "tavcode-daemon.exe") -Force

$WebDistDest = Join-Path $OutDir "web-dist"
Assert-NotReparsePoint $WebDistDest
if (Test-Path -LiteralPath $WebDistDest) {
    Remove-Item -LiteralPath $WebDistDest -Recurse -Force
}
Copy-Item -LiteralPath $WebDistSrc -Destination $WebDistDest -Recurse -Force

$UiDist = Join-Path $OutDir "ui-dist"
Assert-NotReparsePoint $UiDist
if (Test-Path -LiteralPath $UiDist) {
    Remove-Item -LiteralPath $UiDist -Recurse -Force
}
if ($HasUiKey) {
    & $UiTool pack $UiSource --out $UiDist --key $UiKey
} else {
    & $UiTool assemble $UiSource --out $UiDist
}
if ($LASTEXITCODE -ne 0) { throw "Failed to sign the interface bundle" }

$IconPng = Join-Path $RepoRootNorm "apps\desktop\build\icon.png"
if (Test-Path -LiteralPath $IconPng) {
    Copy-Item -LiteralPath $IconPng -Destination (Join-Path $OutDir "icon.png") -Force
}
$IconIco = Join-Path $RepoRootNorm "apps\desktop\build\icon.ico"
if (Test-Path -LiteralPath $IconIco) {
    Copy-Item -LiteralPath $IconIco -Destination (Join-Path $OutDir "icon.ico") -Force
}

# 5. Final completeness check
foreach ($required in @(
    (Join-Path $OutDir "tavcode.exe"),
    (Join-Path $OutDir "tavcode-daemon.exe"),
    (Join-Path $OutDir "web-dist\index.html"),
    (Join-Path $OutDir "ui-dist\manifest.json")
)) {
    if (-not (Test-Path -LiteralPath $required)) {
        throw "Portable bundle verification failed: missing $required"
    }
}

Write-Host "Packaged portable bundle at $OutDir"
Get-ChildItem -LiteralPath $OutDir | Format-Table Name, Length -AutoSize
