param(
    [Parameter(Mandatory)][string]$Executable,
    [ValidateSet('Check', 'Close')][string]$Mode = 'Check'
)
$ErrorActionPreference = 'Stop'
$target = [IO.Path]::GetFullPath($Executable)
$name = [IO.Path]::GetFileNameWithoutExtension($target)

function Get-InstalledProcess {
    # Electron helpers and the detached daemon all use the same executable.
    [Diagnostics.Process]::GetProcessesByName($name) |
        Where-Object { $_.Path -eq $target }
}

$running = @(Get-InstalledProcess)
if (!$running.Count) { exit 0 }
if ($Mode -eq 'Check') { exit 10 }

foreach ($process in $running) {
    if (!$process.HasExited -and $process.MainWindowHandle -ne 0) {
        [void]$process.CloseMainWindow()
    }
}
Start-Sleep -Milliseconds 800
# Closing the window can leave the tray and daemon alive. Recheck for
# helpers spawned during shutdown, without killing unrelated child tools.
for ($attempt = 0; $attempt -lt 12; $attempt++) {
    $running = @(Get-InstalledProcess)
    if (!$running.Count) { exit 0 }
    foreach ($process in $running) {
        try {
            if (!$process.HasExited) { $process.Kill() }
        } catch {
            if (!$process.HasExited) { Write-Warning $_ }
        }
    }
    Start-Sleep -Milliseconds 350
}
if (Get-InstalledProcess) { exit 1 }
exit 0
