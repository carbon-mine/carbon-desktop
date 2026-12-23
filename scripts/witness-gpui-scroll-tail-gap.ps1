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
# The CDESK-63 section-11 regressions additionally pin the cadence replay:
# scroll-cadence rows stay partitioned out of the official sample path, the
# AB/BA order balance is 9/9, a replay burst never touches the official
# scroll-gap clock or budget table, the pair classification and status
# precedence match the design, and the machine receipt line keeps its exact
# published schema with no raw names. UIA, the app process, the wheel input
# and the clock are stubbed, so the witness needs no desktop session and
# touches no repository file.

param(
    [string]$ScriptPath = (Join-Path $PSScriptRoot 'check-gpui-responsiveness.ps1'),
    [string]$BaselineScriptPath,
    [string]$WorkflowPath = (Join-Path (Join-Path (Split-Path -Parent $PSScriptRoot) '.github') (Join-Path 'workflows' 'readme-screenshots.yml'))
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

function Get-WorkflowScriptFunctions([string]$Path, [string[]]$Names) {
    # Extracts the functions from the workflow step's pwsh run block: the
    # wrapper code lives only inside the YAML, never in a standalone file.
    $lines = [IO.File]::ReadAllLines($Path)
    $shellIndex = -1
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^\s+shell: pwsh\s*$') { $shellIndex = $i; break }
    }
    if ($shellIndex -lt 0 -or $shellIndex + 1 -ge $lines.Count -or $lines[$shellIndex + 1] -notmatch '^\s+run: \|') {
        throw ("Cannot locate the pwsh run block in {0}." -f $Path)
    }
    $body = @()
    for ($i = $shellIndex + 2; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^      - name: ') { break }
        if ($lines[$i].Length -ge 10) { $body += $lines[$i].Substring(10) } else { $body += '' }
    }
    $tokens = $null
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseInput(($body -join "`n"), [ref]$tokens, [ref]$errors)
    if ($errors.Count -gt 0) {
        throw ("Cannot parse the workflow pwsh block in {0}: {1}" -f $Path, (($errors | ForEach-Object { $_.Message }) -join '; '))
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

function Get-ScriptStatements([string]$Path, [string]$Pattern) {
    # Extracts top-level assignment statements (e.g. the harness cadence state
    # initialisation) as one scriptblock, without executing the script body.
    $tokens = $null
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$tokens, [ref]$errors)
    if ($errors.Count -gt 0) {
        throw ("Cannot parse {0}: {1}" -f $Path, (($errors | ForEach-Object { $_.Message }) -join '; '))
    }
    $texts = @()
    foreach ($statement in $ast.EndBlock.Statements) {
        if ($statement -isnot [System.Management.Automation.Language.AssignmentStatementAst]) { continue }
        if ($statement.Left -isnot [System.Management.Automation.Language.VariableExpressionAst]) { continue }
        # UserPath keeps a scope prefix for $script:name; compare unqualified.
        $name = $statement.Left.VariablePath.UserPath
        if ($name -match '^(?:script|global|local|private):(.+)$') { $name = $Matches[1] }
        if ($name -notmatch $Pattern) { continue }
        $texts += $statement.Extent.Text
    }
    if ($texts.Count -eq 0) {
        throw ("No statements matching {0} were found in {1}." -f $Pattern, $Path)
    }
    return [scriptblock]::Create(($texts -join "`n"))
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

    # --- CDESK-63 section-11 regressions (design v4 sections 6-11). ---
    # These checks exercise the diagnostic wrapper functions extracted from
    # the workflow's pwsh run block and the cadence replay functions extracted
    # from the harness, against synthetic rows and a synthetic summary. They
    # never run the app, never touch the official sample-path assertions
    # above and never read or write repository evidence.
    foreach ($block in Get-WorkflowScriptFunctions $WorkflowPath @(
            'Fail-Witness',
            'Read-CompletedSamples',
            'Read-BudgetTable',
            'Format-CadenceReplayStatistic',
            'Read-CadenceReplayRows',
            'Read-CadenceReplayReceipt',
            'Read-ScrollDiagnostics'
        )) {
        . $block
    }
    foreach ($block in Get-ScriptFunctions $ScriptPath @(
            'Format-CadenceNumber',
            'Format-CadenceStatistic',
            'Format-CadenceSummaryLine',
            'Get-CadenceMarkers',
            'Invoke-CadenceBurst',
            'Invoke-CadenceCondition',
            'Add-CadenceSlotResult',
            'Get-CadenceStatus'
        )) {
        . $block
    }
    $cadenceInitBlock = Get-ScriptStatements $ScriptPath '^cadence'
    . $cadenceInitBlock

    function Assert-Witness([string]$Name, [bool]$Condition, [string]$Detail) {
        $verdict = if ($Condition) { 'PASS' } else { 'FAIL' }
        if (!$Condition) { $script:failures++ }
        Write-Output ('{0}: {1}' -f $Name, $verdict)
        if (!$Condition -and $Detail) { Write-Output ('  {0}' -f $Detail) }
    }
    function Get-WitnessFailureReason([scriptblock]$Block) {
        try {
            & $Block | Out-Null
            return ''
        } catch {
            return [string]$_.Exception.Data['LivenessReason']
        }
    }
    function New-WitnessRow([string]$Phase, [int]$Round, [int]$Sample, [string]$AppMarker, [string]$Condition = '', [string]$Order = '', [string]$InputKind = 'wheel', [string]$WheelEvents = '6', [string]$InputToMarker = '4.0') {
        return [pscustomobject][ordered]@{
            phase = $Phase
            round = $Round
            sample = $Sample
            app_marker_ms = $AppMarker
            uia_action_ms = ''
            uia_observed_ms = ''
            uia_observation = ''
            marker_elapsed_ms = ''
            note = ''
            input_kind = $InputKind
            input_posted_ms = ''
            input_to_marker_ms = $InputToMarker
            wheel_events = $WheelEvents
            condition = $Condition
            order = $Order
        }
    }
    function New-OfficialRows {
        $rows = @()
        foreach ($phase in @('search-idle', 'search-loaded', 'scroll', 'selection', 'progress-repaint', 'cancel-ack')) {
            for ($round = 1; $round -le 3; $round++) {
                for ($sample = 1; $sample -le 6; $sample++) {
                    $rows += New-WitnessRow $phase $round $sample '10.0'
                }
            }
        }
        return $rows
    }
    function New-CadenceRows {
        $rows = @()
        for ($round = 1; $round -le 3; $round++) {
            for ($sample = 1; $sample -le 6; $sample++) {
                $ordinal = ($round - 1) * 6 + $sample
                $slotOrder = if ($ordinal % 2 -eq 1) { 'AB' } else { 'BA' }
                $rows += New-WitnessRow 'scroll-cadence' $round $sample '10.0' 'A' $slotOrder 'wheel' '4' ''
                $rows += New-WitnessRow 'scroll-cadence' $round $sample '15.0' 'B' $slotOrder 'wheel' '4' ''
            }
        }
        return $rows
    }
    function New-CadenceSlotRows([string]$Order, [double]$FirstGapA, [double]$FirstGapB, [string]$InputKindB = 'wheel', [int]$WheelEventsB = 4) {
        $conditionA = [pscustomobject]@{ Condition = 'A'; Order = $Order; InputKind = 'wheel'; WheelEvents = 4; HasMarker = $true; FirstGap = $FirstGapA; Gaps = @(1.0, 2.0) }
        $conditionB = [pscustomobject]@{ Condition = 'B'; Order = $Order; InputKind = $InputKindB; WheelEvents = $WheelEventsB; HasMarker = $true; FirstGap = $FirstGapB; Gaps = @(1.0, 2.0) }
        return @($conditionA, $conditionB)
    }

    # Partition: the wrapper must accept the six official phases and reject a
    # replay row that leaks into the official sample path.
    $officialRows = New-OfficialRows
    $counts = $null
    try {
        $counts = Read-CompletedSamples $officialRows
    } catch {
        $counts = $null
    }
    $partitionOk = ($null -ne $counts) -and ($counts.Count -eq 6)
    if ($partitionOk) {
        foreach ($phase in @($counts.Keys)) {
            if ($counts[$phase] -ne 18) { $partitionOk = $false }
        }
    }
    Assert-Witness 'official-sample-partition' ($null -ne $counts) 'the official six-phase rows must parse without a wrapper failure'
    $novelRows = @($officialRows) + (New-WitnessRow 'scroll-cadence' 1 1 '10.0' 'A' 'AB' 'wheel' '4' '')
    Assert-Witness 'cadence-rows-stay-out-of-official-path' ((Get-WitnessFailureReason { Read-CompletedSamples $novelRows }) -ceq 'unexpected-sample-catalogue') 'a scroll-cadence row in the official path must fail unexpected-sample-catalogue'
    Assert-Witness 'official-sample-counts' $partitionOk 'every official phase must hold exactly 18 synthetic rows'

    # Order balance: 18 slots must classify as 9 AB and 9 BA eligible pairs,
    # and an AB slot labelled BA must fail the schema pin.
    $cadenceRows = New-CadenceRows
    $rowStats = $null
    try {
        $rowStats = Read-CadenceReplayRows $cadenceRows
    } catch {
        $rowStats = $null
    }
    $balanceOk = ($null -ne $rowStats) -and
        ($rowStats.replay_pairs -eq 18) -and ($rowStats.eligible_pairs -eq 18) -and
        ($rowStats.order_ab_pairs -eq 9) -and ($rowStats.order_ba_pairs -eq 9) -and
        ($rowStats.b_gt_a -eq 18) -and ($rowStats.a_gt_b -eq 0) -and ($rowStats.equal -eq 0) -and
        ($rowStats.order_ab_b_gt_a -eq 9) -and ($rowStats.order_ba_b_gt_a -eq 9) -and
        ($rowStats.fallback_pairs -eq 0) -and ($rowStats.dose_mismatch_pairs -eq 0) -and
        ($rowStats.reset_failed_pairs -eq 0) -and ($rowStats.missing_marker_pairs -eq 0)
    Assert-Witness 'cadence-order-balance' $balanceOk 'the 18 synthetic replay slots must classify as 9 AB and 9 BA eligible pairs with B always greater'
    $flippedRows = New-CadenceRows
    $flippedRows[0].order = 'BA'
    Assert-Witness 'cadence-order-parity-pin' ((Get-WitnessFailureReason { Read-CadenceReplayRows $flippedRows }) -ceq 'cadence-replay-row-schema') 'an AB slot labelled BA must fail cadence-replay-row-schema'

    # Replay isolation: a cadence burst must never touch the official
    # scroll-gap clock, the official row set or the budget table.
    $stdoutPath = Join-Path $tempRoot 'app-stdout-section11.txt'
    [IO.File]::WriteAllText($stdoutPath, '')
    [GpuiResponsivenessWindows]::StdoutPath = $stdoutPath
    [GpuiResponsivenessWindows]::BurstIndex = 1
    $script:stdoutPath = $stdoutPath
    $script:stderrPath = Join-Path $tempRoot 'app-stderr-section11.txt'
    $script:markers = [Collections.ArrayList]::new()
    $script:scrollGaps = [Collections.ArrayList]::new()
    $script:rows = [Collections.ArrayList]::new()
    $script:parsedMarkers = 0
    $script:markerRegex = [regex]'(?m)^CARBON_INTERACTION\s+(?<phase>[a-z-]+)\s+(?<milliseconds>[0-9]+(?:\.[0-9]+)?)\s*$'
    $script:runWatch = [Diagnostics.Stopwatch]::StartNew()
    $script:process = $null
    $script:findCalls = 0
    $script:burstIndex = 1
    Invoke-ScrollSample 1 1 ([IntPtr]::Zero)
    $gapsBefore = @($script:scrollGaps | ForEach-Object { [double]$_ })
    $gapsBeforeOk = ($gapsBefore.Count -eq 3) -and ($gapsBefore[0] -eq 12.5) -and ($gapsBefore[1] -eq 17.0) -and ($gapsBefore[2] -eq 25.0)
    Assert-Witness 'replay-isolation-baseline' $gapsBeforeOk 'the synthetic scroll burst must emit exactly the 12.5/17/25 all-gaps multiset'
    $scrollRowsBefore = @($script:rows | Where-Object { $_.phase -ceq 'scroll' })
    Assert-Witness 'replay-isolation-official-row' ($scrollRowsBefore.Count -eq 1) 'the burst must record exactly one official scroll row'
    $replayStart = [pscustomobject]@{ Name = 'row-A'; Bounds = [pscustomobject]@{ Left = 0.0; Top = 100.0; Width = 400.0; Height = 40.0 } }
    $cadenceError = ''
    try {
        $null = Invoke-CadenceCondition 1 1 'A' 'AB' $replayStart ([IntPtr]::Zero)
    } catch {
        $cadenceError = [string]$_.Exception.Message
    }
    Assert-Witness 'replay-isolation-condition-ran' ($cadenceError -eq '') ("the cadence condition must run against the stubs: {0}" -f $cadenceError)
    $gapsAfter = @($script:scrollGaps | ForEach-Object { [double]$_ })
    $gapsAfterOk = ($gapsAfter.Count -eq $gapsBefore.Count)
    if ($gapsAfterOk) {
        for ($i = 0; $i -lt $gapsBefore.Count; $i++) {
            if ($gapsAfter[$i] -ne $gapsBefore[$i]) { $gapsAfterOk = $false }
        }
    }
    Assert-Witness 'replay-isolation-gaps-unchanged' $gapsAfterOk 'the replay burst must not append to the official scroll-gap clock'
    $cadenceRowsLive = @($script:rows | Where-Object { $_.phase -ceq 'scroll-cadence' })
    $cadenceRowOk = ($cadenceRowsLive.Count -eq 1) -and
        ($cadenceRowsLive[0].note -ceq 'cadence replay; diagnostic only; never budgeted') -and
        ($cadenceRowsLive[0].condition -ceq 'A') -and ($cadenceRowsLive[0].order -ceq 'AB') -and
        ($cadenceRowsLive[0].input_kind -ceq 'wheel') -and ($cadenceRowsLive[0].wheel_events -ceq '4')
    Assert-Witness 'replay-row-schema' $cadenceRowOk 'the replay row must be one wheel/4 scroll-cadence row with the pinned note'
    $officialRowsLive = @($script:rows | Where-Object { $_.phase -ceq 'scroll' })
    Assert-Witness 'replay-isolation-official-count' ($officialRowsLive.Count -eq 1) 'the replay burst must not add official scroll rows'
    Assert-Witness 'replay-input-kind-ledger' ($script:cadence['input_kind_a_wheel'] -eq 1) 'the replay A slot must count one wheel input in the cadence ledger'

    # Receipt grammar: the machine line keeps the exact published 41-key
    # schema with bounded value grammar and no raw names, rows or paths.
    $cadenceLine = Format-CadenceSummaryLine
    $expectedKeys = @(
        'replay_pairs', 'eligible_pairs', 'fallback_pairs', 'dose_mismatch_pairs',
        'reset_failed_pairs', 'reset_failed_no_row', 'missing_marker_pairs',
        'missing_marker_a', 'missing_marker_b', 'b_gt_a', 'a_gt_b', 'equal',
        'median_delta_ms', 'iqr_delta_ms', 'min_delta_ms', 'max_delta_ms',
        'order_ab_pairs', 'order_ab_b_gt_a', 'order_ab_a_gt_b', 'order_ab_equal',
        'order_ab_median_delta_ms', 'order_ba_pairs', 'order_ba_b_gt_a',
        'order_ba_a_gt_b', 'order_ba_equal', 'order_ba_median_delta_ms',
        'input_kind_a_wheel', 'input_kind_a_fallback', 'input_kind_b_wheel',
        'input_kind_b_fallback', 'all_gaps_pairs', 'all_gaps_a_n',
        'all_gaps_a_median_ms', 'all_gaps_a_p95_ms', 'all_gaps_b_n',
        'all_gaps_b_median_ms', 'all_gaps_b_p95_ms', 'all_gaps_b_gt_a',
        'all_gaps_a_gt_b', 'all_gaps_equal', 'replay_status'
    )
    $lineOk = $cadenceLine.StartsWith('cadence_replay ')
    $lineTokens = @()
    if ($lineOk) {
        $lineTokens = @($cadenceLine.Substring('cadence_replay '.Length) -split ' ')
        if ($lineTokens.Count -ne $expectedKeys.Count) { $lineOk = $false }
    }
    if ($lineOk) {
        for ($i = 0; $i -lt $lineTokens.Count; $i++) {
            $tokenParts = @($lineTokens[$i] -split '=', 2)
            if ($tokenParts.Count -ne 2 -or $tokenParts[0] -cne $expectedKeys[$i]) { $lineOk = $false; break }
            if ($tokenParts[1] -cnotmatch '^-?\d+(?:\.\d)?$' -and $tokenParts[1] -cne 'n/a' -and
                $tokenParts[1] -cnotmatch '^inconclusive-[a-z-]+$' -and $tokenParts[1] -cne 'ok') { $lineOk = $false; break }
        }
    }
    Assert-Witness 'cadence-receipt-schema' $lineOk 'the machine line must keep the exact 41-key published schema with bounded value grammar'
    $noRawContext = ($cadenceLine -cnotmatch 'row-A') -and ($cadenceLine -cnotmatch 'row-B')
    if ($noRawContext) {
        # The published n/a sentinel is the only value allowed to carry '/'.
        foreach ($token in $lineTokens) {
            $tokenParts = @($token -split '=', 2)
            if ($tokenParts.Count -ne 2 -or $tokenParts[0] -cmatch '[\\/]' -or
                ($tokenParts[1] -cne 'n/a' -and $tokenParts[1] -cmatch '[\\/]')) {
                $noRawContext = $false
                break
            }
        }
    }
    Assert-Witness 'cadence-receipt-no-raw-context' $noRawContext 'the machine line must not contain names, rows or paths outside the published n/a sentinel'

    # Pair classification and status precedence, driven through the harness
    # ledger on freshly initialised state.
    . $cadenceInitBlock
    for ($ordinal = 1; $ordinal -le 18; $ordinal++) {
        $slotOrder = if ($ordinal % 2 -eq 1) { 'AB' } else { 'BA' }
        Add-CadenceSlotResult 'pair' (New-CadenceSlotRows $slotOrder 10.0 (10.0 + $ordinal))
    }
    Assert-Witness 'cadence-status-ok' ((Get-CadenceStatus) -ceq 'ok') '18 balanced eligible pairs must classify as ok'
    Assert-Witness 'cadence-ledger-pairs' (($script:cadence['replay_pairs'] -eq 18) -and ($script:cadence['eligible_pairs'] -eq 18) -and ($script:cadence['order_ab_pairs'] -eq 9) -and ($script:cadence['order_ba_pairs'] -eq 9) -and ($script:cadence['b_gt_a'] -eq 18)) 'the ledger must hold 18 eligible pairs split 9/9 with B always greater'
    . $cadenceInitBlock
    Add-CadenceSlotResult 'pair' (New-CadenceSlotRows 'AB' 10.0 11.0 'scroll-into-view')
    Assert-Witness 'cadence-status-fallback' ((Get-CadenceStatus) -ceq 'inconclusive-fallback') 'a non-wheel slot must classify as inconclusive-fallback'
    . $cadenceInitBlock
    Add-CadenceSlotResult 'pair' (New-CadenceSlotRows 'AB' 10.0 11.0 'wheel' 3)
    Assert-Witness 'cadence-status-dose' ((Get-CadenceStatus) -ceq 'inconclusive-dose') 'a three-event slot must classify as inconclusive-dose'
    . $cadenceInitBlock
    for ($slot = 0; $slot -lt 6; $slot++) {
        Add-CadenceSlotResult 'pair' (New-CadenceSlotRows 'AB' 10.0 11.0)
        Add-CadenceSlotResult 'pair' (New-CadenceSlotRows 'BA' 10.0 9.0)
    }
    Assert-Witness 'cadence-status-order-sign' ((Get-CadenceStatus) -ceq 'inconclusive-order-sign') 'opposite stratum medians must classify as inconclusive-order-sign'

    # Wrapper receipt: budget table plus attribution-only diagnostics with
    # the cadence replay receipt, all derived from synthetic data.
    $summaryText = @'
| search-idle | 18 | 10.0 | 12.0 | 50 | PASS | synthetic budget table |
| search-loaded | 18 | 10.0 | 12.0 | 100 | PASS | synthetic budget table |
| scroll | 18 | 10.0 | 12.0 | 150 | PASS | synthetic budget table |
| selection | 18 | 10.0 | 12.0 | 100 | PASS | synthetic budget table |
| progress-repaint | 18 | 10.0 | 12.0 | 250 | PASS | synthetic budget table |
| cancel-ack | 18 | 10.0 | 12.0 | 500 | PASS | synthetic budget table |
| Scroll input -> first marker (upper bound) | 18 | 5.0 | 6.0 | 7.0 | synthetic clock row |
| Scroll all emitted gaps (diagnostic) | 54 | 1.0 | 2.0 | 3.0 | synthetic clock row |
cadence_replay replay_pairs=18 eligible_pairs=18 fallback_pairs=0 dose_mismatch_pairs=0 reset_failed_pairs=0 reset_failed_no_row=0 missing_marker_pairs=0 missing_marker_a=0 missing_marker_b=0 b_gt_a=18 a_gt_b=0 equal=0 median_delta_ms=5 iqr_delta_ms=0 min_delta_ms=5 max_delta_ms=5 order_ab_pairs=9 order_ab_b_gt_a=9 order_ab_a_gt_b=0 order_ab_equal=0 order_ab_median_delta_ms=5 order_ba_pairs=9 order_ba_b_gt_a=9 order_ba_a_gt_b=0 order_ba_equal=0 order_ba_median_delta_ms=5 input_kind_a_wheel=18 input_kind_a_fallback=0 input_kind_b_wheel=18 input_kind_b_fallback=0 all_gaps_pairs=18 all_gaps_a_n=36 all_gaps_a_median_ms=1 all_gaps_a_p95_ms=2 all_gaps_b_n=36 all_gaps_b_median_ms=1 all_gaps_b_p95_ms=2 all_gaps_b_gt_a=0 all_gaps_a_gt_b=0 all_gaps_equal=18 replay_status=ok
'@
    $budgetTable = $null
    try {
        $budgetTable = Read-BudgetTable $summaryText $counts
    } catch {
        $budgetTable = $null
    }
    $budgetOk = ($null -ne $budgetTable) -and ($budgetTable.Count -eq 6) -and
        ($budgetTable['scroll'].app_marker_n -eq 18) -and ($budgetTable['scroll'].verdict -ceq 'PASS') -and
        ($budgetTable['scroll'].budget_ms -eq 150)
    Assert-Witness 'budget-table-parse' $budgetOk 'the synthetic summary must yield the six-phase budget table with scroll n=18 budget 150'
    $diagnostics = $null
    try {
        $diagnostics = Read-ScrollDiagnostics $summaryText $officialRows $budgetTable['scroll'].budget_ms $cadenceRows
    } catch {
        $diagnostics = $null
    }
    $diagnosticsOk = ($null -ne $diagnostics) -and
        ($diagnostics.clocks['input_to_first_marker'].n -eq 18) -and
        ($diagnostics.attribution.input_kinds['wheel'] -eq 18) -and
        ($diagnostics.attribution.wheel_events['6'] -eq 18) -and
        ($diagnostics.attribution.app_marker_over_budget -eq 0) -and
        ($diagnostics.cadence_replay.replay_pairs -eq 18) -and
        ($diagnostics.cadence_replay.order_ab.pairs -eq 9) -and
        ($diagnostics.cadence_replay.order_ba.pairs -eq 9) -and
        ($diagnostics.cadence_replay.input_kinds['a_wheel'] -eq 18) -and
        ($diagnostics.cadence_replay.replay_status -ceq 'ok')
    Assert-Witness 'wrapper-receipt' $diagnosticsOk 'the wrapper receipt must derive 18 wheel rows and the 9/9 replay balance from the synthetic summary and rows'

    # --- CDESK-63 load replay pins (new line only; the A/B pins above are unchanged). ---
    foreach ($block in Get-WorkflowScriptFunctions $WorkflowPath @(
            'Read-LoadReplayRows',
            'Read-LoadReplayReceipt'
        )) {
        . $block
    }
    foreach ($block in Get-ScriptFunctions $ScriptPath @(
            'Format-LoadReplaySummaryLine',
            'Add-LoadReplaySlotResult',
            'Get-LoadReplayStatus'
        )) {
        . $block
    }
    $loadInitBlock = Get-ScriptStatements $ScriptPath '^load'
    . $loadInitBlock

    function New-LoadRows {
        $rows = @()
        for ($round = 1; $round -le 3; $round++) {
            for ($sample = 1; $sample -le 6; $sample++) {
                $ordinal = ($round - 1) * 6 + $sample
                $slotOrder = if ($ordinal % 2 -eq 1) { 'IL' } else { 'LI' }
                $rows += New-WitnessRow 'scroll-load' $round $sample '10.0' 'I' $slotOrder 'wheel' '4' ''
                $rows += New-WitnessRow 'scroll-load' $round $sample '15.0' 'L' $slotOrder 'wheel' '4' ''
            }
        }
        return $rows
    }
    function New-LoadSlotRows([string]$Order, [double]$FirstGapI, [double]$FirstGapL, [string]$InputKindL = 'wheel', [int]$WheelEventsL = 4) {
        $conditionI = [pscustomobject]@{ Condition = 'I'; Order = $Order; InputKind = 'wheel'; WheelEvents = 4; HasMarker = $true; FirstGap = $FirstGapI; Gaps = @(1.0, 2.0) }
        $conditionL = [pscustomobject]@{ Condition = 'L'; Order = $Order; InputKind = $InputKindL; WheelEvents = $WheelEventsL; HasMarker = $true; FirstGap = $FirstGapL; Gaps = @(1.0, 2.0) }
        return @($conditionI, $conditionL)
    }

    # Rows: 18 slots must classify as 9 IL and 9 LI eligible pairs, and an IL
    # slot labelled LI must fail the parity pin.
    $loadRows = New-LoadRows
    $loadRowStats = $null
    try {
        $loadRowStats = Read-LoadReplayRows $loadRows
    } catch {
        $loadRowStats = $null
    }
    $loadBalanceOk = ($null -ne $loadRowStats) -and
        ($loadRowStats.complete_pairs -eq 18) -and ($loadRowStats.eligible_pairs -eq 18) -and
        ($loadRowStats.order_il_pairs -eq 9) -and ($loadRowStats.order_li_pairs -eq 9) -and
        ($loadRowStats.l_gt_i -eq 18) -and ($loadRowStats.i_gt_l -eq 0) -and ($loadRowStats.equal -eq 0) -and
        ($loadRowStats.order_il_l_gt_i -eq 9) -and ($loadRowStats.order_li_l_gt_i -eq 9)
    Assert-Witness 'load-order-balance' $loadBalanceOk 'the 18 synthetic load slots must classify as 9 IL and 9 LI eligible pairs with L always greater'
    $flippedLoadRows = New-LoadRows
    $flippedLoadRows[0].order = 'LI'
    Assert-Witness 'load-order-parity-pin' ((Get-WitnessFailureReason { Read-LoadReplayRows $flippedLoadRows }) -ceq 'load-replay-row-schema') 'an IL slot labelled LI must fail load-replay-row-schema'

    # Ledger: 18 balanced eligible pairs classify as ok.
    . $loadInitBlock
    for ($ordinal = 1; $ordinal -le 18; $ordinal++) {
        $slotOrder = if ($ordinal % 2 -eq 1) { 'IL' } else { 'LI' }
        Add-LoadReplaySlotResult 'pair' (New-LoadSlotRows $slotOrder 10.0 15.0)
    }
    Assert-Witness 'load-status-ok' ((Get-LoadReplayStatus) -ceq 'ok') '18 balanced eligible pairs must classify as ok'
    Assert-Witness 'load-ledger-pairs' (($script:loadReplay['pairs'] -eq 18) -and ($script:loadReplay['eligible_pairs'] -eq 18) -and ($script:loadReplay['order_il_pairs'] -eq 9) -and ($script:loadReplay['order_li_pairs'] -eq 9) -and ($script:loadReplay['l_gt_i'] -eq 18)) 'the ledger must hold 18 eligible pairs split 9/9 with L always greater'

    # Receipt grammar: the new machine line keeps its exact published schema
    # with bounded value grammar and no raw names, rows or paths.
    $loadLine = Format-LoadReplaySummaryLine
    $expectedLoadKeys = @(
        'pairs', 'eligible_pairs', 'fallback_pairs', 'dose_mismatch_pairs',
        'reset_failed_pairs', 'reset_failed_no_row', 'state_setup_failed_pairs',
        'missing_marker_pairs', 'missing_marker_i', 'missing_marker_l',
        'l_gt_i', 'i_gt_l', 'equal', 'median_delta_ms', 'iqr_delta_ms',
        'min_delta_ms', 'max_delta_ms', 'order_il_pairs', 'order_il_l_gt_i',
        'order_il_i_gt_l', 'order_il_equal', 'order_il_median_delta_ms',
        'order_li_pairs', 'order_li_l_gt_i', 'order_li_i_gt_l',
        'order_li_equal', 'order_li_median_delta_ms', 'input_kind_i_wheel',
        'input_kind_i_fallback', 'input_kind_l_wheel', 'input_kind_l_fallback',
        'wheel_events_i_ok', 'wheel_events_l_ok', 'all_gaps_pairs',
        'all_gaps_i_n', 'all_gaps_i_median_ms', 'all_gaps_i_p95_ms',
        'all_gaps_l_n', 'all_gaps_l_median_ms', 'all_gaps_l_p95_ms',
        'all_gaps_l_gt_i', 'all_gaps_i_gt_l', 'all_gaps_equal',
        'load_replay_status'
    )
    $loadLineOk = $loadLine.StartsWith('load_replay ')
    $loadLineTokens = @()
    if ($loadLineOk) {
        $loadLineTokens = @($loadLine.Substring('load_replay '.Length) -split ' ')
        if ($loadLineTokens.Count -ne $expectedLoadKeys.Count) { $loadLineOk = $false }
    }
    if ($loadLineOk) {
        for ($i = 0; $i -lt $loadLineTokens.Count; $i++) {
            $tokenParts = @($loadLineTokens[$i] -split '=', 2)
            if ($tokenParts.Count -ne 2 -or $tokenParts[0] -cne $expectedLoadKeys[$i]) { $loadLineOk = $false; break }
            if ($tokenParts[1] -cnotmatch '^-?\d+(?:\.\d)?$' -and $tokenParts[1] -cne 'n/a' -and
                $tokenParts[1] -cnotmatch '^inconclusive-[a-z-]+$' -and $tokenParts[1] -cne 'ok') { $loadLineOk = $false; break }
        }
    }
    Assert-Witness 'load-receipt-schema' $loadLineOk 'the new machine line must keep its exact published schema with bounded value grammar'
    $noRawLoadContext = ($loadLine -cnotmatch 'row-A') -and ($loadLine -cnotmatch 'row-B')
    if ($noRawLoadContext) {
        foreach ($token in $loadLineTokens) {
            $tokenParts = @($token -split '=', 2)
            if ($tokenParts.Count -ne 2 -or $tokenParts[0] -cmatch '[\\/]' -or
                ($tokenParts[1] -cne 'n/a' -and $tokenParts[1] -cmatch '[\\/]')) {
                $noRawLoadContext = $false
                break
            }
        }
    }
    Assert-Witness 'load-receipt-no-raw-context' $noRawLoadContext 'the new machine line must not contain names, rows or paths outside the published n/a sentinel'

    # Status precedence, driven through the harness ledger on fresh state.
    . $loadInitBlock
    Add-LoadReplaySlotResult 'pair' (New-LoadSlotRows 'IL' 10.0 11.0 'scroll-into-view')
    Assert-Witness 'load-status-fallback' ((Get-LoadReplayStatus) -ceq 'inconclusive-fallback') 'a non-wheel slot must classify as inconclusive-fallback'
    . $loadInitBlock
    Add-LoadReplaySlotResult 'pair' (New-LoadSlotRows 'IL' 10.0 11.0 'wheel' 3)
    Assert-Witness 'load-status-dose' ((Get-LoadReplayStatus) -ceq 'inconclusive-dose') 'a three-event slot must classify as inconclusive-dose'
    . $loadInitBlock
    Add-LoadReplaySlotResult 'state-setup' @()
    Assert-Witness 'load-status-state-setup' ((Get-LoadReplayStatus) -ceq 'inconclusive-state-setup') 'a state-setup failure must classify as inconclusive-state-setup'
    . $loadInitBlock
    for ($slot = 0; $slot -lt 6; $slot++) {
        Add-LoadReplaySlotResult 'pair' (New-LoadSlotRows 'IL' 10.0 11.0)
        Add-LoadReplaySlotResult 'pair' (New-LoadSlotRows 'LI' 10.0 9.0)
    }
    Assert-Witness 'load-status-order-sign' ((Get-LoadReplayStatus) -ceq 'inconclusive-order-sign') 'opposite stratum medians must classify as inconclusive-order-sign'

    # Wrapper receipt: the new line parses against its rows with the same
    # derived balance as the ledger.
    . $loadInitBlock
    for ($ordinal = 1; $ordinal -le 18; $ordinal++) {
        $slotOrder = if ($ordinal % 2 -eq 1) { 'IL' } else { 'LI' }
        Add-LoadReplaySlotResult 'pair' (New-LoadSlotRows $slotOrder 10.0 15.0)
    }
    $script:loadReplayStatus = Get-LoadReplayStatus
    $loadSummaryText = Format-LoadReplaySummaryLine
    $loadReceipt = $null
    try {
        $loadReceipt = Read-LoadReplayReceipt $loadSummaryText $loadRows
    } catch {
        $loadReceipt = $null
    }
    $loadDiagnosticsOk = ($null -ne $loadReceipt) -and
        ($loadReceipt.pairs -eq 18) -and ($loadReceipt.order_il.pairs -eq 9) -and ($loadReceipt.order_li.pairs -eq 9) -and
        ($loadReceipt.input_kinds['i_wheel'] -eq 18) -and ($loadReceipt.input_kinds['l_wheel'] -eq 18) -and
        ($loadReceipt.load_replay_status -ceq 'ok')
    Assert-Witness 'load-wrapper-receipt' $loadDiagnosticsOk 'the wrapper must parse the synthetic load line against the 18 synthetic rows'
} finally {
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures -gt 0) { exit 1 }
exit 0
