# SPDX-License-Identifier: MPL-2.0
# Optional evidence only. Sourced by the disposable saved-server timing harness.

function Initialize-WarmRaster {
    Add-Type -Name Pointer -Namespace ServerTiming -MemberDefinition @'
    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    public struct Point { public int X; public int Y; }
    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct Rect { public int Left; public int Top; public int Right; public int Bottom; }
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    public static extern bool GetCursorPos(out Point point);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    public static extern bool SetCursorPos(int x, int y);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    public static extern System.IntPtr WindowFromPoint(Point point);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool GetClientRect(System.IntPtr hwnd, out Rect rect);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool ClientToScreen(System.IntPtr hwnd, ref Point point);
    public static int[] ClientBounds(System.IntPtr hwnd) {
        Rect rect;
        Point origin = new Point();
        if (!GetClientRect(hwnd, out rect) || !ClientToScreen(hwnd, ref origin))
            throw new System.InvalidOperationException("Missing native client bounds");
        return new[] { origin.X, origin.Y, rect.Right - rect.Left, rect.Bottom - rect.Top };
    }
'@
}

function Stop-WarmRaster([string]$Code) {
    $failure = [InvalidOperationException]::new('Saved-server raster qualification could not prove this state.')
    $failure.Data['CarbonWarmRasterCode'] = $Code
    throw $failure
}

function Read-WarmRasterFailure([string]$Stage, [System.Management.Automation.ErrorRecord]$Failure) {
    for ($exception = $Failure.Exception; $null -ne $exception; $exception = $exception.InnerException) {
        if ($exception.Data.Contains('CarbonWarmRasterCode')) {
            return "$Stage/$($exception.Data['CarbonWarmRasterCode'])"
        }
        if ($exception -is [System.Windows.Automation.ElementNotAvailableException]) {
            return "$Stage/uia-element-unavailable"
        }
        if ($exception.Message -ceq 'Native input/raster witness lost the disposable Quick switcher or its disabled owner.') {
            return "$Stage/popup-identity-lost"
        }
        if ($exception.Message -ceq 'Native input/raster witness requires the foreground 96 DPI disposable popup.') {
            return "$Stage/popup-foreground-or-dpi-lost"
        }
    }
    if ($Failure.FullyQualifiedErrorId -ceq 'MethodNotFound') { return "$Stage/powershell-method-unavailable" }
    # Unrecognized exceptions remain a distinct failure. Only known codes enter logs.
    return "$Stage/unclassified"
}

function Read-WarmCaptureFailure([System.Management.Automation.ErrorRecord]$Failure) {
    for ($exception = $Failure.Exception; $null -ne $exception; $exception = $exception.InnerException) {
        switch -CaseSensitive ($exception.Message) {
            'The captured region is a single color; the window surface was not rendered.' { return 'uniform' }
            'The region lies outside the window.' { return 'window-rect-clip' }
            'GetWindowRect failed' { return 'window-rect-unavailable' }
            'GetWindowDC failed' { return 'window-dc-unavailable' }
            'CreateCompatibleDC failed' { return 'memory-dc-unavailable' }
            'CreateDIBSection failed' { return 'bitmap-unavailable' }
            'PrintWindow and BitBlt capture failed' { return 'both-capture-apis-failed' }
            'GDI flush failed after capture' { return 'gdi-flush-failed' }
        }
    }
    return 'unclassified-capture'
}

