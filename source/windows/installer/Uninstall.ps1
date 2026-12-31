#Requires -RunAsAdministrator
$ErrorActionPreference = 'Stop'
if ([IntPtr]::Size -ne 8) { throw 'Use x64 PowerShell.' }
$dest = Join-Path $env:ProgramFiles 'InkFlow-Preview'
$files = @() # PACKAGE_FILES
if (!$files.Count) { throw 'Use the packaged uninstaller.' }
$directory = Get-Item -LiteralPath $dest
if (($directory.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    (Get-Content -LiteralPath "$dest/.inkflow-preview" -Raw).Trim() -ne 'InkFlow-TIP-dual-v2') {
    throw 'Unrecognized installation directory.'
}
if ((Test-Path -LiteralPath "$dest\voice.json") -or (Test-Path -LiteralPath "$dest\.voice-update")) {
    throw 'Remove the voice component with InkFlow-CLI voice remove before uninstalling.'
}
foreach ($name in @('InkFlow-CLI', 'InkFlow-Dict')) {
    if (Get-Process -Name $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq "$dest\$name.exe" }) {
        throw "Close $name before uninstalling."
    }
}
if (Test-Path -LiteralPath "$dest/InkFlow.exe") {
    foreach ($arg in @('--quit', '--startup-off')) {
        $result = Start-Process "$dest/InkFlow.exe" -ArgumentList $arg -Wait -PassThru
        if ($result.ExitCode -ne 0) { throw "InkFlow $arg failed. Close the tray and retry." }
    }
}
if (!(Test-Path -LiteralPath "$dest/.unregistered")) {
    $unregister = Start-Process "$env:SystemRoot/SysWOW64/regsvr32.exe" -ArgumentList "/u /s `"$dest\x86\InkFlow-TIP.dll`"" -Wait -PassThru
    if ($unregister.ExitCode -ne 0) { throw "x86 COM unregistration failed ($($unregister.ExitCode))" }
    try {
        $unregister = Start-Process "$env:SystemRoot/System32/regsvr32.exe" -ArgumentList "/u /s `"$dest\InkFlow-TIP.dll`"" -Wait -PassThru
        if ($unregister.ExitCode -ne 0) { throw "TSF unregistration failed ($($unregister.ExitCode))" }
    } catch {
        $unregister = Start-Process "$env:SystemRoot/System32/regsvr32.exe" -ArgumentList "/s `"$dest\InkFlow-TIP.dll`"" -Wait -PassThru
        if ($unregister.ExitCode -ne 0) { throw "TSF rollback failed ($($unregister.ExitCode))" }
        $unregister = Start-Process "$env:SystemRoot/SysWOW64/regsvr32.exe" -ArgumentList "/s `"$dest\x86\InkFlow-TIP.dll`"" -Wait -PassThru
        if ($unregister.ExitCode -ne 0) { throw "x86 COM rollback failed ($($unregister.ExitCode))" }
        throw
    }
    New-Item -Path "$dest/.unregistered" -ItemType File | Out-Null
}
Get-Process -Name InkFlow-Plugins -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq "$dest\InkFlow-Plugins.exe" } | Stop-Process
Get-Process -Name InkFlow-Worker-asr -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq "$dest\workers\InkFlow-Worker-asr.exe" } | Stop-Process
Get-Process -Name InkFlow-Voice -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq "$dest\workers\InkFlow-Voice.exe" } | Stop-Process
Get-Process -Name InkFlow-Host -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq "$dest\InkFlow-Host.exe" } | Stop-Process
Get-Process -Name InkFlow-Panel -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq "$dest\InkFlow-Panel.exe" } | Stop-Process
try {
    $parents = @{}
    foreach ($item in $files) {
        $path = Join-Path $dest $item
        $dir = Split-Path -Parent $path
        while ($dir -and $dir -ne $dest) {
            if ((Test-Path -LiteralPath $dir) -and ((Get-Item -LiteralPath $dir).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw 'Unexpected link in installation.'
            }
            $parents[$dir] = $true
            $dir = Split-Path -Parent $dir
        }
        if (Test-Path -LiteralPath $path -PathType Leaf) { Remove-Item -LiteralPath $path -Force }
    }
    foreach ($dir in ($parents.Keys | Sort-Object Length -Descending)) {
        if ((Test-Path -LiteralPath $dir) -and !(Get-ChildItem -LiteralPath $dir -Force)) {
            Remove-Item -LiteralPath $dir
        }
    }
} catch {
    throw 'Close applications using InkFlow or sign out, then run Uninstall.ps1 from the extracted ZIP again.'
}
$menu = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'InkFlow Preview'
if (Test-Path -LiteralPath $menu) {
    $shell = New-Object -ComObject WScript.Shell
    foreach ($name in @('InkFlow')) {
        $link = "$menu\$name.lnk"
        if ((Test-Path -LiteralPath $link) -and $shell.CreateShortcut($link).TargetPath -eq "$dest\$name.exe") {
            Remove-Item -LiteralPath $link
        }
    }
    if (!(Get-ChildItem -LiteralPath $menu -Force)) { Remove-Item -LiteralPath $menu }
}
Remove-Item -LiteralPath "$dest/.inkflow-preview", "$dest/.unregistered" -Force
if (!(Get-ChildItem -LiteralPath $dest -Force)) { Remove-Item -LiteralPath $dest }
Write-Host 'InkFlow preview uninstalled. Local application data was preserved.'
