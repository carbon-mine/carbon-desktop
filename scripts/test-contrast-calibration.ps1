# Deterministic checks for capture-coordinate calibration and focus isolation in
# contrast-evidence-first-slice.ps1 (CDESK-135). The functions are read from the
# real script (not copied), so this test follows their source. It needs no
# launcher, UIA provider or desktop session: buffers, mappings and control records
# are synthetic. With -ArtifactDir it also replays a hosted contrast artifact
# (manifest.json + home-<appearance>-focus-U/F.png) through the same functions.
# Runs under both Windows PowerShell 5.1 and PowerShell 7. Not part of the required CI gate.
param([string]$ArtifactDir)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$source = Join-Path $PSScriptRoot 'contrast-evidence-first-slice.ps1'
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($source, [ref]$tokens, [ref]$errors)
if ($errors.Count -gt 0) { throw "contrast-evidence-first-slice.ps1 does not parse: $($errors -join '; ')" }

# $Th is extracted from the script so the test drives the real thresholds and
# pins the values this calibration was designed against.
$thAssignment = $ast.Find({
    param($node)
    $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and $node.Left.Extent.Text -eq '$Th'
}, $true)
if (!$thAssignment) { throw '$Th is missing from contrast-evidence-first-slice.ps1.' }
$Th = & ([scriptblock]::Create($thAssignment.Right.Extent.Text))