function Assert-WarmRasterOwner($Popup) {
    if ($env:GITHUB_REPOSITORY -cne 'carbon-mine/carbon-desktop' -or
        $env:GITHUB_REF -cne 'refs/heads/codex/cdesk131-raster-keyboard-evidence' -or
        $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
        throw 'Native input/raster witness requires the dedicated hosted workflow.'
    }
    if ($searchProcess.HasExited -or
        $Popup.Hwnd -eq $Popup.MainHwnd -or
        ![GpuiTestWindows]::HasProcess($Popup.Hwnd, $searchProcess.Id) -or
        ![GpuiTestWindows]::HasProcess($Popup.MainHwnd, $searchProcess.Id) -or
        [GpuiTestWindows]::Owner($Popup.Hwnd) -ne $Popup.MainHwnd -or
        [GpuiTestWindows]::Title($Popup.Hwnd) -cne 'Quick switcher' -or
        [GpuiTestWindows]::Title($Popup.MainHwnd) -cnotin @('Carbon Desktop', 'Carbon Desktop · GPUI') -or
        [IntPtr]::new($Popup.Element.Current.NativeWindowHandle) -ne $Popup.Hwnd -or
        $Popup.Element.Current.ProcessId -ne $searchProcess.Id -or
        ![GpuiTestWindows]::IsWindowVisible($Popup.Hwnd) -or
        ![GpuiTestWindows]::IsWindowEnabled($Popup.Hwnd) -or
        ![GpuiTestWindows]::IsWindowVisible($Popup.MainHwnd) -or
        [GpuiTestWindows]::IsWindowEnabled($Popup.MainHwnd) -or
        $Popup.OwnerRoutedControl.Current.ProcessId -ne $searchProcess.Id -or
        $Popup.OwnerRoutedControl.Current.Name -cne $Popup.OwnerRoutedControlName -or
        $Popup.OwnerRoutedControl.Current.IsEnabled) {
        throw 'Native input/raster witness lost the disposable Quick switcher or its disabled owner.'
    }
}

function Assert-WarmRasterWindow($Popup) {
    Assert-WarmRasterOwner $Popup
    if ([GpuiTestWindows]::GetForegroundWindow() -ne $Popup.Hwnd -or
        [ServerTiming.Display]::GetDpiForWindow($Popup.Hwnd) -ne 96) {
        throw 'Native input/raster witness requires the foreground 96 DPI disposable popup.'
    }
}

function Get-WarmRasterBounds($Popup, $Control) {
    if ($null -eq $Control) { Stop-WarmRaster 'uia-control-missing' }
    $current = $Control.Current
    $name = $current.Name
    $rect = $current.BoundingRectangle
    try { $native = [ServerTiming.Pointer]::ClientBounds($Popup.Hwnd) }
    catch { Stop-WarmRaster 'native-client-unavailable' }
    $client = [System.Windows.Rect]::new($native[0], $native[1], $native[2], $native[3])
    if ($current.ProcessId -ne $searchProcess.Id) { Stop-WarmRaster 'uia-crop-process-mismatch' }
    if ($current.ControlType -ne [System.Windows.Automation.ControlType]::RadioButton -or !$name) {
        Stop-WarmRaster 'uia-crop-identity-mismatch'
    }
    if ($native[2] -ne $GeometryWidth -or $native[3] -le 0) { Stop-WarmRaster 'uia-crop-native-client-size' }
    if ($current.IsOffscreen -or $rect.IsEmpty -or !$client.Contains($rect)) {
        Stop-WarmRaster 'uia-crop-outside-client'
    }
    # Fractional UIA edges are inset so every sampled pixel is inside the row.
    $left = [int][math]::Ceiling($rect.Left)
    $top = [int][math]::Ceiling($rect.Top)
    $width = [int][math]::Floor($rect.Right) - $left
    $height = [int][math]::Floor($rect.Bottom) - $top
    if ($width -lt 16 -or $height -lt 16) { Stop-WarmRaster 'uia-crop-too-small' }
    @{
        x = $left; y = $top; w = $width; h = $height
        native = ($native -join ','); raw = $rect; name = $name
        relative = @(($left - $client.Left), ($top - $client.Top), $width, $height)
        midpoint_x = $left + [int][math]::Floor($width / 2)
        midpoint_y = $top + [int][math]::Floor($height / 2)
    }
}

function Test-WarmRasterVisibleRect([System.Windows.Rect]$Rect) {
    !$Rect.IsEmpty -and $Rect.Width -gt 0 -and $Rect.Height -gt 0 -and
        [double]::IsFinite($Rect.Left) -and [double]::IsFinite($Rect.Right) -and
        [double]::IsFinite($Rect.Top) -and [double]::IsFinite($Rect.Bottom)
}

