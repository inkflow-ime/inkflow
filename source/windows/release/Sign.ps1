# Use a Windows certificate store key (including provider-backed keys).
# No PFX, passphrase or private key is copied into the workspace.
[CmdletBinding()]
param(
    [string]$Path,
    [switch]$VerifyOnly,
    [switch]$Uninstaller,
    [string]$Thumbprint = $env:INKFLOW_SIGN_THUMBPRINT,
    [string]$TimestampUrl = $env:INKFLOW_TIMESTAMP_URL
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Authenticode signing requires a Windows build machine.' }
if ($Thumbprint -notmatch '^[0-9A-Fa-f]{40}$') { throw 'Specify a code-signing certificate thumbprint.' }
$tool = (Get-Command signtool.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (!$tool) {
    $sdk = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots').KitsRoot10
    $tool = (Get-ChildItem "$sdk\bin\10.*\x64\signtool.exe" | Sort-Object FullName -Descending | Select-Object -First 1).FullName
}
if (!$tool) { throw 'Install the Windows SDK signing tools.' }
if (!$VerifyOnly) {
    $uri = $TimestampUrl -as [Uri]
    if (!$uri -or !$uri.IsAbsoluteUri -or $uri.Scheme -notin @('https','http') -or $uri.UserInfo) {
        throw 'Specify a public RFC 3161 timestamp server URL.'
    }
    $cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
        Where-Object { $_.Thumbprint -eq $Thumbprint -and $_.HasPrivateKey }
    $now = Get-Date
    if (!$cert -or $cert.NotBefore -gt $now -or $cert.NotAfter -le $now) {
        throw 'No current code-signing certificate with this private key in CurrentUser\My.'
    }
    if (!$Path) { return } # preflight, before building
}
$file = (Get-Item -LiteralPath $Path).FullName
if ($Uninstaller) {
    # NSIS can supply an extensionless temporary file. Windows SIP selects
    # the Authenticode handler by extension. Sign a disposable EXE copy.
    $work = Join-Path ([IO.Path]::GetTempPath()) ("inkflow-sign-" + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        $copy = Join-Path $work 'Uninstall.exe'
        Copy-Item -LiteralPath $file -Destination $copy
        & $PSCommandPath -Path $copy -Thumbprint $Thumbprint -TimestampUrl $TimestampUrl
        Copy-Item -LiteralPath $copy -Destination $file -Force
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
    return
}
if ([IO.Path]::GetExtension($file) -notin @('.exe', '.dll', '.ps1')) { throw "Unexpected file type $file" }
if (!$VerifyOnly) {
    & $tool sign /s My /sha1 $Thumbprint /fd SHA256 /tr $TimestampUrl /td SHA256 $file
    if ($LASTEXITCODE -ne 0) { throw "Signing or timestamping failed for $file" }
}
& $tool verify /pa /all /tw $file
if ($LASTEXITCODE -ne 0) { throw "Authenticode verification failed for $file" }
$signature = Get-AuthenticodeSignature -LiteralPath $file
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $Thumbprint -or
    !$signature.TimeStamperCertificate) {
    throw "Unexpected publisher, trust status or missing timestamp for $file"
}
