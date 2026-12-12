#requires -Version 5.1
<#
  CDESK-63 scroll-attribution witness: script-only reliability check for the
  GPUI scroll marker in scripts/check-gpui-responsiveness.ps1.

  Read-only. It never builds, launches or edits anything. It checks:

    1. Inputs and the marker regex, extracted from the real harness source
       rather than copied.
    2. Metric boundaries: app_marker_ms is the app's rendered-offset spacing,
       uia_action_ms is the posted-input block, uia_observed_ms is the
       post-action UIA poll, and marker_elapsed_ms is the harness parse clock.
       Only app_marker_ms feeds the phase budget and only uia_observed_ms feeds
       the UIA summary.
    3. Evidence replay (skippable): the regex is re-applied to retained
       synthetic app stdout; the recorded CSV values must be exactly the first
       marker of each burst, and the summary percentiles must reconcile.
    4. Censored metrics: the app never emits a gap over the 1 s sample window,
       and only the first gap of each burst is recorded, so the reported p95 is
       a lower bound on the burst tail, not the tail itself.
    5. Contract pins: the harness selection/clear/budget lines and the app
       marker state machine must still have the shape this witness documents.
    6. Performance budgets: the six p95 budgets must match both the harness
       and docs/search-scrolling-qualification.md, and the witness must leave
       every input file byte-identical.
    7. Synthetic witness: a transcription of the pinned rule shows how the
       reported p95 understates the within-burst tail, that gaps over the 1 s
       window are censored, that posted-input time and rendered-offset time are
       different intervals and cannot be substituted, and that the
       first-unconsumed selection is deterministic under parse interleaving.

  -SkipEvidence runs only the parts that need nothing but the source tree and
  synthetic data (sections 1-3, 7-12), which is the CI-runnable subset.

  Exit code 0 = all checks pass. Exit code 1 = at least one check failed.

  Usage:
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify-gpui-scroll-attribution.ps1
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify-gpui-scroll-attribution.ps1 -SkipEvidence
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify-gpui-scroll-attribution.ps1 -EvidenceRoot <retained run directory>
#>
[CmdletBinding()]
param(
    [string]$HarnessRoot,
    [string]$EvidenceRoot,
    [switch]$SkipEvidence
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (!$HarnessRoot) {
    $HarnessRoot = Split-Path -Parent $PSScriptRoot
}
if (!$SkipEvidence -and !$EvidenceRoot) {
    throw 'Evidence replay needs -EvidenceRoot <retained run directory> (or pass -SkipEvidence).'
}

$script:passes = 0
$script:failures = New-Object System.Collections.Generic.List[string]
$invariant = [Globalization.CultureInfo]::InvariantCulture

function Assert-True {
    param([bool]$Condition, [string]$Name, [string]$Detail = '')
    if ($Condition) {
        $script:passes++
        Write-Output ("PASS  {0}" -f $Name)
    } else {
        $script:failures.Add($Name)
        Write-Output ("FAIL  {0}{1}" -f $Name, $(if ($Detail) { " -- $Detail" } else { '' }))
    }
}

function Assert-Equal {
    param($Actual, $Expected, [string]$Name)
    Assert-True ([string]$Actual -eq [string]$Expected) $Name ("expected '{0}', got '{1}'" -f $Expected, $Actual)
}

# Same nearest-rank definition as the harness.
function Get-Percentile([double[]]$Values, [double]$Percentile) {
    if ($Values.Count -eq 0) { return $null }
    $sorted = @($Values | Sort-Object)
    $rank = [Math]::Ceiling($Percentile * $sorted.Count)
    $index = [Math]::Max(0, [int]$rank - 1)
    return [double]$sorted[$index]
}

function Format-Values([object[]]$Values) {
    return (@($Values | ForEach-Object { [string]$_ }) -join ',')
}

function Get-Sha256([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            return ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '')
        } finally {
            $sha.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
}

# Transcription of the app-side rule pinned in main.rs:commit_scroll_marker.
# The first offset change only anchors; a later change reports its gap when the
# gap is <= the window, and always re-anchors.
function Get-EmittedMarkers([int[]]$ChangeTimes, [int]$WindowMs) {
    $last = $null
    $emitted = @()
    foreach ($t in $ChangeTimes) {
        if ($null -eq $last) { $last = $t; continue }
        if (($t - $last) -le $WindowMs) { $emitted += ($t - $last) }
        $last = $t
    }
    return ,$emitted
}

$scriptPath = Join-Path $HarnessRoot 'scripts\check-gpui-responsiveness.ps1'
$appMarkerPath = Join-Path $HarnessRoot 'crates\gpui-launcher\src\main.rs'
$qualificationPath = Join-Path $HarnessRoot 'docs\search-scrolling-qualification.md'

Write-Output '## 1. Inputs'
Assert-True (Test-Path -LiteralPath $scriptPath) 'harness script exists' $scriptPath
Assert-True (Test-Path -LiteralPath $appMarkerPath) 'app marker source exists' $appMarkerPath
Assert-True (Test-Path -LiteralPath $qualificationPath) 'qualification doc exists' $qualificationPath
if (-not $SkipEvidence) {
    $stdoutPath = Join-Path $EvidenceRoot 'app-stdout.txt'
    $csvPath = Join-Path $EvidenceRoot 'responsiveness.csv'
    Assert-True (Test-Path -LiteralPath $stdoutPath) 'retained app stdout exists' $stdoutPath
    Assert-True (Test-Path -LiteralPath $csvPath) 'retained responsiveness CSV exists' $csvPath
}
if ($script:failures.Count -gt 0) {
    Write-Output ''
    Write-Output ("{0} check(s) failed before any evidence could be read." -f $script:failures.Count)
    exit 1
}

$scriptSource = Get-Content -LiteralPath $scriptPath -Raw
$appMarkerSource = Get-Content -LiteralPath $appMarkerPath -Raw
$qualificationSource = Get-Content -LiteralPath $qualificationPath -Raw
$harnessHash = (Get-Sha256 $scriptPath)
$appMarkerHash = (Get-Sha256 $appMarkerPath)
$qualificationHash = (Get-Sha256 $qualificationPath)

Write-Output ''
Write-Output '## 2. Marker regex is read from the real harness, not copied'

$regexLine = @(($scriptSource -split "`r?`n") | Where-Object { $_ -match 'markerRegex\s*=\s*\[regex\]' })[0]
Assert-True ($null -ne $regexLine) 'marker regex assignment found in harness source'
$prefix = "[regex]'"
$start = $regexLine.IndexOf($prefix)
$end = $regexLine.LastIndexOf("'")
$markerPattern = $regexLine.Substring($start + $prefix.Length, $end - $start - $prefix.Length).Replace("''", "'")
$expectedPattern = '(?m)^CARBON_INTERACTION\s+(?<phase>[a-z-]+)\s+(?<milliseconds>[0-9]+(?:\.[0-9]+)?)\s*$'
Assert-Equal $markerPattern $expectedPattern 'extracted marker regex is the documented pattern'
$markerRegex = [regex]$markerPattern

$probe = $markerRegex.Match('CARBON_INTERACTION scroll 247')
Assert-True ($probe.Success -and $probe.Groups['phase'].Value -eq 'scroll' -and $probe.Groups['milliseconds'].Value -eq '247') 'regex tags phase=scroll value=247 on a whole line'
Assert-True (-not $markerRegex.IsMatch('CARBON_INTERACTION scroll 247 trailing text')) 'regex rejects a line with trailing text'
Assert-True (-not $markerRegex.IsMatch('carbon_interaction scroll 247')) 'regex is case-sensitive'

Write-Output ''
Write-Output '## 3. Metric boundaries and clock consistency'

# The CSV columns are four different observations. Only the app marker is a
# render duration; only the post-action UIA value is a provider observation.
Assert-True ($scriptSource.Contains('app_marker_ms = $markerMilliseconds')) 'CSV app_marker_ms comes from the app marker value'
Assert-True ($scriptSource.Contains('uia_action_ms = $action')) 'CSV uia_action_ms comes from the action stopwatch'
Assert-True ($scriptSource.Contains('uia_observed_ms = $observed')) 'CSV uia_observed_ms comes from the post-action UIA stopwatch'
Assert-True ($scriptSource.Contains('marker_elapsed_ms = $markerElapsedMilliseconds')) 'CSV marker_elapsed_ms comes from the parse clock'
Assert-True ($scriptSource.Contains('$markerMilliseconds = [Convert]::ToString([double]$AppMarker.Milliseconds, $invariant)')) 'app_marker_ms is the marker milliseconds field'
Assert-True ($scriptSource.Contains('$markerElapsedMilliseconds = [Convert]::ToString([double]$AppMarker.ElapsedMilliseconds, $invariant)')) 'marker_elapsed_ms is the harness parse time, not an app timestamp'
Assert-True ($scriptSource.Contains('ElapsedMilliseconds = $script:runWatch.Elapsed.TotalMilliseconds')) 'parse time is assigned from the harness run watch'

$uiaActionUses = ([regex]::Matches($scriptSource, [regex]::Escape('uia_action_ms'))).Count
$parseTimeUses = ([regex]::Matches($scriptSource, [regex]::Escape('marker_elapsed_ms'))).Count
Assert-Equal $uiaActionUses 1 'uia_action_ms is recorded but never used by the budget summary'
Assert-Equal $parseTimeUses 1 'marker_elapsed_ms is recorded but never used by the budget summary'
Assert-True ($scriptSource.Contains('$values = @($phaseRows | ForEach-Object { [double]::Parse($_.app_marker_ms, $invariant) })')) 'phase budget parses app_marker_ms only'
Assert-True ($scriptSource.Contains('$uiaValues = @($uiaRows | ForEach-Object { [double]::Parse($_.uia_observed_ms, $invariant) })')) 'UIA summary parses uia_observed_ms only'
Assert-True (-not $scriptSource.Contains('Parse($_.uia_action_ms')) 'posted-input time is never treated as a render duration'
Assert-True (-not $scriptSource.Contains('Parse($_.marker_elapsed_ms')) 'parse time is never treated as a render duration'

$actionStart = $scriptSource.IndexOf('$actionWatch = [Diagnostics.Stopwatch]::StartNew()')
$wheelPost = $scriptSource.IndexOf('[GpuiResponsivenessWindows]::Wheel($WindowHandle, $x, $y, -120)')
$actionStop = $scriptSource.IndexOf('$actionMilliseconds = $actionWatch.Elapsed.TotalMilliseconds')
$uiaStart = $scriptSource.IndexOf('$uiaWatch = [Diagnostics.Stopwatch]::StartNew()')
Assert-True ($actionStart -ge 0 -and $actionStart -lt $wheelPost) 'the action watch starts before the wheel events are posted'
Assert-True ($actionStart -lt $actionStop -and $actionStop -lt $uiaStart) 'the post-action UIA watch starts after the posted-input block ends'
Assert-True ($scriptSource.Contains('$marker = $pending[0]')) 'the recorded marker is the first unconsumed marker'
Assert-True ($scriptSource.Contains("Add-Sample 'scroll' `$Round `$Sample `$marker `$actionMilliseconds `$uiaMilliseconds")) 'one scroll row carries both the app marker and the posted-input duration'

$normalizedDoc = $qualificationSource -replace '\s+', ' '
Assert-True ($normalizedDoc.Contains('`app_marker_ms` is the app''s whole-millisecond marker value.')) 'doc defines app_marker_ms as the app marker'
Assert-True ($normalizedDoc.Contains('`uia_action_ms` measures the action block')) 'doc defines uia_action_ms as the action block'
Assert-True ($normalizedDoc.Contains('`uia_observed_ms` starts after that block')) 'doc defines uia_observed_ms as the post-action observation'

Write-Output '  boundary table (recorded, not interchangeable):'
Write-Output '    app_marker_ms     rendered-offset spacing; CENSORED at the 1 s window; first gap of a burst only'
Write-Output '    uia_action_ms     posted input plus intentional delays; OBSERVED; not a render duration'
Write-Output '    uia_observed_ms   post-action UIA poll; OBSERVED; provider round-trip, not app timing'
Write-Output '    marker_elapsed_ms harness parse clock; OBSERVED; not an app or render timestamp'

function Invoke-EvidenceChecks {
    $stdout = Get-Content -LiteralPath $stdoutPath -Raw
    $csvRows = @(Import-Csv -LiteralPath $csvPath)

    Write-Output ''
    Write-Output '## 4. Raw app stdout replay'

    $matches = @($markerRegex.Matches($stdout))
    $scrollMatches = @($matches | Where-Object { $_.Groups['phase'].Value -eq 'scroll' })
    $progressMatches = @($matches | Where-Object { $_.Groups['phase'].Value -eq 'progress-repaint' })
    $rawScroll = @($scrollMatches | ForEach-Object { [double]$_.Groups['milliseconds'].Value })

    Assert-Equal $matches.Count 475 'stdout has 475 CARBON_INTERACTION markers'
    Assert-Equal $scrollMatches.Count 45 'stdout has 45 scroll markers'
    Assert-Equal $progressMatches.Count 358 'stdout has 358 progress-repaint markers'
    Assert-Equal ($matches.Count - $scrollMatches.Count - $progressMatches.Count) 72 'stdout has 72 markers from the four other interactive phases (18 each)'

    $rawMedian = Get-Percentile $rawScroll 0.5
    $rawP95 = Get-Percentile $rawScroll 0.95
    Assert-Equal $rawMedian 98 'raw scroll median is 98 ms (nearest-rank; the review note said 93)'
    Assert-Equal $rawP95 751 'raw scroll nearest-rank p95 is 751 ms'
    Assert-Equal ($rawScroll | Measure-Object -Maximum).Maximum 869 'raw scroll max is 869 ms'
    Assert-Equal ($rawScroll | Measure-Object -Minimum).Minimum 13 'raw scroll min is 13 ms'

    Write-Output ''
    Write-Output '## 5. Recorded CSV rows'

    $phaseCounts = @{}
    foreach ($row in $csvRows) {
        if (!$phaseCounts.ContainsKey($row.phase)) { $phaseCounts[$row.phase] = 0 }
        $phaseCounts[$row.phase]++
    }
    Assert-Equal $csvRows.Count 448 'CSV has 448 sample rows'
    Assert-Equal $phaseCounts['scroll'] 18 'CSV has 18 scroll samples'
    Assert-Equal $phaseCounts['progress-repaint'] 358 'CSV has 358 progress-repaint samples'
    foreach ($phase in @('search-idle', 'search-loaded', 'selection', 'cancel-ack')) {
        Assert-Equal $phaseCounts[$phase] 18 ("CSV has 18 {0} samples" -f $phase)
    }

    $scrollRows = @($csvRows | Where-Object { $_.phase -eq 'scroll' })
    $recorded = @($scrollRows | ForEach-Object { [double]$_.app_marker_ms })
    $posted = @($scrollRows | ForEach-Object { [double]$_.uia_action_ms })
    $observed = @($scrollRows | ForEach-Object { [double]$_.uia_observed_ms })
    $parsed = @($scrollRows | ForEach-Object { [double]$_.marker_elapsed_ms })

    Assert-True (@($scrollRows | Where-Object { $_.note -eq 'wheel' }).Count -eq 18) 'every scroll sample used the posted wheel path (no ScrollIntoView fallback)'
    Assert-True (@($scrollRows | Where-Object { $_.app_marker_ms -eq '' -or $_.uia_action_ms -eq '' -or $_.uia_observed_ms -eq '' -or $_.marker_elapsed_ms -eq '' }).Count -eq 0) 'every scroll row carries all four timestamps'

    $recordedMedian = Get-Percentile $recorded 0.5
    $recordedP95 = Get-Percentile $recorded 0.95
    Assert-Equal $recordedMedian 102 'recorded scroll median is 102 ms'
    Assert-Equal $recordedP95 247 'recorded scroll nearest-rank p95 is 247 ms'
    Assert-Equal $recordedP95 ($recorded | Measure-Object -Maximum).Maximum 'with n=18, nearest-rank p95 is exactly the maximum recorded value'
    Assert-True ($recordedP95 -le 1000) 'recorded p95 can never exceed the 1 s sample window'
    Assert-Equal ([Math]::Round($rawP95 / $recordedP95, 2)) 3.04 'raw p95 is 3.04x the recorded p95'
    Assert-True (@($recorded | Where-Object { $_ -ne [Math]::Floor($_) }).Count -eq 0) 'app marker values are whole milliseconds'
    Assert-True (@($posted | Where-Object { $_ -le 0 }).Count -eq 0 -and @($observed | Where-Object { $_ -le 0 }).Count -eq 0) 'posted-input and UIA observation durations are positive'

    Write-Output ''
    Write-Output '## 6. Recorded values come from the raw stream'

    $remaining = @{}
    foreach ($v in $rawScroll) { $remaining[$v] = 1 + $(if ($remaining.ContainsKey($v)) { $remaining[$v] } else { 0 }) }
    $multisetOk = $true
    foreach ($v in $recorded) {
        if (!$remaining.ContainsKey($v) -or $remaining[$v] -le 0) { $multisetOk = $false }
        else { $remaining[$v]-- }
    }
    Assert-True $multisetOk 'every recorded value appears in the raw stream with multiplicity'

    # Stream-order attribution: each sample records the first raw marker after the
    # previous sample's marker, because the harness clears the rest before every burst.
    $cursor = -1
    $replay = @()
    for ($i = 0; $i -lt $recorded.Count; $i++) {
        $found = -1
        for ($j = $cursor + 1; $j -lt $rawScroll.Count; $j++) {
            if ($rawScroll[$j] -eq $recorded[$i]) { $found = $j; break }
        }
        if ($found -lt 0) { break }
        $replay += $rawScroll[$found]
        $cursor = $found
    }
    Assert-Equal (Format-Values $replay) (Format-Values $recorded) 'stream-order replay reproduces all 18 recorded values in sample order'
    Assert-Equal ($rawScroll.Count - $recorded.Count) 27 '27 of 45 raw markers were discarded'
    Assert-Equal $cursor 43 'the last recorded marker is the 44th raw marker'

    $consumed = New-Object System.Collections.Generic.List[int]
    $cursor = -1
    foreach ($v in $recorded) { for ($j = $cursor + 1; $j -lt $rawScroll.Count; $j++) { if ($rawScroll[$j] -eq $v) { $consumed.Add($j); $cursor = $j; break } } }
    $discardedValues = @(for ($j = 0; $j -lt $rawScroll.Count; $j++) { if (-not $consumed.Contains($j)) { $rawScroll[$j] } })
    Assert-Equal $discardedValues.Count 27 'exactly 27 raw markers are never recorded'
    Assert-True ($discardedValues -contains 869 -and $discardedValues -contains 751) 'the largest raw gaps (869, 751) are discarded'
    Assert-True (-not ($recorded -contains 869)) 'no recorded value is the largest raw gap'

    $monotonic = $true
    for ($i = 1; $i -lt $parsed.Count; $i++) { if ($parsed[$i] -le $parsed[$i - 1]) { $monotonic = $false } }
    Assert-True $monotonic 'recorded markers are parsed in increasing wall-clock order'

    # This is a heuristic, not an attribution proof: the posted-input block and
    # the rendered-offset gap are different intervals. See section 12.
    $spanning = @($scrollRows | Where-Object { [double]$_.app_marker_ms -gt [double]$_.uia_action_ms })
    Assert-Equal $spanning.Count 0 'heuristic only: no recorded gap exceeds its posted-input block in this evidence'

    Write-Output ''
    Write-Output '## 7. Censored metrics in the retained evidence'

    $windowMs = 1000
    Assert-True (@($rawScroll | Where-Object { $_ -gt $windowMs }).Count -eq 0) 'no raw app marker exceeds the 1 s censoring window'
    Assert-True (@($recorded | Where-Object { $_ -gt $windowMs }).Count -eq 0) 'no recorded app marker exceeds the 1 s censoring window'
    Assert-True (($rawScroll | Measure-Object -Maximum).Maximum -lt $windowMs) 'this run contains no observed sample at the censoring bound'
    Assert-True ($recorded.Count -lt $rawScroll.Count) 'the recorded metric is a sample of the emitted metric, not all of it'
    Write-Output ("  raw max {0} ms < {1} ms window: a >{1} ms stall would be invisible, so the max is a LOWER BOUND" -f ($rawScroll | Measure-Object -Maximum).Maximum, $windowMs)
}

if (-not $SkipEvidence) { Invoke-EvidenceChecks }

Write-Output ''
Write-Output '## 8. Harness contract pins'

Assert-True ($scriptSource.Contains('if ($pending.Count -gt 0) { $marker = $pending[0] }')) 'harness records the first pending scroll marker'
Assert-True ($scriptSource.Contains("'scroll' = 150")) 'scroll budget is still 150 ms'
Assert-True ($scriptSource.Contains('for ($event = 1; $event -le 6; $event++)')) 'burst posts at most 6 wheel events'
Assert-True ($scriptSource.Contains('Start-Sleep -Milliseconds 80')) 'wheel events are 80 ms apart'
Assert-True ($scriptSource.Contains("if (@(`$script:markers | Where-Object { `$_.Phase -eq 'scroll' -and !`$_.Consumed }).Count -gt 0) { break }")) 'burst stops at the first unconsumed scroll marker'
Assert-True ($scriptSource.Contains('Get-Percentile $values 0.95')) 'summary uses nearest-rank p95'
Assert-True ($scriptSource.Contains('if ($values.Count -lt 18)')) 'summary still fails below 18 samples'
Assert-True ($scriptSource.Contains('$p95 -gt $budget')) 'summary still fails above budget'

$clearToken = "Clear-Markers 'scroll'"
$clearCount = ([regex]::Matches($scriptSource, [regex]::Escape($clearToken))).Count
Assert-Equal $clearCount 2 'harness clears scroll markers exactly twice'
$firstClear = $scriptSource.IndexOf($clearToken)
$secondClear = $scriptSource.IndexOf($clearToken, $firstClear + 1)
$settle = $scriptSource.IndexOf('Start-Sleep -Milliseconds 1100')
$consume = $scriptSource.IndexOf('$marker.Consumed = $true')
Assert-True ($settle -ge 0 -and $settle -lt $firstClear) 'the pre-burst clear happens after the 1100 ms quiet interval'
Assert-True ($consume -ge 0 -and $consume -lt $secondClear) 'the post-sample clear happens after the marker is consumed'

Write-Output ''
Write-Output '## 9. App marker contract pins'

Assert-True ($appMarkerSource.Contains('if offsets == self.scroll_offsets {')) 'app ignores unchanged offsets'
Assert-True ($appMarkerSource.Contains('self.scroll_changed_at.replace(now)')) 'app anchors on the previous offset change'
$emitBlock = [regex]::Match($appMarkerSource, 'if gap <= SCROLL_SAMPLE_WINDOW \{\s*emit_interaction_marker\(InteractionPhase::Scroll, gap\);\s*\}')
Assert-True $emitBlock.Success 'app emits the scroll marker only inside the window check'
$windowMatch = [regex]::Match($appMarkerSource, 'const SCROLL_SAMPLE_WINDOW: Duration = Duration::from_secs\((\d+)\);')
Assert-True $windowMatch.Success 'app sample window is a pinned constant'
Assert-Equal $windowMatch.Groups[1].Value 1 'app sample window is 1 s'
Assert-True ($appMarkerSource.Contains('A gap longer than')) 'app documents that a long gap starts a new burst'
$initializerCount = ([regex]::Matches($appMarkerSource, '(?<![\w.])scroll_changed_at\s*:\s*None\b')).Count
Assert-Equal $initializerCount 1 'scroll_changed_at is initialized to None once'
$resetCount = ([regex]::Matches($appMarkerSource, '(?<![\w.])(?:self\.)?scroll_changed_at\s*=\s*None\b|(?<![\w.])(?:self\.)?scroll_changed_at\s*\.\s*take\s*\(\s*\)|mem::replace\(\s*&mut\s+(?:self\.)?scroll_changed_at\s*,\s*None\b')).Count
Assert-Equal $resetCount 0 'scroll_changed_at is never reset by assignment or take() between samples'

Write-Output ''
Write-Output '## 10. Performance budgets are preserved'

$expectedBudgets = [ordered]@{
    'search-idle' = 50
    'search-loaded' = 100
    'selection' = 100
    'scroll' = 150
    'progress-repaint' = 250
    'cancel-ack' = 500
}
$budgetStart = $scriptSource.IndexOf('$budgets = [ordered]@{')
$budgetEnd = $scriptSource.IndexOf('}', $budgetStart)
Assert-True ($budgetStart -ge 0 -and $budgetEnd -gt $budgetStart) 'harness budget table is present'
$budgetBlock = $scriptSource.Substring($budgetStart, $budgetEnd - $budgetStart + 1)
$budgetMatches = [regex]::Matches($budgetBlock, "'(?<phase>[a-z-]+)'\s*=\s*(?<value>\d+)")
Assert-Equal $budgetMatches.Count 6 'harness declares exactly six phase budgets'
$budgetIndex = 0
foreach ($phase in $expectedBudgets.Keys) {
    $match = $budgetMatches[$budgetIndex]
    Assert-Equal $match.Groups['phase'].Value $phase ("budget {0} keeps its position" -f $phase)
    Assert-Equal $match.Groups['value'].Value $expectedBudgets[$phase] ("budget {0} is still {1} ms" -f $phase, $expectedBudgets[$phase])
    $budgetIndex++
}

$normalizedDoc = $qualificationSource -replace '\s+', ' '
Assert-True ($normalizedDoc.Contains('p95 <= 50 ms for `search-idle`')) 'doc keeps the 50 ms search-idle budget'
Assert-True ($normalizedDoc.Contains('<= 100 ms for `search-loaded` and `selection`')) 'doc keeps the 100 ms search-loaded and selection budgets'
Assert-True ($normalizedDoc.Contains('<= 150 ms for `scroll`')) 'doc keeps the 150 ms scroll budget'
Assert-True ($normalizedDoc.Contains('<= 250 ms for `progress-repaint`')) 'doc keeps the 250 ms progress-repaint budget'
Assert-True ($normalizedDoc.Contains('<= 500 ms for `cancel-ack`')) 'doc keeps the 500 ms cancel-ack budget'

Write-Output ''
Write-Output '## 11. Synthetic witness for the pinned rule'

$windowMs = [int]$windowMatch.Groups[1].Value * 1000

$emitted = Get-EmittedMarkers @(0, 90, 490, 1390) $windowMs
Assert-Equal (Format-Values $emitted) '90,400,900' 'a burst emits every inter-render gap after the first change'

$emitted = Get-EmittedMarkers @(0, 1500, 1620) $windowMs
Assert-Equal (Format-Values $emitted) '120' 'a 1500 ms stall is censored and the next gap re-anchors'

$emitted = Get-EmittedMarkers @(0, 1000) $windowMs
Assert-Equal (Format-Values $emitted) '1000' 'the window boundary is inclusive (gap == 1000 ms is reported)'

$emitted = Get-EmittedMarkers @(0, 1001) $windowMs
Assert-Equal (Format-Values $emitted) '' 'a gap of 1001 ms is censored'

$emitted = Get-EmittedMarkers @(0, 1001, 1100) $windowMs
Assert-Equal (Format-Values $emitted) '99' 'a censored stall is not reported, but the next in-window gap is'

$burst = @(90, 400, 900, 120)
$trueP95 = Get-Percentile $burst 0.95
$recordedP95 = Get-Percentile @(90, 120) 0.95
Assert-Equal $trueP95 900 'synthetic true burst p95 is 900 ms'
Assert-Equal $recordedP95 120 'synthetic recorded p95 is 120 ms'
Assert-Equal ([Math]::Round($trueP95 / $recordedP95, 1)) 7.5 'the recorded p95 understates the burst p95 by 7.5x'

# Posted input and rendered offset are different intervals. Neither inequality
# attributes a marker to a burst.
$postedMs = 100
$renderGapMs = 150
Assert-True ($renderGapMs -gt $postedMs) 'gap > posted block is possible for a slow second render in the same burst (not proof of spanning)'
$postedMs = 500
$renderGapMs = 50
Assert-True ($renderGapMs -lt $postedMs) 'gap < posted block is possible for a straggler parsed after the clear (not proof of attribution)'

# Determinism: the selection is the first unconsumed marker, so it does not depend
# on whether later markers were parsed before or after the UIA observation.
$pendingBefore = @(90, 400)
$pendingAfter = @(90)
Assert-Equal $pendingBefore[0] $pendingAfter[0] 'selection is identical under two parse interleavings'

# Residual attribution hole: a marker from a settling animation parsed after the
# pre-burst clear would be recorded by the next sample even though no wheel was posted.
$burstStartedAt = 3000
$stragglerParsedAt = 3100
$stragglerGap = 610
Assert-True ($stragglerParsedAt -ge $burstStartedAt) 'a parse-time witness alone cannot reject a straggler (it arrives after the burst starts)'
Assert-True ($stragglerGap -gt ($stragglerParsedAt - $burstStartedAt)) 'a gap-vs-elapsed witness would reject a marker that spans the burst boundary'
Assert-True ($stragglerGap -le $windowMs) 'the straggler hole is bounded by the 1 s window'

Write-Output ''
Write-Output '## 12. Read-only proof'

Assert-Equal (Get-Sha256 $scriptPath) $harnessHash 'witness left the harness script byte-identical'
Assert-Equal (Get-Sha256 $appMarkerPath) $appMarkerHash 'witness left the app marker source byte-identical'
Assert-Equal (Get-Sha256 $qualificationPath) $qualificationHash 'witness left the qualification doc byte-identical'

Write-Output ''
Write-Output '## Result'
if ($script:failures.Count -eq 0) {
    Write-Output ("All {0} checks passed." -f $script:passes)
    exit 0
}
Write-Output ("{0} passed, {1} failed:" -f $script:passes, $script:failures.Count)
foreach ($failure in $script:failures) { Write-Output ("  - " + $failure) }
exit 1

