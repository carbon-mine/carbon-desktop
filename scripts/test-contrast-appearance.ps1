# Deterministic checks for the appearance parameter in
# contrast-evidence-first-slice.ps1 (CDESK-135 light pairing). The capture script
# is read from disk, so these static checks follow its source; no launcher, UIA
# provider or desktop session is needed. Runs under both Windows PowerShell 5.1
# and PowerShell 7. Not part of the required CI gate.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$source = Join-Path $PSScriptRoot 'contrast-evidence-first-slice.ps1'
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($source, [ref]$tokens, [ref]$errors)
if ($errors.Count -gt 0) { throw "contrast-evidence-first-slice.ps1 does not parse: $($errors -join '; ')" }
$text = Get-Content -LiteralPath $source -Raw

# --- The parameter: string, ValidateSet dark/light, default dark. ---
$appearanceParam = @($ast.ParamBlock.Parameters | Where-Object { $_.Name.VariablePath.UserPath -eq 'Appearance' })
if ($appearanceParam.Count -ne 1) { throw "The script declares $($appearanceParam.Count) Appearance parameters instead of 1." }
$appearanceParam = $appearanceParam[0]
if ($appearanceParam.StaticType.Name -ne 'String') { throw "The Appearance parameter is $($appearanceParam.StaticType.Name) instead of String." }
if ($null -eq $appearanceParam.DefaultValue -or $appearanceParam.DefaultValue.Extent.Text -ne "'dark'") {
    throw "The Appearance default is '$($appearanceParam.DefaultValue.Extent.Text)' instead of 'dark'; the dark result must stay the default."
}
$validateSet = @($appearanceParam.Attributes | Where-Object { $_ -is [System.Management.Automation.Language.AttributeAst] -and $_.TypeName.Name -eq 'ValidateSet' })
if ($validateSet.Count -ne 1) { throw 'The Appearance parameter does not declare exactly one ValidateSet.' }
$allowed = @($validateSet[0].PositionalArguments | ForEach-Object { $_.Extent.Text.Trim("'") })
if (($allowed -join ',') -ne 'dark,light') { throw "The Appearance ValidateSet is '$($allowed -join ',')' instead of dark,light." }

# --- The frame name derives from the appearance and keeps the dark default. ---
$frameAssignment = $ast.Find({
    param($node)
    $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and $node.Left.Extent.Text -eq '$frameName'
}, $true)
if (!$frameAssignment) { throw '$frameName is missing from contrast-evidence-first-slice.ps1.' }
foreach ($case in @(@{ Appearance = 'dark'; Expected = 'home-dark-focus' }, @{ Appearance = 'light'; Expected = 'home-light-focus' })) {
    $Appearance = $case.Appearance
    $frameName = & ([scriptblock]::Create($frameAssignment.Right.Extent.Text))
    if ($frameName -ne $case.Expected) { throw "`$frameName for $($case.Appearance) is '$frameName' instead of '$($case.Expected)'." }
}

# --- Thresholds stay one shared set: no appearance branch inside $Th. ---
$thAssignment = $ast.Find({
    param($node)
    $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and $node.Left.Extent.Text -eq '$Th'
}, $true)
if (!$thAssignment) { throw '$Th is missing from contrast-evidence-first-slice.ps1.' }
if ($thAssignment.Right.Extent.Text.IndexOf('$Appearance', [StringComparison]::Ordinal) -ge 0) {
    throw '$Th branches on the appearance; thresholds must stay one shared set.'
}

# --- The appearance reaches the fixture, the frames and the manifest. ---
$required = @(
    "Set-Content -LiteralPath (Join-Path `$fixtureRoot 'shell-appearance.json') -Value ('`"{0}`"' -f `$Appearance) -Encoding utf8",
    'frame       = $frameName',
    'appearance  = $Appearance',
    'appearance    = $Appearance',
    'thresholds  = $Th',
    'bands       = [ordered]@{ ring = @((-1 * [int]$Th[''ringInsidePx'']), [int]$Th[''ringOutsidePx'']); boundaryBackdrop = @([int]$Th[''boundaryBackdropInner''], [int]$Th[''boundaryBackdropOuter'']); ringBackdrop = @([int]$Th[''ringBackdropInner''], [int]$Th[''ringBackdropOuter'']); textRect = $null }',
    'Save-EvidenceCapture -Hwnd $hwnd -Path (Join-Path $out "$frameName-probe.png")',
    'Invoke-EvidenceStableCapture -Hwnd $hwnd -Path (Join-Path $out "$frameName-U.png") -Label "$frameName-U"',
    'Invoke-EvidenceStableCapture -Hwnd $hwnd -Path (Join-Path $out "$frameName-F.png") -Label "$frameName-F"'
)
foreach ($snippet in $required) {
    if ($text.IndexOf($snippet, [StringComparison]::Ordinal) -lt 0) { throw "The script no longer contains: $snippet" }
}
if ($text.IndexOf("'home-dark-focus", [StringComparison]::Ordinal) -ge 0) {
    throw "A frame/file name is still hard-coded dark; it must derive from `$frameName."
}

# --- Manifest provenance survives the parameterization. ---
foreach ($field in @('commit      = [string]$CommitSha', 'sourceRef   = [string]$SourceRef', "repository  = 'carbon-mine/carbon-desktop'", 'executable  = if ($null -ne $exe)', 'seed        = [ordered]@{ fixtures = ''default''', 'helperDrift = $null', 'verdictScope = [ordered]@{')) {
    if ($text.IndexOf($field, [StringComparison]::Ordinal) -lt 0) { throw "Manifest provenance no longer contains: $field" }
}

'PASS Appearance is an explicit dark-default parameter that reaches only the seeded preference, frame names and manifest provenance; thresholds and bands stay shared.'
