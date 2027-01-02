# Prints the version of the desktop program, which the installer shares.
$ErrorActionPreference = 'Stop'
$manifest = Get-Content (Join-Path $PSScriptRoot '..\Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^version = "([^"]+)"') { throw 'No version in native/desktop/Cargo.toml' }
$Matches[1]
