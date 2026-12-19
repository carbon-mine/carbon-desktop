# SPDX-License-Identifier: MPL-2.0
# Run in an x64 Visual Studio Developer PowerShell, with the Windows SDK and the locked crates cached.
#requires -Version 7.4
param(
    [Parameter(Mandatory)][string]$Scratch,
    [Parameter(Mandatory)][string]$GpuiSource,
    [string]$TargetDirectory
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Get-Command cl.exe, lib.exe, cargo, git, python, tar | Out-Null
if (!(Test-Path -LiteralPath (Join-Path $GpuiSource 'LICENSE-APACHE'))) {
    throw 'Expected the locally cached gpui-0.2.2 crate'
}
$root = git -C $PSScriptRoot rev-parse --show-toplevel
$run = New-Item -ItemType Directory -Path $Scratch
$source = New-Item -ItemType Directory -Path (Join-Path $run.FullName 'source')
$gpui = Join-Path $run.FullName 'gpui-0.2.2'
Copy-Item -LiteralPath $GpuiSource -Destination $gpui -Recurse
python (Join-Path $PSScriptRoot patch-gpui.py) $gpui
$archive = Join-Path $run.FullName 'source.tar'
git -C $root archive -o $archive HEAD
tar -xf $archive -C $source.FullName
Copy-Item -LiteralPath (Join-Path $PSScriptRoot window.rs) -Destination (Join-Path $source.FullName 'crates/gpui-launcher/examples/scenery_device_surface.rs')
$object = Join-Path $run.FullName 'surface.obj'
$library = Join-Path $run.FullName 'carbon_surface.lib'
cl.exe /nologo /std:c++17 /EHsc /O2 /MD /DNOMINMAX /c (Join-Path $PSScriptRoot surface.cpp) "/Fo$object"
lib.exe /nologo "/out:$library" $object
$config = Join-Path $run.FullName 'patch.toml'
# Single-quoted TOML paths treat backslashes literally. Cargo handles spaces in the named path.
if ($gpui.Contains("'")) { throw "Choose a scratch path without an apostrophe" }
Set-Content $config "[patch.crates-io]
gpui = { path = '$gpui' }"
$target = if ($TargetDirectory) {
    [IO.Path]::GetFullPath($TargetDirectory)
} else {
    Join-Path $run.FullName target
}
Push-Location $source.FullName
try {
    # Only the scratch lockfile gains a path entry for GPUI. The repo remains unchanged.
    cargo metadata --offline --config $config --format-version 1 | Out-Null
    cargo rustc --locked --offline --config $config --target-dir $target -p carbon-desktop-gpui --example scenery_device_surface -j 3 -- -L "native=$($run.FullName)" -l static=carbon_surface -l mfplat -l mfreadwrite -l mfuuid -l ole32 -l d3d11 -l dxgi
} finally {
    Pop-Location
}
$executable = Join-Path $run.FullName 'surface-study.exe'
Copy-Item -LiteralPath (Join-Path $target 'debug/examples/scenery_device_surface.exe') -Destination $executable
Get-FileHash $executable
