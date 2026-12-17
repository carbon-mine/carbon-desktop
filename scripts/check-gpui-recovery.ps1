# CDESK-136: scoped synthetic recovery walkthrough for the native GPUI launcher.
#
# This is supporting automation evidence only. It seeds the disposable 'faults'
# development fixture (one unhealthy store instance), selects that fixture in
# Review tools, invokes the visible "Repair files" command, observes the row
# become healthy, then restarts against the same fixture root and checks the
# repaired state was retained. It never signs in, never launches a game and
# never reads or writes the ordinary per-user library: LOCALAPPDATA and TEMP are
# redirected into the evidence directory for every child process.
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$EvidenceDirectory
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase, System.Drawing
$uia = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$everything = [System.Windows.Automation.Condition]::TrueCondition
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class RecoveryWindows {
    private delegate bool Visitor(IntPtr window, IntPtr unused);
    [DllImport("user32.dll")] private static extern bool EnumWindows(Visitor visitor, IntPtr unused);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr window, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr window);
    [DllImport("user32.dll")] private static extern bool PostMessageW(IntPtr window, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT rect);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

    public static void Close(IntPtr window) {
        PostMessageW(window, 0x0010, IntPtr.Zero, IntPtr.Zero);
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
}
'@

$script:notes = New-Object System.Collections.Generic.List[string]
$script:failures = New-Object System.Collections.Generic.List[string]

function Note([string]$Text) {
    $script:notes.Add($Text)
    Write-Output "OBS $Text"
}

function Require([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}

function Wait-Value([scriptblock]$Read, [string]$ErrorText, [int]$TimeoutMilliseconds = 12000) {
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    do {
        $value = & $Read
        if ($value) { return $value }
        Start-Sleep -Milliseconds 120
    } while ($elapsed.ElapsedMilliseconds -lt $TimeoutMilliseconds)
    throw $ErrorText
}

function Get-Field($Object, [string]$Name, $Default = $null) {
    $property = $Object.PSObject.Properties[$Name]
    if ($property) { return $property.Value }
    return $Default
}

function Wait-File([string]$Path, [int]$TimeoutMilliseconds = 60000) {
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (Test-Path -LiteralPath $Path -PathType Leaf) {
            return (Get-Content -LiteralPath $Path -Raw)
        }
        Start-Sleep -Milliseconds 200
    } while ($elapsed.ElapsedMilliseconds -lt $TimeoutMilliseconds)
    return $null
}

function Named-Control($Window, [string]$Name) {
    try {
        $condition = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Name)
        $Window.FindFirst($scope::Descendants, $condition)
    } catch { $null }
}

function Find-Control($Root, [string]$Name, [string]$TypeName) {
    $nodes = $Root.FindAll($scope::Descendants, $everything)
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        try {
            $item = $nodes.Item($i)
            if ($item.Current.Name -ne $Name) { continue }
            if ($TypeName -and $item.Current.ControlType.ProgrammaticName -ne ('ControlType.' + $TypeName)) { continue }
            return $item
        } catch { }
    }
}

function Find-ControlContains($Root, [string]$Text, [string]$TypeName) {
    $nodes = $Root.FindAll($scope::Descendants, $everything)
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        try {
            $item = $nodes.Item($i)
            if (!$item.Current.Name.Contains($Text, [System.StringComparison]::Ordinal)) { continue }
            if ($TypeName -and $item.Current.ControlType.ProgrammaticName -ne ('ControlType.' + $TypeName)) { continue }
            return $item
        } catch { }
    }
}

function Find-InstanceRow($Main, [string]$Name) {
    $nodes = $Main.FindAll($scope::Descendants, $everything)
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        try {
            $candidate = $nodes.Item($i)
            if ($candidate.Current.ControlType.ProgrammaticName -ne 'ControlType.ListItem') { continue }
            if (!$candidate.Current.IsEnabled) { continue }
            $pattern = $null
            if (!$candidate.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) { continue }
            if ($candidate.Current.Name -like "*$Name*") { return $candidate }
        } catch { }
    }
}

function Select-Control($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
}

