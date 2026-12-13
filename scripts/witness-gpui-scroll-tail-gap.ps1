# SPDX-License-Identifier: MPL-2.0
#
# Isolated synthetic witness for the responsiveness all-gaps collection.
#
# The scenario appends one scroll marker before the burst snapshot and one
# after it, while the harness is waiting on UIA. The baseline harness clears
# the late marker without recording it (negative); the fixed harness records
# every marker Clear-Markers consumed (positive). UIA, the app process, the
# wheel input and the clock are stubbed, so the witness needs no desktop
# session and touches no repository file.

param(
    [string]$ScriptPath = (Join-Path $PSScriptRoot 'check-gpui-responsiveness.ps1'),
    [string]$BaselineScriptPath
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

class GpuiResponsivenessWindows {
    static [string]$StdoutPath
    static [void] Wheel([System.IntPtr]$Window, [int]$X, [int]$Y, [int]$Delta) {
        # Two burst markers are readable before the burst snapshot.
        [System.IO.File]::AppendAllText([GpuiResponsivenessWindows]::StdoutPath, "CARBON_INTERACTION scroll 12.5`nCARBON_INTERACTION scroll 17`n")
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
$cases = @([pscustomobject]@{ Name = 'positive'; Path = $ScriptPath; Expected = @(12.5, 17.0, 25.0) })
if ($BaselineScriptPath) {
    $cases += [pscustomobject]@{ Name = 'negative'; Path = $BaselineScriptPath; Expected = @(12.5, 17.0) }
}

try {
    foreach ($case in $cases) {
        $stdoutPath = Join-Path $tempRoot ("app-stdout-{0}.txt" -f $case.Name)
        [IO.File]::WriteAllText($stdoutPath, '')
        [GpuiResponsivenessWindows]::StdoutPath = $stdoutPath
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
                'Invoke-ScrollSample'
            )) {
            . $block
        }

        function Get-IsolatedScrollStart($WindowRectangle) {
            return [pscustomobject]@{ Name = 'row-A'; Bounds = [pscustomobject]@{ Left = 0.0; Top = 100.0; Width = 400.0; Height = 40.0 } }
        }
        function Find-FirstVisibleRow($Root, $WindowRectangle) {
            $script:findCalls++
            if ($script:findCalls -eq 1) {
                return [pscustomobject]@{ Current = [pscustomobject]@{ Name = 'row-A'; BoundingRectangle = [pscustomobject]@{ Left = 0.0; Top = 100.0; Width = 400.0; Height = 40.0 } } }
            }
            # A frame changed during the post-wheel UIA wait: already emitted
            # when the harness snapshots the burst, parsed only by the clear.
            [IO.File]::AppendAllText($script:stdoutPath, "CARBON_INTERACTION scroll 25.0`n")
            return [pscustomobject]@{ Current = [pscustomobject]@{ Name = 'row-B'; BoundingRectangle = [pscustomobject]@{ Left = 0.0; Top = 60.0; Width = 400.0; Height = 40.0 } } }
        }

        Invoke-ScrollSample 1 1 ([IntPtr]::Zero)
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
    }
} finally {
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures -gt 0) { exit 1 }
exit 0