# All instance, world and server choices in the switcher are radio rows.
# Conservatively exclude their entire vertical bands, even beside a row.
function Select-WarmRasterParkingPoint([System.Windows.Rect]$Client, [System.Windows.Rect[]]$VisibleRows) {
    $margin = 4
    if ($Client.IsEmpty -or $Client.Width -lt 2 * $margin -or $Client.Height -lt 2 * $margin -or
        !$VisibleRows.Count) { Stop-WarmRaster 'parking-client-or-row-bands-unavailable' }
    $bands = @(foreach ($row in $VisibleRows) {
        if (!(Test-WarmRasterVisibleRect $row)) {
            Stop-WarmRaster 'parking-visible-row-invalid-geometry'
        }
        if ($Client.IntersectsWith($row)) {
            @{ top = [math]::Max($Client.Top, $row.Top); bottom = [math]::Min($Client.Bottom, $row.Bottom) }
        }
    })
    if (!$bands.Count) { Stop-WarmRaster 'parking-no-row-bands-in-client' }
    $next = $Client.Top
    $largest = -1
    $chosenY = $null
    foreach ($band in @($bands | Sort-Object { $_.top }) + @(@{ top = $Client.Bottom; bottom = $Client.Bottom })) {
        $start = [math]::Ceiling($next + $margin)
        $end = [math]::Floor($band.top - $margin)
        if ($end - $start -gt $largest) {
            $largest = $end - $start
            $chosenY = [int][math]::Floor(($start + $end) / 2)
        }
        $next = [math]::Max($next, $band.bottom)
    }
    if ($null -eq $chosenY) { Stop-WarmRaster "parking-no-safe-client-band(rows=$($bands.Count),margin=$margin)" }
    @{
        midpoint_x = [int][math]::Floor(($Client.Left + $Client.Right) / 2)
        midpoint_y = $chosenY
        parking = $true
    }
}

function Get-WarmRasterParkingPoint($Popup, $Control, $Row) {
    Assert-WarmRasterWindow $Popup
    try { $native = [ServerTiming.Pointer]::ClientBounds($Popup.Hwnd) }
    catch { Stop-WarmRaster 'native-client-unavailable' }
    if ($native[2] -ne $GeometryWidth -or $native[3] -le 0) {
        Stop-WarmRaster 'parking-anchor-native-client-size'
    }
    if (($native -join ',') -cne $Row.native) { Stop-WarmRaster 'parking-client-moved-during-acquisition' }
    $client = [System.Windows.Rect]::new($native[0], $native[1], $native[2], $native[3])
    $target = [System.Windows.Rect]::new($Row.x, $Row.y, $Row.w, $Row.h)
    $live = $Control.Current
    $targetName = $Row.name
    $radio = [System.Windows.Automation.ControlType]::RadioButton
    if ($live.ProcessId -ne $searchProcess.Id -or $live.ControlType -ne $radio -or
        $live.Name -cne $targetName -or $live.IsOffscreen) {
        Stop-WarmRaster 'parking-live-target-not-visible-radio'
    }
    $targetMatches = 0
    $cachedTarget = $null
    $cachedRadios = 0
    $named = $offscreen = $wrongRole = $wrongProcess = $containsX = $containsY = 0
    $element = [System.Windows.Automation.AutomationElement]
    $cache = [System.Windows.Automation.CacheRequest]::new()
    $cache.Add($element::NameProperty)
    $cache.Add($element::ControlTypeProperty)
    $cache.Add($element::ProcessIdProperty)
    $cache.Add($element::IsOffscreenProperty)
    $cache.Add($element::BoundingRectangleProperty)
    $cache.Push()
    try {
        $rows = @(foreach ($item in $Popup.Element.FindAll($scope::Descendants, $radios)) {
            $cachedRadios++
            $current = $item.Cached
            $matchesName = $current.Name -ceq $targetName
            if ($matchesName) {
                $named++
                if ($current.IsOffscreen) { $offscreen++ }
                if ($current.ControlType -ne $radio) { $wrongRole++ }
                if ($current.ProcessId -ne $searchProcess.Id) { $wrongProcess++ }
            }
            if ($current.IsOffscreen) { continue }
            if ($current.ProcessId -ne $searchProcess.Id) { Stop-WarmRaster 'parking-row-process-mismatch' }
            $rect = $current.BoundingRectangle
            if (!(Test-WarmRasterVisibleRect $rect)) { Stop-WarmRaster 'parking-visible-row-invalid-geometry' }
            if ($matchesName -and $current.ControlType -eq $radio) {
                $cachedTarget = $rect
                if ($rect.Left -le $target.Left -and $rect.Right -ge $target.Right) { $containsX++ }
                if ($rect.Top -le $target.Top -and $rect.Bottom -ge $target.Bottom) { $containsY++ }
                if ($rect.Contains($target) -and $rect.Equals($Row.raw)) { $targetMatches++ }
            }
            $rect
        })
    } finally { $cache.Pop() }
    $diagnostic = "radios=$cachedRadios,visible=$($rows.Count),named=$named,offscreen=$offscreen,wrongRole=$wrongRole,wrongProcess=$wrongProcess,x=$containsX,y=$containsY,exact=$targetMatches"
    if ($named -ne 1 -or $offscreen -or $wrongRole -or $wrongProcess -or $null -eq $cachedTarget) {
        Stop-WarmRaster "parking-target-identity-mismatch($diagnostic)"
    }
    if ($targetMatches -ne 1) {
        Assert-WarmRasterWindow $Popup
        $again = Get-WarmRasterBounds $Popup $Control
        Assert-WarmRasterSameContext $Row $again
        # Only a fresh, valid live crop agreeing with the exact cached row
        # proves motion. A persistent or unexplained disagreement cannot retry.
        if (!(Test-WarmRasterGeometry $again $Row) -and $cachedTarget.Equals($again.raw)) {
            Stop-WarmRaster 'parking-target-moved-during-acquisition'
        }
        $liveState = if (Test-WarmRasterGeometry $again $Row) { 'same' } else { 'changed' }
        Stop-WarmRaster "parking-target-reconciliation($diagnostic,live=$liveState)"
    }
    Select-WarmRasterParkingPoint $client $rows
}

