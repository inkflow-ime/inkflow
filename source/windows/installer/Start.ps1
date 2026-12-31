$ErrorActionPreference = 'Stop'
$dest = Join-Path $env:ProgramFiles 'InkFlow-Preview'
$tray = Join-Path $dest 'InkFlow.exe'
if (!(Test-Path -LiteralPath $tray)) { throw 'Install the x64 preview first.' }
$process = Start-Process -FilePath $tray -WorkingDirectory $dest -PassThru
if ($process.WaitForExit(1200) -and $process.ExitCode -ne 0) { throw 'InkFlow startup failed.' }
