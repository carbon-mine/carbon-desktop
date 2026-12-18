# SPDX-License-Identifier: MPL-2.0
<#
.SYNOPSIS
Captures the first-slice contrast evidence frame for the Carbon Desktop GPUI Home surface.

.DESCRIPTION
CDESK-136 first slice: one launch, one appearance, one scene (mistral-canyon), one
target (home-pick, crates/gpui-launcher/src/home.rs:715) and one window size (520x900).
The appearance is a parameter with the dark default preserved; `light` runs the same
capture and measurement geometry for the paired light evidence.

The script RECORDS contrast, focus and scene-identity measurements; it never enforces a
contrast verdict. A `below` result is evidence, not failure. Every barrier condition from
the plan stops the run and writes a `barrier` manifest instead of synthesizing evidence.

Stable frames U (focus on a far control: the Library tab) and F (home-pick focused) are
captured and diffed; a ring color is only measured when the diff is confined to the ring
band. Scene identity is inferred by reference diff over pure-backdrop tiles, never from
the credit string alone.

The helper block below is mirrored from scripts/capture-readme-screenshots.ps1. See the
mirroring header in the helper block and Assert-HelperDrift for the drift guard.

.NOTES
Requires a prebuilt carbon-desktop-gpui.exe. Without one, local qualification is blocked
and the hosted windows-2025 job is the qualification path (plan 2.7).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDir,
    [Parameter(Mandatory)][string]$ManifestPath,
    [string]$CommitSha = '',
    [string]$SourceRef = '',
    [ValidateSet('dark', 'light')]
    [string]$Appearance = 'dark',
    [int]$ReadyTimeoutSeconds = 120,
    [int]$SettleMilliseconds = 1500
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# ---------------------------------------------------------------------------
# Declared thresholds. Recorded in the manifest before the run; a change after
# seeing results requires a re-run and both values recorded (plan 2.3).
# ---------------------------------------------------------------------------
$Th = @{
    bitmapWidth              = 520
    bitmapHeight             = 900
    bitmapTolerancePx        = 8
    maxViewportWidth         = 736
    focusDiffChannelDelta    = 8
    minChangedPixels         = 400
    minPerimeterCoverage     = 0.8
    minLargestComponentShare = 0.8
    ringInsidePx             = 2
    ringOutsidePx            = 10
    boundaryBackdropInner    = 10
    boundaryBackdropOuter    = 18
    ringBackdropInner        = 12
    ringBackdropOuter        = 20
    maxSideDispersion        = 32.0
    tileSize                 = 64
    tileMarginFromControl    = 24
    minTiles                 = 4
    tileGridStep             = 32
    sceneFallbackDelta       = 6
    sceneFallbackMaxFraction = 0.5
    sceneMinUniqueColors     = 24
    sceneHueIntersection     = 0.55
    sceneMeanLumaTolerance   = 25.0
    textInsetLeft            = 38
    textInsetRight           = 34
    textInsetY               = 8
    tabCap                   = 40
    contrastTextMin          = 4.5
    contrastNonTextMin       = 3.0
}

# The appearance parameter changes only the seeded preference, the frame/file
# labels and the manifest provenance. Thresholds, bands, calibration and
# comparison geometry are shared with the default dark run.
$frameName = "home-$Appearance-focus"

# ---------------------------------------------------------------------------
# Native interop. This class is evidence-specific; the README harness class is
# mirrored separately in the helper block.
# ---------------------------------------------------------------------------
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class CarbonContrastNative {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X; public int Y; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MONITORINFO {
        public int cbSize;
        public RECT rcMonitor;
        public RECT rcWork;
        public uint dwFlags;
    }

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
        public bool PrintWindowSucceeded;
        public string PixelSource;
        public string RectSource;
        public int OriginLeft;
        public int OriginTop;
        public int WindowOriginLeft;
        public int WindowOriginTop;
        public int FallbackOriginLeft;
        public int FallbackOriginTop;
        public int FallbackWidth;
        public int FallbackHeight;
    }

    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern IntPtr GetThreadDpiAwarenessContext();
    [DllImport("user32.dll")] public static extern bool AreDpiAwarenessContextsEqual(IntPtr a, IntPtr b);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int cmd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr insertAfter, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd, ref POINT point);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attribute, out RECT rect, int size);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("user32.dll")] public static extern bool GetMonitorInfo(IntPtr monitor, ref MONITORINFO info);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr hwnd, int index);
    [DllImport("user32.dll")] public static extern IntPtr GetWindowDC(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hwnd, IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr hdc);
    [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr hdc, IntPtr obj);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateDIBSection(IntPtr hdc, ref BITMAPINFO pbmi, uint usage, out IntPtr bits, IntPtr section, uint offset);
    [DllImport("gdi32.dll")] public static extern bool BitBlt(IntPtr dest, int x, int y, int w, int h, IntPtr src, int sx, int sy, int rop);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);

    public const int DWMWA_EXTENDED_FRAME_BOUNDS = 9;
    public const uint PW_RENDERFULLCONTENT = 0x00000002;
    public const uint SWP_NOZORDER = 0x0004;
    public const int SW_RESTORE = 9;
    public const int SM_CXSCREEN = 0;
    public const int SM_CYSCREEN = 1;
    public const int SM_CXMAXTRACK = 59;
    public const int SM_CYMAXTRACK = 60;
    public const uint MONITOR_DEFAULTTONEAREST = 2;
    public const int GWL_STYLE = -16;
    public const int WS_THICKFRAME = 0x00040000;
    public const int WS_MAXIMIZEBOX = 0x00010000;
    private const uint DIB_RGB_COLORS = 0;
    private const uint BI_RGB = 0;
    private const int SRCCOPY = 0x00CC0020;

    public static CaptureData CaptureWithOrigin(IntPtr hwnd) {
        RECT dwm;
        int hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, out dwm, Marshal.SizeOf(typeof(RECT)));
        RECT rect;
        string rectSource;
        if (hr == 0) {
            rect = dwm;
            rectSource = "dwm-extended-frame";
        } else {
            GetWindowRect(hwnd, out rect);
            rectSource = "getwindowrect";
        }

        IntPtr screenDc = GetWindowDC(hwnd);
        if (screenDc == IntPtr.Zero) throw new InvalidOperationException("GetWindowDC failed");
        try {
            int width = Math.Max(1, rect.Right - rect.Left);
            int height = Math.Max(1, rect.Bottom - rect.Top);
            CaptureData data = CaptureInto(screenDc, hwnd, width, height, true);
            if (data != null) {
                // Two candidate origins are recorded, never assumed: the DWM extended
                // frame that sized the bitmap, and the GetWindowRect origin where
                // PrintWindow renders the window into the DC. The managed calibration
                // against a painted control decides which one the pixels follow.
                RECT wrWindow;
                GetWindowRect(hwnd, out wrWindow);
                data.PrintWindowSucceeded = true;
                data.PixelSource = "printwindow";
                data.OriginLeft = rect.Left;
                data.OriginTop = rect.Top;
                data.WindowOriginLeft = wrWindow.Left;
                data.WindowOriginTop = wrWindow.Top;
                data.RectSource = rectSource;
                return data;
            }
            // PrintWindow failed: the BitBlt fallback reads GetWindowDC at 0,0, so it is
            // sized from GetWindowRect and its origin is recorded separately (plan 2.1).
            RECT wr;
            GetWindowRect(hwnd, out wr);
            int fw = Math.Max(1, wr.Right - wr.Left);
            int fh = Math.Max(1, wr.Bottom - wr.Top);
            data = CaptureInto(screenDc, hwnd, fw, fh, false);
            if (data == null) throw new InvalidOperationException("PrintWindow and BitBlt capture failed");
            data.PrintWindowSucceeded = false;
            data.PixelSource = "bitblt-fallback";
            data.OriginLeft = wr.Left;
            data.OriginTop = wr.Top;
            data.WindowOriginLeft = wr.Left;
            data.WindowOriginTop = wr.Top;
            data.FallbackOriginLeft = wr.Left;
            data.FallbackOriginTop = wr.Top;
            data.FallbackWidth = fw;
            data.FallbackHeight = fh;
            // The fallback origin above comes from GetWindowRect, so record that truthfully.
            data.RectSource = "getwindowrect";
            return data;
        } finally {
            ReleaseDC(hwnd, screenDc);
        }
    }

    private static CaptureData CaptureInto(IntPtr screenDc, IntPtr hwnd, int width, int height, bool tryPrintWindow) {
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
            bool ok;
            if (tryPrintWindow) {
                ok = PrintWindow(hwnd, memDc, PW_RENDERFULLCONTENT);
            } else {
                ok = BitBlt(memDc, 0, 0, width, height, screenDc, 0, 0, SRCCOPY);
            }
            if (!ok) return null;
            byte[] bytes = new byte[width * height * 4];
            Marshal.Copy(bits, bytes, 0, bytes.Length);
            CaptureData data = new CaptureData();
            data.Width = width;
            data.Height = height;
            data.Bgra = bytes;
            return data;
        } finally {
            if (old != IntPtr.Zero && memDc != IntPtr.Zero) SelectObject(memDc, old);
            if (dib != IntPtr.Zero) DeleteObject(dib);
            if (memDc != IntPtr.Zero) DeleteDC(memDc);
        }
    }
}
'@

# ---------------------------------------------------------------------------
# DPI awareness must be set before any UIA query (plan 2.1). PER_MONITOR_AWARE_V2
# is the DPI_AWARENESS_CONTEXT value -4. The result is asserted inside the run.
# ---------------------------------------------------------------------------
$perMonitorV2 = [IntPtr]::new(-4)
$dpiAwareness = 'unknown'
if ([CarbonContrastNative]::SetProcessDpiAwarenessContext($perMonitorV2)) {
    $dpiAwareness = 'per-monitor-v2'
} else {
    $currentContext = [CarbonContrastNative]::GetThreadDpiAwarenessContext()
    if ([CarbonContrastNative]::AreDpiAwarenessContextsEqual($currentContext, $perMonitorV2)) {
        $dpiAwareness = 'per-monitor-v2'
    } else {
        $dpiAwareness = 'other:' + ([Int64]$currentContext)
    }
}

try { Add-Type -AssemblyName System.Drawing.Common -ErrorAction Stop } catch { }
try { Add-Type -AssemblyName System.Windows.Forms -ErrorAction Stop } catch { }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$uia = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$conditionTrue = [System.Windows.Automation.Condition]::TrueCondition

# ---------------------------------------------------------------------------
# MIRRORED HELPER BLOCK - source: scripts/capture-readme-screenshots.ps1
#
# Mirroring rule: every function below is copied verbatim from the README capture
# harness. Do not edit a mirrored function here. Edit the source and re-mirror, or
# extract the helpers into a shared .ps1 in a separate, non-required change.
#
# Drift guard: Assert-HelperDrift() asserts the expected 13 mirrored names exist in
# BOTH scripts, extracts every function definition present in both, normalizes line
# endings and trailing whitespace, and compares SHA-256 hashes. Any divergence or a
# missing/renamed helper fails this script before launch (plan 2.9).
# ---------------------------------------------------------------------------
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

    public sealed class ProcessWindowRow {
        public long Hwnd;
        public string Title;
        public string ClassName;
        public long Owner;
        public bool Visible;
        public RECT Rect;
    }

    private delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdcBlt, uint nFlags);
    [DllImport("user32.dll")] public static extern IntPtr GetWindowDC(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr hWnd, IntPtr hDC);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr hWnd, uint uCmd);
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
    public const uint GW_OWNER = 0x0004;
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

    public static ProcessWindowRow[] ListProcessWindows(uint processId) {
        var rows = new System.Collections.Generic.List<ProcessWindowRow>();
        EnumWindows((hwnd, lParam) => {
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid != processId) return true;
            var title = new StringBuilder(512);
            GetWindowText(hwnd, title, title.Capacity);
            var className = new StringBuilder(256);
            GetClassName(hwnd, className, className.Capacity);
            RECT rect;
            GetWindowRect(hwnd, out rect);
            rows.Add(new ProcessWindowRow {
                Hwnd = hwnd.ToInt64(),
                Title = title.ToString(),
                ClassName = className.ToString(),
                Owner = GetWindow(hwnd, GW_OWNER).ToInt64(),
                Visible = IsWindowVisible(hwnd),
                Rect = rect
            });
            return true;
        }, IntPtr.Zero);
        return rows.ToArray();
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
            if (!ok) {
                ok = BitBlt(memDc, 0, 0, width, height, screenDc, 0, 0, SRCCOPY);
            }
            if (!ok) throw new InvalidOperationException("PrintWindow and BitBlt capture failed");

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
    Save-Capture $Hwnd $first
    Start-Sleep -Milliseconds 350
    Save-Capture $Hwnd $second
    $hash1 = Get-FileSha256 $first
    $hash2 = Get-FileSha256 $second
    $stats1 = Assert-CaptureValid $first $Label
    $stats2 = Assert-CaptureValid $second "$Label (second grab)"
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

# ---------------------------------------------------------------------------
# Evidence-specific helpers
# ---------------------------------------------------------------------------

function Get-FunctionDefinitions {
    param([string]$Path)
    $lines = [IO.File]::ReadAllLines($Path)
    $defs = [ordered]@{}
    $current = $null
    $buffer = New-Object System.Collections.Generic.List[string]
    foreach ($line in $lines) {
        if ($null -eq $current) {
            $match = [regex]::Match($line, '^function\s+([A-Za-z0-9_-]+)')
            if ($match.Success) {
                $current = $match.Groups[1].Value
                $buffer.Clear()
                $buffer.Add($line)
            }
        } else {
            $buffer.Add($line)
            if ($line -eq '}') {
                $defs[$current] = ($buffer -join "`n")
                $current = $null
                $buffer.Clear()
            }
        }
    }
    return $defs
}

