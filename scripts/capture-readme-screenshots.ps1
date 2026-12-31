# SPDX-License-Identifier: MPL-2.0
<#
.SYNOPSIS
Captures deterministic native README screenshots from the Tauri carbon-desktop launcher.

.DESCRIPTION
Launches the Tauri launcher with the disposable --comparison-review fixture,
isolates WebView2 state in a temporary user-data directory, waits for the
Library list (All instances / Vanilla survival), forces dark appearance via the
app menu, forces wide/compact window sizes, captures the window pixels with
PrintWindow only (no desktop BitBlt fallback), and writes a manifest with hashes
and metadata. The script hard-fails on blank/uniform captures and on unstable
captures (two consecutive grabs differ).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDir,
    [Parameter(Mandatory)][string]$ManifestPath,
    [string]$CommitSha = '',
    [string]$SourceRef = '',
    [int]$ReadyTimeoutSeconds = 120,
    [int]$SettleMilliseconds = 3000
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

try { Add-Type -AssemblyName System.Drawing.Common -ErrorAction Stop } catch { }
try { Add-Type -AssemblyName System.Windows.Forms -ErrorAction Stop } catch { }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$uia = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$conditionTrue = [System.Windows.Automation.Condition]::TrueCondition

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class CarbonCaptureNative {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct BITMAPINFOHEADER {
        public uint biSize;
        public int biWidth;
        public int biHeight;
        public ushort biPlanes;
        public ushort biBitCount;
        public uint biCompression;
        public uint biSizeImage;
        public int biXPelsPerMeter;
        public int biYPelsPerMeter;
        public uint biClrUsed;
        public uint biClrImportant;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct BITMAPINFO {
        public BITMAPINFOHEADER bmiHeader;
        public uint bmiColors;
    }

    public sealed class CaptureData {
        public int Width;
        public int Height;
        public byte[] Bgra;
    }

    private delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdcBlt, uint nFlags);
    [DllImport("user32.dll")] public static extern IntPtr GetWindowDC(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hWnd, IntPtr hDC);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int dwAttribute, out RECT pvAttribute, int cbAttribute);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr hdc, IntPtr hgdiobj);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr hObject);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateDIBSection(IntPtr hdc, ref BITMAPINFO pbmi, uint usage, out IntPtr ppvBits, IntPtr hSection, uint offset);
    [DllImport("gdi32.dll")] private static extern bool BitBlt(IntPtr hdcDest, int nXDest, int nYDest, int nWidth, int nHeight, IntPtr hdcSrc, int nXSrc, int nYSrc, int dwRop);

    public const uint SWP_NOZORDER = 0x0004;
    public const uint SWP_NOACTIVATE = 0x0010;
    public const int SW_RESTORE = 9;
    public const int DWMWA_EXTENDED_FRAME_BOUNDS = 9;
    public const uint PW_RENDERFULLCONTENT = 0x00000002;
    private const uint DIB_RGB_COLORS = 0;
    private const uint BI_RGB = 0;
    private const int SRCCOPY = 0x00CC0020;

    public static IntPtr FindMainWindow(uint processId, string titleContains) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hwnd, lParam) => {
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid != processId) return true;
            if (!IsWindowVisible(hwnd)) return true;
            var sb = new StringBuilder(512);
            GetWindowText(hwnd, sb, sb.Capacity);
            var title = sb.ToString();
            if (string.IsNullOrEmpty(title)) return true;
            if (title.IndexOf(titleContains, StringComparison.OrdinalIgnoreCase) >= 0) {
                found = hwnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static CaptureData Capture(IntPtr hwnd) {
        RECT rect;
        int hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, out rect, Marshal.SizeOf(typeof(RECT)));
        if (hr != 0) {
            GetWindowRect(hwnd, out rect);
        }
        int width = Math.Max(1, rect.Right - rect.Left);
        int height = Math.Max(1, rect.Bottom - rect.Top);

        IntPtr screenDc = GetWindowDC(hwnd);
        if (screenDc == IntPtr.Zero) throw new InvalidOperationException("GetWindowDC failed");
        IntPtr memDc = IntPtr.Zero;
        IntPtr dib = IntPtr.Zero;
        IntPtr old = IntPtr.Zero;
        IntPtr bits = IntPtr.Zero;
        try {
            memDc = CreateCompatibleDC(screenDc);
            if (memDc == IntPtr.Zero) throw new InvalidOperationException("CreateCompatibleDC failed");

            var bmi = new BITMAPINFO();
            bmi.bmiHeader.biSize = (uint)Marshal.SizeOf(typeof(BITMAPINFOHEADER));
            bmi.bmiHeader.biWidth = width;
            bmi.bmiHeader.biHeight = -height;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            bmi.bmiHeader.biSizeImage = (uint)(width * height * 4);

            dib = CreateDIBSection(screenDc, ref bmi, DIB_RGB_COLORS, out bits, IntPtr.Zero, 0);
            if (dib == IntPtr.Zero || bits == IntPtr.Zero) throw new InvalidOperationException("CreateDIBSection failed");
            old = SelectObject(memDc, dib);

            bool ok = PrintWindow(hwnd, memDc, PW_RENDERFULLCONTENT);
            if (!ok) throw new InvalidOperationException("PrintWindow capture failed");

            var bytes = new byte[width * height * 4];
            Marshal.Copy(bits, bytes, 0, bytes.Length);
            return new CaptureData { Width = width, Height = height, Bgra = bytes };
        } finally {
            if (old != IntPtr.Zero && memDc != IntPtr.Zero) SelectObject(memDc, old);
            if (dib != IntPtr.Zero) DeleteObject(dib);
            if (memDc != IntPtr.Zero) DeleteDC(memDc);
            ReleaseDC(hwnd, screenDc);
        }
    }
}
'@

