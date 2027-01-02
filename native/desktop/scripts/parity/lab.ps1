<#
Side-by-side visual checks of the Electron app and the native app on isolated data.
Everything lives in -Root; the installed app, its daemon and real data are never used.

  lab.ps1 start [-Dark]            start the isolated daemon and both apps at 1280x820 logical px
  lab.ps1 native                   restart only the native app (after a rebuild)
  lab.ps1 shot -Name main          save <Name>-electron.png and <Name>-native.png
  lab.ps1 click -X 24 -Y 20 [-App native|electron]
  lab.ps1 wheel -X .. -Y .. -Notches -3
  lab.ps1 js -Code "..."           run script in the isolated Electron page
  lab.ps1 stop                     stop only the processes started here
#>
param(
    [Parameter(Mandatory)][ValidateSet("start", "native", "shot", "click", "wheel", "js", "stop", "state", "size")][string]$Action,
    [switch]$NativeOnly,
    [string]$Root = (Join-Path $env:TEMP "tavcode-parity\lab"),
    [string]$NativeExe = "", [string]$ElectronExe = "", [string]$Name = "shot", [string]$App = "native",
    [double]$X, [double]$Y, [int]$Notches = -3, [int]$Count = 1, [string]$Code = "",
    [int]$Width = 1280, [int]$Height = 820, [switch]$Dark, [switch]$Hover
)
$ErrorActionPreference = "Stop"
$Repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..\..")).Path
# A linked worktree has no Electron build of its own, so fall back to the main checkout.
$Main = Split-Path (git -C $Repo rev-parse --path-format=absolute --git-common-dir)
function Find-Built([string[]]$Paths) {
    foreach ($base in $Repo, $Main) {
        $found = $Paths | ForEach-Object { Get-Item (Join-Path $base $_) -ErrorAction SilentlyContinue } | Sort-Object LastWriteTime | Select-Object -Last 1
        if ($found) { return $found.FullName }
    }
    throw "Build $($Paths -join ' or ') first"
}
if (-not $NativeExe) { $NativeExe = Find-Built "native\desktop\target\lab\tavcode.exe", "native\desktop\target\release\tavcode.exe" }
if (-not $NativeOnly -and $Action -eq "start" -and -not $ElectronExe) { $ElectronExe = Find-Built "archived\release\win-unpacked\tavcode.exe" }
# "start" clears data folders, so -Root may only be a plain folder below %TEMP%\tavcode-parity.
$Allowed = [IO.Path]::GetFullPath((Join-Path $env:TEMP "tavcode-parity")).TrimEnd("\") + "\"
$Root = [IO.Path]::GetFullPath($Root).TrimEnd("\")
if (-not $Root.StartsWith($Allowed, [StringComparison]::OrdinalIgnoreCase)) { throw "-Root must be inside $Allowed" }
function Assert-PlainPath([string]$Path) {
    for ($p = $Path; $p.Length -ge $Allowed.Length - 1; $p = Split-Path $p) {
        $item = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue
        if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "$p is a link; refusing to use it" }
    }
}
Assert-PlainPath $Root
$Marker = Join-Path $Root ".tavcode-parity"
$StateFile = Join-Path $Root "lab.json"
$Shots = Join-Path $Root "shots"
Add-Type -Path (Join-Path $PSScriptRoot "capture.cs") -ReferencedAssemblies System.Drawing.Common, System.Drawing.Primitives, System.Runtime, System.Runtime.InteropServices, System.Threading.Thread, System.Private.Windows.GdiPlus, System.Private.Windows.Core

function Get-FreePort { $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0); $l.Start(); $p = $l.LocalEndpoint.Port; $l.Stop(); $p }
function Start-Isolated([string]$File, [string[]]$Arguments, [hashtable]$Env) {
    $psi = [Diagnostics.ProcessStartInfo]::new($File)
    $psi.UseShellExecute = $false
    foreach ($a in $Arguments) { $psi.ArgumentList.Add($a) }
    foreach ($k in @($psi.Environment.Keys)) { if ($k -like "TAVCODE_*" -or $k -eq "ELECTRON_RUN_AS_NODE") { [void]$psi.Environment.Remove($k) } }
    foreach ($k in $Env.Keys) { $psi.Environment[$k] = $Env[$k] }
    [Diagnostics.Process]::Start($psi)
}
function Stop-Owned([int]$Id, [string]$Path) {
    # Match the path as well as the id, so a reused id can never hit another program.
    $p = Get-Process -Id $Id -ErrorAction SilentlyContinue
    if ($p -and $p.Path -eq $Path) { $p.Kill($true); [void]$p.WaitForExit(5000) }
}
function Get-Window([int]$Id) {
    for ($i = 0; $i -lt 100; $i++) {
        $h = [ParityWindow]::Find(@($Id)); if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 100
    }
    throw "No window for process $Id"
}
function Set-Size($Handle) {
    $s = [ParityWindow]::GetDpiForWindow($Handle) / 96.0
    [ParityWindow]::Resize($Handle, 60, 40, [int]($Width * $s), [int]($Height * $s))
}
function Start-Native($S) {
    $bin = Join-Path $Root "native\tavcode.exe"
    New-Item -ItemType Directory -Force (Split-Path $bin) | Out-Null
    Copy-Item -Force $NativeExe $bin
    $p = Start-Isolated $bin @() @{
        TAVCODE_DAEMON_URL = $S.url; TAVCODE_NO_DAEMON_SPAWN = "1"; TAVCODE_ISOLATED = "1"; TAVCODE_NO_TRAY = "1"
        TAVCODE_QUIT_ON_CLOSE = "1"; TAVCODE_DESKTOP_DATA_DIR = (Join-Path $Root "native-data")
    }
    $S.native = $p.Id; $S.nativePath = $bin
    Set-Size (Get-Window $p.Id)
}

