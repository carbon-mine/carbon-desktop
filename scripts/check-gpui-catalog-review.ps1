#requires -Version 7.3
# CDESK-38, hosted-only UIA evidence. No tree dump, screenshot, speech or physical input.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or
    $env:GITHUB_REPOSITORY -cne 'carbon-mine/carbon-desktop' -or $env:GITHUB_REF -cne 'refs/heads/codex/cdesk38-catalog-smoke' -or
    $env:RUNNER_ARCH -cne 'X64' -or $env:HOST_ENVIRONMENT -cne 'github-hosted') { throw 'Hosted dispatch required.' }

# Reuse only the popup harness definitions from the checked parent, never its test body.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
$uia = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$everything = [System.Windows.Automation.Condition]::TrueCondition
$tokens = $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $PSScriptRoot 'check-gpui-uia.ps1'), [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw 'Invalid UIA helper source.' }
$native = $ast.Find({ param($n)
    $n -is [System.Management.Automation.Language.StringConstantExpressionAst] -and
        $n.Value.Contains('public static class GpuiTestWindows {')
}, $true)
Add-Type -TypeDefinition $native.Value
foreach ($name in 'Wait-Value Window-For Invoke-Control Select-Control Get-OwnedPopup Wait-PopupGone Test-PopupReleased'.Split(' ')) {
    $definition = $ast.Find({ param($n)
        $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name
    }, $true)
    . ([scriptblock]::Create($definition.Extent.Text))
}

# Comparison owns its random temporary library. Use its real View menu rather
# than trying to predict that path or editing its preferences after startup.
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class CatalogMenu {
    [DllImport("user32.dll")] public static extern IntPtr GetMenu(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetSubMenu(IntPtr menu, int index);
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll")] static extern uint GetMenuItemID(IntPtr menu, int index);
    [DllImport("user32.dll")] static extern uint GetMenuState(IntPtr menu, uint index, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetMenuString(IntPtr menu, int index, StringBuilder label, int size, uint flags);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    const uint ByPosition = 0x400;
    static int Index(IntPtr menu, string label) {
        int found = -1;
        for (int i = 0; i < GetMenuItemCount(menu); i++) {
            var text = new StringBuilder(100);
            if (GetMenuString(menu, i, text, text.Capacity, ByPosition) < 1 ||
                text.ToString().Replace("&", "") != label) continue;
            if (found != -1 || (GetMenuState(menu, (uint)i, ByPosition) & 3) != 0)
                throw new InvalidOperationException();
            found = i;
        }
        return found >= 0 ? found : throw new InvalidOperationException();
    }
    public static bool Appearance(IntPtr hwnd, string theme, bool select) {
        if (theme != "Light" && theme != "Dark") throw new InvalidOperationException();
        var menu = GetMenu(hwnd);
        foreach (var path in new [] {"View", "Appearance"})
            menu = GetSubMenu(menu, Index(menu, path));
        int pos = Index(menu, theme);
        uint id = GetMenuItemID(menu, pos);
        if (id == 0 || id > 65535) throw new InvalidOperationException();
        if (select) return PostMessageW(hwnd, 0x111, (IntPtr)id, IntPtr.Zero); // WM_COMMAND
        return (GetMenuState(menu, (uint)pos, ByPosition) & 11) == 8;
    }
}
'@

$launcherTitle = 'Carbon Desktop · GPUI'
$popupTitle = 'Sample version details'
$controls = @('Review Build001', 'Review Build002')
$heading = 'Sample catalog · offline'
$profileHeading = 'Vanilla survival · Minecraft 26.3'

function Assert-Window($Element, $Title, [IntPtr]$Owner) {
    $h = [IntPtr]::new($Element.Current.NativeWindowHandle)
    if ($app.HasExited -or !$h -or $Element.Current.ProcessId -ne $app.Id -or
        ![GpuiTestWindows]::HasProcess($h, $app.Id) -or ![GpuiTestWindows]::IsWindowVisible($h) -or
        ![GpuiTestWindows]::IsWindowEnabled($h) -or [GpuiTestWindows]::Owner($h) -ne $Owner -or
        [GpuiTestWindows]::Title($h) -cne $Title -or
        @([GpuiTestWindows]::VisibleTitles($app.Id) | Where-Object { $_ -ceq $Title }).Count -ne 1) {
        throw 'Window identity or modality changed.'
    }
}

function Get-Exact($Root, $Name, $Type) {
    $condition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
    $hits = @($Root.FindAll($scope::Descendants, $condition) | Where-Object {
        $_.Current.Name -ceq $Name -and $_.Current.ControlType.ProgrammaticName -ceq "ControlType.$Type"
    })
    if ($hits.Count -gt 1) { throw 'Ambiguous UIA node.' }
    if ($hits.Count) {
        if ($hits[0].Current.ProcessId -ne $app.Id) { throw 'Unexpected process.' }
        $hits[0]
    }
}

function Wait-Exact($Root, $Name, $Type) {
    Wait-Value { Get-Exact $Root $Name $Type } 'Expected UIA node missing.'
}

function Test-Selected($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected
}

function Wait-SelectedTab($Root, [string]$Name) {
    # Surface navigation replaces the header. Resolve the tab again after each paint.
    [void](Wait-Value {
        try {
            $tab = Get-Exact $Root $Name TabItem
            if ($tab) { Test-Selected $tab } else { $false }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            $false
        }
    } 'Expected selected tab missing.')
}

function Assert-NoSamples {
    foreach ($label in ($controls + $heading)) {
        $condition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $label)
        if ($main.FindFirst($scope::Descendants, $condition)) { throw 'Sample exposed.' }
    }
    if (Window-For $app $popupTitle) { throw 'Unexpected popup.' }
}

function Get-Expected([int]$Number) {
    $sample = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot "../crates/gpui-launcher/src/popup/version_review/sample-$Number.json") | ConvertFrom-Json
    $hash = $sample.files[0].hashes.sha512
    if ($hash -cnotmatch '^[a-f0-9]{128}$') { throw 'Invalid sample.' }
    $grouped = [regex]::Matches($hash, '.{16}').Value -join ' '
    $profileHeading
    "Offline sample · Demo0001 / Build00$Number"
    if ($Number -eq 1) { 'The game version and loader match. Gameplay is unverified.' }
    else { 'The declared game version or loader does not match this instance.' }
    "sample-$Number.jar · 33 bytes`nSHA-512  $grouped"
    'Dependency declarations'
    if ($Number -eq 1) {
        '1. Required · Base0001 / Part0001 · Contradicts row 3'
        '2. Optional, unselected · More0001 / More0002'
        '3. Declared incompatible · Base0001 / Part0001 · Contradicts row 1'
        '4. Declared embedded · Label only · included.jar'
    } else {
        '1. Optional, unselected · More0001 / More0002'
        '2. Optional, unselected · More0001 / More0003'
        '3. Declared incompatible · Base0001 / Part0001'
    }
}

