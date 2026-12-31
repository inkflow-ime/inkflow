#Requires -RunAsAdministrator
$ErrorActionPreference = 'Stop'
if ([IntPtr]::Size -ne 8 -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Use x64 PowerShell.' }
$studio = Join-Path $env:LOCALAPPDATA 'InkFlow\studio'
if (Test-Path -LiteralPath "$studio\input.conf") { throw 'Earlier data format detected. Preserve and review your InkFlow data before installation.' }
$check = Start-Process -FilePath (Join-Path $PSScriptRoot 'InkFlow-CLI.exe') -ArgumentList '--preflight' -Wait -PassThru
if ($check.ExitCode -ne 0) { throw 'Preserve your current installation. Check and export personal projects and bindings first.' }
$dest = Join-Path $env:ProgramFiles 'InkFlow-Preview'
if (Test-Path -LiteralPath $dest) { throw "Uninstall the previous preview first. Directory already exists at $dest" }
$files = @() # PACKAGE_FILES
if (!$files.Count) { throw 'Use the packaged installer.' }
foreach ($item in $files) {
    if (!(Test-Path -LiteralPath (Join-Path $PSScriptRoot $item))) { throw "Missing $item" }
}
$createdMenu = $false
$registered = $false
New-Item -ItemType Directory -Path $dest | Out-Null
try {
    foreach ($item in $files) {
        $target = Join-Path $dest $item
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $item) -Destination $target
    }
    Set-Content -LiteralPath "$dest/.inkflow-preview" -Value 'InkFlow-TIP-dual-v2' -Encoding Ascii
    $shell = New-Object -ComObject WScript.Shell
    $menu = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'InkFlow Preview'
    New-Item -ItemType Directory -Path $menu | Out-Null
    $createdMenu = $true
    foreach ($name in @('InkFlow')) {
        $link = $shell.CreateShortcut("$menu\$name.lnk")
        $link.TargetPath = "$dest\$name.exe"
        $link.WorkingDirectory = $dest
        $link.IconLocation = "$dest\InkFlow.exe,0"
        $link.Save()
    }
    $register = Start-Process "$env:SystemRoot/System32/regsvr32.exe" -ArgumentList "/s `"$dest\InkFlow-TIP.dll`"" -Wait -PassThru
    if ($register.ExitCode -ne 0) { throw "TSF registration failed ($($register.ExitCode))" }
    $registered = $true
    $register = Start-Process "$env:SystemRoot/SysWOW64/regsvr32.exe" -ArgumentList "/s `"$dest\x86\InkFlow-TIP.dll`"" -Wait -PassThru
    if ($register.ExitCode -ne 0) { throw "x86 COM registration failed ($($register.ExitCode))" }
} catch {
    if ($registered) {
        $register = Start-Process "$env:SystemRoot/System32/regsvr32.exe" -ArgumentList "/u /s `"$dest\InkFlow-TIP.dll`"" -Wait -PassThru
        if ($register.ExitCode -ne 0) { throw "Registration rollback failed, retained files ($($register.ExitCode))" }
    }
    if ($createdMenu) { Remove-Item -LiteralPath $menu -Recurse -Force }
    Remove-Item -LiteralPath $dest -Recurse -Force
    throw
}
Write-Host 'Registered InkFlow. Run Start.ps1 from a normal user session, then select InkFlow with Win+Space.'
