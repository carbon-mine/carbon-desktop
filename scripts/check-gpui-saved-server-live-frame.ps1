# SPDX-License-Identifier: MPL-2.0
# Evidence branch only. Never logs a native handle, raw frame or fixture name.

function Initialize-WarmFrameReader {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.IO;
using System.Text;
using System.Threading.Tasks;

namespace ServerTiming {
    public sealed class WarmFrameReader {
        public readonly ConcurrentQueue<string> Lines = new ConcurrentQueue<string>();
        public readonly Task Completion;

        public WarmFrameReader(StreamReader reader) { Completion = Drain(reader); }

        private async Task Drain(StreamReader reader) {
            const string prefix = "CARBON_SAVED_SERVER_WARM_SCROLL ";
            var chars = new char[4096];
            var partial = new StringBuilder();
            int seen = 0, frames = 0, count;
            while ((count = await reader.ReadAsync(chars, 0, chars.Length).ConfigureAwait(false)) != 0) {
                for (int i = 0; i < count; i++) {
                    if (chars[i] == '\n') {
                        string line = partial.ToString().TrimEnd('\r');
                        partial.Clear();
                        if (++seen > 256) throw new InvalidDataException("warm-stream-line-limit");
                        if (line.StartsWith(prefix, StringComparison.Ordinal)) {
                            if (++frames > 48) throw new InvalidDataException("warm-stream-frame-limit");
                            Lines.Enqueue(line.Substring(prefix.Length));
                        }
                    } else {
                        if (partial.Length >= 65536) throw new InvalidDataException("warm-stream-record-limit");
                        partial.Append(chars[i]);
                    }
                }
            }
            if (partial.Length != 0) throw new InvalidDataException("warm-stream-truncated");
        }
    }
}
'@
}

function Read-WarmLiveFrame([string]$Record, [string]$Window, [string]$Arm, [int[]]$Client) {
    if (!$Record.Length -or $Record.Length -gt 65536) { Stop-WarmRaster 'live-frame-record-limit' }
    try { $frame = ConvertFrom-Json -InputObject $Record -AsHashtable -Depth 5 }
    catch { Stop-WarmRaster 'live-frame-invalid-json' }
    if ($frame -isnot [System.Collections.IDictionary] -or $frame['raster_window'] -isnot [string]) {
        Stop-WarmRaster 'live-frame-invalid-record'
    }
    if ($frame['raster_window'] -cne $Window) { return }
    $edgeSets = $frame['shell_edges']
    $origin = $frame['clip_origin']
    $span = $frame['viewport']
    if ($frame['arm'] -cne $Arm -or $frame['rows'] -ne 1000 -or @($edgeSets).Count -ne 1000 -or
        @($origin).Count -ne 2 -or @($span).Count -ne 2 -or ($frame['client'] -join ',') -cne ($Client -join ',') -or
        $frame['failed'] -isnot [bool] -or $frame['failed'] -or $frame['overlap'] -isnot [bool] -or $frame['overlap'] -or
        $frame['predicted'] -isnot [bool] -or $frame['pixel_edges_match'] -isnot [bool] -or
        ($frame['predicted'] -and !$frame['pixel_edges_match'])) { Stop-WarmRaster 'live-frame-invalid-envelope' }
    foreach ($number in @($origin) + @($span)) {
        if (($number -isnot [int] -and $number -isnot [long] -and $number -isnot [double]) -or
            ![double]::IsFinite($number) -or [math]::Abs($number) -gt 4096) { Stop-WarmRaster 'live-frame-invalid-clip' }
    }
    $clip = @($origin[0], $origin[1], ($origin[0] + $span[0]), ($origin[1] + $span[1]))
    if ($clip[0] -lt 0 -or $clip[1] -lt 0 -or $span[0] -le 0 -or $span[1] -le 0 -or
        $clip[2] -gt $Client[0] -or $clip[3] -gt $Client[1]) { Stop-WarmRaster 'live-frame-invalid-clip' }
    foreach ($edges in $edgeSets) {
        if (@($edges).Count -ne 4 -or $edges[2] -le $edges[0] -or $edges[3] -le $edges[1]) {
            Stop-WarmRaster 'live-frame-invalid-shell'
        }
        foreach ($edge in $edges) {
            if (($edge -isnot [int] -and $edge -isnot [long]) -or [math]::Abs([double]$edge) -gt 1000000) {
                Stop-WarmRaster 'live-frame-invalid-shell'
            }
        }
    }
    @{ edges = $edgeSets; clip = $clip }
}