# AccessKit 0.35.2 maps Group to Group, Heading/Label to Text, Status to StatusBar.
function Assert-Response($Rows, $Expected) {
    if ($Rows.Count -ne $Expected.Count) { throw 'Unexpected response length.' }
    for ($i = 0; $i -lt $Rows.Count; $i++) {
        $type = if ($i -eq 2) { 'StatusBar' } else { 'Text' }
        $node = $Rows[$i].Current
        if ($node.ProcessId -ne $app.Id -or $node.ControlType.ProgrammaticName -cne "ControlType.$type" -or
            ![string]::Equals($node.Name, $Expected[$i], [StringComparison]::Ordinal)) {
            throw 'Response mismatch.'
        }
    }
}

function Assert-Dialog {
    Assert-Window $opened.Element $popupTitle $mainHandle
    if ($opened.MainHwnd -ne $mainHandle -or ![GpuiTestWindows]::HasProcess($mainHandle, $app.Id) -or
        [GpuiTestWindows]::IsWindowEnabled($mainHandle) -or $button.Current.IsEnabled) { throw 'Modality lost.' }
}

# Semantic::paint clips bounds to the viewport but retains the nodes. Require
# opposing endpoints to enter and leave the visible area, not just a key post.
function Test-VisibleRow($Row) {
    $bounds = $Row.Current.BoundingRectangle
    !$bounds.IsEmpty -and $bounds.Height -gt 0 -and $bounds.Width -gt 0
}