function Get-NormalizedHash {
    param([string]$Text)
    $lines = $Text -split "`r?`n"
    $normalized = (($lines | ForEach-Object { $_.TrimEnd() }) -join "`n").Trim()
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($normalized)
        $hash = $sha.ComputeHash($bytes)
        return ([System.BitConverter]::ToString($hash)).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

function Assert-HelperDrift {
    $sourcePath = Join-Path $PSScriptRoot 'capture-readme-screenshots.ps1'
    if (-not (Test-Path -LiteralPath $sourcePath)) {
        throw "Helper drift guard: source script not found: $sourcePath"
    }
    $sourceDefs = Get-FunctionDefinitions -Path $sourcePath
    $selfDefs = Get-FunctionDefinitions -Path $PSCommandPath
    # Fail closed on deletion or rename: the expected mirror set must exist in BOTH scripts.
    $expectedMirrored = @(
        'Assert-CaptureValid', 'Click-UiaCenter', 'Find-UiaElement', 'Find-UiaElementLike',
        'Get-BitmapStats', 'Get-FileSha256', 'Get-WindowRectObject', 'Invoke-StableCapture',
        'Invoke-UiaElement', 'Save-Capture', 'Set-WindowSize', 'Wait-UiaName', 'Wait-Until'
    )
    $missingFromSource = @($expectedMirrored | Where-Object { -not $sourceDefs.Contains($_) })
    $missingFromSelf = @($expectedMirrored | Where-Object { -not $selfDefs.Contains($_) })
    if ($missingFromSource.Count -gt 0 -or $missingFromSelf.Count -gt 0) {
        throw "Helper drift guard: expected mirrored functions missing (source: $($missingFromSource -join ', '); evidence script: $($missingFromSelf -join ', ')). Re-mirror the helper block instead of deleting or renaming it."
    }
    $sharedNames = @($sourceDefs.Keys | Where-Object { $selfDefs.Contains($_) } | Sort-Object)
    $mismatches = New-Object System.Collections.Generic.List[string]
    $entries = New-Object System.Collections.Generic.List[object]
    foreach ($name in $sharedNames) {
        $sourceHash = Get-NormalizedHash -Text $sourceDefs[$name]
        $selfHash = Get-NormalizedHash -Text $selfDefs[$name]
        $entries.Add([ordered]@{
            function   = $name
            sourceHash = $sourceHash
            selfHash   = $selfHash
            match      = ($sourceHash -eq $selfHash)
        })
        if ($sourceHash -ne $selfHash) { $mismatches.Add($name) }
    }
    if ($mismatches.Count -gt 0) {
        throw "Helper drift guard: mirrored helpers diverged from scripts/capture-readme-screenshots.ps1: $($mismatches -join ', '). Re-mirror the helper block instead of editing it."
    }
    return [ordered]@{
        source            = 'scripts/capture-readme-screenshots.ps1'
        expectedFunctions = $expectedMirrored
        sharedFunctions   = $sharedNames
        functions         = $entries
        verdict           = 'match'
    }
}

function Stop-WithBarrier {
    param([string]$Reason, $Details)
    $script:barrier = [ordered]@{ reason = $Reason; details = $Details }
    throw [System.InvalidOperationException]::new("CONTRAST BARRIER: $Reason")
}

function Save-Manifest {
    param($Manifest)
    $Manifest['generatedAt'] = [DateTime]::UtcNow.ToString('o')
    $Manifest | ConvertTo-Json -Depth 14 | Set-Content -LiteralPath $manifestOut -Encoding utf8
}

function Get-UiaRectFromElement {
    param([System.Windows.Automation.AutomationElement]$Element)
    $rect = $Element.Current.BoundingRectangle
    if ([double]::IsInfinity($rect.X) -or [double]::IsInfinity($rect.Y) -or $rect.Width -le 0 -or $rect.Height -le 0) {
        return [pscustomobject]@{ left = 0; top = 0; right = 0; bottom = 0; width = 0; height = 0 }
    }
    $left = [int][Math]::Round($rect.X)
    $top = [int][Math]::Round($rect.Y)
    $width = [int][Math]::Round($rect.Width)
    $height = [int][Math]::Round($rect.Height)
    return [pscustomobject]@{ left = $left; top = $top; right = $left + $width; bottom = $top + $height; width = $width; height = $height }
}

function Get-UiaElementInfo {
    param([System.Windows.Automation.AutomationElement]$Element)
    $current = $Element.Current
    return [pscustomobject]@{
        name             = [string]$current.Name
        automationId     = [string]$current.AutomationId
        controlType      = [string]$current.ControlType.ProgrammaticName
        hasKeyboardFocus = [bool]$current.HasKeyboardFocus
        isOffscreen      = [bool]$current.IsOffscreen
        rect             = (Get-UiaRectFromElement $Element)
    }
}

function Get-DescendantInfos {
    param([System.Windows.Automation.AutomationElement]$Root)
    $all = $Root.FindAll($scope::Descendants, $conditionTrue)
    $list = New-Object System.Collections.Generic.List[object]
    for ($i = 0; $i -lt $all.Count; $i++) {
        try { $list.Add((Get-UiaElementInfo $all.Item($i))) } catch { }
    }
    return $list
}

function Get-FocusedElementInfo {
    param([System.Windows.Automation.AutomationElement]$Root)
    $all = $Root.FindAll($scope::Descendants, $conditionTrue)
    for ($i = 0; $i -lt $all.Count; $i++) {
        $element = $all.Item($i)
        $focused = $false
        try { $focused = [bool]$element.Current.HasKeyboardFocus } catch { $focused = $false }
        if ($focused) { return (Get-UiaElementInfo $element) }
    }
    return $null
}

function Get-UiaRuntimeIdKey {
    param([System.Windows.Automation.AutomationElement]$Element)
    if ($null -eq $Element) { return $null }
    try {
        $runtimeId = @($Element.GetRuntimeId())
        if ($runtimeId.Count -eq 0) { return $null }
        return ($runtimeId -join '.')
    } catch {
        return $null
    }
}

function Get-UiaElementSnapshot {
    param([System.Windows.Automation.AutomationElement]$Element)
    $snapshot = [ordered]@{
        name                = $null
        automationId        = $null
        controlType         = $null
        className           = $null
        runtimeId           = $null
        rect                = $null
        isOffscreen         = $null
        isEnabled           = $null
        isKeyboardFocusable = $null
        hasKeyboardFocus    = $null
    }
    if ($null -eq $Element) { return $snapshot }
    $snapshot['runtimeId'] = Get-UiaRuntimeIdKey $Element
    try {
        $current = $Element.Current
        try { $snapshot['name'] = [string]$current.Name } catch { }
        try { $snapshot['automationId'] = [string]$current.AutomationId } catch { }
        try { $snapshot['controlType'] = [string]$current.ControlType.ProgrammaticName } catch { }
        try { $snapshot['className'] = [string]$current.ClassName } catch { }
        try { $snapshot['isOffscreen'] = [bool]$current.IsOffscreen } catch { }
        try { $snapshot['isEnabled'] = [bool]$current.IsEnabled } catch { }
        try { $snapshot['isKeyboardFocusable'] = [bool]$current.IsKeyboardFocusable } catch { }
        try { $snapshot['hasKeyboardFocus'] = [bool]$current.HasKeyboardFocus } catch { }
    } catch {
        # Current is unavailable: keep the recorded nulls instead of crashing the run.
    }
    try { $snapshot['rect'] = Get-UiaRectFromElement $Element } catch { }
    return $snapshot
}

function Get-FocusedElementSnapshot {
    param([System.Windows.Automation.AutomationElement]$Root)
    if ($null -eq $Root) { return $null }
    $all = $Root.FindAll($scope::Descendants, $conditionTrue)
    for ($i = 0; $i -lt $all.Count; $i++) {
        $element = $all.Item($i)
        $focused = $false
        try { $focused = [bool]$element.Current.HasKeyboardFocus } catch { $focused = $false }
        if ($focused) { return (Get-UiaElementSnapshot $element) }
    }
    return $null
}

function Get-UiaTargetWitness {
    param(
        [System.Windows.Automation.AutomationElement]$Root,
        [scriptblock]$IsTarget
    )
    $witness = [ordered]@{
        present             = $false
        name                = $null
        automationId        = $null
        controlType         = $null
        className           = $null
        runtimeId           = $null
        rect                = $null
        isOffscreen         = $null
        isEnabled           = $null
        isKeyboardFocusable = $null
        hasKeyboardFocus    = $null
    }
    if ($null -eq $Root -or $null -eq $IsTarget) { return $witness }
    $all = $Root.FindAll($scope::Descendants, $conditionTrue)
    for ($i = 0; $i -lt $all.Count; $i++) {
        $snapshot = Get-UiaElementSnapshot $all.Item($i)
        $matches = $false
        try { $matches = [bool](& $IsTarget $snapshot) } catch { $matches = $false }
        if ($matches) {
            $witness['present'] = $true
            foreach ($key in @('name', 'automationId', 'controlType', 'className', 'runtimeId', 'rect', 'isOffscreen', 'isEnabled', 'isKeyboardFocusable', 'hasKeyboardFocus')) {
                $witness[$key] = $snapshot[$key]
            }
            return $witness
        }
    }
    return $witness
}

function Get-WindowForeground {
    $foreground = [CarbonContrastNative]::GetForegroundWindow()
    return [IntPtr]$foreground
}

function Assert-ForegroundWindow {
    param([IntPtr]$Hwnd, [int]$Attempts = 5)
    for ($i = 0; $i -lt $Attempts; $i++) {
        if (-not [CarbonContrastNative]::IsWindowVisible($Hwnd)) {
            Stop-WithBarrier 'main window is not visible' @{ hwnd = $Hwnd.ToInt64() }
        }
        if ((Get-WindowForeground).Equals($Hwnd)) { return }
        [void][CarbonContrastNative]::SetForegroundWindow($Hwnd)
        Start-Sleep -Milliseconds 400
    }
    if (-not (Get-WindowForeground).Equals($Hwnd)) {
        Stop-WithBarrier 'main window could not be brought to the foreground' @{ attempts = $Attempts; hwnd = $Hwnd.ToInt64() }
    }
}

function Invoke-TabLoop {
    param(
        [System.Windows.Automation.AutomationElement]$Root,
        [scriptblock]$IsTarget,
        [string]$Label,
        [IntPtr]$Hwnd,
        [int]$Cap = 40
    )
    # CDESK-136 S4: capture the focus state BEFORE the first TAB and walk the whole
    # cycle. The barrier key is the UIA runtimeId (element identity), never the
    # name|automationId pair: two distinct controls may share a name, and one
    # control may change its name between stops.
    $initialFocus = Get-FocusedElementSnapshot -Root $Root
    $runtimeSeen = [ordered]@{}
    $trail = New-Object System.Collections.Generic.List[object]
    $repeatedKey = $null
    $repeatOfTab = $null
    $cycleClosed = $false
    $target = $null
    $targetInTrail = $false
    for ($i = 1; $i -le $Cap; $i++) {
        Assert-ForegroundWindow -Hwnd $Hwnd
        [System.Windows.Forms.SendKeys]::SendWait('{TAB}')
        Start-Sleep -Milliseconds 200
        $focused = Get-FocusedElementSnapshot -Root $Root
        if ($null -eq $focused) {
            $target = Get-UiaTargetWitness -Root $Root -IsTarget $IsTarget
            $focus = [ordered]@{
                label        = $Label
                cap          = $Cap
                initialFocus = $initialFocus
                tabTrail     = $trail.ToArray()
                repeatedKey  = $repeatedKey
                repeatOfTab  = $repeatOfTab
                cycleClosed  = $cycleClosed
                stopReason   = 'no-focus'
                targetSeen   = $targetInTrail
                target       = $target
            }
            Stop-WithBarrier "no element reported HasKeyboardFocus after TAB $i ($Label); stop: no focused element; target seen in trail: $targetInTrail" @{ tab = $i; trail = $trail; focus = $focus }
        }
        $repeatOfTab = $null
        $runtimeId = $focused['runtimeId']
        if ($null -ne $runtimeId) {
            if ($runtimeSeen.Contains($runtimeId)) {
                $repeatOfTab = $runtimeSeen[$runtimeId]
                $repeatedKey = $runtimeId
                $cycleClosed = $true
            } else {
                $runtimeSeen[$runtimeId] = $i
            }
        }
        $trail.Add([ordered]@{
            tab              = $i
            name             = $focused['name']
            automationId     = $focused['automationId']
            controlType      = $focused['controlType']
            className        = $focused['className']
            runtimeId        = $runtimeId
            rect             = $focused['rect']
            isOffscreen      = $focused['isOffscreen']
            isEnabled        = $focused['isEnabled']
            hasKeyboardFocus = $focused['hasKeyboardFocus']
            repeatOfTab      = $repeatOfTab
        })
        $isMatch = $false
        try { $isMatch = [bool](& $IsTarget $focused) } catch { $isMatch = $false }
        if ($isMatch) {
            $target = [ordered]@{ present = $true }
            foreach ($key in @('name', 'automationId', 'controlType', 'className', 'runtimeId', 'rect', 'isOffscreen', 'isEnabled', 'isKeyboardFocusable', 'hasKeyboardFocus')) {
                $target[$key] = $focused[$key]
            }
            return [pscustomobject]@{
                element = $focused
                tabs    = $i
                trail   = $trail
                focus   = [ordered]@{
                    label        = $Label
                    cap          = $Cap
                    initialFocus = $initialFocus
                    tabTrail     = $trail.ToArray()
                    repeatedKey  = $repeatedKey
                    repeatOfTab  = $repeatOfTab
                    cycleClosed  = $cycleClosed
                    stopReason   = 'target'
                    targetSeen   = $true
                    target       = $target
                }
            }
        }
        if ($cycleClosed) {
            $target = Get-UiaTargetWitness -Root $Root -IsTarget $IsTarget
            if ($null -ne $target['runtimeId']) {
                $targetInTrail = @($trail | Where-Object { $null -ne $_['runtimeId'] -and $_['runtimeId'] -eq $target['runtimeId'] }).Count -gt 0
            }
            $focus = [ordered]@{
                label        = $Label
                cap          = $Cap
                initialFocus = $initialFocus
                tabTrail     = $trail.ToArray()
                repeatedKey  = $repeatedKey
                repeatOfTab  = $repeatOfTab
                cycleClosed  = $true
                stopReason   = 'runtimeId-repeat'
                targetSeen   = $targetInTrail
                target       = $target
            }
            Stop-WithBarrier "focus cycle detected after TAB $i ($Label): runtimeId $repeatedKey repeated from TAB $repeatOfTab; stop: runtimeId repeat; target seen in trail: $targetInTrail" @{ tab = $i; trail = $trail; focus = $focus }
        }
    }
    $target = Get-UiaTargetWitness -Root $Root -IsTarget $IsTarget
    if ($null -ne $target['runtimeId']) {
        $targetInTrail = @($trail | Where-Object { $null -ne $_['runtimeId'] -and $_['runtimeId'] -eq $target['runtimeId'] }).Count -gt 0
    }
    $focus = [ordered]@{
        label        = $Label
        cap          = $Cap
        initialFocus = $initialFocus
        tabTrail     = $trail.ToArray()
        repeatedKey  = $repeatedKey
        repeatOfTab  = $repeatOfTab
        cycleClosed  = $cycleClosed
        stopReason   = 'tab-cap'
        targetSeen   = $targetInTrail
        target       = $target
    }
    Stop-WithBarrier "focus target not reached within $Cap TABs ($Label); stop: tab cap exhausted; target seen in trail: $targetInTrail; cycle closed: $cycleClosed" @{ trail = $trail; focus = $focus }
}

function Get-DwmFrameRect {
    param([IntPtr]$Hwnd)
    $rect = [CarbonContrastNative+RECT]::new()
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type][CarbonContrastNative+RECT])
    $hr = [CarbonContrastNative]::DwmGetWindowAttribute($Hwnd, [CarbonContrastNative]::DWMWA_EXTENDED_FRAME_BOUNDS, [ref]$rect, $size)
    if ($hr -eq 0) {
        return [pscustomobject]@{ source = 'dwm-extended-frame'; left = $rect.Left; top = $rect.Top; right = $rect.Right; bottom = $rect.Bottom; width = $rect.Right - $rect.Left; height = $rect.Bottom - $rect.Top }
    }
    [void][CarbonContrastNative]::GetWindowRect($Hwnd, [ref]$rect)
    return [pscustomobject]@{ source = 'getwindowrect'; left = $rect.Left; top = $rect.Top; right = $rect.Right; bottom = $rect.Bottom; width = $rect.Right - $rect.Left; height = $rect.Bottom - $rect.Top }
}

function Get-ClientRectObject {
    param([IntPtr]$Hwnd)
    $rect = [CarbonContrastNative+RECT]::new()
    [void][CarbonContrastNative]::GetClientRect($Hwnd, [ref]$rect)
    return [pscustomobject]@{ width = $rect.Right - $rect.Left; height = $rect.Bottom - $rect.Top }
}

function Get-ClientScreenRect {
    param([IntPtr]$Hwnd)
    $rect = [CarbonContrastNative+RECT]::new()
    [void][CarbonContrastNative]::GetClientRect($Hwnd, [ref]$rect)
    $origin = [CarbonContrastNative+POINT]::new()
    [void][CarbonContrastNative]::ClientToScreen($Hwnd, [ref]$origin)
    return [pscustomobject]@{
        left = $origin.X + $rect.Left; top = $origin.Y + $rect.Top
        right = $origin.X + $rect.Right; bottom = $origin.Y + $rect.Bottom
        width = $rect.Right - $rect.Left; height = $rect.Bottom - $rect.Top
    }
}

function Get-MonitorWorkArea {
    param([IntPtr]$Hwnd)
    $monitor = [CarbonContrastNative]::MonitorFromWindow($Hwnd, [CarbonContrastNative]::MONITOR_DEFAULTTONEAREST)
    $info = [CarbonContrastNative+MONITORINFO]::new()
    $info.cbSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][CarbonContrastNative+MONITORINFO])
    if ($monitor -eq [IntPtr]::Zero -or -not [CarbonContrastNative]::GetMonitorInfo($monitor, [ref]$info)) {
        return $null
    }
    return [ordered]@{
        left   = $info.rcWork.Left
        top    = $info.rcWork.Top
        right  = $info.rcWork.Right
        bottom = $info.rcWork.Bottom
        width  = $info.rcWork.Right - $info.rcWork.Left
        height = $info.rcWork.Bottom - $info.rcWork.Top
    }
}

# Evidence-specific (NOT mirrored): issues the declared 520x900 outer request once through
# the unchanged Set-WindowSize helper, records what the display actually allows, then sizes
# the window to the achievable client target so the probe gate can compare like with like.
function Resize-EvidenceWindow {
    param([IntPtr]$Hwnd, [int]$Width, [int]$Height, [int]$Floor = 600)

    $screen = [ordered]@{
        width  = [CarbonContrastNative]::GetSystemMetrics([CarbonContrastNative]::SM_CXSCREEN)
        height = [CarbonContrastNative]::GetSystemMetrics([CarbonContrastNative]::SM_CYSCREEN)
    }
    $maxTrack = [ordered]@{
        width  = [CarbonContrastNative]::GetSystemMetrics([CarbonContrastNative]::SM_CXMAXTRACK)
        height = [CarbonContrastNative]::GetSystemMetrics([CarbonContrastNative]::SM_CYMAXTRACK)
    }
    $workArea = Get-MonitorWorkArea -Hwnd $Hwnd
    if ($null -eq $workArea) { Stop-WithBarrier 'monitor work area is not available' @{ hwnd = [Int64]$Hwnd } }
    $dpi = [CarbonContrastNative]::GetDpiForWindow($Hwnd)
    $style = [CarbonContrastNative]::GetWindowLong($Hwnd, [CarbonContrastNative]::GWL_STYLE)
    $windowStyle = [ordered]@{
        raw         = $style
        thickFrame  = (($style -band [CarbonContrastNative]::WS_THICKFRAME) -ne 0)
        maximizeBox = (($style -band [CarbonContrastNative]::WS_MAXIMIZEBOX) -ne 0)
    }
    $isZoomed = [CarbonContrastNative]::IsZoomed($Hwnd)
    $isIconic = [CarbonContrastNative]::IsIconic($Hwnd)

    $attempts = New-Object System.Collections.Generic.List[object]
    $ladder = New-Object System.Collections.Generic.List[object]

    # One declared outer request, through the mirrored helper unchanged (clamp evidence).
    $outerBefore = Get-WindowRectObject $Hwnd
    Set-WindowSize $Hwnd $Width $Height
    $firstOuter = Get-WindowRectObject $Hwnd
    $firstClient = Get-ClientRectObject -Hwnd $Hwnd
    $firstDelta = [ordered]@{ width = $firstOuter.width - $outerBefore.width; height = $firstOuter.height - $outerBefore.height }
    $firstAttempt = [ordered]@{
        request            = [ordered]@{ width = $Width; height = $Height; space = 'outer-window' }
        setWindowPosReturn = [bool]($firstDelta.width -ne 0 -or $firstDelta.height -ne 0)
        outerDelta         = $firstDelta
        outerAfter         = $firstOuter
        clientAfter        = $firstClient
        source             = 'Set-WindowSize'
    }
    $attempts.Add($firstAttempt)

    $chromeWidth = $firstOuter.width - $firstClient.width
    $chromeHeight = $firstOuter.height - $firstClient.height

    $availableClientHeight = $workArea.height - $chromeHeight
    if ($availableClientHeight -lt $Floor) {
        Stop-WithBarrier "work area $($workArea.width)x$($workArea.height) minus chrome ${chromeHeight}px leaves $availableClientHeight px, below the $Floor px floor" @{
            workArea = $workArea; chrome = [ordered]@{ width = $chromeWidth; height = $chromeHeight }; floor = $Floor
        }
    }
    $expected = [ordered]@{ width = $Width; height = [Math]::Min($Height, $availableClientHeight); space = 'client' }

    # Height ladder pins the display ceiling in the same run; the 900 row reuses the
    # attempt above instead of repeating it.
    foreach ($ladderHeight in @(300, 500, 700)) {
        $ok = [CarbonContrastNative]::SetWindowPos($Hwnd, [IntPtr]::Zero, $workArea.left, $workArea.top, $Width, $ladderHeight, [CarbonContrastNative]::SWP_NOZORDER)
        Start-Sleep -Milliseconds 200
        $ladder.Add([ordered]@{
            requestOuter       = [ordered]@{ width = $Width; height = $ladderHeight }
            setWindowPosReturn = [bool]$ok
            outerAfter         = Get-WindowRectObject $Hwnd
            clientAfter        = Get-ClientRectObject -Hwnd $Hwnd
        })
    }
    $ladder.Add([ordered]@{
        requestOuter             = [ordered]@{ width = $Width; height = $Height }
        setWindowPosReturn       = $firstAttempt['setWindowPosReturn']
        outerAfter               = $firstOuter
        clientAfter              = $firstClient
        reusedFromInitialRequest = $true
    })

    # One direct adaptive resize: client target + measured chrome, at the work-area origin.
    $outerTarget = [ordered]@{ width = $expected.width + $chromeWidth; height = $expected.height + $chromeHeight }
    $adaptiveOk = [CarbonContrastNative]::SetWindowPos($Hwnd, [IntPtr]::Zero, $workArea.left, $workArea.top, $outerTarget.width, $outerTarget.height, [CarbonContrastNative]::SWP_NOZORDER)
    Start-Sleep -Milliseconds 500

    $outer = Get-WindowRectObject $Hwnd
    $client = Get-ClientRectObject -Hwnd $Hwnd
    $dwmFrame = Get-DwmFrameRect -Hwnd $Hwnd
    $nonClient = [ordered]@{ width = $outer.width - $client.width; height = $outer.height - $client.height }
    $dwmInset = [ordered]@{ width = $outer.width - $dwmFrame.width; height = $outer.height - $dwmFrame.height }
    $achieved = [ordered]@{ width = $client.width; height = $client.height; space = 'client' }

    $observedMaxOuterWidth = 0
    $observedMaxOuterHeight = 0
    foreach ($row in $attempts.ToArray() + $ladder.ToArray()) {
        $rowOuter = $row['outerAfter']
        if ($rowOuter.width -gt $observedMaxOuterWidth) { $observedMaxOuterWidth = $rowOuter.width }
        if ($rowOuter.height -gt $observedMaxOuterHeight) { $observedMaxOuterHeight = $rowOuter.height }
    }
    $clampWidth = [Math]::Max(0, $Width - $observedMaxOuterWidth)
    $clampHeight = [Math]::Max(0, $Height - $observedMaxOuterHeight)
    $clampReason = 'none'
    if ($clampWidth -gt 0 -or $clampHeight -gt 0) {
        $clampReason = 'unknown'
        if ($maxTrack.height -gt 0 -and [Math]::Abs($observedMaxOuterHeight - $maxTrack.height) -le 2) { $clampReason = 'display-max-track' }
    }
    $offscreen = [ordered]@{
        left   = ($outer.left -lt $workArea.left)
        top    = ($outer.top -lt $workArea.top)
        right  = ($outer.right -gt $workArea.right)
        bottom = ($outer.bottom -gt $workArea.bottom)
    }

    return [pscustomobject]@{
        requested                   = [ordered]@{ width = $Width; height = $Height; space = 'outer-window' }
        display                     = [ordered]@{ screen = $screen; workArea = $workArea; maxTrack = $maxTrack }
        dpi                         = $dpi
        dpiAwareness                = $dpiAwareness
        windowStyle                 = $windowStyle
        isZoomed                    = [bool]$isZoomed
        isIconic                    = [bool]$isIconic
        outer                       = $outer
        client                      = $client
        dwmFrame                    = $dwmFrame
        nonClient                   = $nonClient
        dwmInset                    = $dwmInset
        expected                    = $expected
        achieved                    = $achieved
        clamp                       = [ordered]@{ width = $clampWidth; height = $clampHeight; reason = $clampReason }
        offscreen                   = $offscreen
        attempts                    = $attempts.ToArray()
        ladder                      = $ladder.ToArray()
        chrome                      = [ordered]@{ width = $chromeWidth; height = $chromeHeight }
        outerTarget                 = $outerTarget
        adaptiveSetWindowPosReturn  = [bool]$adaptiveOk
    }
}