$expectedThresholds = [ordered]@{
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
if ($Th.Count -ne $expectedThresholds.Count) { throw "`$Th declares $($Th.Count) thresholds instead of $($expectedThresholds.Count); the calibration was designed against the recorded set." }
foreach ($key in $expectedThresholds.Keys) {
    if (!($Th.ContainsKey($key))) { throw "`$Th no longer declares $key." }
    if ([double]$Th[$key] -ne [double]$expectedThresholds[$key]) { throw "`$Th['$key'] is $($Th[$key]) instead of $($expectedThresholds[$key]); thresholds must not change in this lane." }
}

foreach ($name in @(
    'Convert-UiaRectToBitmap', 'Get-PixelBuffer',
    'Get-PixelAt', 'Get-RectColors', 'Get-Median', 'Get-MedianColor', 'Get-ColorHex',
    'ConvertTo-LinearChannel', 'Get-RelativeLuminance', 'Get-ContrastRatio',
    'Get-MaxChannelDelta', 'Measure-EdgeAlignment', 'Get-PaintedEdgeProfile',
    'Get-CaptureMappings', 'Resolve-BitmapCalibration', 'Get-ContaminationCulprits',
    'Test-NeutralFocus', 'Measure-FocusDiff'
)) {
    $definition = $ast.Find({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name
    }, $true)
    if (!$definition) { throw "$name is missing from contrast-evidence-first-slice.ps1." }
    . ([scriptblock]::Create($definition.Extent.Text))
}

function New-Buffer([int]$Width, [int]$Height, [int]$R, [int]$G, [int]$B) {
    $stride = $Width * 4
    $bytes = New-Object byte[] ($stride * $Height)
    $buffer = [pscustomobject]@{ width = $Width; height = $Height; stride = $stride; bytes = $bytes }
    Fill-Rect $buffer 0 0 ($Width - 1) ($Height - 1) $R $G $B
    return $buffer
}
function Set-Pixel($Buffer, [int]$X, [int]$Y, [int]$R, [int]$G, [int]$B) {
    if ($X -lt 0 -or $Y -lt 0 -or $X -ge $Buffer.width -or $Y -ge $Buffer.height) { return }
    $i = ($Y * $Buffer.stride) + ($X * 4)
    $Buffer.bytes[$i] = [byte]$B
    $Buffer.bytes[$i + 1] = [byte]$G
    $Buffer.bytes[$i + 2] = [byte]$R
}
function Fill-Rect($Buffer, [int]$Left, [int]$Top, [int]$Right, [int]$Bottom, [int]$R, [int]$G, [int]$B) {
    for ($y = $Top; $y -le $Bottom; $y++) {
        for ($x = $Left; $x -le $Right; $x++) { Set-Pixel $Buffer $x $y $R $G $B }
    }
}
function New-RectInfo([int]$X, [int]$Y, [int]$Width, [int]$Height) {
    return [pscustomobject]@{ left = $X; top = $Y; x = $X; y = $Y; width = $Width; height = $Height; right = ($X + $Width - 1); bottom = ($Y + $Height - 1) }
}
function New-Mapping([string]$Name, [int]$OriginLeft, [int]$OriginTop, [string]$OffsetName, [int]$OffsetLeft, [int]$OffsetTop) {
    return [pscustomobject]@{
        name       = $Name
        originName = $Name
        origin     = [pscustomobject]@{ left = $OriginLeft; top = $OriginTop }
        offsetName = $OffsetName
        offset     = [pscustomobject]@{ left = $OffsetLeft; top = $OffsetTop }
        aliases    = @()
    }
}

# --- Painted-edge alignment: the pill's own edges decide, not the manifest. ---
# Buffer 200x100, card (31,34,25); painted pill x37..98 y20..59, fill (75,72,68).
$buffer = New-Buffer 200 100 31 34 25
Fill-Rect $buffer 37 20 98 59 75 72 68

$exact = Measure-EdgeAlignment -Buffer $buffer -Rect (New-RectInfo 37 20 62 40)
if (!$exact.allAligned -or $exact.alignedCount -ne 4) { throw "The exact pill rect did not align all four edges (aligned $($exact.alignedCount))." }

# The recorded defect: a 7 px x shift (the DWM frame origin) still hits the
# pill vertically but misses left and right, so the four-side rule rejects it.
$shiftedX = Measure-EdgeAlignment -Buffer $buffer -Rect (New-RectInfo 44 20 62 40)
if ($shiftedX.alignedCount -ne 2) { throw "A 7 px x shift aligned $($shiftedX.alignedCount) sides instead of 2." }
if ($shiftedX.alignedSides -contains 'left' -or $shiftedX.alignedSides -contains 'right') { throw 'A 7 px x shift was accepted on the left/right edges.' }
$shiftedY = Measure-EdgeAlignment -Buffer $buffer -Rect (New-RectInfo 37 27 62 40)
if ($shiftedY.alignedCount -ne 2) { throw "A 7 px y shift aligned $($shiftedY.alignedCount) sides instead of 2." }
if ($shiftedY.alignedSides -contains 'top' -or $shiftedY.alignedSides -contains 'bottom') { throw 'A 7 px y shift was accepted on the top/bottom edges.' }

# --- Calibration resolves uniquely, and fails closed otherwise. ---
$mappings = @(
    (New-Mapping 'dwm-frame' 7 0 'none' 0 0),
    (New-Mapping 'window-rect' 0 0 'none' 0 0),
    (New-Mapping 'client-screen' 8 51 'none' 0 0)
)
$calibration = Resolve-BitmapCalibration -Buffer $buffer -Rect (New-RectInfo 37 20 62 40) -Mappings $mappings
if (!$calibration.unique -or $null -eq $calibration.chosen -or $calibration.chosen.name -ne 'window-rect') {
    throw "The calibration did not uniquely choose window-rect (chosen '$($calibration.chosen.name)')."
}
$dwmCandidate = @($calibration.candidates | Where-Object { $_.name -eq 'dwm-frame' })[0]
if ($dwmCandidate.alignedCount -ne 2) { throw "The DWM candidate aligned $($dwmCandidate.alignedCount) sides instead of 2." }

# Two candidates that disagree by one pixel both align (the strips tolerate
# <= 1 px), so the resolver must report ambiguity and choose nothing.
$ambiguous = Resolve-BitmapCalibration -Buffer $buffer -Rect (New-RectInfo 37 20 62 40) -Mappings @(
    (New-Mapping 'window-rect' 0 0 'none' 0 0),
    (New-Mapping 'window-rect-shifted' 0 0 'one-px' 1 0)
)
if ($ambiguous.unique -or $null -ne $ambiguous.chosen -or !$ambiguous.ambiguous) { throw 'A one-pixel disagreement between candidates was not reported as ambiguous.' }

# Nothing painted under the rect: no candidate may win.
$blank = New-Buffer 200 100 31 34 25
$noMatch = Resolve-BitmapCalibration -Buffer $blank -Rect (New-RectInfo 37 20 62 40) -Mappings $mappings
if ($noMatch.unique -or $null -ne $noMatch.chosen) { throw 'The calibration chose an origin over a uniform surface.' }

# --- Candidate mappings: equal origins are one candidate, offsets only when real. ---
$mapped = @(Get-CaptureMappings -FrameRect (New-RectInfo 7 0 522 713) -WindowRect (New-RectInfo 0 0 536 720) -ClientScreenRect (New-RectInfo 8 51 520 661) -Offset ([pscustomobject]@{ left = 0; top = 0 }))
if ($mapped.Count -ne 3) { throw "Get-CaptureMappings returned $($mapped.Count) mappings instead of 3 for a zero offset." }
$windowMapping = @($mapped | Where-Object { $_.originName -eq 'window-rect' })
if ($windowMapping.Count -ne 1) { throw 'The window origin was not de-duplicated to one mapping.' }
if (!(@($windowMapping[0].aliases) -contains 'screen-zero')) { throw 'The aliased screen-zero origin was not recorded on the window mapping.' }
$withOffset = @(Get-CaptureMappings -FrameRect (New-RectInfo 7 0 522 713) -WindowRect (New-RectInfo 0 0 536 720) -ClientScreenRect (New-RectInfo 8 51 520 661) -Offset ([pscustomobject]@{ left = 1; top = 0 }))
if ($withOffset.Count -ne 6) { throw "Get-CaptureMappings returned $($withOffset.Count) mappings instead of 6 for a non-zero offset." }

# --- Focus diff: ring components stay in band, a far blob is attributed. ---
$bufferU = New-Buffer 140 140 31 34 25
$bufferF = New-Buffer 140 140 31 34 25
for ($x = 10; $x -le 30; $x++) { Set-Pixel $bufferF $x 10 200 200 200; Set-Pixel $bufferF $x 30 200 200 200 }
for ($y = 10; $y -le 30; $y++) { Set-Pixel $bufferF 10 $y 200 200 200; Set-Pixel $bufferF 30 $y 200 200 200 }
$cleanDiff = Measure-FocusDiff -BufferU $bufferU -BufferF $bufferF -Rect (New-RectInfo 10 10 21 21)
if ($cleanDiff.changedOutsideBand -ne 0) { throw "The clean ring reported $($cleanDiff.changedOutsideBand) changed pixels outside the band." }
if ($cleanDiff.contaminatingComponentCount -ne 0) { throw "The clean ring reported $($cleanDiff.contaminatingComponentCount) contaminating components." }

Fill-Rect $bufferF 100 100 104 104 200 200 200
$dirtyDiff = Measure-FocusDiff -BufferU $bufferU -BufferF $bufferF -Rect (New-RectInfo 10 10 21 21)
if ($dirtyDiff.changedOutsideBand -ne 25) { throw "The far blob reported $($dirtyDiff.changedOutsideBand) changed pixels outside the band instead of 25." }
if ($dirtyDiff.contaminatingComponentCount -ne 1) { throw "The far blob reported $($dirtyDiff.contaminatingComponentCount) contaminating components instead of 1." }
if ($dirtyDiff.contaminatingComponents[0].offBandPixels -ne 25) { throw "The far blob reported $($dirtyDiff.contaminatingComponents[0].offBandPixels) off-band pixels instead of 25." }

$controls = @(
    [pscustomobject]@{ name = 'Open library'; controlType = 'Button'; rect = (New-RectInfo 95 95 15 15) },
    [pscustomobject]@{ name = 'Far control'; controlType = 'Text'; rect = (New-RectInfo 180 80 5 5) }
)
$culprits = @(Get-ContaminationCulprits -Components @($dirtyDiff.contaminatingComponents) -Controls $controls)
if ($culprits.Count -ne 1) { throw "Get-ContaminationCulprits returned $($culprits.Count) culprits instead of 1." }
if ($culprits[0].controls.Count -ne 1 -or $culprits[0].controls[0].name -ne 'Open library') { throw 'The far blob was not attributed to the overlapping Open library control.' }

# --- Neutral focus: only container controls qualify. ---
$neutralCases = @(
    @{ Control = [ordered]@{ controlType = 'Group'; name = 'Home content' }; Expected = $true },
    @{ Control = [ordered]@{ controlType = 'Pane'; name = 'Scenery popup' }; Expected = $true },
    @{ Control = [ordered]@{ controlType = 'Button'; name = 'Home' }; Expected = $false },
    @{ Control = [ordered]@{ controlType = 'Text'; name = 'Mistral Bay Canyon' }; Expected = $false },
    @{ Control = [ordered]@{ controlType = 'Group'; name = 'Choose an instance picker' }; Expected = $false }
)
foreach ($case in $neutralCases) {
    if ([bool](Test-NeutralFocus $case.Control) -ne $case.Expected) { throw "Test-NeutralFocus returned the wrong answer for $($case.Control.name)." }
}

# --- Painted-edge profile: static stroke, focus ring and anti-aliasing stay
# separate, and every side uses the same inclusive offset convention. ---
$edgeRect = New-RectInfo 10 10 20 20
$edgeFill = [pscustomobject]@{ r = 75; g = 72; b = 68 }
$edgeBackdrop = [pscustomobject]@{ r = 31; g = 34; b = 25 }
$edgeU = New-Buffer 40 40 31 34 25
$edgeF = New-Buffer 40 40 31 34 25
Fill-Rect $edgeU 10 10 29 29 75 72 68
Fill-Rect $edgeF 10 10 29 29 75 72 68
$plainProfile = Get-PaintedEdgeProfile -BufferU $edgeU -BufferF $edgeF -Rect $edgeRect -Fill $edgeFill -Backdrop $edgeBackdrop
foreach ($side in @('left', 'right', 'top', 'bottom')) {
    if (@($plainProfile.sides[$side].static).Count -ne 0) { throw "The plain pill reported a static edge band on $side." }
    if (@($plainProfile.sides[$side].focus).Count -ne 0) { throw "The plain pill reported a focus band on $side." }
    if ($plainProfile.sides[$side].u['0'] -ne '#4b4844') { throw "The plain pill offset 0 on $side is $($plainProfile.sides[$side].u['0']) instead of the fill." }
    if ($plainProfile.sides[$side].u['1'] -ne '#1f2219') { throw "The plain pill offset +1 on $side is $($plainProfile.sides[$side].u['1']) instead of the backdrop." }
}

# A real 1 px border painted just outside the rect is a static band on every side.
$strokeU = New-Buffer 40 40 31 34 25
$strokeF = New-Buffer 40 40 31 34 25
foreach ($buffer in @($strokeU, $strokeF)) {
    Fill-Rect $buffer 10 10 29 29 75 72 68
    for ($i = 10; $i -le 29; $i++) {
        Set-Pixel $buffer $i 9 200 200 200
        Set-Pixel $buffer $i 30 200 200 200
        Set-Pixel $buffer 9 $i 200 200 200
        Set-Pixel $buffer 30 $i 200 200 200
    }
}
$strokeProfile = Get-PaintedEdgeProfile -BufferU $strokeU -BufferF $strokeF -Rect $edgeRect -Fill $edgeFill -Backdrop $edgeBackdrop
foreach ($side in @('left', 'right', 'top', 'bottom')) {
    $bands = @($strokeProfile.sides[$side].static)
    if ($bands.Count -ne 1 -or $bands[0].offset -ne 1 -or $bands[0].color -ne '#c8c8c8') { throw "The painted 1 px stroke was not reported as one static band at +1 on $side." }
    if (@($strokeProfile.sides[$side].focus).Count -ne 0) { throw "The painted 1 px stroke was reported as focus paint on $side." }
}

# A focus ring two pixels thick appears only in F and is not a static band.
$ringU = New-Buffer 40 40 31 34 25
$ringF = New-Buffer 40 40 31 34 25
Fill-Rect $ringU 10 10 29 29 75 72 68
Fill-Rect $ringF 10 10 29 29 75 72 68
for ($i = 10; $i -le 29; $i++) {
    for ($d = 3; $d -le 4; $d++) {
        Set-Pixel $ringF $i (10 - $d) 144 144 144
        Set-Pixel $ringF $i (29 + $d) 144 144 144
        Set-Pixel $ringF (10 - $d) $i 144 144 144
        Set-Pixel $ringF (29 + $d) $i 144 144 144
    }
}
$ringProfile = Get-PaintedEdgeProfile -BufferU $ringU -BufferF $ringF -Rect $edgeRect -Fill $edgeFill -Backdrop $edgeBackdrop
foreach ($side in @('left', 'right', 'top', 'bottom')) {
    $bands = @($ringProfile.sides[$side].focus)
    if ($bands.Count -ne 2 -or $bands[0].offset -ne 3 -or $bands[1].offset -ne 4) { throw "The 2 px focus ring was not reported at +3..+4 on $side." }
    if ($bands[0].color -ne '#909090') { throw "The focus ring colour on $side is $($bands[0].color) instead of #909090." }
    if (@($ringProfile.sides[$side].static).Count -ne 0) { throw "The focus ring was reported as a static band on $side." }
}

# An anti-aliased ring pixel is still focus paint, but its contrast is lower.
$aaU = New-Buffer 40 40 31 34 25
$aaF = New-Buffer 40 40 31 34 25
Fill-Rect $aaU 10 10 29 29 75 72 68
Fill-Rect $aaF 10 10 29 29 75 72 68
for ($i = 10; $i -le 29; $i++) {
    Set-Pixel $aaF $i 5 87 89 84
    Set-Pixel $aaF $i 34 87 89 84
    Set-Pixel $aaF 5 $i 87 89 84
    Set-Pixel $aaF 34 $i 87 89 84
}
$aaProfile = Get-PaintedEdgeProfile -BufferU $aaU -BufferF $aaF -Rect $edgeRect -Fill $edgeFill -Backdrop $edgeBackdrop
foreach ($side in @('left', 'right', 'top', 'bottom')) {
    $bands = @($aaProfile.sides[$side].focus)
    if ($bands.Count -ne 1 -or $bands[0].offset -ne 5 -or $bands[0].color -ne '#575954') { throw "The anti-aliased ring pixel was not reported at +5 as #575954 on $side (count $($bands.Count), first $($bands[0].offset):$($bands[0].color))." }
    if ($bands[0].contrastFill -ge 3.0) { throw "The anti-aliased ring pixel reported a solid-ring contrast on $side." }
    if (@($aaProfile.sides[$side].static).Count -ne 0) { throw "The anti-aliased ring pixel was reported as a static band on $side." }
}

# A ring on one side only must stay on that side: no shared anchor or shift.
$asymU = New-Buffer 40 40 31 34 25
$asymF = New-Buffer 40 40 31 34 25
Fill-Rect $asymU 10 10 29 29 75 72 68
Fill-Rect $asymF 10 10 29 29 75 72 68
for ($i = 10; $i -le 29; $i++) { Set-Pixel $asymF 31 $i 144 144 144 }
$asymProfile = Get-PaintedEdgeProfile -BufferU $asymU -BufferF $asymF -Rect $edgeRect -Fill $edgeFill -Backdrop $edgeBackdrop
$rightFocus = @($asymProfile.sides.right.focus)
if ($rightFocus.Count -ne 1 -or $rightFocus[0].offset -ne 2) { throw 'The one-sided ring was not reported at +2 on the right.' }
foreach ($side in @('left', 'top', 'bottom')) {
    if (@($asymProfile.sides[$side].focus).Count -ne 0) { throw "The one-sided ring leaked onto $side." }
}

# --- Optional replay of a real hosted artifact: the painted picker must overrule
# the capture-reported origin, and the old unfocused frame must be seen as
# contaminated and attributed to the control that owned its ring. ---
if ($ArtifactDir) {
    $manifestPath = Join-Path $ArtifactDir 'manifest.json'
    Add-Type -AssemblyName System.Drawing
    $artifactManifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    # Older artifacts predate the appearance field; they are the dark first slice.
    $artifactAppearance = 'dark'
    if ($artifactManifest.PSObject.Properties.Name -contains 'appearance' -and $artifactManifest.appearance) { $artifactAppearance = [string]$artifactManifest.appearance }
    $artifactFrame = "home-$artifactAppearance-focus"
    foreach ($requiredFile in @($manifestPath, (Join-Path $ArtifactDir "$artifactFrame-U.png"), (Join-Path $ArtifactDir "$artifactFrame-F.png"))) {
        if (!(Test-Path -LiteralPath $requiredFile)) { throw "Artifact file is missing: $requiredFile" }
    }
    $artifactTarget = @($artifactManifest.targets)[0]
    $bitmapF = [System.Drawing.Bitmap]::FromFile((Join-Path $ArtifactDir "$artifactFrame-F.png"))
    $bitmapU = [System.Drawing.Bitmap]::FromFile((Join-Path $ArtifactDir "$artifactFrame-U.png"))
    try {
        $artifactBufferF = Get-PixelBuffer $bitmapF
        $artifactBufferU = Get-PixelBuffer $bitmapU
    } finally {
        $bitmapF.Dispose()
        $bitmapU.Dispose()
    }
    $artifactCaptureOrigin = $artifactManifest.capture.origin
    $artifactOrigin = $artifactManifest.capture.calibratedOrigin
    $artifactOffset = $artifactManifest.capture.appliedOffset
    $artifactMappings = @(Get-CaptureMappings -FrameRect $artifactManifest.capture.dwmFrameRect -WindowRect $artifactManifest.capture.windowRect -ClientScreenRect $artifactManifest.capture.clientScreenRect -Offset $artifactOffset)
    $artifactCalibration = Resolve-BitmapCalibration -Buffer $artifactBufferF -Rect $artifactTarget.rectUia -Mappings $artifactMappings
    if (!$artifactCalibration.unique) { throw 'The artifact calibration did not resolve uniquely.' }
    if ($artifactCalibration.chosen.originName -ne 'window-rect') { throw "The artifact calibration chose $($artifactCalibration.chosen.originName) instead of the painted window origin." }
    if ($artifactCalibration.chosen.rectBitmap.x -ne [int]$artifactTarget.rectUia.left) { throw "The calibrated x is $($artifactCalibration.chosen.rectBitmap.x) instead of the UIA x $($artifactTarget.rectUia.left)." }
    $artifactDwm = @($artifactCalibration.candidates | Where-Object { $_.originName -eq 'dwm-frame' })[0]
    if ($artifactDwm.alignedCount -ne 2) { throw "The capture origin aligned $($artifactDwm.alignedCount) sides instead of 2." }
    if ((([int]$artifactCaptureOrigin.left - [int]$artifactOrigin.left) -ne 7) -or (([int]$artifactCaptureOrigin.top - [int]$artifactOrigin.top) -ne 0)) {
        throw "The $artifactAppearance artifact does not document the 7 px capture-origin shift (capture $($artifactCaptureOrigin.left),$($artifactCaptureOrigin.top) vs calibrated $($artifactOrigin.left),$($artifactOrigin.top))."
    }
    if (([int]$artifactTarget.rectUia.left - [int]$artifactOrigin.left) -ne [int]$artifactTarget.rectBitmap.x) { throw "The $artifactAppearance artifact target x $($artifactTarget.rectBitmap.x) is not the UIA x $($artifactTarget.rectUia.left) measured from the calibrated origin." }

    $artifactRect = $artifactCalibration.chosen.rectBitmap
    $artifactRectInfo = [pscustomobject]@{ left = $artifactRect.x; top = $artifactRect.y; x = $artifactRect.x; y = $artifactRect.y; width = $artifactRect.width; height = $artifactRect.height; right = $artifactRect.right; bottom = $artifactRect.bottom }
    $artifactDiff = Measure-FocusDiff -BufferU $artifactBufferU -BufferF $artifactBufferF -Rect $artifactRectInfo
    if ($artifactDiff.changedOutsideBand -gt 0 -and $artifactDiff.contaminatingComponentCount -lt 1) { throw 'The artifact shows off-band focus changes but produced no contaminating component to attribute.' }
    if ($artifactDiff.changedOutsideBand -eq 0 -and $artifactDiff.contaminatingComponentCount -ne 0) { throw 'The artifact reports no off-band focus changes but produced contaminating components.' }

    # The artifact stores rects already converted with the calibrated origin;
    # adding that origin back recovers the raw UIA rects, which are then converted
    # with the calibrated origin.
    $artifactControls = New-Object System.Collections.Generic.List[object]
    foreach ($element in @($artifactManifest.scene.tiles.exclusionSet[0].elements)) {
        $stored = $element.rect
        $rawRect = [pscustomobject]@{ left = ([int]$stored.x + [int]$artifactOrigin.left); top = ([int]$stored.y + [int]$artifactOrigin.top); width = [int]$stored.width; height = [int]$stored.height }
        $converted = Convert-UiaRectToBitmap -Rect $rawRect -Origin $artifactCalibration.chosen.origin -Offset $artifactCalibration.chosen.offset
        $artifactControls.Add([pscustomobject]@{ name = $element.name; controlType = $element.controlType; rect = $converted })
    }
    $artifactCulprits = @(Get-ContaminationCulprits -Components @($artifactDiff.contaminatingComponents) -Controls $artifactControls.ToArray())
    if ($artifactDiff.changedOutsideBand -gt 0) {
        $openLibraryCulprit = @($artifactCulprits | Where-Object { @($_.controls | Where-Object { $_.name -eq 'Open library' }).Count -gt 0 })
        if ($openLibraryCulprit.Count -lt 1) { throw 'No contaminating component was attributed to the Open library control.' }
    }
    Write-Output ("REPLAY calibrated origin {0},{1} vs capture origin {2},{3}: calibrated x {4} (was {5}), off-band {6}, attributions {7}" -f $artifactOrigin.left, $artifactOrigin.top, $artifactCaptureOrigin.left, $artifactCaptureOrigin.top, $artifactRect.x, $artifactTarget.rectBitmap.x, $artifactDiff.changedOutsideBand, $artifactCulprits.Count)
}

# --- Static wiring: calibration decides the measured rect, and contamination stops. ---
$text = Get-Content -LiteralPath $source -Raw
foreach ($required in @(
    '$targetRect = Convert-UiaRectToBitmap -Rect $focusedRect -Origin $calibratedOrigin -Offset $calibratedOffset',
    '-Origin $calibratedOrigin -Offset $calibratedOffset -PosterPath',
    'if (-not $calibration.unique) {',
    'if ($diff.changedOutsideBand -gt 0) {',
    '-IsTarget { param($focused) Test-NeutralFocus $focused }'
)) {
    if ($text.IndexOf($required, [StringComparison]::Ordinal) -lt 0) { throw "The capture flow no longer contains: $required" }
}
if ($text.IndexOf('$targetRect = Convert-UiaRectToBitmap -Rect $focusedRect -Origin $frameF.origin', [StringComparison]::Ordinal) -ge 0) {
    throw 'The measured rect is still converted from the capture-reported origin instead of the calibrated one.'
}

'PASS Picker calibration uniquely chooses the painted-control origin, rejects ties and off-band contamination, and parks focus on a neutral control.'
