param([switch]$UseExistingBundle)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$bundle = "$root\native\desktop\target\bundle"
if (!$UseExistingBundle) { & "$PSScriptRoot\package.ps1" }
foreach ($file in '.tavcode-bundle','tavcode.exe','tavcode-daemon.exe','web-dist\index.html','web-dist\sw.js','icon.ico') {
    if (!(Test-Path -LiteralPath "$bundle\$file" -PathType Leaf)) { throw "Missing $file" }
}
$version = (Get-Content "$root\apps\desktop\package.json" -Raw | ConvertFrom-Json).version
if (!(Select-String -Path "$root\native\desktop\Cargo.toml" -SimpleMatch "version = `"$version`"" -Quiet)) {
    throw "Desktop and installer versions must match"
}
$stage = New-Item -ItemType Directory -Path "$root\native\desktop\target\installer-$([guid]::NewGuid())"
try {
    Get-ChildItem -LiteralPath $bundle -Force | Copy-Item -Destination $stage.FullName -Recurse
    & "$root\node_modules\electron-winstaller\vendor\rcedit.exe" "$stage\tavcode.exe" --set-icon "$bundle\icon.ico"
    if ($LASTEXITCODE) { throw 'Failed to set Windows icon' }
    & "$root\node_modules\.bin\electron-builder.cmd" --projectDir "$root\apps\desktop" --config "$PSScriptRoot\installer.cjs" --prepackaged $stage.FullName --win nsis --x64 --publish never
    if ($LASTEXITCODE) { throw 'Native installer build failed' }
    Get-Item -LiteralPath "$root\release\native\tavcode-native-win-x64-$version.exe"
} finally {
    Remove-Item -LiteralPath $stage.FullName -Recurse -Force
}
