param(
    [Parameter(Mandatory)][string]$Executable,
    [string]$EvidenceDirectory = '.artifacts\gpui-responsiveness',
    [int]$Rounds = 3,
    [int]$SamplesPerRound = 6,
    [ValidatePattern('^[0-9a-fA-F]{40}$')][string]$BuildCommit,
    [ValidateSet('debug','release','unknown')][string]$BuildProfile = 'unknown'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
$uia = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$everything = [System.Windows.Automation.Condition]::TrueCondition
$controlType = [System.Windows.Automation.ControlType]
$listItemCondition = [System.Windows.Automation.PropertyCondition]::new(
    $uia::ControlTypeProperty,
    $controlType::ListItem
)
$progressCondition = [System.Windows.Automation.PropertyCondition]::new(
    $uia::ControlTypeProperty,
    $controlType::ProgressBar
)
$invariant = [Globalization.CultureInfo]::InvariantCulture
$cancelTerminalText = 'Synthetic fixture activity cancelled. No game files, packages, runtime or network were used.'
# The large fixture seeds Forest sample. After the task retires, the
# Activity status still names that target before the cancellation text.
$cancelTerminalMessage = 'Forest sample {0} {1}' -f [char]0x00B7, $cancelTerminalText

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class GpuiResponsivenessWindows {
    private delegate bool Visitor(IntPtr window, IntPtr unused);
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X; public int Y; }

    [DllImport("user32.dll")] private static extern bool EnumWindows(Visitor visitor, IntPtr unused);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr window, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] private static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] private static extern bool PostMessageW(IntPtr window, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] private static extern bool ScreenToClient(IntPtr window, ref Point point);

    public static void Press(byte key) {
        keybd_event(key, 0, 0, UIntPtr.Zero);
        keybd_event(key, 0, 2, UIntPtr.Zero);
    }

    public static void Wheel(IntPtr window, int screenX, int screenY, int delta) {
        Point client;
        client.X = screenX;
        client.Y = screenY;
        ScreenToClient(window, ref client);
        PostMessageW(window, 0x0200, IntPtr.Zero, Make(client.Y, client.X));
        long wheel = ((long)(delta & 0xFFFF)) << 16;
        PostMessageW(window, 0x020A, new IntPtr(wheel), Make(screenY, screenX));
    }

    private static IntPtr Make(int high, int low) {
        return new IntPtr((high << 16) | (low & 0xFFFF));
    }

    public static IntPtr Find(uint process, string title) {
        IntPtr result = IntPtr.Zero;
        EnumWindows((window, unused) => {
            uint pid;
            GetWindowThreadProcessId(window, out pid);
            if (pid != process) return true;
            var text = new StringBuilder(512);
            GetWindowText(window, text, text.Capacity);
            if (text.ToString() != title) return true;
            result = window;
            return false;
        }, IntPtr.Zero);
        return result;
    }
}
'@

function Wait-Value([scriptblock]$Read, [string]$ErrorText, [int]$TimeoutMilliseconds = 12000) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        $value = & $Read
        if ($null -ne $value -and $value -ne $false) { return $value }
        Start-Sleep -Milliseconds 40
    } while ($watch.ElapsedMilliseconds -lt $TimeoutMilliseconds)
    throw $ErrorText
}

function Named-Control($Root, [string]$Name) {
    $condition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
    $Root.FindFirst($scope::Descendants, $condition)
}

function Invoke-Control($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Set-Value($Element, [string]$Text) {
    $Element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
}

function Read-Value($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
}

function Select-Control($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
}

function Focus-Control($Element) {
    $Element.SetFocus()
    Wait-Value { $Element.Current.HasKeyboardFocus } 'UIA focus did not reach the requested control.' 4000 > $null
}

function Get-LibraryRows($Root) {
    $nodes = $Root.FindAll($scope::Descendants, $listItemCondition)
    $rows = @()
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        $item = $nodes.Item($i)
        $name = $item.Current.Name
        if ($name -like 'Review instance *' -or $name -like 'Vanilla survival*') {
            $rows += $item
        }
    }
    if ($rows.Count -eq 0) { return }
    return $rows
}

function Get-RowBaseName([string]$Name) {
    return $Name.Split(',')[0].Trim()
}

function Get-RowViewport($Row, $WindowRectangle) {
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $node = $Row
    try {
        while ($node) {
            $kind = $node.Current.ControlType.ProgrammaticName
            if ($kind -eq 'ControlType.List' -or $kind -eq 'ControlType.Table' -or $kind -eq 'ControlType.DataGrid') {
                $rectangle = $node.Current.BoundingRectangle
                if (!$rectangle.IsEmpty -and $rectangle.Height -gt 0) { return $rectangle }
            }
            if ($node.Current.NativeWindowHandle -ne 0) { break }
            $node = $walker.GetParent($node)
        }
    } catch {
    }
    return $WindowRectangle
}

function Test-RowVisible($Row, $ViewportRectangle) {
    $rectangle = $Row.Current.BoundingRectangle
    if ($rectangle.IsEmpty -or $rectangle.Width -le 0 -or $rectangle.Height -le 0) { return $false }
    return ($rectangle.Top -ge $ViewportRectangle.Top -and $rectangle.Bottom -le $ViewportRectangle.Bottom)
}

function Find-VisibleRow($Root, $WindowRectangle, [string]$ExcludeName) {
    $rows = @(Get-LibraryRows $Root)
    $viewport = $WindowRectangle
    if ($rows.Count -gt 0) { $viewport = Get-RowViewport $rows[0] $WindowRectangle }
    foreach ($row in $rows) {
        if ($ExcludeName -and (Get-RowBaseName $row.Current.Name) -eq $ExcludeName) { continue }
        if (Test-RowVisible $row $viewport) { return $row }
    }
    return $null
}

function Find-FirstVisibleRow($Root, $WindowRectangle) {
    $rows = @(Get-LibraryRows $Root)
    $viewport = $WindowRectangle
    if ($rows.Count -gt 0) { $viewport = Get-RowViewport $rows[0] $WindowRectangle }
    foreach ($row in $rows) {
        if (Test-RowVisible $row $viewport) { return $row }
    }
    return $null
}

function Find-Progress($Root) {
    $bars = $Root.FindAll($scope::Descendants, $progressCondition)
    for ($i = 0; $i -lt $bars.Count; $i++) {
        $bar = $bars.Item($i)
        if (!$bar.Current.IsOffscreen) { return $bar }
    }
    return $null
}

function Count-Progress($Root) {
    $bars = @($Root.FindAll($scope::Descendants, $progressCondition))
    $count = 0
    foreach ($bar in $bars) {
        if ($bar.Current.IsOffscreen) { continue }
        $count++
    }
    return $count
}

function Count-Named-Control($Root, [string]$Name) {
    $condition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
    return @($Root.FindAll($scope::Descendants, $condition)).Count
}

function Get-ProgressValue($Root) {
    $progress = Find-Progress $Root
    if (!$progress) { return $null }
    $range = $null
    if ($progress.TryGetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern, [ref]$range)) {
        return [pscustomobject]@{ Value = [double]$range.Current.Value }
    }
    $value = $null
    if ($progress.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$value)) {
        return [pscustomobject]@{ Value = [string]$value.Current.Value }
    }
    return $null
}

function Save-Tree($Root, [string]$Path) {
    $nodes = $Root.FindAll($scope::Descendants, $everything)
    $lines = for ($i = 0; $i -lt $nodes.Count; $i++) {
        $item = $nodes.Item($i)
        $patterns = @($item.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName })
        '{0} | {1} | enabled={2} | {3}' -f $item.Current.ControlType.ProgrammaticName, $item.Current.Name, $item.Current.IsEnabled, ($patterns -join ', ')
    }
    $lines | Set-Content -Encoding utf8 $Path
    return $nodes.Count
}

function Add-Sample(
    [string]$Phase,
    [int]$Round,
    [int]$Sample,
    $AppMarker,
    $UiaActionMilliseconds,
    $UiaObservedMilliseconds,
    [string]$Observation,
    [string]$Note,
    $InputKind = $null,
    $InputPostedMilliseconds = $null,
    $InputToMarkerMilliseconds = $null,
    $WheelEvents = $null,
    [string]$Condition = '',
    [string]$Order = ''
) {
    $markerMilliseconds = ''
    $markerElapsedMilliseconds = ''
    if ($null -ne $AppMarker) {
        $markerMilliseconds = [Convert]::ToString([double]$AppMarker.Milliseconds, $invariant)
        $markerElapsedMilliseconds = [Convert]::ToString([double]$AppMarker.ElapsedMilliseconds, $invariant)
    }
    $action = ''
    if ($null -ne $UiaActionMilliseconds) {
        $action = [Convert]::ToString([double]$UiaActionMilliseconds, $invariant)
    }
    $observed = ''
    if ($null -ne $UiaObservedMilliseconds) {
        $observed = [Convert]::ToString([double]$UiaObservedMilliseconds, $invariant)
    }
    $inputKindText = ''
    if ($null -ne $InputKind) { $inputKindText = [string]$InputKind }
    $inputPosted = ''
    if ($null -ne $InputPostedMilliseconds) {
        $inputPosted = [Convert]::ToString([double]$InputPostedMilliseconds, $invariant)
    }
    $inputToMarker = ''
    if ($null -ne $InputToMarkerMilliseconds) {
        $inputToMarker = [Convert]::ToString([double]$InputToMarkerMilliseconds, $invariant)
    }
    $wheelEventCount = ''
    if ($null -ne $WheelEvents) {
        $wheelEventCount = [Convert]::ToString([int]$WheelEvents, $invariant)
    }
    $script:rows.Add([pscustomobject][ordered]@{
        phase = $Phase
        round = $Round
        sample = $Sample
        app_marker_ms = $markerMilliseconds
        uia_action_ms = $action
        uia_observed_ms = $observed
        uia_observation = $Observation
        marker_elapsed_ms = $markerElapsedMilliseconds
        note = $Note
        input_kind = $inputKindText
        input_posted_ms = $inputPosted
        input_to_marker_ms = $inputToMarker
        wheel_events = $wheelEventCount
        condition = $Condition
        order = $Order
    }) > $null
}

function Read-Markers {
    if (!(Test-Path -LiteralPath $script:stdoutPath)) { return }
    try {
        $text = [IO.File]::ReadAllText($script:stdoutPath)
    } catch {
        return
    }
    $matches = $script:markerRegex.Matches($text)
    while ($script:parsedMarkers -lt $matches.Count) {
        $match = $matches[$script:parsedMarkers]
        $script:markers.Add([pscustomobject]@{
            Phase = $match.Groups['phase'].Value
            Milliseconds = [double]::Parse($match.Groups['milliseconds'].Value, $invariant)
            ElapsedMilliseconds = $script:runWatch.Elapsed.TotalMilliseconds
            Consumed = $false
        }) > $null
        $script:parsedMarkers++
    }
}

function Wait-Marker([string]$Phase, [int]$TimeoutMilliseconds = 8000) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        Read-Markers
        $found = $script:markers | Where-Object { $_.Phase -eq $Phase -and !$_.Consumed } | Select-Object -First 1
        if ($found) {
            $found.Consumed = $true
            return $found
        }
        if ($script:process.HasExited) {
            $tail = ''
            if (Test-Path -LiteralPath $script:stderrPath) {
                $tail = (Get-Content -LiteralPath $script:stderrPath -Tail 20) -join ' '
            }
            throw "GPUI exited while waiting for the '$Phase' marker. stderr: $tail"
        }
        Start-Sleep -Milliseconds 20
    } while ($watch.ElapsedMilliseconds -lt $TimeoutMilliseconds)
    if ($script:markers.Count -eq 0) {
        throw "No CARBON_INTERACTION marker was observed. The executable must include the CDESK-63 S1 marker instrumentation and CARBON_RESPONSIVENESS=1. stdout: $script:stdoutPath"
    }
    throw "Timed out after ${TimeoutMilliseconds} ms waiting for the '$Phase' marker. Captured phases: $((@($script:markers | ForEach-Object { $_.Phase }) | Sort-Object -Unique) -join ', ')"
}

function Clear-Markers([string]$Phase) {
    Read-Markers
    $cleared = @()
    foreach ($marker in @($script:markers | Where-Object { $_.Phase -eq $Phase -and !$_.Consumed })) {
        $marker.Consumed = $true
        $cleared += $marker
    }
    return $cleared
}

function Drain-ProgressMarkers {
    Read-Markers
    foreach ($marker in @($script:markers | Where-Object { $_.Phase -eq 'progress-repaint' -and !$_.Consumed })) {
        $marker.Consumed = $true
        Add-Sample 'progress-repaint' 0 0 $marker $null $null 'unpaired activity tick' 'every progress marker in the run is recorded'
    }
}