function Invoke-Control($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Window-ForPrefix($Process, [string]$Prefix) {
    $window = [RecoveryWindows]::FindPrefix($Process.Id, $Prefix)
    if ($window -ne [IntPtr]::Zero -and [RecoveryWindows]::IsWindowVisible($window)) {
        $uia::FromHandle($window)
    }
}

function Save-Tree($Element, [string]$Path) {
    $nodes = $Element.FindAll($scope::Descendants, $everything)
    $lines = New-Object System.Collections.Generic.List[string]
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        try {
            $item = $nodes.Item($i)
            $current = $item.Current
            $name = $current.Name -replace "`r?`n", ' \n '
            $value = ''
            try {
                $pattern = $null
                if ($item.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
                    $read = $pattern.Current.Value -replace "`r?`n", ' \n '
                    if ($read) { $value = " | value='$read'" }
                }
            } catch { }
            $patterns = @($item.GetSupportedPatterns() | ForEach-Object { Get-Field $_ 'ProgrammaticName' 'unknown' })
            $controlType = Get-Field $current 'ControlType' $null
            $controlTypeName = Get-Field $controlType 'ProgrammaticName' 'unknown'
            $enabled = Get-Field $current 'IsEnabled' 'unknown'
            $lines.Add(('{0} | {1}{2} | enabled={3} | {4}' -f $controlTypeName, $name, $value, $enabled, ($patterns -join ', ')))
        } catch {
            $lines.Add("node $i unavailable: $($_.Exception.Message)")
        }
    }
    $lines | Set-Content -Encoding utf8 $Path
    $nodes.Count
}

