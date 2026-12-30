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
if ($LASTEXITCODE) { throw 'GPUI installer build failed' }
if (!$OutputDir) { $OutputDir = "$root\release\native" }
$output = New-Item -ItemType Directory -Force -Path $OutputDir
$previousPayloadDir = $env:TAVCODE_PAYLOAD_DIR
$stage = New-Item -ItemType Directory -Path "$root\native\desktop\target\installer-$([guid]::NewGuid())"
try {
    Get-ChildItem -LiteralPath $bundle -Force | Copy-Item -Destination $stage.FullName -Recurse
    & "$root\node_modules\electron-winstaller\vendor\rcedit.exe" "$stage\tavcode.exe" --set-icon "$bundle\icon.ico"
    if ($LASTEXITCODE) { throw 'Failed to set Windows icon' }
    $env:TAVCODE_PAYLOAD_DIR = "$($stage.FullName)-payload"
    & "$root\node_modules\.bin\electron-builder.cmd" --projectDir "$root\apps\desktop" --config "$PSScriptRoot\installer.cjs" --prepackaged $stage.FullName --win nsis --x64 --publish never
    if ($LASTEXITCODE) { throw 'Native installer build failed' }
    $name = "tavcode-native-win-x64-$version.exe"
    $payload = Join-Path $env:TAVCODE_PAYLOAD_DIR $name
    $setup = Join-Path $stage.FullName $name
    Copy-Item -LiteralPath "$root\native\desktop\target\release\tavcode-setup.exe" -Destination $setup
    $stream = [IO.File]::OpenWrite($setup)
    try {
        $stream.Position = $stream.Length
        $source = [IO.File]::OpenRead($payload)
        try {
            $source.CopyTo($stream)
            $source.Position = 0
            $sha = [Security.Cryptography.SHA256]::Create()
            try { $digest = $sha.ComputeHash($source) } finally { $sha.Dispose() }
            $stream.Write($digest, 0, $digest.Length)
            $stream.Write([BitConverter]::GetBytes([long]$source.Length), 0, 8)
            $stream.Write([Text.Encoding]::ASCII.GetBytes('TAVSET01'), 0, 8)
        } finally { $source.Dispose() }
    } finally { $stream.Dispose() }
    $verify = Start-Process -FilePath $setup -ArgumentList '--verify' -WindowStyle Hidden -PassThru -Wait
    if ($verify.ExitCode) { throw 'Installer self-verification failed' }
    $sha = [Security.Cryptography.SHA512]::Create()
    $stream = [IO.File]::OpenRead($setup)
    try { $hash = [Convert]::ToBase64String($sha.ComputeHash($stream)) }
    finally { $stream.Dispose(); $sha.Dispose() }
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
    Copy-Item -LiteralPath $setup -Destination $output.FullName -Force
    [IO.File]::WriteAllText((Join-Path $output.FullName 'latest.yml'), $manifest + "`n")
    Get-Item -LiteralPath (Join-Path $output.FullName $name)
} finally {
    $env:TAVCODE_PAYLOAD_DIR = $previousPayloadDir
    foreach ($dir in $stage.FullName, "$($stage.FullName)-payload") {
        if (Test-Path -LiteralPath $dir) {
            $full = (Resolve-Path -LiteralPath $dir).Path
            if ((Split-Path $full) -ne "$root\native\desktop\target" -or (Split-Path $full -Leaf) -notlike 'installer-*') {
                throw "Unexpected staging path: $full"
            }
            Remove-Item -LiteralPath $full -Recurse -Force
        }
    }
}
