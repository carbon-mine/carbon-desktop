# CDESK-136: scoped synthetic first-run walkthrough for the native GPUI launcher.
#
# This is supporting automation evidence only. It exercises an empty development
# fixture, creates one instance through the visible form, records the readiness
# response, restarts against the same fixture root and checks the instance was
# retained. It never signs in, never launches a game and never reads or writes
# the ordinary per-user library: LOCALAPPDATA and TEMP are redirected into the
# evidence directory for every child process.
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$EvidenceDirectory,
    [string]$InstanceName = 'CDESK-136 first run'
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

public static class FirstRunWindows {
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

function Find-ControlPrefix($Root, [string]$Prefix, [string]$TypeName) {
    $nodes = $Root.FindAll($scope::Descendants, $everything)
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        try {
            $item = $nodes.Item($i)
            if (!$item.Current.Name.StartsWith($Prefix, [System.StringComparison]::Ordinal)) { continue }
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

function Find-Tab($Root, [string]$Name) {
    $item = Find-Control $Root $Name 'TabItem'
    if (!$item) { $item = Find-Control $Root $Name 'Tab' }
    $item
}

function Find-InstanceRow($Main, [string]$Name) {
    $nodes = $Main.FindAll($scope::Descendants, $everything)
    $fallback = $null
    for ($i = 0; $i -lt $nodes.Count; $i++) {
        try {
            $candidate = $nodes.Item($i)
            if ($candidate.Current.ControlType.ProgrammaticName -ne 'ControlType.ListItem') { continue }
            if (!$candidate.Current.IsEnabled) { continue }
            $pattern = $null
            if (!$candidate.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) { continue }
            if ($candidate.Current.Name -like "*$Name*") { return $candidate }
            if (!$fallback) { $fallback = $candidate }
        } catch { }
    }
    $fallback
}

function Select-Surface($Main, [string]$Name) {
    $tab = Wait-Value {
        $candidate = Find-Tab $Main $Name
        if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
    } "The $Name surface tab is unavailable."
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 150
}

function Show-InstancesMode($Main) {
    $switch = $null
    try {
        $switch = Wait-Value { Named-Control $Main 'Switch to Instances mode' } 'The Library is already in Instances mode.' 5000
    } catch { }
    if ($switch) {
        Note 'Library was in Worlds mode; switched to Instances.'
        Invoke-Control $switch
        Start-Sleep -Milliseconds 300
    }
}

function Select-DetailTab($Main, [string]$Name) {
    $tab = Wait-Value {
        $candidate = Find-Tab $Main $Name
        if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
    } "The $Name detail tab is unavailable."
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 150
}

function Select-Control($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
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

function Window-ForPrefix($Process, [string]$Prefix) {
    $window = [FirstRunWindows]::FindPrefix($Process.Id, $Prefix)
    if ($window -ne [IntPtr]::Zero -and [FirstRunWindows]::IsWindowVisible($window)) {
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
    $rect = [FirstRunWindows+RECT]::new()
    if (![FirstRunWindows]::GetWindowRect($Hwnd, [ref]$rect)) { return $false }
    $width = [Math]::Max(1, $rect.Right - $rect.Left)
    $height = [Math]::Max(1, $rect.Bottom - $rect.Top)
    $bitmap = [System.Drawing.Bitmap]::new($width, $height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    try {
        $ok = [FirstRunWindows]::PrintWindow($Hwnd, $dc, 2)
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
        if ($Run.Hwnd -ne [IntPtr]::Zero) { [FirstRunWindows]::Close($Run.Hwnd) }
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

$readinessNames = @(
    'Saved server · joining is not available',
    'Pack requirements',
    'Java required',
    'Sign-in unavailable',
    'Test account · protected launch is unavailable',
    'Setup ready · protected launch is unavailable',
    'Account check required',
    'Account required',
    'Setup required'
)

function Get-Readiness($Element) {
    $names = Get-Names $Element
    @($names | Where-Object { $readinessNames -contains $_ } | Select-Object -Unique)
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

$summary = [ordered]@{
    generated = (Get-Date).ToUniversalTime().ToString('o')
    host = $env:COMPUTERNAME
    executable = $exe
    executable_sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    evidence_directory = $evidence
    fixture_root = $root
    instance_name = $InstanceName
    empty_launch_ready_file = $null
    home_readiness_after_create = @()
    created_profile = $null
    relaunch_ready_marker = $null
    retained_profile_id = $null
    readiness_state = $null
    readiness_issue_headings = @()
    ordinary_library_created = $null
    ordinary_library_profiles = $null
    result = 'Failed'
    failures = @()
    notes = @()
    non_claims = @(
        'Fixture state is not entitlement, gameplay, packaging or installer proof.',
        'Automation is supporting evidence only; the First play acceptance matrix stays Pending (Not Run).'
    )
}

$run = $null
$main = $null
try {
    # ---- Launch 1: seeded empty fixture -------------------------------------
    $readyEmpty = Join-Path $root 'ready-empty.txt'
    $run = Start-Launcher @('--seed-fixtures', 'empty', '--fixture-root', $root, '--ready-file', $readyEmpty) 'launch-1-empty'
    $main = Open-Main $run
    Start-Sleep -Seconds 2

    Require (Test-Path -LiteralPath $markerFile -PathType Leaf) 'The empty fixture marker was not created.'
    $marker = Get-Content -LiteralPath $markerFile -Raw | ConvertFrom-Json
    Require ($marker.set -eq 'empty') "Expected the empty fixture set, got '$($marker.set)'."
    Require (Test-Path -LiteralPath $libraryFile -PathType Leaf) 'The seeded empty library index is missing.'
    $library = Get-Content -LiteralPath $libraryFile -Raw | ConvertFrom-Json
    Require (@($library.profiles).Count -eq 0) "The empty fixture seeded $($library.profiles.Count) profile(s)."
    $markerRows = @(Get-Field $marker 'rows' @())
    Note "Empty fixture: set=$($marker.set), rows=$($markerRows.Count), profiles=0."

    $summary.empty_launch_ready_file = Test-Path -LiteralPath $readyEmpty
    Note "First launch ready-file present=$($summary.empty_launch_ready_file); frame_ready needs a selected profile, so absence is the expected harness behavior on an empty library."

    Save-Tree $main (Join-Path $evidence '01-empty-home.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '01-empty-home.png') > $null
    Wait-Value { Named-Control $main 'Create instance' } 'Home did not offer Create instance in the first-use state.' > $null
    Require ($null -ne (Named-Control $main 'Import pack')) 'Home did not offer Import pack in the first-use state.'
    Require ($null -ne (Named-Control $main 'Open library')) 'Home did not offer Open library in the first-use state.'
    Require ($null -eq (Find-ControlPrefix $main 'Choose an instance or destination')) 'Home showed an instance picker before any instance existed.'

    Select-Surface $main 'Library'
    Save-Tree $main (Join-Path $evidence '02-empty-library.uia.txt') > $null
    $emptyRail = $null
    try {
        $emptyRail = Wait-Value { Named-Control $main 'No instances' } 'The Library did not expose its empty rail label.' 8000
    } catch { }
    Note "Empty state: Home exposed the first-use actions and no instance picker; Library 'No instances' label exposed=$($null -ne $emptyRail)."
    Select-Surface $main 'Home'
    Wait-Value { Named-Control $main 'Create instance' } 'Home did not return to the first-use state.' > $null

    # ---- Create one instance through the visible form ----------------------
    Invoke-Control (Wait-Value {
        $button = Named-Control $main 'Create instance'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The first-use Create instance action is unavailable.')

    $modal = Wait-Value { Window-ForPrefix $run.Process 'New vanilla instance' } 'The Create dialog did not open.'
    Save-Tree $modal (Join-Path $evidence '03-create-dialog.uia.txt') > $null
    $save = Wait-Value {
        $button = Named-Control $modal 'Create instance'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The Create dialog did not expose an enabled save action.'
    Invoke-Control $save

    $rejection = 'Could not save this instance. Use a profile name of 1 to 80 characters.'
    Wait-Value { Named-Control $modal $rejection } "The empty-name save did not show '$rejection'." > $null
    Note "Create with an empty name was rejected verbatim: '$rejection'."
    Save-Tree $modal (Join-Path $evidence '04-create-empty-name.uia.txt') > $null

    $name = Wait-Value { Named-Control $modal 'Instance name' } 'The instance name edit is missing.'
    Set-Value $name $InstanceName
    Wait-Value { (Read-Value (Named-Control $modal 'Instance name')) -eq $InstanceName } 'The instance name did not reach the form.' > $null
    $save = Wait-Value {
        $button = Named-Control $modal 'Create instance'
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The Create dialog save action disappeared.'
    Invoke-Control $save
    Wait-Value { $null -eq (Window-ForPrefix $run.Process 'New vanilla instance') } 'The Create dialog stayed open after a valid save.' > $null

    $activity = Wait-Value {
        $candidate = Find-ControlContains $main 'Instance saved.' 'StatusBar'
        if (!$candidate) { $candidate = Find-ControlContains $main 'Instance saved.' }
        if ($candidate) { $candidate }
    } 'The saved instance was not reported in the status bar.'
    Note "Create activity: '$($activity.Current.Name)'."

    $picker = Wait-Value {
        $candidate = Find-ControlPrefix $main 'Choose an instance or destination'
        if ($candidate -and $candidate.Current.Name -like "*$InstanceName*") { $candidate }
    } 'Home did not select the created instance.'
    Note "Home picker after create: '$($picker.Current.Name)'."
    $statusEntry = Find-ControlContains $main 'Instance saved.'
    if ($statusEntry) {
        Note "Status text after create: '$($statusEntry.Current.Name)'."
    } else {
        Note 'No "Instance saved." status text was exposed.'
    }
    $summary.home_readiness_after_create = Get-Readiness $main
    Note ("Home readiness after create: " + ($summary.home_readiness_after_create -join ' | '))
    Save-Tree $main (Join-Path $evidence '05-home-created.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '05-home-created.png') > $null

    $library = Get-Content -LiteralPath $libraryFile -Raw | ConvertFrom-Json
    Require (@($library.profiles).Count -eq 1) "Expected one profile after Create, found $(@($library.profiles).Count)."
    $created = @($library.profiles)[0]
    $createdName = Get-Field $created 'name'
    $createdId = Get-Field $created 'id'
    $createdVersion = Get-Field $created 'version'
    $createdMemory = Get-Field $created 'memoryMib'
    $createdWidth = Get-Field $created 'windowWidth'
    $createdHeight = Get-Field $created 'windowHeight'
    Require ($createdName -eq $InstanceName) "Stored profile name '$createdName' differs from '$InstanceName'."
    $summary.created_profile = [ordered]@{
        id = $createdId
        name = $createdName
        version = $createdVersion
        memoryMib = $createdMemory
        windowWidth = $createdWidth
        windowHeight = $createdHeight
        serverAddress = Get-Field $created 'serverAddress'
    }
    Copy-Item -LiteralPath $libraryFile -Destination (Join-Path $evidence 'profiles-after-create.json')
    Note "Created profile id=$createdId version=$createdVersion memoryMib=$createdMemory window=${createdWidth}x${createdHeight}."

    # ---- Readiness response ------------------------------------------------
    Select-Surface $main 'Library'
    Show-InstancesMode $main
    $row = Wait-Value { Find-InstanceRow $main $InstanceName } 'The created instance row is missing from the Library.'
    Select-Control $row
    Select-DetailTab $main 'Overview'
    if (!(Named-Control $main 'Check setup') -and !(Named-Control $main 'Recheck setup')) {
        $diagnostics = Wait-Value { Named-Control $main 'Setup diagnostics' } 'The Overview did not expose the Setup diagnostics disclosure.'
        Invoke-Control $diagnostics
        Start-Sleep -Milliseconds 300
    }
    $check = Wait-Value {
        $button = Named-Control $main 'Check setup'
        if (!$button) { $button = Named-Control $main 'Recheck setup' }
        if ($button -and $button.Current.IsEnabled) { $button }
    } 'The Overview did not expose an enabled setup check action.'
    Note "Setup action invoked: '$($check.Current.Name)'."
    Invoke-Control $check

    $busySeen = $false
    $completed = $false
    $invoked = [DateTime]::UtcNow
    $deadline = $invoked.AddSeconds(180)
    while ([DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 400
        $recheck = Named-Control $main 'Recheck setup'
        if ($recheck -and $recheck.Current.IsEnabled) { $completed = $true; break }
        $checkNow = Named-Control $main 'Check setup'
        if ($checkNow) {
            if (!$checkNow.Current.IsEnabled) {
                $busySeen = $true
            } elseif ($busySeen) {
                $completed = $true
                break
            } elseif (([DateTime]::UtcNow - $invoked).TotalSeconds -gt 5) {
                # The action re-enabled without an observable busy frame; keep the
                # captured tree instead of waiting out the deadline.
                $completed = $true
                break
            }
        }
    }
    Save-Tree $main (Join-Path $evidence '06-readiness-response.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '06-readiness-response.png') > $null
    Require $completed 'Check setup did not finish within 180 seconds.'

    $names = Get-Names $main
    $names | Set-Content -Encoding utf8 (Join-Path $evidence 'readiness-all-names.txt')
    $keywords = 'Validation:|Version source|Metadata SHA|Client size|Asset index size|Library entries|Detected Java|Client JAR|Managed JDK|JDK download|Files reused|Java settings validation|: (Error|Warning|Unavailable)$|required|unavailable|No compatible|Missing|Repair needed|could not|failed'
    $filtered = @($names | Where-Object { $_ -match $keywords })
    $filtered | Set-Content -Encoding utf8 (Join-Path $evidence 'readiness-lines.txt')
    $summary.readiness_state = @($names | Where-Object { $_ -like 'Validation:*' } | Select-Object -First 1)[0]
    $summary.readiness_issue_headings = @($names | Where-Object { $_ -match '^.+: (Error|Warning|Unavailable)$' } | Select-Object -Unique)
    Note "Readiness state: '$($summary.readiness_state)'."
    Note ("Readiness issue headings: " + ($summary.readiness_issue_headings -join ' | '))

    # ---- Restart and reopen the retained fixture ---------------------------
    $exitOne = Stop-Launcher $run
    Note "First launch exit code=$exitOne."
    $run = $null
    $main = $null

    $readyRelaunch = Join-Path $root 'ready-relaunch.txt'
    $run = Start-Launcher @('--fixture-root', $root, '--ready-file', $readyRelaunch) 'launch-2-relaunch'
    $main = Open-Main $run
    $readyText = Wait-File $readyRelaunch 60000
    Require ($null -ne $readyText) 'The relaunch did not write its ready marker.'
    $summary.relaunch_ready_marker = $readyText.Trim()
    Note "Relaunch ready marker: '$($readyText.Trim())'."

    Wait-Value {
        $picker = Find-ControlPrefix $main 'Choose an instance or destination'
        if ($picker -and $picker.Current.Name -like "*$InstanceName*") { $picker }
    } 'The relaunch did not show the retained instance on Home.' > $null
    Save-Tree $main (Join-Path $evidence '07-relaunch-home.uia.txt') > $null
    Save-Shot $run.Hwnd (Join-Path $evidence '07-relaunch-home.png') > $null

    Select-Surface $main 'Library'
    Show-InstancesMode $main
    $row = Wait-Value { Find-InstanceRow $main $InstanceName } 'The retained instance row is missing after relaunch.'
    Select-Control $row
    Select-DetailTab $main 'Settings'
    foreach ($expected in @(
        "Minecraft version: $createdVersion",
        "Maximum memory: $createdMemory MiB",
        ('Starting window: {0} {1} {2}' -f $createdWidth, [char]0x00D7, $createdHeight)
    )) {
        Wait-Value { Named-Control $main $expected } "Settings did not retain '$expected' after relaunch." > $null
    }
    Save-Tree $main (Join-Path $evidence '08-relaunch-settings.uia.txt') > $null

    $library = Get-Content -LiteralPath $libraryFile -Raw | ConvertFrom-Json
    Require (@($library.profiles).Count -eq 1) "Expected one retained profile, found $(@($library.profiles).Count)."
    $retained = @($library.profiles)[0]
    $retainedId = Get-Field $retained 'id'
    Require ($retainedId -eq $createdId) "The retained profile id '$retainedId' differs from '$createdId'."
    $summary.retained_profile_id = $retainedId
    Copy-Item -LiteralPath $libraryFile -Destination (Join-Path $evidence 'profiles-after-relaunch.json')
    Note "Relaunch retained profile id=$retainedId with the same name, version, memory and window settings."

    $exitTwo = Stop-Launcher $run
    Note "Relaunch exit code=$exitTwo."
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
    Require ($marker.set -eq 'empty') 'The fixture marker changed set during the walkthrough.'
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
    Write-Output ("FIRST-RUN WALKTHROUGH {0}" -f $summary.result)
    if ($script:failures.Count -gt 0) {
        Write-Output ("FAILED: " + ($script:failures -join ' / '))
    }
}