function Save-Shot($Hwnd, [string]$Path) {
    if ($Hwnd -eq [IntPtr]::Zero) { return $false }
    $rect = [RecoveryWindows+RECT]::new()
    if (![RecoveryWindows]::GetWindowRect($Hwnd, [ref]$rect)) { return $false }
    $width = [Math]::Max(1, $rect.Right - $rect.Left)
    $height = [Math]::Max(1, $rect.Bottom - $rect.Top)
    $bitmap = [System.Drawing.Bitmap]::new($width, $height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try {
        $ok = [RecoveryWindows]::PrintWindow($Hwnd, $dc, 2)
    } finally {
        $graphics.ReleaseHdc($dc)
        $graphics.Dispose()
    }
    if (!$ok) {
        $bitmap.Dispose()
        return $false
    }
    $bitmap.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    return $true
}

function Get-Sha256([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try {
        ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '')
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Save-RootManifest([string]$Root, [string]$Path) {
    $lines = Get-ChildItem -LiteralPath $Root -Recurse -File -ErrorAction SilentlyContinue |
        Sort-Object FullName |
        ForEach-Object {
            $relative = $_.FullName.Substring($Root.Length).TrimStart('\', '/')
            $hash = Get-Sha256 $_.FullName
            "$relative`t$($_.Length)`t$hash"
        }
    $lines | Set-Content -Encoding utf8 $Path
    @($lines).Count
}

function Quote-Arg([string]$Value) {
    if ($Value -notmatch '[\s"]') { return $Value }
    '"' + ($Value -replace '"', '\"') + '"'
}

function Start-Launcher([string[]]$Arguments, [string]$Label) {
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $start.Environment['TEMP'] = $private
    $start.Environment['TMP'] = $private
    $start.Environment['LOCALAPPDATA'] = $sandboxLocal
    $start.Arguments = (($Arguments | ForEach-Object { Quote-Arg $_ }) -join ' ')
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($start)
    [pscustomobject]@{
        Process = $process
        Label = $Label
        OutTask = $process.StandardOutput.ReadToEndAsync()
        ErrTask = $process.StandardError.ReadToEndAsync()
        Hwnd = [IntPtr]::Zero
    }
}

function Open-Main($Run, [int]$TimeoutMilliseconds = 60000) {
    $main = Wait-Value {
        if ($Run.Process.HasExited) {
            throw "The launcher exited before its window appeared with code $($Run.Process.ExitCode)."
        }
        $window = Window-ForPrefix $Run.Process 'Carbon Desktop'
        if ($window) { $window }
    } 'The Carbon Desktop GPUI window did not appear.' $TimeoutMilliseconds
    $Run.Hwnd = [IntPtr]::new($main.Current.NativeWindowHandle)
    $main
}

function Stop-Launcher($Run) {
    $process = $Run.Process
    if (!$process.HasExited) {
        if ($Run.Hwnd -ne [IntPtr]::Zero) { [RecoveryWindows]::Close($Run.Hwnd) }
        if (!$process.WaitForExit(20000)) {
            $script:notes.Add('The launcher did not exit after WM_CLOSE; it was killed.')
            $process.Kill()
            $process.WaitForExit()
        }
    }
    $process.WaitForExit()
    $stdout = $Run.OutTask.Result
    $stderr = $Run.ErrTask.Result
    Set-Content -LiteralPath (Join-Path $evidence ("logs-{0}.stdout.txt" -f $Run.Label)) -Value $stdout -Encoding utf8
    Set-Content -LiteralPath (Join-Path $evidence ("logs-{0}.stderr.txt" -f $Run.Label)) -Value $stderr -Encoding utf8
    $process.ExitCode
}

function Get-Names($Element) {
    $nodes = $Element.FindAll($scope::Descendants, $everything)
    $names = New-Object System.Collections.Generic.List[string]
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        try {
            $name = $nodes.Item($i).Current.Name
            if ($name) { $names.Add($name) }
        } catch { }
    }
    $names
}

function Open-ReviewTools($Main) {
    $button = Wait-Value {
        $candidate = Named-Control $Main 'Review tools'
        if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
    } 'The Review tools section is unavailable in the Library.'
    Invoke-Control $button
    Start-Sleep -Milliseconds 300
}

function Select-Fixture($Main, [string]$Name) {
    $row = Wait-Value { Find-InstanceRow $Main $Name } "The '$Name' fixture row is missing from Review tools."
    Select-Control $row
    Start-Sleep -Milliseconds 300
    $row
}

function Read-FixtureRow($Main, [string]$Name) {
    $row = Find-InstanceRow $Main $Name
    if ($row) { $row.Current.Name }
}

$exe = (Resolve-Path -LiteralPath $Executable).Path
$evidence = [IO.Path]::GetFullPath($EvidenceDirectory)
[IO.Directory]::CreateDirectory($evidence) > $null
$private = Join-Path $evidence 'private-temp'
$sandboxLocal = Join-Path $evidence 'sandbox/localappdata'
$root = Join-Path $evidence 'fixture-root'
[IO.Directory]::CreateDirectory($private) > $null
[IO.Directory]::CreateDirectory($sandboxLocal) > $null
[IO.Directory]::CreateDirectory($root) > $null
$libraryFile = Join-Path $root 'personal/profiles.json'
$markerFile = Join-Path $root 'dev-preview-fixtures.json'
$ordinaryLibrary = Join-Path $sandboxLocal 'CarbonDesktopGpui/library-v1'
$fixtureName = 'Forest sample'

$summary = [ordered]@{
    generated = (Get-Date).ToUniversalTime().ToString('o')
    host = $env:COMPUTERNAME
    executable = $exe
    executable_sha256 = (Get-Sha256 $exe)
    evidence_directory = $evidence
    fixture_root = $root
    fixture_name = $fixtureName
    seeded_marker_set = $null
    seeded_store_instances = $null
    seeded_profiles = $null
    seed_ready_file = $null
    before_repair_row = $null
    before_repair_primary = $null
    after_repair_row = $null
    after_repair_primary = $null
    restart_row = $null
    restart_primary = $null
    restart_ready_marker = $null
    exit_seed = $null
    exit_restart = $null
    ordinary_library_created = $null
    ordinary_library_profiles = $null
    fixture_manifest_before = $null
    fixture_manifest_after = $null
    fixture_manifest_changed_entries = $null
    result = 'Failed'
    failures = @()
    notes = @()
    non_claims = @(
        'This exercises one synthetic store instance and the visible repair command only.',
        'It does not exercise player saves, backups, world data, update staging, rollback or an installer.',
        'Automation is supporting evidence only; the Recovery acceptance matrix stays Pending (Not Run).'
    )
}

$run = $null
$main = $null
try {
    # ---- Launch 1: seed the faults fixture and repair it -------------------
    $readySeed = Join-Path $root 'ready-seed.txt'
    $run = Start-Launcher @('--seed-fixtures', 'faults', '--fixture-root', $root, '--ready-file', $readySeed) 'launch-1-faults'
    $main = Open-Main $run
    Start-Sleep -Seconds 2

    Require (Test-Path -LiteralPath $markerFile -PathType Leaf) 'The faults fixture marker was not created.'
    $marker = Get-Content -LiteralPath $markerFile -Raw | ConvertFrom-Json
    Require ($marker.set -eq 'faults') "Expected the faults fixture set, got '$($marker.set)'."
    $summary.seeded_marker_set = $marker.set
    $summary.seeded_store_instances = @(Get-Field $marker 'store_instances' @()).Count
    Require ($summary.seeded_store_instances -eq 1) "Expected one seeded store instance, found $($summary.seeded_store_instances)."
    $library = Get-Content -LiteralPath $libraryFile -Raw | ConvertFrom-Json
    $summary.seeded_profiles = @($library.profiles).Count
    Require ($summary.seeded_profiles -eq 0) "The faults fixture seeded $($summary.seeded_profiles) profile(s)."
    $summary.seed_ready_file = Test-Path -LiteralPath $readySeed
    Note "Faults fixture: set=$($marker.set), store_instances=$($summary.seeded_store_instances), profiles=0."
    Note "Seed ready-file present=$($summary.seed_ready_file); absence is acceptable when no profile is selected."

    $summary.fixture_manifest_before = Save-RootManifest $root (Join-Path $evidence 'fixture-files-before.txt')
    Save-Tree $main (Join-Path $evidence '01-library-before-review.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '01-library-before-review.png') > $null

    Open-ReviewTools $main
    $row = Select-Fixture $main $fixtureName
    $summary.before_repair_row = Read-FixtureRow $main $fixtureName
    Require ($summary.before_repair_row -match 'Repair needed') "Expected the seeded row to need repair, got '$($summary.before_repair_row)'."
    $primary = Wait-Value {
        $button = Named-Control $main 'Repair files'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The Review tools detail did not expose an enabled Repair files command.'
    $summary.before_repair_primary = $primary.Current.Name
    Save-Tree $main (Join-Path $evidence '02-before-repair.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '02-before-repair.png') > $null
    Note "Before repair: row='$($summary.before_repair_row)' primary='$($summary.before_repair_primary)'."

    # ---- Real fixture operation: repair the shared synthetic content ------
    Invoke-Control $primary
    $afterRow = Wait-Value {
        $name = Read-FixtureRow $main $fixtureName
        if ($name -match 'Installed') { $name }
    } 'The fixture row did not become healthy after Repair files.' 60000
    $afterPrimary = Wait-Value {
        $button = Named-Control $main 'Review update'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The repaired fixture did not expose the next update command.'
    $summary.after_repair_row = $afterRow
    $summary.after_repair_primary = $afterPrimary.Current.Name
    Save-Tree $main (Join-Path $evidence '03-after-repair.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '03-after-repair.png') > $null
    Note "After repair: row='$($summary.after_repair_row)' primary='$($summary.after_repair_primary)'."
    $summary.fixture_manifest_after = Save-RootManifest $root (Join-Path $evidence 'fixture-files-after-repair.txt')
    $changed = Compare-Object `
        (Get-Content -LiteralPath (Join-Path $evidence 'fixture-files-before.txt')) `
        (Get-Content -LiteralPath (Join-Path $evidence 'fixture-files-after-repair.txt'))
    $summary.fixture_manifest_changed_entries = @($changed).Count
    Require ($summary.fixture_manifest_changed_entries -gt 0) 'Repair files did not change any fixture file.'
    Note "Repair files changed $($summary.fixture_manifest_changed_entries) fixture manifest entries."

    $summary.exit_seed = Stop-Launcher $run
    Note "Seed launch exit code=$($summary.exit_seed)."
    $run = $null
    $main = $null

    # ---- Launch 2: reopen the same root and observe retained health --------
    $readyRestart = Join-Path $root 'ready-restart.txt'
    $run = Start-Launcher @('--fixture-root', $root, '--ready-file', $readyRestart) 'launch-2-restart'
    $main = Open-Main $run
    $readyText = Wait-File $readyRestart 60000
    $summary.restart_ready_marker = if ($null -ne $readyText) { $readyText.Trim() } else { $null }
    Note "Restart ready marker: '$($summary.restart_ready_marker)'."

    Open-ReviewTools $main
    $null = Select-Fixture $main $fixtureName
    $summary.restart_row = Wait-Value {
        $name = Read-FixtureRow $main $fixtureName
        if ($name) { $name }
    } 'The fixture row is missing after restart.'
    Require ($summary.restart_row -match 'Installed') "The repaired state was not retained after restart: '$($summary.restart_row)'."
    $restartPrimary = Wait-Value {
        $button = Named-Control $main 'Review update'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The restarted fixture did not expose the next update command.'
    $summary.restart_primary = $restartPrimary.Current.Name
    $names = Get-Names $main
    Require (!($names -match 'Repair needed')) 'A Repair needed label is still exposed after restart.'
    Save-Tree $main (Join-Path $evidence '04-after-restart.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '04-after-restart.png') > $null
    Note "After restart: row='$($summary.restart_row)' primary='$($summary.restart_primary)'."

    $summary.exit_restart = Stop-Launcher $run
    Note "Restart launch exit code=$($summary.exit_restart)."
    $run = $null
    $main = $null

    # ---- Containment -------------------------------------------------------
    $summary.ordinary_library_created = Test-Path -LiteralPath $ordinaryLibrary
    $ordinaryProfiles = Join-Path $ordinaryLibrary 'personal/profiles.json'
    if (Test-Path -LiteralPath $ordinaryProfiles -PathType Leaf) {
        $ordinary = Get-Content -LiteralPath $ordinaryProfiles -Raw | ConvertFrom-Json
        $summary.ordinary_library_profiles = @($ordinary.profiles).Count
        Require ($summary.ordinary_library_profiles -eq 0) "The walkthrough wrote $($summary.ordinary_library_profiles) profile(s) to the redirected ordinary library."
        Note "Redirected ordinary library exists but has 0 profiles."
    } else {
        $summary.ordinary_library_profiles = 0
        Note "No ordinary library index was created under the redirected LOCALAPPDATA."
    }

    $marker = Get-Content -LiteralPath $markerFile -Raw | ConvertFrom-Json
    Require ($marker.set -eq 'faults') 'The fixture marker changed set during the walkthrough.'
    $summary.result = 'Passed'
} catch {
    $script:failures.Add($_.Exception.Message)
    $summary.result = 'Failed'
    try {
        if ($main) { Save-Tree $main (Join-Path $evidence '99-failure.uia.txt') > $null }
        if ($run -and $run.Hwnd -ne [IntPtr]::Zero) { Save-Shot $run.Hwnd (Join-Path $evidence '99-failure.png') > $null }
    } catch { }
    throw
} finally {
    if ($run -and !$run.Process.HasExited) {
        try { $run.Process.Kill(); $run.Process.WaitForExit() } catch { }
    }
    $summary.failures = @($script:failures)
    $summary.notes = @($script:notes)
    $summary | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 (Join-Path $evidence 'run-summary.json')
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add("result: $($summary.result)")
    foreach ($note in $script:notes) { $lines.Add("obs: $note") }
    foreach ($failure in $script:failures) { $lines.Add("failure: $failure") }
    $lines | Set-Content -Encoding utf8 (Join-Path $evidence 'run-summary.txt')
    Write-Output ("RECOVERY WALKTHROUGH {0}" -f $summary.result)
    if ($script:failures.Count -gt 0) {
        Write-Output ("FAILED: " + ($script:failures -join ' / '))
    }
}