function Wait-Until([scriptblock]$Condition, [string]$Message, [int]$TimeoutSeconds = 30) {
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while ([DateTime]::UtcNow -lt $deadline) {
        $value = & $Condition
        if ($value) { return $value }
        Start-Sleep -Milliseconds 200
    }
    throw $Message
}

function Get-WindowRectObject([IntPtr]$Hwnd) {
    $rect = New-Object CarbonCaptureNative+RECT
    [void][CarbonCaptureNative]::GetWindowRect($Hwnd, [ref]$rect)
    [pscustomobject]@{
        left = $rect.Left; top = $rect.Top; right = $rect.Right; bottom = $rect.Bottom;
        width = [Math]::Max(0, $rect.Right - $rect.Left)
        height = [Math]::Max(0, $rect.Bottom - $rect.Top)
    }
}

function Set-WindowSize([IntPtr]$Hwnd, [int]$Width, [int]$Height) {
    [void][CarbonCaptureNative]::ShowWindow($Hwnd, [CarbonCaptureNative]::SW_RESTORE)
    [void][CarbonCaptureNative]::BringWindowToTop($Hwnd)
    [void][CarbonCaptureNative]::SetForegroundWindow($Hwnd)
    $ok = [CarbonCaptureNative]::SetWindowPos($Hwnd, [IntPtr]::Zero, 50, 50, $Width, $Height, [CarbonCaptureNative]::SWP_NOZORDER)
    if (-not $ok) { throw "SetWindowPos failed for ${Width}x${Height}" }
    Start-Sleep -Milliseconds 500
    $actual = Get-WindowRectObject $Hwnd
    # Try once more if the window manager clamped it far off.
    if ([Math]::Abs($actual.width - $Width) -gt 40 -or [Math]::Abs($actual.height - $Height) -gt 40) {
        [void][CarbonCaptureNative]::SetWindowPos($Hwnd, [IntPtr]::Zero, 50, 50, $Width, $Height, [CarbonCaptureNative]::SWP_NOZORDER)
        Start-Sleep -Milliseconds 500
    }
}

