# Builds the installer and its latest.yml. The installer program packs the files itself, so the code
# that writes the format is the code that reads it.
param([switch]$UseExistingBundle, [string]$OutputDir = "")
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$bundle = "$root\native\desktop\target\bundle"
if (!$UseExistingBundle) { & "$PSScriptRoot\package.ps1" }
foreach ($file in '.tavcode-bundle','tavcode.exe','tavcode-daemon.exe','web-dist\index.html','web-dist\sw.js','ui-dist\manifest.json','icon.ico') {
    if (!(Test-Path -LiteralPath "$bundle\$file" -PathType Leaf)) { throw "Missing $file" }
}
$version = (Get-Content "$root\apps\desktop\package.json" -Raw | ConvertFrom-Json).version
if (!(Select-String -Path "$root\native\desktop\Cargo.toml" -SimpleMatch "version = `"$version`"" -Quiet)) {
    throw "Desktop and installer versions must match"
}
$env:_LINK_ = '/DEBUG:NONE'
& cargo build --locked --release --bin tavcode-setup --manifest-path "$root\native\desktop\Cargo.toml"
if ($LASTEXITCODE) { throw 'Installer build failed' }
if (!$OutputDir) { $OutputDir = "$root\release\native" }
$output = (New-Item -ItemType Directory -Force -Path $OutputDir).FullName
$name = "tavcode-native-win-x64-$version.exe"
$setup = Join-Path $output $name

# A window program: PowerShell only waits for it through Start-Process.
function Invoke-Setup([string]$File, [string[]]$Arguments) {
    $run = Start-Process -FilePath $File -ArgumentList $Arguments -PassThru -Wait
    if ($run.ExitCode) { throw "$(Split-Path $File -Leaf) $($Arguments[0]) failed" }
}
Invoke-Setup "$root\native\desktop\target\release\tavcode-setup.exe" '--pack', "`"$bundle`"", "`"$setup`""
Invoke-Setup $setup '--verify'

# The old Electron version updates itself from this file.
$hash = [Convert]::ToBase64String([Convert]::FromHexString((Get-FileHash -LiteralPath $setup -Algorithm SHA512).Hash))
$manifest = @"
version: $version
files:
  - url: $name
    sha512: $hash
    size: $((Get-Item -LiteralPath $setup).Length)
path: $name
sha512: $hash
releaseDate: '$([DateTime]::UtcNow.ToString('o'))'
"@
[IO.File]::WriteAllText((Join-Path $output 'latest.yml'), $manifest + "`n")
Get-Item -LiteralPath $setup
