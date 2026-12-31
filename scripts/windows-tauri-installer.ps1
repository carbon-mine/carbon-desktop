# Run only on a disposable GitHub-hosted Windows x64 runner.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:CARBON_CI_RUNNER -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or $env:RUNNER_ARCH -ne 'X64') {
    throw 'Packaging rehearsal requires an ephemeral GitHub-hosted Windows x64 runner.'
}

$bundle = "target/$env:CARGO_BUILD_TARGET/debug/bundle/nsis"
$base = @(Get-ChildItem "$bundle/*_0.0.0_x64-setup.exe")
if ($base.Count -ne 1) { throw 'Expected a single baseline installer' }
$install = Join-Path $env:LOCALAPPDATA 'Carbon Desktop'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Carbon Desktop'
$exe = Join-Path $install 'carbon-desktop.exe'
$link = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'Carbon Desktop.lnk'
$library = Join-Path $env:LOCALAPPDATA 'dev.carbonmine.desktop\library-v1'
$marker = Join-Path $library 'synthetic-preservation-marker.txt'
foreach ($path in $install, $key, $link, $library) {
    if (Test-Path -LiteralPath $path) { throw 'Expected a clean installer fixture' }
}

function Invoke-InstallerStep([string]$File, [string[]]$Options) {
    $process = Start-Process -FilePath $File -ArgumentList $Options -WindowStyle Hidden -PassThru
    if (!$process.WaitForExit(120000) -or $process.ExitCode -ne 0) { throw 'NSIS step failed or timed out' }
}

function Assert-Installation([string]$Version) {
    if ((Get-ItemProperty -LiteralPath $key).DisplayVersion -ne $Version) { throw 'Unexpected installed version' }
    if (!(Test-Path -LiteralPath $link)) { throw 'Desktop shortcut was not created' }
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
    if ($shortcut.TargetPath -ne $exe) { throw 'Shortcut points to a different executable' }
    if ((Get-FileHash $exe).Hash -ne $expectedHash) { throw 'Installed launcher differs from the verified payload' }
    powershell -NoProfile -File "$PSScriptRoot/windows-tauri-review.ps1" -Executable $exe -Journey Fresh
    if ($LASTEXITCODE) { throw 'Installed disposable launcher journey failed' }
}

# Repackage the same debug binary with a synthetic higher installer version.
# This checks NSIS lifecycle behavior, not compatibility across product releases.
$expectedHash = (Get-FileHash "$env:RUNNER_TEMP/tauri-payload/carbon-desktop.exe").Hash
$baseline = Join-Path $env:RUNNER_TEMP 'baseline-setup.exe'
Copy-Item -LiteralPath $base[0].FullName -Destination $baseline
$config = Join-Path $env:RUNNER_TEMP 'installer-version.json'
'{"version":"0.0.1"}' | Set-Content $config -Encoding ascii
bun run tauri bundle --debug --target $env:CARGO_BUILD_TARGET --bundles nsis --config $config
if ($LASTEXITCODE) { throw 'Could not package upgrade fixture' }
$upgrade = @(Get-ChildItem "$bundle/*_0.0.1_x64-setup.exe")
if ($upgrade.Count -ne 1) { throw 'Expected a single upgrade installer' }
Invoke-InstallerStep $baseline @('/S')
Assert-Installation '0.0.0'
$null = New-Item -ItemType Directory -Path $library
Set-Content $marker 'disposable-library' -Encoding ascii
$preserved = (Get-FileHash $marker).Hash
Invoke-InstallerStep $upgrade[0].FullName @('/S','/UPDATE')
Assert-Installation '0.0.1'
if ((Get-FileHash $marker).Hash -ne $preserved) { throw 'Upgrade changed library data' }
Invoke-InstallerStep (Join-Path $install 'uninstall.exe') @('/S')
$until = [DateTime]::UtcNow.AddSeconds(60)
while ((Test-Path $exe) -or (Test-Path $key) -or (Test-Path $link)) {
    if ([DateTime]::UtcNow -gt $until) { throw 'Uninstall left launcher registration or files behind' }
    Start-Sleep -Milliseconds 500
}
if ((Get-FileHash $marker).Hash -ne $preserved) { throw 'Uninstall changed library data' }
Write-Output 'Silent install, shortcut, synthetic upgrade, uninstall and marker preservation passed.'