function Type-Query([string]$Text, [IntPtr]$WindowHandle) {
    foreach ($character in $Text.ToCharArray()) {
        if ([GpuiResponsivenessWindows]::GetForegroundWindow() -ne $WindowHandle) {
            [GpuiResponsivenessWindows]::ShowWindow($WindowHandle, 9) > $null
            [GpuiResponsivenessWindows]::SetForegroundWindow($WindowHandle) > $null
        }
        if ([GpuiResponsivenessWindows]::GetForegroundWindow() -ne $WindowHandle) {
            throw 'The disposable launcher lost the foreground while typing the search query.'
        }
        [GpuiResponsivenessWindows]::Press([byte][char]$character)
        Start-Sleep -Milliseconds 50
    }
}

function Reset-Search {
    $search = Wait-Value { Named-Control $script:main 'Find an instance' } 'Search field is missing from UIA.'
    Focus-Control $search
    Set-Value $search ''
    Wait-Value { (Read-Value $search) -eq '' } 'Search field did not clear.' 4000 > $null
    Wait-Value { @(Get-LibraryRows $script:main).Count -gt 1 } 'The full library did not return after clearing the search.' 6000 > $null
}

function Invoke-SearchSample([string]$Phase, [int]$Round, [int]$Sample, [IntPtr]$WindowHandle) {
    $search = Wait-Value { Named-Control $script:main 'Find an instance' } 'Search field is missing from UIA.'
    $actionWatch = [Diagnostics.Stopwatch]::StartNew()
    Focus-Control $search
    Set-Value $search ''
    Wait-Value { (Read-Value $search) -eq '' } 'Search field did not clear.' 4000 > $null
    $null = Clear-Markers $Phase
    $actionWatch.Restart()
    Type-Query '099' $WindowHandle
    $actionMilliseconds = $actionWatch.Elapsed.TotalMilliseconds
    $uiaWatch = [Diagnostics.Stopwatch]::StartNew()
    $result = Wait-Value {
        if ((Read-Value $search) -eq '099' -and @(Get-LibraryRows $script:main).Count -eq 1) { $true }
    } 'UIA did not expose the filtered search result after physical typing.' 6000
    $uiaMilliseconds = $uiaWatch.Elapsed.TotalMilliseconds
    $marker = Wait-Marker $Phase 8000
    Add-Sample $Phase $Round $Sample $marker $actionMilliseconds $uiaMilliseconds 'search value 099; one provider row' 'typed 099 at 50 ms spacing'
}

function Get-IsolatedScrollStart($WindowRectangle) {
    $row = Find-FirstVisibleRow $script:main $WindowRectangle
    if (!$row) { throw 'No visible library row was exposed before the scroll sample.' }
    $name = $row.Current.Name
    $bounds = $row.Current.BoundingRectangle
    # The app can pair offset changes within one second. Leave a quiet
    # interval after search reset or a previous input path before sampling.
    Start-Sleep -Milliseconds 1100
    $settled = Find-FirstVisibleRow $script:main $WindowRectangle
    if (!$settled -or $settled.Current.Name -ne $name -or [Math]::Abs($settled.Current.BoundingRectangle.Top - $bounds.Top) -gt 1) {
        throw 'The list offset changed before the isolated scroll sequence.'
    }
    Clear-Markers 'scroll' > $null
    [pscustomobject]@{ Name = $settled.Current.Name; Bounds = $settled.Current.BoundingRectangle }
}

function Invoke-ScrollSample([int]$Round, [int]$Sample, [IntPtr]$WindowHandle) {
    $windowRectangle = $script:main.Current.BoundingRectangle
    $start = Get-IsolatedScrollStart $windowRectangle
    $probeName = $start.Name
    $before = $start.Bounds
    $x = [int]($before.Left + ($before.Width / 2))
    $y = [int]($before.Top + ($before.Height / 2))
    $actionWatch = [Diagnostics.Stopwatch]::StartNew()
    $input = 'wheel'
    $wheelEvents = 0
    $inputPosted = $script:runWatch.Elapsed.TotalMilliseconds
    for ($event = 1; $event -le 6; $event++) {
        [GpuiResponsivenessWindows]::Wheel($WindowHandle, $x, $y, -120)
        $wheelEvents++
        Start-Sleep -Milliseconds 80
        Read-Markers
        if (@($script:markers | Where-Object { $_.Phase -eq 'scroll' -and !$_.Consumed }).Count -gt 0) { break }
    }
    $actionMilliseconds = $actionWatch.Elapsed.TotalMilliseconds
    $uiaWatch = [Diagnostics.Stopwatch]::StartNew()
    $after = $null
    $uiaMilliseconds = $null
    try {
        $after = Wait-Value {
            $top = Find-FirstVisibleRow $script:main $windowRectangle
            if ($top -and ($top.Current.Name -ne $probeName -or [Math]::Abs($top.Current.BoundingRectangle.Top - $before.Top) -gt 1)) { $top }
        } 'A wheel event did not change the provider-owned row rectangle.' 1200
        $uiaMilliseconds = $uiaWatch.Elapsed.TotalMilliseconds
    } catch {
    }
    $pending = @($script:markers | Where-Object { $_.Phase -eq 'scroll' -and !$_.Consumed })
    $marker = $null
    if ($pending.Count -gt 0) { $marker = $pending[0] }
    $burstMarkers = @()
    if (!$marker -or !$after) {
        $start = Get-IsolatedScrollStart $windowRectangle
        $probeName = $start.Name
        $before = $start.Bounds
        $rows = Get-LibraryRows $script:main
        $candidates = @($rows | Sort-Object { $_.Current.BoundingRectangle.Top } | Select-Object -Last 2)
        if ($candidates.Count -eq 0) { throw 'Scroll failed: no row was available for ScrollIntoView fallback.' }
        $actionWatch.Restart()
        $inputPosted = $script:runWatch.Elapsed.TotalMilliseconds
        $wheelEvents = 0
        foreach ($candidate in $candidates) {
            $candidate.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
            Start-Sleep -Milliseconds 120
        }
        $actionMilliseconds = $actionWatch.Elapsed.TotalMilliseconds
        $uiaWatch.Restart()
        $input = 'scroll-into-view'
        $after = Wait-Value {
            $top = Find-FirstVisibleRow $script:main $windowRectangle
            if ($top -and ($top.Current.Name -ne $probeName -or [Math]::Abs($top.Current.BoundingRectangle.Top - $before.Top) -gt 1)) { $top }
        } 'ScrollIntoView did not change the provider-owned row rectangle.' 3000
        $uiaMilliseconds = $uiaWatch.Elapsed.TotalMilliseconds
        $marker = Wait-Marker 'scroll' 5000
        $burstMarkers = @($marker) + @($script:markers | Where-Object { $_.Phase -eq 'scroll' -and !$_.Consumed })
    } else {
        $marker.Consumed = $true
        $burstMarkers = @($pending)
    }
    $inputToMarkerMilliseconds = $null
    if ($null -ne $marker -and $null -ne $inputPosted) {
        $inputToMarkerMilliseconds = [double]$marker.ElapsedMilliseconds - [double]$inputPosted
        if ($inputToMarkerMilliseconds -lt 0) {
            throw ('Scroll input-to-marker clock inconsistency: the marker was parsed at {0} ms of run time, before the input posted at {1} ms.' -f (Format-Milliseconds $marker.ElapsedMilliseconds), (Format-Milliseconds $inputPosted))
        }
    }
    foreach ($burstMarker in $burstMarkers) {
        $burstMarker.Consumed = $true
        $script:scrollGaps.Add([double]$burstMarker.Milliseconds) > $null
    }
    foreach ($clearedMarker in @(Clear-Markers 'scroll')) {
        $script:scrollGaps.Add([double]$clearedMarker.Milliseconds) > $null
    }
    $afterRectangle = $after.Current.BoundingRectangle
    $delta = $afterRectangle.Top - $before.Top
    $observation = '{0}; top row before "{1}" at y={2:F1}; after "{3}" at y={4:F1}; delta={5:F1}' -f $input, $probeName, $before.Top, $after.Current.Name, $afterRectangle.Top, $delta
    Add-Sample 'scroll' $Round $Sample $marker $actionMilliseconds $uiaMilliseconds $observation $input $input $inputPosted $inputToMarkerMilliseconds $wheelEvents
}

function Invoke-SelectionSample([int]$Round, [int]$Sample) {
    $windowRectangle = $script:main.Current.BoundingRectangle
    $row = Find-VisibleRow $script:main $windowRectangle $script:lastSelected
    if (!$row) { $row = Find-VisibleRow $script:main $windowRectangle $null }
    if (!$row) { throw 'No visible library row was available for the selection sample.' }
    $name = $row.Current.Name
    $baseName = Get-RowBaseName $name
    $null = Clear-Markers 'selection'
    $actionWatch = [Diagnostics.Stopwatch]::StartNew()
    Select-Control $row
    $actionMilliseconds = $actionWatch.Elapsed.TotalMilliseconds
    $uiaWatch = [Diagnostics.Stopwatch]::StartNew()
    Wait-Value {
        $selected = $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected
        if ($selected -and (Named-Control $script:main $baseName)) { $true }
    } 'UIA did not expose the selected row in the instance detail.' 6000 > $null
    $uiaMilliseconds = $uiaWatch.Elapsed.TotalMilliseconds
    $marker = Wait-Marker 'selection' 8000
    $script:lastSelected = $baseName
    Add-Sample 'selection' $Round $Sample $marker $actionMilliseconds $uiaMilliseconds "selected $name" 'provider ListItem selection and detail heading'
}

function Start-Activity([IntPtr]$WindowHandle) {
    $start = Wait-Value {
        $button = Named-Control $script:main 'Start synthetic activity'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'Start synthetic activity is unavailable.' 8000
    $actionWatch = [Diagnostics.Stopwatch]::StartNew()
    Invoke-Control $start
    return $actionWatch.Elapsed.TotalMilliseconds
}

function Invoke-ProgressSample([int]$Round, [int]$Sample, [double]$StartActionMilliseconds) {
    $uiaWatch = [Diagnostics.Stopwatch]::StartNew()
    $baseline = Wait-Value { Get-ProgressValue $script:main } 'Activity did not expose a progress indicator.' 5000
    $baselineText = [string]$baseline.Value
    $changed = Wait-Value {
        $current = Get-ProgressValue $script:main
        if ($current -and [string]$current.Value -ne $baselineText) { $current }
    } 'Activity progress did not change after it appeared.' 5000
    $uiaMilliseconds = $uiaWatch.Elapsed.TotalMilliseconds
    $marker = Wait-Marker 'progress-repaint' 8000
    Add-Sample 'progress-repaint' $Round $Sample $marker $StartActionMilliseconds $uiaMilliseconds ("progress {0} -> {1}" -f $baselineText, [string]$changed.Value) 'UIA poll of provider RangeValue'
}

function Invoke-CancelSample([int]$Round, [int]$Sample) {
    $cancel = Wait-Value {
        $button = Named-Control $script:main 'Cancel'
        if ($button -and $button.Current.IsEnabled -and !$button.Current.IsOffscreen) { $button }
    } 'Cancel is unavailable while the synthetic activity is running.' 5000
    # Negative control: the progress indicator and Cancel are unique while the
    # activity runs, and the settled predicates are not already satisfied, so
    # the zeros asserted after the marker cannot pass vacuously.
    Wait-Value { (Count-Progress $script:main) -eq 1 } 'The running activity did not expose exactly one progress indicator.' 5000 > $null
    Wait-Value { (Count-Named-Control $script:main 'Cancel') -eq 1 } 'The running activity did not expose exactly one Cancel command.' 5000 > $null
    $preAck = Get-CancelTerminalFailure $script:main
    if (!$preAck) { throw 'The running activity already satisfied the terminal cancel predicates.' }
    $null = Clear-Markers 'cancel-ack'
    $actionWatch = [Diagnostics.Stopwatch]::StartNew()
    Invoke-Control $cancel
    $actionMilliseconds = $actionWatch.Elapsed.TotalMilliseconds
    $uiaWatch = [Diagnostics.Stopwatch]::StartNew()
    Wait-Value {
        $start = Named-Control $script:main 'Start synthetic activity'
        $cancelControl = Named-Control $script:main 'Cancel'
        $stillCancelling = $cancelControl -and $cancelControl.Current.IsEnabled -and !$cancelControl.Current.IsOffscreen
        if ($start -and $start.Current.IsEnabled -and !$stillCancelling) { $true }
    } 'Cancel did not restore the Start synthetic activity command.' 10000 > $null
    $uiaMilliseconds = $uiaWatch.Elapsed.TotalMilliseconds
    $marker = Wait-Marker 'cancel-ack' 10000
    Assert-CancelTerminalState $script:main
    Add-Sample 'cancel-ack' $Round $Sample $marker $actionMilliseconds $uiaMilliseconds 'Cancel command returned and Start is available' 'acknowledged cancellation'
}

function Get-CancelTerminalFailure($Root) {
    if ((Count-Named-Control $Root $cancelTerminalMessage) -ne 1) { return 'terminal message missing or duplicated' }
    $activityCondition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, 'Activity')
    $footer = @($Root.FindAll($scope::Descendants, $activityCondition) | Where-Object {
        $_.Current.Name -ceq 'Activity' -and $_.Current.ControlType -eq $controlType::Group
    })
    if ($footer.Count -ne 1) { return 'Activity footer missing or duplicated' }
    $messageCondition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $cancelTerminalMessage)
    $status = @($footer[0].FindAll($scope::Descendants, $messageCondition))
    if ($status.Count -ne 1 -or $status[0].Current.Name -cne $cancelTerminalMessage -or
        $status[0].Current.IsOffscreen -or $status[0].Current.ControlType -ne $controlType::StatusBar) {
        return 'terminal message is not the visible Activity status'
    }
    if ((Count-Progress $Root) -ne 0) { return 'progress indicator survived' }
    if ((Count-Named-Control $Root 'Cancel') -ne 0) { return 'Cancel command survived' }
    return $null
}

