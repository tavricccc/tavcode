$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
$Manifest = Join-Path $RepoRoot "native\desktop\Cargo.toml"

$env:_LINK_ = "/DEBUG:NONE"
# The installer shares nearly everything with the program, so both are linked in one go.
& cargo build --locked --release --bin tavcode --bin tavcode-setup --manifest-path $Manifest
if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release failed for native/desktop (exit code $LASTEXITCODE)"
}

$Exe = Join-Path $RepoRoot "native\desktop\target\release\tavcode.exe"
if (-not (Test-Path $Exe)) {
    throw "Expected release binary not found at $Exe"
}
$SizeMb = [math]::Round((Get-Item $Exe).Length / 1MB, 2)
Write-Host "Built $Exe ($SizeMb MB)"