function Get-RootDelta {
    param($UiaRect, $FrameRect)
    return [ordered]@{
        left   = $UiaRect.left - $FrameRect.left
        top    = $UiaRect.top - $FrameRect.top
        right  = $UiaRect.right - $FrameRect.right
        bottom = $UiaRect.bottom - $FrameRect.bottom
    }
}

function Resolve-CaptureOffset {
    param($Delta, $ClientDelta)
    $maxEdge = [Math]::Max([Math]::Max([Math]::Abs($Delta.left), [Math]::Abs($Delta.top)), [Math]::Max([Math]::Abs($Delta.right), [Math]::Abs($Delta.bottom)))
    if ($maxEdge -le 2) {
        return [pscustomobject]@{ mode = 'direct'; offset = [ordered]@{ left = 0; top = 0 } }
    }
    # The UIA root can describe the client area instead of the DWM frame. The capture
    # origin is the frame, which already includes the caption/border, so a root that
    # matches the client screen rect needs no offset: the caption/border delta is a
    # diagnostic only and is never applied as an offset.
    if ($null -ne $ClientDelta) {
        $clientMaxEdge = [Math]::Max([Math]::Max([Math]::Abs($ClientDelta.left), [Math]::Abs($ClientDelta.top)), [Math]::Max([Math]::Abs($ClientDelta.right), [Math]::Abs($ClientDelta.bottom)))
        if ($clientMaxEdge -le 2) {
            return [pscustomobject]@{ mode = 'client-area'; offset = [ordered]@{ left = 0; top = 0 } }
        }
    }
    # A constant offset means the two rects describe the same window with a fixed
    # frame translation: all edges equal (pure translation) or left/right and
    # top/bottom mirror each other (invisible frame borders).
    $constant = (($Delta.left -eq $Delta.right) -and ($Delta.top -eq $Delta.bottom)) -or
                (($Delta.left -eq (-1 * $Delta.right)) -and ($Delta.top -eq (-1 * $Delta.bottom)))
    if ($constant) {
        return [pscustomobject]@{ mode = 'constant-offset'; offset = [ordered]@{ left = $Delta.left; top = $Delta.top } }
    }
    return [pscustomobject]@{ mode = 'barrier'; offset = [ordered]@{ left = 0; top = 0 } }
}

function Convert-UiaRectToBitmap {
    param($Rect, $Origin, $Offset)
    $x = $Rect.left - $Origin.left - $Offset.left
    $y = $Rect.top - $Origin.top - $Offset.top
    return [pscustomobject]@{ x = $x; y = $y; width = $Rect.width; height = $Rect.height; right = $x + $Rect.width - 1; bottom = $y + $Rect.height - 1 }
}

function Assert-RectInsideBitmap {
    param($Rect, [int]$BitmapWidth, [int]$BitmapHeight, [int]$Margin = 2)
    if ($Rect.width -le 0 -or $Rect.height -le 0) {
        throw "rect is empty: $($Rect | ConvertTo-Json -Compress)"
    }
    if ($Rect.x -lt $Margin -or $Rect.y -lt $Margin -or $Rect.right -gt ($BitmapWidth - 1 - $Margin) -or $Rect.bottom -gt ($BitmapHeight - 1 - $Margin)) {
        throw "rect is not fully inside the bitmap with a $Margin px margin: rect=$($Rect | ConvertTo-Json -Compress) bitmap=${BitmapWidth}x${BitmapHeight}"
    }
}

function Save-EvidenceCapture {
    param([IntPtr]$Hwnd, [string]$Path)
    $cap = [CarbonContrastNative]::CaptureWithOrigin($Hwnd)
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
    $fallback = $null
    if ($cap.FallbackWidth -gt 0) {
        $fallback = [ordered]@{ left = $cap.FallbackOriginLeft; top = $cap.FallbackOriginTop; width = $cap.FallbackWidth; height = $cap.FallbackHeight; source = 'getwindowrect' }
    }
    return [pscustomobject]@{
        width           = $cap.Width
        height          = $cap.Height
        origin          = [pscustomobject]@{ left = $cap.OriginLeft; top = $cap.OriginTop }
        windowOrigin    = [pscustomobject]@{ left = $cap.WindowOriginLeft; top = $cap.WindowOriginTop }
        originSource    = $cap.PixelSource
        originRectSource = $cap.RectSource
        fallbackOrigin  = $fallback
    }
}

function Invoke-EvidenceStableCapture {
    param([IntPtr]$Hwnd, [string]$Path, [string]$Label)
    $first = "$Path.first.png"
    $second = "$Path.second.png"
    foreach ($candidate in @($first, $second)) {
        if (Test-Path -LiteralPath $candidate) { Remove-Item -LiteralPath $candidate -Force }
    }
    $cap1 = Save-EvidenceCapture -Hwnd $Hwnd -Path $first
    Start-Sleep -Milliseconds 350
    $cap2 = Save-EvidenceCapture -Hwnd $Hwnd -Path $second
    $hash1 = Get-FileSha256 $first
    $hash2 = Get-FileSha256 $second
    try { $stats1 = Assert-CaptureValid $first $Label } catch { Stop-WithBarrier "capture invalid ($Label): $($_.Exception.Message)" @{} }
    try { [void](Assert-CaptureValid $second "$Label (second grab)") } catch { Stop-WithBarrier "capture invalid ($Label, second grab): $($_.Exception.Message)" @{} }
    if ($hash1 -ne $hash2) {
        Stop-WithBarrier "capture changed between two grabs 350 ms apart ($Label)" @{ first = $hash1; second = $hash2 }
    }
    if ($cap1.width -ne $cap2.width -or $cap1.height -ne $cap2.height) {
        Stop-WithBarrier "capture size changed between two grabs ($Label)" @{ first = "$($cap1.width)x$($cap1.height)"; second = "$($cap2.width)x$($cap2.height)" }
    }
    if ($cap1.origin.left -ne $cap2.origin.left -or $cap1.origin.top -ne $cap2.origin.top) {
        Stop-WithBarrier "capture origin changed between two grabs ($Label)" @{ first = $cap1.origin; second = $cap2.origin }
    }
    Move-Item -LiteralPath $first -Destination $Path -Force
    Remove-Item -LiteralPath $second -Force
    return [pscustomobject]@{
        path             = $Path
        sha256           = $hash1
        width            = $cap1.width
        height           = $cap1.height
        origin           = $cap1.origin
        windowOrigin     = $cap1.windowOrigin
        originSource     = $cap1.originSource
        originRectSource = $cap1.originRectSource
        fallbackOrigin   = $cap1.fallbackOrigin
        stats            = $stats1
    }
}

function Test-WindowRectEqual {
    param($A, $B)
    return (($A.left -eq $B.left) -and ($A.top -eq $B.top) -and ($A.right -eq $B.right) -and ($A.bottom -eq $B.bottom))
}

function Get-PixelBuffer {
    param([System.Drawing.Bitmap]$Bmp)
    $rect = [System.Drawing.Rectangle]::new(0, 0, $Bmp.Width, $Bmp.Height)
    $data = $Bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $stride = [Math]::Abs($data.Stride)
        $bytes = New-Object byte[] ($stride * $Bmp.Height)
        [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $bytes, 0, $bytes.Length)
    } finally {
        $Bmp.UnlockBits($data)
    }
    return [pscustomobject]@{ width = $Bmp.Width; height = $Bmp.Height; stride = $stride; bytes = $bytes }
}

function Get-PixelAt {
    param($Buffer, [int]$X, [int]$Y)
    if ($X -lt 0 -or $Y -lt 0 -or $X -ge $Buffer.width -or $Y -ge $Buffer.height) { return $null }
    $i = ($Y * $Buffer.stride) + ($X * 4)
    return [pscustomobject]@{ r = [int]$Buffer.bytes[$i + 2]; g = [int]$Buffer.bytes[$i + 1]; b = [int]$Buffer.bytes[$i] }
}

function Get-RectColors {
    param($Buffer, [int]$Left, [int]$Top, [int]$Right, [int]$Bottom)
    $colors = New-Object System.Collections.Generic.List[object]
    for ($y = $Top; $y -le $Bottom; $y++) {
        for ($x = $Left; $x -le $Right; $x++) {
            $color = Get-PixelAt $Buffer $x $y
            if ($null -ne $color) { $colors.Add($color) }
        }
    }
    return $colors
}

function Get-Luminance255 {
    param($Color)
    return (0.2126 * [double]$Color.r) + (0.7152 * [double]$Color.g) + (0.0722 * [double]$Color.b)
}

function ConvertTo-LinearChannel {
    param([int]$Channel)
    $s = $Channel / 255.0
    if ($s -le 0.04045) { return $s / 12.92 }
    return [Math]::Pow(($s + 0.055) / 1.055, 2.4)
}

function Get-RelativeLuminance {
    param($Color)
    return (0.2126 * (ConvertTo-LinearChannel ([int]$Color.r))) + (0.7152 * (ConvertTo-LinearChannel ([int]$Color.g))) + (0.0722 * (ConvertTo-LinearChannel ([int]$Color.b)))
}

function Get-ContrastRatio {
    param($ColorA, $ColorB)
    $la = Get-RelativeLuminance $ColorA
    $lb = Get-RelativeLuminance $ColorB
    $high = [Math]::Max($la, $lb)
    $low = [Math]::Min($la, $lb)
    return ($high + 0.05) / ($low + 0.05)
}

function Get-Median {
    param($Values)
    $array = @($Values | ForEach-Object { [double]$_ } | Sort-Object)
    $count = $array.Count
    if ($count -eq 0) { return 0.0 }
    if ($count % 2 -eq 1) { return [double]$array[[int](($count - 1) / 2)] }
    return ([double]$array[($count / 2) - 1] + [double]$array[$count / 2]) / 2.0
}

function Get-MedianColor {
    param($Colors)
    $list = @($Colors | ForEach-Object { $_ })
    if ($list.Count -eq 0) { return $null }
    return [pscustomobject]@{
        r = [int][Math]::Round((Get-Median @($list | ForEach-Object { $_.r })))
        g = [int][Math]::Round((Get-Median @($list | ForEach-Object { $_.g })))
        b = [int][Math]::Round((Get-Median @($list | ForEach-Object { $_.b })))
    }
}

function Get-ColorHex {
    param($Color)
    if ($null -eq $Color) { return $null }
    return ('#{0:x2}{1:x2}{2:x2}' -f [int]$Color.r, [int]$Color.g, [int]$Color.b)
}

function Get-Dispersion {
    param($Colors)
    $lumas = @($Colors | ForEach-Object { Get-Luminance255 $_ })
    $median = Get-Median $lumas
    $deviations = @($lumas | ForEach-Object { [Math]::Abs($_ - $median) })
    return (Get-Median $deviations)
}

function Get-BandColors {
    param($Buffer, [int]$Left, [int]$Top, [int]$Right, [int]$Bottom, $ChangedPixels)
    $colors = New-Object System.Collections.Generic.List[object]
    for ($y = $Top; $y -le $Bottom; $y++) {
        for ($x = $Left; $x -le $Right; $x++) {
            if ($null -ne $ChangedPixels) {
                if ($y -ge 0 -and $y -lt $Buffer.height -and $x -ge 0 -and $x -lt $Buffer.width) {
                    if ($ChangedPixels.Contains(($y * $Buffer.width) + $x)) { continue }
                }
            }
            $color = Get-PixelAt $Buffer $x $y
            if ($null -ne $color) { $colors.Add($color) }
        }
    }
    return ,$colors
}

function Get-BackdropBand {
    param(
        $Buffer,
        $Rect,
        [int]$Inner,
        [int]$Outer,
        $ChangedPixels
    )
    $sides = [ordered]@{}
    $sideRects = [ordered]@{
        left   = @(($Rect.x - $Outer), $Rect.y, ($Rect.x - $Inner), $Rect.bottom)
        right  = @(($Rect.right + $Inner), $Rect.y, ($Rect.right + $Outer), $Rect.bottom)
        top    = @($Rect.x, ($Rect.y - $Outer), $Rect.right, ($Rect.y - $Inner))
        bottom = @($Rect.x, ($Rect.bottom + $Inner), $Rect.right, ($Rect.bottom + $Outer))
    }
    foreach ($side in @('left', 'right', 'top', 'bottom')) {
        $range = $sideRects[$side]
        $colors = Get-BandColors -Buffer $Buffer -Left $range[0] -Top $range[1] -Right $range[2] -Bottom $range[3] -ChangedPixels $ChangedPixels
        if ($colors.Count -eq 0) {
            $sides[$side] = [ordered]@{ usable = $false; reason = 'no samples inside bitmap'; median = $null; dispersion = $null; samples = 0 }
            continue
        }
        $dispersion = Get-Dispersion $colors
        if ($dispersion -gt $Th['maxSideDispersion']) {
            $sides[$side] = [ordered]@{ usable = $false; reason = "dispersion $([Math]::Round($dispersion, 2)) above $($Th['maxSideDispersion'])"; median = (Get-ColorHex (Get-MedianColor $colors)); dispersion = [Math]::Round($dispersion, 2); samples = $colors.Count }
            continue
        }
        $sides[$side] = [ordered]@{ usable = $true; reason = $null; median = (Get-ColorHex (Get-MedianColor $colors)); dispersion = [Math]::Round($dispersion, 2); samples = $colors.Count }
    }
    $usable = @($sides.Keys | Where-Object { $sides[$_].usable })
    if ($usable.Count -lt 2) {
        return [pscustomobject]@{ usableSides = $usable; sides = $sides; median = $null; dispersion = $null }
    }
    $allColors = New-Object System.Collections.Generic.List[object]
    foreach ($side in $usable) {
        $hex = $sides[$side].median
        $allColors.Add([pscustomobject]@{ r = [Convert]::ToInt32($hex.Substring(1, 2), 16); g = [Convert]::ToInt32($hex.Substring(3, 2), 16); b = [Convert]::ToInt32($hex.Substring(5, 2), 16) })
    }
    return [pscustomobject]@{
        usableSides = $usable
        sides       = $sides
        median      = (Get-MedianColor $allColors)
        dispersion  = [Math]::Round((Get-Median @($allColors | ForEach-Object { Get-Luminance255 $_ })), 2)
    }
}