function Assert-CancelTerminalState($Root) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        $failure = Get-CancelTerminalFailure $Root
        if (!$failure) { return }
        Start-Sleep -Milliseconds 40
    } while ($watch.ElapsedMilliseconds -lt 5000)
    throw "The cancelled activity did not reach its terminal UIA state: $failure"
}

# Discrete activity witness. Each check classifies the synthetic activity
# surface at one instant, immediately before and after a sampling function.
# Liveness needs exactly one visible progress bar and exactly one visible,
# enabled, invokable Cancel button, so a stale cancellation notice from a prior activity
# cannot override unambiguous current activity, and an offscreen, disabled or
# duplicate Cancel cannot stand in for a live one. It cannot observe the
# interval between two checks: an activity that ended and restarted, or a
# transient repaint that hid the controls, would be invisible. The app-side
# markers and the terminal assertions in Invoke-CancelSample remain the
# authoritative evidence.
function Get-VisibleEnabledInvokableButton($Root, [string]$Name) {
    $condition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
    foreach ($node in $Root.FindAll($scope::Descendants, $condition)) {
        $current = $node.Current
        if ($current.IsOffscreen -or !$current.IsEnabled -or
            $current.ControlType -ne [System.Windows.Automation.ControlType]::Button) { continue }
        $invoke = $null
        if ($node.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invoke) -and
            $null -ne $invoke) { $node }
    }
}

function Get-ActivityFailure($Root) {
    $progress = Count-Progress $Root
    $cancel = @(Get-VisibleEnabledInvokableButton $Root 'Cancel')
    $terminal = Count-Named-Control $Root $cancelTerminalMessage
    if ($terminal -gt 1) { return "activity is ambiguous: $terminal terminal cancellation messages" }
    if ($progress -gt 1) { return "activity is ambiguous: $progress progress indicators" }
    if ($cancel.Count -gt 1) { return "activity is ambiguous: $($cancel.Count) Cancel commands" }
    if ($progress -eq 1 -and $cancel.Count -eq 1) { return $null }
    if ($terminal -eq 1) { return 'activity is terminal: the cancellation message is present' }
    if ($progress -eq 0) { return 'activity is absent: no progress indicator' }
    return 'activity is absent: no visible enabled invokable Cancel button'
}

function Assert-ActivityActive([string]$Phase, [string]$Boundary, [int]$TimeoutMilliseconds = 2000) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $failure = $null
    do {
        $failure = Get-ActivityFailure $script:main
        if (!$failure) { return }
        # Terminal and ambiguous surfaces cannot recover by waiting. Only an
        # absent reading may be a transient UIA repaint, and it is bounded.
        if ($failure -notlike 'activity is absent:*') {
            throw "Synthetic activity was not running $Boundary the '$Phase' sample: $failure."
        }
        if ($watch.ElapsedMilliseconds -ge $TimeoutMilliseconds) { break }
        Start-Sleep -Milliseconds 40
    } while ($true)
    throw "Synthetic activity was not running $Boundary the '$Phase' sample: $failure (still absent after $TimeoutMilliseconds ms)."
}

function New-StubUiaRoot {
    param(
        [string[]]$Names = @(),
        [int]$Progress = 0,
        [string[]]$OffscreenNames = @(),
        [string[]]$DisabledNames = @(),
        [string[]]$TextNames = @(),
        [string[]]$NonInvokingNames = @()
    )
    $nodes = [Collections.ArrayList]::new()
    foreach ($name in $Names) {
        $type = if ($TextNames -contains $name) {
            [System.Windows.Automation.ControlType]::Text
        } else { [System.Windows.Automation.ControlType]::Button }
        $node = [pscustomobject]@{
            Current = [pscustomobject]@{
                Name = $name
                IsOffscreen = $OffscreenNames -contains $name
                IsEnabled = !($DisabledNames -contains $name)
                ControlType = $type
            }
            SupportsInvoke = !($NonInvokingNames -contains $name)
        }
        $node | Add-Member -MemberType ScriptMethod -Name TryGetCurrentPattern -Value {
            param($Pattern, [ref]$Value)
            # Text can advertise Invoke in this mock, so the type and pattern
            # checks are independently necessary.
            if ($this.SupportsInvoke -and $Pattern -eq [System.Windows.Automation.InvokePattern]::Pattern) {
                $Value.Value = [pscustomobject]@{}
                return $true
            }
            $Value.Value = $null
            return $false
        }
        $nodes.Add($node) > $null
    }
    for ($i = 0; $i -lt $Progress; $i++) {
        $nodes.Add([pscustomobject]@{ Current = [pscustomobject]@{
            Name = ''
            IsOffscreen = $false
            IsEnabled = $true
            ControlType = $controlType::ProgressBar
        } }) > $null
    }
    $root = [pscustomobject]@{ Nodes = $nodes }
    $root | Add-Member -MemberType ScriptMethod -Name FindAll -Value {
        param($TreeScope, $Condition)
        if ($Condition -is [System.Windows.Automation.PropertyCondition]) {
            if ($Condition.Property -eq [System.Windows.Automation.AutomationElement]::NameProperty) {
                return @($this.Nodes | Where-Object { $_.Current.Name -eq $Condition.Value })
            }
            if ($Condition.Property -eq [System.Windows.Automation.AutomationElement]::ControlTypeProperty) {
                $wanted = $Condition.Value
                $wantedId = $null
                $wantedName = $null
                if ($wanted -is [int]) { $wantedId = $wanted } else {
                    try { $wantedId = $wanted.Id } catch { $wantedId = $null }
                    try { $wantedName = $wanted.ProgrammaticName } catch { $wantedName = $null }
                }
                return @($this.Nodes | Where-Object {
                    $ct = $_.Current.ControlType
                    if ($null -eq $ct) { $false }
                    elseif ($ct -eq $wanted) { $true }
                    else {
                        $ctId = $null
                        $ctName = $null
                        try { $ctId = $ct.Id } catch { $ctId = $null }
                        try { $ctName = $ct.ProgrammaticName } catch { $ctName = $null }
                        (($null -ne $wantedId) -and ($null -ne $ctId) -and ($ctId -eq $wantedId)) -or
                        (($null -ne $wantedName) -and ($null -ne $ctName) -and ($ctName -eq $wantedName))
                    }
                })
            }
            return @()
        }
        return @($this.Nodes)
    }
    return $root
}

function New-StubCancelTerminalRoot {
    param(
        [string[]]$Messages = @(),
        [string[]]$Commands = @(),
        [int]$Progress = 0,
        [switch]$OutsideFooter,
        [switch]$WrongRole,
        [switch]$Offscreen,
        [switch]$DuplicateFooter
    )
    $root = New-StubUiaRoot $Commands $Progress
    $statuses = New-StubUiaRoot $Messages
    foreach ($node in $statuses.Nodes) {
        $node.Current.ControlType = if ($WrongRole) { $controlType::Text } else { $controlType::StatusBar }
        $node.Current.IsOffscreen = $Offscreen.IsPresent
        $root.Nodes.Add($node) > $null
    }
    $footer = if ($OutsideFooter) { New-StubUiaRoot } else { $statuses }
    $footerCurrent = [pscustomobject]@{ Name = 'Activity'; ControlType = $controlType::Group; IsOffscreen = $false }
    $footer | Add-Member -NotePropertyName Current -NotePropertyValue $footerCurrent
    $root.Nodes.Add($footer) > $null
    if ($DuplicateFooter) { $root.Nodes.Add($footer) > $null }
    $root
}

function Test-CancelTerminalWitnessStub {
    $cases = @(
        [pscustomobject]@{ Label = 'settled surface'; Root = New-StubCancelTerminalRoot $cancelTerminalMessage; Expected = $null },
        [pscustomobject]@{ Label = 'missing terminal message'; Root = New-StubCancelTerminalRoot; Expected = 'terminal message' },
        [pscustomobject]@{ Label = 'unqualified terminal text'; Root = New-StubCancelTerminalRoot $cancelTerminalText; Expected = 'terminal message' },
        [pscustomobject]@{ Label = 'other fixture status'; Root = New-StubCancelTerminalRoot ($cancelTerminalMessage -creplace '^Forest sample', 'Coast sample'); Expected = 'terminal message' },
        [pscustomobject]@{ Label = 'duplicate terminal status'; Root = New-StubCancelTerminalRoot @($cancelTerminalMessage, $cancelTerminalMessage); Expected = 'duplicated' },
        [pscustomobject]@{ Label = 'duplicate Activity footer'; Root = New-StubCancelTerminalRoot $cancelTerminalMessage -DuplicateFooter; Expected = 'Activity footer' },
        [pscustomobject]@{ Label = 'terminal text outside Activity'; Root = New-StubCancelTerminalRoot $cancelTerminalMessage -OutsideFooter; Expected = 'visible Activity status' },
        [pscustomobject]@{ Label = 'ordinary text in Activity'; Root = New-StubCancelTerminalRoot $cancelTerminalMessage -WrongRole; Expected = 'visible Activity status' },
        [pscustomobject]@{ Label = 'offscreen Activity status'; Root = New-StubCancelTerminalRoot $cancelTerminalMessage -Offscreen; Expected = 'visible Activity status' },
        [pscustomobject]@{ Label = 'residual progress indicator'; Root = New-StubCancelTerminalRoot $cancelTerminalMessage -Progress 1; Expected = 'progress indicator' },
        [pscustomobject]@{ Label = 'residual Cancel command'; Root = New-StubCancelTerminalRoot $cancelTerminalMessage -Commands 'Cancel'; Expected = 'Cancel command' }
    )
    foreach ($case in $cases) {
        $failure = Get-CancelTerminalFailure $case.Root
        if ($null -eq $case.Expected) {
            if ($failure) { throw "Cancel terminal witness stub control: the settled surface was rejected with '$failure'." }
        } elseif (!$failure -or $failure -notlike "*$($case.Expected)*") {
            throw "Cancel terminal witness stub control: '$($case.Label)' was not rejected as '$($case.Expected)' (got '$failure')."
        }
    }
    Write-Output 'PASS cancel terminal witness stub controls: only the unique visible fixture StatusBar in Activity with progress and Cancel absent was accepted.'
}

