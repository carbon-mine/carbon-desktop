# Deterministic checks for the generic-list enumeration idiom in
# contrast-evidence-first-slice.ps1 (CDESK-136). The capture script is read from
# disk, so the static checks follow its source; the runtime checks need no
# launcher, UIA provider or desktop session. Runs under both Windows PowerShell
# 5.1 and PowerShell 7. Not part of the required CI gate.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$source = Join-Path $PSScriptRoot 'contrast-evidence-first-slice.ps1'

function New-ObjectList([object[]]$Items) {
    $list = New-Object System.Collections.Generic.List[object]
    foreach ($item in $Items) { $list.Add($item) }
    return ,$list
}
function Assert-Sequence($Actual, [object[]]$Expected, [string]$Case) {
    $items = @($Actual)
    if ($items.Count -ne $Expected.Count) { throw "$Case yielded $($items.Count) items instead of $($Expected.Count)." }
    for ($index = 0; $index -lt $Expected.Count; $index++) {
        if (![object]::ReferenceEquals($items[$index], $Expected[$index])) { throw "$Case changed item $index." }
    }
}

$first = [ordered]@{ name = 'first' }
$second = [ordered]@{ name = 'second' }

# The bare @() wrap over a generic List[object] is the CDESK-136 failure. If a
# future PowerShell stops throwing, this fixture no longer covers the defect.
foreach ($case in @(@{ Name = 'empty'; Value = (New-ObjectList @()) }, @{ Name = 'non-empty'; Value = (New-ObjectList @($first)) })) {
    $threw = $false
    try { $null = @($case.Value) } catch { $threw = $true }
    if (!$threw) { throw "The bare @() over the $($case.Name) List[object] no longer throws; the regression fixture no longer covers the defect." }
}

# The idiom used by the capture script keeps count, order and item identity for
# List[object] and for the plain arrays returned on the no-pixels path.
Assert-Sequence (@((New-ObjectList @()) | ForEach-Object { $_ })) @() 'The empty list idiom'
Assert-Sequence (@((New-ObjectList @($first)) | ForEach-Object { $_ })) @($first) 'The single-item list idiom'
Assert-Sequence (@((New-ObjectList @($first, $second)) | ForEach-Object { $_ })) @($first, $second) 'The multi-item list idiom'
Assert-Sequence (@(@() | ForEach-Object { $_ })) @() 'The empty array idiom'
Assert-Sequence (@(@($first, $second) | ForEach-Object { $_ })) @($first, $second) 'The multi-item array idiom'

$text = Get-Content -LiteralPath $source -Raw
$tokens = $null
$parseErrors = $null
$null = [System.Management.Automation.Language.Parser]::ParseFile($source, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count -gt 0) { throw "contrast-evidence-first-slice.ps1 does not parse: $($parseErrors -join '; ')" }

# Every site reported in #372 uses the idiom and no longer uses the bare wrap.
$sites = @(
    @{ Name = 'text cluster rejections'; Idiom = 'rejections = @($textCluster.rejections | ForEach-Object { $_ })'; Bare = 'rejections = @($textCluster.rejections)' },
    @{ Name = 'excluded elements'; Idiom = 'excludedFromSet = @($excludedElements | ForEach-Object { $_ })'; Bare = 'excludedFromSet = @($excludedElements)' },
    @{ Name = 'rejected samples'; Idiom = "`$result.tiles['rejectedSamples'] = @(`$rejected | ForEach-Object { `$_ })"; Bare = "`$result.tiles['rejectedSamples'] = @(`$rejected)" },
    @{ Name = 'known control attempts'; Idiom = 'attempts = @($knownAttempts | ForEach-Object { $_ })'; Bare = 'attempts = @($knownAttempts)' }
)
foreach ($site in $sites) {
    if ($text.IndexOf($site.Idiom, [StringComparison]::Ordinal) -lt 0) { throw "$($site.Name) does not use the enumeration idiom." }
    if ($text.IndexOf($site.Bare, [StringComparison]::Ordinal) -ge 0) { throw "$($site.Name) still uses the bare @() wrap." }
}

# No generic List[object] variable in the script is wrapped with a bare @().
$listVariables = [regex]::Matches($text, '\$(\w+)\s*=\s*New-Object System\.Collections\.Generic\.List\[object\]') | ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique
foreach ($name in $listVariables) {
    if ($text.IndexOf("@(`$$name)", [StringComparison]::Ordinal) -ge 0) { throw "The List[object] variable `$$name is still wrapped with a bare @()." }
}

'PASS List[object] enumeration keeps count, order and identity, and the #372 sites use the idiom.'