if ($Action -eq "start") {
    if (Test-Path $StateFile) { & $PSCommandPath stop -Root $Root }
    if (-not (Test-Path $Marker)) {
        if ((Test-Path $Root) -and (Get-ChildItem -LiteralPath $Root -Force | Select-Object -First 1)) { throw "$Root is not empty and was not created by this script" }
        New-Item -ItemType Directory -Force $Root | Out-Null
        New-Item -ItemType File $Marker | Out-Null
    }
    foreach ($d in "data", "electron-data", "native-data", "home", "workspace") {
        $dir = Join-Path $Root $d; Assert-PlainPath $dir
        if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
        New-Item -ItemType Directory -Force $dir | Out-Null
    }
    New-Item -ItemType Directory -Force $Shots | Out-Null
    $port = Get-FreePort; $S = @{ url = "http://127.0.0.1:$port"; debug = (Get-FreePort) }
    $daemon = Join-Path $Root "tavcode-daemon.exe"
    Copy-Item -Force (Find-Built "native\daemon\target\release\tavcode-daemon.exe") $daemon
    # An empty home and a system-only PATH keep the daemon away from signed-in accounts.
    $sandboxHome = Join-Path $Root "home"
    # Git is the one extra tool on PATH: the diff panel needs it.
    $gitDir = Split-Path (Get-Command git.exe).Source
    $daemonEnv = @{
        TAVCODE_DAEMON_HOST = "127.0.0.1"; TAVCODE_DAEMON_PORT = "$port"; TAVCODE_DATA_DIR = (Join-Path $Root "data")
        TAVCODE_WEB_DIST_DIR = (Split-Path (Find-Built "native\web-dist\index.html")); USERPROFILE = $sandboxHome; HOME = $sandboxHome
        APPDATA = $sandboxHome; LOCALAPPDATA = $sandboxHome; PATH = "$env:SystemRoot\System32;$env:SystemRoot;$gitDir"
        TAVCODE_IGNORE_REGISTRY_PATH = "1"
    }
    $start = {
        $p = Start-Isolated $daemon @() $daemonEnv
        for ($i = 0; $i -lt 100; $i++) { try { if ((Invoke-RestMethod "$($S.url)/api/health" -TimeoutSec 1).ok) { break } } catch {}; Start-Sleep -Milliseconds 100 }
        $p
    }
    $p = & $start; Stop-Owned $p.Id $daemon
    & node --no-warnings (Join-Path $PSScriptRoot "seed.mjs") (Join-Path $Root "data") (Join-Path $Root "workspace") $(if ($Dark) { "dark" } else { "light" })
    if ($LASTEXITCODE) { throw "Seeding failed" }
    $p = & $start; $S.daemon = $p.Id; $S.daemonPath = $daemon
    if (-not $NativeOnly) {
        $p = Start-Isolated $ElectronExe @("--user-data-dir=$(Join-Path $Root 'electron-data')", "--remote-debugging-port=$($S.debug)", "--disable-backgrounding-occluded-windows", "--disable-features=CalculateNativeWinOcclusion") @{ TAVCODE_DAEMON_URL = $S.url }
        $S.electron = $p.Id; $S.electronPath = $ElectronExe
        $S | ConvertTo-Json | Set-Content $StateFile
        Set-Size (Get-Window $p.Id)
    }
    $S | ConvertTo-Json | Set-Content $StateFile
    Start-Native $S
    $S | ConvertTo-Json | Set-Content $StateFile
    "daemon $($S.url), electron $($S.electron), native $($S.native)"
    return
}
$S = Get-Content $StateFile -Raw | ConvertFrom-Json -AsHashtable
switch ($Action) {
    "native" { Stop-Owned $S.native $S.nativePath; Start-Native $S; $S | ConvertTo-Json | Set-Content $StateFile }
    "stop" {
        foreach ($k in "native", "electron", "daemon") { if ($S[$k]) { Stop-Owned $S[$k] $S["${k}Path"] } }
        Remove-Item $StateFile
    }
    "shot" { foreach ($k in "electron", "native") { if (-not $S[$k]) { continue }; if ($App -eq "native" -and $PSBoundParameters.ContainsKey("App") -and $k -ne "native") { continue }; [ParityWindow]::Save((Get-Window $S[$k]), (Join-Path $Shots "$Name-$k.png")) }; $Shots }
    "click" { [ParityWindow]::Click((Get-Window $S[$App]), $X, $Y, $Hover, $Count) }
    "wheel" { [ParityWindow]::Wheel((Get-Window $S[$App]), $X, $Y, $Notches) }
    "size" { foreach ($k in "electron", "native") { if (-not $S[$k]) { continue }; Set-Size (Get-Window $S[$k]) } }
    "state" { foreach ($k in "electron", "native") { if (-not $S[$k]) { continue }; $h = Get-Window $S[$k]; "$k bounds=$([ParityWindow]::Bounds($h) -join ',') dpi=$([ParityWindow]::GetDpiForWindow($h)) max=$([ParityWindow]::IsZoomed($h)) min=$([ParityWindow]::IsIconic($h))" } }
    "js" { $Code | & node (Join-Path $PSScriptRoot "page.mjs") $S.debug }
}