function Test-ActivityWitnessStub {
    $cases = @(
        [pscustomobject]@{ Label = 'running activity'; Names = @('Cancel'); Progress = 1; Offscreen = @(); Disabled = @(); Expected = $null },
        [pscustomobject]@{ Label = 'stale terminal notice with running activity'; Names = @($cancelTerminalMessage, 'Cancel'); Progress = 1; Offscreen = @(); Disabled = @(); Expected = $null },
        [pscustomobject]@{ Label = 'absent activity'; Names = @(); Progress = 0; Offscreen = @(); Disabled = @(); Expected = 'absent' },
        [pscustomobject]@{ Label = 'terminal activity'; Names = @($cancelTerminalMessage); Progress = 0; Offscreen = @(); Disabled = @(); Expected = 'terminal' },
        [pscustomobject]@{ Label = 'offscreen Cancel'; Names = @('Cancel'); Progress = 1; Offscreen = @('Cancel'); Disabled = @(); Expected = 'absent' },
        [pscustomobject]@{ Label = 'disabled Cancel'; Names = @('Cancel'); Progress = 1; Offscreen = @(); Disabled = @('Cancel'); Expected = 'absent' },
        [pscustomobject]@{ Label = 'duplicate-visible Cancel'; Names = @('Cancel', 'Cancel'); Progress = 1; Offscreen = @(); Disabled = @(); Expected = 'ambiguous' },
        [pscustomobject]@{ Label = 'duplicate terminal messages'; Names = @($cancelTerminalMessage, $cancelTerminalMessage); Progress = 0; Offscreen = @(); Disabled = @(); Expected = 'ambiguous' },
        [pscustomobject]@{ Label = 'ambiguous progress'; Names = @('Cancel'); Progress = 2; Offscreen = @(); Disabled = @(); Expected = 'ambiguous' }
    )
    foreach ($case in $cases) {
        $failure = Get-ActivityFailure (New-StubUiaRoot $case.Names $case.Progress $case.Offscreen $case.Disabled)
        if ($null -eq $case.Expected) {
            if ($failure) { throw "Activity witness stub control: '$($case.Label)' was rejected with '$failure'." }
        } elseif (!$failure -or $failure -notlike "*$($case.Expected)*") {
            throw "Activity witness stub control: '$($case.Label)' was not rejected as '$($case.Expected)' (got '$failure')."
        }
    }
    $expectFailure = {
        param([string]$Label, $Root, [string]$Boundary, [string]$Expected)
        $script:main = $Root
        $message = $null
        try { Assert-ActivityActive 'stub' $Boundary 0 } catch { $message = $_.Exception.Message }
        if (!$message) { throw "Activity witness stub control: '$Label' was accepted." }
        if ($message -notlike "*$Boundary the 'stub' sample*$Expected*") {
            throw "Activity witness stub control: '$Label' failed without '$Expected' phase context (got '$message')."
        }
    }
    $originalMain = $script:main
    try {
        $script:main = New-StubUiaRoot @('Cancel') 1
        Assert-ActivityActive 'stub' 'before' 0
        $script:main = New-StubUiaRoot @($cancelTerminalMessage, 'Cancel') 1
        Assert-ActivityActive 'stub' 'after' 0
        & $expectFailure 'terminal surface' (New-StubUiaRoot @($cancelTerminalMessage) 0) 'after' 'terminal'
        & $expectFailure 'offscreen Cancel surface' (New-StubUiaRoot @('Cancel') 1 @('Cancel')) 'before' 'absent'
        & $expectFailure 'disabled Cancel surface' (New-StubUiaRoot @('Cancel') 1 @() @('Cancel')) 'before' 'absent'
        & $expectFailure 'Cancel text with InvokePattern' (New-StubUiaRoot @('Cancel') 1 -TextNames 'Cancel') 'before' 'no visible enabled invokable Cancel button'
        & $expectFailure 'Cancel button without InvokePattern' (New-StubUiaRoot @('Cancel') 1 -NonInvokingNames 'Cancel') 'after' 'no visible enabled invokable Cancel button'
        & $expectFailure 'duplicate-visible Cancel surface' (New-StubUiaRoot @('Cancel', 'Cancel') 1) 'before' 'ambiguous'
        & $expectFailure 'absent surface' (New-StubUiaRoot @() 0) 'before' 'absent'
        & $expectFailure 'ambiguous surface' (New-StubUiaRoot @('Cancel') 2) 'before' 'ambiguous'
    } finally {
        $script:main = $originalMain
    }
    Write-Output 'PASS activity witness stub controls: running surfaces accepted; absent, terminal, offscreen, disabled, text-only, non-invoking, duplicate and ambiguous surfaces rejected with phase context.'
}

function Get-Percentile([double[]]$Values, [double]$Percentile) {
    if ($Values.Count -eq 0) { return $null }
    $sorted = @($Values | Sort-Object)
    $rank = [Math]::Ceiling($Percentile * $sorted.Count)
    $index = [Math]::Max(0, [int]$rank - 1)
    return [double]$sorted[$index]
}

function Format-Milliseconds($Value) {
    if ($null -eq $Value) { return 'n/a' }
    return [Convert]::ToString([double]$Value, $invariant)
}

function Quote-Argument([string]$Value) {
    return '"' + $Value.Replace('"', '\"') + '"'
}

# CDESK-63 cadence-comparison replay. Diagnostic only: it runs once, after
# the official cycle, on the same app process, and never edits or reuses the
# official loop, the official scroll rows or the scroll gap clock. Its receipt
# is one bounded machine line in summary.md that the wrapper validates; no
# free text enters it.
$CadenceFastMilliseconds = 80
$CadenceSlowMilliseconds = 160
$CadenceDose = 4
$CadencePollMilliseconds = 20
$CadenceMarkerWaitMilliseconds = 1200
# Quiet interval before a condition; the unmodified capture provides it.
$CadenceSettleMilliseconds = 1100
$CadenceResetAttempts = 2
$CadenceResetMaxBursts = 8
$CadenceDeadlineMilliseconds = 240000
$CadenceCensoringBoundMilliseconds = 1000

# Receipt fields in their exact published order. Counts start at 0, delta
# fields at n/a and the status at the harness-error token, so the machine line
# is well-formed even if the replay never starts.
$script:cadence = [ordered]@{
    replay_pairs = 0
    eligible_pairs = 0
    fallback_pairs = 0
    dose_mismatch_pairs = 0
    reset_failed_pairs = 0
    reset_failed_no_row = 0
    missing_marker_pairs = 0
    missing_marker_a = 0
    missing_marker_b = 0
    b_gt_a = 0
    a_gt_b = 0
    equal = 0
    median_delta_ms = 'n/a'
    iqr_delta_ms = 'n/a'
    min_delta_ms = 'n/a'
    max_delta_ms = 'n/a'
    order_ab_pairs = 0
    order_ab_b_gt_a = 0
    order_ab_a_gt_b = 0
    order_ab_equal = 0
    order_ab_median_delta_ms = 'n/a'
    order_ba_pairs = 0
    order_ba_b_gt_a = 0
    order_ba_a_gt_b = 0
    order_ba_equal = 0
    order_ba_median_delta_ms = 'n/a'
    input_kind_a_wheel = 0
    input_kind_a_fallback = 0
    input_kind_b_wheel = 0
    input_kind_b_fallback = 0
    all_gaps_pairs = 0
    all_gaps_a_n = 0
    all_gaps_a_median_ms = 'n/a'
    all_gaps_a_p95_ms = 'n/a'
    all_gaps_b_n = 0
    all_gaps_b_median_ms = 'n/a'
    all_gaps_b_p95_ms = 'n/a'
    all_gaps_b_gt_a = 0
    all_gaps_a_gt_b = 0
    all_gaps_equal = 0
    replay_status = 'inconclusive-harness-error'
}
$script:cadenceDeltas = [Collections.ArrayList]::new()
$script:cadenceOrderAbDeltas = [Collections.ArrayList]::new()
$script:cadenceOrderBaDeltas = [Collections.ArrayList]::new()
$script:cadenceAllGapsA = [Collections.ArrayList]::new()
$script:cadenceAllGapsB = [Collections.ArrayList]::new()
$script:cadenceStatus = 'inconclusive-harness-error'
$script:cadenceTimedOut = $false

function Format-CadenceNumber($Value) {
    return [Convert]::ToString([Math]::Round([double]$Value, 1), $invariant)
}

function Format-CadenceStatistic($Values, [string]$Statistic) {
    $array = [double[]]@($Values)
    if ($array.Count -eq 0) { return 'n/a' }
    if ($Statistic -eq 'median') { return Format-CadenceNumber (Get-Percentile $array 0.5) }
    if ($Statistic -eq 'iqr') { return Format-CadenceNumber ((Get-Percentile $array 0.75) - (Get-Percentile $array 0.25)) }
    if ($Statistic -eq 'min') { return Format-CadenceNumber (($array | Measure-Object -Minimum).Minimum) }
    if ($Statistic -eq 'max') { return Format-CadenceNumber (($array | Measure-Object -Maximum).Maximum) }
    return Format-CadenceNumber (Get-Percentile $array 0.95)
}

function Format-CadenceSummaryLine {
    $values = [ordered]@{}
    foreach ($key in $script:cadence.Keys) { $values[$key] = $script:cadence[$key] }
    $deltas = [double[]]@($script:cadenceDeltas)
    $orderAb = [double[]]@($script:cadenceOrderAbDeltas)
    $orderBa = [double[]]@($script:cadenceOrderBaDeltas)
    $gapsA = [double[]]@($script:cadenceAllGapsA)
    $gapsB = [double[]]@($script:cadenceAllGapsB)
    $values['median_delta_ms'] = Format-CadenceStatistic $deltas 'median'
    $values['iqr_delta_ms'] = Format-CadenceStatistic $deltas 'iqr'
    $values['min_delta_ms'] = Format-CadenceStatistic $deltas 'min'
    $values['max_delta_ms'] = Format-CadenceStatistic $deltas 'max'
    $values['order_ab_median_delta_ms'] = Format-CadenceStatistic $orderAb 'median'
    $values['order_ba_median_delta_ms'] = Format-CadenceStatistic $orderBa 'median'
    $values['all_gaps_a_n'] = $gapsA.Count
    $values['all_gaps_a_median_ms'] = Format-CadenceStatistic $gapsA 'median'
    $values['all_gaps_a_p95_ms'] = Format-CadenceStatistic $gapsA 'p95'
    $values['all_gaps_b_n'] = $gapsB.Count
    $values['all_gaps_b_median_ms'] = Format-CadenceStatistic $gapsB 'median'
    $values['all_gaps_b_p95_ms'] = Format-CadenceStatistic $gapsB 'p95'
    $values['replay_status'] = $script:cadenceStatus
    $tokens = foreach ($key in $values.Keys) { '{0}={1}' -f $key, $values[$key] }
    return 'cadence_replay ' + ($tokens -join ' ')
}

function Assert-CadenceForeground([IntPtr]$WindowHandle) {
    if ([GpuiResponsivenessWindows]::GetForegroundWindow() -eq $WindowHandle) { return }
    [GpuiResponsivenessWindows]::ShowWindow($WindowHandle, 9) > $null
    [GpuiResponsivenessWindows]::SetForegroundWindow($WindowHandle) > $null
    if ([GpuiResponsivenessWindows]::GetForegroundWindow() -ne $WindowHandle) {
        throw 'The disposable launcher lost the foreground before a cadence replay condition.'
    }
}

# Wheel-up reset to a stable start. The first visible row's name and top must
# be unchanged across two consecutive checks; the burst bound keeps it finite.
function Reset-CadenceList($WindowRectangle, [IntPtr]$WindowHandle) {
    $previousName = $null
    $previousTop = $null
    for ($burst = 1; $burst -le $CadenceResetMaxBursts; $burst++) {
        $row = Find-FirstVisibleRow $script:main $WindowRectangle
        if (!$row) { throw 'No visible library row was exposed during the cadence reset.' }
        $bounds = $row.Current.BoundingRectangle
        $name = $row.Current.Name
        if ($null -ne $previousName -and $name -eq $previousName -and [Math]::Abs($bounds.Top - $previousTop) -le 1) { return }
        $x = [int]($bounds.Left + ($bounds.Width / 2))
        $y = [int]($bounds.Top + ($bounds.Height / 2))
        for ($event = 1; $event -le $CadenceDose; $event++) {
            [GpuiResponsivenessWindows]::Wheel($WindowHandle, $x, $y, 120)
            if ($event -lt $CadenceDose) { Start-Sleep -Milliseconds $CadenceFastMilliseconds }
        }
        Start-Sleep -Milliseconds $CadenceFastMilliseconds
        $previousName = $name
        $previousTop = $bounds.Top
    }
    throw 'The library list did not settle at the top during the cadence reset.'
}

# Own marker drain: consumes scroll markers directly and never spells the
# official clear call, so the witness pin on its two occurrences still holds.
function Get-CadenceMarkers {
    Read-Markers
    foreach ($marker in @($script:markers | Where-Object { $_.Phase -eq 'scroll' -and !$_.Consumed })) {
        $marker.Consumed = $true
        $marker
    }
}

# Fixed dose, no break on a marker: pacing is the only manipulated variable.
function Invoke-CadenceBurst([string]$Condition, $Start, [IntPtr]$WindowHandle) {
    if ($Condition -eq 'A') { $pacing = $CadenceFastMilliseconds } else { $pacing = $CadenceSlowMilliseconds }
    $x = [int]($Start.Bounds.Left + ($Start.Bounds.Width / 2))
    $y = [int]($Start.Bounds.Top + ($Start.Bounds.Height / 2))
    $inputPosted = $script:runWatch.Elapsed.TotalMilliseconds
    $actionWatch = [Diagnostics.Stopwatch]::StartNew()
    for ($event = 1; $event -le $CadenceDose; $event++) {
        [GpuiResponsivenessWindows]::Wheel($WindowHandle, $x, $y, -120)
        if ($event -lt $CadenceDose) { Start-Sleep -Milliseconds $pacing }
    }
    $actionMilliseconds = $actionWatch.Elapsed.TotalMilliseconds
    # Collect for the whole marker window: the app may emit later gaps of the
    # same burst up to its 1 s sample window after the last offset change.
    $markerWatch = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds $CadencePollMilliseconds
        Read-Markers
    } while ($markerWatch.ElapsedMilliseconds -lt $CadenceMarkerWaitMilliseconds)
    return [pscustomobject]@{
        InputPosted = $inputPosted
        ActionMilliseconds = $actionMilliseconds
        Markers = @(Get-CadenceMarkers)
    }
}

