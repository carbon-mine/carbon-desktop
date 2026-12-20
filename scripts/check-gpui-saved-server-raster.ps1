# SPDX-License-Identifier: MPL-2.0
# Optional evidence only. Sourced by the disposable saved-server timing harness.

function Initialize-WarmRaster {
    Add-Type -Name Pointer -Namespace ServerTiming -MemberDefinition @'
    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    public struct Point { public int X; public int Y; }
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    public static extern bool GetCursorPos(out Point point);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    public static extern bool SetCursorPos(int x, int y);
'@
}

function Assert-WarmRasterWindow($Popup) {
    if ($searchProcess.HasExited -or
        ![GpuiTestWindows]::HasProcess($Popup.Hwnd, $searchProcess.Id) -or
        ![GpuiTestWindows]::HasProcess($Popup.MainHwnd, $searchProcess.Id) -or
        [GpuiTestWindows]::Owner($Popup.Hwnd) -ne $Popup.MainHwnd -or
        ![GpuiTestWindows]::IsWindowVisible($Popup.Hwnd) -or
        ![GpuiTestWindows]::IsWindowEnabled($Popup.Hwnd) -or
        [GpuiTestWindows]::GetForegroundWindow() -ne $Popup.Hwnd -or
        [ServerTiming.Display]::GetDpiForWindow($Popup.Hwnd) -ne 96) {
        throw 'Native input/raster witness requires the foreground 96 DPI disposable popup.'
    }
}

function Get-WarmRasterBounds($Popup, $Control) {
    $rect = $Control.Current.BoundingRectangle
    $outer = $Popup.Element.Current.BoundingRectangle
    if ($Control.Current.ProcessId -ne $searchProcess.Id -or $Control.Current.IsOffscreen -or
        $rect.IsEmpty -or !$outer.Contains($rect)) {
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
        relative = @($left - $outer.Left, $top - $outer.Top, $width, $height)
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

function Read-WarmRasterCrop($Popup, $Control, [string]$State, $DifferentFrom = '') {
    $priorHash = $null
    $boundsBefore = Get-WarmRasterBounds $Popup $Control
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
        if ($hash -ceq $priorHash -and $hash -cne $DifferentFrom) {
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

function Invoke-WarmRasterKeyboard {
    $popup = $opened
    $selectedBefore = @($all | Where-Object { $_ -clike '*, current' })
    if ($selectedBefore.Count -ne 1) { throw 'Expected one original saved destination.' }
    $pointer = $null
    $restorePointer = $false
    $crops = [Collections.Generic.List[object]]::new()
    $rasterError = $null

    try {
        if (![GpuiTestWindows]::HasProcess($popup.Hwnd, $searchProcess.Id)) { throw 'Disposable popup unavailable.' }
        [void][GpuiTestWindows]::SetForegroundWindow($popup.Hwnd)
        [void](Wait-Value {
            if ([GpuiTestWindows]::GetForegroundWindow() -eq $popup.Hwnd) { $true }
        } 'The hosted session does not expose the foreground disposable popup for native keys.')
        Assert-WarmRasterWindow $popup

        # The mixed fixture lists instances and worlds above the search.
        # Reveal the first server without focusing it so Tab has a visible
        # search anchor at either observed window width.
        Reveal-WarmRasterRow $popup $all[0]
        $edit.SetFocus()
        $search = Wait-WarmFocusedControl $popup 'Search saved servers'
        $first = Named-Control $popup.Element $all[0]
        try {
            Initialize-WarmRaster
            $pointer = [ServerTiming.Pointer+Point]::new()
            $restorePointer = [ServerTiming.Pointer]::GetCursorPos([ref]$pointer)
            if (!$restorePointer) { throw 'Missing cursor.' }
            $searchRect = Get-WarmRasterBounds $popup $search
            $firstRect = Get-WarmRasterBounds $popup $first
            Set-WarmRasterPointer $popup $searchRect
            $resting = Read-WarmRasterCrop $popup $first 'head-resting'
            Set-WarmRasterPointer $popup $firstRect
            $hovered = Read-WarmRasterCrop $popup $first 'head-hovered' $resting.rgba_fnv64
            Set-WarmRasterPointer $popup $searchRect
            $unhovered = Read-WarmRasterCrop $popup $first 'head-unhovered' $hovered.rgba_fnv64
            if ($unhovered.rgba_fnv64 -cne $resting.rgba_fnv64) { throw 'The resting crop was not reversible.' }
            $crops.Add($resting)
            $crops.Add($hovered)
        } catch {
            $rasterError = 'Head resting/hover captures were unavailable or unstable.'
        }

        Assert-WarmRasterWindow $popup
        [GpuiTestWindows]::Press(0x09, $false)
        $first = Wait-WarmFocusedControl $popup $all[0]
        if (!$rasterError) {
            try { $crops.Add((Read-WarmRasterCrop $popup $first 'head-keyboard-focus' $resting.rgba_fnv64)) }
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
        Assert-WarmRasterWindow $popup
        [GpuiTestWindows]::Press(0x09, $false)
        $tail = Wait-WarmFocusedControl $popup $all[-1]
        if (!$rasterError) {
            try { $crops.Add((Read-WarmRasterCrop $popup $tail 'tail-keyboard-focus' $tailUnfocused.rgba_fnv64)) }
            catch { $rasterError = 'The tail keyboard-focus crop did not distinguish the known unfocused pixels.' }
        }
        if ((Get-FileHash -LiteralPath $targets).Hash -cne $targetsHashBefore) {
            throw 'Scrolling and focusing the last row modified the saved targets.'
        }

        Assert-WarmRasterWindow $popup
        [GpuiTestWindows]::Press(0x0D, $false)
        [void](Wait-Value {
            if (!$searchProcess.HasExited -and ![GpuiTestWindows]::IsWindow($popup.Hwnd)) { $true }
        } 'Native Enter did not apply the stored destination and dismiss the picker.')
        $after = Get-Content -Raw -LiteralPath $targets | ConvertFrom-Json
        if ($after.selected.kind -cne 'server' -or $after.selected.id -cne $sample.destinations[-1].id -or
            [guid]::Parse($after.revision) -eq [guid]::Empty -or $after.revision -ceq $sample.revision -or
            ($after.destinations | ConvertTo-Json -Depth 4 -Compress) -cne
            ($sample.destinations | ConvertTo-Json -Depth 4 -Compress)) {
            throw 'Native Enter did not persist only the fixture selection and its new revision.'
        }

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
            raster_error = $rasterError
            crops = $crops.ToArray()
        }
    } finally {
        if ($restorePointer) { [void][ServerTiming.Pointer]::SetCursorPos($pointer.X, $pointer.Y) }
    }
}
