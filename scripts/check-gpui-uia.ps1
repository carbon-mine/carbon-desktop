param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$EvidenceDirectory,
    [switch]$ExerciseKeyboardAccelerator,
    [switch]$ExerciseLibraryRoundtrip,
    [switch]$AssertOwnerModality,
    [switch]$RequireEveryKind,
    [switch]$RequireInteractiveDismiss
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# CDESK-33: opt-in fixed stage receipts for the evidence workflow. The writer
# emits only a bounded stage id and phase, never messages, output, control
# names, absolute paths, process ids or artifacts. Without
# -ExerciseLibraryRoundtrip it is a silent no-op, so the standard and manual
# baseline invocations keep byte-identical output.
$cdesk33StageIds = @(
    'prereq-launcher-ready',
    'prereq-search-selection',
    'prereq-create-dialog',
    'prereq-folder-escape',
    'prereq-targets-escape',
    'prereq-app-settings',
    'prereq-library-nomatch',
    'prereq-home-fixture-setup',
    'prereq-home-launcher-ready',
    'prereq-home-switcher',
    'prereq-pack-rows',
    'prereq-grouped-library',
    'roundtrip-fixture-setup',
    'roundtrip-launcher-ready',
    'roundtrip-library-prerequisites',
    'roundtrip-first-offset',
    'roundtrip-first-restore',
    'roundtrip-second-offset',
    'roundtrip-cancel'
)

function Write-Cdesk33Stage {
    param(
        [Parameter(Mandatory)][string]$Stage,
        [Parameter(Mandatory)][string]$Phase
    )
    if ($cdesk33StageIds -cnotcontains $Stage) { throw "Unknown CDESK-33 stage id '$Stage'." }
    if ($Phase -cne 'started' -and $Phase -cne 'completed') { throw "Unknown CDESK-33 stage phase '$Phase'." }
    if (!$ExerciseLibraryRoundtrip) { return }
    Write-Output ('CDESK-33 stage {0}: {1}' -f $Stage, $Phase)
}

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
$uia = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$everything = [System.Windows.Automation.Condition]::TrueCondition
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class GpuiTestWindows {
    // Set whenever RegionHash refuses a single-color capture, so callers can
    // record which solid frame the redirected surface served.
    public static string LastUniformColor;
    private delegate bool Visitor(IntPtr window, IntPtr unused);
    [DllImport("user32.dll")] private static extern bool EnumWindows(Visitor visitor, IntPtr unused);
    [DllImport("user32.dll")] private static extern bool EnumChildWindows(IntPtr parent, Visitor visitor, IntPtr unused);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr dialog, int id);
    [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr child);
    [DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr child);
    [DllImport("user32.dll")] public static extern bool IsChild(IntPtr parent, IntPtr child);
    public static IntPtr[] PickerChildren(IntPtr dialog) {
        // EnumChildWindows(NULL, ...) would enumerate unrelated top-level windows.
        if (dialog == IntPtr.Zero || !IsWindow(dialog)) throw new InvalidOperationException("Picker unavailable");
        var children = new System.Collections.Generic.List<IntPtr>();
        EnumChildWindows(dialog, (child, unused) => { children.Add(child); return true; }, IntPtr.Zero);
        return children.ToArray();
    }
    public static int[] RelativeBounds(IntPtr dialog, IntPtr child) {
        RECT origin, bounds;
        if (!GetWindowRect(dialog, out origin) || !GetWindowRect(child, out bounds)) return null;
        return new[] { bounds.Left - origin.Left, bounds.Top - origin.Top,
            bounds.Right - bounds.Left, bounds.Bottom - bounds.Top };
    }
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr window, StringBuilder text, int max);
    public static string WindowClass(IntPtr window) {
        var name = new StringBuilder(256);
        GetClassName(window, name, name.Capacity);
        return name.ToString();
    }
    public static bool HasProcess(IntPtr window, uint expected) {
        uint pid;
        return GetWindowThreadProcessId(window, out pid) != 0 && pid == expected;
    }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr window, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr window, uint command);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] private static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
    public static bool ShrinkToMinimum(IntPtr window) {
        // Let the native child enforce its configured minimum at the current DPI.
        return SetWindowPos(window, IntPtr.Zero, 0, 0, 1, 1, 0x0002 | 0x0004 | 0x0010);
    }
    // The launcher has no Windows minimum-track hint (main.rs passes
    // window_min_size None), so a compact layout width can be requested
    // directly. The disposable witness is scoped to observed 96 DPI and
    // restores the captured outer size after each dismissal route.
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] private static extern bool GetClientRect(IntPtr window, out RECT rect);
    public static int[] ClientSize(IntPtr window) {
        RECT rect;
        if (!GetClientRect(window, out rect)) return null;
        return new[] { rect.Right - rect.Left, rect.Bottom - rect.Top };
    }
    public static int[] WindowSize(IntPtr window) {
        RECT rect;
        if (!GetWindowRect(window, out rect)) return null;
        return new[] { rect.Right - rect.Left, rect.Bottom - rect.Top };
    }
    public static bool ResizeClient(IntPtr window, uint pid, string title, int width, int height) {
        RECT windowRect, clientRect;
        if (!GetWindowRect(window, out windowRect) || !GetClientRect(window, out clientRect)) return false;
        int frameWidth = (windowRect.Right - windowRect.Left) - (clientRect.Right - clientRect.Left);
        int frameHeight = (windowRect.Bottom - windowRect.Top) - (clientRect.Bottom - clientRect.Top);
        return ResizeWindow(window, pid, title, width + frameWidth, height + frameHeight);
    }
    public static bool ResizeWindow(IntPtr window, uint pid, string title, int width, int height) {
        // Recheck the saved launcher identity after any geometry calls and
        // immediately before the only native resize used by this witness.
        if (window == IntPtr.Zero || Owner(window) != IntPtr.Zero || Title(window) != title ||
            GetDpiForWindow(window) != 96 || !IsWindow(window) || !HasProcess(window, pid)) return false;
        return SetWindowPos(window, IntPtr.Zero, 0, 0, width, height, 0x0002 | 0x0004 | 0x0010);
    }
    [DllImport("user32.dll")] private static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] private static extern bool PostMessageW(IntPtr window, uint msg, IntPtr w, IntPtr l);
    public static void PressInWindow(IntPtr window, int key) {
        PostMessageW(window, 0x0100, new IntPtr(key), new IntPtr(1));
        PostMessageW(window, 0x0101, new IntPtr(key), new IntPtr(unchecked((int)0xC0000001)));
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct WheelPoint { public int X; public int Y; }
    [DllImport("user32.dll")] private static extern bool ScreenToClient(IntPtr window, ref WheelPoint point);
    // Posts the same WM_MOUSEMOVE + WM_MOUSEWHEEL pair the responsiveness
    // benchmark uses, converting the reported screen point to client space.
    public static void Wheel(IntPtr window, int screenX, int screenY, int delta) {
        WheelPoint client;
        client.X = screenX;
        client.Y = screenY;
        ScreenToClient(window, ref client);
        PostMessageW(window, 0x0200, IntPtr.Zero, MakeWheel(client.Y, client.X));
        long wheel = ((long)(delta & 0xFFFF)) << 16;
        PostMessageW(window, 0x020A, new IntPtr(wheel), MakeWheel(screenY, screenX));
    }
    private static IntPtr MakeWheel(int high, int low) {
        return new IntPtr((high << 16) | (low & 0xFFFF));
    }
    public static void Close(IntPtr window) {
        PostMessageW(window, 0x0010, IntPtr.Zero, IntPtr.Zero);
    }
    public static IntPtr Owner(IntPtr window) {
        return GetWindow(window, 4);
    }
    public static string Title(IntPtr window) {
        var text = new StringBuilder(512);
        GetWindowText(window, text, text.Capacity);
        return text.ToString();
    }
    // Hosted Windows artifact 17241986157: the native picker exposes edt1
    // and IDOK as panes without UIA Value/Invoke. Only this verified pair
    // may receive the fixture path or the button click.
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW", ExactSpelling = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr SetPickerText(IntPtr control, uint message, UIntPtr size, string text, uint flags, uint timeout, out UIntPtr result);
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW", ExactSpelling = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr ReadPickerText(IntPtr control, uint message, UIntPtr size, [Out] StringBuilder text, uint flags, uint timeout, out UIntPtr result);
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW", ExactSpelling = true)]
    private static extern IntPtr ClickPickerButton(IntPtr control, uint message, UIntPtr w, IntPtr l, uint flags, uint timeout, out UIntPtr result);

    public sealed class FolderPicker {
        private const uint WM_SETTEXT = 0x000C, WM_GETTEXT = 0x000D, BM_CLICK = 0x00F5;
        private const uint AbortIfHung = 2, TimeoutMs = 3000;
        private readonly IntPtr dialog, main, edit, ok;
        private readonly uint pid;
        private readonly string title;

        public FolderPicker(IntPtr dialog, IntPtr main, uint pid, string title, IntPtr edit, IntPtr ok) {
            this.dialog = dialog;
            this.main = main;
            this.pid = pid;
            this.title = title;
            this.edit = edit;
            this.ok = ok;
        }
        private bool Matches(IntPtr child, int id, string kind) {
            return child != IntPtr.Zero && IsChild(dialog, child) && GetParent(child) == dialog &&
                GetDlgItem(dialog, id) == child && GetDlgCtrlID(child) == id && WindowClass(child) == kind &&
                HasProcess(child, pid) && IsWindowVisible(child) && IsWindowEnabled(child);
        }
        public bool Ready() {
            if (dialog == IntPtr.Zero || main == IntPtr.Zero || !HasProcess(main, pid) ||
                !HasProcess(dialog, pid) || Owner(dialog) != main || WindowClass(dialog) != "#32770" ||
                Title(dialog) != title || !IsWindowVisible(dialog) || !IsWindowEnabled(dialog) ||
                GetForegroundWindow() != dialog) return false;
            int edits = 0, buttons = 0;
            foreach (IntPtr child in PickerChildren(dialog)) {
                if (GetParent(child) != dialog) continue;
                int id = GetDlgCtrlID(child);
                if (id == 1152) edits++;
                if (id == 1) buttons++;
            }
            if (edits > 1 || buttons > 1) throw new InvalidOperationException("Ambiguous native folder controls.");
            return edits == 1 && buttons == 1 && Matches(edit, 1152, "Edit") && Matches(ok, 1, "Button");
        }
        private void RequireReady() {
            if (!Ready()) throw new InvalidOperationException("The native folder picker changed or lost foreground.");
        }
        private void VerifyPath(string path) {
            // Read one extra character so an exact prefix cannot pass by truncation.
            var echo = new StringBuilder(path.Length + 2);
            UIntPtr count;
            RequireReady();
            if (ReadPickerText(edit, WM_GETTEXT, (UIntPtr)echo.Capacity, echo, AbortIfHung, TimeoutMs, out count) == IntPtr.Zero ||
                count.ToUInt64() != (ulong)path.Length || !String.Equals(echo.ToString(), path, StringComparison.Ordinal))
                throw new InvalidOperationException("The native folder edit did not echo the exact fixture path.");
        }
        public void ConfirmFixture(string path) {
            UIntPtr result;
            RequireReady();
            if (SetPickerText(edit, WM_SETTEXT, UIntPtr.Zero, path, AbortIfHung, TimeoutMs, out result) == IntPtr.Zero ||
                result == UIntPtr.Zero) throw new InvalidOperationException("The native folder edit did not accept the fixture path.");
            VerifyPath(path);
            // Check again with a fresh identity/foreground check before clicking.
            VerifyPath(path);
            RequireReady();
            // BM_CLICK has no message result. Closure and the actual Carbon
            // preview are checked separately by the caller.
            if (ClickPickerButton(ok, BM_CLICK, UIntPtr.Zero, IntPtr.Zero, AbortIfHung, TimeoutMs, out result) == IntPtr.Zero)
                throw new InvalidOperationException("The native folder confirmation failed or timed out.");
        }
    }
    public static string[] VisibleTitles(uint process) {
        var titles = new System.Collections.Generic.List<string>();
        EnumWindows((window, unused) => {
            uint pid;
            GetWindowThreadProcessId(window, out pid);
            if (pid != process || !IsWindowVisible(window)) return true;
            var text = new StringBuilder(512);
            GetWindowText(window, text, text.Capacity);
            var title = text.ToString();
            if (title.Length > 0) titles.Add(title);
            return true;
        }, IntPtr.Zero);
        return titles.ToArray();
    }
    public static void Press(byte key, bool control) {
        if (control) keybd_event(0x11, 0, 0, UIntPtr.Zero);
        keybd_event(key, 0, 0, UIntPtr.Zero);
        keybd_event(key, 0, 2, UIntPtr.Zero);
        if (control) keybd_event(0x11, 0, 2, UIntPtr.Zero);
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
    public static IntPtr FindPrefix(uint process, string prefix) {
        IntPtr result = IntPtr.Zero;
        EnumWindows((window, unused) => {
            uint pid;
            GetWindowThreadProcessId(window, out pid);
            if (pid != process) return true;
            var text = new StringBuilder(512);
            GetWindowText(window, text, text.Capacity);
            if (!text.ToString().StartsWith(prefix, StringComparison.Ordinal)) return true;
            result = window;
            return false;
        }, IntPtr.Zero);
        return result;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    private struct BITMAPINFOHEADER {
        public uint Size; public int Width; public int Height; public ushort Planes;
        public ushort BitCount; public uint Compression; public uint ImageSize;
        public int XPelsPerMeter; public int YPelsPerMeter; public uint Used;
        public uint Important;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct BITMAPINFO { public BITMAPINFOHEADER Header; public uint Colors; }
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] private static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] private static extern IntPtr GetWindowDC(IntPtr window);
    [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr window, IntPtr dc);
    [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] private static extern bool DeleteDC(IntPtr dc);
    [DllImport("gdi32.dll")] private static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
    [DllImport("gdi32.dll")] private static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] private static extern IntPtr CreateDIBSection(IntPtr dc, ref BITMAPINFO info, uint usage, out IntPtr bits, IntPtr section, uint offset);
    [DllImport("gdi32.dll")] private static extern bool BitBlt(IntPtr dest, int x, int y, int width, int height, IntPtr source, int sourceX, int sourceY, int rop);
    [DllImport("gdi32.dll")] private static extern bool GdiFlush();
    // Hashes one region of the window's own rendered surface so callers can
    // observe painting changes, such as a keyboard scroll, without reading the
    // desktop. The region uses screen coordinates, as UIA reports them.
    public static ulong RegionHash(IntPtr window, int left, int top, int width, int height) {
        RECT rect;
        if (!GetWindowRect(window, out rect)) throw new InvalidOperationException("GetWindowRect failed");
        int windowWidth = Math.Max(1, rect.Right - rect.Left);
        int windowHeight = Math.Max(1, rect.Bottom - rect.Top);
        int x = Math.Max(0, left - rect.Left);
        int y = Math.Max(0, top - rect.Top);
        width = Math.Min(windowWidth, left - rect.Left + width) - x;
        height = Math.Min(windowHeight, top - rect.Top + height) - y;
        if (width < 1 || height < 1) throw new InvalidOperationException("The region lies outside the window.");
        IntPtr windowDc = GetWindowDC(window);
        if (windowDc == IntPtr.Zero) throw new InvalidOperationException("GetWindowDC failed");
        IntPtr memoryDc = IntPtr.Zero;
        IntPtr dib = IntPtr.Zero;
        IntPtr previous = IntPtr.Zero;
        IntPtr bits = IntPtr.Zero;
        try {
            memoryDc = CreateCompatibleDC(windowDc);
            if (memoryDc == IntPtr.Zero) throw new InvalidOperationException("CreateCompatibleDC failed");
            var info = new BITMAPINFO();
            info.Header.Size = (uint)Marshal.SizeOf(typeof(BITMAPINFOHEADER));
            info.Header.Width = windowWidth;
            info.Header.Height = -windowHeight;
            info.Header.Planes = 1;
            info.Header.BitCount = 32;
            info.Header.ImageSize = (uint)(windowWidth * windowHeight * 4);
            dib = CreateDIBSection(windowDc, ref info, 0, out bits, IntPtr.Zero, 0);
            if (dib == IntPtr.Zero || bits == IntPtr.Zero) throw new InvalidOperationException("CreateDIBSection failed");
            previous = SelectObject(memoryDc, dib);
            if (!PrintWindow(window, memoryDc, 0x00000002)) {
                if (!BitBlt(memoryDc, 0, 0, width, height, windowDc, x, y, 0x00CC0020)) throw new InvalidOperationException("PrintWindow and BitBlt capture failed");
                x = 0;
                y = 0;
            }
            if (!GdiFlush()) throw new InvalidOperationException("GDI flush failed after capture");
            var pixels = new byte[windowWidth * windowHeight * 4];
            Marshal.Copy(bits, pixels, 0, pixels.Length);
            ulong hash = 14695981039346656037UL;
            int firstOffset = (y * windowWidth + x) * 4;
            byte firstBlue = pixels[firstOffset];
            byte firstGreen = pixels[firstOffset + 1];
            byte firstRed = pixels[firstOffset + 2];
            bool uniform = true;
            for (int row = 0; row < height; row++) {
                int start = ((y + row) * windowWidth + x) * 4;
                for (int column = 0; column < width; column++) {
                    int offset = start + column * 4;
                    if (pixels[offset] != firstBlue || pixels[offset + 1] != firstGreen || pixels[offset + 2] != firstRed) uniform = false;
                    hash = (hash ^ pixels[offset]) * 1099511628211UL;
                    hash = (hash ^ pixels[offset + 1]) * 1099511628211UL;
                    hash = (hash ^ pixels[offset + 2]) * 1099511628211UL;
                    hash = (hash ^ pixels[offset + 3]) * 1099511628211UL;
                }
            }
            if (uniform) {
                LastUniformColor = string.Format("#{0:X2}{1:X2}{2:X2}", firstRed, firstGreen, firstBlue);
                throw new InvalidOperationException("The captured region is a single color; the window surface was not rendered.");
            }
            return hash;
        } finally {
            if (previous != IntPtr.Zero && memoryDc != IntPtr.Zero) SelectObject(memoryDc, previous);
            if (dib != IntPtr.Zero) DeleteObject(dib);
            if (memoryDc != IntPtr.Zero) DeleteDC(memoryDc);
            ReleaseDC(window, windowDc);
        }
    }
}
'@

function Wait-Value([scriptblock]$Read, [string]$ErrorText, [int]$TimeoutMilliseconds = 12000) {
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    do {
        $value = & $Read
        if ($null -ne $value -and $value -ne $false) { return $value }
        Start-Sleep -Milliseconds 120
    } while ($elapsed.ElapsedMilliseconds -lt $TimeoutMilliseconds)
    throw $ErrorText
}

function Get-RegionHash($Hwnd, $Bounds) {
    [GpuiTestWindows]::RegionHash($Hwnd, [int]$Bounds.Left, [int]$Bounds.Top, [int]$Bounds.Width, [int]$Bounds.Height)
}

# Returns the first hash that differs from the expected pixels, or $null when the
# region keeps painting the same pixels for the whole timeout. A single-color
# capture is the redirected surface serving one solid frame, not evidence that
# the pixels stopped changing, so it keeps waiting instead of failing the poll.
function Wait-RegionChange($Hwnd, $Bounds, [ulong]$From, [int]$TimeoutMilliseconds = 2000) {
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 150
        try {
            $hash = Get-RegionHash $Hwnd $Bounds
        } catch [System.InvalidOperationException] {
            if ($_.Exception.Message -notlike '*single color*') { throw }
            continue
        }
        if ($hash -ne $From) { return $hash }
    } while ($elapsed.ElapsedMilliseconds -lt $TimeoutMilliseconds)
    return $null
}

# Leaves the input, focus, geometry and surface evidence a band-pixel failure
# needs for diagnosis; the baseline capture sits outside the alert try/catch,
# so without this a failing capture produces no artifact at all.
function Save-BandSurfaceEvidence($Element, $Edit, $Band, $Bounds, $UniformColor, $Stem) {
    $client = $Element.Current.BoundingRectangle
    Set-Content -Path (Join-Path $evidence "$Stem.txt") -Value @(
        "band-rect: X=$([math]::Round($Bounds.X, 1)) Y=$([math]::Round($Bounds.Y, 1)) W=$([math]::Round($Bounds.Width, 1)) H=$([math]::Round($Bounds.Height, 1))",
        "client-rect: X=$([math]::Round($client.X, 1)) Y=$([math]::Round($client.Y, 1)) W=$([math]::Round($client.Width, 1)) H=$([math]::Round($client.Height, 1))",
        "cap-height: $([math]::Floor($client.Height * 0.35))",
        "edit-value: '$(Read-Value $Edit)'",
        "edit-focused: $($Edit.Current.HasKeyboardFocus)",
        "band-focused: $($Band.Current.HasKeyboardFocus)",
        "band-focusable: $($Band.Current.IsKeyboardFocusable)",
        "last-uniform-color: $UniformColor"
    )
    Save-Tree $Element (Join-Path $evidence "$Stem-tree.txt") > $null
}

# Baselines the band from settled pixels: two consecutive captures must agree.
# One solid-color frame right after the shrink is the redirected surface
# lagging the app, so it retries inside the same budget the scroll phase
# already used, and only fails once the budget is spent. A surface that truly
# never renders is still a hard stop, now with the evidence saved.
function Get-SettledRegionHash($Hwnd, $Bounds, $Edit, $Band, $Element, $Stem) {
    $top = $null
    $uniformColor = $null
    for ($attempt = 0; $attempt -lt 15; $attempt++) {
        try {
            $next = Get-RegionHash $Hwnd $Bounds
        } catch [System.InvalidOperationException] {
            if ($_.Exception.Message -notlike '*single color*') { throw }
            $uniformColor = [GpuiTestWindows]::LastUniformColor
            $top = $null
            Start-Sleep -Milliseconds 200
            continue
        }
        if ($null -ne $top -and $next -eq $top) { return $top }
        $top = $next
        Start-Sleep -Milliseconds 200
    }
    Save-BandSurfaceEvidence $Element $Edit $Band $Bounds $uniformColor "$Stem-band-surface"
    throw "The $Stem validation band never settled to stable pixels in 15 captures (last single color $uniformColor), so its scrolled pixels could not be told apart from animation. Evidence: $Stem-band-surface.txt"
}

function Named-Control($Window, [string]$Name) {
    $condition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
    $Window.FindFirst($scope::Descendants, $condition)
}

function Window-For($Process, [string]$Title) {
    $window = [GpuiTestWindows]::Find($Process.Id, $Title)
    if ($window -ne [IntPtr]::Zero -and [GpuiTestWindows]::IsWindowVisible($window)) {
        $uia::FromHandle($window)
    }
}

function Window-ForPrefix($Process, [string]$Prefix) {
    $window = [GpuiTestWindows]::FindPrefix($Process.Id, $Prefix)
    if ($window -ne [IntPtr]::Zero -and [GpuiTestWindows]::IsWindowVisible($window)) {
        $uia::FromHandle($window)
    }
}