function Measure-FocusDiff {
    param($BufferU, $BufferF, $Rect)
    $width = $BufferF.width
    $height = $BufferF.height
    $threshold = [int]$Th['focusDiffChannelDelta']
    $outside = [int]$Th['ringOutsidePx']
    $inside = [int]$Th['ringInsidePx']
    $changed = [System.Collections.Generic.HashSet[int]]::new()
    $changedList = New-Object System.Collections.Generic.List[int]
    $changedOutsideBand = 0
    $leftOccupancy = New-Object bool[] ($height)
    $rightOccupancy = New-Object bool[] ($height)
    $topOccupancy = New-Object bool[] ($width)
    $bottomOccupancy = New-Object bool[] ($width)
    for ($y = 0; $y -lt $height; $y++) {
        $rowOffset = $y * $BufferF.stride
        for ($x = 0; $x -lt $width; $x++) {
            $index = $rowOffset + ($x * 4)
            $db = [Math]::Abs([int]$BufferF.bytes[$index] - [int]$BufferU.bytes[$index])
            $dg = [Math]::Abs([int]$BufferF.bytes[$index + 1] - [int]$BufferU.bytes[$index + 1])
            $dr = [Math]::Abs([int]$BufferF.bytes[$index + 2] - [int]$BufferU.bytes[$index + 2])
            $delta = $dr
            if ($dg -gt $delta) { $delta = $dg }
            if ($db -gt $delta) { $delta = $db }
            if ($delta -le $threshold) { continue }
            $key = ($y * $width) + $x
            [void]$changed.Add($key)
            $changedList.Add($key)
            $inExpanded = ($x -ge ($Rect.x - $outside)) -and ($x -le ($Rect.right + $outside)) -and ($y -ge ($Rect.y - $outside)) -and ($y -le ($Rect.bottom + $outside))
            $inInset = ($x -gt ($Rect.x + $inside)) -and ($x -lt ($Rect.right - $inside)) -and ($y -gt ($Rect.y + $inside)) -and ($y -lt ($Rect.bottom - $inside))
            if (-not ($inExpanded -and -not $inInset)) { $changedOutsideBand++ }
            if ($x -ge ($Rect.x - $outside) -and $x -le ($Rect.x + $inside)) { $leftOccupancy[$y] = $true }
            if ($x -ge ($Rect.right - $inside) -and $x -le ($Rect.right + $outside)) { $rightOccupancy[$y] = $true }
            if ($y -ge ($Rect.y - $outside) -and $y -le ($Rect.y + $inside)) { $topOccupancy[$x] = $true }
            if ($y -ge ($Rect.bottom - $inside) -and $y -le ($Rect.bottom + $outside)) { $bottomOccupancy[$x] = $true }
        }
    }
    $leftCount = @($leftOccupancy | Where-Object { $_ }).Count
    $rightCount = @($rightOccupancy | Where-Object { $_ }).Count
    $topCount = @($topOccupancy | Where-Object { $_ }).Count
    $bottomCount = @($bottomOccupancy | Where-Object { $_ }).Count
    # Perimeter coverage is the fraction of the control's own side extent the ring
    # occupies: left/right normalize by the control height, top/bottom by the
    # control width, clamped to 1. The full bitmap dimensions are never the
    # denominator - occupancy can only light inside the band around the control,
    # so a complete ring on a 462x40 picker read as 43/713 = 0.0603 per vertical
    # side and failed minPerimeterCoverage against a genuinely closed ring
    # (CDESK-135). A confined diff cannot exceed the side extent: any changed
    # pixel outside the band already fails the contamination guard.
    $verticalSideSpan = if ($Rect.height -gt 0) { [double]$Rect.height } else { 0 }
    $horizontalSideSpan = if ($Rect.width -gt 0) { [double]$Rect.width } else { 0 }
    $sideCoverage = [ordered]@{
        left   = if ($verticalSideSpan -gt 0) { [Math]::Round([Math]::Min(1.0, $leftCount / $verticalSideSpan), 4) } else { 0 }
        right  = if ($verticalSideSpan -gt 0) { [Math]::Round([Math]::Min(1.0, $rightCount / $verticalSideSpan), 4) } else { 0 }
        top    = if ($horizontalSideSpan -gt 0) { [Math]::Round([Math]::Min(1.0, $topCount / $horizontalSideSpan), 4) } else { 0 }
        bottom = if ($horizontalSideSpan -gt 0) { [Math]::Round([Math]::Min(1.0, $bottomCount / $horizontalSideSpan), 4) } else { 0 }
    }
    $perimeterCoverage = [Math]::Round(($sideCoverage.left + $sideCoverage.right + $sideCoverage.top + $sideCoverage.bottom) / 4.0, 4)
    $allSidesPresent = ($leftCount -gt 0) -and ($rightCount -gt 0) -and ($topCount -gt 0) -and ($bottomCount -gt 0)

    $parent = @{}
    foreach ($key in $changedList) { $parent[$key] = $key }
    foreach ($key in $changedList) {
        $x = $key % $width
        if ($x -gt 0 -and $changed.Contains($key - 1)) {
            $a = $key
            while ($parent[$a] -ne $a) { $parent[$a] = $parent[$parent[$a]]; $a = $parent[$a] }
            $b = $key - 1
            while ($parent[$b] -ne $b) { $parent[$b] = $parent[$parent[$b]]; $b = $parent[$b] }
            if ($a -ne $b) { $parent[$b] = $a }
        }
        if ($changed.Contains($key - $width)) {
            $a = $key
            while ($parent[$a] -ne $a) { $parent[$a] = $parent[$parent[$a]]; $a = $parent[$a] }
            $b = $key - $width
            while ($parent[$b] -ne $b) { $parent[$b] = $parent[$parent[$b]]; $b = $parent[$b] }
            if ($a -ne $b) { $parent[$b] = $a }
        }
    }
    $componentCounts = @{}
    $componentBounds = @{}
    $componentOffBand = @{}
    foreach ($key in $changedList) {
        $root = $key
        while ($parent[$root] -ne $root) { $root = $parent[$root] }
        $x = $key % $width
        $y = [int](($key - $x) / $width)
        if ($componentCounts.ContainsKey($root)) {
            $componentCounts[$root] = $componentCounts[$root] + 1
        } else {
            $componentCounts[$root] = 1
            $componentBounds[$root] = [ordered]@{ left = $x; top = $y; right = $x; bottom = $y }
        }
        $bounds = $componentBounds[$root]
        if ($x -lt $bounds['left']) { $bounds['left'] = $x }
        if ($x -gt $bounds['right']) { $bounds['right'] = $x }
        if ($y -lt $bounds['top']) { $bounds['top'] = $y }
        if ($y -gt $bounds['bottom']) { $bounds['bottom'] = $y }
        $inExpanded = ($x -ge ($Rect.x - $outside)) -and ($x -le ($Rect.right + $outside)) -and ($y -ge ($Rect.y - $outside)) -and ($y -le ($Rect.bottom + $outside))
        $inInset = ($x -gt ($Rect.x + $inside)) -and ($x -lt ($Rect.right - $inside)) -and ($y -gt ($Rect.y + $inside)) -and ($y -lt ($Rect.bottom - $inside))
        if (-not ($inExpanded -and -not $inInset)) {
            if ($componentOffBand.ContainsKey($root)) { $componentOffBand[$root] = $componentOffBand[$root] + 1 } else { $componentOffBand[$root] = 1 }
        }
    }
    $components = New-Object System.Collections.Generic.List[object]
    foreach ($root in @($componentCounts.Keys)) {
        $bounds = $componentBounds[$root]
        $offBand = 0
        if ($componentOffBand.ContainsKey($root)) { $offBand = $componentOffBand[$root] }
        $components.Add([pscustomobject]@{
            pixels        = $componentCounts[$root]
            offBandPixels = $offBand
            left          = $bounds['left']
            top           = $bounds['top']
            right         = $bounds['right']
            bottom        = $bounds['bottom']
            width         = ($bounds['right'] - $bounds['left'] + 1)
            height        = ($bounds['bottom'] - $bounds['top'] + 1)
        })
    }
    $componentsSorted = @($components | Sort-Object -Property { ($_.offBandPixels * 1000000) + $_.pixels } -Descending)
    $contaminating = @($componentsSorted | Where-Object { $_.offBandPixels -gt 0 })
    $largest = 0
    foreach ($count in $componentCounts.Values) { if ($count -gt $largest) { $largest = $count } }
    $largestShare = 0.0
    if ($changedList.Count -gt 0) { $largestShare = [Math]::Round($largest / [double]$changedList.Count, 4) }

    $ringColors = New-Object System.Collections.Generic.List[object]
    foreach ($key in $changedList) {
        $x = $key % $width
        $y = [int](($key - $x) / $width)
        $ringColors.Add((Get-PixelAt $BufferF $x $y))
    }
    $ringColor = Get-MedianColor $ringColors

    $confined = ($changedOutsideBand -eq 0) -and ($changedList.Count -gt 0)
    $passes = ($changedList.Count -ge $Th['minChangedPixels']) -and $confined -and $allSidesPresent -and
              ($perimeterCoverage -ge $Th['minPerimeterCoverage']) -and ($largestShare -ge $Th['minLargestComponentShare'])
    return [pscustomobject]@{
        changedPixels        = $changedList.Count
        changedOutsideBand   = $changedOutsideBand
        perimeterCoverage    = $perimeterCoverage
        sideCoverage         = $sideCoverage
        allSidesPresent      = $allSidesPresent
        largestComponentShare = $largestShare
        confinedToBand       = $confined
        passes               = $passes
        changedSet           = $changed
        ringColor            = $ringColor
        band                 = [ordered]@{ inside = $inside; outside = $outside }
        components           = @($componentsSorted | Select-Object -First 12)
        contaminatingComponents = @($contaminating | Select-Object -First 12)
        contaminatingComponentCount = $contaminating.Count
    }
}

function Get-MaxChannelDelta {
    param($ColorA, $ColorB)
    if ($null -eq $ColorA -or $null -eq $ColorB) { return $null }
    $dr = [Math]::Abs([int]$ColorA.r - [int]$ColorB.r)
    $dg = [Math]::Abs([int]$ColorA.g - [int]$ColorB.g)
    $db = [Math]::Abs([int]$ColorA.b - [int]$ColorB.b)
    return [double]([Math]::Max($dr, [Math]::Max($dg, $db)))
}

# Diagnostic only. Samples the median colour at signed offsets from the converted
# target rect on all four sides, in the unfocused (U) and focused (F) frames.
# Offset 0 is the outermost pixel inside the rect, +1 the first pixel outside and
# -1 one pixel further in, on every side (the right/bottom edges use the same
# inclusive convention, so the four sides are directly comparable).
#   static : a narrow-band candidate in U - the sample differs from the fill and
#            from the U sample two pixels further outward by more than 1.2:1.
#            This is the only honest border-stroke candidate; a smooth backdrop
#            gradient does not qualify.
#   focus  : the F sample differs from the U sample, i.e. paint that appears only
#            with focus - the ring and its anti-aliasing, not the border.
# No verdict, threshold, band or ratio uses these values.
function Get-PaintedEdgeProfile {
    param($BufferU, $BufferF, $Rect, $Fill, $Backdrop, [int]$Reach = 6)
    $offsets = New-Object System.Collections.Generic.List[int]
    for ($d = -$Reach; $d -le $Reach; $d++) { $offsets.Add($d) }
    $sides = [ordered]@{}
    foreach ($side in @('left', 'right', 'top', 'bottom')) {
        $uProfile = [ordered]@{}
        $fProfile = [ordered]@{}
        $uColors = @{}
        $fColors = @{}
        $static = New-Object System.Collections.Generic.List[object]
        $focus = New-Object System.Collections.Generic.List[object]
        $length = 0
        if ($side -eq 'left' -or $side -eq 'right') { $length = ([int]$Rect.bottom - [int]$Rect.y) + 1 }
        else { $length = ([int]$Rect.right - [int]$Rect.x) + 1 }
        $margin = $Reach + 2
        $span = $length - (2 * $margin)
        $step = 1
        if ($span -gt 32) { $step = [int][Math]::Floor($span / 32) }
        foreach ($d in $offsets) {
            $us = New-Object System.Collections.Generic.List[object]
            $fs = New-Object System.Collections.Generic.List[object]
            if ($side -eq 'left' -or $side -eq 'right') {
                for ($y = ([int]$Rect.y + $margin); $y -le ([int]$Rect.bottom - $margin); $y += $step) {
                    if ($side -eq 'left') { $x = [int]$Rect.x - $d } else { $x = [int]$Rect.right + $d }
                    $cu = Get-PixelAt $BufferU $x $y
                    $cf = Get-PixelAt $BufferF $x $y
                    if ($null -ne $cu) { $us.Add($cu) }
                    if ($null -ne $cf) { $fs.Add($cf) }
                }
            } else {
                for ($x = ([int]$Rect.x + $margin); $x -le ([int]$Rect.right - $margin); $x += $step) {
                    if ($side -eq 'top') { $y = [int]$Rect.y - $d } else { $y = [int]$Rect.bottom + $d }
                    $cu = Get-PixelAt $BufferU $x $y
                    $cf = Get-PixelAt $BufferF $x $y
                    if ($null -ne $cu) { $us.Add($cu) }
                    if ($null -ne $cf) { $fs.Add($cf) }
                }
            }
            $uColor = Get-MedianColor $us
            $fColor = Get-MedianColor $fs
            $uHex = Get-ColorHex $uColor
            $fHex = Get-ColorHex $fColor
            $uProfile["$d"] = $uHex
            $fProfile["$d"] = $fHex
            $uColors["$d"] = $uColor
            $fColors["$d"] = $fColor
        }
        foreach ($d in $offsets) {
            $uColor = $uColors["$d"]
            $uHex = $uProfile["$d"]
            $fHex = $fProfile["$d"]
            if ($null -ne $uColor -and $null -ne $Fill) {
                $contrastFill = [Math]::Round((Get-ContrastRatio $uColor $Fill), 4)
                $outwardColor = $uColors["$($d + 2)"]
                if ($null -ne $outwardColor) {
                    $contrastOutward = [Math]::Round((Get-ContrastRatio $uColor $outwardColor), 4)
                    if ($contrastFill -gt 1.2 -and $contrastOutward -gt 1.2) {
                        $static.Add([ordered]@{ offset = $d; color = $uHex; contrastFill = $contrastFill; contrastOutward = $contrastOutward })
                    }
                }
            }
            if ($uHex -ne $fHex) {
                $fColor = $fColors["$d"]
                $contrastFillF = $null
                $contrastBackdropF = $null
                if ($null -ne $Fill) { $contrastFillF = [Math]::Round((Get-ContrastRatio $fColor $Fill), 4) }
                if ($null -ne $Backdrop) { $contrastBackdropF = [Math]::Round((Get-ContrastRatio $fColor $Backdrop), 4) }
                $focus.Add([ordered]@{ offset = $d; color = $fHex; contrastFill = $contrastFillF; contrastBackdrop = $contrastBackdropF })
            }
        }
        $sides[$side] = [ordered]@{ u = $uProfile; f = $fProfile; static = $static.ToArray(); focus = $focus.ToArray() }
    }
    return [ordered]@{
        note    = 'diagnostic only; no verdict, threshold, band or ratio uses these values'
        offsets = $offsets.ToArray()
        sides   = $sides
    }
}

# Compares the median colour just inside each edge of a converted rect with the median
# just outside it. A correctly converted rect has a painted control on the inside and
# its surrounding surface on the outside on all four sides; a mis-translated rect has
# the same colour on both sides of the offset edges. Pure pixel maths, so it is testable
# without a launcher, UIA provider or desktop session.
function Measure-EdgeAlignment {
    param(
        $Buffer,
        $Rect,
        [int]$InsideThickness = 2,
        [int]$OutsideGap = 3,
        [int]$OutsideThickness = 3,
        [double]$MinSeparation = 8.0
    )
    $x1 = [int]$Rect.x
    $y1 = [int]$Rect.y
    $x2 = [int]$Rect.right
    $y2 = [int]$Rect.bottom
    $padX = [Math]::Max(3, [int](($x2 - $x1 + 1) / 4))
    $padY = [Math]::Max(3, [int](($y2 - $y1 + 1) / 4))
    $specs = [ordered]@{
        left   = @{
            Inside  = @(($x1 + 1), ($y1 + $padY), ($x1 + $InsideThickness), ($y2 - $padY))
            Outside = @(($x1 - $OutsideGap - $OutsideThickness + 1), ($y1 + $padY), ($x1 - $OutsideGap), ($y2 - $padY))
        }
        right  = @{
            Inside  = @(($x2 - $InsideThickness + 1), ($y1 + $padY), $x2, ($y2 - $padY))
            Outside = @(($x2 + $OutsideGap), ($y1 + $padY), ($x2 + $OutsideGap + $OutsideThickness - 1), ($y2 - $padY))
        }
        top    = @{
            Inside  = @(($x1 + $padX), ($y1 + 1), ($x2 - $padX), ($y1 + $InsideThickness))
            Outside = @(($x1 + $padX), ($y1 - $OutsideGap - $OutsideThickness + 1), ($x2 - $padX), ($y1 - $OutsideGap))
        }
        bottom = @{
            Inside  = @(($x1 + $padX), ($y2 - $InsideThickness + 1), ($x2 - $padX), $y2)
            Outside = @(($x1 + $padX), ($y2 + $OutsideGap), ($x2 - $padX), ($y2 + $OutsideGap + $OutsideThickness - 1))
        }
    }
    $sides = [ordered]@{}
    $alignedSides = New-Object System.Collections.Generic.List[string]
    foreach ($side in @('left', 'right', 'top', 'bottom')) {
        $spec = $specs[$side]
        $insideSamples = Get-RectColors $Buffer $spec.Inside[0] $spec.Inside[1] $spec.Inside[2] $spec.Inside[3]
        $outsideSamples = Get-RectColors $Buffer $spec.Outside[0] $spec.Outside[1] $spec.Outside[2] $spec.Outside[3]
        # An empty sample list comes back as $null from Get-RectColors; Get-MedianColor
        # only tolerates an empty list, so a strip with no in-bounds pixels stays null.
        $inside = $null
        $outside = $null
        if ($null -ne $insideSamples) { $inside = Get-MedianColor $insideSamples }
        if ($null -ne $outsideSamples) { $outside = Get-MedianColor $outsideSamples }
        $separation = Get-MaxChannelDelta $inside $outside
        $aligned = ($null -ne $separation) -and ($separation -ge $MinSeparation)
        if ($aligned) { $alignedSides.Add($side) }
        $sides[$side] = [ordered]@{
            inside     = Get-ColorHex $inside
            outside    = Get-ColorHex $outside
            separation = if ($null -eq $separation) { $null } else { [Math]::Round([double]$separation, 2) }
            aligned    = [bool]$aligned
        }
    }
    return [pscustomobject]@{
        sides        = $sides
        alignedSides = $alignedSides.ToArray()
        alignedCount = $alignedSides.Count
        allAligned   = ($alignedSides.Count -eq 4)
    }
}

# Builds the candidate (origin, offset) mappings once. Origins are de-duplicated: the
# same pixel origin may be described by more than one rect, and a duplicate must not
# look like a tie. The painted-control calibration chooses among them; no origin is
# assumed correct.
function Get-CaptureMappings {
    param($FrameRect, $WindowRect, $ClientScreenRect, $Offset)
    $origins = New-Object System.Collections.Generic.List[object]
    $byOrigin = @{}
    foreach ($entry in @(
        @{ name = 'window-rect'; rect = $WindowRect },
        @{ name = 'dwm-frame'; rect = $FrameRect },
        @{ name = 'client-screen'; rect = $ClientScreenRect },
        @{ name = 'screen-zero'; rect = [pscustomobject]@{ left = 0; top = 0 } }
    )) {
        $rect = $entry.rect
        if ($null -eq $rect) { continue }
        $key = '{0},{1}' -f [int]$rect.left, [int]$rect.top
        if ($byOrigin.ContainsKey($key)) {
            $byOrigin[$key].aliases = @($byOrigin[$key].aliases) + @($entry.name)
            continue
        }
        $record = @{
            name    = $entry.name
            origin  = [pscustomobject]@{ left = [int]$rect.left; top = [int]$rect.top }
            aliases = @()
        }
        $byOrigin[$key] = $record
        $origins.Add($record)
    }
    $offsets = New-Object System.Collections.Generic.List[object]
    $offsets.Add([pscustomobject]@{ name = 'none'; offset = [pscustomobject]@{ left = 0; top = 0 } })
    if ($null -ne $Offset -and (([int]$Offset.left -ne 0) -or ([int]$Offset.top -ne 0))) {
        $offsets.Add([pscustomobject]@{ name = 'root-resolution'; offset = [pscustomobject]@{ left = [int]$Offset.left; top = [int]$Offset.top } })
    }
    $mappings = New-Object System.Collections.Generic.List[object]
    foreach ($originEntry in $origins) {
        foreach ($offsetEntry in $offsets) {
            $mappings.Add([pscustomobject]@{
                name       = ('{0}+{1}' -f $originEntry.name, $offsetEntry.name)
                originName = $originEntry.name
                origin     = $originEntry.origin
                offsetName = $offsetEntry.name
                offset     = $offsetEntry.offset
                aliases    = @($originEntry.aliases)
            })
        }
    }
    return $mappings.ToArray()
}

# A mapping is accepted only when it is the unique candidate that aligns all four
# painted edges of the control. Anything else is a barrier, never a guess.
function Resolve-BitmapCalibration {
    param($Buffer, $Rect, $Mappings, [double]$MinSeparation = 8.0)
    $results = New-Object System.Collections.Generic.List[object]
    foreach ($mapping in @($Mappings)) {
        $converted = Convert-UiaRectToBitmap -Rect $Rect -Origin $mapping.origin -Offset $mapping.offset
        $alignment = Measure-EdgeAlignment -Buffer $Buffer -Rect $converted -MinSeparation $MinSeparation
        $sides = [ordered]@{}
        foreach ($side in @('left', 'right', 'top', 'bottom')) { $sides[$side] = $alignment.sides[$side] }
        $results.Add([pscustomobject]@{
            name         = $mapping.name
            originName   = $mapping.originName
            origin       = $mapping.origin
            offsetName   = $mapping.offsetName
            offset       = $mapping.offset
            aliases      = @($mapping.aliases)
            rectBitmap   = [ordered]@{ x = $converted.x; y = $converted.y; width = $converted.width; height = $converted.height; right = $converted.right; bottom = $converted.bottom }
            alignedSides = $alignment.alignedSides
            alignedCount = $alignment.alignedCount
            allAligned   = $alignment.allAligned
            sides        = $sides
        })
    }
    $sorted = @($results | Sort-Object -Property { $_.alignedCount } -Descending)
    $best = $null
    if ($sorted.Count -gt 0) { $best = $sorted[0] }
    $chosen = $null
    $tied = @()
    if ($null -ne $best -and $best.allAligned) {
        $tied = @($sorted | Where-Object { $_.allAligned })
        if ($tied.Count -eq 1) { $chosen = $best }
    }
    return [pscustomobject]@{
        chosen        = $chosen
        unique        = ($null -ne $chosen)
        ambiguous     = ($null -ne $best -and $best.allAligned -and $tied.Count -gt 1)
        best          = $best
        tiedCount     = $tied.Count
        minSeparation = $MinSeparation
        candidates    = $results.ToArray()
    }
}