function Test-WarmRasterGeometry($First, $Second) {
    $First.name -ceq $Second.name -and $First.native -ceq $Second.native -and $First.raw.Equals($Second.raw) -and
        $First.x -eq $Second.x -and $First.y -eq $Second.y -and
        $First.w -eq $Second.w -and $First.h -eq $Second.h
}

function Assert-WarmRasterSameContext($First, $Second) {
    if ($First.name -cne $Second.name) { Stop-WarmRaster 'parking-target-identity-changed-during-acquisition' }
    if ($First.native -cne $Second.native) { Stop-WarmRaster 'parking-client-moved-during-acquisition' }
}

function Read-WarmRasterScene($Popup, $Control, $Initial = $null) {
    Assert-WarmRasterWindow $Popup
    $before = Get-WarmRasterBounds $Popup $Control
    if ($Initial) { Assert-WarmRasterSameContext $Initial $before }
    $parking = Get-WarmRasterParkingPoint $Popup $Control $before
    Assert-WarmRasterWindow $Popup
    $after = Get-WarmRasterBounds $Popup $Control
    Assert-WarmRasterSameContext $before $after
    if (!(Test-WarmRasterGeometry $before $after)) { Stop-WarmRaster 'parking-target-moved-during-acquisition' }
    @{ row = $after; parking = $parking }
}

function Get-SettledWarmRasterScene($Popup, $Control) {
    # UIA focus can be visible before GPUI's queued focus-reveal scroll. No
    # pointer movement or pixel reading is allowed until two coherent reads
    # agree. A failed/moved read discards the prior candidate entirely.
    Assert-WarmRasterWindow $Popup
    $initial = Get-WarmRasterBounds $Popup $Control
    $prior = $null
    $lastFailure = 'geometry-did-not-settle'
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        try { $scene = Read-WarmRasterScene $Popup $Control $initial }
        catch {
            $lastFailure = Read-WarmRasterFailure 'acquire' $_
            if ($lastFailure -cne 'acquire/parking-target-moved-during-acquisition') { throw }
            $prior = $null
            Start-Sleep -Milliseconds 120
            continue
        }
        if ($prior -and (Test-WarmRasterGeometry $prior.row $scene.row) -and
            $prior.parking.midpoint_x -eq $scene.parking.midpoint_x -and
            $prior.parking.midpoint_y -eq $scene.parking.midpoint_y) { return $scene }
        $prior = $scene
        $lastFailure = 'geometry-did-not-settle'
        Start-Sleep -Milliseconds 120
    }
    Stop-WarmRaster "parking-geometry-unsettled(last=$lastFailure)"
}