function Test-WarmLiveDisjoint($Frame, [int]$Index) {
    $edges = $Frame.edges[$Index]
    $clip = $Frame.clip
    # Require a full pixel beyond the clip because shell edges are integers.
    $edges[2] -le $clip[0] - 1 -or $edges[0] -ge $clip[2] + 1 -or
        $edges[3] -le $clip[1] - 1 -or $edges[1] -ge $clip[3] + 1
}

function Assert-WarmLiveStreamActive($Reader) {
    if ($Reader.Completion.IsCompleted -or $searchProcess.HasExited) {
        Stop-WarmRaster 'live-frame-stream-stopped'
    }
}

function Find-WarmLiveFrame($Reader, $Popup, $Crop, [int]$Index, [int]$DisjointIndex) {
    $native = [ServerTiming.Pointer]::ClientBounds($Popup.Hwnd)
    if (($native -join ',') -cne $Crop.native) { Stop-WarmRaster 'live-frame-client-changed' }
    $x, $y, $width, $height = $Crop.relative
    $shell = @($x, $y, ($x + $width), ($y + $height))
    $window = $Popup.Hwnd.ToInt64().ToString()
    $candidate = $null
    $line = $null
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        Assert-WarmRasterWindow $Popup
        Assert-WarmLiveStreamActive $Reader
        while ($Reader.Lines.TryDequeue([ref]$line)) {
            $frame = Read-WarmLiveFrame $line $window $WarmArm @($native[2], $native[3])
            if (!$frame) { continue }
            $clip = $frame.clip
            if (($frame.edges[$Index] -join ',') -cne ($shell -join ',') -or
                $shell[0] -lt $clip[0] -or $shell[1] -lt $clip[1] -or $shell[2] -gt $clip[2] -or $shell[3] -gt $clip[3] -or
                !(Test-WarmLiveDisjoint $frame $DisjointIndex)) {
                if ($candidate) { Stop-WarmRaster 'live-frame-late-conflicting-transition' }
                continue
            }
            if ($candidate) { Stop-WarmRaster 'live-frame-duplicate-transition' }
            $candidate = $frame
        }
        Start-Sleep -Milliseconds 60
    } while ($clock.ElapsedMilliseconds -lt 1200)
    Assert-WarmLiveStreamActive $Reader
    if (!$candidate) { Stop-WarmRaster 'live-frame-missing-transition' }
    $candidate
}

