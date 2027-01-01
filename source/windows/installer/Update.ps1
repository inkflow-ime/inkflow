param([string]$Operation,[string]$Value)
$ErrorActionPreference='Stop'
$root=Join-Path $env:ProgramFiles 'InkFlow'
$state=Join-Path $env:LOCALAPPDATA 'InkFlow\inkflow-updates'
$policy="$state\policy.json"
$sid=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$task="InkFlow-Check-$sid"
function Machine($op) {
    $argsList = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$root\Machine.ps1`" $op $sid"
    $p=Start-Process "$PSHOME\powershell.exe" -Verb RunAs -ArgumentList $argsList -Wait -PassThru
    if ($p.ExitCode) { exit $p.ExitCode }
}
function Is-Owner {
    return ((Get-Content -LiteralPath "$root\checks.sid" -Raw) -eq $sid)
}
function Already-Installed {
    if ((Test-Path "$root.Transaction") -or (Test-Path "$root.Previous")) { return $false }
    try {
        if (!(Test-Path "$root\Uninstall.exe") -or !(Test-Path "$root\checks.sid")) { return $false }
        $reg = Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\InkFlow'
        $candidate = Get-Content "$PSScriptRoot\installation.json" -Raw | ConvertFrom-Json
        if ($reg.DisplayVersion -ne $candidate.version -or $reg.InstallLocation -ne $root) { return $false }
        $cls = 'HKLM:\SOFTWARE\Classes\CLSID\{C7A8AEF9-02D6-48DC-B361-3E5467784F14}\InprocServer32'
        $wow = $cls.Replace('\Classes\CLSID\', '\Classes\WOW6432Node\CLSID\')
        if ((Get-Item $cls).GetValue('') -ne "$root\InkFlow-TIP.dll" -or
            (Get-Item $wow).GetValue('') -ne "$root\x86\InkFlow-TIP.dll") { return $false }
        $link = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'InkFlow.lnk'
        if (!(Test-Path $link)) { return $false }
        $fileList = "$PSScriptRoot\files.json"
        if ((Get-FileHash "$root\files.json").Hash -ne (Get-FileHash $fileList).Hash) { return $false }
        $files = Get-Content $fileList -Encoding UTF8 -Raw | ConvertFrom-Json
        foreach ($item in $files.PSObject.Properties) {
            if ((Get-FileHash -LiteralPath (Join-Path $root $item.Name)).Hash -ne $item.Value) { return $false }
        }
        return $true
    } catch { return $false }
}
function Set-Policy($next) {
    if (!(Is-Owner)) { throw 'Only the installation owner manages machine updates' }
    if ($next -notin 'off','download','notify','auto') { throw 'Invalid policy' }
    $previous=if (Test-Path $policy) { (Get-Content $policy -Raw|ConvertFrom-Json).policy }
    if ($next -eq 'auto' -and $previous -ne 'auto') { Machine Authorize }
    if ($next -ne 'auto' -and $previous -eq 'auto' -and (Test-Path "$root\update-owner")) { Machine Revoke }
    if ($next -eq 'off') {
        if (Get-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue) {
            Unregister-ScheduledTask -TaskName $task -Confirm:$false
        }
    } else {
        $action=New-ScheduledTaskAction -Execute "$root\InkFlow-CLI.exe" -Argument '--update-task'
        $trigger=New-ScheduledTaskTrigger -Daily -At 12pm -RandomDelay (New-TimeSpan -Minutes 30)
        $settings=New-ScheduledTaskSettingsSet -StartWhenAvailable -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Minutes 12)
        $account=New-ScheduledTaskPrincipal -UserId $sid -LogonType Interactive -RunLevel Limited
        Register-ScheduledTask -TaskName $task -Action $action -Trigger $trigger -Principal $account -Settings $settings -Force|Out-Null
    }
    New-Item -ItemType Directory -Path $state -Force|Out-Null
    $record=@{policy=$next;revision=[guid]::NewGuid().ToString()}|ConvertTo-Json -Compress
    [IO.File]::WriteAllText("$policy.new",$record)
    Move-Item "$policy.new" $policy -Force
}
switch ($Operation) {
    'status' { if(!(Get-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue)){exit 1} }
    'policy' { Set-Policy $Value }
    'setup' {
        if ([Environment]::OSVersion.Version.Build -lt 22000) { throw 'Windows 11 required' }
        if (!(Get-WinUserLanguageList | Where-Object LanguageTag -eq 'zh-CN')) { throw 'Add Chinese (Simplified, China) first' }
        $fresh=!(Test-Path $root)
        if (!(Already-Installed)) {
            if (Test-Path "$root\installation.json") {
                $before=Get-Content "$root\installation.json" -Raw | ConvertFrom-Json
                $after=Get-Content "$PSScriptRoot\installation.json" -Raw | ConvertFrom-Json
                if ($before.channel -eq 'latest' -and $after.channel -eq 'beta') {
                    $shell=New-Object -ComObject WScript.Shell
                    if ($shell.Popup('Switch this computer from stable to beta?',60,'InkFlow',36) -ne 6) { exit 76 }
                }
            }
            try {
                $p=Start-Process -FilePath $Value -ArgumentList "/S /MACHINE /OWNER=$sid" -Verb RunAs -Wait -PassThru
            } catch {
                if ($_.Exception.NativeErrorCode -eq 1223) { exit 76 }
                throw
            }
            if ($p.ExitCode) { exit $p.ExitCode }
        }
        if (!(Is-Owner)) { Write-Warning 'Updates belong to the original installation user.'; exit 0 }
        if ($fresh -or !(Test-Path $policy)) {
            try { Set-Policy download } catch {
                New-Item -ItemType Directory -Path $state -Force | Out-Null
                [IO.File]::WriteAllText($policy,'{"policy":"download","revision":"unscheduled"}')
                Write-Warning 'Updates inactive. Retry updates policy.'
            }
        }
    }
    'uninstall' {
        if (Test-Path "$root\voice.json") { throw 'Remove the voice component first' }
        foreach ($option in '--quit','--startup-off') {
            $tray=Start-Process "$root\InkFlow.exe" -ArgumentList $option -Wait -PassThru
            if ($tray.ExitCode) { exit 75 }
        }
        Machine Remove
        if (Get-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue) {
            Unregister-ScheduledTask -TaskName $task -Confirm:$false
        }
        Get-ChildItem -LiteralPath $state -File -ErrorAction SilentlyContinue | Where-Object {
            $_.Name -in 'candidate.json','policy.json','result.json','last-error','policy.lock','check.lock' -or
            $_.Name -match '^InkFlow-[0-9.beta-]+-Windows11-x64-Setup\.exe$'
        } | Remove-Item -Force
    }
    'network' {
        $net=[Windows.Networking.Connectivity.NetworkInformation,Windows.Networking.Connectivity,ContentType=WindowsRuntime]
        $profile=$net::GetInternetConnectionProfile()
        if (!$profile -or $profile.GetConnectionCost().NetworkCostType -ne 'Unrestricted') {exit 75}
    }
    'notify' {
        $template=[Windows.UI.Notifications.ToastTemplateType,Windows.UI.Notifications,ContentType=WindowsRuntime]::ToastText01
        $manager=[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime]
        $doc=$manager::GetTemplateContent($template)
        $doc.GetElementsByTagName('text')[0].InnerText="InkFlow $Value available. Run InkFlow-CLI.exe updates install to preview."
        $manager::CreateToastNotifier('InkFlow').Show([Windows.UI.Notifications.ToastNotification]::new($doc))
    }
    'apply' {
        $r=Get-Content "$state\candidate.json" -Raw -Encoding UTF8|ConvertFrom-Json
        if ($r.asset.publisher) {
            $signature=Get-AuthenticodeSignature $Value
            if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $r.asset.publisher) {throw 'Signature mismatch'}
        } elseif ($r.channel -ne 'beta') {throw 'Unsigned stable installer'}
        $p=Start-Process $Value -Wait -PassThru
        exit $p.ExitCode
    }
    'auto' {
        if (Get-Process -Name @('InkFlow','InkFlow-Host','InkFlow-Panel') -ErrorAction SilentlyContinue) {exit 75}
        & "$root\InkFlow-CLI.exe" --preflight | Out-Null
        if ($LASTEXITCODE) { exit 75 }
        $svc=New-Object -ComObject Schedule.Service
        $svc.Connect()
        $apply=$svc.GetFolder('\').GetTask('InkFlow-Apply')
        $job=$apply.Run($null)
        for ($i=0;$i -lt 300;$i++) {
            Start-Sleep 1
            $job.Refresh()
            if ($job.State -notin 2,4) { exit $apply.LastTaskResult }
        }
        exit 75
    }
    default { throw 'Unknown action' }
}
