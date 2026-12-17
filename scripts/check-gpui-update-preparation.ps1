# CDESK-136: scoped synthetic update-preparation and restart walkthrough for the
# native GPUI launcher.
#
# This is supporting automation evidence only. It seeds the disposable 'default'
# development fixture, whose Forest sample is interrupted after one verified
# generation-B object. It selects that fixture in Review tools, invokes the
# visible "Resume update" command, observes the row become staged
# ("Awaiting activation"), then restarts against the same fixture root and checks
# the prepared state was retained. After the restart it invokes the visible
# "Activate B" command and checks generation B becomes active with a rollback
# backup. It never signs in, never launches a game and never reads or writes the
# ordinary per-user library: LOCALAPPDATA and TEMP are redirected into the
# evidence directory for every child process.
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

public static class UpdateWindows {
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
    $window = [UpdateWindows]::FindPrefix($Process.Id, $Prefix)
    if ($window -ne [IntPtr]::Zero -and [UpdateWindows]::IsWindowVisible($window)) {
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
    $rect = [UpdateWindows+RECT]::new()
    if (![UpdateWindows]::GetWindowRect($Hwnd, [ref]$rect)) { return $false }
    $width = [Math]::Max(1, $rect.Right - $rect.Left)
    $height = [Math]::Max(1, $rect.Bottom - $rect.Top)
    $bitmap = [System.Drawing.Bitmap]::new($width, $height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try {
        $ok = [UpdateWindows]::PrintWindow($Hwnd, $dc, 2)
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
        if ($Run.Hwnd -ne [IntPtr]::Zero) { [UpdateWindows]::Close($Run.Hwnd) }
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

function Open-Library($Main) {
    $tab = Wait-Value {
        $condition = New-Object System.Windows.Automation.AndCondition(
            (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, 'Library')),
            (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::TabItem)))
        $Main.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
    } 'The Library tab is unavailable.'
    Invoke-Control $tab
    Start-Sleep -Milliseconds 500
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
$profilesFile = Join-Path $root 'personal/profiles.json'
$storeFile = Join-Path $root 'library.json'
$markerFile = Join-Path $root 'dev-preview-fixtures.json'
$ordinaryLibrary = Join-Path $sandboxLocal 'CarbonDesktopGpui/library-v1'
$fixtureName = 'Forest sample'

function Read-StoreProfile([string]$Key) {
    $library = Get-Content -LiteralPath $storeFile -Raw | ConvertFrom-Json
    $profile = $library.instances.PSObject.Properties[$Key]
    if (!$profile) { return $null }
    $profile.Value
}

$summary = [ordered]@{
    generated = (Get-Date).ToUniversalTime().ToString('o')
    host = $env:COMPUTERNAME
    executable = $exe
    executable_sha256 = (Get-Sha256 $exe)
    evidence_directory = $evidence
    fixture_root = $root
    fixture_name = $fixtureName
    fixture_set = 'default'
    seeded_marker_set = $null
    seeded_store_instances = $null
    seeded_profiles = $null
    seeded_sample_generation = $null
    seeded_sample_phase = $null
    seeded_sample_prepared = $null
    seeded_coast_phase = $null
    seed_ready_marker = $null
    before_row = $null
    before_primary = $null
    after_resume_row = $null
    after_resume_primary = $null
    after_resume_phase = $null
    after_resume_prepared = $null
    restart_row = $null
    restart_primary = $null
    restart_phase = $null
    restart_prepared = $null
    restart_ready_marker = $null
    after_activate_row = $null
    after_activate_primary = $null
    after_activate_phase = $null
    after_activate_generation = $null
    backup_file = $null
    backup_setting = $null
    backup_world_revision = $null
    exit_seed = $null
    exit_restart = $null
    ordinary_library_created = $null
    ordinary_library_profiles = $null
    fixture_manifest_before = $null
    fixture_manifest_after_resume = $null
    fixture_manifest_changed_entries = $null
    result = 'Failed'
    failures = @()
    notes = @()
    non_claims = @(
        'This exercises one synthetic store instance: interrupted staging -> resume -> restart -> activation.',
        'It does not exercise a packaged app update, installer, migration of personal profiles, player saves, world data or rollback.',
        'Automation is supporting evidence only; the Update and Recovery acceptance matrix rows stay Pending (Not Run).'
    )
}

$run = $null
$main = $null
try {
    # ---- Launch 1: seed the default fixture and resume the interrupted update
    $readySeed = Join-Path $evidence 'ready-seed.txt'
    $run = Start-Launcher @('--seed-fixtures', 'default', '--fixture-root', $root, '--ready-file', $readySeed) 'launch-1-default'
    $main = Open-Main $run
    Start-Sleep -Seconds 2

    Require (Test-Path -LiteralPath $markerFile -PathType Leaf) 'The default fixture marker was not created.'
    $marker = Get-Content -LiteralPath $markerFile -Raw | ConvertFrom-Json
    Require ($marker.set -eq 'default') "Expected the default fixture set, got '$($marker.set)'."
    $summary.seeded_marker_set = $marker.set
    $summary.seeded_store_instances = [int](Get-Field $marker 'store_instances' 0)
    Require ($summary.seeded_store_instances -eq 3) "Expected three seeded store instances, found $($summary.seeded_store_instances)."
    $library = Get-Content -LiteralPath $profilesFile -Raw | ConvertFrom-Json
    $summary.seeded_profiles = @($library.profiles).Count
    Require ($summary.seeded_profiles -gt 0) 'The default fixture seeded no profiles.'
    $seedReady = Wait-File $readySeed 60000
    $summary.seed_ready_marker = if ($null -ne $seedReady) { $seedReady.Trim() } else { $null }
    $sample = Read-StoreProfile 'sample'
    $coast = Read-StoreProfile 'overlap'
    $summary.seeded_sample_generation = $sample.generation
    $summary.seeded_sample_phase = $sample.phase
    $summary.seeded_sample_prepared = $sample.prepared
    $summary.seeded_coast_phase = $coast.phase
    Require ($sample.generation -eq 'A') "Expected Forest sample generation A, got '$($sample.generation)'."
    Require ($sample.phase -eq 'interrupted') "Expected Forest sample interrupted, got '$($sample.phase)'."
    Require ($sample.prepared -ge 1) "Expected at least one prepared Forest sample object, got $($sample.prepared)."
    Require ($coast.phase -eq 'staged') "Expected Coast sample staged, got '$($coast.phase)'."
    Note "Default fixture: set=$($marker.set), store_instances=$($summary.seeded_store_instances), profiles=$($summary.seeded_profiles)."
    Note "Seeded Forest sample: generation=$($sample.generation), phase=$($sample.phase), prepared=$($sample.prepared); Coast sample phase=$($coast.phase)."
    Note "Seed ready marker: '$($summary.seed_ready_marker)'."

    $summary.fixture_manifest_before = Save-RootManifest $root (Join-Path $evidence 'fixture-files-before.txt')
    Save-Tree $main (Join-Path $evidence '01-library-before-review.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '01-library-before-review.png') > $null

    Open-Library $main
    Open-ReviewTools $main
    $null = Select-Fixture $main $fixtureName
    $summary.before_row = Read-FixtureRow $main $fixtureName
    Require ($summary.before_row -match 'Interrupted') "Expected the seeded row to be interrupted, got '$($summary.before_row)'."
    $primary = Wait-Value {
        $button = Named-Control $main 'Resume update'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The Review tools detail did not expose an enabled Resume update command.'
    $summary.before_primary = $primary.Current.Name
    Save-Tree $main (Join-Path $evidence '02-before-resume.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '02-before-resume.png') > $null
    Note "Before resume: row='$($summary.before_row)' primary='$($summary.before_primary)'."

    # ---- Real fixture operation: finish preparing generation B ------------
    Invoke-Control $primary
    $afterResumeRow = Wait-Value {
        $name = Read-FixtureRow $main $fixtureName
        if ($name -match 'Awaiting activation') { $name }
    } 'The fixture row did not become staged after Resume update.' 60000
    $afterResumePrimary = Wait-Value {
        $button = Named-Control $main 'Activate B'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The staged fixture did not expose Activate B.'
    $summary.after_resume_row = $afterResumeRow
    $summary.after_resume_primary = $afterResumePrimary.Current.Name
    $resumed = Read-StoreProfile 'sample'
    $summary.after_resume_phase = $resumed.phase
    $summary.after_resume_prepared = $resumed.prepared
    Require ($resumed.phase -eq 'staged') "Expected the Forest sample to be staged after resume, got '$($resumed.phase)'."
    Require ($resumed.prepared -gt $sample.prepared) "Resume did not prepare more objects ($($sample.prepared) -> $($resumed.prepared))."
    Save-Tree $main (Join-Path $evidence '03-after-resume.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '03-after-resume.png') > $null
    Note "After resume: row='$($summary.after_resume_row)' primary='$($summary.after_resume_primary)' prepared=$($summary.after_resume_prepared)."
    $summary.fixture_manifest_after_resume = Save-RootManifest $root (Join-Path $evidence 'fixture-files-after-resume.txt')
    $changed = Compare-Object `
        (Get-Content -LiteralPath (Join-Path $evidence 'fixture-files-before.txt')) `
        (Get-Content -LiteralPath (Join-Path $evidence 'fixture-files-after-resume.txt'))
    $summary.fixture_manifest_changed_entries = @($changed).Count
    Require ($summary.fixture_manifest_changed_entries -gt 0) 'Resume update did not change any fixture file.'
    Note "Resume update changed $($summary.fixture_manifest_changed_entries) fixture manifest entries."

    $summary.exit_seed = Stop-Launcher $run
    Note "Seed launch exit code=$($summary.exit_seed)."
    Require ($summary.exit_seed -eq 0) "The seed launch exited $($summary.exit_seed)."
    $run = $null
    $main = $null

    # ---- Launch 2: reopen the same root and observe retained staging -------
    $readyRestart = Join-Path $evidence 'ready-restart.txt'
    $run = Start-Launcher @('--fixture-root', $root, '--ready-file', $readyRestart) 'launch-2-restart'
    $main = Open-Main $run
    $readyText = Wait-File $readyRestart 60000
    $summary.restart_ready_marker = if ($null -ne $readyText) { $readyText.Trim() } else { $null }
    Require ($null -ne $readyText -and $readyText.Trim().Length -gt 0) 'The restart launch did not write a non-empty readiness marker.'
    Note "Restart ready marker: '$($summary.restart_ready_marker)'."

    Open-Library $main
    Open-ReviewTools $main
    $null = Select-Fixture $main $fixtureName
    $summary.restart_row = Wait-Value {
        $name = Read-FixtureRow $main $fixtureName
        if ($name) { $name }
    } 'The fixture row is missing after restart.'
    Require ($summary.restart_row -match 'Awaiting activation') "The prepared state was not retained after restart: '$($summary.restart_row)'."
    $restartPrimary = Wait-Value {
        $button = Named-Control $main 'Activate B'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The restarted fixture did not expose Activate B.'
    $summary.restart_primary = $restartPrimary.Current.Name
    $restartProfile = Read-StoreProfile 'sample'
    $summary.restart_phase = $restartProfile.phase
    $summary.restart_prepared = $restartProfile.prepared
    Require ($restartProfile.phase -eq 'staged') "The staged phase was not retained after restart: '$($restartProfile.phase)'."
    Require ($restartProfile.prepared -eq $resumed.prepared) "Prepared object count changed across restart ($($resumed.prepared) -> $($restartProfile.prepared))."
    Save-Tree $main (Join-Path $evidence '04-after-restart.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '04-after-restart.png') > $null
    Note "After restart: row='$($summary.restart_row)' primary='$($summary.restart_primary)' prepared=$($summary.restart_prepared)."

    # ---- Post-restart continuation: activate the prepared generation -------
    Invoke-Control $restartPrimary
    $activatedRow = Wait-Value {
        $name = Read-FixtureRow $main $fixtureName
        if ($name -match 'Generation B' -and $name -match 'Installed') { $name }
    } 'The fixture row did not become generation B after Activate B.' 60000
    $activatedPrimary = Wait-Value {
        $button = Named-Control $main 'Roll back to A'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The activated fixture did not expose Roll back to A.'
    $summary.after_activate_row = $activatedRow
    $summary.after_activate_primary = $activatedPrimary.Current.Name
    $activated = Read-StoreProfile 'sample'
    $summary.after_activate_phase = $activated.phase
    $summary.after_activate_generation = $activated.generation
    Require ($activated.generation -eq 'B') "Expected generation B after activation, got '$($activated.generation)'."
    Require ($activated.phase -eq 'idle') "Expected the idle phase after activation, got '$($activated.phase)'."
    $backup = Join-Path $root 'backups/sample-before-b.json'
    Require (Test-Path -LiteralPath $backup -PathType Leaf) 'Activation did not write the generation-A rollback backup.'
    $backupJson = Get-Content -LiteralPath $backup -Raw | ConvertFrom-Json
    $summary.backup_file = 'backups/sample-before-b.json'
    $summary.backup_setting = Get-Field $backupJson 'setting'
    $summary.backup_world_revision = Get-Field (Get-Field $backupJson 'world') 'revision'
    Save-Tree $main (Join-Path $evidence '05-after-activate.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '05-after-activate.png') > $null
    Note "After activate: row='$($summary.after_activate_row)' primary='$($summary.after_activate_primary)' backup_setting=$($summary.backup_setting)."

    $summary.exit_restart = Stop-Launcher $run
    Note "Restart launch exit code=$($summary.exit_restart)."
    Require ($summary.exit_restart -eq 0) "The restart launch exited $($summary.exit_restart)."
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
    Require ($marker.set -eq 'default') 'The fixture marker changed set during the walkthrough.'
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
    Write-Output ("UPDATE PREPARATION WALKTHROUGH {0}" -f $summary.result)
    if ($script:failures.Count -gt 0) {
        Write-Output ("FAILED: " + ($script:failures -join ' / '))
    }
}