function Invoke-CadenceCondition([int]$Round, [int]$Sample, [string]$Condition, [string]$Order, $Start, [IntPtr]$WindowHandle) {
    $burst = Invoke-CadenceBurst $Condition $Start $WindowHandle
    $markers = @($burst.Markers)
    $first = $null
    if ($markers.Count -gt 0) { $first = $markers[0] }
    $gaps = @($markers | ForEach-Object { [double]$_.Milliseconds })
    $firstGap = $null
    if ($null -ne $first) { $firstGap = [double]$first.Milliseconds }
    $inputToMarker = $null
    if ($null -ne $first) { $inputToMarker = [double]$first.ElapsedMilliseconds - $burst.InputPosted }
    $observation = '{0}; start "{1}" at y={2:F1}; order {3}; dose {4}; emitted gaps {5}' -f $Condition, $Start.Name, $Start.Bounds.Top, $Order, $CadenceDose, $gaps.Count
    Add-Sample 'scroll-cadence' $Round $Sample $first $burst.ActionMilliseconds $null $observation 'cadence replay; diagnostic only; never budgeted' 'wheel' $burst.InputPosted $inputToMarker $CadenceDose $Condition $Order
    foreach ($gap in $gaps) {
        if ($Condition -eq 'A') { $script:cadenceAllGapsA.Add($gap) > $null } else { $script:cadenceAllGapsB.Add($gap) > $null }
    }
    if ($Condition -eq 'A') { $script:cadence['input_kind_a_wheel'] += 1 } else { $script:cadence['input_kind_b_wheel'] += 1 }
    return [pscustomobject]@{
        Condition = $Condition
        Order = $Order
        HasMarker = ($null -ne $first)
        FirstGap = $firstGap
        WheelEvents = $CadenceDose
        InputKind = 'wheel'
        Gaps = $gaps
    }
}

# Rowed slots are partitioned exactly once across the five rowed classes, so
# eligible + fallback + dose + reset_failed + missing = replay_pairs. A
# rowless slot stays outside that identity in reset_failed_no_row.
function Add-CadenceSlotResult([string]$Classification, $Rows) {
    if ($Classification -eq 'no-row') {
        $script:cadence['reset_failed_no_row'] += 1
        return
    }
    if ($Classification -eq 'unclassified') { return }
    $script:cadence['replay_pairs'] += 1
    if ($Classification -eq 'reset-failed') {
        $script:cadence['reset_failed_pairs'] += 1
        return
    }
    $aRow = $null
    $bRow = $null
    foreach ($row in $Rows) {
        if ($row.Condition -eq 'A') { $aRow = $row } else { $bRow = $row }
    }
    if ($null -eq $aRow -or $null -eq $bRow) {
        $script:cadence['reset_failed_pairs'] += 1
        return
    }
    if ($aRow.InputKind -ne 'wheel' -or $bRow.InputKind -ne 'wheel') {
        $script:cadence['fallback_pairs'] += 1
        return
    }
    if ($aRow.WheelEvents -ne $CadenceDose -or $bRow.WheelEvents -ne $CadenceDose) {
        $script:cadence['dose_mismatch_pairs'] += 1
        return
    }
    if (!$aRow.HasMarker -or !$bRow.HasMarker) {
        $script:cadence['missing_marker_pairs'] += 1
        if (!$aRow.HasMarker) { $script:cadence['missing_marker_a'] += 1 }
        if (!$bRow.HasMarker) { $script:cadence['missing_marker_b'] += 1 }
        return
    }
    $script:cadence['eligible_pairs'] += 1
    $delta = [double]$bRow.FirstGap - [double]$aRow.FirstGap
    $script:cadenceDeltas.Add($delta) > $null
    if ($delta -gt 0) { $script:cadence['b_gt_a'] += 1 }
    elseif ($delta -lt 0) { $script:cadence['a_gt_b'] += 1 }
    else { $script:cadence['equal'] += 1 }
    if ($aRow.Order -eq 'AB') {
        $script:cadence['order_ab_pairs'] += 1
        $script:cadenceOrderAbDeltas.Add($delta) > $null
        if ($delta -gt 0) { $script:cadence['order_ab_b_gt_a'] += 1 }
        elseif ($delta -lt 0) { $script:cadence['order_ab_a_gt_b'] += 1 }
        else { $script:cadence['order_ab_equal'] += 1 }
    } else {
        $script:cadence['order_ba_pairs'] += 1
        $script:cadenceOrderBaDeltas.Add($delta) > $null
        if ($delta -gt 0) { $script:cadence['order_ba_b_gt_a'] += 1 }
        elseif ($delta -lt 0) { $script:cadence['order_ba_a_gt_b'] += 1 }
        else { $script:cadence['order_ba_equal'] += 1 }
    }
    if ($aRow.Gaps.Count -gt 0 -and $bRow.Gaps.Count -gt 0) {
        $aMax = ($aRow.Gaps | Measure-Object -Maximum).Maximum
        $bMax = ($bRow.Gaps | Measure-Object -Maximum).Maximum
        if ($aMax -lt $CadenceCensoringBoundMilliseconds -and $bMax -lt $CadenceCensoringBoundMilliseconds) {
            $script:cadence['all_gaps_pairs'] += 1
            $secondary = (Get-Percentile ([double[]]($bRow.Gaps)) 0.5) - (Get-Percentile ([double[]]($aRow.Gaps)) 0.5)
            if ($secondary -gt 0) { $script:cadence['all_gaps_b_gt_a'] += 1 }
            elseif ($secondary -lt 0) { $script:cadence['all_gaps_a_gt_b'] += 1 }
            else { $script:cadence['all_gaps_equal'] += 1 }
        }
    }
}

function Invoke-CadenceSlot([int]$Round, [int]$Sample, [int]$Ordinal, $WindowRectangle, [IntPtr]$WindowHandle) {
    $order = 'BA'
    if ($Ordinal % 2 -eq 1) { $order = 'AB' }
    $firstCondition = $order.Substring(0, 1)
    $secondCondition = $order.Substring(1, 1)
    $rows = [Collections.ArrayList]::new()
    $classification = $null
    try {
        try {
            Assert-CadenceForeground $WindowHandle
            Reset-CadenceList $WindowRectangle $WindowHandle
            $start = Get-IsolatedScrollStart $WindowRectangle
        } catch {
            $classification = 'no-row'
            return
        }
        $rows.Add((Invoke-CadenceCondition $Round $Sample $firstCondition $order $start $WindowHandle)) > $null
        $secondStart = $null
        for ($attempt = 1; $attempt -le $CadenceResetAttempts; $attempt++) {
            $candidate = $null
            try {
                Assert-CadenceForeground $WindowHandle
                Reset-CadenceList $WindowRectangle $WindowHandle
                $candidate = Get-IsolatedScrollStart $WindowRectangle
            } catch {
                $candidate = $null
            }
            if ($null -ne $candidate -and $candidate.Name -eq $start.Name -and [Math]::Abs($candidate.Bounds.Top - $start.Bounds.Top) -le 1) {
                $secondStart = $candidate
                break
            }
        }
        if ($null -eq $secondStart) {
            $classification = 'reset-failed'
            return
        }
        $rows.Add((Invoke-CadenceCondition $Round $Sample $secondCondition $order $secondStart $WindowHandle)) > $null
        $classification = 'paired'
    } finally {
        # Keeps the ledger consistent even if a non-reset exception unwinds
        # through this slot: a rowed slot is a failed pair, never a lost row.
        if ($null -eq $classification -and $rows.Count -gt 0) { $classification = 'reset-failed' }
        if ($null -eq $classification) { $classification = 'unclassified' }
        Add-CadenceSlotResult $classification $rows
    }
}

function Get-CadenceStatus {
    if ($script:cadenceTimedOut) { return 'inconclusive-timeout' }
    if ($script:cadence['fallback_pairs'] -gt 0) { return 'inconclusive-fallback' }
    if ($script:cadence['dose_mismatch_pairs'] -gt 0) { return 'inconclusive-dose' }
    if ($script:cadence['missing_marker_pairs'] -ge 4 -or
        $script:cadence['missing_marker_b'] -gt ($script:cadence['missing_marker_a'] + 2)) { return 'inconclusive-missing-marker' }
    if ($script:cadence['eligible_pairs'] -lt 6 -or
        $script:cadence['order_ab_pairs'] -eq 0 -or $script:cadence['order_ba_pairs'] -eq 0) { return 'inconclusive-too-few-pairs' }
    $orderAbMedian = Get-Percentile ([double[]]@($script:cadenceOrderAbDeltas)) 0.5
    $orderBaMedian = Get-Percentile ([double[]]@($script:cadenceOrderBaDeltas)) 0.5
    if (($orderAbMedian -gt 0 -and $orderBaMedian -lt 0) -or ($orderAbMedian -lt 0 -and $orderBaMedian -gt 0)) {
        return 'inconclusive-order-sign'
    }
    if ($script:cadence['all_gaps_pairs'] -eq 0) { return 'inconclusive-all-gaps-censored' }
    return 'ok'
}

function Invoke-CadenceReplay([IntPtr]$WindowHandle) {
    $replayWatch = [Diagnostics.Stopwatch]::StartNew()
    try {
        $windowRectangle = $script:main.Current.BoundingRectangle
        $ordinal = 0
        for ($round = 1; $round -le $Rounds; $round++) {
            for ($sample = 1; $sample -le $SamplesPerRound; $sample++) {
                if ($replayWatch.ElapsedMilliseconds -ge $CadenceDeadlineMilliseconds) {
                    $script:cadenceTimedOut = $true
                    break
                }
                $ordinal++
                Invoke-CadenceSlot $round $sample $ordinal $windowRectangle $WindowHandle
            }
            if ($script:cadenceTimedOut) { break }
        }
        $script:cadenceStatus = Get-CadenceStatus
    } catch {
        $script:cadenceStatus = 'inconclusive-harness-error'
    } finally {
        # Always written before the summary is exported, even when nothing ran.
        $script:cadenceSummaryLine = Format-CadenceSummaryLine
    }
}

$script:cadenceSummaryLine = Format-CadenceSummaryLine

# CDESK-63 matched loaded/idle replay. Diagnostic only, like the cadence
# replay: it runs once after it, on the same app process, and never edits the
# official loop, its rows, the cancel sample or the scroll gap clock. Both
# conditions post the same fixed wheel dose at the same pacing; only the
# synthetic-activity state differs (I = idle, L = loaded). Its receipt is one
# bounded machine line in summary.md that the wrapper validates; no free text
# enters it.
$LoadReplayPacingMilliseconds = $CadenceFastMilliseconds
$LoadReplayDose = $CadenceDose
$LoadReplayDeadlineMilliseconds = 240000

# Receipt fields in their exact published order. Counts start at 0, delta
# fields at n/a and the status at the harness-error token, so the machine line
# is well-formed even if the replay never starts.
$script:loadReplay = [ordered]@{
    pairs = 0
    eligible_pairs = 0
    fallback_pairs = 0
    dose_mismatch_pairs = 0
    reset_failed_pairs = 0
    reset_failed_no_row = 0
    state_setup_failed_pairs = 0
    missing_marker_pairs = 0
    missing_marker_i = 0
    missing_marker_l = 0
    l_gt_i = 0
    i_gt_l = 0
    equal = 0
    median_delta_ms = 'n/a'
    iqr_delta_ms = 'n/a'
    min_delta_ms = 'n/a'
    max_delta_ms = 'n/a'
    order_il_pairs = 0
    order_il_l_gt_i = 0
    order_il_i_gt_l = 0
    order_il_equal = 0
    order_il_median_delta_ms = 'n/a'
    order_li_pairs = 0
    order_li_l_gt_i = 0
    order_li_i_gt_l = 0
    order_li_equal = 0
    order_li_median_delta_ms = 'n/a'
    input_kind_i_wheel = 0
    input_kind_i_fallback = 0
    input_kind_l_wheel = 0
    input_kind_l_fallback = 0
    wheel_events_i_ok = 0
    wheel_events_l_ok = 0
    all_gaps_pairs = 0
    all_gaps_i_n = 0
    all_gaps_i_median_ms = 'n/a'
    all_gaps_i_p95_ms = 'n/a'
    all_gaps_l_n = 0
    all_gaps_l_median_ms = 'n/a'
    all_gaps_l_p95_ms = 'n/a'
    all_gaps_l_gt_i = 0
    all_gaps_i_gt_l = 0
    all_gaps_equal = 0
    load_replay_status = 'inconclusive-harness-error'
}
$script:loadReplayDeltas = [Collections.ArrayList]::new()
$script:loadReplayOrderIlDeltas = [Collections.ArrayList]::new()
$script:loadReplayOrderLiDeltas = [Collections.ArrayList]::new()
$script:loadReplayAllGapsI = [Collections.ArrayList]::new()
$script:loadReplayAllGapsL = [Collections.ArrayList]::new()
$script:loadReplayStatus = 'inconclusive-harness-error'
$script:loadReplayTimedOut = $false
# Unconsumed progress markers that already existed when the replay started
# belong to the official loop. Only markers after this baseline are drained.
$script:loadReplayProgressBaseline = 0

