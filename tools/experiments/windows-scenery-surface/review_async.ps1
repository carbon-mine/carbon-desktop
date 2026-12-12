# SPDX-License-Identifier: MPL-2.0
# Rebuild the qualified temporary scene and open the isolated native viewer.
#requires -Version 7.4
param(
    [Parameter(Mandatory)][string]$StudyExe,
    [Parameter(Mandatory)][string]$SourceClip
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$exe = (Get-Item -LiteralPath $StudyExe).FullName
$source = (Get-Item -LiteralPath $SourceClip).FullName
if ((Get-FileHash -LiteralPath $source).Hash -ne '17a0e7f670163736f8c6ea53820a53dbdfc12dd6a95f46821765fee9a227ca6e') {
    throw 'Select the original optional Tuscany Villas MP4 recorded in the research report.'
}
$base = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\','/')
$token = 'carbon-scenery-review-' + [Guid]::NewGuid().ToString('N')
$dir = New-Item -ItemType Directory -Path (Join-Path $base $token)
$clip = Join-Path $dir.FullName 'candidate.mp4'
try {
    Write-Host 'Preparing the 24-second Tuscany scene. The native window opens after encoding.'
    ffmpeg -nostdin -v error -threads 2 -i $source -map 0:v:0 -an -c:v libx264 -threads 3 -preset fast -crf 18 -maxrate 65M -bufsize 65M -g 120 -sc_threshold 0 -pix_fmt yuv420p -n $clip
    if ((Get-FileHash -LiteralPath $clip).Hash -ne '7c5af56ce83f6eef463ceddcf22ccae066eb27ea5cc7fd8a0ab66bfa04b618b1') {
        throw 'This encoder produced different scene bytes. Use the FFmpeg build specified in the report for the measured candidate.'
    }
    Write-Host 'Watch the wrap at 24 seconds. Space pauses and resumes. Minimize and restore to check continuity.'
    & $exe $clip async 60 loop
} finally {
    $current = Get-Item -LiteralPath $dir.FullName
    if ($current.Parent.FullName -ne $base -or $current.Name -ne $token -or ($current.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Temporary review directory identity changed.'
    }
    if (Test-Path -LiteralPath $clip -PathType Leaf) { Remove-Item -LiteralPath $clip }
    Remove-Item -LiteralPath $current.FullName
}