# Attributes each contaminating focus-diff component to the UIA controls whose bitmap
# rects it overlaps (with a margin). Pure, so a synthetic component/control set can test it.
function Get-ContaminationCulprits {
    param($Components, $Controls, [int]$Margin = 10)
    $culprits = New-Object System.Collections.Generic.List[object]
    foreach ($component in @($Components)) {
        if ($null -eq $component) { continue }
        $matches = New-Object System.Collections.Generic.List[object]
        foreach ($control in @($Controls)) {
            if ($null -eq $control -or $null -eq $control.rect) { continue }
            $r = $control.rect
            $intersects = (($r.right + $Margin) -ge $component.left) -and (($r.x - $Margin) -le $component.right) -and
                          (($r.bottom + $Margin) -ge $component.top) -and (($r.y - $Margin) -le $component.bottom)
            if ($intersects) {
                $matches.Add([ordered]@{
                    name        = [string]$control.name
                    controlType = [string]$control.controlType
                    rect        = [ordered]@{ x = $r.x; y = $r.y; width = $r.width; height = $r.height }
                })
            }
        }
        $culprits.Add([ordered]@{
            component = [ordered]@{
                pixels = $component.pixels; offBandPixels = $component.offBandPixels
                left = $component.left; top = $component.top; right = $component.right; bottom = $component.bottom
                width = $component.width; height = $component.height
            }
            controls  = $matches.ToArray()
        })
    }
    return $culprits.ToArray()
}

# A neutral control for the unfocused frame is a container (Group/Pane), never an
# interactive control and never the picker target. Containers do not paint a focus
# ring; if one does, the focus-diff contamination check fails closed.
function Test-NeutralFocus {
    param($Focused)
    if ($null -eq $Focused) { return $false }
    $type = [string]$Focused['controlType']
    $name = [string]$Focused['name']
    if ($name -like 'Choose an instance*') { return $false }
    return (($type -like '*Group*') -or ($type -like '*Pane*'))
}

function Get-TextCluster {
    param($Buffer, $TextRect, $Fill)
    $pixels = New-Object System.Collections.Generic.List[object]
    for ($y = $TextRect.top; $y -le $TextRect.bottom; $y++) {
        for ($x = $TextRect.left; $x -le $TextRect.right; $x++) {
            $color = Get-PixelAt $Buffer $x $y
            if ($null -eq $color) { continue }
            $pixels.Add([pscustomobject]@{ x = $x; y = $y; color = $color; lum = (Get-RelativeLuminance $color) })
        }
    }
    if ($pixels.Count -eq 0) {
        return [pscustomobject]@{ color = $null; cluster = $null; percentilePair = $null; meanLuminance = $null; distanceFromFill = $null; rejections = @(); reason = 'no pixels in text sub-rect' }
    }
    $fillLum = Get-RelativeLuminance $Fill
    $lumas = @($pixels | ForEach-Object { $_.lum } | Sort-Object)
    $rejections = New-Object System.Collections.Generic.List[object]
    $validClusters = New-Object System.Collections.Generic.List[object]
    foreach ($pair in @(@(5, 95), @(2, 98), @(10, 90))) {
        $lowIndex = [int][Math]::Floor(($pair[0] / 100.0) * ($lumas.Count - 1))
        $highIndex = [int][Math]::Ceiling(($pair[1] / 100.0) * ($lumas.Count - 1))
        $lowValue = [double]$lumas[$lowIndex]
        $highValue = [double]$lumas[$highIndex]
        foreach ($kind in @('dark', 'light')) {
            if ($kind -eq 'dark') {
                $cluster = @($pixels | Where-Object { $_.lum -le $lowValue })
            } else {
                $cluster = @($pixels | Where-Object { $_.lum -ge $highValue })
            }
            if ($cluster.Count -eq 0) { continue }
            $touchesBorder = $false
            foreach ($pixel in $cluster) {
                if ($pixel.x -eq $TextRect.left -or $pixel.x -eq $TextRect.right -or $pixel.y -eq $TextRect.top -or $pixel.y -eq $TextRect.bottom) { $touchesBorder = $true; break }
            }
            $meanLum = ($cluster | ForEach-Object { $_.lum } | Measure-Object -Average).Average
            if ($touchesBorder) {
                $rejections.Add([ordered]@{ percentilePair = "$($pair[0])/$($pair[1])"; cluster = $kind; reason = 'cluster touches the text sub-rect border'; meanLuminance = [Math]::Round($meanLum, 5); pixels = $cluster.Count })
                continue
            }
            $distance = [Math]::Abs($meanLum - $fillLum)
            $validClusters.Add([pscustomobject]@{ kind = $kind; cluster = $cluster; meanLum = $meanLum; distance = $distance; pair = "$($pair[0])/$($pair[1])" })
        }
        if ($validClusters.Count -gt 0) {
            $chosen = $validClusters | Sort-Object -Property distance -Descending | Select-Object -First 1
            $color = Get-MedianColor @($chosen.cluster | ForEach-Object { $_.color })
            return [pscustomobject]@{
                color      = $color
                cluster    = $chosen.kind
                percentilePair = $chosen.pair
                meanLuminance = [Math]::Round($chosen.meanLum, 5)
                distanceFromFill = [Math]::Round($chosen.distance, 5)
                rejections = $rejections
                reason     = $null
            }
        }
    }
    return [pscustomobject]@{ color = $null; cluster = $null; percentilePair = $null; meanLuminance = $null; distanceFromFill = $null; rejections = $rejections; reason = 'every candidate cluster touched the text sub-rect border' }
}

function Measure-Target {
    param($Buffer, $Rect, $ChangedPixels)
    $fillColors = New-Object System.Collections.Generic.List[object]
    for ($y = ($Rect.y + 3); $y -le ($Rect.bottom - 3); $y++) {
        for ($x = ($Rect.x + 3); $x -le ($Rect.right - 3); $x++) {
            $color = Get-PixelAt $Buffer $x $y
            if ($null -ne $color) { $fillColors.Add($color) }
        }
    }
    $fill = Get-MedianColor $fillColors

    $textRect = [pscustomobject]@{
        left = $Rect.x + [int]$Th['textInsetLeft']
        top = $Rect.y + [int]$Th['textInsetY']
        right = $Rect.right - [int]$Th['textInsetRight']
        bottom = $Rect.bottom - [int]$Th['textInsetY']
        width = 0
        height = 0
    }
    $textRect.width = $textRect.right - $textRect.left + 1
    $textRect.height = $textRect.bottom - $textRect.top + 1
    $textCluster = $null
    if ($textRect.width -gt 2 -and $textRect.height -gt 2) {
        $textCluster = Get-TextCluster -Buffer $Buffer -TextRect $textRect -Fill $fill
    }

    $boundaryColors = New-Object System.Collections.Generic.List[object]
    for ($x = $Rect.x; $x -le $Rect.right; $x++) {
        foreach ($y in @($Rect.y, $Rect.bottom)) {
            $color = Get-PixelAt $Buffer $x $y
            if ($null -ne $color) { $boundaryColors.Add($color) }
        }
    }
    for ($y = ($Rect.y + 1); $y -le ($Rect.bottom - 1); $y++) {
        foreach ($x in @($Rect.x, $Rect.right)) {
            $color = Get-PixelAt $Buffer $x $y
            if ($null -ne $color) { $boundaryColors.Add($color) }
        }
    }
    $boundary = Get-MedianColor $boundaryColors

    $boundaryBackdrop = Get-BackdropBand -Buffer $Buffer -Rect $Rect -Inner ([int]$Th['boundaryBackdropInner']) -Outer ([int]$Th['boundaryBackdropOuter']) -ChangedPixels $ChangedPixels
    $ringBackdrop = Get-BackdropBand -Buffer $Buffer -Rect $Rect -Inner ([int]$Th['ringBackdropInner']) -Outer ([int]$Th['ringBackdropOuter']) -ChangedPixels $ChangedPixels

    $contrasts = New-Object System.Collections.Generic.List[double]
    $fillLum = Get-RelativeLuminance $fill
    for ($y = $Rect.y; $y -le $Rect.bottom; $y++) {
        for ($x = $Rect.x; $x -le $Rect.right; $x++) {
            $color = Get-PixelAt $Buffer $x $y
            if ($null -eq $color) { continue }
            if ([Math]::Abs((Get-RelativeLuminance $color) - $fillLum) -le 0.01) { continue }
            $contrasts.Add((Get-ContrastRatio $color $fill))
        }
    }
    $contrastsSorted = @($contrasts | Sort-Object)
    $worst = $null
    $worstP5 = $null
    if ($contrastsSorted.Count -gt 0) {
        $worst = [Math]::Round([double]$contrastsSorted[0], 4)
        $p5Index = [int][Math]::Floor(0.05 * ($contrastsSorted.Count - 1))
        $worstP5 = [Math]::Round([double]$contrastsSorted[$p5Index], 4)
    }

    $textOnFill = $null
    if ($null -ne $textCluster -and $null -ne $textCluster.color) {
        $textOnFill = [Math]::Round((Get-ContrastRatio $textCluster.color $fill), 4)
    }
    $boundaryOnBackdrop = $null
    if ($null -ne $boundaryBackdrop.median -and $null -ne $boundary) {
        $boundaryOnBackdrop = [Math]::Round((Get-ContrastRatio $boundary $boundaryBackdrop.median), 4)
    }

    return [pscustomobject]@{
        fill              = $fill
        boundary          = $boundary
        text              = if ($null -ne $textCluster) { $textCluster.color } else { $null }
        textCluster       = if ($null -ne $textCluster) { [ordered]@{ cluster = $textCluster.cluster; percentilePair = $textCluster.percentilePair; meanLuminance = $textCluster.meanLuminance; distanceFromFill = $textCluster.distanceFromFill; rejections = @($textCluster.rejections | ForEach-Object { $_ }); reason = $textCluster.reason } } else { [ordered]@{ reason = 'text sub-rect too small' } }
        textRect          = [ordered]@{ left = $textRect.left; top = $textRect.top; right = $textRect.right; bottom = $textRect.bottom; width = $textRect.width; height = $textRect.height }
        backdrop          = if ($null -ne $ringBackdrop.median) { $ringBackdrop.median } else { $null }
        backdropDetail    = [ordered]@{ boundary = $boundaryBackdrop; ring = $ringBackdrop }
        ratios            = [ordered]@{
            textOnFill          = $textOnFill
            worstInRect         = $worst
            worstInRectP5       = $worstP5
            boundaryOnBackdrop  = $boundaryOnBackdrop
        }
    }
}

function Get-KnownControlCandidates {
    param([System.Windows.Automation.AutomationElement]$Root)
    $infos = @(Get-DescendantInfos $Root)
    $candidates = New-Object System.Collections.Generic.List[object]
    foreach ($info in $infos) {
        if (($info.automationId -like 'home-shelf-*') -or ($info.name -like 'home-shelf-*')) {
            $candidates.Add([pscustomobject]@{ info = $info; kind = 'shelf'; translucent = $false })
        }
    }
    foreach ($info in $infos) {
        if ($info.controlType -like '*Text*' -and -not [string]::IsNullOrWhiteSpace($info.name) -and $info.rect.width -ge 8 -and $info.rect.height -ge 8) {
            $candidates.Add([pscustomobject]@{ info = $info; kind = 'text'; translucent = $false })
        }
    }
    foreach ($info in $infos) {
        if ($info.name -like 'Choose an instance*') {
            $candidates.Add([pscustomobject]@{ info = $info; kind = 'home-pick'; translucent = $true })
        }
    }
    return $candidates
}

function Test-KnownControl {
    param($Candidate, $Buffer, $Origin, $Offset)
    $rect = Convert-UiaRectToBitmap -Rect $Candidate.info.rect -Origin $Origin -Offset $Offset
    $result = [ordered]@{
        kind        = $Candidate.kind
        name        = $Candidate.info.name
        automationId = $Candidate.info.automationId
        translucent = $Candidate.translucent
        rectBitmap  = [ordered]@{ x = $rect.x; y = $rect.y; width = $rect.width; height = $rect.height }
        inside      = $null
        backdrop    = $null
        outside     = $null
        dispersion  = $null
        separation  = $null
        outsideCloserToBackdrop = $null
        verdict     = 'fail'
        reason      = $null
    }
    if ($rect.width -lt 4 -or $rect.height -lt 4) {
        $result.reason = 'control rect is too small'
        return $result
    }
    $insetX = [Math]::Max(1, [int]($rect.width / 4))
    $insetY = [Math]::Max(1, [int]($rect.height / 4))
    $insideColors = Get-RectColors $Buffer ($rect.x + $insetX) ($rect.y + $insetY) ($rect.right - $insetX) ($rect.bottom - $insetY)
    $inside = Get-MedianColor $insideColors
    if ($null -eq $inside) {
        $result.reason = 'no inside samples inside the bitmap'
        return $result
    }
    $backdropColors = New-Object System.Collections.Generic.List[object]
    for ($y = ($rect.y - 12); $y -le ($rect.bottom + 12); $y++) {
        for ($x = ($rect.x - 12); $x -le ($rect.right + 12); $x++) {
            $insideRect = ($x -ge $rect.x) -and ($x -le $rect.right) -and ($y -ge $rect.y) -and ($y -le $rect.bottom)
            $nearBand = ($x -ge ($rect.x - 12)) -and ($x -le ($rect.right + 12)) -and ($y -ge ($rect.y - 12)) -and ($y -le ($rect.bottom + 12))
            if ($insideRect -or -not $nearBand) { continue }
            $color = Get-PixelAt $Buffer $x $y
            if ($null -ne $color) { $backdropColors.Add($color) }
        }
    }
    $backdrop = Get-MedianColor $backdropColors
    if ($null -eq $backdrop) {
        $result.reason = 'no backdrop samples inside the bitmap'
        return $result
    }
    $dispersion = Get-Dispersion $backdropColors
    $separation = [Math]::Abs((Get-Luminance255 $inside) - (Get-Luminance255 $backdrop))
    $outsideColor = Get-PixelAt $Buffer ($rect.x - 2) ($rect.y + [int]($rect.height / 2))
    $outsideCloser = $null
    if ($null -ne $outsideColor) {
        $distanceBackdrop = [Math]::Sqrt([Math]::Pow($outsideColor.r - $backdrop.r, 2) + [Math]::Pow($outsideColor.g - $backdrop.g, 2) + [Math]::Pow($outsideColor.b - $backdrop.b, 2))
        $distanceFill = [Math]::Sqrt([Math]::Pow($outsideColor.r - $inside.r, 2) + [Math]::Pow($outsideColor.g - $inside.g, 2) + [Math]::Pow($outsideColor.b - $inside.b, 2))
        $outsideCloser = ($distanceBackdrop -lt $distanceFill)
    }
    $result.inside = Get-ColorHex $inside
    $result.backdrop = Get-ColorHex $backdrop
    $result.outside = Get-ColorHex $outsideColor
    $result.dispersion = [Math]::Round($dispersion, 2)
    $result.separation = [Math]::Round($separation, 2)
    $result.outsideCloserToBackdrop = $outsideCloser
    if ($separation -gt $dispersion -and $outsideCloser -eq $true) {
        $result.verdict = 'pass'
    } elseif ($Candidate.translucent) {
        $result.verdict = 'weak'
        $result.reason = 'translucent control did not separate inside/outside distributions by more than the local backdrop dispersion'
    } else {
        $result.verdict = 'fail'
        $result.reason = 'opaque control did not separate inside/outside distributions by more than the local backdrop dispersion'
    }
    return $result
}

function Get-TopLevelWindows {
    param([int]$ProcessId, [IntPtr]$MainHwnd)
    $desktop = [System.Windows.Automation.AutomationElement]::RootElement
    $children = $desktop.FindAll($scope::Children, $conditionTrue)
    $result = New-Object System.Collections.Generic.List[object]
    for ($i = 0; $i -lt $children.Count; $i++) {
        $element = $children.Item($i)
        try { $current = $element.Current } catch { continue }
        if ($current.ProcessId -ne $ProcessId) { continue }
        if ([string]::IsNullOrWhiteSpace($current.Name)) { continue }
        $hwndValue = [IntPtr]$current.NativeWindowHandle
        if ($hwndValue.Equals($MainHwnd)) { continue }
        if (-not [CarbonContrastNative]::IsWindowVisible($hwndValue)) { continue }
        $rect = Get-UiaRectFromElement $element
        if ($rect.width -le 0 -or $rect.height -le 0) { continue }
        $result.Add([pscustomobject]@{ element = $element; name = $current.Name; hwnd = $hwndValue; rect = $rect })
    }
    return $result
}

function Get-SceneryWindowInventory {
    param([int]$ProcessId, [IntPtr]$MainHwnd)
    $windows = New-Object System.Collections.Generic.List[object]
    $nativeRows = @([CarbonCaptureNative]::ListProcessWindows([uint32]$ProcessId))
    $ownerLabels = @{}
    foreach ($nativeRow in $nativeRows) {
        $ownerLabels[[long]$nativeRow.Hwnd] = [ordered]@{
            title     = [string]$nativeRow.Title
            className = [string]$nativeRow.ClassName
        }
    }
    foreach ($native in $nativeRows) {
        $hwnd = [IntPtr]$native.Hwnd
        $ownerHwnd = $null
        $ownerTitle = $null
        $ownerClassName = $null
        if ($native.Owner -ne 0) {
            $ownerHwnd = [long]$native.Owner
            if ($ownerLabels.ContainsKey($ownerHwnd)) {
                $ownerTitle = $ownerLabels[$ownerHwnd].title
                $ownerClassName = $ownerLabels[$ownerHwnd].className
            }
        }
        $uiaInfo = $null
        $uiaEnabled = $null
        try {
            $element = $uia::FromHandle($hwnd)
            if ($null -ne $element) {
                $current = $element.Current
                $uiaEnabled = [bool]$current.IsEnabled
                $uiaInfo = [ordered]@{
                    name         = [string]$current.Name
                    automationId = [string]$current.AutomationId
                    className    = [string]$current.ClassName
                    controlType  = [string]$current.ControlType.ProgrammaticName
                    isOffscreen  = [bool]$current.IsOffscreen
                    rect         = (Get-UiaRectFromElement $element)
                }
            }
        } catch {
            $uiaInfo = $null
            $uiaEnabled = $null
        }
        $uiaFields = $null
        if ([string]$native.Title -ieq 'Home scenery') {
            $uiaFields = [ordered]@{
                controlType  = $null
                automationId = $null
                name         = $null
                enabled      = $null
            }
            if ($null -ne $uiaInfo) {
                $uiaFields.controlType = $uiaInfo.controlType
                $uiaFields.automationId = $uiaInfo.automationId
                $uiaFields.name = $uiaInfo.name
                $uiaFields.enabled = $uiaEnabled
            }
        }
        $windows.Add([ordered]@{
            hwnd           = ('0x{0:X}' -f $native.Hwnd)
            hwndValue      = [long]$native.Hwnd
            title          = [string]$native.Title
            className      = [string]$native.ClassName
            owner          = ('0x{0:X}' -f $native.Owner)
            ownerHwnd      = $ownerHwnd
            ownerTitle     = $ownerTitle
            ownerClassName = $ownerClassName
            visible        = [bool]$native.Visible
            isMain         = $hwnd.Equals($MainHwnd)
            rect           = [ordered]@{
                left   = [int]$native.Rect.Left
                top    = [int]$native.Rect.Top
                right  = [int]$native.Rect.Right
                bottom = [int]$native.Rect.Bottom
                width  = [Math]::Max(0, $native.Rect.Right - $native.Rect.Left)
                height = [Math]::Max(0, $native.Rect.Bottom - $native.Rect.Top)
            }
            uia           = $uiaInfo
            uiaFields     = $uiaFields
        })
    }
    $processExited = $false
    $processExitCode = $null
    $proc = $null
    try {
        $proc = [System.Diagnostics.Process]::GetProcessById($ProcessId)
        $processExited = [bool]$proc.HasExited
        if ($processExited) { $processExitCode = $proc.ExitCode }
    } catch {
        $processExited = $true
    } finally {
        if ($null -ne $proc) { $proc.Dispose() }
    }
    return [ordered]@{
        windows           = $windows.ToArray()
        count             = $windows.Count
        mainWindowEnabled = [bool][CarbonCaptureNative]::IsWindowEnabled($MainHwnd)
        processExited     = $processExited
        processExitCode   = $processExitCode
    }
}