function Format-LoadReplaySummaryLine {
    $values = [ordered]@{}
    foreach ($key in $script:loadReplay.Keys) { $values[$key] = $script:loadReplay[$key] }
    $deltas = [double[]]@($script:loadReplayDeltas)
    $orderIl = [double[]]@($script:loadReplayOrderIlDeltas)
    $orderLi = [double[]]@($script:loadReplayOrderLiDeltas)
    $gapsI = [double[]]@($script:loadReplayAllGapsI)
    $gapsL = [double[]]@($script:loadReplayAllGapsL)
    $values['median_delta_ms'] = Format-CadenceStatistic $deltas 'median'
    $values['iqr_delta_ms'] = Format-CadenceStatistic $deltas 'iqr'
    $values['min_delta_ms'] = Format-CadenceStatistic $deltas 'min'
    $values['max_delta_ms'] = Format-CadenceStatistic $deltas 'max'
    $values['order_il_median_delta_ms'] = Format-CadenceStatistic $orderIl 'median'
    $values['order_li_median_delta_ms'] = Format-CadenceStatistic $orderLi 'median'
    $values['all_gaps_i_n'] = $gapsI.Count
    $values['all_gaps_i_median_ms'] = Format-CadenceStatistic $gapsI 'median'
    $values['all_gaps_i_p95_ms'] = Format-CadenceStatistic $gapsI 'p95'
    $values['all_gaps_l_n'] = $gapsL.Count
    $values['all_gaps_l_median_ms'] = Format-CadenceStatistic $gapsL 'median'
    $values['all_gaps_l_p95_ms'] = Format-CadenceStatistic $gapsL 'p95'
    $values['load_replay_status'] = $script:loadReplayStatus
    $tokens = foreach ($key in $values.Keys) { '{0}={1}' -f $key, $values[$key] }
    return 'load_replay ' + ($tokens -join ' ')
}

# Starts the synthetic activity with the same UIA click as Start-Activity,
# but records no sample row: the load replay owns no official evidence.
function Start-LoadReplayActivity {
    $start = Wait-Value {
        $button = Named-Control $script:main 'Start synthetic activity'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'Start synthetic activity is unavailable for the load replay.' 8000
    Invoke-Control $start
}

# Restores idle without the official cancel sample: click Cancel, wait for
# Start to return, consume the cancel-ack marker and assert the terminal UIA
# state. No row is recorded and no cancel-proof evidence is mutated.
function Stop-LoadReplayActivity {
    $cancel = Wait-Value {
        $button = Named-Control $script:main 'Cancel'
        if ($button -and $button.Current.IsEnabled -and !$button.Current.IsOffscreen) { $button }
    } 'Cancel is unavailable while the load replay activity is running.' 5000
    $null = Clear-Markers 'cancel-ack'
    Invoke-Control $cancel
    Wait-Value {
        $start = Named-Control $script:main 'Start synthetic activity'
        $cancelControl = Named-Control $script:main 'Cancel'
        $stillCancelling = $cancelControl -and $cancelControl.Current.IsEnabled -and !$cancelControl.Current.IsOffscreen
        if ($start -and $start.Current.IsEnabled -and !$stillCancelling) { $true }
    } 'Cancel did not restore the Start synthetic activity command after the load replay.' 10000 > $null
    $null = Wait-Marker 'cancel-ack' 10000
    Assert-CancelTerminalState $script:main
}

# The idle condition must observe no running activity surface. A terminal
# cancellation notice may remain; it is not a running progress/Cancel pair.
function Assert-LoadReplayIdle([string]$Boundary) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        $progress = Count-Progress $script:main
        $cancel = @(Get-VisibleEnabledInvokableButton $script:main 'Cancel')
        $failure = $null
        if ($progress -ne 0) { $failure = "progress indicators: $progress" }
        elseif ($cancel.Count -ne 0) { $failure = "Cancel commands: $($cancel.Count)" }
        else { return }
        Start-Sleep -Milliseconds 40
    } while ($watch.ElapsedMilliseconds -lt 2000)
    throw "The idle load replay condition was not idle $Boundary the 'load-replay' burst: $failure."
}

# The synthetic activity emits progress-repaint markers during loaded bursts.
# They are consumed here, deliberately and without Add-Sample: only markers
# after the replay baseline are drained, so the official post-diagnostic drain
# still records exactly the progress markers that existed before this replay and
# the official progress-repaint budget rows are unchanged by the diagnostic.
function Clear-LoadReplayProgressMarkers {
    Read-Markers
    $progress = @($script:markers | Where-Object { $_.Phase -eq 'progress-repaint' -and !$_.Consumed })
    for ($index = $script:loadReplayProgressBaseline; $index -lt $progress.Count; $index++) {
        $progress[$index].Consumed = $true
    }
}

# Fixed dose at one pacing for both conditions: load state is the only
# manipulated variable. Progress markers are ignored on purpose (see
# Clear-LoadReplayProgressMarkers); only scroll markers are collected.
function Invoke-LoadReplayBurst($Start, [IntPtr]$WindowHandle) {
    $x = [int]($Start.Bounds.Left + ($Start.Bounds.Width / 2))
    $y = [int]($Start.Bounds.Top + ($Start.Bounds.Height / 2))
    $inputPosted = $script:runWatch.Elapsed.TotalMilliseconds
    $actionWatch = [Diagnostics.Stopwatch]::StartNew()
    for ($event = 1; $event -le $LoadReplayDose; $event++) {
        [GpuiResponsivenessWindows]::Wheel($WindowHandle, $x, $y, -120)
        if ($event -lt $LoadReplayDose) { Start-Sleep -Milliseconds $LoadReplayPacingMilliseconds }
    }
    $actionMilliseconds = $actionWatch.Elapsed.TotalMilliseconds
    # Same marker window as the cadence burst: the app may emit later gaps of
    # the same burst up to its 1 s sample window after the last offset change.
    $markerWatch = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds $CadencePollMilliseconds
        Read-Markers
    } while ($markerWatch.ElapsedMilliseconds -lt $CadenceMarkerWaitMilliseconds)
    return [pscustomobject]@{
        InputPosted = $inputPosted
        ActionMilliseconds = $actionMilliseconds
        Markers = @(Get-CadenceMarkers)
    }
}

function Invoke-LoadReplayCondition([int]$Round, [int]$Sample, [string]$Condition, [string]$Order, $Start, [IntPtr]$WindowHandle) {
    $loaded = $Condition -eq 'L'
    $activityStarted = $false
    $stateSetupFailed = $false
    $burst = $null
    try {
        if ($loaded) {
            Start-LoadReplayActivity
            $activityStarted = $true
            Assert-ActivityActive 'load-replay' 'before'
        } else {
            Assert-LoadReplayIdle 'before'
        }
        $burst = Invoke-LoadReplayBurst $Start $WindowHandle
    } finally {
        if ($activityStarted) {
            try {
                Stop-LoadReplayActivity
            } catch {
                $stateSetupFailed = $true
            }
        }
        Clear-LoadReplayProgressMarkers
    }
    if ($null -eq $burst) { throw 'The load replay burst did not run.' }
    $markers = @($burst.Markers)
    $first = $null
    if ($markers.Count -gt 0) { $first = $markers[0] }
    $gaps = @($markers | ForEach-Object { [double]$_.Milliseconds })
    $firstGap = $null
    if ($null -ne $first) { $firstGap = [double]$first.Milliseconds }
    $inputToMarker = $null
    if ($null -ne $first) { $inputToMarker = [double]$first.ElapsedMilliseconds - $burst.InputPosted }
    $state = 'idle'
    if ($loaded) { $state = 'loaded' }
    $observation = '{0}; {1}; start "{2}" at y={3:F1}; order {4}; dose {5}; emitted gaps {6}' -f $Condition, $state, $Start.Name, $Start.Bounds.Top, $Order, $LoadReplayDose, $gaps.Count
    Add-Sample 'scroll-load' $Round $Sample $first $burst.ActionMilliseconds $null $observation 'load replay; diagnostic only; never budgeted' 'wheel' $burst.InputPosted $inputToMarker $LoadReplayDose $Condition $Order
    foreach ($gap in $gaps) {
        if ($Condition -eq 'I') { $script:loadReplayAllGapsI.Add($gap) > $null } else { $script:loadReplayAllGapsL.Add($gap) > $null }
    }
    return [pscustomobject]@{
        Condition = $Condition
        Order = $Order
        HasMarker = ($null -ne $first)
        FirstGap = $firstGap
        WheelEvents = $LoadReplayDose
        InputKind = 'wheel'
        Gaps = $gaps
        StateSetupFailed = $stateSetupFailed
    }
}

# Rowed slots are partitioned exactly once across the six rowed classes, so
# eligible + fallback + dose + reset_failed + state_setup + missing = pairs. A
# rowless slot stays outside that identity in reset_failed_no_row.
function Add-LoadReplaySlotResult([string]$Classification, $Rows) {
    if ($Classification -eq 'no-row') {
        $script:loadReplay['reset_failed_no_row'] += 1
        return
    }
    if ($Classification -eq 'unclassified') { return }
    $script:loadReplay['pairs'] += 1
    if ($Classification -eq 'reset-failed') {
        $script:loadReplay['reset_failed_pairs'] += 1
        return
    }
    if ($Classification -eq 'state-setup') {
        $script:loadReplay['state_setup_failed_pairs'] += 1
        return
    }
    $iRow = $null
    $lRow = $null
    foreach ($row in $Rows) {
        if ($row.Condition -eq 'I') { $iRow = $row } else { $lRow = $row }
    }
    if ($null -eq $iRow -or $null -eq $lRow) {
        $script:loadReplay['reset_failed_pairs'] += 1
        return
    }
    if ($iRow.InputKind -eq 'wheel') { $script:loadReplay['input_kind_i_wheel'] += 1 } else { $script:loadReplay['input_kind_i_fallback'] += 1 }
    if ($lRow.InputKind -eq 'wheel') { $script:loadReplay['input_kind_l_wheel'] += 1 } else { $script:loadReplay['input_kind_l_fallback'] += 1 }
    if ($iRow.WheelEvents -eq $LoadReplayDose) { $script:loadReplay['wheel_events_i_ok'] += 1 }
    if ($lRow.WheelEvents -eq $LoadReplayDose) { $script:loadReplay['wheel_events_l_ok'] += 1 }
    if ($iRow.InputKind -ne 'wheel' -or $lRow.InputKind -ne 'wheel') {
        $script:loadReplay['fallback_pairs'] += 1
        return
    }
    if ($iRow.WheelEvents -ne $LoadReplayDose -or $lRow.WheelEvents -ne $LoadReplayDose) {
        $script:loadReplay['dose_mismatch_pairs'] += 1
        return
    }
    if (!$iRow.HasMarker -or !$lRow.HasMarker) {
        $script:loadReplay['missing_marker_pairs'] += 1
        if (!$iRow.HasMarker) { $script:loadReplay['missing_marker_i'] += 1 }
        if (!$lRow.HasMarker) { $script:loadReplay['missing_marker_l'] += 1 }
        return
    }
    $script:loadReplay['eligible_pairs'] += 1
    $delta = [double]$lRow.FirstGap - [double]$iRow.FirstGap
    $script:loadReplayDeltas.Add($delta) > $null
    if ($delta -gt 0) { $script:loadReplay['l_gt_i'] += 1 }
    elseif ($delta -lt 0) { $script:loadReplay['i_gt_l'] += 1 }
    else { $script:loadReplay['equal'] += 1 }
    if ($iRow.Order -eq 'IL') {
        $script:loadReplay['order_il_pairs'] += 1
        $script:loadReplayOrderIlDeltas.Add($delta) > $null
        if ($delta -gt 0) { $script:loadReplay['order_il_l_gt_i'] += 1 }
        elseif ($delta -lt 0) { $script:loadReplay['order_il_i_gt_l'] += 1 }
        else { $script:loadReplay['order_il_equal'] += 1 }
    } else {
        $script:loadReplay['order_li_pairs'] += 1
        $script:loadReplayOrderLiDeltas.Add($delta) > $null
        if ($delta -gt 0) { $script:loadReplay['order_li_l_gt_i'] += 1 }
        elseif ($delta -lt 0) { $script:loadReplay['order_li_i_gt_l'] += 1 }
        else { $script:loadReplay['order_li_equal'] += 1 }
    }
    if ($iRow.Gaps.Count -gt 0 -and $lRow.Gaps.Count -gt 0) {
        $iMax = ($iRow.Gaps | Measure-Object -Maximum).Maximum
        $lMax = ($lRow.Gaps | Measure-Object -Maximum).Maximum
        if ($iMax -lt $CadenceCensoringBoundMilliseconds -and $lMax -lt $CadenceCensoringBoundMilliseconds) {
            $script:loadReplay['all_gaps_pairs'] += 1
            $secondary = (Get-Percentile ([double[]]($lRow.Gaps)) 0.5) - (Get-Percentile ([double[]]($iRow.Gaps)) 0.5)
            if ($secondary -gt 0) { $script:loadReplay['all_gaps_l_gt_i'] += 1 }
            elseif ($secondary -lt 0) { $script:loadReplay['all_gaps_i_gt_l'] += 1 }
            else { $script:loadReplay['all_gaps_equal'] += 1 }
        }
    }
}