function Test-Version([int]$Number) {
    $script:stage = "modal $Number opener"
    Assert-Window $main $launcherTitle 0
    $button = Wait-Exact $main $controls[$Number - 1] Button
    $button.SetFocus()
    [void](Wait-Value { $button.Current.HasKeyboardFocus -and $button.Current.IsEnabled } 'Opener not focused.')
    Assert-Window $main $launcherTitle 0
    Invoke-Control $button
    $script:stage = "modal $Number ownership"
    $opened = Get-OwnedPopup $app $main $popupTitle CatalogVersion $button
    Assert-Dialog
    $script:stage = "modal $Number initial document focus"
    $details = Wait-Exact $opened.Element $popupTitle Group
    [void](Wait-Value { $details.Current.HasKeyboardFocus } 'Initial focus missing.')
    $expected = @(Get-Expected $Number)
    $script:stage = "modal $Number ready status"
    [void](Wait-Exact $details $expected[2] StatusBar)
    $script:stage = "modal $Number response"
    $rows = $details.FindAll($scope::Children, $everything)
    Assert-Response $rows $expected
    $script:stage = "modal $Number footer"
    $close = Wait-Exact $opened.Element Close Button
    if ($Number -eq 1) {
        $script:stage = 'minimum dialog and top bounds'
        Assert-Dialog
        $before = $details.Current.BoundingRectangle
        if (![GpuiTestWindows]::ShrinkToMinimum($opened.Hwnd)) { throw 'Resize failed.' }
        $top = $rows[0]
        $last = $rows[$rows.Count - 1]
        [void](Wait-Value {
            $now = $details.Current.BoundingRectangle
            $now.Height -gt 0 -and $now.Height -lt $before.Height -and (Test-VisibleRow $top) -and !(Test-VisibleRow $last)
        } 'No clipped state.')
        foreach ($key in @(0x22, 0x21)) {
            $script:stage = if ($key -eq 0x22) { 'PageDown' } else { 'PageUp' }
            $from, $to = if ($key -eq 0x22) { $top, $last } else { $last, $top }
            Assert-Dialog
            if (!$details.Current.HasKeyboardFocus) { throw 'Document focus lost.' }
            [GpuiTestWindows]::PressInWindow($opened.Hwnd, $key)
            [void](Wait-Value {
                if (!$details.Current.HasKeyboardFocus) { throw 'Paging moved focus.' }
                !(Test-VisibleRow $from)
            } 'Viewport did not change.')
            # At minimum width wrapped text can span more than two viewports.
            if (!(Test-VisibleRow $to)) {
                Assert-Dialog
                [GpuiTestWindows]::PressInWindow($opened.Hwnd, $key)
            }
            [void](Wait-Value {
                $details.Current.HasKeyboardFocus -and (Test-VisibleRow $to) -and !(Test-VisibleRow $from)
            } 'Did not reach the opposite endpoint.')
        }
        $script:stage = 'Escape from document'
        Assert-Dialog
        [GpuiTestWindows]::PressInWindow($opened.Hwnd, 0x1B)
    } else {
        $script:stage = 'Close button'
        $close.SetFocus()
        [void](Wait-Value { $close.Current.HasKeyboardFocus -and $close.Current.IsEnabled } 'Close not focused.')
        Assert-Dialog
        Invoke-Control $close
    }
    if (!(Wait-PopupGone $opened)) { throw 'Popup still open.' }
    $script:stage = "modal $Number restore owner and focus"
    [void](Wait-Value { [GpuiTestWindows]::IsWindowEnabled($mainHandle) -and $main.Current.IsEnabled } 'Owner not enabled.')
    [void](Test-PopupReleased $app $main $opened CatalogVersion $Number)
    Assert-Window $main $launcherTitle 0
    $dismissal = if ($Number -eq 1) { 'PageDown/PageUp and Escape' } else { 'Close' }
    Write-Host "PASS $theme sample $Number exact response, modality, $dismissal and focus restoration"
}

function Test-Content {
    $script:stage = 'instance selection'
    $selected = Wait-Exact $main 'Vanilla survival, Vanilla 26.3' ListItem
    if (!(Test-Selected $selected)) { throw 'Wrong selection.' }
    $tab = Wait-Exact $main Content TabItem
    Assert-Window $main $launcherTitle 0
    Select-Control $tab
    $script:stage = 'selected Content'
    Wait-SelectedTab $main Content
    [void](Wait-Exact $main Content Text)
    [void](Wait-Exact $main 'Refresh content' Button)
    if (!$comparison) {
        Assert-NoSamples
        Write-Host 'PASS ordinary loaded instance Content with no sample controls'
        return
    }
    foreach ($theme in @('Light', 'Dark')) {
        $script:stage = "$theme appearance"
        Assert-Window $main $launcherTitle 0
        if (![CatalogMenu]::Appearance($mainHandle, $theme, $true)) { throw 'Menu selection failed.' }
        $preference = Join-Path $library 'shell-appearance.json'
        [void](Wait-Value {
            [IO.File]::Exists($preference) -and [IO.File]::ReadAllText($preference) -ceq ('"' + $theme.ToLowerInvariant() + '"') -and
                [CatalogMenu]::Appearance($mainHandle, $theme, $false)
        } 'Theme preference not confirmed.')
        $script:stage = "$theme sample controls"
        [void](Wait-Exact $main $heading Text)
        foreach ($label in $controls) {
            $sampleButton = Wait-Exact $main $label Button
            if (!$sampleButton.Current.IsEnabled) { throw 'Disabled sample.' }
        }
        Test-Version 1
        Test-Version 2
    }
}