function Wait-SceneryPopup {
    param([System.Diagnostics.Process]$Process, [IntPtr]$MainHwnd, [int]$TimeoutSeconds = 30)
    $start = [DateTime]::UtcNow
    $deadline = $start.AddSeconds($TimeoutSeconds)
    $samples = New-Object System.Collections.Generic.List[object]
    $seen = [ordered]@{}
    $maxCount = 0
    $firstSeenMs = $null
    $lastFingerprint = $null
    $pollCount = 0
    $lastInventory = $null
    $outcome = 'timeout'
    $processExited = $false
    $processExitCode = $null
    while ($true) {
        $inventory = Get-SceneryWindowInventory -ProcessId $Process.Id -MainHwnd $MainHwnd
        $lastInventory = $inventory
        $pollCount++
        try {
            $processExited = [bool]$Process.HasExited
            if ($processExited) { try { $processExitCode = $Process.ExitCode } catch { } }
        } catch { $processExited = $true }
        $elapsedMs = [int](([DateTime]::UtcNow - $start).TotalMilliseconds)
        $extra = @($inventory.windows | Where-Object { -not $_.isMain })
        if ($extra.Count -gt $maxCount) { $maxCount = $extra.Count }
        $titles = @($extra | ForEach-Object { $_.title })
        $classes = @($extra | ForEach-Object { $_.className })
        $hwnds = @($extra | ForEach-Object { $_.hwnd })
        $visibleFlags = @($extra | ForEach-Object { $_.visible })
        foreach ($window in $extra) {
            if (-not $seen.Contains($window.hwnd)) {
                $seen[$window.hwnd] = [ordered]@{
                    hwnd           = $window.hwnd
                    hwndValue      = $window.hwndValue
                    title          = $window.title
                    className      = $window.className
                    visible        = $window.visible
                    rect           = $window.rect
                    ownerHwnd      = $window.ownerHwnd
                    ownerTitle     = $window.ownerTitle
                    ownerClassName = $window.ownerClassName
                    uiaFields      = $window.uiaFields
                    firstSeenMs    = $elapsedMs
                    lastSeenMs     = $elapsedMs
                }
            } else {
                $entry = $seen[$window.hwnd]
                $entry.lastSeenMs = $elapsedMs
                if ($window.visible) { $entry.visible = $true }
                if ($window.title) { $entry.title = $window.title }
                if ($null -ne $window.rect) { $entry.rect = $window.rect }
                if ($null -ne $window.ownerHwnd) {
                    $entry.ownerHwnd = $window.ownerHwnd
                    $entry.ownerTitle = $window.ownerTitle
                    $entry.ownerClassName = $window.ownerClassName
                }
                if ($null -ne $window.uiaFields) { $entry.uiaFields = $window.uiaFields }
            }
        }
        $popupSeen = @($extra | Where-Object { $_.title -ieq 'Home scenery' }).Count -gt 0
        if ($popupSeen -and $null -eq $firstSeenMs) { $firstSeenMs = $elapsedMs }
        $fingerprint = ('{0}|{1}|{2}|{3}|{4}|{5}|{6}' -f $extra.Count, ($titles -join '~'), ($classes -join '~'), ($hwnds -join '~'), ($visibleFlags -join '~'), [bool]$inventory.mainWindowEnabled, [bool]$processExited)
        if ($fingerprint -ne $lastFingerprint) {
            $samples.Add([ordered]@{
                atMs              = $elapsedMs
                count             = $extra.Count
                titles            = $titles
                classes           = $classes
                hwnds             = $hwnds
                visible           = $visibleFlags
                mainWindowEnabled = [bool]$inventory.mainWindowEnabled
                exited            = [bool]$processExited
            })
            $lastFingerprint = $fingerprint
        }
        if ($processExited) { $outcome = 'exited'; break }
        if ($popupSeen) { $outcome = 'found'; break }
        if ([DateTime]::UtcNow -ge $deadline) { $outcome = 'timeout'; break }
        Start-Sleep -Milliseconds 250
    }
    $mainEnabled = $null
    if ($null -ne $lastInventory) { $mainEnabled = [bool]$lastInventory.mainWindowEnabled }
    return [ordered]@{
        outcome           = $outcome
        firstSeenMs       = $firstSeenMs
        maxCount          = $maxCount
        distinctWindows   = @($seen.Values)
        samples           = $samples.ToArray()
        sampleCount       = $pollCount
        mainWindowEnabled = $mainEnabled
        processExited     = [bool]$processExited
        processExitCode   = $processExitCode
    }
}

function Get-CoverCroppedBitmap {
    param([System.Drawing.Bitmap]$Source, [int]$Width, [int]$Height)
    $scale = [Math]::Max($Width / [double]$Source.Width, $Height / [double]$Source.Height)
    $sourceWidth = [int][Math]::Ceiling($Width / $scale)
    $sourceHeight = [int][Math]::Ceiling($Height / $scale)
    if ($sourceWidth -gt $Source.Width) { $sourceWidth = $Source.Width }
    if ($sourceHeight -gt $Source.Height) { $sourceHeight = $Source.Height }
    $sourceX = [int](($Source.Width - $sourceWidth) / 2)
    $sourceY = [int](($Source.Height - $sourceHeight) / 2)
    $destination = New-Object System.Drawing.Bitmap($Width, $Height)
    $graphics = [System.Drawing.Graphics]::FromImage($destination)
    try {
        $graphics.DrawImage($Source, [System.Drawing.Rectangle]::new(0, 0, $Width, $Height), [System.Drawing.Rectangle]::new($sourceX, $sourceY, $sourceWidth, $sourceHeight), [System.Drawing.GraphicsUnit]::Pixel)
    } finally {
        $graphics.Dispose()
    }
    return $destination
}

function Add-HueSample {
    param($Histogram, $Color)
    $r = [double]$Color.r
    $g = [double]$Color.g
    $b = [double]$Color.b
    $max = [Math]::Max($r, [Math]::Max($g, $b))
    $min = [Math]::Min($r, [Math]::Min($g, $b))
    $delta = $max - $min
    if ($max -le 0 -or ($delta / $max) -lt 0.15) {
        $Histogram[36] = $Histogram[36] + 1
        return
    }
    $hue = 0.0
    if ($max -eq $r) {
        $hue = 60.0 * ((($g - $b) / $delta) % 6.0)
    } elseif ($max -eq $g) {
        $hue = 60.0 * ((($b - $r) / $delta) + 2.0)
    } else {
        $hue = 60.0 * ((($r - $g) / $delta) + 4.0)
    }
    if ($hue -lt 0) { $hue += 360.0 }
    $bin = [int][Math]::Floor($hue / 10.0) % 36
    $Histogram[$bin] = $Histogram[$bin] + 1
}

function Get-NormalizedHistogram {
    param($Histogram)
    $total = 0
    foreach ($value in $Histogram) { $total += $value }
    $normalized = New-Object double[] ($Histogram.Length)
    if ($total -le 0) { return $normalized }
    for ($i = 0; $i -lt $Histogram.Length; $i++) { $normalized[$i] = $Histogram[$i] / [double]$total }
    return $normalized
}

function Measure-SceneIdentity {
    param($Buffer, $ControlInfos, $Origin, $Offset, [string]$PosterPath, [string]$SceneId)
    $result = [ordered]@{
        id          = $SceneId
        poster      = $PosterPath
        fps         = 10
        tiles       = [ordered]@{}
        fallback    = [ordered]@{}
        posterMatch = [ordered]@{}
        verdict     = 'unproven'
    }
    $containerTypes = @('ControlType.Window', 'ControlType.Pane', 'ControlType.Group', 'ControlType.Custom')
    $exclusionRects = New-Object System.Collections.Generic.List[object]
    $excludedElements = New-Object System.Collections.Generic.List[object]
    foreach ($info in $ControlInfos) {
        if ($containerTypes -contains $info.controlType) {
            if ($excludedElements.Count -lt 32) {
                $excludedElements.Add([ordered]@{ name = $info.name; automationId = $info.automationId; controlType = $info.controlType; reason = 'container or window root is not a control' })
            }
            continue
        }
        if ($info.rect.width -le 0 -or $info.rect.height -le 0) { continue }
        $rect = Convert-UiaRectToBitmap -Rect $info.rect -Origin $Origin -Offset $Offset
        $exclusionRects.Add([pscustomobject]@{ name = $info.name; automationId = $info.automationId; controlType = $info.controlType; rect = $rect })
    }
    $result.tiles['exclusionSet'] = [ordered]@{
        controls = $exclusionRects.Count
        excludedFromSet = @($excludedElements | ForEach-Object { $_ })
        elements = @($exclusionRects | Select-Object -First 48 | ForEach-Object { [ordered]@{ name = $_.name; automationId = $_.automationId; controlType = $_.controlType; rect = $_.rect } })
        truncated = ($exclusionRects.Count -gt 48)
    }
    $tileSize = [int]$Th['tileSize']
    $margin = [int]$Th['tileMarginFromControl']
    $step = [int]$Th['tileGridStep']
    $candidates = New-Object System.Collections.Generic.List[object]
    $rejected = New-Object System.Collections.Generic.List[object]
    $rejectionCounts = [ordered]@{ controlProximity = 0; gradientRank = 0 }
    for ($y = 8; $y -le ($Buffer.height - 8 - $tileSize); $y += $step) {
        for ($x = 8; $x -le ($Buffer.width - 8 - $tileSize); $x += $step) {
            $blocked = $null
            foreach ($control in $exclusionRects) {
                $expandedLeft = $control.rect.x - $margin
                $expandedTop = $control.rect.y - $margin
                $expandedRight = $control.rect.right + $margin
                $expandedBottom = $control.rect.bottom + $margin
                $intersects = -not (($x + $tileSize - 1) -lt $expandedLeft -or $x -gt $expandedRight -or ($y + $tileSize - 1) -lt $expandedTop -or $y -gt $expandedBottom)
                if ($intersects) { $blocked = $control; break }
            }
            if ($null -ne $blocked) {
                $rejectionCounts['controlProximity'] = $rejectionCounts['controlProximity'] + 1
                if ($rejected.Count -lt 16) {
                    $rejected.Add([ordered]@{ rect = [ordered]@{ x = $x; y = $y; size = $tileSize }; reason = "within ${margin}px of control '$($blocked.name)' ($($blocked.automationId))" })
                }
                continue
            }
            $gradientSum = 0.0
            $gradientCount = 0
            for ($yy = $y; $yy -lt ($y + $tileSize - 4); $yy += 4) {
                for ($xx = $x; $xx -lt ($x + $tileSize - 4); $xx += 4) {
                    $here = Get-PixelAt $Buffer $xx $yy
                    $right = Get-PixelAt $Buffer ($xx + 4) $yy
                    $down = Get-PixelAt $Buffer $xx ($yy + 4)
                    if ($null -ne $here -and $null -ne $right) { $gradientSum += [Math]::Abs((Get-Luminance255 $here) - (Get-Luminance255 $right)); $gradientCount++ }
                    if ($null -ne $here -and $null -ne $down) { $gradientSum += [Math]::Abs((Get-Luminance255 $here) - (Get-Luminance255 $down)); $gradientCount++ }
                }
            }
            $gradient = 0.0
            if ($gradientCount -gt 0) { $gradient = $gradientSum / $gradientCount }
            $candidates.Add([pscustomobject]@{ x = $x; y = $y; gradient = [Math]::Round($gradient, 4) })
        }
    }
    $sorted = @($candidates | Sort-Object -Property gradient)
    $selected = New-Object System.Collections.Generic.List[object]
    foreach ($candidate in $sorted) {
        if ($selected.Count -ge $Th['minTiles']) { break }
        $overlaps = $false
        foreach ($chosen in $selected) {
            $intersects = -not (($candidate.x + $tileSize - 1) -lt $chosen.x -or $candidate.x -gt ($chosen.x + $tileSize - 1) -or ($candidate.y + $tileSize - 1) -lt $chosen.y -or $candidate.y -gt ($chosen.y + $tileSize - 1))
            if ($intersects) { $overlaps = $true; break }
        }
        if ($overlaps) {
            $rejectionCounts['gradientRank'] = $rejectionCounts['gradientRank'] + 1
            if ($rejected.Count -lt 16) {
                $rejected.Add([ordered]@{ rect = [ordered]@{ x = $candidate.x; y = $candidate.y; size = $tileSize }; reason = 'overlaps an already selected tile' })
            }
            continue
        }
        $selected.Add($candidate)
    }
    foreach ($candidate in $sorted) {
        if ($selected.Contains($candidate)) { continue }
        $rejectionCounts['gradientRank'] = $rejectionCounts['gradientRank'] + 1
    }
    $result.tiles['selected'] = @($selected | ForEach-Object { [ordered]@{ x = $_.x; y = $_.y; size = $tileSize; gradient = $_.gradient } })
    $result.tiles['candidatesExamined'] = $candidates.Count + $rejectionCounts['controlProximity']
    $result.tiles['rejectedCounts'] = $rejectionCounts
    $result.tiles['rejectedSamples'] = @($rejected | ForEach-Object { $_ })
    if ($selected.Count -lt $Th['minTiles']) {
        $result.tiles['verdict'] = 'insufficient'
        $result.fallback['reason'] = "only $($selected.Count) pure-backdrop tiles qualified, need $($Th['minTiles'])"
        $result.posterMatch['reason'] = $result.fallback['reason']
        return $result
    }
    $result.tiles['verdict'] = 'selected'

    # Fallback rejection: compare each tile cell against 0x252525.
    $fallbackDelta = [int]$Th['sceneFallbackDelta']
    $cells = 0
    $fallbackCells = 0
    $uniqueColors = [System.Collections.Generic.HashSet[int]]::new()
    $tileLumaSum = 0.0
    foreach ($tile in $selected) {
        for ($yy = $tile.y; $yy -lt ($tile.y + $tileSize); $yy++) {
            for ($xx = $tile.x; $xx -lt ($tile.x + $tileSize); $xx++) {
                $color = Get-PixelAt $Buffer $xx $yy
                if ($null -eq $color) { continue }
                $cells++
                [void]$uniqueColors.Add((($color.r -shl 16) -bor ($color.g -shl 8) -bor $color.b))
                $tileLumaSum += Get-Luminance255 $color
                if ([Math]::Abs($color.r - 0x25) -le $fallbackDelta -and [Math]::Abs($color.g - 0x25) -le $fallbackDelta -and [Math]::Abs($color.b - 0x25) -le $fallbackDelta) {
                    $fallbackCells++
                }
            }
        }
    }
    $fallbackFraction = 0.0
    if ($cells -gt 0) { $fallbackFraction = [Math]::Round($fallbackCells / [double]$cells, 4) }
    $uniqueCount = $uniqueColors.Count
    $capturedMeanLuma = 0.0
    if ($cells -gt 0) { $capturedMeanLuma = $tileLumaSum / $cells }
    $fallbackPass = ($fallbackFraction -lt $Th['sceneFallbackMaxFraction']) -and ($uniqueCount -ge $Th['sceneMinUniqueColors'])
    $result.fallback['cellCount'] = $cells
    $result.fallback['fallbackCellFraction'] = $fallbackFraction
    $result.fallback['uniqueColors'] = $uniqueCount
    $result.fallback['meanLuminance'] = [Math]::Round($capturedMeanLuma, 2)
    $result.fallback['verdict'] = if ($fallbackPass) { 'rejected-fallback' } else { 'looks-like-fallback' }

    # Poster match: cover-crop the poster to the bitmap aspect and compare hue
    # histograms plus mean luminance. Heuristic, thresholds declared above.
    if (-not (Test-Path -LiteralPath $PosterPath)) {
        $result.posterMatch['reason'] = "poster not found: $PosterPath"
        return $result
    }
    $poster = [System.Drawing.Bitmap]::FromFile($PosterPath)
    $cropped = $null
    try {
        $cropped = Get-CoverCroppedBitmap -Source $poster -Width $Buffer.width -Height $Buffer.height
        $posterBuffer = Get-PixelBuffer $cropped
    } finally {
        if ($null -ne $cropped) { $cropped.Dispose() }
        $poster.Dispose()
    }
    $capturedHistogram = New-Object int[] 37
    foreach ($tile in $selected) {
        for ($yy = $tile.y; $yy -lt ($tile.y + $tileSize); $yy += 2) {
            for ($xx = $tile.x; $xx -lt ($tile.x + $tileSize); $xx += 2) {
                $color = Get-PixelAt $Buffer $xx $yy
                if ($null -ne $color) { Add-HueSample -Histogram $capturedHistogram -Color $color }
            }
        }
    }
    $posterHistogram = New-Object int[] 37
    for ($yy = 0; $yy -lt $posterBuffer.height; $yy += 2) {
        for ($xx = 0; $xx -lt $posterBuffer.width; $xx += 2) {
            $color = Get-PixelAt $posterBuffer $xx $yy
            if ($null -ne $color) { Add-HueSample -Histogram $posterHistogram -Color $color }
        }
    }
    $capturedNormalized = Get-NormalizedHistogram $capturedHistogram
    $posterNormalized = Get-NormalizedHistogram $posterHistogram
    $intersection = 0.0
    for ($i = 0; $i -lt $capturedNormalized.Length; $i++) {
        $intersection += [Math]::Min($capturedNormalized[$i], $posterNormalized[$i])
    }
    $intersection = [Math]::Round($intersection, 4)
    $posterLumaSum = 0.0
    $posterCount = 0
    for ($yy = 0; $yy -lt $posterBuffer.height; $yy += 2) {
        for ($xx = 0; $xx -lt $posterBuffer.width; $xx += 2) {
            $color = Get-PixelAt $posterBuffer $xx $yy
            if ($null -ne $color) { $posterLumaSum += Get-Luminance255 $color; $posterCount++ }
        }
    }
    $posterMeanLuma = 0.0
    if ($posterCount -gt 0) { $posterMeanLuma = $posterLumaSum / $posterCount }
    $lumaDelta = [Math]::Abs($capturedMeanLuma - $posterMeanLuma)
    $posterPass = ($intersection -ge $Th['sceneHueIntersection']) -and ($lumaDelta -le $Th['sceneMeanLumaTolerance'])
    $result.posterMatch['hueIntersection'] = $intersection
    $result.posterMatch['threshold'] = $Th['sceneHueIntersection']
    $result.posterMatch['capturedMeanLuminance'] = [Math]::Round($capturedMeanLuma, 2)
    $result.posterMatch['posterMeanLuminance'] = [Math]::Round($posterMeanLuma, 2)
    $result.posterMatch['luminanceDelta'] = [Math]::Round($lumaDelta, 2)
    $result.posterMatch['luminanceTolerance'] = $Th['sceneMeanLumaTolerance']
    $result.posterMatch['verdict'] = if ($posterPass) { 'match' } else { 'no-match' }

    if ($fallbackPass -and $posterPass) {
        $result.verdict = 'proven'
    } else {
        $result.verdict = 'unproven'
    }
    return $result
}

# ---------------------------------------------------------------------------
# Main flow (plan 3, steps 1-9)
# ---------------------------------------------------------------------------
$exe = $null
try { $exe = (Resolve-Path -LiteralPath $Executable).Path } catch { $exe = $null }
$out = [IO.Path]::GetFullPath($OutputDir)
$manifestOut = [IO.Path]::GetFullPath($ManifestPath)
[IO.Directory]::CreateDirectory($out) | Out-Null
[IO.Directory]::CreateDirectory((Split-Path -Parent $manifestOut)) | Out-Null