function Measure-WarmEarlierFrameRows($Items, [string[]]$ExpectedNames, [int]$ExpectedPid, $Frame) {
    if ($ExpectedNames.Count -ne 1000) { Stop-WarmRaster 'live-frame-invalid-expected-set' }
    $indices = [Collections.Generic.Dictionary[string,int]]::new([StringComparer]::Ordinal)
    for ($i = 0; $i -lt $ExpectedNames.Count; $i++) {
        if (!$ExpectedNames[$i] -or !$indices.TryAdd($ExpectedNames[$i], $i)) {
            Stop-WarmRaster 'live-frame-invalid-expected-set'
        }
    }
    $seenNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $fixtureCount = 0
    $rows = @(foreach ($item in $Items) {
        $cached = $item.Cached
        if ($cached.ProcessId -ne $ExpectedPid -or $cached.ControlType -ne [System.Windows.Automation.ControlType]::RadioButton) {
            Stop-WarmRaster 'live-frame-row-ownership'
        }
        if (!$cached.Name -or !$seenNames.Add($cached.Name)) { Stop-WarmRaster 'live-frame-duplicate-or-unnamed-row' }
        $index = 0
        $known = $indices.TryGetValue($cached.Name, [ref]$index)
        if ($known) { $fixtureCount++ }
        @{ known = $known; index = $index; offscreen = $cached.IsOffscreen; rect = $cached.BoundingRectangle }
    })
    if ($fixtureCount -ne $ExpectedNames.Count) { Stop-WarmRaster 'live-frame-incomplete-fixture-set' }

    # The frame precedes this cache. It can describe earlier shell positions,
    # but there is no shared revision joining the frame to this snapshot.
    $counts = [ordered]@{ invalid_rows = 0; exact_fixture_server = 0; shell_disjoint = 0; unknown_or_ambiguous = 0; shell_not_proven_disjoint = 0 }
    foreach ($row in $rows) {
        if ($row.offscreen -or (Test-WarmRasterVisibleRect $row.rect)) { continue }
        $counts.invalid_rows++
        if (!$row.known -or $row.index -eq 0) { $counts.unknown_or_ambiguous++; continue }
        $counts.exact_fixture_server++
        if (Test-WarmLiveDisjoint $Frame $row.index) { $counts.shell_disjoint++ }
        else { $counts.shell_not_proven_disjoint++ }
    }
    $counts['all_invalid_rows_disjoint_in_earlier_frame'] = $counts.invalid_rows -gt 0 -and $counts.shell_disjoint -eq $counts.invalid_rows
    $counts['current_snapshot_revision_matched'] = $false
    $counts
}

function Invoke-WarmLiveFrameReceipt($Reader) {
    $popup = $opened
    Assert-WarmRasterOwner $popup
    [void][GpuiTestWindows]::SetForegroundWindow($popup.Hwnd)
    [void](Wait-Value { [GpuiTestWindows]::GetForegroundWindow() -eq $popup.Hwnd } 'Live frame popup did not reach foreground.')
    Assert-WarmRasterWindow $popup
    Initialize-WarmRaster

    # The ordered pipe first has to witness a tail-visible, head-disjoint
    # frame. Older head frames cannot cross that barrier, even if UIA lagged.
    Reveal-WarmRasterRow $popup $all[-1]
    $tail = Named-Control $popup.Element $all[-1]
    $tailCrop = Get-WarmRasterBounds $popup $tail
    [void](Find-WarmLiveFrame $Reader $popup $tailCrop 999 0)
    if (!(Test-WarmRasterGeometry $tailCrop (Get-WarmRasterBounds $popup $tail))) { Stop-WarmRaster 'live-frame-tail-moved' }
    if (!$Reader.Lines.IsEmpty) { Stop-WarmRaster 'live-frame-transition-not-drained' }

    Reveal-WarmRasterRow $popup $all[0]
    $head = Named-Control $popup.Element $all[0]
    $headCrop = Get-WarmRasterBounds $popup $head
    $frame = Find-WarmLiveFrame $Reader $popup $headCrop 0 999
    $element = [System.Windows.Automation.AutomationElement]
    $cache = [System.Windows.Automation.CacheRequest]::new()
    $cache.Add($element::NameProperty)
    $cache.Add($element::ProcessIdProperty)
    $cache.Add($element::ControlTypeProperty)
    $cache.Add($element::IsOffscreenProperty)
    $cache.Add($element::BoundingRectangleProperty)
    $cache.Push()
    try {
        $counts = Measure-WarmEarlierFrameRows ($popup.Element.FindAll($scope::Descendants, $radios)) $all $searchProcess.Id $frame
    } finally { $cache.Pop() }
    Assert-OriginalRows 'live-frame-after-snapshot'
    Assert-WarmRasterWindow $popup
    Assert-WarmLiveStreamActive $Reader
    if (!(Test-WarmRasterGeometry $headCrop (Get-WarmRasterBounds $popup $head)) -or !$Reader.Lines.IsEmpty) {
        Stop-WarmRaster 'live-frame-head-moved-or-late-record'
    }
    $counts
}
