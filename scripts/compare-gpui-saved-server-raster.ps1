# SPDX-License-Identifier: MPL-2.0
# Read-only repository diagnostic. No screenshots or fixture contents are retained.
#requires -Version 7.3
param([Parameter(Mandatory)][string]$Executable)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
    throw 'This diagnostic needs a dedicated hosted Windows session.'
}

function As-Json($Value) { ConvertTo-Json -InputObject $Value -Depth 10 -Compress }

function Read-RasterArm([int]$Width, [string]$Arm) {
    $arguments = @('-Executable', $Executable, '-GeometryWidth', $Width, '-ExpectedDpi', 96, '-RowCount', 1000,
        '-WarmArm', $Arm, '-QualifyWarmRaster')
    $raw = pwsh -NoProfile -File (Join-Path $PSScriptRoot 'check-gpui-saved-server-timing.ps1') @arguments
    if ($LASTEXITCODE -ne 0 -or !$raw) { throw "The $Arm $Width qualification did not finish." }
    $receipt = ($raw -join [Environment]::NewLine) | ConvertFrom-Json
    if ($receipt.probe -cne 'warm-svg' -or $receipt.arm -cne $Arm -or $receipt.timed -or
        $receipt.exe_sha256 -cne $exeHash -or $receipt.rows -ne 1000 -or $receipt.dpi -ne 96 -or
        $receipt.requested_width -ne $Width -or $receipt.uia_descendants -lt 1000 -or
        @($receipt.ordered_rows).Count -ne 1000 -or @($receipt.reveals).Count -ne 3 -or
        @($receipt.frames).Count -lt 4 -or !$receipt.frames[0].first -or $receipt.frames[0].bodies -ne 1000) {
        throw "Invalid same-binary $Arm qualification at width $Width."
    }
    foreach ($frame in $receipt.frames) {
        if ($frame.client[0] -ne $Width -or $frame.viewport[0] -ne $Width -or $frame.viewport[1] -le 0 -or
            $frame.arm -cne $Arm -or $frame.rows -ne 1000 -or @($frame.shell_edges).Count -ne 1000 -or
            $frame.failed -or $frame.overlap -or ($frame.predicted -and !$frame.pixel_edges_match) -or
            ($Arm -ceq 'eager' -and $frame.bodies -ne 1000)) {
            throw "Invalid observed shell geometry for the $Arm arm at width $Width."
        }
    }
    $witness = $receipt.qualification
    $states = @('head-resting', 'head-hovered', 'head-keyboard-focus', 'tail-after-scroll', 'tail-keyboard-focus')
    if ($witness.theme -cne 'dark' -or $witness.input -cne 'foreground-win32' -or
        @($witness.native_client_px).Count -ne 2 -or $witness.native_client_px[0] -ne $Width -or
        $witness.native_client_px[1] -le 0 -or
        !$witness.head_tab -or !$witness.tail_tab -or !$witness.activation) {
        throw "Missing native keyboard receipts for the $Arm arm at width $Width."
    }
    if (!$witness.raster_error -and
        (($witness.crops | ForEach-Object { $_.state }) -join ',') -cne ($states -join ',')) {
        throw "Missing raster states for the $Arm arm at width $Width."
    }
    foreach ($crop in $witness.crops) {
        if ($crop.rgba_fnv64 -cnotmatch '^[0-9a-f]{16}$' -or @($crop.crop_px).Count -ne 4 -or
            $crop.crop_px[0] -lt 0 -or $crop.crop_px[1] -lt 0 -or
            $crop.crop_px[2] -lt 16 -or $crop.crop_px[3] -lt 16 -or $crop.crop_px[2] -gt $Width -or
            (!$witness.raster_error -and (@($crop.clip_px).Count -ne 4 -or $crop.scroll_offset_y -gt 0))) {
            throw "Invalid synthetic row crop for the $Arm arm at width $Width."
        }
    }
    $receipt
}

$exeHash = (Get-FileHash -LiteralPath $Executable).Hash
$unqualified = [Collections.Generic.List[string]]::new()
foreach ($width in 480, 330) {
    $arms = @{}
    $order = if ($width -eq 480) { 'eager', 'leaf' } else { 'leaf', 'eager' }
    foreach ($arm in $order) {
        $receipt = Read-RasterArm $width $arm
        $arms[$arm] = $receipt
        Write-Output (As-Json ([ordered]@{
            width = $width; arm = $arm; dpi = $receipt.dpi; exe_sha256 = $exeHash
            requested_rows = $receipt.rows; qualification = $receipt.qualification
        }))
    }
    $eager = $arms.eager
    $leaf = $arms.leaf
    if ((As-Json $eager.ordered_rows) -cne (As-Json $leaf.ordered_rows) -or
        $eager.uia_descendants -ne $leaf.uia_descendants -or
        (As-Json $eager.reveals) -cne (As-Json $leaf.reveals)) {
        throw "Warm preflight semantics differed at width $width."
    }
    $matched = [Collections.Generic.HashSet[double]]::new()
    foreach ($frame in $leaf.frames | Where-Object { $_.predicted -and $_.bodies -le 500 }) {
        $partners = @($eager.frames | Where-Object {
            $_.predicted -and $_.offset_y -eq $frame.offset_y -and
            (As-Json $_.client) -ceq (As-Json $frame.client) -and
            (As-Json $_.viewport) -ceq (As-Json $frame.viewport) -and
            (As-Json $_.clip_origin) -ceq (As-Json $frame.clip_origin)
        })
        foreach ($partner in $partners) {
            if ((As-Json $partner.shell_edges) -cne (As-Json $frame.shell_edges)) {
                throw "Warm preflight shell edges differed at width $width and offset $($frame.offset_y)."
            }
            [void]$matched.Add([double]$frame.offset_y)
        }
    }
    if ($matched.Count -lt 2) { throw "Missing two distinct matched reduced scroll positions at width $width." }
    if ($eager.qualification.raster_error -or $leaf.qualification.raster_error) {
        $unqualified.Add("$width px (eager: $($eager.qualification.raster_error); leaf: $($leaf.qualification.raster_error))")
        Write-Output "Keyboard and shell geometry passed at $width px. Raster evidence remains unqualified."
        continue
    }
    if ((As-Json $eager.qualification) -cne (As-Json $leaf.qualification)) {
        throw "Settled popup crop or keyboard receipts differed at width $width."
    }
    Write-Output "PASS $width logical px at 96 DPI. Same-binary eager/leaf matched dark row crops with hover and keyboard focus, native Tab and Enter selection, and $($matched.Count) reduced preflight offsets."
}
Write-Output 'Scope: settled window-owned pixels and native Windows input. The captured pixels are not tied to an individual transient reduced GPUI frame. The last-row Tab is anchored after a UIA scroll and focus setup. Selection updates local fixture metadata; gameplay and network use are outside the witness.'
if ($unqualified.Count) { throw ('Raster equivalence remains unqualified at ' + ($unqualified -join ', ')) }
