[CmdletBinding()]
param(
    [switch]$Voice,
    [switch]$Sign,
    [string]$Thumbprint = $env:INKFLOW_SIGN_THUMBPRINT,
    [string]$TimestampUrl = $env:INKFLOW_TIMESTAMP_URL
)
$ErrorActionPreference = 'Stop'
if ($Voice -and $Sign) { throw "Voice packaging produces a separate unsigned preview." }
if ($env:OS -ne 'Windows_NT' -or [IntPtr]::Size -ne 8) {
    throw 'Run build.ps1 in 64-bit PowerShell on Windows.'
}

if (!$Sign -and ($PSBoundParameters.ContainsKey('Thumbprint') -or $PSBoundParameters.ContainsKey('TimestampUrl'))) {
    throw 'Specify -Sign when supplying signing parameters.'
}
if ($Sign) {
    & "$PSScriptRoot/release/Sign.ps1" -Thumbprint $Thumbprint -TimestampUrl $TimestampUrl
}

function Invoke-InkFlowBuild {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed ($LASTEXITCODE)" }
}

Push-Location (Join-Path $PSScriptRoot '../..')
$oldTargetFlags = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
try {
    $rust = '+' + (Get-Content -Raw -LiteralPath 'source/pins.json' | ConvertFrom-Json).rust
    $target = 'x86_64-pc-windows-msvc'
    # Match the native targets and avoid requiring a separate VC runtime install.
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-Ctarget-feature=+crt-static'
    $work = Join-Path $PWD 'build/windows/msvc'
    if ($Voice) {
        Invoke-InkFlowBuild 'python' @('-B','source/prepare.py')
        Invoke-InkFlowBuild 'python' @('-B','-c',"import sys;sys.path.insert(0,'source');import engine;engine.prepare_voice('windows')")
        Invoke-InkFlowBuild 'cargo' @($rust,'build','--locked','--release','--manifest-path','source/Cargo.toml','--target',$target,'--target-dir',"$work/shared",'-p','inkflow-voice')
        Invoke-InkFlowBuild 'python' @('-B','source/voice_package.py','windows',"$work/shared/$target/release")
        return
    }
    foreach ($arch in @('x64', 'Win32')) {
        $native = "$work/native-$arch"
        Invoke-InkFlowBuild 'cmake' @('-S', 'source/windows', '-B', $native, '-A', $arch)
        Invoke-InkFlowBuild 'cmake' @('--build', $native, '--config', 'Release', '--parallel')
        Invoke-InkFlowBuild 'cmake' @('--install', $native, '--config', 'Release', '--prefix', "$work/bin")
    }
    $manifest = 'source/windows/Cargo.toml'
    # Separate lockfiles can select different dependency graphs for the same
    # inkflow-core rlib. Never let the two workspaces share Cargo outputs.
    $cargoArgs = @('--manifest-path', $manifest, '--target', $target, '--locked', '--target-dir', "$work/platform")
    Invoke-InkFlowBuild 'python' @('-B', 'source/prepare.py')
    Invoke-InkFlowBuild 'python' @('-B', 'source/engine.py')
    if ($env:GITHUB_ACTIONS -eq 'true') {
        # The notices step reads offline Cargo metadata for both complete
        # workspaces, including packages outside the selected binaries.
        foreach ($file in @($manifest, 'source/Cargo.toml')) {
            Invoke-InkFlowBuild 'cargo' @($rust, 'fetch', '--locked', '--target', $target, '--manifest-path', $file)
        }
    }
    $tools = Get-Content -Raw -LiteralPath 'source/windows/artifacts.json' | ConvertFrom-Json
    $bins = foreach ($tool in $tools.platform) { '--bin'; "InkFlow-$tool" }
    Invoke-InkFlowBuild 'cargo' (@($rust, 'build', '--release', '--features', 'panel') + $cargoArgs + $bins)
    $shared = @('--manifest-path', 'source/Cargo.toml', '--target', $target, '--locked', '--target-dir', "$work/shared")
    foreach ($group in @('desktop', 'shared')) {
        $bins = foreach ($tool in $tools.$group) { '--bin'; "inkflow-$($tool.ToLowerInvariant())" }
        $packages = @('-p','inkflow-core','-p','inkflow-plugins')
        if ($group -eq 'desktop') { $packages = @('-p', 'inkflow-desktop') }
        Invoke-InkFlowBuild 'cargo' (@($rust, 'build', '--release') + $shared + $packages + $bins)
    }
    foreach ($tool in $tools.platform) {
        Copy-Item -LiteralPath "$work/platform/$target/release/InkFlow-$tool.exe" -Destination "$work/bin" -Force
    }
    foreach ($tool in ($tools.desktop + $tools.shared)) {
        $name = $tool.ToLowerInvariant()
        Copy-Item -LiteralPath "$work/shared/$target/release/inkflow-$name.exe" -Destination "$work/bin/InkFlow-$tool.exe" -Force
    }
    $pack = @('-B', 'source/windows/package.py', "$work/bin", $target)
    if ($Sign) {
        $pack += '--sign'
        $oldThumb = $env:INKFLOW_SIGN_THUMBPRINT
        $oldUrl = $env:INKFLOW_TIMESTAMP_URL
        try {
            $env:INKFLOW_SIGN_THUMBPRINT = $Thumbprint
            $env:INKFLOW_TIMESTAMP_URL = $TimestampUrl
            Invoke-InkFlowBuild 'python' $pack
        } finally {
            $env:INKFLOW_SIGN_THUMBPRINT = $oldThumb
            $env:INKFLOW_TIMESTAMP_URL = $oldUrl
        }
    } else {
        Invoke-InkFlowBuild 'python' $pack
    }
} finally {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $oldTargetFlags
    Pop-Location
}
