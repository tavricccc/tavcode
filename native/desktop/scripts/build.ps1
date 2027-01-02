$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
$Manifest = Join-Path $RepoRoot "native\Cargo.toml"

$env:_LINK_ = "/DEBUG:NONE"
# They share most of their dependencies, so all are built in one go.
& cargo build --locked --release -p tavcode -p tavcode-daemon --manifest-path $Manifest
if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release failed (exit code $LASTEXITCODE)"
}

$Exe = Join-Path $RepoRoot "native\target\release\tavcode.exe"
if (-not (Test-Path $Exe)) {
    throw "Expected release binary not found at $Exe"
}
$SizeMb = [math]::Round((Get-Item $Exe).Length / 1MB, 2)
Write-Host "Built $Exe ($SizeMb MB)"
