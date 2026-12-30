param(
    [int]$Runs = 5,
    [string]$OutDir = "",
    [ValidateRange(0, 3600)][int]$NativeIdleSeconds = 0,
    [string]$NativeBinary = "",
    [switch]$WithActiveAgent
)
$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
$SrcNativeExe = Join-Path $RepoRoot "native\desktop\target\release\tavcode.exe"
if ($NativeBinary) { $SrcNativeExe = $NativeBinary }
$SrcDaemonExe = Join-Path $RepoRoot "native\daemon\target\release\tavcode-daemon.exe"
$ElectronExe = Join-Path $RepoRoot "node_modules\electron\dist\electron.exe"
$ElectronScript = Join-Path $PSScriptRoot "electron_bench.cjs"
$WebDistDir = Join-Path $RepoRoot "apps\web\dist"

if (-not (Test-Path $SrcNativeExe)) { throw "Missing $SrcNativeExe; run ./native/desktop/scripts/build.ps1 first." }
if (-not (Test-Path $SrcDaemonExe)) { throw "Missing $SrcDaemonExe; build native/daemon release first." }
if (!$NativeIdleSeconds -and -not (Test-Path $ElectronExe)) { throw "Missing $ElectronExe; install workspace dependencies first." }
if (-not (Test-Path (Join-Path $WebDistDir "index.html"))) { throw "Missing $WebDistDir\index.html; build apps/web first." }

