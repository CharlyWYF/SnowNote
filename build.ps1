$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$localRust = Join-Path $PSScriptRoot '.tools\rustup\toolchains\1.93.0-x86_64-pc-windows-msvc\bin'
if (Test-Path "$localRust\cargo.exe") {
    $env:CARGO_HOME = Join-Path $PSScriptRoot '.tools\cargo'
    $env:Path = "$localRust;$env:Path"
}
if (!(Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
    throw 'Install Rust stable (x86_64-pc-windows-msvc) first.'
}
$localTools = Join-Path $PSScriptRoot '.tools\msvc'
$vc = Get-ChildItem "$localTools\VC\Tools\MSVC" -Directory -ErrorAction SilentlyContinue |
    Sort-Object Name -Descending | Select-Object -First 1
$sdk = Join-Path $localTools 'Windows Kits\10'
$kit = Get-ChildItem "$sdk\Include" -Directory -ErrorAction SilentlyContinue |
    Sort-Object Name -Descending | Select-Object -First 1
if ($vc -and $kit) {
    $version = $kit.Name
    $vc = $vc.FullName
    $env:VCToolsInstallDir = "$vc\"
    $env:WindowsSdkDir = "$sdk\"
    $env:WindowsSDKVersion = "$version\"
    $env:Path = "$vc\bin\Hostx64\x64;$sdk\bin\$version\x64;$env:Path"
    $env:INCLUDE = "$vc\include;$sdk\Include\$version\ucrt;$sdk\Include\$version\shared;$sdk\Include\$version\um;$sdk\Include\$version\winrt"
    $env:LIB = "$vc\lib\x64;$sdk\Lib\$version\ucrt\x64;$sdk\Lib\$version\um\x64"
    $env:GPUI_FXC_PATH = "$sdk\bin\$version\x64\fxc.exe"
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = "$vc\bin\Hostx64\x64\link.exe"
}
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (!$env:VCToolsInstallDir -and (Test-Path $vswhere)) {
    $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($vs) {
        Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
        Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
    }
}
if (!(Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    throw 'Install Visual Studio Build Tools with Desktop development with C++ and Windows SDK, then rerun build.ps1.'
}
cargo build --release --locked
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Write-Host "Built $PSScriptRoot\target\release\SnowNote.exe"