function Assert-WarmRasterPointer($Popup, $Bounds) {
    $location = [ServerTiming.Pointer+Point]::new()
    if (![ServerTiming.Pointer]::GetCursorPos([ref]$location)) { Stop-WarmRaster 'cursor-read-unavailable' }
    if ($location.X -ne $Bounds.midpoint_x -or $location.Y -ne $Bounds.midpoint_y) {
        Stop-WarmRaster 'cursor-not-at-expected-point'
    }
    if ([ServerTiming.Pointer]::WindowFromPoint($location) -ne $Popup.Hwnd) {
        Stop-WarmRaster 'cursor-point-not-hit-testing-popup'
    }
}

function Set-WarmRasterPointer($Popup, $Bounds) {
    Assert-WarmRasterWindow $Popup
    $location = [ServerTiming.Pointer+Point]::new()
    $location.X = $Bounds.midpoint_x
    $location.Y = $Bounds.midpoint_y
    if ([ServerTiming.Pointer]::WindowFromPoint($location) -ne $Popup.Hwnd) {
        Stop-WarmRaster 'cursor-destination-not-hit-testing-popup'
    }
    if (![ServerTiming.Pointer]::SetCursorPos($Bounds.midpoint_x, $Bounds.midpoint_y)) {
        Stop-WarmRaster 'cursor-write-unavailable'
    }
}

function Read-WarmRasterCrop($Popup, $Control, [string]$State, $ExpectedPointer, $Baseline, $Reference = $null) {
    Assert-WarmRasterWindow $Popup
    $priorHash = $null
    $valid = 0
    $uniform = 0
    $captureFailed = 0
    $failureCodes = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $sameAsReference = 0
    if ($null -ne $Reference -and ($Baseline.relative -join ',') -cne ($Reference.crop_px -join ',')) {
        Stop-WarmRaster 'crop-differs-from-reference'
    }
    for ($repeat = 0; $repeat -lt 16; $repeat++) {
        Start-Sleep -Milliseconds 120
        Assert-WarmRasterWindow $Popup
        Assert-WarmRasterPointer $Popup $ExpectedPointer
        $scene = Read-WarmRasterScene $Popup $Control
        $bounds = $scene.row
        if ($ExpectedPointer.ContainsKey('parking')) {
            $anchor = $scene.parking
            if ($anchor.midpoint_x -ne $ExpectedPointer.midpoint_x -or $anchor.midpoint_y -ne $ExpectedPointer.midpoint_y) {
                Stop-WarmRaster 'parking-anchor-moved-during-sampling'
            }
        } elseif ($ExpectedPointer.midpoint_x -ne $bounds.midpoint_x -or $ExpectedPointer.midpoint_y -ne $bounds.midpoint_y) {
            Stop-WarmRaster 'hovered-row-moved-from-pointer'
        }
        if (!(Test-WarmRasterGeometry $bounds $Baseline)) {
            Stop-WarmRaster 'crop-moved-during-sampling'
        }
        try {
            $hash = '{0:x16}' -f [GpuiTestWindows]::RegionHash($Popup.Hwnd, $bounds.x, $bounds.y, $bounds.w, $bounds.h)
        } catch {
            $captureCode = Read-WarmCaptureFailure $_
            if ($captureCode -ceq 'uniform') { $uniform++ }
            else {
                $captureFailed++
                [void]$failureCodes.Add($captureCode)
            }
            $priorHash = $null
            continue
        }
        Assert-WarmRasterWindow $Popup
        Assert-WarmRasterPointer $Popup $ExpectedPointer
        if (!(Test-WarmRasterGeometry (Get-WarmRasterBounds $Popup $Control) $Baseline)) {
            Stop-WarmRaster 'crop-moved-during-sampling'
        }
        $valid++
        $distinguished = $null -eq $Reference -or $hash -cne $Reference.rgba_fnv64
        if (!$distinguished) { $sameAsReference++ }
        if ($hash -ceq $priorHash -and $distinguished) {
            return [ordered]@{ state = $State; crop_px = $bounds.relative; rgba_fnv64 = $hash }
        }
        $priorHash = $hash
    }
    $reason = if (!$valid) {
        if ($uniform -eq 16) { 'capture-uniform' }
        elseif ($captureFailed -eq 16) { 'capture-api-failed' }
        else { 'capture-unavailable' }
    } elseif ($sameAsReference -eq $valid) { 'capture-did-not-distinguish-reference' }
    else { 'capture-did-not-settle' }
    $apiCodes = ($failureCodes | Sort-Object -CaseSensitive) -join '+'
    Stop-WarmRaster "$reason(valid=$valid,uniform=$uniform,failed=$captureFailed,unchanged=$sameAsReference,api=$apiCodes)"
}

