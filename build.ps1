# Windows 11 x64. This entry point never installs or registers an input method.
[CmdletBinding()]
param(
    [switch]$Voice,
    [switch]$Sign,
    [string]$Thumbprint = $env:INKFLOW_SIGN_THUMBPRINT,
    [string]$TimestampUrl = $env:INKFLOW_TIMESTAMP_URL
)
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'source/windows/build.ps1') @PSBoundParameters