function Invoke-LoadReplaySlot([int]$Round, [int]$Sample, [int]$Ordinal, $WindowRectangle, [IntPtr]$WindowHandle) {
    $order = 'LI'
    if ($Ordinal % 2 -eq 1) { $order = 'IL' }
    $firstCondition = $order.Substring(0, 1)
    $secondCondition = $order.Substring(1, 1)
    $rows = [Collections.ArrayList]::new()
    $classification = $null
    try {
        try {
            Assert-CadenceForeground $WindowHandle
            Reset-CadenceList $WindowRectangle $WindowHandle
            $start = Get-IsolatedScrollStart $WindowRectangle
        } catch {
            $classification = 'no-row'
            return
        }
        try {
            $row = Invoke-LoadReplayCondition $Round $Sample $firstCondition $order $start $WindowHandle
        } catch {
            $classification = 'state-setup'
            return
        }
        $rows.Add($row) > $null
        if ($row.StateSetupFailed) { $classification = 'state-setup'; return }
        $secondStart = $null
        for ($attempt = 1; $attempt -le $CadenceResetAttempts; $attempt++) {
            $candidate = $null
            try {
                Assert-CadenceForeground $WindowHandle
                Reset-CadenceList $WindowRectangle $WindowHandle
                $candidate = Get-IsolatedScrollStart $WindowRectangle
            } catch {
                $candidate = $null
            }
            if ($null -ne $candidate -and $candidate.Name -eq $start.Name -and [Math]::Abs($candidate.Bounds.Top - $start.Bounds.Top) -le 1) {
                $secondStart = $candidate
                break
            }
        }
        if ($null -eq $secondStart) {
            $classification = 'reset-failed'
            return
        }
        try {
            $row = Invoke-LoadReplayCondition $Round $Sample $secondCondition $order $secondStart $WindowHandle
        } catch {
            $classification = 'state-setup'
            return
        }
        $rows.Add($row) > $null
        if ($row.StateSetupFailed) { $classification = 'state-setup'; return }
        $classification = 'paired'
    } finally {
        # Keeps the ledger consistent even if a non-reset exception unwinds
        # through this slot: a rowed slot is a failed pair, never a lost row.
        if ($null -eq $classification -and $rows.Count -gt 0) { $classification = 'state-setup' }
        if ($null -eq $classification) { $classification = 'unclassified' }
        Add-LoadReplaySlotResult $classification $rows
    }
}

function Get-LoadReplayStatus {
    if ($script:loadReplayTimedOut) { return 'inconclusive-timeout' }
    if ($script:loadReplay['state_setup_failed_pairs'] -gt 0) { return 'inconclusive-state-setup' }
    if ($script:loadReplay['fallback_pairs'] -gt 0) { return 'inconclusive-fallback' }
    if ($script:loadReplay['dose_mismatch_pairs'] -gt 0) { return 'inconclusive-dose' }
    if ($script:loadReplay['missing_marker_pairs'] -ge 4 -or
        $script:loadReplay['missing_marker_l'] -gt ($script:loadReplay['missing_marker_i'] + 2)) { return 'inconclusive-missing-marker' }
    if ($script:loadReplay['eligible_pairs'] -lt 6 -or
        $script:loadReplay['order_il_pairs'] -eq 0 -or $script:loadReplay['order_li_pairs'] -eq 0) { return 'inconclusive-too-few-pairs' }
    $orderIlMedian = Get-Percentile ([double[]]@($script:loadReplayOrderIlDeltas)) 0.5
    $orderLiMedian = Get-Percentile ([double[]]@($script:loadReplayOrderLiDeltas)) 0.5
    if (($orderIlMedian -gt 0 -and $orderLiMedian -lt 0) -or ($orderIlMedian -lt 0 -and $orderLiMedian -gt 0)) {
        return 'inconclusive-order-sign'
    }
    if ($script:loadReplay['all_gaps_pairs'] -eq 0) { return 'inconclusive-all-gaps-censored' }
    return 'ok'
}

function Invoke-LoadReplay([IntPtr]$WindowHandle) {
    $replayWatch = [Diagnostics.Stopwatch]::StartNew()
    try {
        $windowRectangle = $script:main.Current.BoundingRectangle
        # Protect progress markers that predate the replay: they belong to the
        # official loop and must still reach its unchanged drain.
        Read-Markers
        $script:loadReplayProgressBaseline = @($script:markers | Where-Object { $_.Phase -eq 'progress-repaint' -and !$_.Consumed }).Count
        $ordinal = 0
        for ($round = 1; $round -le $Rounds; $round++) {
            for ($sample = 1; $sample -le $SamplesPerRound; $sample++) {
                if ($replayWatch.ElapsedMilliseconds -ge $LoadReplayDeadlineMilliseconds) {
                    $script:loadReplayTimedOut = $true
                    break
                }
                $ordinal++
                Invoke-LoadReplaySlot $round $sample $ordinal $windowRectangle $WindowHandle
            }
            if ($script:loadReplayTimedOut) { break }
        }
        $script:loadReplayStatus = Get-LoadReplayStatus
    } catch {
        $script:loadReplayStatus = 'inconclusive-harness-error'
    } finally {
        # Always written before the summary is exported, even when nothing ran.
        $script:loadReplaySummaryLine = Format-LoadReplaySummaryLine
    }
}

$script:loadReplaySummaryLine = Format-LoadReplaySummaryLine

$repoRoot = Split-Path -Parent $PSScriptRoot
$executablePath = (Resolve-Path -LiteralPath $Executable).Path
$executableHash = (Get-FileHash -LiteralPath $executablePath -Algorithm SHA256).Hash
if (![IO.Path]::IsPathRooted($EvidenceDirectory)) {
    $EvidenceDirectory = Join-Path $repoRoot $EvidenceDirectory
}
$runId = Get-Date -Format 'yyyyMMdd-HHmmss'
$evidencePath = [IO.Path]::GetFullPath($EvidenceDirectory)
[IO.Directory]::CreateDirectory($evidencePath) > $null
$runDirectory = Join-Path $evidencePath $runId
New-Item -ItemType Directory -Path $runDirectory > $null
$privateDirectory = Join-Path $runDirectory 'private'
[IO.Directory]::CreateDirectory($privateDirectory) > $null
$fixtureRoot = Join-Path $runDirectory 'fixture-large'
$stdoutPath = Join-Path $runDirectory 'app-stdout.txt'
$stderrPath = Join-Path $runDirectory 'app-stderr.txt'
$seedOutPath = Join-Path $runDirectory 'seed-stdout.txt'
$seedErrPath = Join-Path $runDirectory 'seed-stderr.txt'
$readyPath = Join-Path $runDirectory 'first-frame.txt'
$csvPath = Join-Path $runDirectory 'responsiveness.csv'
$summaryPath = Join-Path $runDirectory 'summary.md'
$treePath = Join-Path $runDirectory 'uia-main-tree.txt'
$script:rows = [Collections.ArrayList]::new()
$script:markers = [Collections.ArrayList]::new()
$script:scrollGaps = [Collections.ArrayList]::new()
$script:parsedMarkers = 0
$script:markerRegex = [regex]'(?m)^CARBON_INTERACTION\s+(?<phase>[a-z-]+)\s+(?<milliseconds>[0-9]+(?:\.[0-9]+)?)\s*$'
$script:lastSelected = ''
$script:process = $null
$script:stdoutJob = $null
$script:stderrJob = $null
$script:main = $null
$script:stdoutPath = $stdoutPath
$script:stderrPath = $stderrPath
$script:runWatch = [Diagnostics.Stopwatch]::StartNew()

Test-CancelTerminalWitnessStub
Test-ActivityWitnessStub

$seedArguments = @(
    '--seed-fixtures', 'large',
    '--seed-only',
    '--fixture-root', $fixtureRoot
) | ForEach-Object { Quote-Argument $_ }
$seedLine = $seedArguments -join ' '
$seed = Start-Process -FilePath $executablePath -ArgumentList $seedLine -PassThru -Wait `
    -RedirectStandardOutput $seedOutPath -RedirectStandardError $seedErrPath
if ($seed.ExitCode -ne 0) {
    $seedError = ''
    if (Test-Path -LiteralPath $seedErrPath) { $seedError = Get-Content -LiteralPath $seedErrPath -Raw }
    throw "Seeding the large fixture failed with exit code $($seed.ExitCode). $seedError"
}

# The large fixture defaults to Worlds. Benchmark its instance rail only.
[IO.File]::WriteAllText((Join-Path $fixtureRoot 'personal/library-mode.json'), '{"version":1,"mode":"instances"}')

$launchArguments = @(
    '--fixture-root', $fixtureRoot,
    '--fixture-activity',
    '--ready-file', $readyPath
) | ForEach-Object { Quote-Argument $_ }
$launchLine = $launchArguments -join ' '
$startInfo = New-Object Diagnostics.ProcessStartInfo
$startInfo.FileName = $executablePath
$startInfo.Arguments = $launchLine
$startInfo.UseShellExecute = $false
$startInfo.RedirectStandardOutput = $true
$startInfo.RedirectStandardError = $true
$startInfo.EnvironmentVariables['TEMP'] = $privateDirectory
$startInfo.EnvironmentVariables['TMP'] = $privateDirectory
$startInfo.EnvironmentVariables['CARBON_RESPONSIVENESS'] = '1'
$startInfo.EnvironmentVariables['GPUI_DISABLE_DIRECT_COMPOSITION'] = '1'
$script:process = New-Object Diagnostics.Process
$script:process.StartInfo = $startInfo
$script:stdoutJob = Register-ObjectEvent -InputObject $script:process -EventName OutputDataReceived -Action {
    $line = $EventArgs.Data
    if ($null -ne $line) {
        [IO.File]::AppendAllText($event.MessageData, $line + "`n", [Text.Encoding]::ASCII)
    }
} -MessageData $stdoutPath
$script:stderrJob = Register-ObjectEvent -InputObject $script:process -EventName ErrorDataReceived -Action {
    $line = $EventArgs.Data
    if ($null -ne $line) {
        [IO.File]::AppendAllText($event.MessageData, $line + "`n", [Text.Encoding]::ASCII)
    }
} -MessageData $stderrPath
$script:process.Start() > $null
$script:process.BeginOutputReadLine()
$script:process.BeginErrorReadLine()