function Wait-WarmFocusedControl($Popup, [string]$Name) {
    Wait-Value {
        Assert-WarmRasterWindow $Popup
        $control = Named-Control $Popup.Element $Name
        if ($control -and $control.Current.ProcessId -eq $searchProcess.Id -and
            !$control.Current.IsOffscreen -and $control.Current.HasKeyboardFocus) { $control }
    } "Native keyboard focus did not reach '$Name'."
}

function Send-WarmKey($Popup, [string]$From, [byte]$Key) {
    $control = Wait-WarmFocusedControl $Popup $From
    Assert-WarmRasterWindow $Popup
    if (!$control.Current.HasKeyboardFocus) { throw 'The expected popup control lost keyboard focus.' }
    [GpuiTestWindows]::Press($Key, $false)
}

function Reveal-WarmRasterRow($Popup, [string]$Name) {
    Assert-WarmRasterWindow $Popup
    $row = Named-Control $Popup.Element $Name
    $row.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    [void](Wait-Value {
        $candidate = Named-Control $Popup.Element $Name
        if ($candidate -and !$candidate.Current.IsOffscreen -and
            $Popup.Element.Current.BoundingRectangle.Contains($candidate.Current.BoundingRectangle)) { $true }
    } "UIA scroll setup did not fully reveal '$Name'.")
}

function Confirm-WarmRasterGeometry($Witness, $Frames) {
    $windowFrames = @($Frames | Where-Object {
        $_.PSObject.Properties['raster_window'] -and $_.raster_window -ceq $Witness.native_window
    })
    if (!$windowFrames.Count -or @($windowFrames | Where-Object {
        ($_.client -join ',') -cne ($Witness.native_client_px -join ',')
    }).Count) {
        throw 'The raster popup did not have matching GPUI and native client geometry.'
    }
    if ($Witness.raster_error) { return }
    foreach ($crop in $Witness.crops) {
        $tail = $crop.state.StartsWith('tail-')
        $row = if ($tail) { 999 } else { 0 }
        $x, $y, $width, $height = $crop.crop_px
        $shell = @($x, $y, ($x + $width), ($y + $height))
        $matching = @($windowFrames | Where-Object {
            $left, $top = $_.clip_origin
            $span, $depth = $_.viewport
            $_.shell_edges.Count -eq 1000 -and
            ($_.shell_edges[$row] -join ',') -ceq ($shell -join ',') -and
            $x -ge $left -and $y -ge $top -and $shell[2] -le ($left + $span) -and
            $shell[3] -le ($top + $depth) -and
            (!$tail -or ($_.predicted -and $_.pixel_edges_match -and
                ($WarmArm -ceq 'eager' -or $_.bodies -le 500)))
        })
        if (!$matching.Count) {
            $Witness.raster_error = "$($crop.state)/raster-crop-not-entire-visible-shell-row"
            return
        }
        $frame = $matching[0]
        $crop['scroll_offset_y'] = $frame.offset_y
        $crop['clip_px'] = @($frame.clip_origin[0], $frame.clip_origin[1], $frame.viewport[0], $frame.viewport[1])
    }
}

