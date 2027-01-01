#Requires -RunAsAdministrator
param([ValidateSet('Install','Remove','Authorize','Revoke','Apply')][string]$Operation,[string]$Sid)
$ErrorActionPreference = 'Stop'
Set-Location $env:ProgramFiles
[Environment]::CurrentDirectory = $env:ProgramFiles
$root = Join-Path $env:ProgramFiles 'InkFlow'
$key = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\InkFlow'
$backup = "$root.Previous"
$journal = "$root.Transaction"
$shortcut = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'InkFlow.lnk'
$task = 'InkFlow-Apply'
function Read-Record($path) {
    $r = Get-Content -LiteralPath "$path\installation.json" -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($r.product -ne 'inkflow-ime' -or $r.platform -ne 'windows') { throw 'Unmanaged installation' }
    return $r
}
function File-Version($version) {
    if ($version -notmatch '^(\d+\.\d+\.\d+)(?:-beta\.(\d+))?$') { throw 'Bad version' }
    $revision = if ($Matches[2]) { $Matches[2] } else { '65535' }
    return [version]"$($Matches[1]).$revision"
}
function Verify-Directory($path) {
    if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unsafe directory' }
    foreach ($file in Get-ChildItem -Force -LiteralPath $path) {
        if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link' }
        if ($file.PSIsContainer) { Verify-Directory $file.FullName }
    }
}
function Verify-Files($path) {
    Verify-Directory $path
    $files = Get-Content -LiteralPath "$path\files.json" -Encoding UTF8 -Raw | ConvertFrom-Json
    foreach ($item in $files.PSObject.Properties) {
        if ($item.Name -match '(^/|\.\.|:|\\)') { throw 'Unsafe file' }
        $file = Join-Path $path $item.Name
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $item.Value) { throw "Invalid payload $file" }
    }
}
function Check-Inventory($path) {
    $files = Get-Content -LiteralPath "$path\files.json" -Raw -Encoding UTF8 | ConvertFrom-Json
    $managed = @{'files.json'=1; 'Uninstall.exe'=1; 'update-owner'=1; 'checks.sid'=1}
    foreach ($item in $files.PSObject.Properties) { $managed[$item.Name] = 1 }
    if (Test-Path "$path\voice.json") {
        $voice = Get-Content -LiteralPath "$path\voice.json" -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($voice.api -ne 1 -or $voice.platform -ne 'windows' -or $voice.arch -ne 'x86_64') { throw 'Repair or remove voice first' }
        $managed['voice.json'] = 1
        foreach ($item in $voice.files.PSObject.Properties) {
            if ($item.Name -notmatch '^(workers|resources/voice|resources/licenses/voice)/' -or $item.Name -match '(\.\.|:|\\)') { throw 'Invalid voice path' }
            if ((Get-FileHash -LiteralPath (Join-Path $path $item.Name)).Hash -ne $item.Value.sha256) { throw 'Repair voice first' }
            $managed[$item.Name] = 1
        }
    }
    foreach ($entry in Get-ChildItem -LiteralPath $path -File -Force -Recurse) {
        $name = $entry.FullName.Substring($path.Length + 1).Replace('\','/')
        if (!$managed.ContainsKey($name)) { throw "Back up and move unmanaged file first: $name" }
    }
}
function Register-Tip([bool]$remove) {
    $list = @(@('System32',''),@('SysWOW64','x86\'))
    if ($remove) { [array]::Reverse($list) }
    foreach ($pair in $list) {
        $flags = if ($remove) { '/u /s' } else { '/s' }
        $arg = "$flags `"$root\$($pair[1])InkFlow-TIP.dll`""
        $p = Start-Process "$env:WINDIR\$($pair[0])\regsvr32.exe" -ArgumentList $arg -Wait -PassThru
        if ($p.ExitCode) { throw "TIP registration failed $($pair[0])" }
    }
}
function Publish-Installation {
    $r = Read-Record $root
    Register-Tip $false
    $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    $lnk.TargetPath = "$root\InkFlow.exe"
    $lnk.WorkingDirectory = $root
    $lnk.Save()
    New-Item -Path $key -Force | Out-Null
    $props = @{DisplayName='InkFlow'; DisplayVersion=$r.version; InstallLocation=$root;
        UninstallString="`"$root\Uninstall.exe`""; DisplayIcon="$root\InkFlow.exe"}
    foreach ($k in $props.Keys) { Set-ItemProperty $key $k $props[$k] }
}
function Recover {
    if (!(Test-Path $journal)) { return }
    $phase = Get-Content $journal -Raw
    if ($phase -eq 'committed') {
        if (Test-Path $backup) { Verify-Directory $backup; Remove-Item $backup -Recurse -Force }
    } elseif ($phase -in 'new','replace') {
        if ((Test-Path $backup) -or $phase -eq 'new') {
            if (Test-Path $root) {
                Verify-Directory $root
                try { Register-Tip $true } catch { if ($phase -eq 'new') { throw } }
                Remove-Item $root -Recurse -Force
            }
            if ($phase -eq 'replace') { Move-Item $backup $root }
            else {
                if (Test-Path $key) { Remove-Item $key -Recurse }
                if (Test-Path $shortcut) { Remove-Item $shortcut }
            }
        }
        if ($phase -eq 'replace') { Publish-Installation }
    } else { throw 'Incomplete transaction. Retain backup.' }
    Remove-Item $journal
}
function Stop-IfBusy {
    if (Get-Process -Name @('InkFlow','InkFlow-Host','InkFlow-Panel','InkFlow-Plugins','InkFlow-Voice') -ErrorAction SilentlyContinue) { exit 75 }
    $busy = & "$env:WINDIR\System32\tasklist.exe" /m InkFlow-TIP.dll /fo csv /nh
    if ($LASTEXITCODE -or ($busy -match 'InkFlow-TIP.dll')) { exit 75 }
}
function Remove-Check($owner) {
    if ($owner -notmatch '^S-1-5-[0-9-]+$') { throw 'Unknown task owner' }
    $name = "InkFlow-Check-$owner"
    $job = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
    if (!$job) { return }
    if ($job.Actions.Execute -ne "$root\InkFlow-CLI.exe" -or $job.Actions.Arguments -ne '--update-task') {
        throw 'Unmanaged check task'
    }
    if ($job.State -eq 'Running') { throw 'Wait for update check to finish' }
    Unregister-ScheduledTask -TaskName $name -Confirm:$false
}
function Revoke-Auto {
    if (Get-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue) {
        Unregister-ScheduledTask -TaskName $task -Confirm:$false
    }
}
if (![Environment]::Is64BitProcess) { throw 'Requires native x64' }
if ($Operation -eq 'Apply') {
    # Only accept independently verified releases copied to a protected directory.
    Stop-IfBusy
    $dir = Join-Path $env:ProgramFiles ("InkFlow.Candidate-" + [guid]::NewGuid())
    New-Item $dir -ItemType Directory | Out-Null
    try {
        $source = Get-Content "$root\update-owner" -Raw
        if ($source -notmatch '^[A-Z]:\\' -or $source.Contains('..')) { throw 'Invalid owner' }
        if ((Get-Content -LiteralPath "$source\policy.json" -Raw | ConvertFrom-Json).policy -ne 'auto') { exit 75 }
        Copy-Item -LiteralPath "$source\candidate.json" -Destination $dir
        $record = Get-Content "$dir\candidate.json" -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($record.asset.file -notmatch '^InkFlow-[0-9.beta-]+-Windows11-x64-Setup\.exe$') { throw 'Invalid filename' }
        Copy-Item -LiteralPath (Join-Path $source $record.asset.file) -Destination "$dir\release.exe"
        & "$root\InkFlow-CLI.exe" --verify-update $dir
        if ($LASTEXITCODE) { throw 'Untrusted release' }
        $signature = Get-AuthenticodeSignature "$dir\release.exe"
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $record.asset.publisher) { throw 'Untrusted publisher' }
        Stop-IfBusy
        $child = Start-Process "$dir\release.exe" -ArgumentList '/S /MACHINE' -Wait -PassThru
        exit $child.ExitCode
    } finally { Remove-Item $dir -Recurse -Force }
}
$lock = [IO.File]::Open("$root.InstallLock",'OpenOrCreate','ReadWrite','None')
try {
    if ($Operation -in "Install","Remove") { Stop-IfBusy }
    Recover
    $old = Test-Path $root
    if ($old) {
        Verify-Directory $root
        $before = Read-Record $root
        if ($Operation -in 'Install','Remove') { Check-Inventory $root }
        if ((Get-ItemProperty $key).InstallLocation -ne $root) { throw 'Unmanaged installation' }
    } elseif ((Test-Path $key) -or (Test-Path $backup) -or (Test-Path $shortcut)) { throw 'Installation conflict' }
    if ($Operation -eq 'Revoke') { Revoke-Auto; Remove-Item "$root\update-owner" -Force -ErrorAction SilentlyContinue; exit 0 }
    $ownerSid = if ($old) { Get-Content -LiteralPath "$root\checks.sid" -Raw } else { $Sid }
    if ($ownerSid -notmatch '^S-1-5-[0-9-]+$') { throw 'Missing installation owner. Run Setup as the desktop user.' }
    if ($Operation -eq 'Authorize') {
        if ($Sid -ne $ownerSid) { throw 'Only the original user can authorize automatic installation' }
        $script = "$root\Machine.ps1"
        if ((Get-AuthenticodeSignature $script).Status -ne 'Valid') { throw 'Signed installation required' }
        if ($Sid -notmatch '^S-1-5-21-[0-9-]+$') { throw 'Invalid owner' }
        $profileDir=(Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$Sid").ProfileImagePath
        $owner=Join-Path $profileDir 'AppData\Local\InkFlow\inkflow-updates'
        if (!$owner -or $owner -notmatch '^[A-Z]:\\' -or $owner.Contains('..')) { throw 'Missing update owner' }
        [IO.File]::WriteAllText("$root\update-owner",$owner)
        $action = New-ScheduledTaskAction -Execute "$PSHOME\powershell.exe" -Argument "-NoProfile -NonInteractive -File `"$script`" Apply"
        $principal = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
        Register-ScheduledTask -TaskName $task -Action $action -Principal $principal -Force | Out-Null
        $svc=New-Object -ComObject Schedule.Service
        $svc.Connect()
        $svc.GetFolder('\').GetTask($task).SetSecurityDescriptor("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGX;;;$Sid)",0)
        exit 0
    }
    $removing = $Operation -eq 'Remove'
    if (!$removing) {
        if ($PSScriptRoot -notlike "$root.Stage-*") { throw 'Invalid staging directory' }
        Verify-Files $PSScriptRoot
        $new = Read-Record $PSScriptRoot
        [IO.File]::WriteAllText("$PSScriptRoot\checks.sid",$ownerSid)
        if ($old -and (File-Version $before.version) -gt (File-Version $new.version)) { throw 'Downgrade blocked' }
    }
    if ($old) {
        if (Test-Path "$root\.voice-update") { throw 'Complete voice recovery first' }
        if (Test-Path "$root\voice.json") {
            if ($removing) { throw 'Remove voice with the InkFlow CLI first' }
            foreach ($name in 'voice.json','workers','resources\voice','resources\licenses\voice') {
                Copy-Item "$root\$name" "$PSScriptRoot\$name" -Recurse
            }
        }
        if (!$removing -and (Test-Path "$root\update-owner")) {
            if (!$new.publisher -or $new.publisher -ne $before.publisher -or $before.channel -ne $new.channel) {
                throw 'Disable automatic installation before switching channels or publishers'
            }
            Copy-Item "$root\update-owner" $PSScriptRoot
        }
    }
    $phase = if ($old) { 'replace' } else { 'new' }
    [IO.File]::WriteAllText($journal,$phase)
    try {
        if ($old) { Register-Tip $true; Move-Item $root $backup }
        if (!$removing) {
            Move-Item $PSScriptRoot $root
            Publish-Installation
        } else {
            if (Test-Path $shortcut) { Remove-Item $shortcut }
            Remove-Item $key -Recurse
            Remove-Check $ownerSid
            Revoke-Auto
        }
        [IO.File]::WriteAllText($journal,'committed')
    } catch {
        Write-Warning $_
        try { Recover } catch { Write-Warning $_; exit 78 }
        exit 77
    }
    try { Recover } catch { Write-Warning $_; exit 3010 }
} finally { $lock.Dispose() }