function Invoke-Library([string]$Mode, $Private) {
    $script:stage = "$Mode startup"
    $comparison = $Mode -eq 'comparison'
    $marker = Join-Path $Private "$Mode.ready"
    $temp = Join-Path $Private 'temp'
    $local = Join-Path $Private 'local'
    $library = Join-Path $local 'CarbonDesktopGpui/library-v1'
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $Private
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment['LOCALAPPDATA'] = $local
    $start.Environment['APPDATA'] = Join-Path $Private 'roaming'
    foreach ($key in @('TEMP', 'TMP', 'TMPDIR')) { $start.Environment[$key] = $temp }
    if ($comparison) { $start.ArgumentList.Add('--comparison-review') }
    if ($Mode -eq 'seed') { $start.ArgumentList.Add('--seed-review') }
    $start.ArgumentList.Add('--ready-file')
    $start.ArgumentList.Add($marker)
    $app = [Diagnostics.Process]::Start($start)
    try {
        $out = $app.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
        $err = $app.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
        $main = Wait-Value {
            if ($app.HasExited) {
                $script:stage = "$Mode early exit code $($app.ExitCode), marker present $([IO.File]::Exists($marker))"
                throw 'Early exit.'
            }
            if ([IO.File]::Exists($marker) -and [IO.File]::ReadAllText($marker) -cmatch '^CARBON_LIBRARY_READY [0-9]+\s*$') {
                $script:stage = "$Mode launcher after readiness"
                Window-For $app $launcherTitle
            }
        } 'Library unavailable.'
        Assert-Window $main $launcherTitle 0
        $mainHandle = [IntPtr]::new($main.Current.NativeWindowHandle)
        $script:stage = "$Mode private library"
        if ($comparison) {
            $roots = @(Get-ChildItem -LiteralPath $temp -Directory -Filter 'carbon-gpui-review-*')
            if ($roots.Count -ne 1 -or [IO.Directory]::Exists($library)) { throw 'Unexpected comparison root.' }
            $library = Join-Path $roots[0].FullName 'library'
        }
        $count = if ($comparison) { 100 } else { 1 }
        $index = Join-Path $library 'personal/profiles.json'
        if ((Get-Content -Raw -LiteralPath $index | ConvertFrom-Json).profiles.Count -ne $count) { throw 'Wrong seed.' }
        if ($Mode -eq 'ordinary') {
            $script:stage = 'ordinary Home'
            $surface = Wait-Exact $main Library TabItem
            Assert-NoSamples
            Select-Control $surface
            $script:stage = 'ordinary Library selection'
            Wait-SelectedTab $main Library
        }
        if ($Mode -ne 'seed') { Test-Content }
        $script:stage = "$Mode close"
        Assert-Window $main $launcherTitle 0
        [GpuiTestWindows]::Close($mainHandle)
        if (!$app.WaitForExit(12000) -or $app.ExitCode -ne 0) { throw 'Unclean shutdown.' }
    } finally {
        if (!$app.HasExited) { $app.Kill(); [void]$app.WaitForExit(5000) }
        $app.Dispose()
    }
}

function New-PrivateRoot {
    $path = Join-Path $env:RUNNER_TEMP ('catalog-' + [guid]::NewGuid().ToString('N'))
    [void](New-Item -ItemType Directory -Path $path)
    foreach ($part in @('temp', 'local', 'roaming')) {
        [void](New-Item -ItemType Directory -Path (Join-Path $path $part))
    }
    $path
}

# The bootstrap refuses unrelated files beside a missing index. Only after
# the seed process exits cleanly may the witness create its mode preference.
function New-InstancePreference($Personal) {
    if (![IO.File]::Exists((Join-Path $Personal 'initialized')) -or
        ![IO.File]::Exists((Join-Path $Personal 'profiles.json'))) { throw 'Incomplete seed.' }
    $bytes = [Text.Encoding]::UTF8.GetBytes('{"version":1,"mode":"instances"}')
    $file = [IO.File]::Open((Join-Path $Personal 'library-mode.json'), [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    try { $file.Write($bytes, 0, $bytes.Length) } finally { $file.Dispose() }
}

# Seed only in a private root, then reopen with no review flags. Comparison
# gets an entirely separate private environment. VM disposal owns cleanup.
$stage = 'private fixture preparation'
try {
    $exe = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../target/x86_64-pc-windows-msvc/debug/carbon-desktop-gpui.exe')).Path
    $ordinary = New-PrivateRoot
    Invoke-Library seed $ordinary
    $stage = 'seeded instance preference'
    New-InstancePreference (Join-Path $ordinary 'local/CarbonDesktopGpui/library-v1/personal')
    Invoke-Library ordinary $ordinary
    Invoke-Library comparison (New-PrivateRoot)
    Write-Host 'PASS hosted UIA with posted PageDown/PageUp and Escape plus invoked Close in both selected themes'
} catch {
    # Neither untrusted names nor native exception text, paths or trees enter the run log.
    Write-Host "FAIL catalog witness at $stage (line $($_.InvocationInfo.ScriptLineNumber))"
    exit 1
}