$work = Join-Path ([IO.Path]::GetTempPath()) ('carbon-contrast-evidence-' + [Guid]::NewGuid().ToString('N'))
$fixtureRoot = Join-Path $work 'fixture-root'
$readyFile = Join-Path $work 'ready.txt'
[IO.Directory]::CreateDirectory($fixtureRoot) | Out-Null
$process = $null
$script:barrier = $null

# Manifest schema v3 (CDESK-136 S4) adds, without changing verdictScope:
#   focus.<label> = { label, cap, initialFocus, tabTrail[], repeatedKey, repeatOfTab,
#                     cycleClosed, stopReason, targetSeen, target }
#   barrier.details.focus = the same focus record at a TAB barrier
#   capture.sceneryStage.popup.distinctWindows[].rect = popup window rect (N2 completion)
$manifest = [ordered]@{
    schema      = 'carbon-home-contrast-evidence/v3'
    generatedAt = $null
    commit      = [string]$CommitSha
    sourceRef   = [string]$SourceRef
    repository  = 'carbon-mine/carbon-desktop'
    frame       = $frameName
    appearance  = $Appearance
    executable  = if ($null -ne $exe) { [string]$exe } else { [string]$Executable }
    environment = [ordered]@{
        os            = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription
        dpi           = $null
        dpiAwareness  = $dpiAwareness
        appearance    = $Appearance
        windowSize    = '520x900'
    }
    thresholds  = $Th
    seed        = [ordered]@{ fixtures = 'default'; fixtureRoot = [string]$fixtureRoot; readyFile = [string]$readyFile; readyMarker = 'CARBON_LIBRARY_READY' }
    helperDrift = $null
    capture     = [ordered]@{}
    bands       = [ordered]@{ ring = @((-1 * [int]$Th['ringInsidePx']), [int]$Th['ringOutsidePx']); boundaryBackdrop = @([int]$Th['boundaryBackdropInner'], [int]$Th['boundaryBackdropOuter']); ringBackdrop = @([int]$Th['ringBackdropInner'], [int]$Th['ringBackdropOuter']); textRect = $null }
    targets     = @()
    focus       = [ordered]@{}
    scene       = [ordered]@{}
    deferred    = [ordered]@{
        speech          = 'separate qualification (Narrator/NVDA/Orca)'
        classicNative   = 'separate surface (historical non-GPUI shell)'
        highContrast200 = 'excluded (machine-wide settings)'
        lightPairing    = if ($Appearance -eq 'light') { 'covered (this run is the paired light evidence)' } else { 'open (home-light-focus not run in the first slice)' }
    }
    verdict     = 'barrier'
    verdictScope = [ordered]@{
        overall = 'scene.verdict and targets[].verdict (contrast)'
        focus   = 'targets[].focus.verdict is recorded as separate evidence and is not folded into the overall verdict (plan 2.2 item 7)'
    }
}

if ($null -eq $exe) {
    $manifest['verdict'] = 'barrier'
    $manifest['barrier'] = [ordered]@{ reason = 'executable not found'; details = @{ executable = $Executable } }
    Save-Manifest $manifest
    Write-Host "CONTRAST BARRIER: executable not found: $Executable"
    exit 2
}