function Get-BitmapStats([System.Drawing.Bitmap]$Bmp) {
    $w = $Bmp.Width
    $h = $Bmp.Height
    $rect = [System.Drawing.Rectangle]::new(0, 0, $w, $h)
    $data = $Bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $stride = [Math]::Abs($data.Stride)
        $bytes = New-Object byte[] ($stride * $h)
        [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $bytes, 0, $bytes.Length)
    } finally {
        $Bmp.UnlockBits($data)
    }
    # Sample pixels for variance/unique count (every 16th pixel in each axis).
    $set = [System.Collections.Generic.HashSet[int]]::new()
    $count = 0L
    $sum = 0.0
    $sumSq = 0.0
    $stepY = 16
    $stepX = 16
    for ($y = 0; $y -lt $h; $y += $stepY) {
        $row = $y * $stride
        for ($x = 0; $x -lt $w; $x += $stepX) {
            $i = $row + ($x * 4)
            $b = [int]$bytes[$i]
            $g = [int]$bytes[$i + 1]
            $r = [int]$bytes[$i + 2]
            # Ignore alpha for visual uniqueness, but keep it for blank check by using RGB.
            $rgb = ($r -shl 16) -bor ($g -shl 8) -bor $b
            [void]$set.Add($rgb)
            $lum = (0.2126 * $r) + (0.7152 * $g) + (0.0722 * $b)
            $sum += $lum
            $sumSq += $lum * $lum
            $count++
        }
    }
    $mean = if ($count -gt 0) { $sum / $count } else { 0 }
    $variance = if ($count -gt 0) { ($sumSq / $count) - ($mean * $mean) } else { 0 }
    [pscustomobject]@{
        uniqueRgbSampleCount = $set.Count
        sampleCount = $count
        luminanceMean = [Math]::Round($mean, 4)
        luminanceVariance = [Math]::Round($variance, 4)
    }
}

