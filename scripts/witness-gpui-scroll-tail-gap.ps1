# SPDX-License-Identifier: MPL-2.0
#
# Isolated synthetic witness for the responsiveness all-gaps collection.
#
# The scenario appends scroll markers before each burst snapshot and one after
# it, while the harness is waiting on UIA. The baseline harness clears the late
# marker without recording it (negative); the fixed harness records every
# marker Clear-Markers consumed (positive). A two-burst case checks that a
# clear between bursts neither merges them nor duplicates a tail, and
# reconciles the exact all-gaps multiset with the nearest-rank median and p95.
# UIA, the app process, the wheel input and the clock are stubbed, so the
# witness needs no desktop session and touches no repository file.

param(
    [string]$ScriptPath = (Join-Path $PSScriptRoot 'check-gpui-responsiveness.ps1'),
    [string]$BaselineScriptPath
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

class GpuiResponsivenessWindows {
    static [string]$StdoutPath
    static [int]$BurstIndex
    static [void] Wheel([System.IntPtr]$Window, [int]$X, [int]$Y, [int]$Delta) {
        # Two burst markers are readable before each burst snapshot.
        if ([GpuiResponsivenessWindows]::BurstIndex -eq 2) {
            [System.IO.File]::AppendAllText([GpuiResponsivenessWindows]::StdoutPath, "CARBON_INTERACTION scroll 33`nCARBON_INTERACTION scroll 41`n")
        } else {
            [System.IO.File]::AppendAllText([GpuiResponsivenessWindows]::StdoutPath, "CARBON_INTERACTION scroll 12.5`nCARBON_INTERACTION scroll 17`n")
        }
    }
}

function Get-ScriptFunctions([string]$Path, [string[]]$Names) {
    $tokens = $null
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$tokens, [ref]$errors)
    if ($errors.Count -gt 0) {
        throw ("Cannot parse {0}: {1}" -f $Path, (($errors | ForEach-Object { $_.Message }) -join '; '))
    }
    $blocks = @()
    foreach ($name in $Names) {
        $definition = $ast.FindAll({
                param($node)
                $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name
            }, $true) | Select-Object -First 1
        if (!$definition) { throw ("Function {0} was not found in {1}." -f $name, $Path) }
        $blocks += [scriptblock]::Create($definition.Extent.Text)
    }
    return $blocks
}