if (-not $OutDir) {
    $OutDir = Join-Path ([System.IO.Path]::GetTempPath()) ("tavcode-bench-" + [System.Guid]::NewGuid().ToString("N").Substring(0, 8))
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# Copy binaries to temp dir so concurrent cargo builds never hit Windows file locks
$TmpBin = Join-Path $OutDir "bin"
New-Item -ItemType Directory -Force -Path $TmpBin | Out-Null
$NativeExe = Join-Path $TmpBin "tavcode.exe"
$DaemonExe = Join-Path $TmpBin "tavcode-daemon.exe"
Copy-Item -Force $SrcNativeExe $NativeExe
Copy-Item -Force $SrcDaemonExe $DaemonExe

function Get-FreePort {
    $l = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
    $l.Start()
    $p = $l.LocalEndpoint.Port
    $l.Stop()
    return $p
}

function Median([double[]]$arr) {
    $s = $arr | Sort-Object
    $n = $s.Count
    if ($n -eq 0) { return 0 }
    if ($n % 2 -eq 1) { return $s[[math]::Floor($n / 2)] }
    return [math]::Round(($s[$n/2 - 1] + $s[$n/2]) / 2.0, 2)
}

function Get-RenderSample([int]$ProcessId) {
    $engines = @(Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -Filter "Name LIKE 'pid_${ProcessId}_%engtype_3D'")
    if (!$engines.Count) { throw "No Windows 3D GPU counter for PID $ProcessId" }
    [PSCustomObject]@{
        Running = ($engines | Measure-Object RunningTime -Sum).Sum
        Time = $engines[0].Timestamp_Sys100NS
    }
}

if ($WithActiveAgent -and !$NativeIdleSeconds) { throw 'Specify -NativeIdleSeconds to measure a running agent' }
$daemonPort = Get-FreePort
$daemonUrl = "http://127.0.0.1:$daemonPort"
$daemonData = Join-Path $OutDir "daemon_data"
New-Item -ItemType Directory -Force -Path $daemonData | Out-Null

$dPsi = New-Object System.Diagnostics.ProcessStartInfo
$dPsi.FileName = $DaemonExe
$dPsi.UseShellExecute = $false
$dPsi.CreateNoWindow = $true
$dPsi.EnvironmentVariables["TAVCODE_DAEMON_HOST"] = "127.0.0.1"
$dPsi.EnvironmentVariables["TAVCODE_DAEMON_PORT"] = "$daemonPort"
$dPsi.EnvironmentVariables["TAVCODE_DATA_DIR"] = $daemonData
$dPsi.EnvironmentVariables["TAVCODE_WEB_DIST_DIR"] = $WebDistDir
$daemonProc = [System.Diagnostics.Process]::Start($dPsi)

try {
    $ready = $false
    for ($i = 0; $i -lt 100; $i++) {
        try {
            $h = Invoke-RestMethod "$daemonUrl/api/health" -TimeoutSec 1
            if ($h.ok) { $ready = $true; break }
        } catch {}
        Start-Sleep -Milliseconds 50
    }
    if (-not $ready) { throw "Isolated native daemon failed to start on $daemonUrl" }

    $boot = Invoke-RestMethod "$daemonUrl/api/bootstrap" -TimeoutSec 3
    $instId = if ($boot.instances -and $boot.instances.Count -gt 0) { $boot.instances[0].id } else { $null }
    if ($WithActiveAgent) {
        $mock = Invoke-RestMethod -Method Post "$daemonUrl/api/instances" -ContentType "application/json" -Body (@{
            name = "bench-mock"
            displayName = "Benchmark fixture"
            driver = "claude"
            configMode = "isolated"
            command = (Get-Command node).Source
            launchArgs = @("$RepoRoot/native/daemon/tests/fixtures/mock_acp.mjs")
        } | ConvertTo-Json)
        $instId = $mock.id
    }
    if (-not $instId) {
        $created = Invoke-RestMethod -Method Post "$daemonUrl/api/instances" -ContentType "application/json" -Body (@{
            name = "bench-claude"
            displayName = "Claude Bench"
            badge = "CB"
            driver = "claude"
            configMode = "isolated"
            defaultModel = "claude-sonnet-4-5"
            showInUsage = $true
        } | ConvertTo-Json)
        $instId = $created.id
    }
    for ($t = 1; $t -le 10; $t++) {
        $seed = Invoke-RestMethod -Method Post "$daemonUrl/api/threads" -ContentType "application/json" -Body (@{
            title = "Benchmark Thread #$t"
            cwd = "$RepoRoot"
            providerInstanceId = $instId
            model = "claude-sonnet-4-5"
        } | ConvertTo-Json)
    }

    if ($WithActiveAgent) {
        $runningUrl = "$daemonUrl/api/threads/$($seed.id)"
        $null = Invoke-RestMethod -Method Post "$runningUrl/messages" -ContentType "application/json" -Body '{"content":"benchmark_wait"}'
    }
    $idleGpu = @()
    $idleCpu = @(); $idleWs = @(); $idlePrivate = @()
    $nativeWall = @(); $nativeInternal = @(); $nativeRss = @()
    $nativeRt = @(); $nativeWin = @(); $nativeBoot = @()
    $electronWall = @(); $electronInternal = @(); $electronRss = @(); $electronProcs = @()

    for ($r = 1; $r -le $Runs; $r++) {
        $nDir = Join-Path $OutDir "native_$r"
        $nOut = Join-Path $OutDir "native_$r.json"
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $NativeExe
        $psi.UseShellExecute = $false
        $psi.EnvironmentVariables["TAVCODE_DAEMON_URL"] = $daemonUrl
        $psi.EnvironmentVariables["TAVCODE_NO_DAEMON_SPAWN"] = "1"
        $psi.EnvironmentVariables["TAVCODE_ISOLATED"] = "1"
        $psi.EnvironmentVariables["TAVCODE_NO_TRAY"] = "1"
        $psi.EnvironmentVariables["TAVCODE_QUIT_ON_CLOSE"] = "1"
        $psi.EnvironmentVariables["TAVCODE_DESKTOP_DATA_DIR"] = $nDir
        $psi.EnvironmentVariables["TAVCODE_BENCH_OUT"] = $nOut

        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $p = [System.Diagnostics.Process]::Start($psi)
        try {
            $dl = (Get-Date).AddSeconds(12)
            while ((Get-Date) -lt $dl -and -not (Test-Path $nOut)) { Start-Sleep -Milliseconds 10 }
            $sw.Stop()
            if (-not (Test-Path $nOut)) { throw "Native run $r timed out" }
            $p.Refresh()
            $rss = [math]::Round($p.WorkingSet64 / 1MB, 1)
            $j = Get-Content $nOut -Raw | ConvertFrom-Json
            if ($NativeIdleSeconds) {
                Start-Sleep -Seconds 2
                $p.Refresh()
                $gpuStart = Get-RenderSample $p.Id
                $initial = $p.TotalProcessorTime
                $timer = [Diagnostics.Stopwatch]::StartNew()
                Start-Sleep -Seconds $NativeIdleSeconds
                $p.Refresh()
                if ($p.HasExited) { throw "Native app exited during idle sampling" }
                $cpu = [math]::Round(($p.TotalProcessorTime - $initial).TotalMilliseconds / $timer.Elapsed.TotalSeconds, 2)
                $idleCpu += $cpu
                $idleWs += [math]::Round($p.WorkingSet64 / 1MB, 2)
                $idlePrivate += [math]::Round($p.PrivateMemorySize64 / 1MB, 2)
                $gpuEnd = Get-RenderSample $p.Id
                $idleGpu += [math]::Round(1000 * ($gpuEnd.Running - $gpuStart.Running) / ($gpuEnd.Time - $gpuStart.Time), 3)
                if ($WithActiveAgent -and (Invoke-RestMethod $runningUrl).status -ne 'running') { throw 'Mock agent exited' }
                Write-Host "RUN $r GPU $($idleGpu[-1]) ms/s, CPU $cpu ms/s, WS $($idleWs[-1]) MiB, private $($idlePrivate[-1]) MiB"
                continue
            }
            $nativeWall += [math]::Round($sw.Elapsed.TotalMilliseconds, 2)
            $nativeInternal += [double]$j.interactive_ms
            $nativeRss += $rss
            if ($null -ne $j.t_rt_ms) { $nativeRt += [double]$j.t_rt_ms }
            if ($null -ne $j.t_win_open_ms) { $nativeWin += [double]$j.t_win_open_ms }
            if ($null -ne $j.t_bootstrap_ms) { $nativeBoot += [double]$j.t_bootstrap_ms }
            Write-Host "RUN $r NATIVE   wall=$([math]::Round($sw.Elapsed.TotalMilliseconds,1))ms internal=$($j.interactive_ms)ms (rt=$($j.t_rt_ms) win=$($j.t_win_open_ms) boot=$($j.t_bootstrap_ms)) rss=${rss}MB"
        } finally {
            if (-not $p.HasExited) { $p.Kill() }
            $p.WaitForExit(3000) | Out-Null
        }

        $eDir = Join-Path $OutDir "electron_$r"
        $eOut = Join-Path $OutDir "electron_$r.json"
        $ePsi = New-Object System.Diagnostics.ProcessStartInfo
        $ePsi.FileName = $ElectronExe
        $ePsi.Arguments = "`"$ElectronScript`""
        $ePsi.UseShellExecute = $false
        $ePsi.EnvironmentVariables.Remove("ELECTRON_RUN_AS_NODE")
        $ePsi.EnvironmentVariables["BENCH_URL"] = $daemonUrl
        $ePsi.EnvironmentVariables["BENCH_OUT"] = $eOut
        $ePsi.EnvironmentVariables["BENCH_USER_DATA"] = $eDir

        $swE = [System.Diagnostics.Stopwatch]::StartNew()
        $pe = [System.Diagnostics.Process]::Start($ePsi)
        try {
            $dlE = (Get-Date).AddSeconds(20)
            while ((Get-Date) -lt $dlE -and -not (Test-Path $eOut)) { Start-Sleep -Milliseconds 10 }
            $swE.Stop()
            if (-not (Test-Path $eOut)) { throw "Electron run $r failed/timed out" }
            $je = Get-Content $eOut -Raw | ConvertFrom-Json
            $electronWall += [math]::Round($swE.Elapsed.TotalMilliseconds, 2)
            $electronInternal += [double]$je.interactive_ms
            $electronRss += [double]$je.rss_mb
            $electronProcs += [int]$je.procs
            Write-Host "RUN $r ELECTRON wall=$([math]::Round($swE.Elapsed.TotalMilliseconds,1))ms internal=$($je.interactive_ms)ms rss=$($je.rss_mb)MB procs=$($je.procs)"
        } finally {
            if (-not $pe.HasExited) { $pe.Kill() }
            $pe.WaitForExit(3000) | Out-Null
        }
    }

    if ($NativeIdleSeconds) {
        [ordered]@{
            runs = $Runs
            seconds_per_run = $NativeIdleSeconds
            active_mock_agent = [bool]$WithActiveAgent
            gpu_3d_ms_per_second = Median $idleGpu
            cpu_ms_per_second = Median $idleCpu
            working_set_mib = Median $idleWs
            private_mib = Median $idlePrivate
        } | ConvertTo-Json
        return
    }
    $summary = [ordered]@{
        runs = $Runs
        daemon = "tavcode-daemon.exe (isolated temp copy)"
        threads_seeded = 10
        native_gpui = [ordered]@{
            wall_ms_median = Median $nativeWall
            internal_ms_median = Median $nativeInternal
            phase_rt_ms_median = Median $nativeRt
            phase_win_open_ms_median = Median $nativeWin
            phase_bootstrap_ms_median = Median $nativeBoot
            rss_mb_median = Median $nativeRss
            procs = 1
            binary_mb = [math]::Round((Get-Item $NativeExe).Length / 1MB, 2)
        }
        electron_isolated = [ordered]@{
            wall_ms_median = Median $electronWall
            internal_ms_median = Median $electronInternal
            rss_mb_median = Median $electronRss
            procs_median = Median ($electronProcs | ForEach-Object { [double]$_ })
            binary_mb = [math]::Round((Get-Item $ElectronExe).Length / 1MB, 2)
        }
        ratios = [ordered]@{
            wall_speedup = [math]::Round((Median $electronWall) / [math]::Max(1.0, (Median $nativeWall)), 2)
            internal_speedup = [math]::Round((Median $electronInternal) / [math]::Max(1.0, (Median $nativeInternal)), 2)
            memory_reduction = [math]::Round((Median $electronRss) / [math]::Max(1.0, (Median $nativeRss)), 2)
            binary_reduction = [math]::Round((Get-Item $ElectronExe).Length / [double](Get-Item $NativeExe).Length, 2)
        }
    }
    $summaryPath = Join-Path $OutDir "benchmark_summary.json"
    $summary | ConvertTo-Json -Depth 6 | Set-Content -Path $summaryPath -Encoding UTF8
    Write-Host "Saved summary: $summaryPath"
    Get-Content $summaryPath
} finally {
    if (-not $daemonProc.HasExited) {
        try {
            if ($runningUrl) { $null = Invoke-RestMethod -Method Post "$runningUrl/stop" -TimeoutSec 10 }
        } finally { $daemonProc.Kill($true) }
    }
    $daemonProc.WaitForExit(3000) | Out-Null
}