$failure = $null
try {
    Wait-Value {
        if ($script:process.HasExited) {
            $tail = ''
            if (Test-Path -LiteralPath $stderrPath) { $tail = (Get-Content -LiteralPath $stderrPath -Tail 20) -join ' ' }
            throw "GPUI exited before UIA inspection with code $($script:process.ExitCode). $tail"
        }
        $script:process.Refresh()
        if ($script:process.MainWindowHandle -ne [IntPtr]::Zero) {
            $uia::FromHandle($script:process.MainWindowHandle)
        }
    } 'GPUI main window was unavailable.' 30000 > $null
    $script:main = $uia::FromHandle($script:process.MainWindowHandle)
    if (!$script:main) { throw 'GPUI main window was unavailable.' }
    Wait-Value { Named-Control $script:main 'Find an instance' } 'GPUI library controls are missing from UIA.' 20000 > $null
    Wait-Value { Named-Control $script:main 'Start synthetic activity' } 'The synthetic activity command is missing.' 12000 > $null
    $treeCount = Save-Tree $script:main $treePath
    $windowHandle = [IntPtr]::new($script:main.Current.NativeWindowHandle)
    [GpuiResponsivenessWindows]::ShowWindow($windowHandle, 9) > $null
    [GpuiResponsivenessWindows]::SetForegroundWindow($windowHandle) > $null
    Wait-Value { [GpuiResponsivenessWindows]::GetForegroundWindow() -eq $windowHandle } 'The disposable launcher did not reach the foreground.' 8000 > $null
    $windowRectangle = $script:main.Current.BoundingRectangle
    $readyMilliseconds = $null
    if (Test-Path -LiteralPath $readyPath) {
        $ready = Get-Content -LiteralPath $readyPath -Raw
        if ($ready -match '^CARBON_LIBRARY_READY ([0-9]+)') {
            $readyMilliseconds = [double]::Parse($Matches[1], $invariant)
        } else {
            throw "Unexpected ready marker: $ready"
        }
    }

    for ($round = 1; $round -le $Rounds; $round++) {
        for ($sample = 1; $sample -le $SamplesPerRound; $sample++) {
            Invoke-SearchSample 'search-idle' $round $sample $windowHandle
        }
    }

    for ($round = 1; $round -le $Rounds; $round++) {
        for ($sample = 1; $sample -le $SamplesPerRound; $sample++) {
            Reset-Search
            Drain-ProgressMarkers
            $startActionMilliseconds = Start-Activity $windowHandle
            Invoke-ProgressSample $round $sample $startActionMilliseconds
            Assert-ActivityActive 'search-loaded' 'before'
            Invoke-SearchSample 'search-loaded' $round $sample $windowHandle
            Assert-ActivityActive 'search-loaded' 'after'
            Reset-Search
            Assert-ActivityActive 'scroll' 'before'
            Invoke-ScrollSample $round $sample $windowHandle
            Assert-ActivityActive 'scroll' 'after'
            Assert-ActivityActive 'selection' 'before'
            Invoke-SelectionSample $round $sample
            Assert-ActivityActive 'selection' 'after'
            Invoke-CancelSample $round $sample
        }
    }

    try { Invoke-CadenceReplay $windowHandle } catch { $script:cadenceStatus = 'inconclusive-harness-error' }
    # Same post-official diagnostic block: a load replay failure is its own
    # inconclusive receipt and never reaches the official exit path.
    try { Invoke-LoadReplay $windowHandle } catch {
        $script:loadReplayStatus = 'inconclusive-harness-error'
        $script:loadReplaySummaryLine = Format-LoadReplaySummaryLine
    }

    Read-Markers
    Drain-ProgressMarkers

    if ((Get-FileHash -LiteralPath $executablePath -Algorithm SHA256).Hash -ne $executableHash) {
        throw 'The executable changed during the run. Use a stable binary and retry.'
    }
    $budgets = [ordered]@{
        'search-idle' = 50
        'search-loaded' = 100
        'selection' = 100
        'scroll' = 150
        'progress-repaint' = 250
        'cancel-ack' = 500
    }
    $budgetFailures = @()
    $summaryLines = [Collections.ArrayList]::new()
    $commit = (& git -C $repoRoot rev-parse HEAD).Trim()
    $dirty = (& git -C $repoRoot status --porcelain) -join '; '
    if (!$dirty) { $dirty = 'clean' }
    $binaryCommit = if ($BuildCommit) { "supplied commit $BuildCommit" } else { 'source commit not supplied' }
    $cpu = 'unknown'
    try { $cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name } catch { }
    $memory = 'unknown'
    try {
        $bytes = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
        $memory = '{0:F1} GiB' -f ($bytes / 1GB)
    } catch { }
    $gpu = 'unknown'
    try { $gpu = (Get-CimInstance Win32_VideoController | Select-Object -First 1).Name } catch { }
    $power = 'unknown'
    try {
        $scheme = (& powercfg /getactivescheme 2>$null) -join ' '
        if ($scheme) { $power = $scheme.Trim() }
    } catch { }
    $scale = 'unknown'
    try {
        $dpi = [GpuiResponsivenessWindows]::GetDpiForWindow($windowHandle)
        if ($dpi -gt 0) { $scale = '{0:F2}' -f ($dpi / 96.0) }
    } catch { }
    $summaryLines.Add('# GPUI responsiveness evidence') > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add("- Harness checkout: ``$commit`` (worktree: $dirty)") > $null
    $summaryLines.Add("- Executable: ``$executablePath`` ($BuildProfile, $binaryCommit)") > $null
    $summaryLines.Add("- Executable SHA-256: ``$executableHash``") > $null
    $summaryLines.Add('- Dataset: fresh synthetic `large` fixture in Instances mode, 100 review profiles') > $null
    $summaryLines.Add(("- Viewport: {0:F0}x{1:F0} at ({2:F0}, {3:F0}); DPI scale {4}" -f $windowRectangle.Width, $windowRectangle.Height, $windowRectangle.Left, $windowRectangle.Top, $scale)) > $null
    $summaryLines.Add("- Host: $([Environment]::OSVersion.VersionString); $cpu; $memory; GPU: $gpu; power: $power") > $null
    $summaryLines.Add("- Windows PowerShell: $($PSVersionTable.PSVersion)") > $null
    $summaryLines.Add('- Active job: `--fixture-activity`, 24 s of synthetic progress, cancelled during every cycle') > $null
    $summaryLines.Add('- Input: physical key injection for search; posted `WM_MOUSEWHEEL` with UIA `ScrollIntoView` fallback for scroll; UIA `SelectionItemPattern` for selection') > $null
    $summaryLines.Add('- Network/provider state: not used; disposable synthetic fixture only') > $null
    $summaryLines.Add("- Run: $Rounds rounds x $SamplesPerRound samples; no warm-up samples discarded") > $null
    $summaryLines.Add('- Percentiles: nearest-rank over every recorded sample, including outliers') > $null
    $summaryLines.Add('- UIA observation starts after the measured action block and includes provider polling until the expected state is found') > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add('| Marker phase | App n | App median ms | App p95 ms | App budget ms | result | Post-action UIA n | UIA median ms | UIA p95 ms |') > $null
    $summaryLines.Add('| --- | ---: | ---: | ---: | ---: | --- | ---: | ---: | ---: |') > $null
    foreach ($phase in $budgets.Keys) {
        $phaseRows = @($script:rows | Where-Object { $_.phase -eq $phase -and $_.app_marker_ms -ne '' })
        $values = @($phaseRows | ForEach-Object { [double]::Parse($_.app_marker_ms, $invariant) })
        $uiaRows = @($phaseRows | Where-Object { $_.uia_observed_ms -ne '' })
        $uiaValues = @($uiaRows | ForEach-Object { [double]::Parse($_.uia_observed_ms, $invariant) })
        $median = Get-Percentile $values 0.5
        $p95 = Get-Percentile $values 0.95
        $uiaMedian = Get-Percentile $uiaValues 0.5
        $uiaP95 = Get-Percentile $uiaValues 0.95
        $budget = $budgets[$phase]
        $result = 'PASS'
        if ($values.Count -lt 18) { $result = 'FAIL (n < 18)' }
        elseif ($p95 -gt $budget) { $result = 'FAIL (p95)' }
        if ($result -ne 'PASS') { $budgetFailures += "$phase ($result; n=$($values.Count); p95=$p95 ms; budget=$budget ms)" }
        $summaryLines.Add(('| {0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} | {8} |' -f `
            $phase, $values.Count, (Format-Milliseconds $median), (Format-Milliseconds $p95), $budget, $result, `
            $uiaValues.Count, (Format-Milliseconds $uiaMedian), (Format-Milliseconds $uiaP95))) > $null
    }
    $summaryLines.Add('') > $null
    $summaryLines.Add('App marker durations use whole milliseconds. Search measures first query change through its app render, selection times its action handler, and cancel measures the app request through completion handling.') > $null
    $summaryLines.Add('Scroll measures spacing between app renders that observe different offsets in a burst. Each input path follows a 1.1 s settling interval. Wheel rows use posted `WM_MOUSEWHEEL` and fallback rows say `scroll-into-view`.') > $null
    $summaryLines.Add('Progress includes each app meter-update callback marker. The harness takes no compositor or display-present timestamps.') > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add('## Diagnostic clocks') > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add('The official table above counts the first gap (official): only the first unconsumed scroll marker of each burst. The rows below report the clocks the official table cannot show; the scroll row counts all emitted gaps (diagnostic), meaning every unconsumed scroll marker belonging to each burst, first gap included.') > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add('| Diagnostic clock | n | median ms | p95 ms | max ms | meaning |') > $null
    $summaryLines.Add('| --- | ---: | ---: | ---: | ---: | --- |') > $null
    $startupN = 0
    if ($null -ne $readyMilliseconds) { $startupN = 1 }
    $summaryLines.Add(('| Startup CARBON_LIBRARY_READY | {0} | {1} | - | - | process start through the first populated frame; an absent ready file prints n/a and does not fail |' -f $startupN, (Format-Milliseconds $readyMilliseconds))) > $null
    $inputRows = @($script:rows | Where-Object { $_.phase -eq 'scroll' -and $_.input_to_marker_ms -ne '' })
    $inputValues = [double[]]@($inputRows | ForEach-Object { [double]$_.input_to_marker_ms })
    $inputMax = $null
    if ($inputValues.Count -gt 0) { $inputMax = ($inputValues | Measure-Object -Maximum).Maximum }
    $inputMedian = Format-Milliseconds (Get-Percentile $inputValues 0.5)
    $inputP95 = Format-Milliseconds (Get-Percentile $inputValues 0.95)
    $summaryLines.Add(('| Scroll input -> first marker (upper bound) | {0} | {1} | {2} | {3} | run watch from the first posted input of the recorded attempt to the marker parse; includes wheel cadence (up to six posts 80 ms apart), the 20 ms marker poll and harness scheduling; excludes compositor present and display; never compared with a budget |' -f $inputValues.Count, $inputMedian, $inputP95, (Format-Milliseconds $inputMax))) > $null
    $gapValues = [double[]]@($script:scrollGaps)
    $gapMax = $null
    if ($gapValues.Count -gt 0) { $gapMax = ($gapValues | Measure-Object -Maximum).Maximum }
    $gapMedian = Format-Milliseconds (Get-Percentile $gapValues 0.5)
    $gapP95 = Format-Milliseconds (Get-Percentile $gapValues 0.95)
    $summaryLines.Add(('| Scroll all emitted gaps (diagnostic) | {0} | {1} | {2} | {3} | every unconsumed scroll marker per burst, first gap included; still censored by the app''s 1 s SCROLL_SAMPLE_WINDOW, so the maximum is a lower bound on the true burst tail; not budgeted |' -f $gapValues.Count, $gapMedian, $gapP95, (Format-Milliseconds $gapMax))) > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add('Diagnostic clocks never change the exit code: the overall result and the exit code come only from the official first-gap samples and the unchanged budgets.') > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add('## Cadence replay (diagnostic)') > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add($script:cadenceSummaryLine) > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add('## Load replay (diagnostic)') > $null
    $summaryLines.Add('') > $null
    $summaryLines.Add($script:loadReplaySummaryLine) > $null
    $summaryLines.Add('') > $null
    if ($budgetFailures.Count -eq 0) {
        $summaryLines.Add('**Overall: PASS.** Every phase reached n >= 18 and stayed within its p95 budget.') > $null
    } else {
        $summaryLines.Add("**Overall: FAIL.** $($budgetFailures -join '; ')") > $null
    }
    $summaryLines.Add('') > $null
    $summaryLines.Add("Artifacts: ``$csvPath``, ``$stdoutPath``, ``$stderrPath``, ``$treePath``") > $null
    $summaryLines | Set-Content -Encoding utf8 $summaryPath
    $script:rows | Export-Csv -LiteralPath $csvPath -NoTypeInformation -Encoding UTF8

    Write-Output "Wrote $csvPath"
    Write-Output "Wrote $summaryPath"
    if ($budgetFailures.Count -gt 0) {
        Write-Output "Responsiveness budgets failed: $($budgetFailures -join '; ')"
        exit 1
    }
    exit 0
} catch {
    $failure = $_
} finally {
    if ($script:process -and !$script:process.HasExited) {
        try {
            $script:process.Kill()
            $script:process.WaitForExit()
        } catch {
        }
    }
    Start-Sleep -Milliseconds 100
    foreach ($job in @($script:stdoutJob, $script:stderrJob)) {
        if ($job) {
            try { Unregister-Event -SubscriptionId $job.Id } catch { }
        }
    }
    if ($script:process) { $script:process.Dispose() }
}

if ($failure) {
    # A hosted evidence wrapper may read this bounded locator after a failure.
    # Keep exception text and paths out of the receipt and out of timing samples.
    $origin = $failure.InvocationInfo
    if ($origin -and $origin.ScriptName -eq $PSCommandPath -and
        $origin.ScriptLineNumber -ge 1 -and $origin.ScriptLineNumber -le 9999) {
        try {
            [IO.File]::WriteAllText((Join-Path $runDirectory 'harness-failure-line.txt'),
                $origin.ScriptLineNumber.ToString([Globalization.CultureInfo]::InvariantCulture))
        } catch [System.IO.IOException], [System.UnauthorizedAccessException] {
            # The optional locator must not replace the original failure.
        }
    }
    $errorText = "Responsiveness harness failed: $($failure.Exception.Message)"
    if (Test-Path -LiteralPath $stderrPath) {
        $tail = (Get-Content -LiteralPath $stderrPath -Tail 20) -join ' '
        if ($tail) { $errorText = "$errorText`nstderr: $tail" }
    }
    Write-Error $errorText
    exit 1
}
