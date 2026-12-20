# SPDX-License-Identifier: MPL-2.0
# Native Windows research fixture. Use a new directory and a same-scene test package.
#requires -Version 7.2
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$Package,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [switch]$PosterOnly
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
if (-not ('HomeStudyWindow' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class HomeStudyWindow {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    public struct Rect { public int left, top, right, bottom; }
}
"@
}
$exePath = (Resolve-Path -LiteralPath $Executable).Path
$packagePath = (Resolve-Path -LiteralPath $Package).Path
$run = New-Item -ItemType Directory -Path $OutputDirectory
$local = New-Item -ItemType Directory -Path (Join-Path $run.FullName local)
$fixture = Join-Path $run.FullName data
$ready = Join-Path $run.FullName ready.txt

function Start-Fixture([string[]]$ExtraArguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($exePath)
    $info.UseShellExecute = $false
    $info.Environment['LOCALAPPDATA'] = $local.FullName
    $info.RedirectStandardError = $true
    foreach ($arg in (@('--fixture-root', $fixture, '--seed-fixtures', 'large') + $ExtraArguments)) {
        $info.ArgumentList.Add($arg)
    }
    [Diagnostics.Process]::Start($info)
}

function Find-Control([string]$Name) {
    $match = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::NameProperty, $Name)
    $ui.FindFirst([Windows.Automation.TreeScope]::Descendants, $match)
}

function Invoke-Control([string]$Name) {
    $control = Find-Control $Name
    if (!$control) { throw "Missing control '$Name'" }
    $pattern = $null
    if ($control.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
        $pattern.Invoke()
    } elseif ($control.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) {
        $pattern.Select()
    } else {
        throw "Unsupported activation for '$Name'"
    }
}

function Get-NumberedRows {
    $match = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::ListItem)
    $ui.FindAll([Windows.Automation.TreeScope]::Descendants, $match) |
        Where-Object { $_.Current.Name -match ' (0[0-9][0-9]|100)(\b|$)' }
}

function Measure-State([string]$State, [scriptblock]$Action) {
    $proc.Refresh()
    $lastCpu = $proc.TotalProcessorTime.TotalSeconds
    $lastTime = 0.0
    $clock = [Diagnostics.Stopwatch]::StartNew()
    foreach ($index in 0..7) {
        if ($Action) { & $Action $index }
        Start-Sleep -Milliseconds 950
        $proc.Refresh()
        if ($proc.HasExited) { throw "Fixture exited during '$State'" }
        $time = $clock.Elapsed.TotalSeconds
        $cpu = $proc.TotalProcessorTime.TotalSeconds
        [pscustomobject]@{
            state = $State
            sample = $index
            seconds = $time - $lastTime
            cores = ($cpu - $lastCpu) / ($time - $lastTime)
            privateMiB = $proc.PrivateMemorySize64 / 1MB
            workingMiB = $proc.WorkingSet64 / 1MB
            minimized = [HomeStudyWindow]::IsIconic($hwnd)
        } | Export-Csv (Join-Path $run.FullName samples.csv) -Append
        $lastTime = $time
        $lastCpu = $cpu
    }
}

$seed = Start-Fixture @('--seed-only')
$seedError = $seed.StandardError.ReadToEnd()
$seed.WaitForExit()
if ($seed.ExitCode -ne 0) { throw "Could not seed synthetic instances. $seedError" }
Set-Content (Join-Path $fixture personal/library-mode.json) '{"version":1,"mode":"instances"}'
Set-Content (Join-Path $fixture shell-appearance.json) '"dark"'
if ($PosterOnly) {
    Set-Content (Join-Path $fixture home-scenery.json) '{"last":"tuscany-villas","paused":true,"personal_worlds":false}'
}

$proc = Start-Fixture @('--ready-file', $ready, '--scenery-package', $packagePath)
$errorLog = $proc.StandardError.ReadToEndAsync()
try {
    $deadline = (Get-Date).AddSeconds(35)
    do {
        Start-Sleep -Milliseconds 250
        $proc.Refresh()
        $hwnd = $proc.MainWindowHandle
    } until (($hwnd -ne [IntPtr]::Zero -and (Test-Path $ready)) -or $proc.HasExited -or (Get-Date) -gt $deadline)
    if ($hwnd -eq [IntPtr]::Zero -or !(Test-Path $ready)) { throw 'No ready fixture window' }
    $ui = [Windows.Automation.AutomationElement]::FromHandle($hwnd)
    $rect = [HomeStudyWindow+Rect]::new()
    if (![HomeStudyWindow]::GetClientRect($hwnd, [ref]$rect)) { throw 'Client rectangle unavailable' }
    [pscustomobject]@{
        width = $rect.right
        height = $rect.bottom
        dpi = [HomeStudyWindow]::GetDpiForWindow($hwnd)
        ready = (Get-Content $ready -Raw).Trim()
    } | ConvertTo-Json | Set-Content (Join-Path $run.FullName env.json)

    Start-Sleep -Seconds 3
    $rows = @(Get-NumberedRows)
    if ($rows.Count -lt 90) { throw "Only $($rows.Count) numbered instance rows" }
    if (!$PosterOnly) {
        Measure-State 'Fresh library'
        $endpoints = @($rows[1], $rows[-2])
        Measure-State 'Scroll into view' {
            param($Index)
            $row = $endpoints[$Index % 2]
            $row.GetCurrentPattern([Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
            Start-Sleep -Milliseconds 100
            if ($row.Current.BoundingRectangle.IsEmpty) { throw 'No geometry after scroll' }
        }
    }

    Invoke-Control 'Home'
    Start-Sleep -Seconds 4
    if ($PosterOnly) {
        if (!(Find-Control 'Resume')) { throw 'Expected a paused first Home visit' }
        Measure-State 'Cold poster'
    } else {
        if (!(Find-Control 'Pause')) { throw 'Expected playing Home' }
        Measure-State 'Playing'
        Invoke-Control 'Pause'
        Start-Sleep -Seconds 3
        if (!(Find-Control 'Resume')) { throw 'Pause unconfirmed' }
        Measure-State 'Paused'
        Invoke-Control 'Resume'
        Start-Sleep -Seconds 3
        [void][HomeStudyWindow]::ShowWindowAsync($hwnd, 6)
        Start-Sleep -Seconds 3
        if (![HomeStudyWindow]::IsIconic($hwnd)) { throw 'Minimize unconfirmed' }
        Measure-State 'Minimized'
        [void][HomeStudyWindow]::ShowWindowAsync($hwnd, 9)
        Start-Sleep -Seconds 3
        Invoke-Control 'Library'
        Start-Sleep -Seconds 3
        if (@(Get-NumberedRows).Count -lt 90) { throw 'Library did not return' }
        Measure-State 'Returned library'
    }
} finally {
    if (!$proc.HasExited) {
        [void]$proc.CloseMainWindow()
        if (!$proc.WaitForExit(3500)) {
            $proc.Kill()
            $proc.WaitForExit()
        }
    }
    $errorLog.Result | Set-Content (Join-Path $run.FullName stderr.log)
}
if ($errorLog.Result -notmatch 'Packaged scenery: 10 views' -or $errorLog.Result -match '(?m)^Packaged scenery [^:]|timed out|using bundled playback') {
    throw 'Inspect stderr.log before attributing this run to packaged playback'
}