function Invoke-Control($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

# A popup disables its owner's routed controls and removes their actions while it
# is open. Closing it restores them on a later event-loop turn through a deferred
# UIA update, so the popup HWND disappearing does not mean the owner control is
# invokable again. Wait for the exact capability the next call uses instead of
# retrying the invocation itself. A stale element is only treated as "not ready
# yet"; every other failure still surfaces with the observed control and patterns.
function Wait-Invokable($Window, [string]$Name, [int]$TimeoutMilliseconds = 5000) {
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    $observed = "no '$Name' control was found"
    do {
        $element = $null
        try {
            $element = Named-Control $Window $Name
            if ($element) {
                $enabled = $element.Current.IsEnabled
                $patterns = @($element.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName })
                $observed = "ControlType=$($element.Current.ControlType.ProgrammaticName) name='$($element.Current.Name)' enabled=$enabled patterns=[$($patterns -join ', ')]"
                $pattern = $null
                if ($enabled -and $element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
                    return $element
                }
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            $observed = "the '$Name' element went stale (ElementNotAvailableException)"
        }
        Start-Sleep -Milliseconds 120
    } while ($elapsed.ElapsedMilliseconds -lt $TimeoutMilliseconds)
    throw "The '$Name' control did not become enabled with InvokePattern within $TimeoutMilliseconds ms; last observed: $observed."
}

function Open-Popup([scriptblock]$Find, [string]$ErrorText) {
    $button = Wait-Value $Find $ErrorText
    $button.SetFocus()
    Wait-Value { $button.Current.HasKeyboardFocus } "The '$($button.Current.Name)' opener did not take keyboard focus." > $null
    Invoke-Control $button
    $button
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

# A physical key goes to the foreground window, and a posted key still belongs
# to the focused control, so settle the foreground before a keyboard witness.
# SetForegroundWindow is best effort: a hosted session without an interactive
# desktop has no foreground window, which is recorded rather than mistaken for
# a passing check. UIA focus is asserted after every key in either case.
function Confirm-KeyTargetForeground([IntPtr]$Hwnd) {
    if ([GpuiTestWindows]::GetForegroundWindow() -ne $Hwnd) {
        [void][GpuiTestWindows]::SetForegroundWindow($Hwnd)
        $elapsed = [Diagnostics.Stopwatch]::StartNew()
        while ($elapsed.ElapsedMilliseconds -lt 2000 -and [GpuiTestWindows]::GetForegroundWindow() -ne $Hwnd) {
            Start-Sleep -Milliseconds 100
        }
    }
    $foreground = [GpuiTestWindows]::GetForegroundWindow()
    if ($foreground -eq $Hwnd) { return }
    if ($foreground -eq [IntPtr]::Zero) {
        'NOTE no foreground window in this session; keys are posted to the launcher HWND and UIA focus is asserted after each transition.'
        return
    }
    # Directed WM_KEYDOWN does not depend on foreground ownership, so a session
    # that refuses the foreground request is recorded instead of failing an
    # otherwise real focus transition.
    "NOTE foreground window $foreground is not the launcher $Hwnd; keys are posted directly to the launcher and UIA focus is asserted after each transition."
}

function Find-Control($Root, [string]$Name, [string]$TypeName) {
    if ($null -eq $Root) { return }
    $nodes = $Root.FindAll($scope::Descendants, $everything)
    if ($null -eq $nodes) { return }
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        $item = $nodes.Item($i)
        if ($null -eq $item) { continue }
        try {
            $current = $item.Current
            if ($null -eq $current) { continue }
            if ($current.Name -ne $Name) { continue }
            if ($TypeName) {
                $controlType = $current.ControlType
                if ($null -eq $controlType -or $controlType.ProgrammaticName -ne ('ControlType.' + $TypeName)) { continue }
            }
            return $item
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            continue
        }
    }
}

function Find-ControlPrefix($Root, [string]$Prefix, [string]$TypeName) {
    if ($null -eq $Root) { return }
    $nodes = $Root.FindAll($scope::Descendants, $everything)
    if ($null -eq $nodes) { return }
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        $item = $nodes.Item($i)
        if ($null -eq $item) { continue }
        try {
            $current = $item.Current
            $name = $current.Name
            if ($null -eq $name) { continue }
            if (!$name.StartsWith($Prefix, [System.StringComparison]::Ordinal)) { continue }
            if ($TypeName) {
                $controlType = $current.ControlType
                if ($null -eq $controlType -or $controlType.ProgrammaticName -ne ('ControlType.' + $TypeName)) { continue }
            }
            return $item
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            continue
        }
    }
}

function Find-Tab($Root, [string]$Name) {
    $item = Find-Control $Root $Name 'TabItem'
    if (!$item) { $item = Find-Control $Root $Name 'Tab' }
    $item
}

function Select-Surface($Main, [string]$Name) {
    Select-Control (Wait-Value {
        $tab = Find-Tab $Main $Name
        if ($tab -and $tab.Current.IsEnabled) { $tab }
    } "The $Name surface tab is unavailable.")
    Start-Sleep -Milliseconds 150
}

function Select-DetailTab($Main, [string]$Name) {
    Select-Control (Wait-Value {
        $tab = Find-Tab $Main $Name
        if ($tab -and $tab.Current.IsEnabled) { $tab }
    } "The $Name detail tab is unavailable.")
    Start-Sleep -Milliseconds 150
}

function Get-OwnedPopup($Process, $Main, [string]$Title, [string]$Kind, $RoutedControl) {
    $popup = Wait-Value { Window-For $Process $Title } "Opening $Kind did not create a window titled '$Title'."
    $mainHwnd = [IntPtr]::new($Main.Current.NativeWindowHandle)
    $hwnd = [IntPtr]::new($popup.Current.NativeWindowHandle)
    if ($hwnd -eq [IntPtr]::Zero) { throw "$Kind has no native window handle." }
    if ($hwnd -eq $mainHwnd) { throw "$Kind reuses the launcher HWND instead of a distinct popup HWND." }
    $owner = [GpuiTestWindows]::Owner($hwnd)
    if ($owner -ne $mainHwnd) { throw "$Kind owner HWND $owner is not the launcher HWND $mainHwnd." }
    if ([GpuiTestWindows]::IsWindowEnabled($mainHwnd)) { throw "$Kind left the launcher HWND enabled." }
    if (![GpuiTestWindows]::IsWindowEnabled($hwnd)) { throw "$Kind popup HWND is disabled." }
    if (!$popup.Current.IsEnabled) { throw "$Kind does not expose an enabled UIA root." }
    $controlName = $RoutedControl.Current.Name
    Wait-Value { if (-not $RoutedControl.Current.IsEnabled) { $true } } "$Kind did not disable its routed owner control '$controlName' while the popup was open." > $null
    $mainTitle = [GpuiTestWindows]::Title($mainHwnd)
    $titles = @([GpuiTestWindows]::VisibleTitles($Process.Id) | Where-Object { $_ -ne $mainTitle })
    if ($titles.Count -ne 1 -or $titles[0] -ne $Title) {
        throw "$Kind should own exactly one popup window; visible windows: $($titles -join ' | ')"
    }
    [pscustomobject]@{
        Element = $popup
        Title = $Title
        Hwnd = $hwnd
        MainHwnd = $mainHwnd
        OwnerUiaRootEnabled = $Main.Current.IsEnabled
        OwnerRoutedControl = $RoutedControl
        OwnerRoutedControlName = $controlName
    }
}

function Find-DismissControl($Opened, [string[]]$Dismiss) {
    foreach ($name in $Dismiss) {
        $candidate = Find-Control $Opened.Element $name 'Button'
        if ($candidate -and $candidate.Current.IsEnabled) { return $candidate }
    }
}

function Step-PopupRoute($Opened, [string[]]$Dismiss, [string]$Route) {
    switch ($Route) {
        'escape' {
            $button = Find-DismissControl $Opened $Dismiss
            if ($button) { try { $button.SetFocus() } catch { } }
            [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x1B)
        }
        'dismiss' {
            $button = Wait-Value { Find-DismissControl $Opened $Dismiss } "Missing an enabled $($Dismiss -join '/') control in $($Opened.Title)."
            Invoke-Control $button
        }
        'wm-close' {
            [GpuiTestWindows]::Close($Opened.Hwnd)
        }
        default { throw "Unknown popup close route $Route." }
    }
}

function Wait-PopupGone($Opened, [int]$Seconds = 6) {
    $deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
    while ([DateTime]::UtcNow -lt $deadline) {
        if (![GpuiTestWindows]::IsWindow($Opened.Hwnd)) { return $true }
        Start-Sleep -Milliseconds 200
    }
    return ![GpuiTestWindows]::IsWindow($Opened.Hwnd)
}

# Some dialogs stage their dismissal: the first press leaves the edit stage and
# returns the dialog to its list, and only the second press closes it. The
# requested route is retried on its own before the row fails.
function Invoke-PopupClose($Opened, [string[]]$Dismiss, [string]$Route) {
    $attempts = 0
    while ($attempts -lt 3) {
        if (![GpuiTestWindows]::IsWindow($Opened.Hwnd)) { break }
        $attempts++
        Step-PopupRoute $Opened $Dismiss $Route
        if (Wait-PopupGone $Opened) { break }
        $Opened.Element = $uia::FromHandle($Opened.Hwnd)
    }
    if ([GpuiTestWindows]::IsWindow($Opened.Hwnd)) {
        throw "$($Opened.Title) stayed open after $attempts $Route attempts."
    }
    [pscustomobject]@{ Route = $Route; Attempts = $attempts }
}

function Test-PopupReleased($Process, $Main, $Opened, [string]$Kind, [string]$Route) {
    if ([GpuiTestWindows]::IsWindow($Opened.Hwnd)) { throw "$Kind popup HWND survived $Route." }
    $leftover = Window-For $Process $Opened.Title
    if ($null -ne $leftover) { throw "$Kind left a window titled '$($Opened.Title)' after $Route." }
    if (![GpuiTestWindows]::IsWindowEnabled($Opened.MainHwnd)) { throw "$Kind did not re-enable the launcher after $Route." }
    if (!$Main.Current.IsEnabled) { throw "$Kind left the launcher marked disabled in UIA after $Route." }
    $controlName = $Opened.OwnerRoutedControlName
    $ownerEnabled = Wait-Value { if ($Opened.OwnerRoutedControl.Current.IsEnabled) { $true } } "$Kind left the routed owner control '$controlName' disabled after $Route."
    $focusRestored = Wait-Value { if ($Opened.OwnerRoutedControl.Current.HasKeyboardFocus) { $true } } "$Kind did not restore keyboard focus to '$controlName' after $Route."
    $foreground = [GpuiTestWindows]::GetForegroundWindow() -eq $Opened.MainHwnd
    [pscustomobject]@{ Foreground = $foreground; Focus = $focusRestored; OwnerControlEnabled = $ownerEnabled }
}