function Get-FileSha256([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Save-Capture([IntPtr]$Hwnd, [string]$Path) {
    $cap = [CarbonCaptureNative]::Capture($Hwnd)
    $bmp = New-Object System.Drawing.Bitmap($cap.Width, $cap.Height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $rect = [System.Drawing.Rectangle]::new(0, 0, $cap.Width, $cap.Height)
        $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::WriteOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            [System.Runtime.InteropServices.Marshal]::Copy($cap.Bgra, 0, $data.Scan0, $cap.Bgra.Length)
        } finally {
            $bmp.UnlockBits($data)
        }
        $dir = Split-Path -Parent $Path
        [IO.Directory]::CreateDirectory($dir) | Out-Null
        $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $bmp.Dispose()
    }
}

function Assert-CaptureValid([string]$Path, [string]$Label) {
    $bmp = [System.Drawing.Bitmap]::FromFile($Path)
    try {
        $stats = Get-BitmapStats $bmp
        $w = $bmp.Width
        $h = $bmp.Height
    } finally {
        $bmp.Dispose()
    }
    if ($w -lt 100 -or $h -lt 100) {
        throw "${Label}: capture too small ${w}x${h}"
    }
    # Blank/uniform detection: very few distinct sampled colors or near-zero luminance variance.
    if ($stats.uniqueRgbSampleCount -lt 8) {
        throw "${Label}: capture appears blank/uniform (uniqueRgbSampleCount=$($stats.uniqueRgbSampleCount), variance=$($stats.luminanceVariance), mean=$($stats.luminanceMean))"
    }
    if ($stats.luminanceVariance -lt 1.0) {
        throw "${Label}: capture appears blank/uniform (uniqueRgbSampleCount=$($stats.uniqueRgbSampleCount), variance=$($stats.luminanceVariance), mean=$($stats.luminanceMean))"
    }
    return $stats
}

function Invoke-StableCapture([IntPtr]$Hwnd, [string]$Path, [string]$Label) {
    $first = "$Path.first.png"
    $second = "$Path.second.png"
    if (Test-Path $first) { Remove-Item -LiteralPath $first -Force }
    if (Test-Path $second) { Remove-Item -LiteralPath $second -Force }
    # Allow WebView2 to finish painting. Only identical consecutive frames qualify.
    for ($attempt = 1; $attempt -le 6; $attempt++) {
        Save-Capture $Hwnd $first
        Start-Sleep -Milliseconds 350
        Save-Capture $Hwnd $second
        $hash1 = Get-FileSha256 $first
        $hash2 = Get-FileSha256 $second
        try {
            $stats1 = Assert-CaptureValid $first $Label
            $stats2 = Assert-CaptureValid $second "$Label (second grab)"
        } catch {
            if ($attempt -eq 6 -or $_.Exception.Message -notlike '*capture appears blank/uniform*') { throw }
            continue
        }
        if ($hash1 -eq $hash2) { break }
    }
    if ($hash1 -ne $hash2) {
        throw "${Label}: capture changed between two consecutive grabs (stale/unstable detection). first=$hash1 second=$hash2"
    }
    Move-Item -LiteralPath $first -Destination $Path -Force
    Remove-Item -LiteralPath $second -Force
    $size = (Get-Item -LiteralPath $Path).Length
    $bmp = [System.Drawing.Bitmap]::FromFile($Path)
    try { $w = $bmp.Width; $h = $bmp.Height } finally { $bmp.Dispose() }
    [pscustomobject]@{
        path = $Path
        sha256 = $hash1
        bytes = [long]$size
        width = $w
        height = $h
        stats = $stats1
        secondGrabSha256 = $hash2
        stable = $true
    }
}

function Find-UiaElement([System.Windows.Automation.AutomationElement]$Root, [string]$Name) {
    $cond = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
    $Root.FindFirst($scope::Descendants, $cond)
}

function Find-UiaElementLike([System.Windows.Automation.AutomationElement]$Root, [string]$Pattern) {
    $all = $Root.FindAll($scope::Descendants, $conditionTrue)
    for ($i = 0; $i -lt $all.Count; $i++) {
        $n = $all.Item($i).Current.Name
        if ($n -and $n -like $Pattern) { return $all.Item($i) }
    }
    return $null
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CarbonCaptureMouse {
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, UIntPtr dwExtraInfo);
    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP = 0x0004;
}
'@ -ErrorAction SilentlyContinue

function Click-UiaCenter([System.Windows.Automation.AutomationElement]$Element) {
    if ($null -eq $Element) { throw 'Cannot click null UIA element' }
    $r = $Element.Current.BoundingRectangle
    $x = [int]($r.X + ($r.Width / 2))
    $y = [int]($r.Y + ($r.Height / 2))
    [void][CarbonCaptureMouse]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 60
    [CarbonCaptureMouse]::mouse_event([CarbonCaptureMouse]::MOUSEEVENTF_LEFTDOWN, 0, 0, 0, [UIntPtr]::Zero)
    [CarbonCaptureMouse]::mouse_event([CarbonCaptureMouse]::MOUSEEVENTF_LEFTUP, 0, 0, 0, [UIntPtr]::Zero)
}

function Invoke-UiaElement([System.Windows.Automation.AutomationElement]$Element) {
    if ($null -eq $Element) { throw 'Cannot invoke null UIA element' }
    $invokeRef = $null
    if ($Element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invokeRef)) {
        $p = $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
        $p.Invoke()
        return
    }
    $selRef = $null
    if ($Element.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$selRef)) {
        $p = $Element.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
        $p.Select()
        return
    }
    Click-UiaCenter $Element
}

function Wait-UiaName([System.Windows.Automation.AutomationElement]$Root, [string]$Name, [int]$TimeoutSeconds = 30) {
    Wait-Until { Find-UiaElement $Root $Name } "UIA element not found: $Name" $TimeoutSeconds
}

$exe = (Resolve-Path -LiteralPath $Executable).Path
$out = [IO.Path]::GetFullPath($OutputDir)
$manifestOut = [IO.Path]::GetFullPath($ManifestPath)
[IO.Directory]::CreateDirectory($out) | Out-Null
[IO.Directory]::CreateDirectory((Split-Path -Parent $manifestOut)) | Out-Null