$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ("gpui-tail-gap-witness-{0}" -f [Guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($tempRoot) > $null
$failures = 0
$cases = @(
    [pscustomobject]@{ Name = 'positive'; Path = $ScriptPath; Bursts = 1; Expected = @(12.5, 17.0, 25.0); Median = $null; P95 = $null },
    [pscustomobject]@{ Name = 'two-burst'; Path = $ScriptPath; Bursts = 2; Expected = @(12.5, 17.0, 25.0, 33.0, 41.0, 55.0); Median = 25.0; P95 = 55.0 }
)
if ($BaselineScriptPath) {
    $cases += [pscustomobject]@{ Name = 'negative'; Path = $BaselineScriptPath; Bursts = 1; Expected = @(12.5, 17.0); Median = $null; P95 = $null }
}

try {
    foreach ($case in $cases) {
        $stdoutPath = Join-Path $tempRoot ("app-stdout-{0}.txt" -f $case.Name)
        [IO.File]::WriteAllText($stdoutPath, '')
        [GpuiResponsivenessWindows]::StdoutPath = $stdoutPath
        [GpuiResponsivenessWindows]::BurstIndex = 1
        $script:stdoutPath = $stdoutPath
        $script:stderrPath = Join-Path $tempRoot 'app-stderr.txt'
        $script:markers = [Collections.ArrayList]::new()
        $script:scrollGaps = [Collections.ArrayList]::new()
        $script:rows = [Collections.ArrayList]::new()
        $script:parsedMarkers = 0
        $script:markerRegex = [regex]'(?m)^CARBON_INTERACTION\s+(?<phase>[a-z-]+)\s+(?<milliseconds>[0-9]+(?:\.[0-9]+)?)\s*$'
        $script:runWatch = [Diagnostics.Stopwatch]::StartNew()
        $script:process = $null
        $script:findCalls = 0
        $script:burstIndex = 1
        $invariant = [Globalization.CultureInfo]::InvariantCulture
        $windowRectangle = [pscustomobject]@{ Left = 0.0; Top = 0.0; Width = 800.0; Height = 600.0; Right = 800.0; Bottom = 600.0 }
        $script:main = [pscustomobject]@{ Current = [pscustomobject]@{ BoundingRectangle = $windowRectangle } }

        foreach ($block in Get-ScriptFunctions $case.Path @(
                'Read-Markers',
                'Clear-Markers',
                'Wait-Marker',
                'Wait-Value',
                'Add-Sample',
                'Format-Milliseconds',
                'Get-Percentile',
                'Invoke-ScrollSample'
            )) {
            . $block
        }

        function Get-IsolatedScrollStart($WindowRectangle) {
            return [pscustomobject]@{ Name = 'row-A'; Bounds = [pscustomobject]@{ Left = 0.0; Top = 100.0; Width = 400.0; Height = 40.0 } }
        }
        function Find-FirstVisibleRow($Root, $WindowRectangle) {
            $script:findCalls++
            if ($script:findCalls % 2 -eq 1) {
                return [pscustomobject]@{ Current = [pscustomobject]@{ Name = 'row-A'; BoundingRectangle = [pscustomobject]@{ Left = 0.0; Top = 100.0; Width = 400.0; Height = 40.0 } } }
            }
            # A frame changed during the post-wheel UIA wait: already emitted
            # when the harness snapshots the burst, parsed only by the clear.
            # The tail differs per burst so a duplicated or dropped tail
            # changes the exact multiset.
            $tail = if ($script:burstIndex -eq 2) { "CARBON_INTERACTION scroll 55.0`n" } else { "CARBON_INTERACTION scroll 25.0`n" }
            [IO.File]::AppendAllText($script:stdoutPath, $tail)
            return [pscustomobject]@{ Current = [pscustomobject]@{ Name = 'row-B'; BoundingRectangle = [pscustomobject]@{ Left = 0.0; Top = 60.0; Width = 400.0; Height = 40.0 } } }
        }

        for ($burst = 1; $burst -le $case.Bursts; $burst++) {
            $script:burstIndex = $burst
            [GpuiResponsivenessWindows]::BurstIndex = $burst
            Invoke-ScrollSample $burst 1 ([IntPtr]::Zero)
        }
        $actual = @($script:scrollGaps | ForEach-Object { [double]$_ })
        $expected = @($case.Expected | ForEach-Object { [double]$_ })
        $matched = $actual.Count -eq $expected.Count
        if ($matched) {
            for ($i = 0; $i -lt $expected.Count; $i++) {
                if ($actual[$i] -ne $expected[$i]) { $matched = $false }
            }
        }
        if (!$matched) { $failures++ }
        $verdict = if ($matched) { 'PASS' } else { 'FAIL' }
        Write-Output ('{0}: expected all-gaps [{1}] observed [{2}] -> {3}' -f $case.Name, ($expected -join ', '), ($actual -join ', '), $verdict)
        if ($null -ne $case.Median) {
            $median = Get-Percentile $actual 0.5
            $p95 = Get-Percentile $actual 0.95
            $percentilesMatched = ($median -eq [double]$case.Median) -and ($p95 -eq [double]$case.P95)
            if (!$percentilesMatched) { $failures++ }
            $percentileVerdict = if ($percentilesMatched) { 'PASS' } else { 'FAIL' }
            Write-Output ('{0} percentiles: expected median {1} p95 {2} observed median {3} p95 {4} (n={5}) -> {6}' -f $case.Name, (Format-Milliseconds $case.Median), (Format-Milliseconds $case.P95), (Format-Milliseconds $median), (Format-Milliseconds $p95), $actual.Count, $percentileVerdict)
        }
    }
} finally {
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures -gt 0) { exit 1 }
exit 0