function Confirm-WarmSelectionPreserved($Before, $After, [string]$ExpectedId) {
    if ($After.selected.kind -cne 'server' -or $After.selected.id -cne $ExpectedId -or
        [guid]::Parse($After.revision) -eq [guid]::Empty -or $After.revision -ceq $Before.revision) {
        throw 'Native Enter did not persist the requested fixture selection and its new revision.'
    }
    $After['selected'] = $Before.selected
    $After['revision'] = $Before.revision
    if ($Before.world_labels.Cove -cne 'Cove witness' -or
        (($After.Keys | Sort-Object -CaseSensitive) -join ',') -cne
        (($Before.Keys | Sort-Object -CaseSensitive) -join ',')) {
        throw 'Native Enter changed the fixture record fields or labels.'
    }
    foreach ($field in $Before.Keys) {
        if ((ConvertTo-Json -InputObject $After[$field] -Depth 8 -Compress) -cne
            (ConvertTo-Json -InputObject $Before[$field] -Depth 8 -Compress)) {
            throw 'Native Enter modified fixture data outside selection and revision.'
        }
    }
}

function Invoke-WarmRasterKeyboard {
    $popup = $opened
    $selectedBefore = @($all | Where-Object { $_ -clike '*, current' })
    if ($selectedBefore.Count -ne 1) { throw 'Expected one original saved destination.' }
    $pointer = $null
    $restorePointer = $false
    $crops = [Collections.Generic.List[object]]::new()
    $rasterError = $null

    try {
        Assert-WarmRasterOwner $popup
        [void][GpuiTestWindows]::SetForegroundWindow($popup.Hwnd)
        [void](Wait-Value {
            if ([GpuiTestWindows]::GetForegroundWindow() -eq $popup.Hwnd) { $true }
        } 'The hosted session does not expose the foreground disposable popup for native keys.')
        Assert-WarmRasterWindow $popup
        Initialize-WarmRaster
        $native = [ServerTiming.Pointer]::ClientBounds($popup.Hwnd)
        if ($native[2] -ne $GeometryWidth -or $native[3] -le 0) {
            throw 'The actual raster popup has an unexpected native client size.'
        }
        $before = Get-Content -Raw -LiteralPath $targets | ConvertFrom-Json -AsHashtable

        # The mixed fixture lists instances and worlds above the search.
        # Reveal the first server without focusing it so Tab has a visible
        # search anchor at either observed window width.
        Reveal-WarmRasterRow $popup $all[0]
        $edit.SetFocus()
        [void](Wait-WarmFocusedControl $popup 'Search saved servers')
        $first = Named-Control $popup.Element $all[0]
        $rasterStage = 'cursor-origin'
        try {
            $pointer = [ServerTiming.Pointer+Point]::new()
            $restorePointer = [ServerTiming.Pointer]::GetCursorPos([ref]$pointer)
            if (!$restorePointer) { Stop-WarmRaster 'cursor-read-unavailable' }
            $rasterStage = 'head-pointer-parking'
            $head = Get-SettledWarmRasterScene $popup $first
            $firstRect = $head.row
            $headPoint = $head.parking
            $rasterStage = 'head-resting'
            Set-WarmRasterPointer $popup $headPoint
            $resting = Read-WarmRasterCrop $popup $first $rasterStage $headPoint $firstRect
            $crops.Add($resting)
            $rasterStage = 'head-hovered'
            Set-WarmRasterPointer $popup $firstRect
            $hovered = Read-WarmRasterCrop $popup $first $rasterStage $firstRect $firstRect $resting
            $crops.Add($hovered)
            $rasterStage = 'head-unhovered'
            Set-WarmRasterPointer $popup $headPoint
            $unhovered = Read-WarmRasterCrop $popup $first $rasterStage $headPoint $firstRect $hovered
            if ($unhovered.rgba_fnv64 -cne $resting.rgba_fnv64) { Stop-WarmRaster 'resting-crop-not-reversible' }
        } catch {
            $rasterError = Read-WarmRasterFailure $rasterStage $_
        }

        Send-WarmKey $popup 'Search saved servers' 0x09
        $first = Wait-WarmFocusedControl $popup $all[0]
        if (!$rasterError) {
            try { $crops.Add((Read-WarmRasterCrop $popup $first 'head-keyboard-focus' $headPoint $firstRect $resting)) }
            catch { $rasterError = Read-WarmRasterFailure 'head-keyboard-focus' $_ }
        }
        if ((Get-FileHash -LiteralPath $targets).Hash -cne $targetsHashBefore) {
            throw 'Tab onto a destination modified the saved targets.'
        }

        $tail = Named-Control $popup.Element $all[-1]
        $tailBefore = $tail.Current.BoundingRectangle
        if (!$tailBefore.IsEmpty -and $popup.Element.Current.BoundingRectangle.IntersectsWith($tailBefore)) {
            throw 'The last saved destination was already visible before scrolling.'
        }

        # ScrollItem is a setup action only. It is not used to select or to
        # satisfy the final native Tab. Verify the last row separately below.
        Reveal-WarmRasterRow $popup $all[-1]
        $previous = Named-Control $popup.Element $all[-2]
        if (!$rasterError) {
            try {
                $tail = Named-Control $popup.Element $all[-1]
                $rasterStage = 'tail-pointer-parking'
                $tailScene = Get-SettledWarmRasterScene $popup $tail
                $tailRect = $tailScene.row
                $tailPoint = $tailScene.parking
                Set-WarmRasterPointer $popup $tailPoint
                $rasterStage = 'tail-after-scroll'
                $tailUnfocused = Read-WarmRasterCrop $popup $tail $rasterStage $tailPoint $tailRect
                $crops.Add($tailUnfocused)
            } catch { $rasterError = Read-WarmRasterFailure $rasterStage $_ }
        }

        $previous.SetFocus()
        [void](Wait-WarmFocusedControl $popup $all[-2])
        Send-WarmKey $popup $all[-2] 0x09
        $tail = Wait-WarmFocusedControl $popup $all[-1]
        if (!$rasterError) {
            try { $crops.Add((Read-WarmRasterCrop $popup $tail 'tail-keyboard-focus' $tailPoint $tailRect $tailUnfocused)) }
            catch { $rasterError = Read-WarmRasterFailure 'tail-keyboard-focus' $_ }
        }
        if ((Get-FileHash -LiteralPath $targets).Hash -cne $targetsHashBefore) {
            throw 'Scrolling and focusing the last row modified the saved targets.'
        }

        Send-WarmKey $popup $all[-1] 0x0D
        [void](Wait-Value {
            if (!$searchProcess.HasExited -and ![GpuiTestWindows]::IsWindow($popup.Hwnd)) { $true }
        } 'Native Enter did not apply the stored destination and dismiss the picker.')
        $after = Get-Content -Raw -LiteralPath $targets | ConvertFrom-Json -AsHashtable
        Confirm-WarmSelectionPreserved $before $after $sample.destinations[-1].id

        $reopened = Open-HomeSwitcher
        $tailName = "$($all[-1]), current"
        $current = Wait-Value {
            $row = Named-Control $reopened.Element $tailName
            if ($row -and $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected) { $row }
        } 'The reopened picker did not report the newly selected destination.'
        $oldName = $selectedBefore[0] -creplace ', current$', ''
        $old = Named-Control $reopened.Element $oldName
        if ($old.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected -or
            $current.Current.ProcessId -ne $searchProcess.Id -or $old.Current.ProcessId -ne $searchProcess.Id) {
            throw 'The reopened fixture did not report the exclusive new selection.'
        }

        [ordered]@{
            theme = 'dark'
            input = 'foreground-win32'
            head_tab = 'search -> first saved row'
            tail_tab = 'penultimate -> last saved row (after UIA scroll setup)'
            activation = 'Enter saved the last row as current and dismissed the picker'
            native_client_px = @($native[2], $native[3])
            native_window = $popup.Hwnd.ToInt64().ToString()
            raster_error = $rasterError
            crops = $crops.ToArray()
        }
    } finally {
        if ($restorePointer) { [void][ServerTiming.Pointer]::SetCursorPos($pointer.X, $pointer.Y) }
    }
}