try {
    # Plan 2.9: verify the mirrored helpers before any launch and record the result.
    $manifest['helperDrift'] = Assert-HelperDrift

    # Step 1: seed fixtures into a fresh GUID root, set the requested appearance, launch.
    $seedPsi = [Diagnostics.ProcessStartInfo]::new($exe)
    $seedPsi.UseShellExecute = $false
    $seedPsi.WorkingDirectory = Split-Path -Parent $exe
    $seedPsi.ArgumentList.Add('--seed-fixtures')
    $seedPsi.ArgumentList.Add('default')
    $seedPsi.ArgumentList.Add('--fixture-root')
    $seedPsi.ArgumentList.Add($fixtureRoot)
    $seedPsi.ArgumentList.Add('--seed-only')
    $seedPsi.Environment['GPUI_DISABLE_DIRECT_COMPOSITION'] = '1'
    $seedProc = [Diagnostics.Process]::Start($seedPsi)
    $seedProc.WaitForExit()
    if ($seedProc.ExitCode -ne 0) {
        throw "Fixture seed failed with exit code $($seedProc.ExitCode)"
    }
    Set-Content -LiteralPath (Join-Path $fixtureRoot 'shell-appearance.json') -Value ('"{0}"' -f $Appearance) -Encoding utf8

    $psi = [Diagnostics.ProcessStartInfo]::new($exe)
    $psi.UseShellExecute = $false
    $psi.WorkingDirectory = Split-Path -Parent $exe
    $psi.ArgumentList.Add('--fixture-root')
    $psi.ArgumentList.Add($fixtureRoot)
    $psi.ArgumentList.Add('--ready-file')
    $psi.ArgumentList.Add($readyFile)
    $psi.Environment['GPUI_DISABLE_DIRECT_COMPOSITION'] = '1'
    $psi.Environment['CARBON_README_SCREENSHOT'] = '1'
    $process = [Diagnostics.Process]::Start($psi)

    $deadline = [DateTime]::UtcNow.AddSeconds($ReadyTimeoutSeconds)
    $ready = $false
    while ([DateTime]::UtcNow -lt $deadline) {
        if ($process.HasExited) {
            throw "Launcher exited before CARBON_LIBRARY_READY (exit code $($process.ExitCode))"
        }
        if (Test-Path -LiteralPath $readyFile) {
            $text = Get-Content -LiteralPath $readyFile -Raw -ErrorAction SilentlyContinue
            if ($text -match 'CARBON_LIBRARY_READY\s+\d+') { $ready = $true; break }
        }
        Start-Sleep -Milliseconds 200
    }
    if (-not $ready) {
        throw "CARBON_LIBRARY_READY marker not observed within $ReadyTimeoutSeconds seconds"
    }

    # Step 2: window, foreground, DPI, UIA root vs DWM frame rect.
    if ($dpiAwareness -ne 'per-monitor-v2') {
        Stop-WithBarrier "process DPI awareness is '$dpiAwareness', expected per-monitor-v2" @{ observed = $dpiAwareness }
    }
    $hwnd = Wait-Until {
        if ($process.HasExited) { throw "Launcher exited while waiting for window" }
        $handle = [CarbonCaptureNative]::FindMainWindow([uint32]$process.Id, 'Carbon Desktop')
        if ($handle -ne [IntPtr]::Zero) { $handle } else { $null }
    } 'Main window not found' 60

    [void][CarbonContrastNative]::ShowWindow($hwnd, [CarbonContrastNative]::SW_RESTORE)
    [void][CarbonContrastNative]::BringWindowToTop($hwnd)
    Assert-ForegroundWindow -Hwnd $hwnd
    Start-Sleep -Milliseconds 1000

    $dpi = [CarbonContrastNative]::GetDpiForWindow($hwnd)
    $manifest['environment']['dpi'] = $dpi
    if ($dpi -ne 96) {
        Stop-WithBarrier "window DPI is $dpi, expected 96" @{ dpi = $dpi }
    }

    $root = Wait-Until {
        try { $uia::FromHandle($hwnd) } catch { $null }
    } 'UIA root not available for main window' 30

    $initialUiaRootRect = (Get-UiaElementInfo $root).rect
    $initialFrameRect = Get-DwmFrameRect -Hwnd $hwnd
    $initialClientScreenRect = Get-ClientScreenRect -Hwnd $hwnd
    $initialDelta = Get-RootDelta -UiaRect $initialUiaRootRect -FrameRect $initialFrameRect
    $initialClientDelta = Get-RootDelta -UiaRect $initialUiaRootRect -FrameRect $initialClientScreenRect
    $initialOffset = Resolve-CaptureOffset -Delta $initialDelta -ClientDelta $initialClientDelta
    # Diagnostic only: the definitive geometry check runs after Set-WindowSize below,
    # so this pre-resize record never stops the run. The caption/border delta is
    # recorded for diagnosis and is not applied as an offset.
    $manifest['capture']['initialRootCheck'] = [ordered]@{
        uiaRootRect      = $initialUiaRootRect
        frameRect        = $initialFrameRect
        clientScreenRect = $initialClientScreenRect
        rootDelta        = $initialDelta
        clientDelta      = $initialClientDelta
        resolution       = $initialOffset.mode
        appliedOffset    = $initialOffset.offset
        diagnosticOnly   = $true
    }

    # Step 3: ensure a profile is selected (Library -> Vanilla survival -> Home).
    $libraryControl = Find-UiaElement $root 'Library'
    if ($null -eq $libraryControl) { $libraryControl = Find-UiaElementLike $root '*Library*' }
    if ($null -eq $libraryControl) { Stop-WithBarrier 'Library control not found' @{} }
    Invoke-UiaElement $libraryControl
    Start-Sleep -Milliseconds 600
    $instanceRow = $null
    $allElements = $root.FindAll($scope::Descendants, $conditionTrue)
    for ($i = 0; $i -lt $allElements.Count; $i++) {
        $name = $allElements.Item($i).Current.Name
        if ($name -and $name -like '*Vanilla survival*') { $instanceRow = $allElements.Item($i); break }
    }
    if ($null -eq $instanceRow) { Stop-WithBarrier 'fixture instance row *Vanilla survival* not found' @{} }
    Invoke-UiaElement $instanceRow
    Start-Sleep -Milliseconds 600
    $homeControl = Find-UiaElement $root 'Home'
    if ($null -eq $homeControl) { $homeControl = Find-UiaElementLike $root 'Home' }
    if ($null -eq $homeControl) { Stop-WithBarrier 'Home control not found' @{} }
    Invoke-UiaElement $homeControl
    Start-Sleep -Milliseconds 800

    $chooseControls = @(Get-DescendantInfos $root | Where-Object { $_.name -like 'Choose an instance*' })
    if ($chooseControls.Count -ne 1) {
        Stop-WithBarrier "expected exactly one 'Choose an instance*' control, found $($chooseControls.Count)" @{ names = @($chooseControls | ForEach-Object { $_.name }) }
    }

    # Step 4: Scenery popup -> pause -> Mistral Bay Canyon -> credit and paused state.
    $sceneryControl = Find-UiaElement $root 'Scenery'
    if ($null -eq $sceneryControl) { $sceneryControl = Find-UiaElementLike $root 'Scenery*' }
    if ($null -eq $sceneryControl) { Stop-WithBarrier 'Scenery control not found' @{} }
    $sceneryInvokeRef = $null
    $scenerySelectionRef = $null
    $sceneryInvokeAvailable = $sceneryControl.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$sceneryInvokeRef)
    $scenerySelectionAvailable = $sceneryControl.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$scenerySelectionRef)
    $sceneryInfo = Get-UiaElementInfo $sceneryControl
    $manifest['capture']['sceneryStage'] = [ordered]@{
        control = [ordered]@{
            name                 = $sceneryInfo.name
            automationId         = $sceneryInfo.automationId
            enabled              = [bool]$sceneryControl.Current.IsEnabled
            rect                 = $sceneryInfo.rect
            invokePattern        = [bool]$sceneryInvokeAvailable
            selectionItemPattern = [bool]$scenerySelectionAvailable
        }
    }
    Invoke-UiaElement $sceneryControl
    Start-Sleep -Milliseconds 800
    $popup = Wait-SceneryPopup -Process $process -MainHwnd $hwnd -TimeoutSeconds 30
    $manifest['capture']['sceneryStage']['popup'] = [ordered]@{
        outcome           = $popup.outcome
        firstSeenMs       = $popup.firstSeenMs
        maxCount          = $popup.maxCount
        sampleCount       = $popup.sampleCount
        distinctWindows   = $popup.distinctWindows
        samples           = $popup.samples
        mainWindowEnabled = $popup.mainWindowEnabled
        processExited     = $popup.processExited
        processExitCode   = $popup.processExitCode
    }
    if ($popup.outcome -ne 'found') {
        $extraWindows = @($popup.distinctWindows)
        if ($popup.maxCount -eq 1 -and $extraWindows.Count -eq 1 -and $extraWindows[0].title -and $extraWindows[0].title -ine 'Home scenery') {
            Stop-WithBarrier "extra window title is '$($extraWindows[0].title)', expected 'Home scenery'" @{ observed = $extraWindows[0].title }
        }
        Stop-WithBarrier 'scenery popup window not found' @{
            outcome           = $popup.outcome
            maxCount          = $popup.maxCount
            distinctWindows   = $popup.distinctWindows
            mainWindowEnabled = $popup.mainWindowEnabled
            processExited     = $popup.processExited
            processExitCode   = $popup.processExitCode
        }
    }
    $popupWindow = $null
    foreach ($window in @($popup.distinctWindows)) { if ($window.title -ieq 'Home scenery') { $popupWindow = $window; break } }
    $popupElement = $null
    if ($null -ne $popupWindow) { try { $popupElement = $uia::FromHandle([IntPtr]$popupWindow.hwndValue) } catch { $popupElement = $null } }
    if ($null -eq $popupElement) {
        $popupDetail = @{}
        if ($null -ne $popupWindow) { $popupDetail = @{ hwnd = $popupWindow.hwnd; title = $popupWindow.title; className = $popupWindow.className } }
        Stop-WithBarrier 'scenery popup window has no UIA element' $popupDetail
    }
    $popup = [pscustomobject]@{ element = $popupElement; name = $popupWindow.title; hwnd = [IntPtr]$popupWindow.hwndValue; rect = (Get-UiaRectFromElement $popupElement) }
    $pauseControl = Find-UiaElement $popup.element 'Pause motion'
    if ($null -ne $pauseControl) {
        Invoke-UiaElement $pauseControl
        Start-Sleep -Milliseconds 400
    }
    $resumeControl = Find-UiaElement $popup.element 'Resume motion'
    if ($null -eq $resumeControl) { $resumeControl = Find-UiaElementLike $popup.element 'Resume*' }
    if ($null -eq $resumeControl) { Stop-WithBarrier 'Resume/Resume motion state not asserted after pausing the scene' @{} }

    $sceneChoice = Find-UiaElement $popup.element 'Mistral Bay Canyon'
    if ($null -eq $sceneChoice) { $sceneChoice = Find-UiaElementLike $popup.element '*Mistral Bay Canyon*' }
    if ($null -eq $sceneChoice) { Stop-WithBarrier 'Mistral Bay Canyon scene control not found in the scenery popup' @{} }
    $sceneChoiceRect = Get-UiaRectFromElement $sceneChoice
    $popupRect = $popup.rect
    $sceneChoiceReachable = ($sceneChoiceRect.width -gt 0) -and ($sceneChoiceRect.height -gt 0) -and
        ($sceneChoiceRect.left -ge $popupRect.left) -and ($sceneChoiceRect.top -ge $popupRect.top) -and
        ($sceneChoiceRect.right -le $popupRect.right) -and ($sceneChoiceRect.bottom -le $popupRect.bottom)
    if (-not $sceneChoiceReachable) {
        $scrollRef = $null
        $sceneChoiceElement = $sceneChoice
        $hasScroll = $sceneChoiceElement.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$scrollRef)
        if ($hasScroll) {
            try { $sceneChoiceElement.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView() } catch { }
            Start-Sleep -Milliseconds 300
            $sceneChoiceRect = Get-UiaRectFromElement $sceneChoiceElement
            $sceneChoiceReachable = ($sceneChoiceRect.width -gt 0) -and ($sceneChoiceRect.height -gt 0)
        }
        $manifest['sceneSelection'] = [ordered]@{ attemptedScroll = [bool]$hasScroll; rectAfterScroll = $sceneChoiceRect }
        if (-not $sceneChoiceReachable) {
            Stop-WithBarrier 'Mistral Bay Canyon control is not reachable/visible in the scenery popup' @{ rect = $sceneChoiceRect; popupRect = $popupRect }
        }
        $sceneChoice = $sceneChoiceElement
    }
    Invoke-UiaElement $sceneChoice
    $closed = Wait-Until {
        $windows = @(Get-TopLevelWindows -ProcessId $process.Id -MainHwnd $hwnd)
        if ($windows.Count -eq 0) { $true } else { $null }
    } 'scenery popup did not close after selecting the scene' 20
    Start-Sleep -Milliseconds 600

    $creditElement = Find-UiaElementLike $root '*Mistral Bay*'
    if ($null -eq $creditElement) { Stop-WithBarrier 'scene credit *Mistral Bay* not found after selecting Mistral Bay Canyon' @{} }
    $creditName = $creditElement.Current.Name
    $pausedLabelElement = Find-UiaElementLike $root '*Paused*'
    $pausedLabel = $null
    if ($null -ne $pausedLabelElement) {
        $pausedLabel = $pausedLabelElement.Current.Name
    } else {
        $resumeHome = Find-UiaElementLike $root 'Resume*'
        if ($null -ne $resumeHome) { $pausedLabel = $resumeHome.Current.Name + ' (resume control)' }
    }
    if ($null -eq $pausedLabel) { Stop-WithBarrier 'paused label not asserted after pausing the scene' @{} }

    # Step 5: issue the declared 520x900 request, then record and assert the achievable
    # frame. The declared request stays in $Th; the adapted expectation is recorded too.
    $probeResize = Resize-EvidenceWindow -Hwnd $hwnd -Width ([int]$Th['bitmapWidth']) -Height ([int]$Th['bitmapHeight']) -Floor 600
    Start-Sleep -Milliseconds $SettleMilliseconds
    $windowRect = Get-WindowRectObject $hwnd
    $clientRect = Get-ClientRectObject -Hwnd $hwnd
    $probe = Save-EvidenceCapture -Hwnd $hwnd -Path (Join-Path $out "$frameName-probe.png")
    $manifest['capture']['probe'] = [ordered]@{
        width            = $probe.width
        height           = $probe.height
        originSource     = $probe.originSource
        originRectSource = $probe.originRectSource
        requested        = $probeResize.requested
        display          = $probeResize.display
        dpi              = $probeResize.dpi
        dpiAwareness     = $probeResize.dpiAwareness
        windowStyle      = $probeResize.windowStyle
        isZoomed         = $probeResize.isZoomed
        isIconic         = $probeResize.isIconic
        outer            = $probeResize.outer
        client           = $probeResize.client
        dwmFrame         = $probeResize.dwmFrame
        nonClient        = $probeResize.nonClient
        dwmInset         = $probeResize.dwmInset
        expected         = $probeResize.expected
        achieved         = $probeResize.achieved
        clamp            = $probeResize.clamp
        offscreen        = $probeResize.offscreen
        attempts         = @($probeResize.attempts)
        ladder           = @($probeResize.ladder)
    }
    $manifest['environment']['workArea'] = $probeResize.display.workArea
    $probeRecord = $manifest['capture']['probe']
    # Capture-validity: the bitmap is the DWM frame by construction, not the request.
    if ($probe.width -ne $probeRecord['dwmFrame'].width -or $probe.height -ne $probeRecord['dwmFrame'].height) {
        throw "captured bitmap $($probe.width)x$($probe.height) does not match the recorded DWM frame $($probeRecord['dwmFrame'].width)x$($probeRecord['dwmFrame'].height)"
    }
    if ([Math]::Abs($clientRect.width - $Th['bitmapWidth']) -gt 1) {
        throw "client width $($clientRect.width) is not $($Th['bitmapWidth']) +/- 1 px"
    }
    if ([Math]::Abs($clientRect.height - $probeResize.expected.height) -gt 1) {
        throw "client height $($clientRect.height) is not the adaptive expected height $($probeResize.expected.height) +/- 1 px"
    }
    if ($probeResize.expected.height -lt 600) {
        throw "adaptive expected height $($probeResize.expected.height) is below the 600 px floor"
    }
    $offscreen = $probeRecord['offscreen']
    if ($offscreen['left'] -or $offscreen['top'] -or $offscreen['right'] -or $offscreen['bottom']) {
        throw "window is not fully inside the work area: offscreen left=$($offscreen['left']) top=$($offscreen['top']) right=$($offscreen['right']) bottom=$($offscreen['bottom'])"
    }
    if ($probeResize.dpi -ne 96) {
        throw "window DPI is $($probeResize.dpi) at Step 5, expected 96"
    }
    if ($clientRect.width -ge $Th['maxViewportWidth']) {
        throw "viewport width $($clientRect.width) is not below $($Th['maxViewportWidth']) (compact)"
    }

    # Step 5b: capped TAB acquisition of home-pick.
    $acquisition = Invoke-TabLoop -Root $root -Hwnd $hwnd -Label 'home-pick acquisition' -Cap ([int]$Th['tabCap']) -IsTarget { param($focused) $focused.name -like 'Choose an instance*' }
    # Post-resize witness: the full trail, the cycle key and the target's own UIA
    # state at acquisition time (or inside barrier.details.focus when the loop stops).
    $manifest['focus']['homePickAcquisition'] = $acquisition.focus
    if (-not $acquisition.element.hasKeyboardFocus) {
        Stop-WithBarrier 'home-pick was reached but HasKeyboardFocus is false' @{ element = $acquisition.element }
    }
    $homePickName = $acquisition.element.name
    $homePickAutomationId = $acquisition.element.automationId

    # Step 6: park focus on a neutral container for the unfocused frame U, then
    # reacquire home-pick and capture F. A neutral control paints no focus ring, so
    # the focus diff isolates home-pick's own ring instead of another control's.
    $unfocus = Invoke-TabLoop -Root $root -Hwnd $hwnd -Label 'neutral control' -Cap ([int]$Th['tabCap']) -IsTarget { param($focused) Test-NeutralFocus $focused }
    if (-not (Test-NeutralFocus $unfocus.element)) {
        Stop-WithBarrier 'unfocused frame control is not neutral (expected a Group/Pane, not an interactive control)' @{ element = $unfocus.element }
    }
    $windowRectU = Get-WindowRectObject $hwnd
    $frameU = Invoke-EvidenceStableCapture -Hwnd $hwnd -Path (Join-Path $out "$frameName-U.png") -Label "$frameName-U"
    $refocus = Invoke-TabLoop -Root $root -Hwnd $hwnd -Label 'home-pick reacquisition' -Cap ([int]$Th['tabCap']) -IsTarget { param($focused) $focused.name -like 'Choose an instance*' }
    if (-not $refocus.element.hasKeyboardFocus) {
        Stop-WithBarrier 'home-pick was re-reached but HasKeyboardFocus is false' @{ element = $refocus.element }
    }
    $windowRectF = Get-WindowRectObject $hwnd
    $frameF = Invoke-EvidenceStableCapture -Hwnd $hwnd -Path (Join-Path $out "$frameName-F.png") -Label "$frameName-F"
    if (-not (Test-WindowRectEqual $windowRectU $windowRectF)) {
        Stop-WithBarrier 'window rect changed between the unfocused and focused frames' @{ unfocused = $windowRectU; focused = $windowRectF }
    }
    if ($frameU.origin.left -ne $frameF.origin.left -or $frameU.origin.top -ne $frameF.origin.top) {
        Stop-WithBarrier 'capture origin changed between the unfocused and focused frames' @{ unfocused = $frameU.origin; focused = $frameF.origin }
    }

    # Step 8: conversion, known control, measurements.
    $uiaRootRect = (Get-UiaElementInfo $root).rect
    $frameRect = Get-DwmFrameRect -Hwnd $hwnd
    $clientScreenRect = Get-ClientScreenRect -Hwnd $hwnd
    $rootDelta = Get-RootDelta -UiaRect $uiaRootRect -FrameRect $frameRect
    $clientDelta = Get-RootDelta -UiaRect $uiaRootRect -FrameRect $clientScreenRect
    $offsetResolution = Resolve-CaptureOffset -Delta $rootDelta -ClientDelta $clientDelta
    $appliedOffset = $offsetResolution.offset
    $manifest['capture']['rootCheck'] = [ordered]@{
        uiaRootRect      = $uiaRootRect
        frameRect        = $frameRect
        clientScreenRect = $clientScreenRect
        rootDelta        = $rootDelta
        clientDelta      = $clientDelta
        resolution       = $offsetResolution.mode
        appliedOffset    = $appliedOffset
    }
    if ($offsetResolution.mode -eq 'barrier') {
        Stop-WithBarrier 'UIA root rect matches neither the DWM frame (constant relation) nor the client screen rect' @{ uiaRootRect = $uiaRootRect; frameRect = $frameRect; clientScreenRect = $clientScreenRect; delta = $rootDelta; clientDelta = $clientDelta }
    }

    $bitmapF = [System.Drawing.Bitmap]::FromFile($frameF.path)
    $bitmapU = [System.Drawing.Bitmap]::FromFile($frameU.path)
    try {
        $bufferF = Get-PixelBuffer $bitmapF
        $bufferU = Get-PixelBuffer $bitmapU
    } finally {
        $bitmapF.Dispose()
        $bitmapU.Dispose()
    }

    # Capture-coordinate calibration: the painted picker decides the bitmap origin.
    # Every candidate origin (the capture's own DWM origin, the window origin, the
    # client-screen origin, screen zero) is tested against the painted control; the
    # mapping is accepted only when it is the unique one aligning all four edges.
    $calibrationWindowRect = Get-WindowRectObject $hwnd
    $calibrationMappings = Get-CaptureMappings -FrameRect $frameRect -WindowRect $calibrationWindowRect -ClientScreenRect $clientScreenRect -Offset $appliedOffset
    $calibration = Resolve-BitmapCalibration -Buffer $bufferF -Rect $refocus.element.rect -Mappings $calibrationMappings
    $manifest['capture']['calibration'] = [ordered]@{
        mode          = 'painted-control'
        rectUia       = $refocus.element.rect
        minSeparation = $calibration.minSeparation
        unique        = $calibration.unique
        ambiguous     = $calibration.ambiguous
        tiedCount     = $calibration.tiedCount
        chosen        = $calibration.chosen
        best          = $calibration.best
        candidates    = @($calibration.candidates)
        captureOrigin = $frameF.origin
        captureOffset = $appliedOffset
    }
    if (-not $calibration.unique) {
        Stop-WithBarrier 'capture coordinate calibration found no unique origin that aligns the painted picker' @{
            rectUia    = $refocus.element.rect
            best       = $calibration.best
            tiedCount  = $calibration.tiedCount
            candidates = @($calibration.candidates | ForEach-Object { [ordered]@{ name = $_.name; alignedSides = $_.alignedSides; alignedCount = $_.alignedCount; rectBitmap = $_.rectBitmap } })
        }
    }
    $calibratedOrigin = $calibration.chosen.origin
    $calibratedOffset = $calibration.chosen.offset

    $knownCandidates = @(Get-KnownControlCandidates $root)
    $knownControl = $null
    $knownAttempts = New-Object System.Collections.Generic.List[object]
    foreach ($candidate in $knownCandidates) {
        $check = Test-KnownControl -Candidate $candidate -Buffer $bufferF -Origin $calibratedOrigin -Offset $calibratedOffset
        $knownAttempts.Add($check)
        if ($check.verdict -eq 'pass') { $knownControl = $check; break }
        if ($null -eq $knownControl -and $check.verdict -eq 'weak') { $knownControl = $check }
    }
    if ($null -eq $knownControl -and $knownAttempts.Count -gt 0) {
        $knownControl = $knownAttempts[$knownAttempts.Count - 1]
    }
    if ($null -eq $knownControl) {
        Stop-WithBarrier 'no known control was available to validate the capture origin' @{ attempts = @($knownAttempts | ForEach-Object { $_ }) }
    }
    $conversionValidated = ($knownControl.verdict -eq 'pass')
    if ($knownControl.verdict -ne 'pass') {
        if ($frameF.originSource -eq 'bitblt-fallback') {
            Stop-WithBarrier 'known-control validation did not pass for the BitBlt fallback origin; no measurement is attributed to it' @{ knownControl = $knownControl; fallbackOrigin = $frameF.fallbackOrigin }
        }
        if ($appliedOffset.left -ne 0 -or $appliedOffset.top -ne 0) {
            Stop-WithBarrier 'known-control validation did not pass for an applied UIA offset' @{ knownControl = $knownControl; appliedOffset = $appliedOffset }
        }
    }

    $manifest['capture']['origin'] = [ordered]@{ left = $frameF.origin.left; top = $frameF.origin.top }
    $manifest['capture']['originSource'] = $frameF.originSource
    $manifest['capture']['originRectSource'] = $frameF.originRectSource
    $manifest['capture']['uiaRootRect'] = $uiaRootRect
    $manifest['capture']['dwmFrameRect'] = $frameRect
    $manifest['capture']['clientScreenRect'] = $clientScreenRect
    $manifest['capture']['rootDelta'] = $rootDelta
    $manifest['capture']['clientDelta'] = $clientDelta
    $manifest['capture']['offsetResolution'] = $offsetResolution.mode
    $manifest['capture']['appliedOffset'] = $appliedOffset
    $manifest['capture']['calibratedOrigin'] = [ordered]@{ left = $calibratedOrigin.left; top = $calibratedOrigin.top; name = $calibration.chosen.originName; aliases = @($calibration.chosen.aliases) }
    $manifest['capture']['calibratedOffset'] = [ordered]@{ left = $calibratedOffset.left; top = $calibratedOffset.top; name = $calibration.chosen.offsetName }
    $manifest['capture']['fallbackOrigin'] = $frameF.fallbackOrigin
    $manifest['capture']['knownControl'] = $knownControl
    $manifest['capture']['knownControlAttempts'] = @($knownAttempts | Select-Object -First 8)
    $manifest['capture']['conversionValidated'] = $conversionValidated
    $manifest['capture']['bitmapSize'] = [ordered]@{ width = $frameF.width; height = $frameF.height }
    $manifest['capture']['windowRect'] = $windowRectF
    $manifest['capture']['clientRect'] = $clientRect
    $manifest['capture']['dpi'] = $dpi
    $manifest['capture']['dpiAwareness'] = $dpiAwareness

    $focusedRect = $refocus.element.rect
    $targetRect = Convert-UiaRectToBitmap -Rect $focusedRect -Origin $calibratedOrigin -Offset $calibratedOffset
    Assert-RectInsideBitmap -Rect $targetRect -BitmapWidth $frameF.width -BitmapHeight $frameF.height -Margin 2
    $manifest['bands']['textRect'] = [ordered]@{ left = $targetRect.x + [int]$Th['textInsetLeft']; top = $targetRect.y + [int]$Th['textInsetY']; right = $targetRect.right - [int]$Th['textInsetRight']; bottom = $targetRect.bottom - [int]$Th['textInsetY'] }

    $diff = Measure-FocusDiff -BufferU $bufferU -BufferF $bufferF -Rect $targetRect
    $measure = Measure-Target -Buffer $bufferF -Rect $targetRect -ChangedPixels $diff.changedSet
    # Diagnostic only: record where static paint, the focus ring and their
    # anti-aliasing actually land relative to the UIA rect. Nothing below reads it.
    $edgeProfile = Get-PaintedEdgeProfile -BufferU $bufferU -BufferF $bufferF -Rect $targetRect -Fill $measure.fill -Backdrop $measure.backdrop

    # Contamination guard: a neutral unfocused frame changes nothing outside
    # home-pick's ring band. Attribute every contaminating component to the UIA
    # controls whose bitmap rects it overlaps, record them, and fail closed.
    $contaminationControls = New-Object System.Collections.Generic.List[object]
    foreach ($info in @(Get-DescendantInfos $root)) {
        $infoRect = Convert-UiaRectToBitmap -Rect $info.rect -Origin $calibratedOrigin -Offset $calibratedOffset
        $contaminationControls.Add([pscustomobject]@{ name = $info.name; controlType = $info.controlType; rect = $infoRect })
    }
    $contaminationCulprits = @(Get-ContaminationCulprits -Components @($diff.contaminatingComponents) -Controls $contaminationControls.ToArray())
    $manifest['focus']['contamination'] = [ordered]@{
        bandOutsidePx           = $diff.band.outside
        changedOutsideBand      = $diff.changedOutsideBand
        contaminatingComponents = $diff.contaminatingComponentCount
        components              = @($diff.contaminatingComponents)
        attributedControls      = $contaminationCulprits
        marginPx                = 10
    }
    if ($diff.changedOutsideBand -gt 0) {
        Stop-WithBarrier "focus diff is contaminated: $($diff.changedOutsideBand) changed pixels outside the target ring band" @{
            components = @($diff.contaminatingComponents | ForEach-Object { [ordered]@{ pixels = $_.pixels; offBandPixels = $_.offBandPixels; left = $_.left; top = $_.top; right = $_.right; bottom = $_.bottom } })
            attributed = $contaminationCulprits
        }
    }

    $focusOnFill = $null
    $focusOnBackdrop = $null
    $focusVerdict = $null
    if ($diff.passes) {
        if ($null -ne $diff.ringColor) {
            $focusOnFill = [Math]::Round((Get-ContrastRatio $diff.ringColor $measure.fill), 4)
            if ($null -ne $measure.backdrop) {
                $focusOnBackdrop = [Math]::Round((Get-ContrastRatio $diff.ringColor $measure.backdrop), 4)
            }
        }
        $focusVerdict = 'visible-ring-diff'
    } elseif ($diff.changedPixels -eq 0) {
        $focusVerdict = 'no-visible-ring'
    } else {
        $focusVerdict = 'unconfined-or-insufficient-diff'
    }

    $belowReasons = New-Object System.Collections.Generic.List[string]
    if ($null -ne $measure.ratios.textOnFill -and $measure.ratios.textOnFill -lt $Th['contrastTextMin']) { $belowReasons.Add('textOnFill') }
    if ($null -ne $measure.ratios.boundaryOnBackdrop -and $measure.ratios.boundaryOnBackdrop -lt $Th['contrastNonTextMin']) { $belowReasons.Add('boundaryOnBackdrop') }
    # Unmeasured contrast is never a pass: a null ratio defaults the target verdict to unproven.
    $unprovenReasons = New-Object System.Collections.Generic.List[string]
    if ($null -eq $measure.ratios.textOnFill) { $unprovenReasons.Add('textOnFill was not measured (text cluster unavailable)') }
    if ($null -eq $measure.ratios.boundaryOnBackdrop) { $unprovenReasons.Add('boundaryOnBackdrop was not measured (boundary backdrop unavailable)') }
    if (-not $conversionValidated) { $unprovenReasons.Add('capture origin conversion was not validated') }
    $targetVerdict = 'pass'
    if ($belowReasons.Count -gt 0) { $targetVerdict = 'below' }
    elseif ($unprovenReasons.Count -gt 0) { $targetVerdict = 'unproven' }

    $scene = Measure-SceneIdentity -Buffer $bufferF -ControlInfos @(Get-DescendantInfos $root) -Origin $calibratedOrigin -Offset $calibratedOffset -PosterPath (Join-Path (Split-Path -Parent $PSScriptRoot) 'design-system\landscapes\mistral-canyon.jpg') -SceneId 'mistral-canyon'
    $scene['credit'] = $creditName
    $scene['paused'] = $true
    $scene['pausedLabel'] = $pausedLabel

    $manifest['targets'] = @([ordered]@{
        element    = 'home-pick'
        uiaName    = $homePickName
        automationId = $homePickAutomationId
        rectUia    = $focusedRect
        rectBitmap = [ordered]@{ x = $targetRect.x; y = $targetRect.y; width = $targetRect.width; height = $targetRect.height }
        textRect   = $measure.textRect
        textCluster = $measure.textCluster
        samples    = [ordered]@{
            fill     = Get-ColorHex $measure.fill
            text     = Get-ColorHex $measure.text
            backdrop = Get-ColorHex $measure.backdrop
            ring     = Get-ColorHex $diff.ringColor
            boundary = Get-ColorHex $measure.boundary
        }
        backdropDetail = $measure.backdropDetail
        paintedEdge = $edgeProfile
        ratios     = [ordered]@{
            textOnFill         = $measure.ratios.textOnFill
            worstInRect        = $measure.ratios.worstInRect
            worstInRectP5      = $measure.ratios.worstInRectP5
            boundaryOnBackdrop = $measure.ratios.boundaryOnBackdrop
            focusOnFill        = $focusOnFill
            focusOnBackdrop    = $focusOnBackdrop
        }
        focus      = [ordered]@{
            uiaHasKeyboardFocus = [bool]$refocus.element.hasKeyboardFocus
            foreground          = $true
            visible             = $true
            unfocusedControl    = [ordered]@{ name = $unfocus.element.name; automationId = $unfocus.element.automationId; controlType = $unfocus.element.controlType; neutral = [bool](Test-NeutralFocus $unfocus.element) }
            diff                = [ordered]@{
                changedPixels         = $diff.changedPixels
                changedOutsideBand    = $diff.changedOutsideBand
                sideCoverageBasis     = 'control-side-extent'
                perimeterCoverage     = $diff.perimeterCoverage
                sideCoverage          = $diff.sideCoverage
                allSidesPresent       = $diff.allSidesPresent
                largestComponentShare = $diff.largestComponentShare
                confinedToBand        = $diff.confinedToBand
                passes                = $diff.passes
                band                  = $diff.band
            }
            verdict             = $focusVerdict
        }
        verdict    = $targetVerdict
        belowReasons = @($belowReasons)
        unprovenReasons = @($unprovenReasons)
    })
    $manifest['scene'] = $scene

    $overall = 'pass'
    if ($scene.verdict -ne 'proven') {
        $overall = 'unproven'
    } elseif ($targetVerdict -eq 'below') {
        $overall = 'below'
    } elseif ($targetVerdict -eq 'unproven') {
        $overall = 'unproven'
    }
    $manifest['verdict'] = $overall
    Save-Manifest $manifest
    Write-Host "Contrast evidence first slice recorded: verdict=$overall target=$targetVerdict focus=$focusVerdict scene=$($scene.verdict)"
    Write-Host "Manifest: $manifestOut"
    Write-Host "Captures: $out"
}
catch {
    if ($null -ne $script:barrier) {
        $manifest['verdict'] = 'barrier'
        $manifest['barrier'] = $script:barrier
        try { Save-Manifest $manifest } catch { Write-Host "Failed to write barrier manifest: $($_.Exception.Message)" }
        Write-Host "CONTRAST BARRIER: $($script:barrier.reason)"
        Write-Host "Details: $($script:barrier.details | ConvertTo-Json -Depth 8 -Compress)"
        exit 2
    }
    Write-Host "CONTRAST ERROR: $($_.Exception.GetType().FullName): $($_.Exception.Message)"
    Write-Host "SCRIPT STACK: $($_.ScriptStackTrace)"
    if ($_.Exception.InnerException) { Write-Host "INNER: $($_.Exception.InnerException.Message)" }
    $manifest['verdict'] = 'error'
    $manifest['error'] = $_.Exception.Message
    try { Save-Manifest $manifest } catch { }
    throw
}
finally {
    if ($null -ne $process -and -not $process.HasExited) {
        try { $process.CloseMainWindow() | Out-Null } catch { }
        Start-Sleep -Milliseconds 500
        if (-not $process.HasExited) {
            try { $process.Kill() } catch { }
        }
    }
    if ($null -ne $process) {
        try { $process.Dispose() } catch { }
    }
    if (Test-Path -LiteralPath $work) {
        try { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue } catch { }
    }
}
