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
    $rect = $Control.Current.BoundingRectangle
    $native = [ServerTiming.Pointer]::ClientBounds($Popup.Hwnd)
    $client = [System.Windows.Rect]::new($native[0], $native[1], $native[2], $native[3])
    if ($Control.Current.ProcessId -ne $searchProcess.Id -or $Control.Current.IsOffscreen -or
        $rect.IsEmpty -or !$client.Contains($rect) -or $native[2] -ne $GeometryWidth -or $native[3] -le 0) {
        throw 'The raster witness control is outside the disposable popup.'
    }
    # Fractional UIA edges are inset so every sampled pixel is inside the row.
    $left = [int][math]::Ceiling($rect.Left)
    $top = [int][math]::Ceiling($rect.Top)
    $width = [int][math]::Floor($rect.Right) - $left
    $height = [int][math]::Floor($rect.Bottom) - $top
    if ($width -lt 16 -or $height -lt 16) { throw 'The raster witness crop is unexpectedly small.' }
    @{
        x = $left; y = $top; w = $width; h = $height
        relative = @($left - $client.Left, $top - $client.Top, $width, $height)
        midpoint_x = $left + [int][math]::Floor($width / 2)
        midpoint_y = $top + [int][math]::Floor($height / 2)
    }
}

function Set-WarmRasterPointer($Popup, $Bounds) {
    Assert-WarmRasterWindow $Popup
    if (![ServerTiming.Pointer]::SetCursorPos($Bounds.midpoint_x, $Bounds.midpoint_y)) {
        throw 'The hosted session did not permit moving the pointer inside the disposable popup.'
    }
}

function Read-WarmRasterCrop($Popup, $Control, [string]$State, $Reference = $null) {
    Assert-WarmRasterWindow $Popup
    $priorHash = $null
    $boundsBefore = Get-WarmRasterBounds $Popup $Control
    if ($null -ne $Reference -and ($boundsBefore.relative -join ',') -cne ($Reference.crop_px -join ',')) {
        throw "The $State crop is not the same relative region as its reference."
    }
    for ($repeat = 0; $repeat -lt 16; $repeat++) {
        Start-Sleep -Milliseconds 120
        Assert-WarmRasterWindow $Popup
        $bounds = Get-WarmRasterBounds $Popup $Control
        if (($bounds.relative -join ',') -cne ($boundsBefore.relative -join ',')) {
            throw "The $State crop moved while sampling its pixels."
        }
        try {
            $hash = '{0:x16}' -f [GpuiTestWindows]::RegionHash($Popup.Hwnd, $bounds.x, $bounds.y, $bounds.w, $bounds.h)
        } catch {
            $priorHash = $null
            continue
        }
        if ($hash -ceq $priorHash -and ($null -eq $Reference -or $hash -cne $Reference.rgba_fnv64)) {
            return [ordered]@{ state = $State; crop_px = $bounds.relative; rgba_fnv64 = $hash }
        }
        $priorHash = $hash
    }
    throw "No stable nonuniform window-owned pixels distinguished the $State crop in the hosted capture."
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
            $Witness.raster_error = "The $($crop.state) crop did not match a full unclipped row in the live popup geometry."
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
        $search = Wait-WarmFocusedControl $popup 'Search saved servers'
        $first = Named-Control $popup.Element $all[0]
        try {
            $pointer = [ServerTiming.Pointer+Point]::new()
            $restorePointer = [ServerTiming.Pointer]::GetCursorPos([ref]$pointer)
            if (!$restorePointer) { throw 'Missing cursor.' }
            $searchRect = Get-WarmRasterBounds $popup $search
            $firstRect = Get-WarmRasterBounds $popup $first
            Set-WarmRasterPointer $popup $searchRect
            $resting = Read-WarmRasterCrop $popup $first 'head-resting'
            Set-WarmRasterPointer $popup $firstRect
            $hovered = Read-WarmRasterCrop $popup $first 'head-hovered' $resting
            Set-WarmRasterPointer $popup $searchRect
            $unhovered = Read-WarmRasterCrop $popup $first 'head-unhovered' $hovered
            if ($unhovered.rgba_fnv64 -cne $resting.rgba_fnv64) { throw 'The resting crop was not reversible.' }
            $crops.Add($resting)
            $crops.Add($hovered)
        } catch {
            $rasterError = 'Head resting/hover captures were unavailable or unstable.'
        }

        Send-WarmKey $popup 'Search saved servers' 0x09
        $first = Wait-WarmFocusedControl $popup $all[0]
        if (!$rasterError) {
            try { $crops.Add((Read-WarmRasterCrop $popup $first 'head-keyboard-focus' $resting)) }
            catch { $rasterError = 'The head keyboard-focus crop did not distinguish the known resting pixels.' }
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
                $previousRect = Get-WarmRasterBounds $popup $previous
                Set-WarmRasterPointer $popup $previousRect
                $tail = Named-Control $popup.Element $all[-1]
                $tailUnfocused = Read-WarmRasterCrop $popup $tail 'tail-after-scroll'
                $crops.Add($tailUnfocused)
            } catch { $rasterError = 'The tail crop after scrolling was unavailable or unstable.' }
        }

        $previous.SetFocus()
        [void](Wait-WarmFocusedControl $popup $all[-2])
        Send-WarmKey $popup $all[-2] 0x09
        $tail = Wait-WarmFocusedControl $popup $all[-1]
        if (!$rasterError) {
            try { $crops.Add((Read-WarmRasterCrop $popup $tail 'tail-keyboard-focus' $tailUnfocused)) }
            catch { $rasterError = 'The tail keyboard-focus crop did not distinguish the known unfocused pixels.' }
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
