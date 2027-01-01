# Isolated Windows smoke test. Uses only the fixture agent and temporary copies of the binaries.
param([switch]$CheckIdleTimer, [string]$Profile = 'release', [string]$LegacyDesktop)
$ErrorActionPreference = 'Stop'
$native = (Resolve-Path "$PSScriptRoot\..\..").Path
$target = (Resolve-Path "$native\desktop\target").Path
$dir = (New-Item -ItemType Directory -Path "$target\test-close-$([guid]::NewGuid())").FullName
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$listener.Start()
$port = $listener.LocalEndpoint.Port
$listener.Stop()
$url = "http://127.0.0.1:$port"
function Start-TestProgram([string]$File, [string]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new("$dir\$File", $Arguments)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.WindowStyle = 'Hidden'
    $info.WorkingDirectory = $dir
    $info.EnvironmentVariables['TAVCODE_DAEMON_PORT'] = "$port"
    $info.EnvironmentVariables['TAVCODE_DAEMON_HOST'] = '127.0.0.1'
    $info.EnvironmentVariables['TAVCODE_DAEMON_URL'] = $url
    $info.EnvironmentVariables['TAVCODE_NO_DAEMON_SPAWN'] = '1'
    $info.EnvironmentVariables['TAVCODE_DATA_DIR'] = "$dir\data"
    $info.EnvironmentVariables['TAVCODE_DESKTOP_DATA_DIR'] = "$dir\desktop"
    $info.EnvironmentVariables['TAVCODE_INSTANCE'] = "tavcode-test-$port"
    $info.EnvironmentVariables['TAVCODE_ISOLATED'] = '0'
    $info.EnvironmentVariables['TAVCODE_BENCH_OUT'] = "$dir\ready.json"
    return [Diagnostics.Process]::Start($info)
}
function Send-TestRequest($Path, $Body, $Method = 'Post') {
    Invoke-RestMethod "$url/api/$Path" -Method $Method -ContentType 'application/json' -Body ($Body | ConvertTo-Json)
}
function Invoke-TestClose {
    # Windows PowerShell without a console, like the developer updater in the background.
    $info = [Diagnostics.ProcessStartInfo]::new("$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe")
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.EnvironmentVariables['TAVCODE_TARGET'] = $dir
    $script = Get-Content -Raw "$PSScriptRoot\close-for-update.ps1"
    foreach ($arg in '-NoProfile', '-NonInteractive', '-Command', "& {`n$script`n} -InstallDir `$env:TAVCODE_TARGET -Port $port") {
        $info.ArgumentList.Add($arg)
    }
    $proc = [Diagnostics.Process]::Start($info)
    $output = $proc.StandardOutput.ReadToEnd()
    $proc.WaitForExit()
    if ($proc.ExitCode) { throw "Close helper failed with $($proc.ExitCode)" }
    return $output.Trim()
}
function Wait-TestStatus($Status) {
    $end = (Get-Date).AddSeconds(15)
    do {
        $thread = Invoke-RestMethod "$url/api/threads/$id"
        if ($thread.status -eq $Status) { return }
        Start-Sleep -Milliseconds 100
    } while ((Get-Date) -lt $end)
    throw "Expected $Status, got $($thread.status)"
}
$daemon = $ui = $null
try {
    Copy-Item "$native\daemon\target\release\tavcode-daemon.exe" $dir
    if ($LegacyDesktop) {
        Copy-Item -LiteralPath $LegacyDesktop -Destination "$dir\tavcode.exe"
        Set-Content "$dir\.tavcode-bundle" 'tavcode-native-bundle-v1'
    } else {
        Copy-Item "$target\$Profile\tavcode.exe" $dir
    }
    $daemon = Start-TestProgram 'tavcode-daemon.exe' ''
    $end = (Get-Date).AddSeconds(15)
    do {
        try { $health = Invoke-RestMethod "$url/api/health" -TimeoutSec 1 }
        catch { Start-Sleep -Milliseconds 150 }
    } while (!$health.ok -and (Get-Date) -lt $end)
    if (!$health.ok -or $daemon.HasExited) { throw 'Test daemon startup failed' }
    $ui = Start-TestProgram 'tavcode.exe' '--background'
    Start-Sleep -Seconds 2
    $instance = Send-TestRequest 'instances' @{
        name = 'mock-acp'; displayName = 'Mock ACP'; driver = 'claude'; configMode = 'isolated'
        command = (Get-Command node).Source; launchArgs = @("$native\daemon\tests\fixtures\mock_acp.mjs")
    }
    $thread = Send-TestRequest 'threads' @{ cwd = $dir; providerInstanceId = $instance.id; initialPrompt = 'need_approval' }
    $id = $thread.id
    Wait-TestStatus 'needs_approval'
    $result = Invoke-TestClose
    if ($result -ne 'busy' -or $ui.HasExited -or $daemon.HasExited) { throw 'Failed to protect active work' }
    Write-Host 'Pending approval protected both processes'
    $null = Send-TestRequest "threads/$id/stop" @{}
    Wait-TestStatus 'stopped'
    if ($CheckIdleTimer) {
        $null = Send-TestRequest 'settings' @{ agentIdleShutdownMinutes = 1 } 'Patch'
        $null = Send-TestRequest "threads/$id/messages" @{ content = 'hello' }
        Wait-TestStatus 'idle'
        $start = Get-Date
        if ((Invoke-RestMethod "$url/api/maintenance/stats").idleAgentSessions -ne 1) { throw 'Expected idle agent' }
        do {
            Start-Sleep -Seconds 2
            $elapsed = ((Get-Date) - $start).TotalSeconds
            $count = (Invoke-RestMethod "$url/api/maintenance/stats").idleAgentSessions
        } while ($elapsed -lt 130 -and $count -gt 0)
        if ($count -ne 0 -or $elapsed -lt 59) { throw "Unexpected idle release after $elapsed seconds" }
        $null = Send-TestRequest "threads/$id/messages" @{ content = 'hello' }
        Wait-TestStatus 'idle'
        Write-Host "Agent released after $elapsed seconds and resumed"
    }
    $result = Invoke-TestClose
    if ($result -or !$daemon.WaitForExit(3000) -or !$ui.WaitForExit(3000)) { throw 'Idle shutdown failed' }
    if ((!$LegacyDesktop -and $ui.ExitCode -ne 0) -or $daemon.ExitCode -ne 0) { throw 'Unclean shutdown' }
    Write-Host "Desktop exited ($($ui.ExitCode)), daemon exited ($($daemon.ExitCode))"
} finally {
    foreach ($proc in $ui, $daemon) {
        if ($proc -and !$proc.HasExited) { $proc.Kill($true); $proc.WaitForExit() }
    }
    if ((Split-Path $dir) -eq $target -and (Split-Path $dir -Leaf) -like 'test-close-*') {
        Remove-Item -LiteralPath $dir -Recurse -Force
    }
}