if (-not $CommitSha) {
    try { $CommitSha = (& git -C (Split-Path -Parent $exe) rev-parse HEAD 2>$null) } catch { }
    if (-not $CommitSha) { $CommitSha = 'unknown' }
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("carbon-readme-screenshots-" + [Guid]::NewGuid().ToString('N'))
$webviewData = Join-Path $work 'webview2'
[IO.Directory]::CreateDirectory($webviewData) | Out-Null
[void][CarbonCaptureNative]::SetProcessDPIAware()

function Find-TauriControl([System.Windows.Automation.AutomationElement]$Root, [string]$Name, [string]$ControlTypeName = '') {
    $cond = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
    $matches = $Root.FindAll($scope::Descendants, $cond)
    for ($i = 0; $i -lt $matches.Count; $i++) {
        $el = $matches.Item($i)
        if (-not $ControlTypeName -or $el.Current.ControlType.ProgrammaticName -eq "ControlType.$ControlTypeName") {
            return $el
        }
    }
    return $null
}

function Find-TauriControlLike([System.Windows.Automation.AutomationElement]$Root, [string]$Pattern, [string]$ControlTypeName = '') {
    $all = $Root.FindAll($scope::Descendants, $conditionTrue)
    for ($i = 0; $i -lt $all.Count; $i++) {
        $el = $all.Item($i)
        if ($ControlTypeName -and $el.Current.ControlType.ProgrammaticName -ne "ControlType.$ControlTypeName") {
            continue
        }
        $n = $el.Current.Name
        if ($n -and $n -like $Pattern) { return $el }
    }
    return $null
}

function Find-TauriCompactBackButton([System.Windows.Automation.AutomationElement]$Root) {
    foreach ($workspaceName in @('Instance workspace', 'World workspace')) {
        $workspace = Find-TauriControl $Root $workspaceName ''
        if ($null -ne $workspace) {
            $btn = Find-TauriControl $workspace 'Library' 'Button'
            if ($null -ne $btn) { return $btn }
        }
    }
    return $null
}

function Open-TauriControl([System.Windows.Automation.AutomationElement]$Element) {
    if ($null -eq $Element) { throw 'Cannot open null UIA element' }
    $expandRef = $null
    if ($Element.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$expandRef)) {
        $Element.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
        return
    }
    Invoke-UiaElement $Element
}

function Set-TauriDarkAppearance([System.Windows.Automation.AutomationElement]$Root) {
    $menuBtn = Wait-Until { Find-TauriControl $Root 'Menu' 'Button' } 'Titlebar Menu button not found' 30
    Open-TauriControl $menuBtn
    $appearanceItem = Wait-Until { Find-TauriControlLike $Root '*Appearance*' 'MenuItem' } 'Appearance menu item not found' 15
    Open-TauriControl $appearanceItem
    $darkItem = Wait-Until { Find-TauriControl $Root 'Dark' 'RadioButton' } 'Dark appearance menu item not found' 15
    Invoke-UiaElement $darkItem
    Start-Sleep -Milliseconds 300
    # Ensure the menu closes without sending keystrokes outside our window.
    $expandRef = $null
    if ($null -ne (Find-TauriControlLike $Root '*Appearance*' 'MenuItem') -and
        $menuBtn.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$expandRef)) {
        $menuBtn.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
        Start-Sleep -Milliseconds 200
    }
    $null = Wait-Until {
        if ($null -eq (Find-TauriControlLike $Root '*Appearance*' 'MenuItem')) { $true } else { $null }
    } 'Titlebar menu did not close after selecting Dark appearance' 10
}

