#requires -Version 7.3
# Optional Windows debug UIA timing probe, one sample. From a fresh pwsh process:
# pwsh -NoProfile -File scripts/check-gpui-saved-server-timing.ps1 -Executable target/debug/carbon-desktop-gpui.exe
# A stopwatch cannot interrupt a blocked synchronous UIA call. For a hard limit,
# set timeout-minutes on the dedicated CI step, or have the parent wait for this
# pwsh process with WaitForExit(...) and call Kill($true) on it on timeout.
# Discard timed-out runs. Forced termination may leave the temporary fixture.
# No timing gate, physical presentation, background timing or packaged-build evidence.
# Untimed geometry on a Windows host already using the desired DPI:
# pwsh -NoProfile -File scripts/check-gpui-saved-server-timing.ps1 -Executable target/debug/carbon-desktop-gpui.exe -GeometryWidth 480 -ExpectedDpi 96
# pwsh -NoProfile -File scripts/check-gpui-saved-server-timing.ps1 -Executable target/debug/carbon-desktop-gpui.exe -GeometryWidth 330 -ExpectedDpi 120
# Each width can be run with either expected DPI. ExpectedDpi only labels the
# result. Hosted Windows may report 96 DPI for every request. Use a host that
# already reports 120 DPI for that cell of the matrix.
# Add -WarmArm eager or -WarmArm leaf to a 96 DPI geometry command to exercise
# an already painted popup via UIA ScrollItem. Use -RowCount 100 or 1000.
# Add -MeasureWarmScroll to time the three matched reveals after eager warmup.
# -QualifyWarmRaster adds foreground keys and in-memory popup crop receipts.
# Run only on the dedicated hosted Windows qualification workflow.
param(
    [Parameter(Mandatory)][string]$Executable,
    [ValidateSet(100, 1000)][int]$RowCount = 100,
    [ValidateSet('svg', 'canvas')][string]$ServerMark = 'svg',
    [ValidateSet(330, 480)][int]$GeometryWidth,
    [ValidateSet(96, 120)][int]$ExpectedDpi,
    [ValidateSet('eager', 'leaf')][string]$WarmArm,
    [switch]$MeasureWarmScroll,
    [switch]$QualifyWarmRaster,
    [switch]$ReadWarmLiveFrame
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function New-ServerSample {
    # Mirror the 100-row HomeTargets test. Fresh v4 identities, fixed display data.
    $rows = foreach ($i in ($RowCount - 1)..0) {
        [ordered]@{
            id = [guid]::NewGuid().ToString()
            name = if ($i -eq 7) { 'Mango patch' } else { 'Saved server {0:D3}' -f $i }
            address = if ($i -eq 42) { 'mango.example.net:25565' } else { 'server-{0:D3}.example.net:25565' -f $i }
        }
    }
    $current = $RowCount - 51
    if ($GeometryWidth) {
        $rows[0].name = 'Oak'
        $rows[1].name = 'Geometry North Ridge Long Display Name With Several Extra Words To Truncate'
        $rows[1].address = 'long-geometry-witness.north-ridge.example.net:25565'
        $rows[2].name = 'Geometry current'
        $rows[$RowCount - 1].name = 'Geometry tail'
        $current = 2
    }
    $sample = [ordered]@{ revision = [guid]::NewGuid().ToString()
        selected = @{ kind = 'server'; id = $rows[$current].id }; destinations = $rows }
    if ($QualifyWarmRaster) { $sample['world_labels'] = @{ Cove = 'Cove witness' } }
    $sample
}

# Import only the existing definitions, never the correctness script's test body.
# Same AST-based reuse as test-uia-invokable-wait.ps1.
function Import-SwitcherHelpers {
    $tokens = $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile(
        (Join-Path $PSScriptRoot 'check-gpui-uia.ps1'), [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw $errors[0] }
    $native = $ast.Find({ param($n)
        $n -is [System.Management.Automation.Language.StringConstantExpressionAst] -and
            $n.Value.Contains('public static class GpuiTestWindows {')
    }, $true)
    Add-Type -TypeDefinition $native.Value
    foreach ($name in ('Wait-Value Named-Control Window-For Window-ForPrefix Invoke-Control Open-Popup ' +
            'Set-Value Read-Value Select-Control Find-Control Find-ControlPrefix Find-Tab Select-Surface ' +
            'Get-OwnedPopup Open-HomeSwitcher').Split(' ')) {
        $definition = $ast.Find({ param($n)
            $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name
        }, $true)
        . ([scriptblock]::Create($definition.Extent.Text))
    }
}

# Wait-Value records only the total. This variant also keeps each query's cost so
# a boundary can tell one slow UIA call apart from many 120 ms polls.
function Wait-Measured([scriptblock]$Query, [string]$ErrorText) {
    $costs = [System.Collections.Generic.List[double]]::new()
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    do {
        $one = [Diagnostics.Stopwatch]::StartNew()
        $value = & $Query
        $costs.Add($one.Elapsed.TotalMilliseconds)
        if ($null -ne $value -and $value -ne $false) {
            return [pscustomobject]@{ Value = $value; QueryMs = $costs.ToArray(); ElapsedMs = $elapsed.Elapsed.TotalMilliseconds }
        }
        Start-Sleep -Milliseconds 120
    } while ($elapsed.ElapsedMilliseconds -lt 12000)
    throw $ErrorText
}

function Assert-SearchFocus {
    if ($searchProcess.HasExited -or ![GpuiTestWindows]::HasProcess($opened.Hwnd, $searchProcess.Id) -or
        $edit.Current.ProcessId -ne $searchProcess.Id -or !$edit.Current.HasKeyboardFocus) {
        throw 'Lost the disposable popup or search focus.'
    }
}

function Read-ServerRows {
    foreach ($row in $opened.Element.FindAll($scope::Descendants, $radios)) {
        $name = $row.Current.Name
        if ($name -cmatch '^(Saved server |Mango patch,)' -or
            ($GeometryWidth -and $name -cmatch '^(Oak,|Geometry )')) { $name }
    }
}

function Assert-OriginalRows([string]$Stage = 'baseline', [switch]$WaitForReady) {
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    do {
        $queryEmpty = (Read-Value $edit) -ceq ''
        $actual = @(Read-ServerRows)
        $common = [math]::Min($actual.Count, $all.Count)
        $mismatch = -1
        for ($position = 0; $position -lt $common; $position++) {
            if ($actual[$position] -cne $all[$position]) {
                $mismatch = $position
                break
            }
        }
        if ($mismatch -lt 0 -and $actual.Count -ne $all.Count) { $mismatch = $common }
        $hashMatches = (Get-FileHash -LiteralPath $targets).Hash -ceq $targetsHashBefore
        if ($hashMatches -and $queryEmpty -and $mismatch -lt 0) { return }
        # A changed file is never a readiness condition. Only the deferred UIA
        # snapshot may settle, and only at the explicitly untimed boundaries.
        if (!$hashMatches -or !$WaitForReady -or $deadline.ElapsedMilliseconds -ge 12000) { break }
        Start-Sleep -Milliseconds 120
    } while ($true)
    $current = @(for ($position = 0; $position -lt $actual.Count; $position++) {
        if ($actual[$position] -clike '*, current') { $position }
    })
    $expectedCurrent = @(for ($position = 0; $position -lt $all.Count; $position++) {
        if ($all[$position] -clike '*, current') { $position }
    })
    throw ('Saved-server fixture state differed. ' + ([ordered]@{
        stage = $Stage; query_empty = $queryEmpty; targets_hash_matches = $hashMatches
        expected_rows = $all.Count; actual_rows = $actual.Count; first_mismatch = $mismatch
        current_label_count = $current.Count; current_labels_match = ($current -join ',') -ceq ($expectedCurrent -join ',')
    } | ConvertTo-Json -Compress))
}

# These sample points are outside the measured reopen. Geometry describes the
# UIA controls relative to the popup, not the rendered icon pixels.
function Read-ControlWitness($Control, $PopupBounds, [switch]$Radio) {
    if ($null -eq $Control) { throw 'Missing UIA control for mark comparison.' }
    $current = $Control.Current
    $rectangle = $current.BoundingRectangle
    $selected = if ($Radio) {
        if ($current.ControlType -ne [System.Windows.Automation.ControlType]::RadioButton) {
            throw 'Invalid saved-server radio witness.'
        }
        $Control.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected
    }
    [ordered]@{
        name = $current.Name
        selected = $selected
        focused = $current.HasKeyboardFocus
        offscreen = $current.IsOffscreen
        popup_relative_uia_px = if (!$rectangle.IsEmpty) {
            @(($rectangle.X - $PopupBounds.X), ($rectangle.Y - $PopupBounds.Y), $rectangle.Width, $rectangle.Height)
        }
    }
}

function Join-WarmRevealTiming($Frames, $Reveals, $Observations) {
    $timedFrames = @($Frames | Where-Object { $_.PSObject.Properties['timing'] })
    $next = 0
    for ($route = 0; $route -lt $Observations.Count; $route++) {
        $observation = $Observations[$route]
        $uia = $Reveals[$route].popup_relative_uia_px
        $matched = $null
        while ($next -lt $timedFrames.Count) {
            $frame = $timedFrames[$next++]
            if ($frame.first -or !$frame.predicted -or !$frame.pixel_edges_match -or !$frame.timing.adapter_applied) { continue }
            $edge = $frame.shell_edges[$observation.index]
            $left = [math]::Max($edge[0], $frame.clip_origin[0])
            $top = [math]::Max($edge[1], $frame.clip_origin[1])
            $right = [math]::Min($edge[2], ($frame.clip_origin[0] + $frame.viewport[0]))
            $bottom = [math]::Min($edge[3], ($frame.clip_origin[1] + $frame.viewport[1]))
            if ($right -gt $left -and $bottom -gt $top -and
                ((@($left, $top, ($right - $left), ($bottom - $top)) -join ',') -ceq (($uia) -join ','))) {
                $matched = $frame
                break
            }
        }
        if (!$matched) { throw "No active-adapter warm frame matched reveal $route of row $($observation.index)." }
        $phases = $matched.timing.phases_ns
        $previous = -1
        foreach ($key in 'request_start', 'request_end', 'prepaint_start', 'prepaint_end',
                'child_paint_start', 'child_paint_end', 'tree_start', 'tree_end', 'adapter_start', 'adapter_end') {
            $point = $phases.PSObject.Properties[$key]
            if (!$point -or $null -eq $point.Value -or $point.Value -lt $previous) { throw "Missing or out-of-order warm phase $key." }
            $previous = $point.Value
        }
        [ordered]@{
            index = $observation.index; offset_y = $matched.offset_y; bodies = $matched.bodies
            tree_nodes = $matched.timing.tree_nodes
            phases_ns = [ordered]@{
                request_layout = $phases.request_end - $phases.request_start
                layout_gap = $phases.prepaint_start - $phases.request_end
                prepaint = $phases.prepaint_end - $phases.prepaint_start
                layout_through_prepaint = $phases.prepaint_end - $phases.request_start
                child_paint_and_semantic_collection = $phases.child_paint_end - $phases.child_paint_start
                tree_prepare = $phases.tree_end - $phases.tree_start
                adapter_wait = $phases.adapter_start - $phases.tree_end
                adapter_update_and_events = $phases.adapter_end - $phases.adapter_start
            }
            external = $observation
        }
    }
}

if (!$IsWindows) { throw 'This probe requires Windows UI Automation.' }
$exe = Get-Item -LiteralPath $Executable
if ($exe.Name -ne 'carbon-desktop-gpui.exe' -or $exe.Directory.Name -ne 'debug') {
    throw 'Supply the debug/carbon-desktop-gpui.exe build.'
}
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
. Import-SwitcherHelpers
Add-Type -Name Display -Namespace ServerTiming -MemberDefinition '
    [System.Runtime.InteropServices.DllImport("user32.dll")] public static extern uint GetDpiForWindow(System.IntPtr window);'
$uia = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$everything = [System.Windows.Automation.Condition]::TrueCondition
$radios = [System.Windows.Automation.PropertyCondition]::new(
    $uia::ControlTypeProperty, [System.Windows.Automation.ControlType]::RadioButton)
$traceEnabled = !$GeometryWidth -and $env:CARBON_RESPONSIVENESS -ceq '1'
if ($WarmArm -and (!$GeometryWidth -or $ExpectedDpi -ne 96)) { throw 'Warm scroll requires GeometryWidth and ExpectedDpi 96.' }
if ($MeasureWarmScroll -and !$WarmArm) { throw 'MeasureWarmScroll requires an explicit warm arm.' }
if ($QualifyWarmRaster -or $ReadWarmLiveFrame) {
    if (!$WarmArm -or $RowCount -ne 1000 -or $MeasureWarmScroll -or
        ($QualifyWarmRaster -and $ReadWarmLiveFrame) -or
        $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
        $env:GITHUB_REPOSITORY -cne 'carbon-mine/carbon-desktop' -or
        $env:GITHUB_REF -cne 'refs/heads/codex/cdesk131-raster-keyboard-evidence' -or
        $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or
        $env:GPUI_DISABLE_DIRECT_COMPOSITION -cne '1') {
        throw 'Native raster/keyboard qualification needs an untimed 1000-row warm arm on the dedicated hosted Windows renderer.'
    }
    . (Join-Path $PSScriptRoot 'check-gpui-saved-server-raster.ps1')
}
if ($ReadWarmLiveFrame) {
    . (Join-Path $PSScriptRoot 'check-gpui-saved-server-live-frame.ps1')
    Initialize-WarmFrameReader
}
if ($GeometryWidth -and ((!$WarmArm -and $RowCount -ne 100) -or $ServerMark -ne 'svg')) { throw 'The untimed geometry witness uses SVG and 100 rows unless a warm arm is requested.' }
if ($ExpectedDpi -and !$GeometryWidth) { throw 'ExpectedDpi applies only to the geometry witness.' }
if ($ServerMark -eq 'canvas' -and !$traceEnabled) { throw 'The Canvas experiment requires CARBON_RESPONSIVENESS=1.' }
$work = [IO.Directory]::CreateTempSubdirectory('carbon-server-timing-').FullName
$app = $null
$output = $null
try {
    $root = Join-Path $work 'default'
    $ready = Join-Path $work 'ready'
    $start = [Diagnostics.ProcessStartInfo]::new($exe.FullName)
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true # Keep launcher markers out of the JSON result.
    $start.EnvironmentVariables['TEMP'] = $start.EnvironmentVariables['TMP'] = $work
    $start.EnvironmentVariables['CARBON_EXPERIMENT_SERVER_MARK_CANVAS'] = if ($ServerMark -eq 'canvas') { '1' } else { '0' }
    [void]$start.EnvironmentVariables.Remove('CARBON_EXPERIMENT_SAVED_SERVER_GEOMETRY')
    [void]$start.EnvironmentVariables.Remove('CARBON_EXPERIMENT_SAVED_SERVER_WARM_SCROLL')
    [void]$start.EnvironmentVariables.Remove('CARBON_EXPERIMENT_SAVED_SERVER_WARM_TIMING')
    [void]$start.EnvironmentVariables.Remove('CARBON_EXPERIMENT_SAVED_SERVER_RASTER_GEOMETRY')
    if ($GeometryWidth) {
        $start.EnvironmentVariables['CARBON_EXPERIMENT_SAVED_SERVER_GEOMETRY'] = [string]$GeometryWidth
        $start.EnvironmentVariables['CARBON_RESPONSIVENESS'] = '0'
    }
    if ($WarmArm) { $start.EnvironmentVariables['CARBON_EXPERIMENT_SAVED_SERVER_WARM_SCROLL'] = $WarmArm }
    if ($MeasureWarmScroll) { $start.EnvironmentVariables['CARBON_EXPERIMENT_SAVED_SERVER_WARM_TIMING'] = '1' }
    if ($QualifyWarmRaster -or $ReadWarmLiveFrame) { $start.EnvironmentVariables['CARBON_EXPERIMENT_SAVED_SERVER_RASTER_GEOMETRY'] = '1' }
    foreach ($arg in '--fixture-root', $root, '--seed-fixtures', 'default', '--seed-only') {
        $start.ArgumentList.Add($arg)
    }
    $app = [Diagnostics.Process]::Start($start)
    $app.BeginOutputReadLine()
    if (!$app.WaitForExit(30000) -or $app.ExitCode) { throw 'The disposable default seed failed.' }
    $personal = Join-Path $root 'personal'
    $mixedName = 'Targets · mixed'
    $library = Get-Content -Raw -LiteralPath (Join-Path $personal 'profiles.json') | ConvertFrom-Json
    $profile = @($library.profiles | Where-Object name -CEQ $mixedName)
    if ($profile.Count -ne 1) { throw 'Expected one seeded mixed instance.' }
    $targets = Join-Path $personal "targets-$([guid]$profile[0].id).json"
    if (!(Test-Path -LiteralPath $targets -PathType Leaf)) { throw 'Missing seeded targets.' }
    $sample = New-ServerSample
    $all = foreach ($row in $sample.destinations) {
        "$($row.name), $($row.address)" + $(if ($row.id -eq $sample.selected.id) { ', current' })
    }
    [IO.File]::WriteAllText($targets, ($sample | ConvertTo-Json -Depth 5 -Compress))
    [IO.File]::WriteAllText((Join-Path $personal 'library-mode.json'), '{"version":1,"mode":"instances"}')
    if ($QualifyWarmRaster -or $ReadWarmLiveFrame) {
        [IO.File]::WriteAllText((Join-Path $root 'shell-appearance.json'), '"dark"')
    }
    $targetsHashBefore = (Get-FileHash -LiteralPath $targets).Hash
    $start.ArgumentList.Clear()
    foreach ($arg in '--fixture-root', $root, '--ready-file', $ready) { $start.ArgumentList.Add($arg) }
    $app = $searchProcess = [Diagnostics.Process]::Start($start)
    if ($ReadWarmLiveFrame) {
        $liveReader = [ServerTiming.WarmFrameReader]::new($app.StandardOutput)
    } elseif ($traceEnabled -or $GeometryWidth) {
        $output = $app.StandardOutput.ReadToEndAsync()
    } else {
        $app.BeginOutputReadLine()
    }
    [void](Wait-Value { (Test-Path -LiteralPath $ready) -and
        ([IO.File]::ReadAllText($ready) -match '^CARBON_LIBRARY_READY \d+') } 'Missing ready marker.')
    $searchMain = Wait-Value { Window-ForPrefix $searchProcess 'Carbon Desktop' } 'Missing fixture window.'
    Select-Surface $searchMain 'Home'
    $openNumber = 1
    $opened = Open-HomeSwitcher
    $mixed = Wait-Value { Find-ControlPrefix $opened.Element "$mixedName," 'RadioButton' } 'Missing mixed instance.'
    if ($mixed.Current.Name -cnotlike '*, current') {
        Select-Control $mixed
        [void](Wait-Value { ![GpuiTestWindows]::IsWindow($opened.Hwnd) } 'Instance choice did not close the popup.')
        $opened = Open-HomeSwitcher
        $openNumber++
    }
    $edit = Wait-Value { Named-Control $opened.Element 'Search saved servers' } 'Missing search.'
    if ($ReadWarmLiveFrame) {
        try {
            Assert-OriginalRows 'live-frame-initial' -WaitForReady
            $proof = Invoke-WarmLiveFrameReceipt $liveReader
            Assert-WarmLiveStreamActive $liveReader
            $app.Kill()
            if (!$app.WaitForExit(5000) -or !$liveReader.Completion.Wait(1000) -or !$liveReader.Lines.IsEmpty) {
                Stop-WarmRaster 'live-frame-late-or-incomplete-stream'
            }
        } catch {
            $reason = Read-WarmRasterFailure 'live-frame' $_
            @{ reason = $reason } | ConvertTo-Json -Compress
            exit 1
        }
        $proof | ConvertTo-Json -Depth 3 -Compress
        if (!$proof.all_invalid_rows_disjoint_in_earlier_frame) { throw 'Earlier shell frame did not account for every invalid cached row.' }
        return
    }
    if ($WarmArm) {
        Assert-OriginalRows 'warm-initial' -WaitForReady
        $dpi = [ServerTiming.Display]::GetDpiForWindow($opened.Hwnd)
        if ($dpi -ne 96) { throw "Warm scroll requires the hosted 96 DPI context, observed $dpi DPI." }
        $popupBounds = $opened.Element.Current.BoundingRectangle
        $observations = [System.Collections.Generic.List[object]]::new()
        $reveal = @(
            foreach ($route in 0..2) {
                $index = if ($route -eq 1) { 0 } else { $RowCount - 1 }
                $row = Named-Control $opened.Element $all[$index]
                $pattern = $row.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern)
                if ($MeasureWarmScroll) {
                    $beforeRevealBounds = $row.Current.BoundingRectangle
                    if ($beforeRevealBounds.Width -gt 0 -and $beforeRevealBounds.Height -gt 0 -and
                        $popupBounds.IntersectsWith($beforeRevealBounds)) {
                        throw "Warm timing requires row $index to be outside the viewport before its reveal."
                    }
                    $watch = [Diagnostics.Stopwatch]::StartNew()
                }
                $pattern.ScrollIntoView()
                if ($MeasureWarmScroll) { $actionMs = $watch.Elapsed.TotalMilliseconds }
                $readVisible = {
                    $candidate = Named-Control $opened.Element $all[$index]
                    if ($candidate) {
                        $rect = $candidate.Current.BoundingRectangle
                        if ($rect.Width -gt 0 -and $rect.Height -gt 0 -and $popupBounds.IntersectsWith($rect)) { $candidate }
                    }
                }
                if ($MeasureWarmScroll) {
                    $measured = Wait-Measured $readVisible "Saved-server row $index did not reveal."
                    $elapsed = $watch.Elapsed.TotalMilliseconds
                    $visible = $measured.Value
                    $observations.Add([ordered]@{
                        index = $index; scroll_item_call_ms = $actionMs; action_to_uia_visible_ms = $elapsed
                        after_call_ms = $elapsed - $actionMs; polls = $measured.QueryMs.Count; query_ms = $measured.QueryMs
                        poll_sleep_ms = 120
                    })
                } else {
                    $visible = Wait-Value $readVisible "Saved-server row $index did not reveal."
                }
                Read-ControlWitness $visible $popupBounds -Radio
                Assert-OriginalRows "warm-post-reveal-${route}-row-$index"
            }
        )
        $edit.SetFocus()
        Set-Value $edit 'no-such-server-probe'
        [void](Wait-Value {
            if ($edit.Current.HasKeyboardFocus -and (Read-Value $edit) -ceq 'no-such-server-probe' -and
                @(Read-ServerRows).Count -eq 0 -and (Named-Control $opened.Element "No saved servers match 'no-such-server-probe'.")) { $true }
        } 'The warm arm did not fall back to normal empty search.')
        Set-Value $edit ''
        Assert-OriginalRows 'warm-search-cleared' -WaitForReady
        $orderedRows = @(Read-ServerRows)
        $uiaDescendants = $opened.Element.FindAll($scope::Descendants, $everything).Count
        $qualification = if ($QualifyWarmRaster) {
            Assert-WarmRasterOwner $opened
            [GpuiTestWindows]::Close($opened.Hwnd)
            [void](Wait-Value { ![GpuiTestWindows]::IsWindow($opened.Hwnd) } 'The warm preflight popup did not close.')
            $opened = Open-HomeSwitcher
            $edit = Wait-Value { Named-Control $opened.Element 'Search saved servers' } 'Missing raster search anchor.'
            Assert-OriginalRows 'raster-initial' -WaitForReady
            Invoke-WarmRasterKeyboard
        }
        $app.Kill()
        if (!$app.WaitForExit(5000) -or !$output.Wait(1000)) { throw 'The warm process or its output did not finish.' }
        $frames = @(
            foreach ($line in ($output.Result -split '\r?\n')) {
                if ($line -cmatch '^CARBON_SAVED_SERVER_WARM_SCROLL (.+)$') { $Matches[1] | ConvertFrom-Json }
            }
        )
        if ($QualifyWarmRaster) {
            Confirm-WarmRasterGeometry $qualification $frames
            foreach ($frame in $frames) { $frame.PSObject.Properties.Remove('raster_window') }
            [void]$qualification.Remove('native_window')
        }
        $timingRoutes = $null
        $timingError = $null
        if ($MeasureWarmScroll) {
            try { $timingRoutes = @(Join-WarmRevealTiming $frames $reveal $observations) }
            catch { $timingError = $_ }
        }
        # Record failures before exiting so a geometry mismatch cannot be lost
        # with the disposable fixture.
        $report = [ordered]@{
            probe = 'warm-svg'
            scope = if ($QualifyWarmRaster) {
                'Warm shell preflight, settled native popup pixels and physical keyboard selection on a disposable Windows host.'
            } elseif ($MeasureWarmScroll) {
                'Matched warm scroll layout, semantic publication and UIA polling. Native Tab traversal, activation and raster parity pending.'
            } else {
                'Warm scroll, UIA reveal and search focus. Native Tab traversal, activation, raster parity and phase timing pending.'
            }
            exe_sha256 = (Get-FileHash -LiteralPath $exe.FullName).Hash
            dpi = $dpi; requested_width = $GeometryWidth; arm = $WarmArm; rows = $RowCount
            frames = $frames; reveals = $reveal
            ordered_rows = $orderedRows; uia_descendants = $uiaDescendants
            timed = $MeasureWarmScroll.IsPresent; timing_routes = $timingRoutes
            timing_error = if ($timingError) { $timingError.Exception.Message }
        }
        if ($QualifyWarmRaster) { $report['qualification'] = $qualification }
        $report | ConvertTo-Json -Depth 8
        if ($frames.Count -lt 4 -or !$frames[0].first -or $frames[0].bodies -ne $RowCount -or
            @($frames | Where-Object { $_.arm -ne $WarmArm -or $_.rows -ne $RowCount -or
                    $_.client[0] -ne $GeometryWidth -or $_.failed -or
                    $_.overlap -or ($_.predicted -and !$_.pixel_edges_match) }).Count -ne 0) {
            throw 'Missing warm frames, initial eager rows or exact offscreen shell geometry.'
        }
        $reduced = @($frames | Where-Object { $_.bodies -lt $RowCount -and $_.pixel_edges_match })
        if (($WarmArm -eq 'leaf' -and !$reduced.Count) -or ($WarmArm -eq 'eager' -and $reduced.Count)) {
            throw 'Unexpected warm placeholder coverage.'
        }
        if ($timingError) { throw $timingError }
        return
    }
    if ($GeometryWidth) {
        Assert-OriginalRows
        $dpi = [ServerTiming.Display]::GetDpiForWindow($opened.Hwnd)
        if (!$dpi) { throw 'The disposable popup did not report a DPI.' }
        $popupBounds = $opened.Element.Current.BoundingRectangle
        $semantic = @(
            foreach ($index in 0, 1, 2, 99) {
                Read-ControlWitness (Named-Control $opened.Element $all[$index]) $popupBounds -Radio
            }
        )
        $tail = Named-Control $opened.Element $all[99]
        $tailRect = $tail.Current.BoundingRectangle
        $tailIntersects = $tailRect.Width -gt 0 -and $tailRect.Height -gt 0 -and $popupBounds.IntersectsWith($tailRect)
        if ($semantic.Count -ne 4 -or $semantic[0].selected -or $semantic[1].selected -or
            !$semantic[2].selected -or $semantic[3].selected -or $tailIntersects) {
            throw 'Expected four radios, only index 2 selected and the tail initially offscreen.'
        }
        $tail.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
        [void](Wait-Value {
            $row = Named-Control $opened.Element $all[99]
            if ($row) {
                $rect = $row.Current.BoundingRectangle
                if ($rect.Width -gt 0 -and $rect.Height -gt 0 -and $popupBounds.IntersectsWith($rect)) { $row }
            }
        } 'The offscreen tail did not reveal through UIA ScrollItem.')
        $tailRevealed = Read-ControlWitness (Named-Control $opened.Element $all[99]) $popupBounds -Radio
        Assert-OriginalRows
        $app.Kill()
        if (!$app.WaitForExit(5000) -or !$output.Wait(1000)) { throw 'The geometry process or its output did not finish.' }
        $captures = @(
            foreach ($line in ($output.Result -split '\r?\n')) {
                if ($line -cmatch '^CARBON_SAVED_SERVER_GEOMETRY (.+)$') { $Matches[1] | ConvertFrom-Json }
            }
        )
        if ($captures.Count -ne 1 -or $captures[0].requested_width -ne $GeometryWidth -or
            [math]::Abs($captures[0].scale - $dpi / 96.0) -gt 0.01 -or
            $captures[0].client_size[0] -le 0 -or $captures[0].scroll_viewport[2] -le 0 -or
            (($captures[0].rows | ForEach-Object index) -join ',') -cne '0,1,2,99') {
            throw 'Missing or invalid eager geometry record for this fixture.'
        }
        foreach ($row in $captures[0].rows) {
            if ($row.row[2] -le 0 -or $row.row[3] -le 0 -or $row.body[2] -le 0 -or
                $row.mark[2] -le 0 -or $row.name[3] -le 0 -or $row.address[3] -le 0 -or
                $row.name_text[3] -le 0 -or $row.address_text[3] -le 0 -or
                $row.selected -ne ($row.index -eq 2) -or
                ($null -ne $row.current) -ne $row.selected -or ($null -ne $row.current_text) -ne $row.selected) {
                throw "Invalid geometry or current indicator for fixture row $($row.index)."
            }
        }
        if ($captures[0].rows[3].row[1] -lt ($captures[0].scroll_viewport[1] + $captures[0].scroll_viewport[3])) {
            throw 'The first captured layout did not place the tail below its viewport.'
        }
        [ordered]@{
            scope = 'Untimed eager SVG layout boxes in popup-local logical pixels, with Windows UIA route evidence'
            exe_sha256 = (Get-FileHash -LiteralPath $exe.FullName).Hash
            observed_dpi = $dpi
            expected_dpi = if ($ExpectedDpi) { $ExpectedDpi }
            dpi_matches_expected = if ($ExpectedDpi) { $dpi -eq $ExpectedDpi }
            geometry = $captures[0]
            initial_uia = $semantic
            revealed_tail_uia = $tailRevealed
        } | ConvertTo-Json -Depth 8
        return
    }
    $edit.SetFocus()
    [void](Wait-Value { $edit.Current.HasKeyboardFocus } 'Search did not receive focus.')
    Assert-OriginalRows

    # First remove both expected rows. An unchanged pre-filter tree must never count.
    Assert-SearchFocus
    Set-Value $edit 'no-such-server-probe'
    $empty = "No saved servers match 'no-such-server-probe'."
    [void](Wait-Value { (Read-Value $edit) -ceq 'no-such-server-probe' -and
        (Named-Control $opened.Element $empty) -and @(Read-ServerRows).Count -eq 0 } 'Missing empty baseline.')

    $expected = @($all[$RowCount - 43], $all[$RowCount - 8]) # 042 by address, then 007 by name
    $bounds = $opened.Element.Current.BoundingRectangle
    $dpi = [ServerTiming.Display]::GetDpiForWindow($opened.Hwnd)
    $poll = 100
    $reads = $pollCosts = @()
    $consecutive = 0
    $ack = $row042Visible = $null
    Assert-SearchFocus
    # Sample the popup's native foreground state only at the named boundaries.
    $foreground = [ordered]@{ before_set_value = $opened.Hwnd -eq [GpuiTestWindows]::GetForegroundWindow() }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Set-Value $edit 'mango'
    $sent = $clock.Elapsed.TotalMilliseconds
    do {
        $tick = $clock.Elapsed.TotalMilliseconds
        Assert-SearchFocus
        if ((Read-Value $edit) -ceq 'mango') {
            if ($null -eq $ack) {
                $ack = $clock.Elapsed.TotalMilliseconds
                $foreground.input_ack = $opened.Hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
            }
            # This observes only expected row 042 via UIA. Row 007 might appear earlier.
            if ($null -eq $row042Visible) {
                $match = Named-Control $opened.Element $expected[0]
                if ($match -and $match.Current.ControlType -eq [System.Windows.Automation.ControlType]::RadioButton -and
                    !$match.Current.IsOffscreen -and $bounds.IntersectsWith($match.Current.BoundingRectangle)) {
                    $row042Visible = $clock.Elapsed.TotalMilliseconds
                    $foreground.row_042_uia_visible = $opened.Hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
                }
            }
            $begin = $clock.Elapsed.TotalMilliseconds
            $actual = @(Read-ServerRows)
            $reads += $clock.Elapsed.TotalMilliseconds - $begin
            if ($null -ne $row042Visible -and ($actual -join '|') -ceq ($expected -join '|') -and
                !(Named-Control $opened.Element $empty)) { $consecutive++ } else { $consecutive = 0 }
        } elseif ($null -ne $ack) { throw 'Query changed during observation.' }
        $elapsed = $clock.Elapsed.TotalMilliseconds
        $pollCosts += $elapsed - $tick
        if ($sent -gt 5000 -or $elapsed - $tick -gt 5000 -or $elapsed -gt 15000) { throw 'UIA observation timed out.' }
        if ($consecutive -lt 2) { Start-Sleep -Milliseconds $poll }
    } until ($consecutive -eq 2)
    $foreground.ordered_settled = $opened.Hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    Assert-SearchFocus
    Invoke-Control (Wait-Value { Named-Control $opened.Element 'Close' } 'Missing popup dismissal.')
    [void](Wait-Value { ![GpuiTestWindows]::IsWindow($opened.Hwnd) } 'Popup did not close.')
    # Boundary experiment: the same reopen flow, split at the points the prior
    # attribution could not separate. Each UIA wait keeps the existing 12 s bound
    # and each Win32 poll a 12 s bound; the workflow step timeout is the hard
    # limit for a blocked synchronous call.
    $mainHwnd = [IntPtr]::new($searchMain.Current.NativeWindowHandle)
    $openNumber++
    $reopen = [Diagnostics.Stopwatch]::StartNew()
    $boundary = [ordered]@{}
    $queryCosts = [ordered]@{}
    $pollCounts = [ordered]@{}
    $openerWait = Wait-Measured {
        $candidate = Find-ControlPrefix $searchMain 'Choose an instance or destination' 'Button'
        if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
    } 'Missing the Home destination picker for the reopen.'
    $opener = $openerWait.Value
    $boundary.opener_ready = $reopen.Elapsed.TotalMilliseconds
    $queryCosts.opener = $openerWait.QueryMs
    $foreground.opener_ready = $mainHwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    $opener.SetFocus()
    $openerFocus = Wait-Measured { $opener.Current.HasKeyboardFocus } 'The reopen opener did not take keyboard focus.'
    $boundary.opener_focused = $reopen.Elapsed.TotalMilliseconds
    $queryCosts.opener_focus = $openerFocus.QueryMs
    $foreground.opener_focused = $mainHwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    Invoke-Control $opener
    $boundary.invoke_return = $reopen.Elapsed.TotalMilliseconds
    $foreground.invoke_return = $mainHwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    # Win32-only boundary samples, no UIA. A continuous 10 ms sampler would need a
    # background thread or runspace sharing HWND state with this script, which is
    # a disproportionate harness; these named boundaries instead separate native
    # window creation/visibility from owner attachment and UIA publication.
    $hwnd = [IntPtr]::Zero
    $hwndStart = $reopen.Elapsed.TotalMilliseconds
    $hwndPolls = 0
    do {
        $hwndPolls++
        $candidate = [GpuiTestWindows]::Find($searchProcess.Id, 'Quick switcher')
        if ($candidate -ne [IntPtr]::Zero -and [GpuiTestWindows]::IsWindowVisible($candidate)) {
            if ([GpuiTestWindows]::Owner($candidate) -ne $mainHwnd) {
                throw "The visible 'Quick switcher' HWND $candidate is not owned by the launcher HWND $mainHwnd."
            }
            $hwnd = $candidate
            break
        }
        Start-Sleep -Milliseconds 10
    } while ($reopen.Elapsed.TotalMilliseconds - $hwndStart -lt 12000)
    if ($hwnd -eq [IntPtr]::Zero) { throw 'The reopen did not create a visible owner-scoped popup HWND within 12000 ms.' }
    $boundary.hwnd_visible = $reopen.Elapsed.TotalMilliseconds
    $pollCounts.hwnd = $hwndPolls
    $foreground.hwnd_visible = $hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    $ownerStart = $reopen.Elapsed.TotalMilliseconds
    $ownerPolls = 0
    do {
        $ownerPolls++
        $mainDisabled = ![GpuiTestWindows]::IsWindowEnabled($mainHwnd)
        $popupEnabled = [GpuiTestWindows]::IsWindowEnabled($hwnd)
        if ($mainDisabled -and $popupEnabled) { break }
        Start-Sleep -Milliseconds 10
    } while ($reopen.Elapsed.TotalMilliseconds - $ownerStart -lt 12000)
    if (!$mainDisabled -or !$popupEnabled) { throw 'The reopened popup did not disable the launcher and enable itself within 12000 ms.' }
    $boundary.owner_ready = $reopen.Elapsed.TotalMilliseconds
    $pollCounts.owner = $ownerPolls
    $foreground.owner_ready = $hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    $rootQuery = [Diagnostics.Stopwatch]::StartNew()
    $popup = $uia::FromHandle($hwnd)
    if (!$popup.Current.IsEnabled) { throw 'The reopened popup does not expose an enabled UIA root.' }
    $queryCosts.popup_root = $rootQuery.Elapsed.TotalMilliseconds
    $boundary.popup_root_uia = $reopen.Elapsed.TotalMilliseconds
    $foreground.popup_root_uia = $hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    $openerName = $opener.Current.Name
    $disabled = Wait-Measured { if (-not $opener.Current.IsEnabled) { $true } } "The reopen did not disable its routed owner control '$openerName'."
    $boundary.opener_disabled = $reopen.Elapsed.TotalMilliseconds
    $queryCosts.opener_disabled = $disabled.QueryMs
    $mainTitle = [GpuiTestWindows]::Title($mainHwnd)
    $titles = @([GpuiTestWindows]::VisibleTitles($searchProcess.Id) | Where-Object { $_ -ne $mainTitle })
    if ($titles.Count -ne 1 -or $titles[0] -ne 'Quick switcher') {
        throw "The reopened popup should own exactly one window; visible windows: $($titles -join ' | ')"
    }
    $popupMs = $reopen.Elapsed.TotalMilliseconds
    $foreground.reopen = $hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    $opened = [pscustomobject]@{ Element = $popup; Hwnd = $hwnd; MainHwnd = $mainHwnd }
    $search = Wait-Measured { Named-Control $popup 'Search saved servers' } 'Missing reopened search.'
    $edit = $search.Value
    $boundary.search_found = $reopen.Elapsed.TotalMilliseconds
    $queryCosts.search = $search.QueryMs
    $pollCounts.search = $search.QueryMs.Count
    $foreground.search_found = $hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    $focusSet = [Diagnostics.Stopwatch]::StartNew()
    $edit.SetFocus()
    $queryCosts.setfocus = $focusSet.Elapsed.TotalMilliseconds
    $boundary.setfocus_return = $reopen.Elapsed.TotalMilliseconds
    $foreground.setfocus_return = $hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    $focused = Wait-Measured { $edit.Current.HasKeyboardFocus } 'Reopened search did not receive focus.'
    $boundary.focus_true = $reopen.Elapsed.TotalMilliseconds
    $queryCosts.focus = $focused.QueryMs
    $pollCounts.focus = $focused.QueryMs.Count
    $focusedMs = $reopen.Elapsed.TotalMilliseconds
    $foreground.reopen_focus = $hwnd -eq [GpuiTestWindows]::GetForegroundWindow()
    if ([GpuiTestWindows]::Owner($hwnd) -ne $mainHwnd -or [GpuiTestWindows]::IsWindowEnabled($mainHwnd) -or
        ![GpuiTestWindows]::IsWindowEnabled($hwnd)) { throw 'The reopened popup lost its owner or modality after focus.' }
    Assert-SearchFocus
    Assert-OriginalRows
    $reopenBounds = $popup.Current.BoundingRectangle
    $leading = Named-Control $popup $all[0]
    $selected = Named-Control $popup $all[$RowCount - 51]
    $markWitness = [ordered]@{
        search = Read-ControlWitness $edit $reopenBounds
        first_row = Read-ControlWitness $leading $reopenBounds -Radio
        current_row = Read-ControlWitness $selected $reopenBounds -Radio
    }
    if (!$markWitness.search.focused -or $markWitness.first_row.selected -or !$markWitness.current_row.selected) {
        throw 'Unexpected focus or selection in the mark comparison witness.'
    }
    $deltas = [ordered]@{
        opener_wait = $boundary.opener_ready
        opener_focus = $boundary.opener_focused - $boundary.opener_ready
        invoke = $boundary.invoke_return - $boundary.opener_focused
        hwnd_visible = $boundary.hwnd_visible - $boundary.invoke_return
        owner_ready = $boundary.owner_ready - $boundary.hwnd_visible
        popup_root_uia = $boundary.popup_root_uia - $boundary.owner_ready
        opener_disabled = $boundary.opener_disabled - $boundary.popup_root_uia
        popup_validated = $popupMs - $boundary.opener_disabled
        search_found = $boundary.search_found - $popupMs
        setfocus = $boundary.setfocus_return - $boundary.search_found
        focus_true = $boundary.focus_true - $boundary.setfocus_return
    }
    $report = [ordered]@{
        scope = 'Windows debug UIA observations, one sample including polling, Win32 boundary and UIA query costs'
        os = [Environment]::OSVersion.VersionString; arch = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        exe_sha256 = (Get-FileHash -LiteralPath $exe.FullName).Hash
        server_mark = $ServerMark; mark_uia_witness = $markWitness
        popup_dpi = $dpi; popup_foreground_samples = $foreground
        main_uia_px = $searchMain.Current.BoundingRectangle.ToString(); popup_uia_px = $bounds.ToString()
        rows = $RowCount; query = 'mango'; order = $actual; selected_on_reopen = 'Saved server 050'
        set_value_ms = $sent; input_ack_ms = $ack; row_042_uia_visible_ms = $row042Visible; ordered_settled_ms = $elapsed
        ack_to_row_042_uia_visible_ms = $row042Visible - $ack; ack_to_settled_ms = $elapsed - $ack
        poll_sleep_ms = $poll; poll_work_ms = $pollCosts; row_read_ms = $reads
        reopen_ms = $popupMs; reopen_focus_ms = $focusedMs
        reopen_boundaries_ms = $boundary
        reopen_boundary_deltas_ms = $deltas
        reopen_query_ms = $queryCosts
        reopen_poll_counts = $pollCounts
    }
} finally {
    if ($app -and !$app.HasExited) {
        $app.Kill()
        if (!$app.WaitForExit(5000)) { throw "Launcher exit unconfirmed. Preserved scratch directory $work" }
    }
    $scratch = Get-Item -LiteralPath $work
    if ($scratch.Name -notlike 'carbon-server-timing-*' -or $scratch.LinkType -or
        $scratch.Parent.FullName -ne [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath())) {
        throw 'Refusing to remove an unexpected scratch directory.'
    }
    Remove-Item -LiteralPath $scratch.FullName -Recurse -Force
}
if ($traceEnabled) {
    if (!$output.Wait(1000)) { throw 'The opt-in launcher output did not finish draining.' }
    # Retain only the timing records, not the launcher's other output. The last
    # witnessed reopen must be the one whose Ready view has the fixture row count.
    $traces = @(
        foreach ($line in ($output.Result -split '\r?\n')) {
            if ($line -cmatch '^CARBON_HOME_SWITCHER (.+)$') {
                $Matches[1] | ConvertFrom-Json
            }
        }
    )
    $reopenTrace = @($traces | Where-Object { $_.open -eq $openNumber })
    if ($reopenTrace.Count -ne 1 -or $reopenTrace[0].server_mark -cne $ServerMark -or $reopenTrace[0].ready_rows -ne $RowCount -or
        $reopenTrace[0].prepared_nodes -le 0) {
        throw 'Missing or ambiguous internal Ready trace for the measured reopen.'
    }
    $previous = -1
    foreach ($phase in @(
        'ready_content_built'
        'ready_frame_request_layout_start'
        'ready_frame_request_layout_return'
        'ready_frame_prepaint_start'
        'ready_frame_prepaint_return'
        'ready_frame_child_paint_start'
        'ready_frame_child_paint_return'
        'ready_tree_start'
        'ready_tree_prepared'
    )) {
        $property = $reopenTrace[0].phases_us.PSObject.Properties[$phase]
        if ($null -eq $property -or $null -eq $property.Value -or $property.Value -lt $previous) {
            throw "Missing or out-of-order internal Ready phase: $phase"
        }
        $previous = $property.Value
    }
    $report.app_reopen_trace = $reopenTrace[0]
}
$report | ConvertTo-Json -Depth 5
