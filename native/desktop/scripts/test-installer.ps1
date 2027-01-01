# Installs, updates and removes tavcode for real, next to the last release for comparison.
# Only for a machine without tavcode, such as a GitHub runner.
param(
    [Parameter(Mandatory)][string]$Setup,
    # An installer up to 0.5.8, which used NSIS.
    [Parameter(Mandatory)][string]$Previous
)
$ErrorActionPreference = 'Stop'
$key = '1c01eae3-4c5e-54e7-94d1-3f058342b4e5'
$apps = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$key"
$dir = "$env:LOCALAPPDATA\Programs\tavcode"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$links = "$([Environment]::GetFolderPath('Programs'))\tavcode.lnk", "$([Environment]::GetFolderPath('Desktop'))\tavcode.lnk"
if ((Test-Path $apps) -or (Test-Path $dir)) { throw 'tavcode is already installed here' }
$version = [regex]::Match((Split-Path $Setup -Leaf), '\d+\.\d+\.\d+').Value
$times = [ordered]@{}

function Assert([bool]$Condition, [string]$Message) { if (!$Condition) { throw "FAILED: $Message" } }
function Invoke-Timed([string]$Name, [string]$File, [string[]]$Arguments) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -PassThru
    if (!$process.WaitForExit(120000)) { $process.Kill($true); throw "FAILED: $Name did not finish" }
    $times[$Name] = [Math]::Round($watch.Elapsed.TotalSeconds, 2)
    Write-Host "$Name`: $($times[$Name]) s"
    Assert ($process.ExitCode -eq 0) "$Name ended with $($process.ExitCode)"
}
function Get-Installed { Get-Process tavcode, tavcode-daemon -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dir\*" } }
function Wait-Until([scriptblock]$Condition, [string]$Message) {
    $end = (Get-Date).AddSeconds(30)
    while (!(& $Condition)) {
        if ((Get-Date) -gt $end) { throw "FAILED: $Message" }
        Start-Sleep -Milliseconds 200
    }
}
function Start-Tavcode {
    Start-Process "$dir\tavcode.exe" '--background'
    Wait-Until { try { (Invoke-RestMethod http://127.0.0.1:4380/api/health -TimeoutSec 2).ok } catch { $false } } 'the background service did not start'
}
function Assert-Installed {
    Assert ((Get-ItemProperty $apps).DisplayVersion -eq $version) 'wrong version in Installed apps'
    Assert ((Get-ItemProperty $apps).UninstallString -eq "`"$dir\tavcode.exe`" --uninstall") 'wrong uninstall command'
    Assert ((Get-ItemProperty "HKCU:\Software\$key").InstallLocation -eq $dir) 'wrong install location'
    foreach ($file in 'tavcode.exe', 'tavcode-daemon.exe', 'web-dist\index.html', 'ui-dist\manifest.json', '.tavcode-files') {
        Assert (Test-Path -LiteralPath "$dir\$file") "missing $file"
    }
    foreach ($left in 'Uninstall tavcode.exe', '.tavcode-update', '.tavcode-update.lock') {
        Assert (!(Test-Path -LiteralPath "$dir\$left")) "$left was left behind"
    }
}
function Assert-Removed {
    Wait-Until { !(Test-Path $dir) } 'the program folder was left behind'
    Assert (!(Test-Path $apps) -and !(Test-Path "HKCU:\Software\$key")) 'registry keys were left behind'
    foreach ($link in $links) { Assert (!(Test-Path -LiteralPath $link)) "$link was left behind" }
}

# Update an NSIS installation while it runs, with a shortcut the user deleted and autostart on.
Invoke-Timed 'old: first install' $Previous '/S'
Start-Tavcode
if (!(Test-Path -LiteralPath $run)) {
    New-Item -Path $run -Force | Out-Null
}
Set-ItemProperty $run tavcode "`"$dir\tavcode.exe`" --background"
Remove-Item -LiteralPath $links[1]
Invoke-Timed 'new: update a running NSIS installation' $Setup '/S', '--updated'
Assert-Installed
Assert (!(Get-Installed)) 'the old version still runs'
Assert (!(Test-Path -LiteralPath $links[1])) 'a deleted shortcut came back'
Assert (Test-Path -LiteralPath $links[0]) 'the start menu shortcut is gone'

# The same update the old way, which also shows that going back still works.
Start-Tavcode
Get-Installed | Stop-Process -Force
Invoke-Timed 'old: update' $Previous '/S', '--updated'
Invoke-Timed 'new: update' $Setup '/S', '--updated'
Assert-Installed

Start-Tavcode
Invoke-Timed 'new: same version again, and start it' $Setup '/S', '--updated', '--force-run'
Assert-Installed
Wait-Until { Get-Process tavcode -ErrorAction SilentlyContinue | Where-Object Path -eq "$dir\tavcode.exe" } 'tavcode did not start after the update'
Wait-Until { Get-Process tavcode-daemon -ErrorAction SilentlyContinue } 'the background service did not start after the update'

Invoke-Timed 'new: uninstall' "$dir\tavcode.exe" '--uninstall', '/S'
Assert-Removed
Assert (!(Get-ItemProperty $run).tavcode) 'autostart was left behind'

Invoke-Timed 'new: first install' $Setup '/S'
Assert-Installed
$shell = New-Object -ComObject WScript.Shell
foreach ($link in $links) { Assert ($shell.CreateShortcut($link).TargetPath -eq "$dir\tavcode.exe") "wrong shortcut $link" }
$id = (New-Object -ComObject Shell.Application).NameSpace((Split-Path $links[0])).ParseName('tavcode.lnk').ExtendedProperty('System.AppUserModel.ID')
Assert ($id -eq 'dev.tav.tavcode') "wrong application id: $id"
Set-Content "$dir\mine.txt" 'keep'
Invoke-Timed 'new: uninstall with a file of the user' "$dir\tavcode.exe" '--uninstall', '/S'
Wait-Until { !(Test-Path "$dir\tavcode.exe") } 'tavcode.exe was left behind'
Assert ((Get-ChildItem $dir -Force).Name -eq 'mine.txt') 'only the file of the user should stay'
Remove-Item -LiteralPath $dir -Recurse

$table = "| Step | Seconds |`n| --- | ---: |`n" + (($times.GetEnumerator() | ForEach-Object { "| $($_.Key) | $($_.Value) |" }) -join "`n")
if ($env:GITHUB_STEP_SUMMARY) { Add-Content $env:GITHUB_STEP_SUMMARY $table }
Write-Host "`n$table"
