[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [ValidatePattern('^[0-9A-Fa-f]{40}$')][string]$Thumbprint
)
# Run as the ordinary desktop user on a Windows 11 x64 test machine after
# installing the signed candidate. No automatic system key injection.
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    throw 'Use Windows x64 PowerShell.'
}
$os = Get-CimInstance Win32_OperatingSystem
if ($os.ProductType -ne 1 -or [int]$os.BuildNumber -lt 22000) { throw 'Windows 11 client required.' }
$root = (Resolve-Path -LiteralPath $Directory).ProviderPath
$dest = Join-Path $env:ProgramFiles 'InkFlow'
$extra = @()
if ($Thumbprint) { $extra = @('--publisher',$Thumbprint) }
& python -B "$PSScriptRoot/verify.py" $root @extra --installed $dest
if ($LASTEXITCODE -ne 0) { throw 'Package or signature verification failed.' }
$v = (python -B "$PSScriptRoot/version.py" | ConvertFrom-Json).version
$m = Get-Content -LiteralPath "$root/InkFlow-$v-Windows11-x64-manifest.json" -Raw -Encoding UTF8 | ConvertFrom-Json
$reg = Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\InkFlow'
if ($reg.DisplayVersion -ne $m.version -or $reg.InstallLocation -ne $dest) { throw 'Wrong installed version.' }
$clsid = 'HKLM:\SOFTWARE\Classes\CLSID\{C7A8AEF9-02D6-48DC-B361-3E5467784F14}\InprocServer32'
if ((Get-Item -LiteralPath $clsid).GetValue('') -ne "$dest\InkFlow-TIP.dll") { throw 'Wrong COM server path.' }
$wow = $clsid.Replace('\Classes\CLSID\', '\Classes\WOW6432Node\CLSID\')
if ((Get-Item -LiteralPath $wow).GetValue('') -ne "$dest\x86\InkFlow-TIP.dll") { throw 'Wrong x86 COM server path.' }
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
foreach ($name in @('InkFlow', 'InkFlow-Host', 'InkFlow-Panel')) {
    $running = @(Get-Process -Name $name -ErrorAction SilentlyContinue |
        Where-Object { $_.SessionId -eq $session -and $_.Path -eq "$dest\$name.exe" })
    if ($running.Count -ne 1) { throw "Expected one $name process in this desktop session." }
}
$manual = [ordered]@{
    Wow64 = '在 32 位和 64 位编辑器之间切换，确认只有一个输入法，选词、语言栏与插件均正常'
    Integration = '检查应用自绘候选、高亮确认、取消、窗口规则、长按松开及失焦取消'
    Edge = '在 Edge 检查普通输入框和富文本编辑器，确认密码和只读框无候选'
    Chrome = '在 Chrome 重复网页测试，检查滚动时的候选位置'
    Word = '在 Word x64 中测试选区替换、粘贴和切换文档，确认无误删或误提交'
    Dpi = '在不同缩放比例的屏幕间移动编辑器，检查候选定位、鼠标命中和不抢焦点'
    Tray = '确认托盘中英文、无痕提示及重启输入服务后的实际上屏'
    Login = '确认已分别测试开启和关闭登录启动后的重新登录行为'
}
foreach ($item in $manual.GetEnumerator()) {
    if ((Read-Host "$($item.Value)。通过请输入 PASS") -cne 'PASS') { throw "Not confirmed: $($item.Key)" }
}
$report = [ordered]@{
    utc = [DateTime]::UtcNow.ToString('o')
    windows_build = $os.BuildNumber
    version = $m.version
    publisher = $Thumbprint
    artifacts = $m.sha256
    manually_confirmed = @($manual.Keys)
}
$filename = "acceptance-$([guid]::NewGuid()).json"
$report | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $root $filename) -Encoding UTF8
Write-Host "Recorded $filename. Check uninstall and rollback separately."