$process = $null
try {
    $psi = [Diagnostics.ProcessStartInfo]::new($exe)
    $psi.UseShellExecute = $false
    $psi.WorkingDirectory = Split-Path -Parent $exe
    $psi.Arguments = '--comparison-review'
    $psi.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
    $psi.Environment['WEBVIEW2_USER_DATA_FOLDER'] = $webviewData
    $process = [Diagnostics.Process]::Start($psi)

    $hwnd = Wait-Until {
        if ($process.HasExited) { throw "Launcher exited before window became ready (exit code $($process.ExitCode))" }
        $h = [CarbonCaptureNative]::FindMainWindow([uint32]$process.Id, 'Carbon Desktop')
        if ($h -ne [IntPtr]::Zero) { $h } else { $null }
    } 'Main window not found' $ReadyTimeoutSeconds

    [void][CarbonCaptureNative]::ShowWindow($hwnd, [CarbonCaptureNative]::SW_RESTORE)
    [void][CarbonCaptureNative]::SetForegroundWindow($hwnd)
    Start-Sleep -Milliseconds 1000

    $root = Wait-Until {
        try { $uia::FromHandle($hwnd) } catch { $null }
    } 'UIA root not available for main window' 30

    # Wait for the disposable comparison-review library to render.
    $null = Wait-Until {
        if ($process.HasExited) { throw "Launcher exited while waiting for comparison-review library (exit code $($process.ExitCode))" }
        $list = Find-TauriControl $root 'All instances' 'List'
        $item = Find-TauriControl $root 'Vanilla survival' 'Text'
        if ($null -ne $list -and $null -ne $item) { $true } else { $null }
    } "Comparison-review library ('All instances' / 'Vanilla survival') not ready within $ReadyTimeoutSeconds seconds" $ReadyTimeoutSeconds

    # Force deterministic dark appearance via the app menu inside the disposable WebView2 profile.
    Set-TauriDarkAppearance $root

    $captures = New-Object System.Collections.Generic.List[object]

    function Capture-State([string]$Id, [string]$Alt, [int]$Width, [int]$Height, [scriptblock]$Prepare) {
        & $Prepare
        Set-WindowSize $hwnd $Width $Height
        Start-Sleep -Milliseconds $SettleMilliseconds
        $rect = Get-WindowRectObject $hwnd
        $file = Join-Path $out ($Id + '.png')
        $cap = Invoke-StableCapture $hwnd $file $Id
        $captures.Add([ordered]@{
            id = $Id
            file = (Split-Path -Leaf $file)
            alt = $Alt
            width = $cap.width
            height = $cap.height
            bytes = $cap.bytes
            sha256 = $cap.sha256
            windowRect = [ordered]@{ left = $rect.left; top = $rect.top; right = $rect.right; bottom = $rect.bottom; width = $rect.width; height = $rect.height }
            stats = [ordered]@{
                uniqueRgbSampleCount = $cap.stats.uniqueRgbSampleCount
                sampleCount = $cap.stats.sampleCount
                luminanceMean = $cap.stats.luminanceMean
                luminanceVariance = $cap.stats.luminanceVariance
            }
            stableTwoGrab = $cap.stable
            secondGrabSha256 = $cap.secondGrabSha256
        }) | Out-Null
        Write-Host "Captured $Id $($cap.width)x$($cap.height) sha256=$($cap.sha256)"
    }

    # library-wide: library rail and selected instance details in a wide window.
    Capture-State -Id 'library-wide' -Alt 'Carbon Desktop library showing local instances in a wide window' -Width 1280 -Height 860 -Prepare {
        $list = Wait-Until { Find-TauriControl $root 'All instances' 'List' } 'library-wide: expected All instances list' 15
        $null = $list
        $target = Wait-Until { Find-TauriControl $root 'Vanilla survival' 'Text' } 'library-wide: expected Vanilla survival instance' 15
        $null = $target
    }

    # library-compact: compact library list.
    Capture-State -Id 'library-compact' -Alt 'Carbon Desktop library list in a compact window' -Width 520 -Height 810 -Prepare {
        Set-WindowSize $hwnd 520 810
        Start-Sleep -Milliseconds 500
        # If compact detail view is open, return to the list.
        $back = Find-TauriCompactBackButton $root
        if ($null -ne $back) {
            Invoke-UiaElement $back
            Start-Sleep -Milliseconds 500
        }
        $listControl = Wait-Until { Find-TauriControlLike $root 'Search instances*' 'Edit' } 'library-compact: expected library list control "Search instances"' 15
        $null = $listControl
        if ($null -ne (Find-TauriCompactBackButton $root)) {
            throw 'library-compact: unexpected compact detail back button "Library"'
        }
    }

    # instance-compact: select a known instance in compact view and assert detail pane.
    Capture-State -Id 'instance-compact' -Alt 'Carbon Desktop selected instance details in a compact window' -Width 520 -Height 810 -Prepare {
        Set-WindowSize $hwnd 520 810
        Start-Sleep -Milliseconds 500
        $back = Find-TauriCompactBackButton $root
        if ($null -ne $back) {
            Invoke-UiaElement $back
            Start-Sleep -Milliseconds 400
        }

        $target = Wait-Until { Find-TauriControlLike $root '*Vanilla survival*' 'Button' } 'Could not find Vanilla survival instance button for instance-compact capture' 15
        $invoked = $false
        try { Invoke-UiaElement $target; $invoked = $true } catch { }
        Start-Sleep -Milliseconds 500
        $detail = Find-TauriCompactBackButton $root
        if ($null -eq $detail) {
            Click-UiaCenter $target
            Start-Sleep -Milliseconds 700
            $detail = Find-TauriCompactBackButton $root
        }
        if ($null -eq $detail) {
            throw "instance-compact: expected compact detail back button ('Library') after selecting instance; invoked=$invoked"
        }
        if ($null -ne (Find-TauriControlLike $root 'Search instances*' 'Edit')) {
            throw 'instance-compact: still in the library list ("Search instances" present)'
        }
    }

    # Reject duplicate screens (guards against stale/wrong-state captures).
    $hashes = @($captures | ForEach-Object { [string]$_.sha256 })
    $unique = @($hashes | Select-Object -Unique)
    if ($unique.Count -ne $hashes.Count) {
        throw "Duplicate screenshot hashes detected: $($hashes -join ', ')"
    }
    $wideShot = $captures | Where-Object { $_.id -eq 'library-wide' } | Select-Object -First 1
    $compactShot = $captures | Where-Object { $_.id -eq 'library-compact' } | Select-Object -First 1
    if ($null -eq $wideShot -or $null -eq $compactShot) { throw 'Missing wide/compact screenshots for width check' }
    if ([int]$wideShot.width -lt 900) { throw "library-wide width too small: $($wideShot.width)" }
    if ([int]$compactShot.width -gt 700) { throw "library-compact width too large: $($compactShot.width)" }
    if (([int]$wideShot.width - [int]$compactShot.width) -lt 200) {
        throw "Wide/compact width separation too small: wide=$($wideShot.width) compact=$($compactShot.width)"
    }
    $detailShot = $captures | Where-Object { $_.id -eq 'instance-compact' } | Select-Object -First 1
    if ($null -eq $detailShot) { throw 'Missing instance-compact capture' }
    $detailShot['detailControlVerified'] = 'Library'

    $shots = @()
    foreach ($c in $captures) { $shots += $c }
    $manifest = [ordered]@{}
    $manifest['schema'] = 'carbon-readme-screenshots/v1'
    $manifest['generatedAt'] = [DateTime]::UtcNow.ToString('o')
    $manifest['commit'] = [string]$CommitSha
    $manifest['sourceRef'] = [string]$SourceRef
    $manifest['repository'] = 'carbon-mine/carbon-desktop'
    $manifest['appearance'] = 'dark'
    $manifest['executable'] = [string]$exe
    $manifest['seed'] = [ordered]@{
        fixtures = 'comparison-review'
        flag = '--comparison-review'
        readyControl = 'All instances'
        readyInstance = 'Vanilla survival'
    }
    $manifest['screenshots'] = $shots
    $manifestJson = ($manifest | ConvertTo-Json -Depth 8) + "`n"
    [IO.File]::WriteAllText($manifestOut, $manifestJson, [Text.UTF8Encoding]::new($false))
    Write-Host "Wrote manifest $manifestOut"
}
catch {
    Write-Host "CAPTURE ERROR: $($_.Exception.GetType().FullName): $($_.Exception.Message)"
    Write-Host "SCRIPT STACK: $($_.ScriptStackTrace)"
    if ($_.Exception.InnerException) { Write-Host "INNER: $($_.Exception.InnerException.Message)" }
    throw
}
finally {
    if ($null -ne $process -and -not $process.HasExited) {
        try { $process.CloseMainWindow() | Out-Null } catch { }
        Start-Sleep -Milliseconds 500
        if (-not $process.HasExited) {
            try { $process.Kill() } catch { }
        }
        try { $null = $process.WaitForExit(5000) } catch { }
    }
    if ($null -ne $process) {
        try { $process.Dispose() } catch { }
    }
    if (Test-Path -LiteralPath $work) {
        Start-Sleep -Milliseconds 300
        try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue } catch { }
    }
}
