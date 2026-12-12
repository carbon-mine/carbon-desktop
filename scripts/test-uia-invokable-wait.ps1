# Deterministic checks for Wait-Invokable in check-gpui-uia.ps1. The helper is
# read from the real script (not copied), so this test follows its source. It
# runs without the launcher, UIA provider or a desktop session: Named-Control is
# replaced with a queue of fake controls. Not part of the required CI gate.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$source = Join-Path $PSScriptRoot 'check-gpui-uia.ps1'
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($source, [ref]$tokens, [ref]$errors)
if ($errors.Count -gt 0) { throw "check-gpui-uia.ps1 does not parse: $($errors -join '; ')" }
$definition = $ast.Find({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Wait-Invokable'
}, $true)
if (!$definition) { throw 'Wait-Invokable is missing from check-gpui-uia.ps1.' }
. ([scriptblock]::Create($definition.Extent.Text))

# A real .NET-shaped element: method exceptions keep their type, as UIA does.
class FakeControl {
    [object]$Current
    [bool]$HasPattern
    [bool]$Stale
    [bool]$FailOther
    FakeControl([bool]$enabled, [bool]$hasPattern, [bool]$stale, [bool]$failOther) {
        $this.Current = [pscustomobject]@{
            IsEnabled = $enabled
            Name = 'App settings'
            ControlType = [pscustomobject]@{ ProgrammaticName = 'ControlType.Button' }
        }
        $this.HasPattern = $hasPattern
        $this.Stale = $stale
        $this.FailOther = $failOther
    }
    [object[]] GetSupportedPatterns() {
        if ($this.Stale) { throw (New-Object System.Windows.Automation.ElementNotAvailableException) }
        if ($this.FailOther) { throw [System.InvalidOperationException]::new('provider failed') }
        if ($this.HasPattern) { return @([pscustomobject]@{ ProgrammaticName = 'InvokePatternIdentifiers.Pattern' }) }
        return @()
    }
    [bool] TryGetCurrentPattern([object]$pattern, [ref]$value) {
        if ($this.Stale) { throw (New-Object System.Windows.Automation.ElementNotAvailableException) }
        if (!$this.HasPattern) { return $false }
        $value.Value = $pattern
        return $true
    }
}

$script:controls = [System.Collections.Generic.Queue[object]]::new()
function Named-Control($Window, [string]$Name) {
    if ($script:controls.Count -eq 0) { return $null }
    if ($script:controls.Count -eq 1) { return $script:controls.Peek() }
    return $script:controls.Dequeue()
}
function Set-Controls([object[]]$Items) {
    $script:controls = [System.Collections.Generic.Queue[object]]::new()
    foreach ($item in $Items) { $script:controls.Enqueue($item) }
}

# Positive: a blocked owner control becomes enabled with InvokePattern.
Set-Controls @(([FakeControl]::new($false, $false, $false, $false)), ([FakeControl]::new($true, $true, $false, $false)))
$restored = Wait-Invokable $null 'App settings' 3000
if (!$restored.Current.IsEnabled) { throw 'The positive case returned a disabled control.' }
if ($script:controls.Count -ne 1) { throw 'The positive case did not poll past the blocked control.' }

# Negative: a control that never becomes invokable fails with the observed state.
Set-Controls @(([FakeControl]::new($false, $false, $false, $false)))
$message = ''
try { Wait-Invokable $null 'App settings' 300 | Out-Null; throw 'The negative case unexpectedly succeeded.' }
catch { $message = $_.Exception.Message }
if ($message -notmatch 'did not become enabled with InvokePattern') { throw "The negative case did not report the bounded wait: $message" }
if ($message -notmatch "name='App settings'") { throw "The negative case did not name the control: $message" }
if ($message -notmatch 'enabled=False') { throw "The negative case did not report IsEnabled: $message" }
if ($message -notmatch 'patterns=\[\]') { throw "The negative case did not report the supported patterns: $message" }

# Stale: ElementNotAvailableException is treated as "not ready yet", not a failure.
Set-Controls @(([FakeControl]::new($true, $true, $true, $false)), ([FakeControl]::new($true, $true, $false, $false)))
$stale = Wait-Invokable $null 'App settings' 3000
if (!$stale.Current.IsEnabled) { throw 'The stale case returned a disabled control.' }
if ($script:controls.Count -ne 1) { throw 'The stale case did not retry after the stale element.' }

# Any other provider failure still surfaces instead of being masked as a timeout.
Set-Controls @(([FakeControl]::new($true, $true, $false, $true)))
$other = ''
try { Wait-Invokable $null 'App settings' 300 | Out-Null; throw 'The provider failure was swallowed.' }
catch { $other = $_.Exception.Message }
if ($other -notmatch 'provider failed') { throw "The provider failure was not surfaced: $other" }
if ($other -match 'did not become enabled') { throw 'The provider failure was converted into a timeout.' }

'PASS Wait-Invokable waits for enabled InvokePattern, reports the blocked state, tolerates a stale element and does not mask other failures.'
