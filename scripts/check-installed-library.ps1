# SPDX-License-Identifier: MPL-2.0
# Read only the installed child. Never print arbitrary UIA text or a desktop tree.
param(
    [Parameter(Mandatory)][int]$LauncherId,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{8}$')][string]$Tag
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
$uia = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$selection = [System.Windows.Automation.SelectionItemPattern]::Pattern
$clock = [Diagnostics.Stopwatch]::StartNew()

function Wait-Evidence([scriptblock]$Read) {
    while ($clock.Elapsed.TotalSeconds -lt 60) {
        if ($launcher.HasExited) { throw 'Launcher exited' }
        try {
            $item = & $Read
            if ($null -ne $item) { return $item }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Reacquire a rerendered control, never repeat an action.
        }
        Start-Sleep -Milliseconds 125
    }
    throw 'UIA deadline exceeded'
}

function Find-Unique($Parent, [string]$Type, [string]$Label) {
    if ($null -eq $Parent) { return }
    $nameFilter = [System.Windows.Automation.PropertyCondition]::new($uia::NameProperty, $Label)
    $nodes = $Parent.FindAll($scope::Descendants, $nameFilter)
    $found = $null
    foreach ($item in $nodes) {
        if ($item.Current.ControlType.ProgrammaticName -cne "ControlType.$Type") { continue }
        if ($null -ne $found) { throw 'Ambiguous control' }
        $found = $item
    }
    return $found
}

function Find-Selected($Parent, [string]$Type, [string]$Label) {
    $item = Find-Unique $Parent $Type $Label
    if ($null -ne $item -and $item.GetCurrentPattern($selection).Current.IsSelected) { return $item }
}

function Select-Tab($Parent, [string]$Label) {
    $item = Wait-Evidence { Find-Unique $Parent TabItem $Label }
    $item.GetCurrentPattern($selection).Select()
    Wait-Evidence { Find-Selected $Parent TabItem $Label } | Out-Null
}

$phase = 'window'
try {
    if ($env:WITNESS_MODE -cne 'reopen-library' -or $env:HOST_ENVIRONMENT -cne 'github-hosted') {
        throw 'Unexpected mode'
    }
    $launcher = Get-Process -Id $LauncherId
    $expected = [IO.Path]::GetFullPath((Join-Path $PWD '..\app\carbon-desktop-gpui.exe'))
    if ($launcher.Path -ine $expected) { throw 'Unexpected executable' }
    $byProcess = [System.Windows.Automation.PropertyCondition]::new($uia::ProcessIdProperty, $LauncherId)
    $main = Wait-Evidence {
        $windows = $uia::RootElement.FindAll($scope::Children, $byProcess)
        $found = $null
        foreach ($candidate in $windows) {
            if ($candidate.Current.Name -cnotin @('Carbon Desktop', 'Carbon Desktop · GPUI')) { continue }
            if ($null -ne $found) { throw 'Ambiguous launcher window' }
            $found = $candidate
        }
        return $found
    }
    $profileName = "Reopen $Tag"
    $phase = 'home'
    Wait-Evidence { Find-Selected $main TabItem 'Home' } | Out-Null
    Wait-Evidence { Find-Unique $main ListItem "$profileName, Minecraft 1.20.4 · Vanilla" } | Out-Null
    $phase = 'library'
    Select-Tab $main 'Library'
    Wait-Evidence { Find-Selected $main ListItem "$profileName, Vanilla 1.20.4" } | Out-Null
    $detail = Wait-Evidence { Find-Unique $main Group $profileName }
    $phase = 'world'
    Wait-Evidence {
        $worlds = Find-Unique $detail Group 'Local worlds'
        Find-Unique $worlds Text "Valley $Tag"
    } | Out-Null
    $phase = 'settings'
    Select-Tab $detail 'Settings'
    foreach ($label in @('Minecraft version: 1.20.4', 'Maximum memory: 3072 MiB', 'Starting window: 1440 × 900')) {
        Wait-Evidence { Find-Unique $detail Text $label } | Out-Null
    }
    if ($launcher.HasExited) { throw 'Launcher exited' }
    Write-Output 'PASS stored library'
} catch {
    Write-Output "FAIL $phase"
    exit 1
}