# CDESK-133: the folder dialog stages Escape. The first press cancels the name
# stage back to the folder list and returns focus to the New folder opener;
# only the second press closes the dialog. Invoke-PopupClose's retry would hide
# that, so each press is asserted on its own. The rejected create runs at the
# dialog's minimum size: the name value and focus must survive it, and the
# pinned alert band must stay visible above the footer.
function Invoke-FolderEscapeWitness($Opened) {
    $alertText = 'Enter a folder name from 1 to 80 characters without control characters.'
    Wait-Value {
        $button = Find-Control $Opened.Element 'Create folder' 'Button'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The folder name stage did not expose an enabled Create folder control.' > $null
    $name = Wait-Value {
        $edit = Find-Control $Opened.Element 'Folder name' 'Edit'
        if ($edit -and $edit.Current.HasKeyboardFocus) { $edit }
    } 'The folder name stage did not expose a focused name edit.'

    $invalid = 'x' * 81
    Set-Value $name $invalid
    Wait-Value {
        $edit = Find-Control $Opened.Element 'Folder name' 'Edit'
        $edit -and (Read-Value $edit) -eq $invalid
    } 'The invalid folder name did not reach the form.' > $null

    # Collapse the dialog so validation, the name and the footer are observed in
    # the smallest client the native child allows at this DPI.
    $natural = $Opened.Element.Current.BoundingRectangle
    if (![GpuiTestWindows]::ShrinkToMinimum($Opened.Hwnd)) { throw 'The folders window refused the minimum-size request.' }
    $minimum = Wait-Value {
        $client = $Opened.Element.Current.BoundingRectangle
        if ($client.Width -lt $natural.Width -and $client.Height -lt $natural.Height) { $client }
    } 'The folders window did not shrink to a smaller client.'

    $name = Wait-Value {
        $edit = Find-Control $Opened.Element 'Folder name' 'Edit'
        if ($edit -and $edit.Current.BoundingRectangle.Height -gt 0) { $edit }
    } 'The folder name disappeared at the minimum size.'
    $name.SetFocus()
    Wait-Value { $name.Current.HasKeyboardFocus } 'UIA focus did not reach the folder name at the minimum size.' > $null
    [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x0D)
    try {
        $alert = Wait-Value {
            $found = @()
            $close = $null
            $nodes = $Opened.Element.FindAll($scope::Descendants, $everything)
            for ($i = 0; $i -lt $nodes.Count; $i++) {
                $node = $nodes.Item($i)
                if ($node.Current.ControlType.ProgrammaticName -eq 'ControlType.Button' -and $node.Current.Name -eq 'Close') {
                    if ($null -eq $close -or $node.Current.BoundingRectangle.Top -gt $close.Current.BoundingRectangle.Top) { $close = $node }
                    continue
                }
                # AccessKit maps Role::Alert to the UIA Text control type
                # (accesskit_windows node.rs), so the role is matched by name.
                if ($node.Current.ControlType.ProgrammaticName -ne 'ControlType.Text') { continue }
                if ($node.Current.Name -ne $alertText) { continue }
                $found += $node
            }
            if ($found.Count -ne 1 -or $null -eq $close) { return $false }
            $bounds = $found[0].Current.BoundingRectangle
            $client = $Opened.Element.Current.BoundingRectangle
            $edit = Find-Control $Opened.Element 'Folder name' 'Edit'
            if ($bounds.IsEmpty -or !$edit -or $edit.Current.BoundingRectangle.Height -le 0) { return $false }
            if (!$client.Contains($bounds) -or !$client.Contains($edit.Current.BoundingRectangle)) { return $false }
            if (!$client.Contains($close.Current.BoundingRectangle)) { return $false }
            if ($edit.Current.BoundingRectangle.Bottom -gt $bounds.Top) { return $false }
            if ($bounds.Bottom -gt $close.Current.BoundingRectangle.Top) { return $false }
            $found[0]
        } 'The rejected folder create did not pin exactly one alert above the footer.'
    } catch {
        Save-Tree $Opened.Element (Join-Path $evidence 'windows-folders-alert-tree.txt') > $null
        throw
    }
    $name = Wait-Value {
        $edit = Find-Control $Opened.Element 'Folder name' 'Edit'
        if ($edit -and $edit.Current.HasKeyboardFocus -and $edit.Current.BoundingRectangle.Height -gt 0 -and (Read-Value $edit) -eq $invalid) { $edit }
    } 'The rejected folder create moved focus off the folder name or lost its value.'

    # The band scrolls from the keyboard only when its text overflows the cap.
    # Observe the band's own pixels: a capped band must move on End, return on
    # Home and move again on PageDown, and all of it must keep the band focused.
    if (!$alert.Current.IsKeyboardFocusable) { throw 'The folder validation band is not keyboard-focusable in UIA.' }
    $alert.SetFocus()
    Wait-Value { $alert.Current.HasKeyboardFocus } 'The folder validation band did not take keyboard focus.' > $null
    $bandBounds = $alert.Current.BoundingRectangle
    # Use a settled baseline so neither a focus-outline repaint nor one stale
    # redirected frame after the shrink can read as a scroll or fail the job.
    $top = Get-SettledRegionHash $Opened.Hwnd $bandBounds $name $alert $Opened.Element 'windows-folders'
    [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x23)
    $end = Wait-RegionChange $Opened.Hwnd $bandBounds $top
    if ($null -eq $end) {
        $client = $Opened.Element.Current.BoundingRectangle
        if ($bandBounds.Height -ge ([math]::Floor($client.Height * 0.35) - 2)) {
            throw 'The folder validation band spans the 35% cap but End did not scroll it.'
        }
        $band = 'uncapped'
    } else {
        if (!$alert.Current.HasKeyboardFocus) { throw 'End moved keyboard focus off the folder validation band.' }
        [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x24)
        $homeTop = Wait-RegionChange $Opened.Hwnd $bandBounds $end
        if ($null -eq $homeTop -or $homeTop -ne $top) { throw 'Home did not restore the folder validation band to its initial pixels.' }
        [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x22)
        if ($null -eq (Wait-RegionChange $Opened.Hwnd $bandBounds $homeTop)) { throw 'PageDown did not scroll the folder validation band.' }
        if (!$alert.Current.HasKeyboardFocus) { throw 'PageDown moved keyboard focus off the folder validation band.' }
        $band = 'scrolled'
    }
    $name.SetFocus()
    Wait-Value { $name.Current.HasKeyboardFocus } 'Focus did not return to the folder name after the band check.' > $null

    [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x1B)
    Wait-Value {
        if (![GpuiTestWindows]::IsWindow($Opened.Hwnd)) { throw 'The first Escape closed the folder dialog instead of returning to its list.' }
        $Opened.Element = $uia::FromHandle($Opened.Hwnd)
        if ((-not (Find-Control $Opened.Element 'Folder name' 'Edit')) -and (Find-Control $Opened.Element 'New folder' 'Button')) { $true }
    } 'The first Escape did not return the folder dialog to its list.' > $null
    Wait-Value {
        $button = Find-Control $Opened.Element 'New folder' 'Button'
        if ($button -and $button.Current.HasKeyboardFocus) { $button }
    } 'The first Escape did not focus the New folder opener.' > $null

    [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x1B)
    if (!(Wait-PopupGone $Opened)) { throw 'The second Escape did not close the folder dialog.' }
    [pscustomobject]@{
        Route = 'escape'
        Attempts = 2
        Minimum = '{0}x{1}' -f [int]$minimum.Width, [int]$minimum.Height
        Band = $band
        BandHeight = [int]$bandBounds.Height
    }
}

# CDESK-133: the launch targets dialog stages Escape the same way. A rejected
# save must keep one pinned alert above the footer with the address focused, the
# first Escape must return the editor to the list and focus Add destination, and
# only the second Escape may close the dialog. The rejected save runs at the
# dialog's minimum size: the address value and focus must survive it, and an
# alert band that is capped at 35% of the body must scroll from the keyboard.
function Invoke-TargetsEscapeWitness($Opened) {
    $alertText = 'Enter a DNS name, IPv4 address, or bracketed IPv6 address. A port must be from 1 to 65535.'
    Invoke-Control (Wait-Value {
        $button = Find-Control $Opened.Element 'Add destination' 'Button'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The targets list did not expose an enabled Add destination control.')
    Wait-Value {
        $edit = Find-Control $Opened.Element 'Destination name' 'Edit'
        if ($edit -and $edit.Current.HasKeyboardFocus) { $edit }
    } 'Add destination did not open the editor with its name focused.' > $null

    $name = Find-Control $Opened.Element 'Destination name' 'Edit'
    Set-Value $name 'Targets witness'
    Wait-Value {
        $edit = Find-Control $Opened.Element 'Destination name' 'Edit'
        $edit -and (Read-Value $edit) -eq 'Targets witness'
    } 'The destination name did not reach the form.' > $null
    $address = Find-Control $Opened.Element 'Server address' 'Edit'
    Set-Value $address 'bad:99999'
    Wait-Value {
        $edit = Find-Control $Opened.Element 'Server address' 'Edit'
        $edit -and (Read-Value $edit) -eq 'bad:99999'
    } 'The invalid server address did not reach the form.' > $null

    # Collapse the dialog so validation, the address and the footer are observed
    # in the smallest client the native child allows at this DPI.
    $natural = $Opened.Element.Current.BoundingRectangle
    if (![GpuiTestWindows]::ShrinkToMinimum($Opened.Hwnd)) { throw 'The targets window refused the minimum-size request.' }
    $minimum = Wait-Value {
        $client = $Opened.Element.Current.BoundingRectangle
        if ($client.Width -lt $natural.Width -and $client.Height -lt $natural.Height) { $client }
    } 'The targets window did not shrink to a smaller client.'

    $address = Wait-Value {
        $edit = Find-Control $Opened.Element 'Server address' 'Edit'
        if ($edit -and $edit.Current.BoundingRectangle.Height -gt 0) { $edit }
    } 'The server address disappeared at the minimum size.'
    $address.SetFocus()
    Wait-Value { $address.Current.HasKeyboardFocus } 'UIA focus did not reach the server address at the minimum size.' > $null
    [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x0D)
    try {
        $alert = Wait-Value {
            $found = @()
            $nodes = $Opened.Element.FindAll($scope::Descendants, $everything)
            for ($i = 0; $i -lt $nodes.Count; $i++) {
                $node = $nodes.Item($i)
                # AccessKit maps Role::Alert to the UIA Text control type
                # (accesskit_windows node.rs), so the role is matched by name.
                if ($node.Current.ControlType.ProgrammaticName -ne 'ControlType.Text') { continue }
                if ($node.Current.Name -ne $alertText) { continue }
                $found += $node
            }
            if ($found.Count -ne 1) { return $false }
            $bounds = $found[0].Current.BoundingRectangle
            $client = $Opened.Element.Current.BoundingRectangle
            $save = Find-Control $Opened.Element 'Save destination' 'Button'
            if ($bounds.IsEmpty -or !$save -or !$client.Contains($bounds)) { return $false }
            if (!$client.Contains($save.Current.BoundingRectangle)) { return $false }
            if ($bounds.Bottom -gt $save.Current.BoundingRectangle.Top) { return $false }
            $found[0]
        } 'The rejected target save did not pin exactly one alert above the footer.'
    } catch {
        Save-Tree $Opened.Element (Join-Path $evidence 'windows-targets-alert-tree.txt') > $null
        throw
    }
    $address = Wait-Value {
        $edit = Find-Control $Opened.Element 'Server address' 'Edit'
        if ($edit -and $edit.Current.HasKeyboardFocus -and $edit.Current.BoundingRectangle.Height -gt 0 -and (Read-Value $edit) -eq 'bad:99999') { $edit }
    } 'The rejected save moved focus off the server address or lost its value.'

    # The band scrolls from the keyboard only when its text overflows the cap.
    # Observe the band's own pixels: a capped band must move on End, return on
    # Home and move again on PageDown, and all of it must keep the band focused.
    if (!$alert.Current.IsKeyboardFocusable) { throw 'The validation band is not keyboard-focusable in UIA.' }
    $alert.SetFocus()
    Wait-Value { $alert.Current.HasKeyboardFocus } 'The validation band did not take keyboard focus.' > $null
    $bandBounds = $alert.Current.BoundingRectangle
    # Use a settled baseline so neither a focus-outline repaint nor one stale
    # redirected frame after the shrink can read as a scroll or fail the job.
    $top = Get-SettledRegionHash $Opened.Hwnd $bandBounds $address $alert $Opened.Element 'windows-targets'
    [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x23)
    $end = Wait-RegionChange $Opened.Hwnd $bandBounds $top
    if ($null -eq $end) {
        $client = $Opened.Element.Current.BoundingRectangle
        if ($bandBounds.Height -ge ([math]::Floor($client.Height * 0.35) - 2)) {
            throw 'The validation band spans the 35% cap but End did not scroll it.'
        }
        $band = 'uncapped'
    } else {
        if (!$alert.Current.HasKeyboardFocus) { throw 'End moved keyboard focus off the validation band.' }
        [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x24)
        $homeTop = Wait-RegionChange $Opened.Hwnd $bandBounds $end
        if ($null -eq $homeTop -or $homeTop -ne $top) { throw 'Home did not restore the validation band to its initial pixels.' }
        [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x22)
        if ($null -eq (Wait-RegionChange $Opened.Hwnd $bandBounds $homeTop)) { throw 'PageDown did not scroll the validation band.' }
        if (!$alert.Current.HasKeyboardFocus) { throw 'PageDown moved keyboard focus off the validation band.' }
        $band = 'scrolled'
    }
    $address.SetFocus()
    Wait-Value { $address.Current.HasKeyboardFocus } 'Focus did not return to the server address after the band check.' > $null

    [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x1B)
    Wait-Value {
        if (![GpuiTestWindows]::IsWindow($Opened.Hwnd)) { throw 'The first Escape closed the targets dialog instead of returning to its list.' }
        $Opened.Element = $uia::FromHandle($Opened.Hwnd)
        if ((-not (Find-Control $Opened.Element 'Destination name' 'Edit')) -and (Find-Control $Opened.Element 'Add destination' 'Button')) { $true }
    } 'The first Escape did not return the targets dialog to its list.' > $null
    Wait-Value {
        $button = Find-Control $Opened.Element 'Add destination' 'Button'
        if ($button -and $button.Current.HasKeyboardFocus) { $button }
    } 'The first Escape did not focus the Add destination opener.' > $null

    [GpuiTestWindows]::PressInWindow($Opened.Hwnd, 0x1B)
    if (!(Wait-PopupGone $Opened)) { throw 'The second Escape did not close the targets dialog.' }
    [pscustomobject]@{
        Route = 'escape'
        Attempts = 2
        Minimum = '{0}x{1}' -f [int]$minimum.Width, [int]$minimum.Height
        Band = $band
        BandHeight = [int]$bandBounds.Height
    }
}

function Save-Tree($Element, [string]$Path) {
    $nodes = $Element.FindAll($scope::Descendants, $everything)
    $lines = for ($i = 0; $i -lt $nodes.Count; $i++) {
        $item = $nodes.Item($i)
        $names = @($item.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName })
        '{0} | {1} | enabled={2} | {3}' -f $item.Current.ControlType.ProgrammaticName, $item.Current.Name, $item.Current.IsEnabled, ($names -join ', ')
    }
    $lines | Set-Content -Encoding utf8 $Path
    $nodes.Count
}

$exe = (Resolve-Path -LiteralPath $Executable).Path
$evidence = [IO.Path]::GetFullPath($EvidenceDirectory)
[IO.Directory]::CreateDirectory($evidence) > $null
$private = Join-Path $evidence ('private-' + [Guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($private) > $null
$start = [Diagnostics.ProcessStartInfo]::new($exe)
$start.UseShellExecute = $false
$start.Environment['TEMP'] = $private
$start.Environment['TMP'] = $private
$ready = Join-Path $evidence ('first-frame-' + [Guid]::NewGuid().ToString('N') + '.txt')
# ProcessStartInfo.ArgumentList does not exist under Windows PowerShell 5.1, so
# build a quoted command line and let the child parse it through the CRT rules.
$start.Arguments = '--comparison-review --ready-file "{0}"' -f ($ready -replace '"', '\"')
Write-Cdesk33Stage 'prereq-launcher-ready' 'started'
$process = [Diagnostics.Process]::Start($start)
try {
    $main = Wait-Value {
        if ($process.HasExited) { throw "GPUI exited before UIA inspection with code $($process.ExitCode)." }
        # Process.MainWindowHandle can return an unrelated top-level window such as
        # the UAC input-indicator overlay, so select the launcher by its title.
        Window-ForPrefix $process 'Carbon Desktop'
    } 'GPUI main window unavailable.'
    $search = Wait-Value { Named-Control $main 'Find an instance' } 'GPUI app controls are missing from UIA.'
    $mainCount = Save-Tree $main (Join-Path $evidence 'windows-main-tree.txt')
    if ($mainCount -lt 100) { throw "Expected the disposable library semantics in UIA, got $mainCount descendants." }
    Write-Cdesk33Stage 'prereq-launcher-ready' 'completed'
    if ($ExerciseKeyboardAccelerator) {
        $hwnd = [IntPtr]::new($main.Current.NativeWindowHandle)
        if ([GpuiTestWindows]::GetForegroundWindow() -ne $hwnd) { throw 'Keyboard regression needs the disposable launcher in the foreground.' }
        [GpuiTestWindows]::Press(0x46, $true)
        foreach ($digit in @(0x30, 0x39, 0x39)) {
            Start-Sleep -Milliseconds 60
            if ([GpuiTestWindows]::GetForegroundWindow() -ne $hwnd) { throw 'Disposable launcher lost foreground during keyboard input.' }
            [GpuiTestWindows]::Press($digit, $false)
        }
        Wait-Value { (Read-Value $search) -eq '099' } "Ctrl+F did not preserve the first search character." > $null
        Set-Value $search ''
        'PASS Ctrl+F followed by physical 099 reached the live search input.'
    }
    Write-Cdesk33Stage 'prereq-search-selection' 'started'
    $search.SetFocus()
    Wait-Value { $search.Current.HasKeyboardFocus } 'UIA focus did not reach the search field.' > $null
    Set-Value $search '099'
    Wait-Value { (Read-Value $search) -eq '099' } 'UIA value update did not change the search input.' > $null
    $filtered = Wait-Value { Named-Control $main 'Review instance 099, Vanilla 24w14a' } 'Filtered profile could not be located.'
    if (Named-Control $main 'Review instance 098, Vanilla 1.20.4') { throw 'Search retained a nonmatching result.' }
    Select-Control $filtered
    Wait-Value { Named-Control $main 'Review instance 099' } 'UIA selection did not update the instance detail.' > $null
    $selected = $filtered.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected
    if (!$selected) { throw 'The selected profile state was not exposed.' }
    foreach ($detail in @('Installation details', 'Minecraft: 24w14a', 'Game files: Awaiting installation')) {
        Wait-Value { Named-Control $main $detail } "Missing installation detail '$detail'." > $null
    }
    Select-Control (Wait-Value { Named-Control $main 'Settings' } 'Missing instance Settings tab.')
    foreach ($detail in @(
        'Instance settings',
        'Minecraft version: 24w14a',
        'Maximum memory: 2048 MiB',
        ('Starting window: 1280 {0} 720' -f [char]0x00D7),
        'Files'
    )) {
        Wait-Value { Named-Control $main $detail } "Missing instance setting '$detail'." > $null
    }
    Select-Control (Wait-Value { Named-Control $main 'Overview' } 'Missing Overview tab.')
    'PASS Selected instance exposes installation details and the configured version, memory and window size.'
    Write-Cdesk33Stage 'prereq-search-selection' 'completed'
    Write-Cdesk33Stage 'prereq-create-dialog' 'started'
    $new = Wait-Value {
        $action = Named-Control $main 'New instance'
        if (!$action) { $action = Named-Control $main '+  New instance' }
        $action
    } 'Missing New instance action.'
    $newName = $new.Current.Name
    # Create in Worlds with no local saves, as on a first run.
    Invoke-Control (Wait-Value { Named-Control $main 'App settings' } 'Missing App settings.')
    $modeDialog = Wait-Value { Window-For $process 'App settings' } 'Missing library mode dialog.'
    $worlds = Find-Control $modeDialog 'Worlds' 'RadioButton'
    Select-Control $worlds
    Wait-Value { $worlds.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected } 'Worlds mode was not selected.' > $null
    Invoke-Control (Named-Control $modeDialog 'Close')
    Wait-Value { $null -eq (Window-For $process 'App settings') } 'Library mode dialog did not close.' > $null
    Invoke-Control (Wait-Value {
        $action = Named-Control $main $newName
        if ($action -and $action.Current.IsEnabled) { $action }
    } 'New instance is unavailable after the switch to Worlds.')
    $modal = Wait-Value { Window-For $process 'New vanilla instance' } 'UIA did not open the actual create window.'
    $name = Wait-Value { Named-Control $modal 'Instance name' } 'Missing name edit in the dialog.'
    $modalCount = Save-Tree $modal (Join-Path $evidence 'windows-dialog-tree.txt')
    if ($main.Current.NativeWindowHandle -eq $modal.Current.NativeWindowHandle) { throw 'Expected a separate dialog HWND.' }
    if (!(Named-Control $modal 'Minecraft version')) { throw 'Missing Minecraft version heading in Create.' }
    foreach ($field in @('Maximum memory (MiB)', 'Window width', 'Window height')) {
        $element = Named-Control $modal $field
        if (!$element -or !(Read-Value $element)) { throw "Missing editable dialog field $field." }
    }
    $version = Named-Control $modal '26.3'
    $version.SetFocus()
    Wait-Value { $version.Current.HasKeyboardFocus } 'UIA focus did not reach the editor version choice.' > $null
    $save = Named-Control $modal 'Create instance'
    $originalSize = $modal.Current.BoundingRectangle
    if (![GpuiTestWindows]::ShrinkToMinimum([IntPtr]::new($modal.Current.NativeWindowHandle))) {
        throw 'Could not resize the Create window.'
    }
    Wait-Value {
        $size = $modal.Current.BoundingRectangle
        $size.Width -lt $originalSize.Width -and $size.Height -lt $originalSize.Height
    } 'The Create window did not reach a compact size.' > $null
    $heightField = Wait-Value { Named-Control $modal 'Window height' } 'Window height is missing at the compact size.'
    $validHeight = Read-Value $heightField
    $compactClient = $modal.Current.BoundingRectangle
    $beforeReveal = $heightField.Current.BoundingRectangle
    $visibleBeforeReveal = !$beforeReveal.IsEmpty -and $compactClient.Contains($beforeReveal)
    $heightField.SetFocus()
    # Focusing the field is the app's reveal path. Require the field itself (not
    # just a nonzero UIA height) to end up fully inside the client above the
    # footer, and only call that a scroll when it was not already visible.
    $createReveal = Wait-Value {
        if (!$heightField.Current.HasKeyboardFocus) { return $false }
        $field = $heightField.Current.BoundingRectangle
        if ($field.IsEmpty -or !$compactClient.Contains($field)) { return $false }
        if ($field.Bottom -gt $save.Current.BoundingRectangle.Top) { return $false }
        if ($visibleBeforeReveal) { 'already-visible' } else { 'scrolled-into-view' }
    } 'Window height did not scroll fully into view above the footer.'
    $fieldHeight = $heightField.Current.BoundingRectangle.Height
    Set-Value $heightField 'invalid'
    Wait-Value { (Read-Value $heightField) -eq 'invalid' } 'The invalid height did not reach the form.' > $null
    [GpuiTestWindows]::PressInWindow([IntPtr]::new($modal.Current.NativeWindowHandle), 0x0D)
    $heightAlert = Wait-Value {
        $errorNode = Named-Control $modal 'Could not save this instance. Window height needs a whole number.'
        if (!$errorNode) { return $false }
        $field = $heightField.Current.BoundingRectangle
        $alert = $errorNode.Current.BoundingRectangle
        $client = $modal.Current.BoundingRectangle
        if (!$heightField.Current.HasKeyboardFocus -or (Read-Value $heightField) -ne 'invalid') { return $false }
        if ($field.IsEmpty -or !$client.Contains($field) -or $alert.IsEmpty -or !$client.Contains($alert)) { return $false }
        if ($field.Height -lt $fieldHeight) { return $false }
        if ($alert.Height -lt $save.Current.BoundingRectangle.Height) { return $false }
        if ($field.Bottom -gt $alert.Top -or $alert.Bottom -gt $save.Current.BoundingRectangle.Top) { return $false }
        $errorNode
    } 'Keyboard validation hid the focused height field, lost its value or its error.'
    $heightBand = $heightAlert.Current.BoundingRectangle
    $heightCap = [math]::Floor($modal.Current.BoundingRectangle.Height * 0.35)
    if ($heightBand.Height -ge ($heightCap - 2)) {
        if (!$heightAlert.Current.IsKeyboardFocusable) {
            throw "The Create validation band spans the $heightCap px cap but is not keyboard-focusable in UIA."
        }
        $heightAlert.SetFocus()
        Wait-Value { $heightAlert.Current.HasKeyboardFocus } 'The Create validation band did not take keyboard focus.' > $null
        $hwnd = [IntPtr]::new($modal.Current.NativeWindowHandle)
        $top = Get-SettledRegionHash $hwnd $heightBand $heightField $heightAlert $modal 'windows-create'
        [GpuiTestWindows]::PressInWindow($hwnd, 0x23)
        $end = Wait-RegionChange $hwnd $heightBand $top
        if ($null -eq $end) { throw 'The Create validation band spans the 35% cap but End did not scroll it.' }
        if (!$heightAlert.Current.HasKeyboardFocus) { throw 'End moved keyboard focus off the Create validation band.' }
        [GpuiTestWindows]::PressInWindow($hwnd, 0x24)
        $homeTop = Wait-RegionChange $hwnd $heightBand $end
        if ($null -eq $homeTop -or $homeTop -ne $top) { throw 'Home did not restore the Create validation band to its initial pixels.' }
        [GpuiTestWindows]::PressInWindow($hwnd, 0x22)
        if ($null -eq (Wait-RegionChange $hwnd $heightBand $homeTop)) { throw 'PageDown did not scroll the Create validation band.' }
        if (!$heightAlert.Current.HasKeyboardFocus) { throw 'PageDown moved keyboard focus off the Create validation band.' }
        $createBand = 'scrolled'
    } else {
        $createBand = 'uncapped'
    }
    $createBandHeight = [int]$heightBand.Height
    Set-Value $heightField $validHeight
    Wait-Value { (Read-Value $heightField) -eq $validHeight } 'Could not correct the rejected height.' > $null
    Invoke-Control $save
    Wait-Value {
        if ((Read-Value $heightField) -ne $validHeight) { return $false }
        $nodes = $modal.FindAll($scope::Descendants, $everything)
        for ($i = 0; $i -lt $nodes.Count; $i++) {
            $node = $nodes.Item($i).Current
            if ($node.Name -ne 'Could not save this instance. Use a profile name of 1 to 80 characters.') { continue }
            $alert = $node.BoundingRectangle
            $client = $modal.Current.BoundingRectangle
            if (!$alert.IsEmpty -and $alert.Height -ge $save.Current.BoundingRectangle.Height -and $client.Contains($alert) -and
                $alert.Bottom -le $save.Current.BoundingRectangle.Top) { $true; break }
        }
    } 'A rejected Create lost the corrected height or did not show the validation message above its compact footer.' > $null
    $name.SetFocus()
    Wait-Value { $name.Current.HasKeyboardFocus } 'UIA focus did not reach the instance name.' > $null
    Set-Value $name 'AccessKit verification fixture'
    Wait-Value { (Read-Value $name) -eq 'AccessKit verification fixture' } 'UIA edit did not reach the GPUI form.' > $null
    Invoke-Control $save
    Wait-Value { $null -eq (Window-For $process 'New vanilla instance') } 'The valid form did not close after saving.' > $null
    $activityBefore = Wait-Value { Find-ControlPrefix $main 'AccessKit verification fixture' 'StatusBar' } 'Create did not report the saved instance in Activity.'
    $completion = $activityBefore.Current.Name
    if ($completion -notlike '*Instance saved.*') { throw "Unexpected Create outcome '$completion'." }
    $modeFile = Get-ChildItem -LiteralPath $private -Recurse -File -Filter library-mode.json | Select-Object -First 1
    if ((Get-Content -LiteralPath $modeFile.FullName -Raw | ConvertFrom-Json).mode -ne 'worlds') {
        throw 'Saving the instance changed the preferred library mode before Show task.'
    }
    Invoke-Control (Wait-Value { Named-Control $main 'Show task' } 'Missing Show task for the created instance.')
    $workspace = Wait-Value { Find-Control $main 'AccessKit verification fixture' 'Group' } 'Show task did not open the created instance.'
    Wait-Value {
        $task = Named-Control $workspace 'Current instance task'
        $task -and $task.Current.HasKeyboardFocus -and $task.Current.BoundingRectangle.Width -gt 0 -and $task.Current.BoundingRectangle.Height -gt 0
    } 'The created instance task panel did not receive visible focus.' > $null
    Wait-Value { Named-Control $main "$completion Library switched to Instances mode." } 'Show task lost the completion message or mode change.' > $null
    if ((Get-Content -LiteralPath $modeFile.FullName -Raw | ConvertFrom-Json).mode -ne 'instances') {
        throw 'Show task did not persist the instance destination in this disposable library.'
    }
    'PASS Show task opened the saved instance from Worlds, focused its task and retained its completion message.'
    $profiles = Get-ChildItem -LiteralPath $private -Recurse -File -Filter profiles.json | Select-Object -First 1
    $saved = (Get-Content -LiteralPath $profiles.FullName -Raw | ConvertFrom-Json).profiles |
        Where-Object name -eq 'AccessKit verification fixture'
    if (@($saved).Count -ne 1) { throw 'No unique profile was persisted by the actual app action.' }
    Select-Control (Wait-Value { Named-Control $main 'Settings' } 'Missing instance settings.')
    # The default hosted flow has already opened the newly saved vanilla
    # instance. Check the two real dialogs and cancel both without saving.
    $profilesBeforeScopeCheck = (Get-FileHash -LiteralPath $profiles.FullName).Hash
    $cloneScope = 'The copy starts with these instance preferences. Saved worlds and other game files stay in the original instance.'
    $cloneScopeName = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $cloneScope)
    $cloneOpener = Open-Popup { Wait-Invokable $main 'Clone instance' } 'Missing the Clone instance action.'
    $cloneDialog = Get-OwnedPopup $process $main 'Clone instance' 'Profile(Clone)' $cloneOpener
    $scopeText = Wait-Value {
        $labels = $cloneDialog.Element.FindAll($scope::Descendants, $cloneScopeName)
        if ($labels.Count -gt 1) { throw 'Clone instance exposes duplicate scope guidance.' }
        if ($labels.Count -eq 1) { $labels.Item(0) }
    } 'Clone instance did not expose the full copy scope guidance.'
    if ($scopeText.Current.Name -cne $cloneScope -or
        $scopeText.Current.ControlType -ne [System.Windows.Automation.ControlType]::Text) {
        throw 'Clone instance copy scope guidance is not exposed as the expected UIA Text label.'
    }
    Invoke-PopupClose $cloneDialog @('Cancel') 'dismiss' > $null
    Test-PopupReleased $process $main $cloneDialog 'Profile(Clone)' 'dismiss' > $null
    'PASS Windows UIA Clone instance exposes exactly one copy scope Text label.'

    $editOpener = Open-Popup { Wait-Invokable $main 'Edit instance' } 'Missing the Edit instance action.'
    $editDialog = Get-OwnedPopup $process $main 'Edit instance' 'Profile(Edit)' $editOpener
    Wait-Value { Named-Control $editDialog.Element 'Minecraft version' } 'Edit instance form did not become available for the scope check.' > $null
    if ($editDialog.Element.FindAll($scope::Descendants, $cloneScopeName).Count -ne 0) {
        throw 'Edit instance unexpectedly exposes Clone copy scope guidance.'
    }
    Invoke-PopupClose $editDialog @('Cancel') 'dismiss' > $null
    Test-PopupReleased $process $main $editDialog 'Profile(Edit)' 'dismiss' > $null
    if ((Get-FileHash -LiteralPath $profiles.FullName).Hash -cne $profilesBeforeScopeCheck) {
        throw 'The cancelled Clone or Edit dialog changed the disposable profile index.'
    }
    'PASS Windows UIA Edit instance omits Clone copy scope guidance and both dialogs leave profiles unchanged.'

    function Open-IconPicker {
        Invoke-Control (Wait-Value {
            $button = Named-Control $main 'Change icon'
            if ($button -and $button.Current.IsEnabled) { $button }
        } 'Missing Change icon action.')
        Wait-Value { Window-For $process 'Choose instance icon' } 'Missing separate icon window.'
    }
    $picker = Open-IconPicker
    $hwnd = [IntPtr]::new($picker.Current.NativeWindowHandle)
    Wait-Value { (Named-Control $picker 'Meadow block').Current.HasKeyboardFocus } 'Default sprite did not receive focus.' > $null
    [GpuiTestWindows]::PressInWindow($hwnd, 0x27)
    Wait-Value { (Named-Control $picker 'Red fox').Current.HasKeyboardFocus -and (Named-Control $picker 'Preview: Red fox') } 'Right did not select and focus the next sprite.' > $null
    $cancel = Named-Control $picker 'Cancel'
    $cancel.SetFocus()
    Wait-Value { $cancel.Current.HasKeyboardFocus } 'Cancel did not receive focus.' > $null
    [GpuiTestWindows]::PressInWindow($hwnd, 0x23)
    [GpuiTestWindows]::PressInWindow($hwnd, 0x27)
    # Allow both queued key events to repaint before inspecting the selected radio.
    Start-Sleep -Milliseconds 180
    if (!$cancel.Current.HasKeyboardFocus -or !(Named-Control $picker 'Preview: Red fox')) {
        throw 'A navigation key on the footer changed the selected sprite or focus.'
    }

    # Emulate another writer changing only this disposable instance while its icon picker is open.
    $index = Get-Content -LiteralPath $profiles.FullName -Raw | ConvertFrom-Json
    $row = $index.profiles | Where-Object id -eq $saved.id
    $row | Add-Member -NotePropertyName iconId -NotePropertyValue 'pine'
    [IO.File]::WriteAllText($profiles.FullName, ($index | ConvertTo-Json -Depth 10 -Compress))
    Invoke-Control (Named-Control $picker 'Save icon')
    Wait-Value { $picker.FindAll($scope::Descendants, $everything) | Where-Object { $_.Current.Name -like '*icon changed in another window*' } | Select-Object -First 1 } 'A stale icon write was not rejected.' > $null
    Invoke-Control $cancel
    Wait-Value { $null -eq (Window-For $process 'Choose instance icon') } 'Cancel did not close the icon window.' > $null
    $picker = Open-IconPicker
    Wait-Value { (Named-Control $picker 'Pine').Current.HasKeyboardFocus -and (Named-Control $picker 'Preview: Pine') } 'Reopening did not load the other writer''s saved choice.' > $null
    Invoke-Control (Named-Control $picker 'Use default')
    Invoke-Control (Wait-Value { $saveIcon = Named-Control $picker 'Save icon'; if ($saveIcon.Current.IsEnabled) { $saveIcon } } 'Icon reset did not enable Save.')
    Wait-Value { $null -eq (Window-For $process 'Choose instance icon') } 'Saving the icon did not close its window.' > $null
    $reset = (Get-Content -LiteralPath $profiles.FullName -Raw | ConvertFrom-Json).profiles | Where-Object id -eq $saved.id
    if ($reset.PSObject.Properties['iconId']) { throw 'Use default did not remove the stored override.' }
    'PASS Windows icon picker keyboard focus, footer isolation, stale-edit recovery and persisted reset.'
    "PASS Windows UIA main descendants=$mainCount dialog descendants=$modalCount. Search value, focus, filter, selection, dialog, validation and persisted profile verified. The Create dialog at its minimum size ({0}): the height field {1} and kept its rejected value, and the validation band ({2}, {3} px) {4}." -f
        ('{0}x{1}' -f [int]$compactClient.Width, [int]$compactClient.Height),
        $createReveal,
        $createBand,
        $createBandHeight,
        $(if ($createBand -eq 'scrolled') { 'scrolled from End to Home and PageDown with keyboard focus held' } else { 'did not overflow its cap, so no scroll was asserted' })
    Write-Cdesk33Stage 'prereq-create-dialog' 'completed'

    # CDESK-133: this runs in the default flow because the hosted UIA lane does
    # not pass -AssertOwnerModality. After Show task the launcher is out of
    # review mode, so the real folder dialog is reachable here.
    Write-Cdesk33Stage 'prereq-folder-escape' 'started'
    Select-Surface $main 'Library'
    $folderOpener = Open-Popup { $b = Find-Control $main 'New folder' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the New folder action.'
    $folderDialog = Get-OwnedPopup $process $main 'Library folders' 'Folders' $folderOpener
    $folderClosed = Invoke-FolderEscapeWitness $folderDialog
    if ($folderClosed.Attempts -ne 2) { throw "The folder Escape witness expected two presses, got $($folderClosed.Attempts)." }
    Test-PopupReleased $process $main $folderDialog 'Folders' 'escape,escape' > $null
    'PASS Windows folder dialog at its minimum size ({0}): a rejected create kept one pinned alert above the footer with the name focused and its value preserved; the validation band ({1}, {2} px) {3}; the first Escape returned to the list and focused the New folder opener; the second closed it and restored the main opener.' -f
        $folderClosed.Minimum,
        $folderClosed.Band,
        $folderClosed.BandHeight,
        $(if ($folderClosed.Band -eq 'scrolled') { 'scrolled from End to Home and PageDown with keyboard focus held' } elseif ($folderClosed.Band -eq 'uncapped') { 'did not overflow its cap, so no scroll was asserted' } else { 'was not measured' })
    Write-Cdesk33Stage 'prereq-folder-escape' 'completed'

    # CDESK-133: Targets stages its editor the same way. Show task left the
    # created instance open, so its Overview detail tab still reaches Targets….
    Write-Cdesk33Stage 'prereq-targets-escape' 'started'
    Select-Surface $main 'Library'
    if (!(Find-Tab $main 'Overview')) {
        $instance = Wait-Value {
            $nodes = $main.FindAll($scope::Descendants, $everything)
            for ($i = 0; $i -lt $nodes.Count; $i++) {
                $candidate = $nodes.Item($i)
                if ($candidate.Current.ControlType.ProgrammaticName -ne 'ControlType.ListItem') { continue }
                if (!$candidate.Current.IsEnabled) { continue }
                $pattern = $null
                if ($candidate.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) { return $candidate }
            }
        } 'No selectable library instance is listed for the Targets witness.'
        $instance.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        Start-Sleep -Milliseconds 300
    }
    Select-DetailTab $main 'Overview'
    $targetsOpener = Open-Popup {
        $b = Find-ControlPrefix $main 'Targets' 'Button'
        if ($b -and $b.Current.IsEnabled) { $b }
    } 'Missing the launch targets action.'
    $targetsDialog = Get-OwnedPopup $process $main 'Launch targets' 'Targets' $targetsOpener
    $targetsClosed = Invoke-TargetsEscapeWitness $targetsDialog
    if ($targetsClosed.Attempts -ne 2) { throw "The targets Escape witness expected two presses, got $($targetsClosed.Attempts)." }
    Test-PopupReleased $process $main $targetsDialog 'Targets' 'escape,escape' > $null
    'PASS Windows targets dialog at its minimum size ({0}): a rejected save kept one pinned alert above the footer with the address focused and its value preserved; the validation band ({1}, {2} px) {3}; the first Escape returned to the list and focused Add destination; the second closed it and restored the main opener.' -f
        $targetsClosed.Minimum,
        $targetsClosed.Band,
        $targetsClosed.BandHeight,
        $(if ($targetsClosed.Band -eq 'scrolled') { 'scrolled from End to Home and PageDown with keyboard focus held' } elseif ($targetsClosed.Band -eq 'uncapped') { 'did not overflow its cap, so no scroll was asserted' } else { 'was not measured' })
    Write-Cdesk33Stage 'prereq-targets-escape' 'completed'
    Write-Cdesk33Stage 'prereq-app-settings' 'started'

    $appSettings = Wait-Invokable $main 'App settings'
    Invoke-Control $appSettings
    $settings = Wait-Value { Window-For $process 'App settings' } 'Missing separate App settings window.'
    foreach ($copy in @(
        'Library mode',
        'Choose how the library starts. This changes presentation only; profiles, worlds, settings, IDs and saves stay exactly as they are.',
        'Foreground named local worlds and recommend one on Home. Create, copy, delete and direct launch remain unavailable until those operations are qualified.',
        'List and create instances, keep imported and server-bound instances, and manage worlds inside the selected instance.'
    )) {
        Wait-Value { Named-Control $settings $copy } "App settings is missing readable text: $copy" > $null
    }
    Save-Tree $settings (Join-Path $evidence 'windows-settings-tree.txt') > $null
    $instances = (Find-Control $settings 'Instances' 'RadioButton').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
    $worlds = (Find-Control $settings 'Worlds' 'RadioButton').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
    if (!$instances.Current.IsSelected -or $worlds.Current.IsSelected) { throw 'App settings did not expose the seeded Instances selection.' }
    # CDESK-132: AccessKit maps a control description to UIA FullDescription
    # (30159); HelpText (30013) comes from placeholder and must not carry it.
    # The managed UIA client rejects properties it has no schema entry for
    # before asking the provider, so read 30159 through the UIA COM client.
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class GpuiTestUia
{
    private const int NamePropertyId = 30005;
    private const int ControlTypePropertyId = 30003;
    private const int FullDescriptionPropertyId = 30159;
    private const int DescendantsScope = 4;

    [ComImport, Guid("FF48DBA4-60EF-4201-AA87-54103EEF594E")]
    private class CUIAutomation { }

    [ComImport, Guid("30CBE57D-D9D0-452A-AB13-7AC5AC4825EE"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IUIAutomation
    {
        // CompareElements, CompareRuntimeIds, GetRootElement.
        void _VtblGap1_3();
        IUIAutomationElement ElementFromHandle(IntPtr window);
        // ElementFromPoint through CreateFalseCondition.
        void _VtblGap2_16();
        IUIAutomationCondition CreatePropertyCondition(int propertyId, [MarshalAs(UnmanagedType.Struct)] object value);
        // CreatePropertyConditionEx.
        void _VtblGap3_1();
        IUIAutomationCondition CreateAndCondition(IUIAutomationCondition first, IUIAutomationCondition second);
    }

    [ComImport, Guid("D22108AA-8AC5-49A5-837B-37BBB3D7591E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IUIAutomationElement
    {
        // SetFocus, GetRuntimeId.
        void _VtblGap1_2();
        IUIAutomationElement FindFirst(int scope, IUIAutomationCondition condition);
        // FindAll, FindFirstBuildCache, FindAllBuildCache, BuildUpdatedCache.
        void _VtblGap2_4();
        void GetCurrentPropertyValue(int propertyId, [MarshalAs(UnmanagedType.Struct)] out object value);
    }

    [ComImport, Guid("352FFBA8-0973-437C-A61F-F64CAFD81DF9"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IUIAutomationCondition { }

    public static object FullDescription(IntPtr window, string name, int controlType)
    {
        var automation = (IUIAutomation)new CUIAutomation();
        IUIAutomationElement root = null;
        IUIAutomationElement element = null;
        IUIAutomationCondition nameCondition = null;
        IUIAutomationCondition controlTypeCondition = null;
        IUIAutomationCondition condition = null;
        try
        {
            root = automation.ElementFromHandle(window);
            if (root == null) return null;
            nameCondition = automation.CreatePropertyCondition(NamePropertyId, name);
            controlTypeCondition = automation.CreatePropertyCondition(ControlTypePropertyId, controlType);
            condition = automation.CreateAndCondition(nameCondition, controlTypeCondition);
            element = root.FindFirst(DescendantsScope, condition);
            if (element == null) return null;
            object value;
            element.GetCurrentPropertyValue(FullDescriptionPropertyId, out value);
            return value;
        }
        finally
        {
            if (element != null) Marshal.ReleaseComObject(element);
            if (condition != null) Marshal.ReleaseComObject(condition);
            if (controlTypeCondition != null) Marshal.ReleaseComObject(controlTypeCondition);
            if (nameCondition != null) Marshal.ReleaseComObject(nameCondition);
            if (root != null) Marshal.ReleaseComObject(root);
            Marshal.ReleaseComObject(automation);
        }
    }
}
'@
    $settingsWindow = [IntPtr]::new($settings.Current.NativeWindowHandle)
    if ($settingsWindow -eq [IntPtr]::Zero) { throw 'App settings did not expose a native window handle.' }
    foreach ($radio in @(
        @{ Name = 'Instances'; Guidance = 'List and create instances, keep imported and server-bound instances, and manage worlds inside the selected instance.' },
        @{ Name = 'Worlds'; Guidance = 'Foreground named local worlds and recommend one on Home. Create, copy, delete and direct launch remain unavailable until those operations are qualified.' }
    )) {
        $element = Find-Control $settings $radio.Name 'RadioButton'
        if (!$element) { throw "App settings is missing the $($radio.Name) mode radio." }
        $description = [GpuiTestUia]::FullDescription($settingsWindow, $radio.Name, [System.Windows.Automation.ControlType]::RadioButton.Id)
        if ($description -isnot [string] -or $description -cne $radio.Guidance) {
            throw "The $($radio.Name) mode radio FullDescription was [$description], expected [$($radio.Guidance)]."
        }
        if ($element.Current.HelpText) { throw "The $($radio.Name) mode radio exposed HelpText [$($element.Current.HelpText)] instead of FullDescription." }
    }
    $worlds.Select()
    Wait-Value { $worlds.Current.IsSelected -and !$instances.Current.IsSelected } 'App settings did not expose the new Worlds selection.' > $null
    $instances.Select()
    Wait-Value { $instances.Current.IsSelected -and !$worlds.Current.IsSelected } 'App settings did not restore the Instances selection.' > $null
    Invoke-Control (Named-Control $settings 'Close')
    Wait-Value { $null -eq (Window-For $process 'App settings') } 'App settings did not close.' > $null
    'PASS Windows App settings exposes its heading, both mode descriptions, scope and changing radio selection.'
    Write-Cdesk33Stage 'prereq-app-settings' 'completed'

    if ($AssertOwnerModality) {
        $mainHwnd = [IntPtr]::new($main.Current.NativeWindowHandle)
        $mainTitle = [GpuiTestWindows]::Title($mainHwnd)
        $popupSource = Join-Path (Split-Path -Parent $PSScriptRoot) 'crates\gpui-launcher\src\popup.rs'
        if (!(Test-Path -LiteralPath $popupSource)) { throw "Missing $popupSource for the popup::Kind coverage check." }
        $declared = New-Object System.Collections.Generic.List[string]
        $insideKind = $false
        foreach ($line in Get-Content -LiteralPath $popupSource) {
            if (!$insideKind) {
                if ($line -match 'enum\s+Kind\s*\{') { $insideKind = $true }
                continue
            }
            if ($line -match '^\s*\}') { break }
            if ($line -match '^\s{4}([A-Z][A-Za-z0-9]*)\s*[\(,\{]') { [void]$declared.Add($Matches[1]) }
        }
        if ($declared.Count -eq 0) { throw "Could not read the popup::Kind variants from $popupSource." }
        $table = @(
            [pscustomobject]@{
                Kind = 'SupportPreview'; Variant = 'SupportPreview'; Title = 'Support bundle preview'; Dismiss = @('Close'); Reachable = $false
                Reason = 'The support preview requires a dedicated diagnostic snapshot witness. This sweep does not qualify the preview or its dismissal routes.'
            }
            [pscustomobject]@{
                Kind = 'CatalogVersion'; Variant = 'CatalogVersion'; Title = 'Sample version details'; Dismiss = @('Close'); Reachable = $false
                Reason = 'The sample version popup requires both the dev-catalog-review feature and an owned --comparison-review library. This default-build sweep lacks the feature and does not qualify the popup.'
            }
            [pscustomobject]@{
                Kind = 'Folders'; Variant = 'Folders'; Title = 'Library folders'; Dismiss = @('Close', 'Cancel folder change'); Reachable = $true; Reason = ''; TwoStageEscape = $true
                Prepare = { Select-Surface $main 'Library' }
                Open = { Open-Popup { $b = Find-Control $main 'New folder' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the New folder action.' }
            }
            [pscustomobject]@{
                Kind = 'Profile(Create)'; Variant = 'Profile'; Title = 'New vanilla instance'; Dismiss = @('Cancel'); Reachable = $true; Reason = ''
                Prepare = { Select-Surface $main 'Library' }
                Open = { Open-Popup { $b = Find-Control $main 'New instance' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the New instance action.' }
            }
            [pscustomobject]@{
                Kind = 'Profile(Edit)'; Variant = 'Profile'; Title = 'Edit instance'; Dismiss = @('Cancel'); Reachable = $true; Reason = ''
                Prepare = { Select-Instance; Select-DetailTab $main 'Settings' }
                Open = { Open-Popup { $b = Find-Control $main 'Edit instance' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the Edit instance action.' }
            }
            [pscustomobject]@{
                Kind = 'Profile(Clone)'; Variant = 'Profile'; Title = 'Clone instance'; Dismiss = @('Cancel'); Reachable = $true; Reason = ''
                Prepare = { Select-Instance; Select-DetailTab $main 'Settings' }
                Open = { Open-Popup { $b = Find-Control $main 'Clone instance' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the Clone instance action.' }
            }
            [pscustomobject]@{
                Kind = 'Actions'; Variant = 'Actions'; Title = 'More actions'; Dismiss = @('Close'); Reachable = $true; Reason = ''
                Prepare = { Select-Instance; Select-DetailTab $main 'Settings' }
                Open = {
                    Enter-CompactOverflow
                    $opener = Open-Popup { Wait-Invokable $main 'More actions' } 'Missing the compact More actions overflow.'
                    $popup = Wait-Value { Window-For $process 'More actions' } 'The More actions popup did not appear.'
                    Wait-Value { Find-Control $popup 'Clone instance' 'Button' } 'The compact More actions popup did not own the overflowed Clone instance.' > $null
                    $opener
                }
                Finally = { param([bool]$VerifyRestoredUi) Exit-CompactOverflow $VerifyRestoredUi }
            }
            [pscustomobject]@{
                Kind = 'Targets'; Variant = 'Targets'; Title = 'Launch targets'; Dismiss = @('Close', 'Cancel'); Reachable = $true; Reason = ''
                Prepare = { Select-Instance; Select-DetailTab $main 'Overview' }
                Open = { Open-Popup { $b = Find-ControlPrefix $main 'Targets' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the launch targets action.' }
            }
            [pscustomobject]@{
                Kind = 'Icon'; Variant = 'Icon'; Title = 'Choose instance icon'; Dismiss = @('Cancel'); Reachable = $true; Reason = ''
                Prepare = { Select-Instance; Select-DetailTab $main 'Settings' }
                Open = { Open-Popup { $b = Find-Control $main 'Change icon' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the Change icon action.' }
            }
            [pscustomobject]@{
                Kind = 'Settings'; Variant = 'Settings'; Title = 'App settings'; Dismiss = @('Close'); Reachable = $true; Reason = ''
                Prepare = { Select-Surface $main 'Library' }
                Open = { Open-Popup { $b = Find-Control $main 'App settings' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the App settings action.' }
            }
            [pscustomobject]@{
                Kind = 'Account'; Variant = 'Account'; Title = 'Minecraft account'; Dismiss = @('Close', 'Cancel'); Reachable = $true; Reason = ''
                Prepare = { Select-Surface $main 'Library' }
                Open = {
                    Open-Popup {
                        $b = Find-Control $main 'Minecraft account' 'Button'
                        if (!$b) { $b = Find-Control $main 'Sign in' 'Button' }
                        if ($b -and $b.Current.IsEnabled) { $b }
                    } 'Missing the account action.'
                }
            }
            [pscustomobject]@{
                Kind = 'Scenery'; Variant = 'Scenery'; Title = 'Home scenery'; Dismiss = @('Close'); Reachable = $true; Reason = ''
                Prepare = { Select-Surface $main 'Home' }
                Open = { Open-Popup { $b = Find-Control $main 'Scenery' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the Scenery action.' }
            }
            [pscustomobject]@{
                Kind = 'HomeTargets'; Variant = 'HomeTargets'; Title = 'Quick switcher'; Dismiss = @('Close'); Reachable = $true; Reason = ''
                Prepare = { Select-Surface $main 'Home' }
                Open = {
                    Open-Popup {
                        $b = Find-ControlPrefix $main 'Choose an instance or destination' 'Button'
                        if ($b -and $b.Current.IsEnabled) { $b }
                    } 'Missing the Home destination picker.'
                }
            }
            [pscustomobject]@{
                Kind = 'Server'; Variant = 'Server'; Title = 'Edit server address'; Dismiss = @('Cancel'); Reachable = $true; Reason = ''
                Prepare = { Select-Instance; Select-DetailTab $main 'Settings' }
                Open = { Open-Popup { $b = Find-Control $main 'Set server address' 'Button'; if ($b -and $b.Current.IsEnabled) { $b } } 'Missing the Set server address action.' }
            }
            [pscustomobject]@{
                Kind = 'ImportPack'; Variant = 'ImportPack'; Title = 'Import modpack'; Dismiss = @('Cancel'); Reachable = $false
                Reason = 'Only opened after the native OS file chooser returns a pack; driving platform file dialogs is out of scope for this UIA check.'
            }
            [pscustomobject]@{
                Kind = 'Migration'; Variant = 'Migration'; Title = 'Import instance'; Dismiss = @('Cancel'); Reachable = $false
                Reason = 'Witnessed by the separate disposable migration fixture process later in this script: it verifies Cancel and Escape only and makes no WM_CLOSE claim.'
            }
            [pscustomobject]@{
                Kind = 'CloseGuard'; Variant = 'CloseGuard'; Title = 'Protected sample is running'; Dismiss = @('Keep Carbon open'); Reachable = $false
                Reason = 'Requires a running sandboxed sample with protects_session, which needs a protected game launch rather than a disposable review library.'
            }
        )
        function Select-Instance {
            Select-Surface $main 'Library'
            $switch = Named-Control $main 'Switch to Instances mode'
            if ($switch -and $switch.Current.IsEnabled) {
                Invoke-Control $switch
                Start-Sleep -Milliseconds 400
            }
            $item = Wait-Value {
                $nodes = $main.FindAll($scope::Descendants, $everything)
                for ($i = 0; $i -lt $nodes.Count; $i++) {
                    $candidate = $nodes.Item($i)
                    if ($candidate.Current.ControlType.ProgrammaticName -ne 'ControlType.ListItem') { continue }
                    if (!$candidate.Current.IsEnabled) { continue }
                    $pattern = $null
                    if ($candidate.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) { return $candidate }
                }
            } 'No selectable library instance is listed for the owner modality sweep.'
            $pattern = $item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
            $pattern.Select()
            Start-Sleep -Milliseconds 300
        }

        # The Settings command row keeps one secondary action inline in the
        # Compact stage and moves the rest into More actions (view.rs
        # inline_budget), so the overflow owns Clone instance. layout.rs makes a
        # content width of 736..1007 Compact; 880 is mid-band and still above
        # is_narrow. Use observed 96 DPI and the measured frame thickness to
        # reach that width, then restore the outer size after each route.
        $script:compactSaved = $null
        function Enter-CompactOverflow {
            $hwnd = [IntPtr]::new($main.Current.NativeWindowHandle)
            if ($process.HasExited -or $hwnd -eq [IntPtr]::Zero -or $hwnd -ne $mainHwnd -or
                ![GpuiTestWindows]::IsWindow($hwnd) -or ![GpuiTestWindows]::HasProcess($hwnd, $process.Id) -or
                [GpuiTestWindows]::Title($hwnd) -cne $mainTitle -or !$mainTitle) {
                throw 'The compact overflow fixture is not the disposable launcher window.'
            }
            $dpi = [GpuiTestWindows]::GetDpiForWindow($hwnd)
            if ($dpi -eq 0) { throw 'The compact overflow fixture did not report a window DPI.' }
            if ($dpi -ne 96) { throw "The compact overflow witness requires observed 96 DPI, got $dpi DPI. Other display scales remain unverified." }
            $client = [GpuiTestWindows]::ClientSize($hwnd)
            $outer = [GpuiTestWindows]::WindowSize($hwnd)
            if (!$client -or !$outer -or $client[0] -le 0 -or $client[1] -le 0 -or
                $outer[0] -le 0 -or $outer[1] -le 0) { throw 'The compact overflow fixture has no window geometry.' }
            if ($null -ne $script:compactSaved) { throw 'The previous compact overflow route has not restored the launcher.' }
            $script:compactSaved = [pscustomobject]@{
                Hwnd = $hwnd; ProcessId = $process.Id; Title = $mainTitle; Outer = $outer; ClientWidth = $client[0]
            }
            $target = 880
            if (![GpuiTestWindows]::ResizeClient($hwnd, $process.Id, $mainTitle, $target, $client[1])) {
                throw 'The compact overflow fixture refused the client resize.'
            }
            Wait-Value {
                if ($process.HasExited -or ![GpuiTestWindows]::IsWindow($hwnd) -or
                    ![GpuiTestWindows]::HasProcess($hwnd, $process.Id) -or [GpuiTestWindows]::GetDpiForWindow($hwnd) -ne 96) {
                    throw 'The compact overflow fixture lost its launcher window or 96 DPI context.'
                }
                $now = [GpuiTestWindows]::ClientSize($hwnd)
                if ($now -and [math]::Abs($now[0] - $target) -le 2) { $now }
            } 'The compact overflow fixture did not reach the requested client width.' > $null
            Wait-Value {
                $button = Find-Control $main 'More actions' 'Button'
                if ($button -and $button.Current.IsEnabled) { $button }
            } 'The compact Settings row did not overflow into More actions.' > $null
            if (Find-Control $main 'Clone instance' 'Button') {
                throw 'Clone instance stayed inline at the compact width, so More actions is not its overflow.'
            }
        }
        function Exit-CompactOverflow([bool]$VerifyRestoredUi) {
            if ($null -eq $script:compactSaved) { return }
            $saved = $script:compactSaved
            $script:compactSaved = $null
            if ($process.HasExited -or ![GpuiTestWindows]::IsWindow($saved.Hwnd) -or
                ![GpuiTestWindows]::HasProcess($saved.Hwnd, $saved.ProcessId)) {
                throw 'The compact overflow fixture lost its owned launcher before restoring the window size.'
            }
            if (![GpuiTestWindows]::ResizeWindow($saved.Hwnd, $saved.ProcessId, $saved.Title, $saved.Outer[0], $saved.Outer[1])) {
                throw 'The compact overflow fixture could not restore the owned 96 DPI launcher window size.'
            }
            Wait-Value {
                if ($process.HasExited -or ![GpuiTestWindows]::IsWindow($saved.Hwnd) -or
                    ![GpuiTestWindows]::HasProcess($saved.Hwnd, $saved.ProcessId)) {
                    throw 'The compact overflow fixture lost its owned launcher during size restoration.'
                }
                $now = [GpuiTestWindows]::WindowSize($saved.Hwnd)
                if ($now -and $now[0] -eq $saved.Outer[0] -and $now[1] -eq $saved.Outer[1]) { $true }
            } 'The compact overflow fixture did not restore its window size.' > $null
            if ($VerifyRestoredUi -and $saved.ClientWidth -ge 1008) {
                Wait-Value {
                    if (Find-Control $main 'More actions' 'Button') { return $false }
                    Find-Control $main 'Clone instance' 'Button'
                } 'The restored Settings row did not return Clone instance inline.' > $null
            }
        }

        $covered = @($table | ForEach-Object { $_.Variant } | Sort-Object -Unique)
        $missing = @($declared | Where-Object { $covered -notcontains $_ })
        $stale = @($covered | Where-Object { $declared -notcontains $_ })
        if ($missing.Count -gt 0) { throw "popup::Kind has variants without a modality row: $($missing -join ', ')." }
        if ($stale.Count -gt 0) { throw "Modality rows reference kinds that popup::Kind no longer declares: $($stale -join ', ')." }

        $routes = @('escape', 'dismiss', 'wm-close')
        $results = New-Object System.Collections.Generic.List[object]
        foreach ($row in $table) {
            if (!$row.Reachable) {
                [void]$results.Add([pscustomobject]@{
                    Kind = $row.Kind; Window = $row.Title; Result = 'skipped'; Reason = $row.Reason
                    Hwnd = $null; MainHwnd = $mainHwnd; OwnerUiaRootEnabled = $null; OwnerRoutedControl = $null; Routes = @()
                })
                "SKIP owner modality $($row.Kind): $($row.Reason)"
                continue
            }
            $routeRecords = New-Object System.Collections.Generic.List[object]
            foreach ($route in $routes) {
                $routeFailed = $false
                try {
                    & $row.Prepare
                    $opener = & $row.Open
                    $opened = Get-OwnedPopup $process $main $row.Title $row.Kind $opener
                    $closed = if ($route -eq 'escape' -and $row.PSObject.Properties['TwoStageEscape'] -and $row.TwoStageEscape) {
                        Invoke-FolderEscapeWitness $opened
                    } else {
                        Invoke-PopupClose $opened $row.Dismiss $route
                    }
                    $released = Test-PopupReleased $process $main $opened $row.Kind $route
                    if ($RequireInteractiveDismiss -and !$released.Foreground) {
                        throw "$($row.Kind) did not restore launcher foreground after $($closed.Route)."
                    }
                    [void]$routeRecords.Add([pscustomobject]@{
                        Requested = $route
                        Route = $closed.Route
                        Attempts = $closed.Attempts
                        Hwnd = $opened.Hwnd
                        Dismiss = ($row.Dismiss -join '|')
                        OwnerUiaRootEnabled = $opened.OwnerUiaRootEnabled
                        OwnerRoutedControl = $opened.OwnerRoutedControlName
                        OwnerControlEnabled = $released.OwnerControlEnabled
                        Foreground = $released.Foreground
                        Focus = $released.Focus
                    })
                } catch {
                    $routeFailed = $true
                    throw
                } finally {
                    if ($row.PSObject.Properties['Finally']) {
                        try {
                            & $row.Finally (!$routeFailed)
                        } catch {
                            if (!$routeFailed) { throw }
                            Write-Warning "Cleanup after $($row.Kind) $route also failed: $($_.Exception.Message)" -WarningAction Continue
                        }
                    }
                }
            }
            $hwnds = @($routeRecords | ForEach-Object { $_.Hwnd } | Sort-Object -Unique)
            [void]$results.Add([pscustomobject]@{
                Kind = $row.Kind; Window = $row.Title; Result = 'verified'; Reason = ''
                Hwnd = ($hwnds -join ',')
                MainHwnd = $mainHwnd
                OwnerUiaRootEnabled = $routeRecords[0].OwnerUiaRootEnabled
                OwnerRoutedControl = $routeRecords[0].OwnerRoutedControl
                Routes = $routeRecords
            })
            "PASS owner modality $($row.Kind) window='$($row.Title)' owner=$mainHwnd routes=escape,dismiss,wm-close"
            if ($row.Kind -eq 'Actions') {
                'Scope: compact Actions was witnessed at observed 96 DPI. Other display scales remain unverified.'
            }
        }

        $settingsRow = $table | Where-Object { $_.Kind -eq 'Settings' } | Select-Object -First 1
        & $settingsRow.Prepare
        $settingsOpener = & $settingsRow.Open
        $refused = Get-OwnedPopup $process $main $settingsRow.Title 'Settings' $settingsOpener
        [GpuiTestWindows]::Close($mainHwnd)
        Start-Sleep -Milliseconds 400
        if ($process.HasExited) { throw 'The launcher exited while an owned popup was still open.' }
        if ($null -eq (Window-For $process $settingsRow.Title)) { throw 'The popup vanished when the launcher was asked to close.' }
        if ([GpuiTestWindows]::IsWindowEnabled($mainHwnd)) { throw 'The launcher re-enabled itself while the popup was still open.' }
        $closing = Invoke-PopupClose $refused @('Close') 'dismiss'
        $released = Test-PopupReleased $process $main $refused 'Settings' 'parent-close-refused'
        'PASS Windows launcher refused WM_CLOSE while an owned popup was open; the popup then closed and the launcher was re-enabled.'

        $survivors = @([GpuiTestWindows]::VisibleTitles($process.Id) | Where-Object { $_ -ne $mainTitle })
        if ($survivors.Count -gt 0) { throw "Popup windows survived the modality sweep: $($survivors -join ' | ')." }
        $verified = @($results | Where-Object Result -eq 'verified').Count
        $skipped = @($results | Where-Object Result -eq 'skipped').Count
        if ($RequireEveryKind -and $skipped -gt 0) {
            throw "$skipped popup kinds remain unreachable from the disposable review flow; run without -RequireEveryKind to record them as documented skips."
        }

        $report = [pscustomobject]@{
            CheckedAt = (Get-Date).ToUniversalTime().ToString('o')
            Executable = $exe
            VerifiedKinds = $verified
            SkippedKinds = $skipped
            Kinds = $results
        }
        $report | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8 (Join-Path $evidence 'owner-modality.json')
        $lines = @(
            '# Windows owner modality checklist',
            '',
            "Executable: ``$exe``",
            '',
            "Verified $verified popup kinds across Escape, dismiss and WM_CLOSE; $skipped kinds documented as unreachable.",
            '',
            '| Kind | Window | Popup HWND | Owner HWND | Owner root UIA IsEnabled | Routed owner control | Control re-enabled | Routes | Focus | Result |',
            '| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |'
        )
        foreach ($row in $results) {
            $routeText = if ($row.Routes.Count -gt 0) { (@($row.Routes | ForEach-Object { $_.Route }) -join ', ') } else { '-' }
            $focusText = if ($row.Routes.Count -gt 0) { (@($row.Routes | ForEach-Object { $_.Focus }) -join ', ') } else { '-' }
            $enabledText = if ($row.Routes.Count -gt 0) { (@($row.Routes | ForEach-Object { $_.OwnerControlEnabled }) -join ', ') } else { '-' }
            $lines += "| $($row.Kind) | $($row.Window) | $($row.Hwnd) | $($row.MainHwnd) | $($row.OwnerUiaRootEnabled) | $($row.OwnerRoutedControl) | $enabledText | $routeText | $focusText | $($row.Result) |"
            if ($row.Result -eq 'skipped') { $lines += "| | | | | | | | | | $($row.Reason) |" }
        }
        $lines += ''
        $lines += 'AccessKit 0.35 derives UIA_IsEnabled from AccessKit node.is_disabled (accesskit_windows node.rs:534). The launcher projection marks routed controls disabled while a popup is open (crates/gpui-launcher/src/accessibility.rs), while the Role::Window root never sets that flag, so the routed owner control reports IsEnabled=false while open and true after close; the root stays enabled. This checklist asserts the routed control both when the popup opens and after every close.'
        $lines += ''
        $lines += 'No route falls back to a different dismissal mechanism: Escape, the documented dismiss control and WM_CLOSE must each close the popup on their own, with the requested route retried up to three times for dialogs that stage dismissal. Foreground is recorded but only asserted with -RequireInteractiveDismiss, because a session without an interactive desktop has no foreground window. Keyboard focus returning to the opener is asserted on every route.'
        $lines | Set-Content -Encoding utf8 (Join-Path $evidence 'owner-modality.md')
        "PASS Windows owner modality checklist verified=$verified skipped=$skipped; wrote owner-modality.json and owner-modality.md."
    }

    # CDESK-134: the merged #318 no-match status is a live Status node in the
    # personal library. The Review tools surface above renders a plain fixture
    # placeholder instead, so switch to the seeded personal library first.
    Write-Cdesk33Stage 'prereq-library-nomatch' 'started'
    Invoke-Control (Wait-Value { Find-Control $main 'Library' 'Button' } 'Missing the Library surface action.')
    $search = Wait-Value { Named-Control $main 'Find an instance' } 'The library search field did not return.'
    Set-Value $search 'no-matching-instances-probe'
    Wait-Value { (Read-Value $search) -eq 'no-matching-instances-probe' } 'UIA value update did not reach the library search.' > $null
    Wait-Value { Find-Control $main 'No matching instances' 'StatusBar' } 'The merged library no-match status is missing from UIA.' > $null
    # CDESK-134: assert the tree exposes a single no-match Status, so #333's
    # trailing status cannot be duplicated. The duplicate-row guard itself (a
    # search silences every per-section empty row) is covered by
    # a_search_owns_the_empty_status_and_only_ungrouped_is_live in view.rs.
    $countNoMatchStatuses = {
        @($main.FindAll($scope::Descendants, $everything) | Where-Object {
            $_.Current.ControlType.ProgrammaticName -eq 'ControlType.StatusBar' -and $_.Current.Name -eq 'No matching instances'
        }).Count
    }
    # Require two equal reads so a duplicate painted a frame later is not
    # missed and a transient duplicate does not fail the run. UIA reads only;
    # no keyboard or pointer input is involved.
    $noMatchCount = Wait-Value {
        $first = & $countNoMatchStatuses
        Start-Sleep -Milliseconds 150
        $second = & $countNoMatchStatuses
        if ($first -eq $second) { $first }
    } 'The library no-match Status count did not settle.'
    if ($noMatchCount -ne 1) {
        throw "Expected one library no-match Status node, found $noMatchCount."
    }
    'PASS Windows UIA exposed exactly one library no-match Status node.'
    Set-Value $search ''
    Wait-Value { $null -eq (Find-Control $main 'No matching instances' 'StatusBar') } 'Clearing the query did not remove the library no-match status.' > $null
    'PASS Windows UIA exposed the merged library no-match status as a Status node and cleared it with the query.'
    Write-Cdesk33Stage 'prereq-library-nomatch' 'completed'
    Write-Cdesk33Stage 'prereq-home-fixture-setup' 'started'
    # CDESK-131 / PR #352: saved-server search in the Home quick switcher.
    # The comparison library above has no saved destinations, and --fixture-root
    # cannot be combined with --comparison-review, so this section starts a
    # second, disposable process from the smallest supported fixture that has
    # saved servers and a bound instance. Everything is synthetic and offline:
    # no row is selected, no Enter is sent, and no connection is attempted.
    $fixtureRoot = [System.IO.Path]::GetFullPath((Join-Path $evidence 'home-search-fixture'))
    if (Test-Path -LiteralPath $fixtureRoot) {
        Remove-Item -LiteralPath $fixtureRoot -Recurse -Force
    }
    New-Item -ItemType Directory -Path $fixtureRoot -Force | Out-Null
    $seed = Start-Process -FilePath $exe -ArgumentList @('--seed-fixtures', 'default', '--fixture-root', "`"$fixtureRoot`"", '--seed-only') -Wait -PassThru
    if ($seed.ExitCode -ne 0) { throw "Seeding the Home search fixture failed with exit code $($seed.ExitCode)." }
    # A fresh fixture root keeps the default Worlds library mode, and Home only
    # renders the instance/destination picker in Instances mode. Persist the mode
    # the same way the App settings control does before the disposable app starts.
    $modeDir = Join-Path $fixtureRoot 'personal'
    New-Item -ItemType Directory -Path $modeDir -Force | Out-Null
    [IO.File]::WriteAllText((Join-Path $modeDir 'library-mode.json'), '{"version":1,"mode":"instances"}', [Text.UTF8Encoding]::new($false))
    # CDESK-134: the grouped library path had no Windows witness. File one
    # existing synthetic instance into a real disposable folder through the
    # same personal/folders.json metadata the folder UI writes, and leave a
    # sibling ungrouped. The witness below reads the grouped result from UIA.
    $profileIndex = Join-Path $modeDir 'profiles.json'
    $seededProfiles = @((Get-Content -LiteralPath $profileIndex -Raw | ConvertFrom-Json).profiles)
    $filedProfile = @($seededProfiles | Where-Object { $_.name -eq 'Pine Hills pack' })
    if ($filedProfile.Count -ne 1) {
        throw "Expected one seeded 'Pine Hills pack' instance, found $($filedProfile.Count)."
    }
    $folderId = [Guid]::NewGuid()
    $folderRevision = [Guid]::NewGuid()
    $foldersJson = @"
{"version":1,"revision":"$folderRevision","folders":[{"id":"$folderId","label":"Archive","scope":"instances","members":[{"kind":"instance","id":"$($filedProfile[0].id)"}]}]}
"@
    [IO.File]::WriteAllText((Join-Path $modeDir 'folders.json'), $foldersJson, [Text.UTF8Encoding]::new($false))
    Write-Cdesk33Stage 'prereq-home-fixture-setup' 'completed'
    Write-Cdesk33Stage 'prereq-home-launcher-ready' 'started'
    $searchTemp = Join-Path $evidence 'home-search-temp'
    New-Item -ItemType Directory -Path $searchTemp -Force | Out-Null
    $searchStart = [System.Diagnostics.ProcessStartInfo]::new($exe)
    $searchStart.Arguments = "--fixture-root `"$fixtureRoot`""
    $searchStart.UseShellExecute = $false
    $searchStart.EnvironmentVariables['TEMP'] = $searchTemp
    $searchStart.EnvironmentVariables['TMP'] = $searchTemp
    $searchProcess = [System.Diagnostics.Process]::Start($searchStart)
    try {
        $searchMain = Wait-Value { Window-ForPrefix $searchProcess 'Carbon Desktop' } 'The Home search fixture window did not appear.'
        Select-Surface $searchMain 'Home'
        Save-Tree $searchMain (Join-Path $evidence 'home-search-main.uia.txt') > $null
        Write-Cdesk33Stage 'prereq-home-launcher-ready' 'completed'
        Write-Cdesk33Stage 'prereq-home-switcher' 'started'

        function Open-HomeSwitcher {
            # The opener is disabled while the switcher is open, so wait for the
            # enabled control when reopening after a choice dismisses it.
            $opener = Wait-Value {
                $candidate = Find-ControlPrefix $searchMain 'Choose an instance or destination' 'Button'
                if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
            } 'Missing the Home destination picker.'
            # Open-Popup returns the opener; keep it out of this function's output
            # so $opened is the popup object and not an array.
            [void](Open-Popup { $opener } 'Missing the Home destination picker.')
            Get-OwnedPopup $searchProcess $searchMain 'Quick switcher' 'HomeTargets' $opener
        }
        function Get-SavedServerRows($Root) {
            @($Root.FindAll($scope::Descendants, $everything) | Where-Object {
                $_.Current.ControlType.ProgrammaticName -eq 'ControlType.RadioButton' -and
                $_.Current.Name -match '^(Lantern Bay|Creative flat),'
            })
        }
        function Assert-SavedServers($Root, [string[]]$Expected, [string]$Context) {
            $actual = @(Get-SavedServerRows $Root | ForEach-Object { $_.Current.Name })
            if (($actual -join '|') -ne ($Expected -join '|')) {
                throw "$Context exposed [$($actual -join ' | ')]; expected [$($Expected -join ' | ')]."
            }
        }
        function Set-HomeQuery([string]$Text) {
            Set-Value $homeSearch $Text
            Wait-Value { (Read-Value $homeSearch) -eq $Text } "The saved-server search did not accept '$Text'." > $null
            if (-not $homeSearch.Current.HasKeyboardFocus) { throw "The saved-server search lost keyboard focus after '$Text'." }
        }

        $opened = Open-HomeSwitcher
        Save-Tree $opened.Element (Join-Path $evidence 'home-search-popup-open.uia.txt') > $null
        $currentInstance = @($opened.Element.FindAll($scope::Descendants, $everything) | Where-Object {
            $_.Current.ControlType.ProgrammaticName -eq 'ControlType.RadioButton' -and $_.Current.Name -match ', current$'
        }) | Select-Object -First 1
        if ($null -eq $currentInstance -or $currentInstance.Current.Name -notlike 'Targets · mixed*') {
            $mixed = Wait-Value {
                @($opened.Element.FindAll($scope::Descendants, $everything) | Where-Object {
                    $_.Current.ControlType.ProgrammaticName -eq 'ControlType.RadioButton' -and $_.Current.Name -like 'Targets · mixed*'
                }) | Select-Object -First 1
            } 'The Targets · mixed instance row is missing from the Home switcher.'
            Select-Control $mixed
            # Choosing an instance dismisses the switcher. Wait for that exact
            # transition instead of racing a fixed sleep, then reopen.
            [void](Wait-Value { -not [GpuiTestWindows]::IsWindow($opened.Hwnd) } 'The Home switcher stayed open after choosing the Targets · mixed instance.')
            $opened = Open-HomeSwitcher
            Save-Tree $opened.Element (Join-Path $evidence 'home-search-popup-reopened.uia.txt') > $null
        }
        $homeSearch = Wait-Value { Named-Control $opened.Element 'Search saved servers' } 'The saved-server search field did not return.'
        if ((Read-Value $homeSearch) -ne '') { throw 'The saved-server search should start empty.' }
        $homeSearch.SetFocus()
        Wait-Value { if ($homeSearch.Current.HasKeyboardFocus) { $true } } 'The saved-server search did not take keyboard focus.' > $null
        $focused = @($opened.Element.FindAll($scope::Descendants, $everything) | Where-Object { $_.Current.HasKeyboardFocus })
        if ($focused.Count -ne 1 -or $focused[0].Current.Name -ne 'Search saved servers') {
            throw "Expected only the saved-server search to hold focus; focused: $($focused.Current.Name -join ' | ')."
        }
        # The search sits inside the switcher scroller. ScrollItemPattern is the
        # accessibility scroll action that focus reveal relies on when many
        # saves push the search below the fold, so assert the wiring itself and
        # not only that focus landed.
        $scrollItem = $null
        if (-not $homeSearch.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$scrollItem)) {
            throw 'The saved-server search does not expose ScrollItemPattern; a focused search could stay hidden below the fold.'
        }
        Save-Tree $opened.Element (Join-Path $evidence 'home-search-popup.uia.txt') > $null

        $all = @('Lantern Bay, play.example.org:25565, current', 'Creative flat, [::1]:25565')
        Assert-SavedServers $opened.Element $all 'The unfiltered saved-server list'
        Set-HomeQuery '25565'
        Assert-SavedServers $opened.Element $all 'The address filter kept both servers in persisted order'
        Set-HomeQuery 'creative'
        Assert-SavedServers $opened.Element @('Creative flat, [::1]:25565') 'The name filter'
        Set-HomeQuery 'PLAY.EXAMPLE.ORG'
        Assert-SavedServers $opened.Element @('Lantern Bay, play.example.org:25565, current') 'The address filter is case-insensitive'
        Set-HomeQuery '  lantern  '
        Assert-SavedServers $opened.Element @('Lantern Bay, play.example.org:25565, current') 'The trimmed filter'
        Set-HomeQuery 'no-such-server-probe'
        $noMatchName = "No saved servers match 'no-such-server-probe'."
        Wait-Value { Find-Control $opened.Element $noMatchName 'StatusBar' } 'The saved-server no-match status is missing.' > $null
        $countNoMatch = {
            @($opened.Element.FindAll($scope::Descendants, $everything) | Where-Object {
                $_.Current.ControlType.ProgrammaticName -eq 'ControlType.StatusBar' -and $_.Current.Name -eq $noMatchName
            }).Count
        }
        $noMatchCount = Wait-Value {
            $first = & $countNoMatch
            Start-Sleep -Milliseconds 150
            $second = & $countNoMatch
            if ($first -eq $second) { $first }
        } 'The saved-server no-match count did not settle.'
        if ($noMatchCount -ne 1) { throw "Expected one saved-server no-match Status node, found $noMatchCount." }
        Assert-SavedServers $opened.Element @() 'The non-matching filter'
        Save-Tree $opened.Element (Join-Path $evidence 'home-search-no-match.uia.txt') > $null
        Set-HomeQuery ''
        Assert-SavedServers $opened.Element $all 'Clearing the query restored the persisted order'
        Wait-Value { $null -eq (Find-Control $opened.Element $noMatchName 'StatusBar') } 'Clearing the query did not remove the no-match status.' > $null
        'PASS Windows UIA kept saved-server order, selection and focus across search, non-match and clear.'

        # Keyboard-only traversal: Tab leaves search for the visible rows in
        # order, skips rows the filter removed, and reaches the import action.
        function Assert-Focused([string]$Name) {
            $focused = Wait-Value {
                $current = @($opened.Element.FindAll($scope::Descendants, $everything) | Where-Object { $_.Current.HasKeyboardFocus })
                if ($current.Count -eq 1) { $current[0] }
            } "No single element held focus while expecting '$Name'."
            if ($focused.Current.Name -ne $Name) {
                throw "Tab focused '$($focused.Current.Name)'; expected '$Name'."
            }
        }
        Set-HomeQuery 'creative'
        [GpuiTestWindows]::PressInWindow($opened.Hwnd, 0x09)
        Assert-Focused 'Creative flat, [::1]:25565'
        [GpuiTestWindows]::PressInWindow($opened.Hwnd, 0x09)
        Assert-Focused 'Import saved servers from a Minecraft servers file'
        $homeSearch.SetFocus()
        Wait-Value { if ($homeSearch.Current.HasKeyboardFocus) { $true } } 'The saved-server search did not take focus back for the Tab order check.' > $null
        Set-HomeQuery ''
        [GpuiTestWindows]::PressInWindow($opened.Hwnd, 0x09)
        Assert-Focused 'Lantern Bay, play.example.org:25565, current'
        'PASS Windows UIA tabbed from saved-server search through the filtered row to import and back to the first persisted row.'

        # Bound instances keep the existing message and never render search.
        $bound = Wait-Value {
            @($opened.Element.FindAll($scope::Descendants, $everything) | Where-Object {
                $_.Current.ControlType.ProgrammaticName -eq 'ControlType.RadioButton' -and $_.Current.Name -like 'Bound server*'
            }) | Select-Object -First 1
        } 'The Bound server instance row is missing from the Home switcher.'
        Select-Control $bound
        [void](Wait-Value { -not [GpuiTestWindows]::IsWindow($opened.Hwnd) } 'The Home switcher stayed open after choosing the Bound server instance.')
        $opened = Open-HomeSwitcher
        if ($null -ne (Named-Control $opened.Element 'Search saved servers')) { throw 'A bound instance rendered the saved-server search.' }
        $boundMessage = 'This instance uses its saved server address. Destinations are not used.'
        Wait-Value { Find-Control $opened.Element $boundMessage 'Text' } 'The bound-instance message is missing.' > $null
        if (@(Get-SavedServerRows $opened.Element).Count -ne 0) { throw 'A bound instance rendered saved-server rows.' }
        if ($null -ne (Named-Control $opened.Element 'Import saved servers from a Minecraft servers file')) { throw 'A bound instance rendered the import action.' }
        Save-Tree $opened.Element (Join-Path $evidence 'home-search-bound.uia.txt') > $null
        'PASS Windows UIA kept the bound instance free of search, saved-server rows and import.'

        Invoke-PopupClose $opened @('Close') 'escape' > $null
        Test-PopupReleased $searchProcess $searchMain $opened 'HomeTargets' 'escape' > $null
        'PASS Windows UIA restored focus to the Home destination picker after closing the search.'
        Write-Cdesk33Stage 'prereq-home-switcher' 'completed'
        Write-Cdesk33Stage 'prereq-pack-rows' 'started'

        # CDESK-134: imported pack rows and the pending pack launch requirement.
        # The default fixture documents one fully imported row and one row with
        # a loader plus pending files (docs/dev-fixtures.md: "Modpack label and
        # no pack blocker" / "Pack requirements blocker"), but no UIA check has
        # asserted either state. The Play status is the launch readiness the
        # usability review asks a person to read for a pack instance.
        Select-Surface $searchMain 'Library'
        $packQualified = Wait-Value {
            Named-Control $searchMain 'Pine Hills pack, Modpack · Minecraft 1.21.1'
        } 'The fully imported pack row is missing from the library.'
        Select-Control $packQualified
        Wait-Value { Named-Control $searchMain 'Pine Hills pack' } 'Selecting the imported pack did not update the detail pane.' > $null
        if (Named-Control $searchMain 'Pack requirements') {
            throw 'A pack with no loader or pending files was blocked by Pack requirements.'
        }
        $packPending = Wait-Value {
            Named-Control $searchMain 'Fabric dev pack, Modpack · Minecraft 1.21.1'
        } 'The pending pack row is missing from the library.'
        Select-Control $packPending
        foreach ($expected in @(
            'Modpack requirements',
            'Fabric dev pack · Loader fabric-loader 0.16.10 required · 3 remote files pending',
            'Pack requirements'
        )) {
            Wait-Value { Named-Control $searchMain $expected } "Missing pending-pack detail '$expected'." > $null
        }
        'PASS Windows UIA exposed imported pack rows and the pending pack launch requirement.'
        Write-Cdesk33Stage 'prereq-pack-rows' 'completed'
        Write-Cdesk33Stage 'prereq-grouped-library' 'started'

        # CDESK-134: the grouped library is a separate keyboard path from the
        # Home switcher above. The seeded folder holds an existing instance and
        # a sibling stays ungrouped, so the two headings and two rows are
        # distinct accessible names, not a single flat list. Selection and focus
        # are read back from UIA, and the Tab transition is posted only after
        # the launcher's foreground is settled.
        $folderHeading = Wait-Value { Named-Control $searchMain 'Archive folder, Instances' } 'The populated folder heading is missing from the grouped library.'
        $ungroupedHeading = Wait-Value { Named-Control $searchMain 'Ungrouped folder, Instances' } 'The ungrouped heading is missing from the grouped library.'
        $filedRow = Wait-Value { Named-Control $searchMain 'Pine Hills pack, Modpack · Minecraft 1.21.1' } 'The filed instance row is missing from the grouped library.'
        $siblingRow = Wait-Value { Named-Control $searchMain 'Fabric dev pack, Modpack · Minecraft 1.21.1' } 'The ungrouped sibling row is missing from the grouped library.'
        $libraryNodes = @($searchMain.FindAll($scope::Descendants, $everything))
        $position = {
            param($Name)
            for ($i = 0; $i -lt $libraryNodes.Count; $i++) {
                if ($libraryNodes[$i].Current.Name -eq $Name) { return $i }
            }
            return -1
        }
        $folderAt = & $position $folderHeading.Current.Name
        $filedAt = & $position $filedRow.Current.Name
        $ungroupedAt = & $position $ungroupedHeading.Current.Name
        $siblingAt = & $position $siblingRow.Current.Name
        if ($folderAt -lt 0 -or $filedAt -le $folderAt -or $ungroupedAt -le $filedAt -or $siblingAt -le $ungroupedAt) {
            throw "Grouped library order is wrong: folder=$folderAt filed=$filedAt ungrouped=$ungroupedAt sibling=$siblingAt."
        }
        Save-Tree $searchMain (Join-Path $evidence 'library-populated-folder.uia.txt') > $null
        Select-Control $filedRow
        Wait-Value { Named-Control $searchMain 'Pine Hills pack' } 'The filed instance selection did not update the detail pane.' > $null
        $filedRow = Wait-Value { Named-Control $searchMain 'Pine Hills pack, Modpack · Minecraft 1.21.1' } 'The filed instance row disappeared after selection.'
        $selection = $filedRow.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
        Wait-Value { if ($selection.Current.IsSelected) { $true } } 'The filed instance row did not report selection.' > $null
        $folderHeading = Wait-Value { Named-Control $searchMain 'Archive folder, Instances' } 'The populated folder heading disappeared after selection.'
        $filedRow.SetFocus()
        Wait-Value { if ($filedRow.Current.HasKeyboardFocus) { $true } } 'The filed instance row did not take keyboard focus.' > $null
        $folderHeading.SetFocus()
        Wait-Value { if ($folderHeading.Current.HasKeyboardFocus) { $true } } 'The populated folder heading did not take keyboard focus.' > $null
        if ($filedRow.Current.HasKeyboardFocus) { throw 'The filed row already held focus before Tab; the transition could pass programmatically.' }
        $searchHwnd = [IntPtr]::new($searchMain.Current.NativeWindowHandle)
        Confirm-KeyTargetForeground $searchHwnd
        $focusPath = @(
            'Archive folder, Instances'
            'Archive folder menu, Instances'
            'Pine Hills pack, Modpack · Minecraft 1.21.1'
        )
        for ($index = 0; $index -lt ($focusPath.Count - 1); $index++) {
            $source = $focusPath[$index]
            $target = $focusPath[$index + 1]
            if (![GpuiTestWindows]::IsWindow($searchHwnd) -or
                ![GpuiTestWindows]::IsWindowVisible($searchHwnd) -or
                ![GpuiTestWindows]::IsWindowEnabled($searchHwnd) -or
                ![GpuiTestWindows]::HasProcess($searchHwnd, $searchProcess.Id)) {
                throw 'The populated-folder key target is no longer the enabled disposable launcher window.'
            }
            $focused = @($searchMain.FindAll($scope::Descendants, $everything) | Where-Object { $_.Current.HasKeyboardFocus })
            if ($focused.Count -ne 1 -or $focused[0].Current.Name -cne $source) {
                throw "Expected keyboard focus on '$source' immediately before Tab."
            }
            [GpuiTestWindows]::PressInWindow($searchHwnd, 0x09)
            Wait-Value {
                $current = @($searchMain.FindAll($scope::Descendants, $everything) | Where-Object { $_.Current.HasKeyboardFocus })
                if ($current.Count -eq 1 -and $current[0].Current.Name -ceq $target) { $true }
            } "Tab from '$source' did not focus '$target'." > $null
        }
        'PASS Windows UIA grouped a populated folder ahead of its ungrouped sibling, selected the filed row and tabbed through the folder menu to that row.'
        Write-Cdesk33Stage 'prereq-grouped-library' 'completed'
    } finally {
        if (!$searchProcess.HasExited) {
            $searchProcess.Kill()
            $searchProcess.WaitForExit()
        }
    }
    # CDESK-33: populated Library search, selected instance and rail scroll
    # restoration across a Home/Library round trip while the synthetic fixture
    # activity runs. The large fixture is the only supported activity set and
    # its instance rail overflows, so the witness scrolls to a mid-list offset,
    # selects a middle visible row, leaves through the Home surface tab and
    # returns with Escape (Back). Harness-only: no product source changes and
    # every observation below comes from UIA.
    if ($ExerciseLibraryRoundtrip) {
        Write-Cdesk33Stage 'roundtrip-fixture-setup' 'started'
        $roundTripRoot = [System.IO.Path]::GetFullPath((Join-Path $evidence 'library-roundtrip-fixture'))
        if (Test-Path -LiteralPath $roundTripRoot) {
            Remove-Item -LiteralPath $roundTripRoot -Recurse -Force
        }
        New-Item -ItemType Directory -Path $roundTripRoot -Force | Out-Null
        $roundTripSeed = Start-Process -FilePath $exe -ArgumentList @('--seed-fixtures', 'large', '--seed-only', '--fixture-root', "`"$roundTripRoot`"") -Wait -PassThru
        if ($roundTripSeed.ExitCode -ne 0) { throw "Seeding the large round-trip fixture failed with exit code $($roundTripSeed.ExitCode)." }
        # The large fixture defaults to Worlds; the instance rail is the witness.
        $roundTripModeDir = Join-Path $roundTripRoot 'personal'
        New-Item -ItemType Directory -Path $roundTripModeDir -Force | Out-Null
        [IO.File]::WriteAllText((Join-Path $roundTripModeDir 'library-mode.json'), '{"version":1,"mode":"instances"}', [Text.UTF8Encoding]::new($false))
        $roundTripTemp = Join-Path $evidence 'library-roundtrip-temp'
        New-Item -ItemType Directory -Path $roundTripTemp -Force | Out-Null
        $roundTripReady = Join-Path $evidence ('library-roundtrip-ready-' + [Guid]::NewGuid().ToString('N') + '.txt')
        $roundTripStart = [System.Diagnostics.ProcessStartInfo]::new($exe)
        $roundTripStart.Arguments = '--fixture-root "{0}" --fixture-activity --ready-file "{1}"' -f ($roundTripRoot -replace '"', '\"'), ($roundTripReady -replace '"', '\"')
        $roundTripStart.UseShellExecute = $false
        $roundTripStart.EnvironmentVariables['TEMP'] = $roundTripTemp
        $roundTripStart.EnvironmentVariables['TMP'] = $roundTripTemp
        $roundTripProcess = [System.Diagnostics.Process]::Start($roundTripStart)
        Write-Cdesk33Stage 'roundtrip-fixture-setup' 'completed'
        Write-Cdesk33Stage 'roundtrip-launcher-ready' 'started'
        $roundTripMain = $null
        $roundTripHwnd = [IntPtr]::Zero
        $roundTripQuery = $null
        $roundTripSelected = $null
        $roundTripSignatures = [ordered]@{ cold = $null; scrolled = $null; restored = $null; second = $null; secondRestored = $null }
        try {
            Wait-Value { if (Test-Path -LiteralPath $roundTripReady) { Get-Content -LiteralPath $roundTripReady -Raw } } 'The fixture launcher did not write its ready file.' > $null
            $roundTripMain = Wait-Value { Window-ForPrefix $roundTripProcess 'Carbon Desktop' } 'The round-trip fixture window did not appear.'
            $roundTripHwnd = [IntPtr]::new($roundTripMain.Current.NativeWindowHandle)
            Write-Cdesk33Stage 'roundtrip-launcher-ready' 'completed'
            Write-Cdesk33Stage 'roundtrip-library-prerequisites' 'started'
            $railSearch = Find-Control $roundTripMain 'Find an instance'
            if (-not $railSearch) {
                Invoke-Control (Wait-Value { Find-Control $roundTripMain 'Library' 'Button' } 'Missing the Library surface action on the fixture launcher.')
                $railSearch = Wait-Value { Find-Control $roundTripMain 'Find an instance' } 'The library search field did not appear.'
            }

            $listItemCondition = [System.Windows.Automation.PropertyCondition]::new($uia::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem)
            $progressCondition = [System.Windows.Automation.PropertyCondition]::new($uia::ControlTypeProperty, [System.Windows.Automation.ControlType]::ProgressBar)
            $cancelTerminalMessage = 'Synthetic fixture activity cancelled. No game files, packages, runtime or network were used.'
            $script:cancelProbe = 'not-reached'

            function Get-RailList {
                Wait-Value { Find-Control $roundTripMain 'Local instances' 'List' } 'The Library rail List is missing.'
            }

            # Every ListItem descendant of the rail List is a rail row, so the
            # helper stays independent of fixture row names (the responsiveness
            # Get-LibraryRows generalized to the rail List).
            function Get-LibraryRows($Root) {
                $nodes = $Root.FindAll($scope::Descendants, $listItemCondition)
                $rows = @()
                for ($i = 0; $i -lt $nodes.Count; $i++) { $rows += $nodes.Item($i) }
                if ($rows.Count -eq 0) { return }
                return $rows
            }

            # Ported from scripts/check-gpui-responsiveness.ps1:139-155: the rail
            # List is the row viewport; the window rectangle is only a fallback.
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

            # Ported from scripts/check-gpui-responsiveness.ps1:174-182.
            function Find-FirstVisibleRow($Root, $WindowRectangle) {
                $rows = @(Get-LibraryRows $Root)
                $viewport = $WindowRectangle
                if ($rows.Count -gt 0) { $viewport = Get-RowViewport $rows[0] $WindowRectangle }
                foreach ($row in $rows) {
                    if (Test-RowVisible $row $viewport) { return $row }
                }
                return $null
            }

            # The observable equivalent of a scroll offset: the first row that
            # intersects the List viewport, its viewport-relative top and height,
            # and the visible name sequence in top order.
            function Get-RailSignature($List) {
                $rows = @(Get-LibraryRows $List)
                $viewport = $List.Current.BoundingRectangle
                $visible = @($rows | Where-Object {
                    $rectangle = $_.Current.BoundingRectangle
                    (!$rectangle.IsEmpty) -and $rectangle.Bottom -gt $viewport.Top -and $rectangle.Top -lt $viewport.Bottom
                } | Sort-Object { $_.Current.BoundingRectangle.Top })
                if ($visible.Count -eq 0) { throw 'No rail row intersects the List viewport; the rail signature is empty.' }
                [pscustomobject]@{
                    First  = $visible[0].Current.Name
                    Top    = [int]($visible[0].Current.BoundingRectangle.Top - $viewport.Top)
                    Height = [int]$visible[0].Current.BoundingRectangle.Height
                    Names  = @($visible | ForEach-Object { $_.Current.Name })
                }
            }

            # The 1.1 s settle from scripts/check-gpui-responsiveness.ps1:400-409,
            # extended with two equal reads so an animating offset is never
            # recorded as the settled signature. The rail is re-found for every read
            # because a UIA rebuild can invalidate the previous element.
            function Get-SettledSignature {
                Start-Sleep -Milliseconds 1100
                $previous = Get-RailSignature (Get-RailList)
                for ($attempt = 0; $attempt -lt 10; $attempt++) {
                    Start-Sleep -Milliseconds 150
                    $current = Get-RailSignature (Get-RailList)
                    if ($current.First -ceq $previous.First -and
                        [Math]::Abs($current.Top - $previous.Top) -le 1 -and
                        [Math]::Abs($current.Height - $previous.Height) -le 1 -and
                        ($current.Names -join "`n") -ceq ($previous.Names -join "`n")) { return $current }
                    $previous = $current
                }
                throw 'The rail signature did not settle after the 1.1 s quiet interval.'
            }

            # 1 px tolerances, matching the responsiveness script's row movement
            # checks (scripts/check-gpui-responsiveness.ps1:404, 436, 464).
            function Assert-SignatureRestored($Expected, $Actual, [string]$Context) {
                if ($Actual.First -cne $Expected.First) { throw "$Context first row is '$($Actual.First)'; expected '$($Expected.First)'." }
                if ([Math]::Abs($Actual.Top - $Expected.Top) -gt 1) { throw "$Context top is $($Actual.Top); expected $($Expected.Top) within 1 px." }
                if ([Math]::Abs($Actual.Height - $Expected.Height) -gt 1) { throw "$Context height is $($Actual.Height); expected $($Expected.Height) within 1 px." }
                if (($Actual.Names -join "`n") -cne ($Expected.Names -join "`n")) {
                    # The offset invariants above already restored within 1 px, so a
                    # Name-sequence difference can only be the boundary row at the
                    # viewport's bottom edge flipping when the remounted rail's pixel
                    # grid differs by 1-2 px (run 51417708241: the restored view kept
                    # the anchor, top, height and order but clipped the tenth row).
                    # Tolerate only that tail row: the actual names must be a strict
                    # prefix of the expected names with at most one fewer row. A
                    # different offset shifts First or the order and still fails.
                    $actualNames = @($Actual.Names)
                    $expectedNames = @($Expected.Names)
                    $tailClipTolerated = $actualNames.Count -gt 0 -and
                        $actualNames.Count -ge ($expectedNames.Count - 1) -and
                        $actualNames.Count -le $expectedNames.Count
                    if ($tailClipTolerated) {
                        for ($nameIndex = 0; $nameIndex -lt $actualNames.Count; $nameIndex++) {
                            if ($actualNames[$nameIndex] -cne $expectedNames[$nameIndex]) { $tailClipTolerated = $false; break }
                        }
                    }
                    if (-not $tailClipTolerated) {
                        throw "$Context visible rows changed: expected [$($expectedNames -join ' | ')] got [$($actualNames -join ' | ')]."
                    }
                    Write-Output ('CDESK-33 probe restore-names expected-count={0} actual-count={1} tail-clip-tolerated=yes' -f $expectedNames.Count, $actualNames.Count)
                }
            }

            # Ported from scripts/check-gpui-responsiveness.ps1:184-220.
            function Find-Progress($Root) {
                $bars = $Root.FindAll($scope::Descendants, $progressCondition)
                for ($i = 0; $i -lt $bars.Count; $i++) {
                    $bar = $bars.Item($i)
                    if (!$bar.Current.IsOffscreen) { return $bar }
                }
                return $null
            }

            function Count-Progress($Root) {
                $bars = $Root.FindAll($scope::Descendants, $progressCondition)
                $count = 0
                for ($i = 0; $i -lt $bars.Count; $i++) {
                    if (!$bars.Item($i).Current.IsOffscreen) { $count++ }
                }
                return $count
            }

            function Count-Named-Control($Root, [string]$Name) {
                $condition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
                return @($Root.FindAll($scope::Descendants, $condition)).Count
            }

            # The app renders the terminal status as one composite name,
            # '<selected profile> · <terminal message>', so the sentence is
            # matched by containment instead of an exact NameProperty.
            function Count-Named-ControlContaining($Root, [string]$Text) {
                $nodes = $Root.FindAll($scope::Descendants, $everything)
                $count = 0
                for ($i = 0; $i -lt $nodes.Count; $i++) {
                    try {
                        $name = $nodes.Item($i).Current.Name
                        if ($null -ne $name -and $name.Contains($Text)) { $count++ }
                    } catch [System.Windows.Automation.ElementNotAvailableException] { }
                }
                return $count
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

            function Get-ActivityState($Root) {
                [pscustomobject]@{
                    Progress = Count-Progress $Root
                    Cancel   = Count-Named-Control $Root 'Cancel'
                    Start    = ($null -ne (Find-Control $Root 'Start synthetic activity' 'Button'))
                    Terminal = Count-Named-ControlContaining $Root $cancelTerminalMessage
                }
            }

            # Running shape: one visible progress bar, one Cancel, no Start and no
            # terminal message. The terminal predicates being false here is the
            # pre-ack guard that keeps the post-cancel zeros from passing vacuously.
            function Assert-ActivityRunning($Root, [string]$Context) {
                return Wait-Value {
                    $current = Get-ActivityState $Root
                    if ($current.Progress -eq 1 -and $current.Cancel -eq 1 -and !$current.Start -and $current.Terminal -eq 0) { $current }
                } "$Context did not expose exactly one visible progress bar and one Cancel with Start and the terminal message absent."
            }

            # Derive a populated query from live names: the substring of length
            # >= 2 shared by the most rows (at least 8), else the single character
            # with the most matches.
            function Get-PopulatedQuery([string[]]$Names) {
                if ($Names.Count -eq 0) { throw 'No rail row names were available to derive a populated query.' }
                # A punctuation-only or blank row name (the large fixture renders
                # one as ', ') must never seed or become the query: a case-
                # insensitive substring count spans every composite row name, yet
                # the in-app search cannot match punctuation-only text and the
                # no-match status stays visible.
                $sample = $Names | Sort-Object Length | Where-Object { $_ -cmatch '[A-Za-z0-9]' } | Select-Object -First 1
                if (!$sample) { throw 'No rail row name contained alphanumeric characters to derive a populated query.' }
                $best = $null
                $bestCount = 0
                for ($length = $sample.Length; $length -ge 2; $length--) {
                    for ($offset = 0; $offset -le $sample.Length - $length; $offset++) {
                        $candidate = $sample.Substring($offset, $length).Trim()
                        if (!$candidate -or $candidate -cnotmatch '[A-Za-z0-9]') { continue }
                        $count = @($Names | Where-Object { $_.IndexOf($candidate, [StringComparison]::OrdinalIgnoreCase) -ge 0 }).Count
                        if ($count -gt $bestCount) { $best = $candidate; $bestCount = $count }
                    }
                }
                if ($bestCount -ge 8) { return $best }
                foreach ($character in @($sample.ToCharArray() | Sort-Object -Unique)) {
                    $text = [string]$character
                    if ($text -cnotmatch '[A-Za-z0-9]') { continue }
                    $count = @($Names | Where-Object { $_.IndexOf($text) -ge 0 }).Count
                    if ($count -gt $bestCount) { $best = $text; $bestCount = $count }
                }
                if ($bestCount -lt 2) { throw "No populated query could be derived; the best candidate '$best' matched $bestCount rows." }
                return $best
            }

            function Get-SelectedRows($Root) {
                return @(Get-LibraryRows $Root | Where-Object {
                    $pattern = $null
                    if ($_.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) { $pattern.Current.IsSelected } else { $false }
                })
            }

            # Two equal FocusedElement reads before any assertion: the Home tab
            # origin is queued for the next paint after Back, so a single read can
            # still see the transient detail fallback.
            function Get-SettledFocusedElement {
                $previous = $null
                for ($attempt = 0; $attempt -lt 40; $attempt++) {
                    $current = $uia::FocusedElement
                    $descriptor = $null
                    if ($current) {
                        $descriptor = '{0}|{1}' -f $current.Current.ControlType.ProgrammaticName, $current.Current.Name
                    }
                    if ($null -ne $previous -and $descriptor -eq $previous) { return $current }
                    $previous = $descriptor
                    Start-Sleep -Milliseconds 150
                }
                throw "The focused element did not settle; last observed '$previous'."
            }

            function Assert-HomeTabFocus([string]$Context) {
                $focused = Get-SettledFocusedElement
                if (!$focused) { throw "$Context has no focused UIA element." }
                $type = $focused.Current.ControlType.ProgrammaticName
                if ($type -eq 'ControlType.ListItem') { throw "$Context settled focus on a rail ListItem; a focused row auto-reveals and corrupts the scroll measurement." }
                if ($focused.Current.Name -cne 'Home') { throw "$Context settled focus on '$($focused.Current.Name)' ($type), expected the Home surface tab." }
                if ($type -ne 'ControlType.TabItem' -and $type -ne 'ControlType.Tab') { throw "$Context settled focus on Home but its type is $type, not a surface tab." }
                return $focused
            }

            # Wheel input and the ScrollItemPattern fallback from
            # scripts/check-gpui-responsiveness.ps1:411-428 and 449-458.
            function Invoke-RailWheelBurst([string]$FromFirst) {
                for ($event = 1; $event -le 6; $event++) {
                    $list = Get-RailList
                    $viewport = $list.Current.BoundingRectangle
                    $x = [int]($viewport.Left + ($viewport.Width / 2))
                    $y = [int]($viewport.Top + ($viewport.Height / 2))
                    [GpuiTestWindows]::Wheel($roundTripHwnd, $x, $y, -120)
                    Start-Sleep -Milliseconds 80
                    if ((Get-RailSignature (Get-RailList)).First -cne $FromFirst) { return $event }
                }
                return 0
            }

            function Invoke-RailIntoViewFallback([string]$FromFirst) {
                $rows = @(Get-LibraryRows (Get-RailList) | Sort-Object { $_.Current.BoundingRectangle.Top })
                $candidates = @($rows | Select-Object -Last 2)
                if ($candidates.Count -eq 0) { throw 'Scroll failed: no row was available for the ScrollIntoView fallback.' }
                foreach ($candidate in $candidates) {
                    $candidate.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
                    Start-Sleep -Milliseconds 120
                }
                Wait-Value { if ((Get-RailSignature (Get-RailList)).First -cne $FromFirst) { $true } } 'ScrollIntoView did not change the first visible rail row.' > $null
            }

            $list = Get-RailList
            $rows = @(Get-LibraryRows $list)
            if ($rows.Count -eq 0) { throw 'The large fixture rail exposed no rows.' }
            # Two viewport-heights of 45 px rows with the 2 px gap prove the rail
            # can both overflow and be scrolled to a second offset.
            if ($rows.Count * 47 -le 2 * $list.Current.BoundingRectangle.Height) {
                throw "The large fixture rail does not overflow two viewports: $($rows.Count) rows x 47 px in a $([int]$list.Current.BoundingRectangle.Height) px viewport."
            }
            $roundTripQuery = Get-PopulatedQuery @($rows | ForEach-Object { $_.Current.Name })
            Set-Value $railSearch $roundTripQuery
            Wait-Value { (Read-Value $railSearch) -ceq $roundTripQuery } "The library search did not accept '$roundTripQuery'." > $null
            Wait-Value { $null -eq (Find-Control $roundTripMain 'No matching instances' 'StatusBar') } 'The populated query left the no-match status visible.' 60000 > $null
            $filteredRows = Wait-Value {
                $current = @(Get-LibraryRows (Get-RailList))
                if ($current.Count -ge 8) { $current }
            } "The populated query '$roundTripQuery' kept fewer than 8 rows."
            $filteredNames = @($filteredRows | ForEach-Object { $_.Current.Name })

            # Cold baseline: the settled rail shape at scroll offset 0 for the
            # same query. Offset 0 is established structurally below: the first
            # visible row is fully visible and is the first filtered row. The
            # first hosted measurement (run 51405681993) observed top 16 and
            # height 30 — the List element includes non-row chrome above the
            # first row and the ListItem box is not the 45 px rail Button
            # border box (crates/gpui-launcher/src/view.rs:657) — so absolute
            # pixel expectations (0/8/45) are not asserted; the receipt below
            # records the measured geometry and the roundtrip invariants stay
            # relative to the measured baseline.
            $cold = Get-SettledSignature
            $roundTripSignatures['cold'] = $cold
            # Bounded numeric observation receipt (integers only, fixed format) so a
            # hosted prerequisite failure reports the measured cold geometry.
            Write-Output ('CDESK-33 cold-geometry observed-top={0} observed-height={1}' -f [int]$cold.Top, [int]$cold.Height)
            $list = Get-RailList
            $coldRow = Find-FirstVisibleRow $list $list.Current.BoundingRectangle
            if (!$coldRow) { throw 'No fully visible rail row was found at the cold baseline.' }
            if ($coldRow.Current.Name -cne $filteredNames[0]) { throw "The cold baseline first visible row is '$($coldRow.Current.Name)', not the first filtered row '$($filteredNames[0])'." }
            if ($cold.First -cne $filteredNames[0]) { throw "The cold signature first row is '$($cold.First)', not the first filtered row '$($filteredNames[0])'." }
            Write-Cdesk33Stage 'roundtrip-library-prerequisites' 'completed'
            Write-Cdesk33Stage 'roundtrip-first-offset' 'started'

            Confirm-KeyTargetForeground $roundTripHwnd
            $wheelEvents = Invoke-RailWheelBurst $cold.First
            $fallbackUsed = $wheelEvents -eq 0
            $roundTripSignatures['wheel_events'] = $wheelEvents
            $roundTripSignatures['fallback_used'] = $fallbackUsed
            if ($fallbackUsed) {
                # State-restore attempt only: a ScrollIntoView scroll is not a
                # wheel result and must never satisfy the scrolled assertions.
                Invoke-RailIntoViewFallback $cold.First
                throw "The wheel burst produced no scroll after six WM_MOUSEWHEEL events; the first visible row is still '$($cold.First)'. The ScrollIntoView fallback is a state-restore attempt only."
            }
            $scrolled = Get-SettledSignature
            $roundTripSignatures['scrolled'] = $scrolled
            if ($scrolled.First -ceq $cold.First) { throw "The rail did not scroll: the first visible row is still '$($cold.First)'." }
            # A clipped-row height assertion would be a tautology: GPUI reports
            # the unclipped full-box rectangle for a row scrolled partly out of
            # view, and the measured ListItem height (30) is below the stale 45
            # px constant. Scroll evidence is the first-row change above plus
            # the restored-signature equality later; this receipt records the
            # scrolled geometry for attribution.
            Write-Output ('CDESK-33 scrolled-geometry observed-top={0} observed-height={1}' -f [int]$scrolled.Top, [int]$scrolled.Height)

            # Select a middle visible row, not the first, so a reset that clears the
            # selection or re-selects the top row fails the single-selection check.
            if ($scrolled.Names.Count -lt 2) { throw 'Fewer than two rail rows were visible for the mid-list selection.' }
            $middleIndex = [int][Math]::Floor($scrolled.Names.Count / 2)
            $roundTripSelected = $scrolled.Names[$middleIndex]
            if ($roundTripSelected -ceq $scrolled.First) { throw "The middle visible row '$roundTripSelected' is the first visible row." }
            $selectedRow = @(Get-LibraryRows (Get-RailList) | Where-Object { $_.Current.Name -ceq $roundTripSelected }) | Select-Object -First 1
            if (!$selectedRow) { throw "The middle visible row '$roundTripSelected' is not in the rail tree." }
            Select-Control $selectedRow
            Wait-Value {
                $row = @(Get-LibraryRows (Get-RailList) | Where-Object { $_.Current.Name -ceq $roundTripSelected }) | Select-Object -First 1
                $pattern = $null
                if ($row -and $row.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern) -and $pattern.Current.IsSelected) { $true }
            } "The row '$roundTripSelected' did not report selection." > $null
            Wait-Value {
                $found = @(Get-SelectedRows (Get-RailList))
                if ($found.Count -eq 1 -and $found[0].Current.Name -ceq $roundTripSelected) { $found }
            } "The rail did not settle on exactly one selected row named '$roundTripSelected'." > $null
            # The product does not move focus when a rail row is selected: the
            # selection callback only updates state, so focus stays on the row
            # button. Record the settled focus as a probe receipt instead of
            # asserting a focus move the product never performs; the workspace
            # controls found below prove the detail pane is live.
            $focusAfterSelect = 'unknown'
            for ($attempt = 0; $attempt -lt 6; $attempt++) {
                $candidate = $uia::FocusedElement
                if ($candidate) {
                    $focusAfterSelect = '{0}|{1}' -f $candidate.Current.ControlType.ProgrammaticName, $candidate.Current.Name
                }
                Start-Sleep -Milliseconds 150
            }
            Write-Output ('CDESK-33 probe focus-after-select={0}' -f $focusAfterSelect)

            $startButton = Wait-Value {
                $button = Find-Control $roundTripMain 'Start synthetic activity' 'Button'
                if ($button -and $button.Current.IsEnabled) { $button }
            } 'The synthetic activity command is unavailable.'
            Invoke-Control $startButton
            [void](Assert-ActivityRunning $roundTripMain 'The started activity')
            $progress0 = Get-ProgressValue $roundTripMain
            if (!$progress0) { throw 'The running activity exposed no progress value.' }

            # Leave through the Home surface tab, keeping the task alive.
            Select-Surface $roundTripMain 'Home'
            Wait-Value { Find-ControlPrefix $roundTripMain 'Choose an instance or destination' 'Button' } 'The Home destination picker did not appear.' > $null
            [void](Assert-ActivityRunning $roundTripMain 'The activity on Home')
            Write-Cdesk33Stage 'roundtrip-first-offset' 'completed'
            Write-Cdesk33Stage 'roundtrip-first-restore' 'started'

            # Return by Back (Escape). The Home tab holds focus after the click, so
            # Escape is not consumed by a text field.
            [GpuiTestWindows]::PressInWindow($roundTripHwnd, 0x1B)
            $list = Wait-Value { Find-Control $roundTripMain 'Local instances' 'List' } 'Back did not return the Library rail List.'
            $railSearch = Wait-Value { Find-Control $roundTripMain 'Find an instance' } 'Back did not return the library search field.'
            Wait-Value { (Read-Value $railSearch) -ceq $roundTripQuery } "Back did not restore the query '$roundTripQuery'." > $null
            $restored = Get-SettledSignature
            $roundTripSignatures['restored'] = $restored

            # The five invariants.
            if ((Read-Value $railSearch) -cne $roundTripQuery) { throw "Query invariant failed: expected '$roundTripQuery', read '$(Read-Value $railSearch)'." }
            $restoredSelected = @(Get-SelectedRows (Get-RailList))
            $restoredNames = @($restoredSelected | ForEach-Object { $_.Current.Name })
            if ($restoredSelected.Count -ne 1 -or $restoredSelected[0].Current.Name -cne $roundTripSelected) {
                throw "Selection invariant failed: expected only '$roundTripSelected' selected; found [$($restoredNames -join ' | ')]."
            }
            Assert-SignatureRestored $scrolled $restored 'The restored rail signature'
            if ($restored.First -ceq $cold.First) { throw "Scroll invariant failed: the restored first row '$($restored.First)' equals the cold baseline." }
            [void](Assert-HomeTabFocus 'After Back')
            [void](Assert-ActivityRunning $roundTripMain 'The activity after Back')
            Write-Cdesk33Stage 'roundtrip-first-restore' 'completed'
            Write-Cdesk33Stage 'roundtrip-second-offset' 'started'

            # Second-offset control (plan F): a second burst S2 must be the value
            # restored by the next round trip, not the stale S1.
            if ((Get-ActivityState $roundTripMain).Start) { throw 'The synthetic activity finished before the second-offset control; a restored constant could pass.' }
            Confirm-KeyTargetForeground $roundTripHwnd
            $secondBurst = Invoke-RailWheelBurst $restored.First
            $secondFallbackUsed = $secondBurst -eq 0
            $roundTripSignatures['second_wheel_events'] = $secondBurst
            $roundTripSignatures['second_fallback_used'] = $secondFallbackUsed
            if ($secondFallbackUsed) {
                # Same guard as the first offset: the fallback may restore
                # state but can never stand in for the second wheel burst.
                Invoke-RailIntoViewFallback $restored.First
                throw "The second wheel burst produced no scroll after six WM_MOUSEWHEEL events; the first visible row is still '$($restored.First)'. The ScrollIntoView fallback is a state-restore attempt only."
            }
            $second = Get-SettledSignature
            $roundTripSignatures['second'] = $second
            if ($second.First -ceq $restored.First) { throw "The second wheel burst did not move the rail past '$($restored.First)'." }
            Select-Surface $roundTripMain 'Home'
            Wait-Value { Find-ControlPrefix $roundTripMain 'Choose an instance or destination' 'Button' } 'The Home destination picker did not appear for the second round trip.' > $null
            [GpuiTestWindows]::PressInWindow($roundTripHwnd, 0x1B)
            $list = Wait-Value { Find-Control $roundTripMain 'Local instances' 'List' } 'Back did not return the Library rail List on the second round trip.'
            $railSearch = Wait-Value { Find-Control $roundTripMain 'Find an instance' } 'Back did not return the library search field on the second round trip.'
            Wait-Value { (Read-Value $railSearch) -ceq $roundTripQuery } 'Back did not restore the query on the second round trip.' > $null
            $secondRestored = Get-SettledSignature
            $roundTripSignatures['secondRestored'] = $secondRestored
            Assert-SignatureRestored $second $secondRestored 'The second restored rail signature'
            if ($secondRestored.First -ceq $restored.First) { throw "The second round trip restored the stale first offset '$($restored.First)' instead of '$($second.First)'." }
            $secondRestoredSelected = @(Get-SelectedRows (Get-RailList))
            $secondRestoredNames = @($secondRestoredSelected | ForEach-Object { $_.Current.Name })
            if ($secondRestoredSelected.Count -ne 1 -or $secondRestoredSelected[0].Current.Name -cne $roundTripSelected) {
                throw "Selection invariant failed: expected only '$roundTripSelected' selected; found [$($secondRestoredNames -join ' | ')]."
            }
            [void](Assert-HomeTabFocus 'After the second Back')
            [void](Assert-ActivityRunning $roundTripMain 'The activity after the second Back')
            Write-Cdesk33Stage 'roundtrip-second-offset' 'completed'
            Write-Cdesk33Stage 'roundtrip-cancel' 'started'

            # Cleanup: cancel and assert the terminal state so a silently finished
            # task cannot pass the running assertions above.
            $cancelButton = Wait-Value {
                $button = Find-Control $roundTripMain 'Cancel' 'Button'
                if ($button -and $button.Current.IsEnabled -and !$button.Current.IsOffscreen) { $button }
            } 'Cancel is unavailable while the synthetic activity runs.'
            Invoke-Control $cancelButton
            $script:cancelProbe = 'not-polled'
            $cancelSettle = [Diagnostics.Stopwatch]::StartNew()
            Wait-Value {
                $start = Find-Control $roundTripMain 'Start synthetic activity' 'Button'
                $progressCount = Count-Progress $roundTripMain
                $cancelCount = Count-Named-Control $roundTripMain 'Cancel'
                $terminalCount = Count-Named-ControlContaining $roundTripMain $cancelTerminalMessage
                $script:cancelProbe = 'start-enabled={0} progress={1} cancel={2} terminal={3}' -f [bool]($start -and $start.Current.IsEnabled), $progressCount, $cancelCount, $terminalCount
                if ($start -and $start.Current.IsEnabled -and
                    $progressCount -eq 0 -and
                    $cancelCount -eq 0 -and
                    $terminalCount -eq 1) { $true }
            } 'Cancel did not restore Start with zero progress, zero Cancel and exactly one terminal message.' 60000 > $null
            $cancelSettle.Stop()
            Write-Output ('CDESK-33 probe cancel-terminal settled-milliseconds={0}' -f $cancelSettle.ElapsedMilliseconds)
            Write-Cdesk33Stage 'roundtrip-cancel' 'completed'
            'PASS Windows UIA kept the populated query, selected instance, clipped rail offset and running task across a Home/Library round trip.'
            'PASS Windows UIA restored the refreshed second rail offset instead of the stale first one.'
        } catch {
            Write-Output ('CDESK-33 probe cancel-last-state={0}' -f $script:cancelProbe)
            if ($null -ne $roundTripMain) {
                $cancelCandidates = @()
                try {
                    $nodes = $roundTripMain.FindAll($scope::Descendants, $everything)
                    for ($i = 0; $i -lt $nodes.Count; $i++) {
                        try {
                            $name = $nodes.Item($i).Current.Name
                            if ($name -and $name -match 'cancel') {
                                $cancelCandidates += $name.Substring(0, [Math]::Min(80, $name.Length))
                            }
                            if ($cancelCandidates.Count -ge 6) { break }
                        } catch [System.Windows.Automation.ElementNotAvailableException] { }
                    }
                } catch { }
                Write-Output ('CDESK-33 probe cancel-candidates={0}' -f ($cancelCandidates -join ' | '))
            }
            # Evidence on failure: the UIA tree and every signature reached so far.
            try {
                if ($null -ne $roundTripMain) {
                    Save-Tree $roundTripMain (Join-Path $evidence 'library-roundtrip-failure.uia.txt') > $null
                }
                $roundTripSignatures['query'] = $roundTripQuery
                $roundTripSignatures['selected'] = $roundTripSelected
                $roundTripSignatures | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8 (Join-Path $evidence 'library-roundtrip-signatures.json')
            } catch {
            }
            throw
        } finally {
            if (!$roundTripProcess.HasExited) {
                $roundTripProcess.Kill()
                $roundTripProcess.WaitForExit()
            }
        }
    }
    # CDESK-136 / slice-2 migration preview. Home's Import instance entry is the
    # only route to the dialog: it opens the platform folder picker and previews
    # the chosen directory. The picker is a platform control, so the witness
    # supplies only the verified fixture path through its writable folder field
    # and confirms with its 'Select Folder' button (AutomationId 1,
    # ControlType Button; the bare id also matches shell list items). Everything
    # inside the Carbon preview is asserted through UIA.
    $migrationRoot = Join-Path $private 'migration-fixture'
    New-Item -ItemType Directory -Path $migrationRoot | Out-Null
    $migrationSeed = Start-Process -FilePath $exe -ArgumentList @('--seed-fixtures', 'migration', '--fixture-root', "`"$migrationRoot`"", '--seed-only') -Wait -PassThru
    if ($migrationSeed.ExitCode -ne 0) { throw "Seeding the migration fixture failed with exit code $($migrationSeed.ExitCode)." }

    # The pristine Prism twin is the happy path. A copy with an out-of-range
    # heap and window is the refusal path: both rows must refuse and the record
    # must stay unpublishable.
    $prismSource = Join-Path $migrationRoot 'source\forest-prism'
    $refusedSource = Join-Path $migrationRoot 'source\forest-refused'
    Copy-Item -LiteralPath $prismSource -Destination $refusedSource -Recurse
    $refusedConfig = Join-Path $refusedSource 'instance.cfg'
    $configText = [IO.File]::ReadAllText($refusedConfig)
    foreach ($swap in @(
            @('MaxMemAlloc=4096', 'MaxMemAlloc=128'),
            @('MinecraftWinWidth=1280', 'MinecraftWinWidth=8000'),
            @('MinecraftWinHeight=720', 'MinecraftWinHeight=300')
        )) {
        if (-not $configText.Contains($swap[0])) { throw "The migration fixture config no longer contains '$($swap[0])'." }
        $configText = $configText.Replace($swap[0], $swap[1])
    }
    [IO.File]::WriteAllText($refusedConfig, $configText, [Text.UTF8Encoding]::new($false))

    # A fresh fixture root starts in Worlds mode; Home only renders the
    # first-instance launchbox commands in Instances mode.
    $migrationModeDir = Join-Path $migrationRoot 'personal'
    New-Item -ItemType Directory -Path $migrationModeDir -Force | Out-Null
    [IO.File]::WriteAllText((Join-Path $migrationModeDir 'library-mode.json'), '{"version":1,"mode":"instances"}', [Text.UTF8Encoding]::new($false))

    function Get-TreeDigest([string]$Root) {
        $lines = foreach ($file in (Get-ChildItem -LiteralPath $Root -Recurse -Force | Sort-Object FullName)) {
            $relative = $file.FullName.Substring($Root.Length).TrimStart('\')
            if ($file.PSIsContainer) { "directory $relative"; continue }
            "$relative $((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash)"
        }
        @($lines) -join "`n"
    }
    function Get-InstancesState([string]$Root) {
        if (-not (Test-Path -LiteralPath $Root)) { return '<absent>' }
        Get-TreeDigest $Root
    }
    # Distinct synthetic markers let the import witness distinguish the two worlds.
    $alphaSource = Join-Path $prismSource 'minecraft\saves\Alpha\level.dat'
    $betaSource = Join-Path $prismSource 'minecraft\saves\Beta\level.dat'
    [IO.File]::AppendAllText($alphaSource, "Alpha witness`n")
    [IO.File]::AppendAllText($betaSource, "Beta witness`n")
    $prismDigest = Get-TreeDigest $prismSource
    $refusedDigest = Get-TreeDigest $refusedSource
    $instancesPath = Join-Path $migrationRoot 'instances-v1'

    function Test-FolderFieldIdentity($Field) {
        # The SDK's Dlgs.h defines edt1 (1152) and cmb13 (1148). The
        # Common Item Dialog may instead expose the Folder label through UIA.
        $current = $Field.Current
        if ($current.AutomationId -in @('1152', '1148', 'FileNameControlHost')) { return $true }
        $label = $current.LabeledBy
        $folderName = '^(Folder( name)?|File name)\s*:?$'
        return ($current.Name -match $folderName -or ($label -and $label.Current.Name -match $folderName))
    }

    function Test-WritablePickerValue($Field) {
        $pattern = $null
        return ($Field.Current.IsEnabled -and !$Field.Current.IsOffscreen -and
            $Field.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern) -and
            !$pattern.Current.IsReadOnly)
    }

    function Find-NativeFolderField($Dialog) {
        $editType = [System.Windows.Automation.PropertyCondition]::new($uia::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)
        $comboType = [System.Windows.Automation.PropertyCondition]::new($uia::ControlTypeProperty, [System.Windows.Automation.ControlType]::ComboBox)
        $inputs = $Dialog.FindAll($scope::Descendants, [System.Windows.Automation.OrCondition]::new($editType, $comboType))
        $candidates = @{}
        foreach ($field in $inputs) {
            if (!(Test-FolderFieldIdentity $field)) { continue }
            $target = $field
            if ($field.Current.ControlType -eq [System.Windows.Automation.ControlType]::ComboBox) {
                # A labelled combo and its edit represent a single input.
                $children = @($field.FindAll($scope::Descendants, $editType) | Where-Object { Test-WritablePickerValue $_ })
                if ($children.Count -gt 1) { throw 'The native folder combo has multiple writable edits.' }
                if ($children.Count -eq 1) { $target = $children[0] }
            }
            if (Test-WritablePickerValue $target) {
                $candidates[($target.GetRuntimeId() -join '.')] = $target
            }
        }
        if ($candidates.Count -gt 1) { throw 'The native folder picker exposed ambiguous folder inputs.' }
        if ($candidates.Count -eq 1) { return @($candidates.Values)[0] }
    }

    function Find-FolderConfirmation($Dialog) {
        $condition = [System.Windows.Automation.PropertyCondition]::new($uia::AutomationIdProperty, '1')
        $buttons = @($Dialog.FindAll($scope::Descendants, $condition) | Where-Object {
                $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and
                $_.Current.IsEnabled -and !$_.Current.IsOffscreen
            })
        if ($buttons.Count -gt 1) { throw 'The native folder picker has multiple confirmation buttons.' }
        if ($buttons.Count -eq 1) { return $buttons[0] }
    }

    # Failure evidence only. Emit fixed UI vocabulary and small numeric control
    # IDs. Unknown identifiers get per-report aliases, never their raw contents.
    function Get-PickerStructureToken([string]$Text, [hashtable]$Aliases) {
        if (!$Text) { return 'empty' }
        if ($Text -cmatch '\A[0-9]{1,5}\z' -or $Text -cin @(
                '#32770', 'DirectUIHWND', 'DUIViewWndClassName', 'DUIListView',
                'ComboBox', 'ComboBoxEx32', 'Edit', 'Button', 'Static', 'ToolbarWindow32',
                'FileNameControlHost', 'FileNameControl', 'FileNameEdit', 'FileNameCombo',
                'Address Band Root', 'AddressEditBox', 'Breadcrumb Parent', 'SearchEditBox',
                'SearchBox', 'SearchBoxControl', 'CtrlNotifySink', 'NamespaceTreeControl',
                'SHELLDLL_DefView', 'ShellTabWindowClass', 'ExplorerBrowserControl',
                'AppControlHost', 'CommandModule', 'ItemsView', 'FolderView',
                'DropDownButton', 'OkButton', 'CancelButton', 'FileTypeControlHost',
                'WorkerW', 'ReBarWindow32', 'SysTreeView32', 'SysListView32', 'RichEdit20W'
            )) { return $Text }
        if (!$Aliases.ContainsKey($Text)) { $Aliases[$Text] = "other-$($Aliases.Count + 1)" }
        return $Aliases[$Text]
    }

    function Get-PickerStaticLabel($Element) {
        if (!$Element) { return $null }
        $name = $Element.Current.Name
        if ($name -cin @('Folder', 'Folder:', 'Folder name:', 'File name:', 'File name',
                'Select Folder', 'Choose Folder', 'Open', 'Select', 'OK', 'Cancel',
                'Address', 'Address:', 'Search', 'New folder', 'Up', 'Back', 'Forward')) {
            return $name
        }
        return $null
    }

    # Diagnostic only. UIA can omit child HWNDs. Correlate direct IDOK and
    # nested controls by report-local indices without reading text or values.
    function Get-NativePickerStructure([IntPtr]$DialogHwnd, $Process, [hashtable]$Aliases) {
        $children = [GpuiTestWindows]::PickerChildren($DialogHwnd)
        $idOk = [GpuiTestWindows]::GetDlgItem($DialogHwnd, 1)
        $snapshot = [ordered]@{
            idOkFound = $idOk -ne [IntPtr]::Zero
            idOkIndex = [array]::IndexOf($children, $idOk)
            dialogBounds = [GpuiTestWindows]::RelativeBounds($DialogHwnd, $DialogHwnd)
            children = @()
            unavailable = 0
        }
        for ($i = 0; $i -lt $children.Length; $i++) {
            $child = $children[$i]
            if (![GpuiTestWindows]::IsChild($DialogHwnd, $child) -or
                ![GpuiTestWindows]::HasProcess($child, $Process.Id)) {
                $snapshot.unavailable++
                continue
            }
            $parent = [GpuiTestWindows]::GetParent($child)
            $class = Get-PickerStructureToken ([GpuiTestWindows]::WindowClass($child)) $Aliases
            $id = [GpuiTestWindows]::GetDlgCtrlID($child)
            $row = [ordered]@{
                index = $i
                parentIndex = [array]::IndexOf($children, $parent)
                directChild = $parent -eq $DialogHwnd
                ownerIsPicker = [GpuiTestWindows]::Owner($child) -eq $DialogHwnd
                class = $class
                controlId = if ($id -ge -1 -and $id -le 65535) { $id } else { 'other' }
                isIdOk = $child -eq $idOk
                visible = [GpuiTestWindows]::IsWindowVisible($child)
                enabled = [GpuiTestWindows]::IsWindowEnabled($child)
                relativeXYWH = [GpuiTestWindows]::RelativeBounds($DialogHwnd, $child)
            }
            if ($child -eq $idOk -or $class -in @('Edit', 'ComboBox', 'ComboBoxEx32', 'Button')) {
                try {
                    $element = $uia::FromHandle($child)
                    $row.uiaType = $element.Current.ControlType.ProgrammaticName
                    $row.uiaId = Get-PickerStructureToken $element.Current.AutomationId $Aliases
                    $row.uiaHandleMatches = [IntPtr]::new($element.Current.NativeWindowHandle) -eq $child
                    $row.valuePattern = $element.GetCurrentPropertyValue($uia::IsValuePatternAvailableProperty) -eq $true
                    $row.invokePattern = $element.GetCurrentPropertyValue($uia::IsInvokePatternAvailableProperty) -eq $true
                } catch { $row.uiaUnavailable = $true }
            }
            $snapshot.children += $row
        }
        return $snapshot
    }

    function Write-FolderPickerDiagnostics($Dialog, $Process, [string]$Title, $Main) {
        $walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
        $hwnd = [IntPtr]::new($Dialog.Current.NativeWindowHandle)
        $origin = $Dialog.Current.BoundingRectangle
        $aliases = @{}
        $report = [ordered]@{
            windowClass = Get-PickerStructureToken ([GpuiTestWindows]::WindowClass($hwnd)) $aliases
            expectedOwner = [GpuiTestWindows]::Owner($hwnd) -eq [IntPtr]::new($Main.Current.NativeWindowHandle)
            expectedProcess = [GpuiTestWindows]::HasProcess($hwnd, $Process.Id)
            expectedTitle = [GpuiTestWindows]::Title($hwnd) -ceq $Title
            confirmationCount = 0
            unavailable = 0
            controls = @()
        }
        if ($report.windowClass -eq '#32770' -and $report.expectedOwner -and $report.expectedProcess -and $report.expectedTitle) {
            try { $report.native = Get-NativePickerStructure $hwnd $Process $aliases }
            catch { $report.nativeUnavailable = $true }
        }
        foreach ($field in $Dialog.FindAll($scope::Descendants, $everything)) {
            try {
                $current = $field.Current
                $type = $current.ControlType.ProgrammaticName
                if ($type -notin @('ControlType.Edit', 'ControlType.ComboBox', 'ControlType.Button')) { continue }
                $confirmation = $type -eq 'ControlType.Button' -and $current.AutomationId -eq '1' -and
                    $current.IsEnabled -and !$current.IsOffscreen
                if ($confirmation) { $report.confirmationCount++ }
                $pattern = $null
                $hasValue = $field.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)
                $path = @()
                $node = $field
                for ($depth = 0; $node -and $depth -lt 16; $depth++) {
                    $info = $node.Current
                    $bounds = $info.BoundingRectangle
                    $native = [IntPtr]::new($info.NativeWindowHandle)
                    $path += [ordered]@{
                        type = $info.ControlType.ProgrammaticName
                        id = Get-PickerStructureToken $info.AutomationId $aliases
                        class = Get-PickerStructureToken $info.ClassName $aliases
                        hwndClass = if ($native -ne [IntPtr]::Zero) {
                            Get-PickerStructureToken ([GpuiTestWindows]::WindowClass($native)) $aliases
                        }
                        label = Get-PickerStaticLabel $node
                        labelledBy = Get-PickerStaticLabel $info.LabeledBy
                        relativeXYWH = if (!$bounds.IsEmpty -and !$origin.IsEmpty) {
                            [int]($bounds.X - $origin.X), [int]($bounds.Y - $origin.Y), [int]$bounds.Width, [int]$bounds.Height
                        }
                    }
                    if ([System.Windows.Automation.Automation]::Compare($node, $Dialog)) { break }
                    $node = $walker.GetParent($node)
                }
                $report.controls += [ordered]@{
                    enabled = $current.IsEnabled
                    offscreen = $current.IsOffscreen
                    valuePattern = $hasValue
                    readOnly = if ($hasValue) { $pattern.Current.IsReadOnly }
                    folderIdentity = Test-FolderFieldIdentity $field
                    confirmation = $confirmation
                    rawAncestorsFromSelf = $path
                }
            } catch { $report.unavailable++ }
        }
        $report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $evidence 'migration-picker-structure.json') -Encoding utf8
        Write-Host "Picker structure saved for $($report.controls.Count) controls, $($report.confirmationCount) confirmation matches, $($report.unavailable) unavailable."
    }

    # Supply the one folder path a person would choose and confirm it with the
    # picker's own button. The dialog may either return the typed folder or
    # navigate into it first, so the confirm is retried while the dialog lives.
    function Select-NativeFolder($Process, [string]$Title, [string]$Path) {
        if ($Path -cnotin @($prismSource, $refusedSource) -or !(Test-Path -LiteralPath $Path -PathType Container)) {
            throw 'Folder selection requires one of the two seeded migration fixtures.'
        }
        $dialog = Wait-Value { Window-For $Process $Title } "The native folder picker '$Title' did not appear."
        $dialogHwnd = [IntPtr]::new($dialog.Current.NativeWindowHandle)
        $mainHwnd = [IntPtr]::new($migrationMain.Current.NativeWindowHandle)
        try {
            $confirmed = $false
            for ($attempt = 0; $attempt -lt 3 -and -not $confirmed; $attempt++) {
                $route = Wait-Value {
                    $edit = Find-NativeFolderField $dialog
                    if ($edit) { return $edit }
                    if (Find-FolderConfirmation $dialog) { return }
                    $edt1 = [GpuiTestWindows]::GetDlgItem($dialogHwnd, 1152)
                    $idOk = [GpuiTestWindows]::GetDlgItem($dialogHwnd, 1)
                    $pair = [GpuiTestWindows+FolderPicker]::new($dialogHwnd, $mainHwnd, $Process.Id, $Title, $edt1, $idOk)
                    if (!$pair.Ready()) { return }
                    foreach ($child in @($edt1, $idOk)) {
                        $pane = $uia::FromHandle($child)
                        if ([IntPtr]::new($pane.Current.NativeWindowHandle) -ne $child -or
                            $pane.Current.ControlType -ne [System.Windows.Automation.ControlType]::Pane -or
                            $pane.GetCurrentPropertyValue($uia::IsValuePatternAvailableProperty) -ne $false -or
                            $pane.GetCurrentPropertyValue($uia::IsInvokePatternAvailableProperty) -ne $false) { return }
                    }
                    $pair
                } 'The folder picker did not expose a verified folder input and confirmation route.'
                if ($route -is [GpuiTestWindows+FolderPicker]) {
                    $route.ConfirmFixture($Path)
                } else {
                    Set-Value $route $Path
                    Wait-Value { (Read-Value $route) -ceq $Path } 'The native folder field did not echo the full fixture path.' > $null
                    $ok = Wait-Value { Find-FolderConfirmation $dialog } 'The native folder picker did not enable its OK button.'
                    if ((Read-Value $route) -cne $Path) { throw 'The selected folder changed before confirmation.' }
                    try { Invoke-Control $ok } catch [System.Windows.Automation.ElementNotAvailableException] { }
                }
                $deadline = [DateTime]::UtcNow.AddSeconds(3)
                while ([DateTime]::UtcNow -lt $deadline -and [GpuiTestWindows]::IsWindow($dialogHwnd)) {
                    Start-Sleep -Milliseconds 150
                }
                $confirmed = -not [GpuiTestWindows]::IsWindow($dialogHwnd)
            }
            if (-not $confirmed) { throw 'The native folder picker did not return the selected fixture.' }
        } catch {
            try { Write-FolderPickerDiagnostics $dialog $Process $Title $migrationMain } catch { Write-Host 'Picker diagnostics unavailable.' }
            throw
        } finally {
            if ([GpuiTestWindows]::IsWindow($dialogHwnd)) {
                [GpuiTestWindows]::Close($dialogHwnd)
            }
        }
    }

    $migrationTemp = Join-Path $private 'migration-temp'
    New-Item -ItemType Directory -Path $migrationTemp -Force | Out-Null
    $migrationStart = [System.Diagnostics.ProcessStartInfo]::new($exe)
    $migrationStart.Arguments = "--fixture-root `"$migrationRoot`""
    $migrationStart.UseShellExecute = $false
    $migrationStart.EnvironmentVariables['TEMP'] = $migrationTemp
    $migrationStart.EnvironmentVariables['TMP'] = $migrationTemp
    $migrationProcess = [System.Diagnostics.Process]::Start($migrationStart)
    try {
        $migrationMain = Wait-Value { Window-ForPrefix $migrationProcess 'Carbon Desktop' } 'The migration fixture window did not appear.'
        Select-Surface $migrationMain 'Home'
        Save-Tree $migrationMain (Join-Path $evidence 'migration-home.uia.txt') > $null
        $instancesBefore = Get-InstancesState $instancesPath
        $migrationIndex = Join-Path $migrationModeDir 'profiles.json'
        $migrationIndexBefore = (Get-FileHash -LiteralPath $migrationIndex -Algorithm SHA256).Hash
        $pickerTitle = 'Import a Prism or MultiMC instance'
        $migrationFields = @(
            'Instance name', 'Minecraft version', 'Maximum memory', 'Window size',
            'Launch maximized', 'Server address', 'Loader requirement', 'Mods',
            'Config', 'Default configs', 'KubeJS', 'Resource packs', 'Shader packs',
            'Worlds', 'Screenshots', 'options.txt', 'Source files'
        )
        function Get-MigrationRowPattern {
            '^(' + (($migrationFields | ForEach-Object { [regex]::Escape($_) }) -join '|') + '): '
        }
        function Get-MigrationRows($Root) {
            $pattern = Get-MigrationRowPattern
            @($Root.FindAll($scope::Descendants, $everything) | Where-Object { $_.Current.Name -match $pattern })
        }
        function Get-MigrationSummary($Root) {
            @($Root.FindAll($scope::Descendants, $everything) | Where-Object {
                    $_.Current.Name -match '^\d+ mapped · \d+ omitted · \d+ refused$'
                }) | Select-Object -First 1
        }
        function Read-ToggleState($Element) {
            $pattern = $null
            if ($Element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
                return $pattern.Current.ToggleState
            }
            $selection = $Element.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
            if ($selection.Current.IsSelected) { [System.Windows.Automation.ToggleState]::On } else { [System.Windows.Automation.ToggleState]::Off }
        }
        function Toggle-Control($Element) {
            $pattern = $null
            if ($Element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
                $pattern.Invoke()
            } elseif ($Element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
                $pattern.Toggle()
            } else {
                $Element.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
            }
        }
        function Wait-MigrationToggle($Root, [string]$Name, $Expected) {
            Wait-Value {
                try {
                    $candidate = Find-Control $Root $Name 'CheckBox'
                    if ($candidate -and (Read-ToggleState $candidate) -eq $Expected) { $candidate }
                } catch [System.Windows.Automation.ElementNotAvailableException] { }
            } "The migration option '$Name' did not become $Expected."
        }
        function Open-Migration([string]$Source) {
            $opener = Wait-Value {
                $candidate = Find-Control $migrationMain 'Import instance' 'Button'
                if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
            } 'The Home Import instance entry is missing or disabled.'
            [void](Open-Popup { $opener } 'The Home Import instance entry is missing.')
            Select-NativeFolder $migrationProcess $pickerTitle $Source
            $routed = Wait-Value {
                $candidate = Find-Control $migrationMain 'Import instance' 'Button'
                if ($candidate -and -not $candidate.Current.IsEnabled) { $candidate }
            } 'The Home Import instance entry did not disable while the preview opened.'
            Get-OwnedPopup $migrationProcess $migrationMain 'Import instance' 'Migration' $routed
        }

        $opened = Open-Migration $prismSource
        Save-Tree $opened.Element (Join-Path $evidence 'migration-preview.uia.txt') > $null
        Wait-Value { Find-Control $opened.Element 'Forest Migration' } 'The migration preview is missing its source name.' > $null
        Wait-Value { Find-Control $opened.Element 'Prism instance · 1.20.1' } 'The migration preview is missing its typed source shape.' > $null
        Wait-Value { Find-Control $opened.Element 'Preview only. The source instance is read and copied, never changed. Choose Import instance to create a separate Carbon instance.' } 'The migration preview is missing its scope.' > $null
        Wait-Value { Find-Control $opened.Element 'Personal data' } 'The migration preview is missing the Personal data heading.' > $null
        Wait-Value { Find-Control $opened.Element 'Plan' } 'The migration preview is missing the Plan heading.' > $null

        $rows = Wait-Value {
            $found = @(Get-MigrationRows $opened.Element)
            if ($found.Count -eq $migrationFields.Count) { $found }
        } "The migration plan did not expose $($migrationFields.Count) typed rows."
        foreach ($field in $migrationFields) {
            $rowMatches = @($rows | Where-Object { $_.Current.Name.StartsWith("${field}: ", [StringComparison]::Ordinal) })
            if ($rowMatches.Count -ne 1) { throw "Expected one migration row for '$field', found $($rowMatches.Count)." }
        }
        foreach ($expected in @(
                'Instance name: Forest Migration. Mapped exactly.',
                'Minecraft version: 1.20.1. Mapped exactly.',
                'Maximum memory: 4096 MiB. Mapped exactly.',
                'Window size: 1280x720. Mapped exactly.',
                'Server address: play.example.invalid → not imported. Not imported; opt in to include it.',
                'Loader requirement: net.fabricmc.fabric-loader 0.15.11 → recorded as an imported-pack requirement. Mapped exactly.',
                'Mods: 2 files. Mapped exactly.',
                'Worlds: 2 folders → not copied. Not imported; opt in to include it.',
                'Screenshots: 1 file → not copied. Not imported; opt in to include it.',
                'options.txt: options.txt → kept with the source. Not carried in this slice.',
                'Source files: no case-only aliases → accepted. Mapped exactly.'
            )) {
            Wait-Value { Find-Control $opened.Element $expected } "The migration plan is missing the row '$expected'." > $null
        }

        $summary = Wait-Value { Get-MigrationSummary $opened.Element } 'The migration summary is missing.'
        if ($summary.Current.Name -ne '12 mapped · 5 omitted · 0 refused') {
            throw "The migration summary read '$($summary.Current.Name)'; expected '12 mapped · 5 omitted · 0 refused' for the seeded Prism twin."
        }
        # Each discovered world is its own checkbox. Capture the exact names, drive
        # Alpha alone, and keep Beta and the address opt-in out of the plan.
        function Get-MigrationOptions($Root, [string]$Prefix) {
            @($Root.FindAll($scope::Descendants, $everything) | Where-Object {
                    $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::CheckBox -and
                    $_.Current.Name.StartsWith($Prefix, [StringComparison]::Ordinal)
                })
        }
        $worldOptions = Wait-Value {
            $found = @(Get-MigrationOptions $opened.Element 'Include world ')
            if ($found.Count -eq 2) { $found }
        } 'The migration preview did not expose one checkbox per discovered world.'
        $worldNames = @($worldOptions | ForEach-Object { $_.Current.Name } | Sort-Object)
        if (($worldNames -join ', ') -cne 'Include world Alpha, Include world Beta') {
            throw "The migration world checkboxes read '$($worldNames -join ', ')'; expected 'Include world Alpha, Include world Beta'."
        }
        $alpha = Wait-MigrationToggle $opened.Element 'Include world Alpha' ([System.Windows.Automation.ToggleState]::Off)
        Wait-MigrationToggle $opened.Element 'Include world Beta' ([System.Windows.Automation.ToggleState]::Off) > $null
        Wait-MigrationToggle $opened.Element 'Include screenshots (1 file)' ([System.Windows.Automation.ToggleState]::Off) > $null
        $addressOption = Wait-MigrationToggle $opened.Element 'Include server address (play.example.invalid)' ([System.Windows.Automation.ToggleState]::Off)
        if ($addressOption.Current.Name -ne 'Include server address (play.example.invalid)') {
            throw "The migration address checkbox read '$($addressOption.Current.Name)'."
        }
        # Preview only. Do not confirm publication in this witness.
        $alpha.SetFocus()
        Wait-Value { $alpha.Current.HasKeyboardFocus } 'UIA focus did not reach the Include world Alpha checkbox.' > $null
        Toggle-Control $alpha
        $alpha = Wait-MigrationToggle $opened.Element 'Include world Alpha' ([System.Windows.Automation.ToggleState]::On)
        Wait-MigrationToggle $opened.Element 'Include world Beta' ([System.Windows.Automation.ToggleState]::Off) > $null
        Wait-MigrationToggle $opened.Element 'Include server address (play.example.invalid)' ([System.Windows.Automation.ToggleState]::Off) > $null
        Wait-Value {
            $candidate = Get-MigrationSummary $opened.Element
            if ($candidate -and $candidate.Current.Name -eq '13 mapped · 4 omitted · 0 refused') { $candidate }
        } 'The migration summary did not account for the one opted-in world.' > $null
        Wait-Value { Find-Control $opened.Element 'Worlds: Alpha → 1 of 2 folders. Mapped exactly.' } 'The Worlds row did not map exactly the selected world.' > $null
        Save-Tree $opened.Element (Join-Path $evidence 'migration-preview-alpha.uia.txt') > $null
        Toggle-Control $alpha
        Wait-MigrationToggle $opened.Element 'Include world Alpha' ([System.Windows.Automation.ToggleState]::Off) > $null
        Wait-MigrationToggle $opened.Element 'Include world Beta' ([System.Windows.Automation.ToggleState]::Off) > $null
        Wait-Value {
            $candidate = Get-MigrationSummary $opened.Element
            if ($candidate -and $candidate.Current.Name -eq '12 mapped · 5 omitted · 0 refused') { $candidate }
        } 'The migration summary did not return after clearing the world.' > $null
        Wait-Value { Find-Control $opened.Element 'Worlds: 2 folders → not copied. Not imported; opt in to include it.' } 'The Worlds row did not return to the opt-in state.' > $null
        Wait-Value {
            $candidate = Find-Control $opened.Element 'Import instance' 'Button'
            if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
        } 'The migration preview did not expose an enabled Import instance action.' > $null
        'PASS Windows UIA typed the migration plan rows and counts, drove world Alpha and left world Beta and the server address out of the plan.'

        Invoke-PopupClose $opened @('Cancel') 'dismiss' > $null
        Test-PopupReleased $migrationProcess $migrationMain $opened 'Migration' 'dismiss' > $null
        if ((Get-TreeDigest $prismSource) -cne $prismDigest) { throw 'Cancelling the migration preview changed the source fixture.' }
        if ((Get-InstancesState $instancesPath) -cne $instancesBefore) { throw 'Cancelling the migration preview wrote a destination instance.' }
        if ((Get-FileHash -LiteralPath $migrationIndex -Algorithm SHA256).Hash -ne $migrationIndexBefore) { throw 'Cancelling the migration preview changed the profile index.' }
        'PASS Windows UIA returned focus to the Home Import instance entry after Cancel and left the source and destination untouched.'

        $opened = Open-Migration $refusedSource
        Save-Tree $opened.Element (Join-Path $evidence 'migration-refused.uia.txt') > $null
        foreach ($expected in @(
                'Maximum memory: 128 MiB → 512 to 16384 MiB. 128 MiB is outside 512 to 16384 MiB.',
                'Window size: 8000x300 → width 320 to 7680, height 240 to 4320 pixels. 8000x300 is outside width 320 to 7680, height 240 to 4320.'
            )) {
            Wait-Value { Find-Control $opened.Element $expected } "The refused migration plan is missing '$expected'." > $null
        }
        Wait-Value { Find-Control $opened.Element 'Import is unavailable until the refused rows are resolved. Cancel keeps the source unchanged.' } 'The refused migration preview is missing its blocked alert.' > $null
        $refusedSummary = Wait-Value {
            $candidate = Get-MigrationSummary $opened.Element
            if ($candidate -and $candidate.Current.Name -eq '10 mapped · 5 omitted · 2 refused') { $candidate }
        } 'The refused migration summary did not read 10 mapped · 5 omitted · 2 refused.'
        $importAction = Wait-Value { Find-Control $opened.Element 'Import instance' 'Button' } 'The refused migration preview is missing the Import instance action.'
        if ($importAction.Current.IsEnabled) { throw 'The refused migration preview left Import instance enabled.' }
        Invoke-PopupClose $opened @('Cancel') 'escape' > $null
        Test-PopupReleased $migrationProcess $migrationMain $opened 'Migration' 'escape' > $null
        if ((Get-TreeDigest $refusedSource) -cne $refusedDigest) { throw 'Dismissing the refused migration preview changed the source fixture.' }
        if ((Get-InstancesState $instancesPath) -cne $instancesBefore) { throw 'Dismissing the refused migration preview wrote a destination instance.' }
        if ((Get-FileHash -LiteralPath $migrationIndex -Algorithm SHA256).Hash -ne $migrationIndexBefore) { throw 'Dismissing the refused migration preview changed the profile index.' }
        'PASS Windows UIA refused the out-of-range migration rows, disabled Import instance, and closed with Escape back to Home.'

        # Publication witness: the previews above never confirm. This leg imports
        # one legitimate Alpha-only record through the same native picker, then
        # reopens the same disposable library and reads the persisted identity
        # and the authored world back through UIA.
        if ((Get-TreeDigest $prismSource) -cne $prismDigest) { throw 'The Prism source changed before publication.' }
        if ((Get-InstancesState $instancesPath) -cne $instancesBefore) { throw 'An instance appeared before publication.' }
        $opened = Open-Migration $prismSource
        $alpha = Wait-MigrationToggle $opened.Element 'Include world Alpha' ([System.Windows.Automation.ToggleState]::Off)
        Toggle-Control $alpha
        Wait-MigrationToggle $opened.Element 'Include world Alpha' ([System.Windows.Automation.ToggleState]::On) > $null
        Wait-MigrationToggle $opened.Element 'Include world Beta' ([System.Windows.Automation.ToggleState]::Off) > $null
        Wait-MigrationToggle $opened.Element 'Include server address (play.example.invalid)' ([System.Windows.Automation.ToggleState]::Off) > $null
        Wait-Value {
            $candidate = Get-MigrationSummary $opened.Element
            if ($candidate -and $candidate.Current.Name -eq '13 mapped · 4 omitted · 0 refused') { $candidate }
        } 'The publication preview did not account for the one selected world.' > $null
        $alphaHash = (Get-FileHash -LiteralPath $alphaSource -Algorithm SHA256).Hash
        if ((Get-FileHash -LiteralPath $betaSource -Algorithm SHA256).Hash -eq $alphaHash) {
            throw 'The fixture cannot distinguish the selected world from the omitted world.'
        }
        $modHash = (Get-FileHash -LiteralPath (Join-Path $prismSource 'minecraft\mods\alpha.jar') -Algorithm SHA256).Hash
        Save-Tree $opened.Element (Join-Path $evidence 'migration-publish.uia.txt') > $null
        $import = Wait-Value {
            $candidate = Find-Control $opened.Element 'Import instance' 'Button'
            if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
        } 'The publication preview did not expose an enabled Import instance action.'
        Invoke-Control $import
        Wait-Value { -not [GpuiTestWindows]::IsWindow($opened.Hwnd) } 'The migration window stayed open after Import instance.' > $null
        Wait-Value {
            [GpuiTestWindows]::IsWindowEnabled($opened.MainHwnd) -and $migrationMain.Current.IsEnabled
        } 'The launcher stayed disabled after the migration window closed.' > $null
        $complete = "Forest Migration · Instance imported. Review the instance's remaining requirements."
        Wait-Value { Find-Control $migrationMain $complete 'StatusBar' } 'The import completion message is missing from Activity.' > $null

        $record = Get-Content -LiteralPath $migrationIndex -Raw | ConvertFrom-Json
        $published = @($record.profiles)
        if ($published.Count -ne 1) { throw "The import published $($published.Count) profiles; expected exactly one." }
        $profile = $published[0]
        if ($profile.id -notmatch '^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$') {
            throw "The imported profile id '$($profile.id)' is not a fresh version-4 identity."
        }
        foreach ($expected in @(
                @('name', 'Forest Migration'),
                @('version', '1.20.1'),
                @('memoryMiB', 4096),
                @('windowWidth', 1280),
                @('windowHeight', 720)
            )) {
            if ($profile.($expected[0]) -ne $expected[1]) { throw "The imported profile $($expected[0]) is '$($profile.($expected[0]))'; expected '$($expected[1])'." }
        }
        if ($profile.PSObject.Properties.Name -contains 'serverAddress') { throw 'The imported profile carries the omitted server address.' }
        if ($null -eq $profile.importedPack) { throw 'The imported profile lost its loader requirement.' }
        if ($profile.importedPack.name -cne 'Forest Migration' -or $profile.importedPack.pendingFiles -ne 0 -or
            $profile.importedPack.loader.family -cne 'fabric-loader' -or $profile.importedPack.loader.version -cne '0.15.11') {
            throw "The imported profile loader requirement is not the reviewed Fabric 0.15.11 identity: $($profile.importedPack | ConvertTo-Json -Compress)"
        }
        $game = Join-Path (Join-Path $instancesPath $profile.id) 'game'
        if ((Get-FileHash -LiteralPath (Join-Path $game 'saves\Alpha\level.dat') -Algorithm SHA256).Hash -ne $alphaHash) {
            throw 'The imported Alpha world is not the authored source data.'
        }
        if (Test-Path -LiteralPath (Join-Path $game 'saves\Beta')) { throw 'The import copied the unselected Beta world.' }
        if (Test-Path -LiteralPath (Join-Path $game 'screenshots')) { throw 'The import copied the unselected screenshots.' }
        if (Test-Path -LiteralPath (Join-Path $game 'options.txt')) { throw 'The import carried options.txt.' }
        if ((Get-FileHash -LiteralPath (Join-Path $game 'mods\alpha.jar') -Algorithm SHA256).Hash -ne $modHash) {
            throw 'The imported mods are not the source bytes.'
        }
        if ((Get-TreeDigest $prismSource) -cne $prismDigest) { throw 'Importing the instance changed the source fixture.' }
        if ((Get-TreeDigest $refusedSource) -cne $refusedDigest) { throw 'Importing the instance changed the refused fixture.' }

        # Reopen the same library: the new identity and the authored world must
        # be what the next session reads, not just what the importer wrote.
        if (!$migrationProcess.HasExited) {
            $migrationProcess.Kill()
            if (!$migrationProcess.WaitForExit(5000)) { throw 'The first migration process did not exit before reopening.' }
        }
        $migrationProcess = [System.Diagnostics.Process]::Start($migrationStart)
        $migrationMain = Wait-Value { Window-ForPrefix $migrationProcess 'Carbon Desktop' } 'The migration fixture did not reopen.'
        Select-Surface $migrationMain 'Library'
        Wait-Value { Find-ControlPrefix $migrationMain 'Forest Migration, Modpack · Minecraft 1.20.1' } 'The reopened library is missing the imported instance identity.' > $null
        $reopenedProfiles = @((Get-Content -LiteralPath $migrationIndex -Raw | ConvertFrom-Json).profiles)
        if ($reopenedProfiles.Count -ne 1) { throw "The reopened library has $($reopenedProfiles.Count) profiles; expected exactly one." }
        $reopened = $reopenedProfiles[0]
        foreach ($field in @('id', 'name', 'version', 'memoryMiB', 'windowWidth', 'windowHeight')) {
            if ($reopened.$field -ne $profile.$field) { throw "The reopened profile $field is '$($reopened.$field)'; expected '$($profile.$field)'." }
        }
        if ($reopened.PSObject.Properties.Name -contains 'serverAddress') { throw 'The reopened profile gained a server address.' }
        if (($reopened.importedPack | ConvertTo-Json -Compress) -cne ($profile.importedPack | ConvertTo-Json -Compress)) {
            throw 'The reopened profile lost the reviewed loader requirement.'
        }
        Invoke-Control (Wait-Invokable $migrationMain 'App settings')
        $settings = Wait-Value { Window-For $migrationProcess 'App settings' } 'The reopened App settings window did not appear.'
        $worlds = Wait-Value { Find-Control $settings 'Worlds' 'RadioButton' } 'App settings is missing the Worlds mode radio.'
        Select-Control $worlds
        Wait-Value { $worlds.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected } 'App settings did not select Worlds mode.' > $null
        Invoke-Control (Wait-Value { Named-Control $settings 'Close' } 'App settings is missing Close.')
        Wait-Value { $null -eq (Window-For $migrationProcess 'App settings') } 'App settings did not close after selecting Worlds.' > $null
        $worldRow = 'Alpha, Forest Migration · Imported · Minecraft 1.20.1 · fabric-loader 0.15.11'
        Wait-Value { Find-ControlPrefix $migrationMain $worldRow } "The reopened Worlds library is missing '$worldRow'." > $null
        if (Find-ControlPrefix $migrationMain 'Beta, ') { throw 'The reopened Worlds library lists the unselected Beta world.' }
        if ((Get-FileHash -LiteralPath (Join-Path $game 'saves\Alpha\level.dat') -Algorithm SHA256).Hash -ne $alphaHash) {
            throw 'The reopened library no longer holds the authored Alpha world.'
        }
        'PASS Windows UIA published one Alpha-only migration, persisted the exact identity and reopened the authored world.'
    } finally {
        if (!$migrationProcess.HasExited) {
            $migrationProcess.Kill()
            if (!$migrationProcess.WaitForExit(5000)) { throw 'The reopened migration process did not exit during cleanup.' }
        }
    }
} finally {
    if (!$process.HasExited) {
        $process.Kill()
        $process.WaitForExit()
    }
}

