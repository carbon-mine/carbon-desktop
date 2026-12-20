# SPDX-License-Identifier: MPL-2.0
# Evidence branch only. Dot-sourced by the existing Windows UIA harness.

function Get-SupportFixtureState([string]$Root) {
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($Root)
    $entries = while ($pending.Count) {
        foreach ($item in Get-ChildItem -LiteralPath ($pending.Pop()) -Force) {
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw 'Unexpected linked entry in the support fixture.'
            }
            $relative = [IO.Path]::GetRelativePath($Root, $item.FullName)
            if ($item.PSIsContainer) {
                $pending.Push($item.FullName)
                "directory $relative"
            } else {
                "file $relative $($item.Length) $((Get-FileHash -LiteralPath $item.FullName).Hash)"
            }
        }
    }
    ($entries | Sort-Object -CaseSensitive) -join [Environment]::NewLine
}

function Get-SupportFixtureStart($Exe, $Private, $Fixture) {
    $start = [Diagnostics.ProcessStartInfo]::new($Exe)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = Join-Path $Private 'cwd'
    $start.Environment.Clear()
    foreach ($name in 'SystemRoot', 'WINDIR', 'GITHUB_ACTIONS', 'GITHUB_REPOSITORY', 'GITHUB_REF',
        'GITHUB_EVENT_NAME', 'HOST_ENVIRONMENT', 'RUNNER_TEMP') {
        $start.Environment[$name] = [Environment]::GetEnvironmentVariable($name)
    }
    $start.Environment['PATH'] = Join-Path $env:SystemRoot 'System32'
    $start.Environment['GPUI_DISABLE_DIRECT_COMPOSITION'] = '1'
    foreach ($name in 'TEMP', 'TMP', 'TMPDIR') { $start.Environment[$name] = Join-Path $Private 'temp' }
    $start.Environment['USERPROFILE'] = Join-Path $Private 'profile'
    $start.Environment['HOME'] = Join-Path $Private 'profile'
    $start.Environment['LOCALAPPDATA'] = Join-Path $Private 'profile/local'
    $start.Environment['APPDATA'] = Join-Path $Private 'profile/roaming'
    foreach ($arg in '--fixture-root', $Fixture) { $start.ArgumentList.Add($arg) }
    $start
}

function Assert-SupportPopup($Opened, $Process) {
    if ($Process.HasExited -or ![GpuiTestWindows]::IsWindow($Opened.Hwnd) -or
        ![GpuiTestWindows]::IsWindowVisible($Opened.Hwnd) -or ![GpuiTestWindows]::IsWindowEnabled($Opened.Hwnd) -or
        ![GpuiTestWindows]::HasProcess($Opened.Hwnd, $Process.Id) -or
        ![GpuiTestWindows]::IsWindow($Opened.MainHwnd) -or
        ![GpuiTestWindows]::HasProcess($Opened.MainHwnd, $Process.Id) -or
        [GpuiTestWindows]::IsWindowEnabled($Opened.MainHwnd) -or
        [GpuiTestWindows]::Owner($Opened.Hwnd) -ne $Opened.MainHwnd -or
        [GpuiTestWindows]::GetDpiForWindow($Opened.Hwnd) -ne 96 -or
        [GpuiTestWindows]::Title($Opened.Hwnd) -cne 'Support bundle preview') {
        throw 'The expected owned support preview at 96 DPI is unavailable.'
    }
}

function Wait-SupportPreviewSize($Opened, $Process, [int]$Height) {
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    do {
        Assert-SupportPopup $Opened $Process
        $size = [GpuiTestWindows]::ClientSize($Opened.Hwnd)
        if ($size -and $size[0] -eq 480 -and $size[1] -eq $Height) { return $size }
        Start-Sleep -Milliseconds 120
    } while ($deadline.ElapsedMilliseconds -lt 2000)
    $observed = if ($size) { $size -join 'x' } else { 'unavailable' }
    throw "Expected a 480x$Height support preview client at 96 DPI. Last observed client size: $observed."
}

function Get-SupportScrollPixels($Opened, $Bounds) {
    try { Get-RegionHash $Opened.Hwnd $Bounds }
    catch [System.InvalidOperationException] {
        if ($_.Exception.Message -notlike '*single color*') { throw }
    }
}

function Wait-SupportPixelReceipt([scriptblock]$ReadPixel, [scriptblock]$Accept, [string]$Failure) {
    $previous = @{ Hash = $null }
    $result = Wait-Value {
        $hash = & $ReadPixel
        $settled = $null -ne $hash -and $previous.Hash -eq $hash -and (& $Accept $hash)
        $previous.Hash = $hash
        if ($settled) { [pscustomobject]@{ Hash = $hash } }
    } $Failure
    $result.Hash
}

function Assert-SupportInitialFocus($Opened, $Process, $Document) {
    Assert-SupportPopup $Opened $Process
    if (![GpuiTestWindows]::SupportPopupHasNativeFocus($Opened.Hwnd, $Process.Id, $Opened.MainHwnd)) {
        throw 'The owned preview HWND did not have foreground, active and native keyboard focus.'
    }
    if ($Document.Current.HasKeyboardFocus) { throw 'The document received focus before Tab.' }
    foreach ($item in $Opened.Element.FindAll($scope::Descendants, $everything)) {
        if ($item.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and
            $item.Current.HasKeyboardFocus) { throw 'A preview button received focus before Tab.' }
    }
}

function Get-SupportPagingGeometry($Opened, $Document) {
    $client = [GpuiTestWindows]::SupportClientGeometry($Opened.Hwnd)
    $bounds = $Document.Current.BoundingRectangle
    if (!$client -or $client[2] -le 0 -or $client[3] -le 0 -or $bounds.IsEmpty -or
        $bounds.Width -le 0 -or $bounds.Height -le 0) { throw 'Missing paging geometry.' }
    [pscustomobject]@{ Client = ($client -join ','); Bounds = $bounds }
}

function Assert-SupportPagingState($Opened, $Process, $Document, $Geometry) {
    Assert-SupportInitialFocus $Opened $Process $Document
    $observed = Get-SupportPagingGeometry $Opened $Document
    if ($observed.Client -cne $Geometry.Client -or !$observed.Bounds.Equals($Geometry.Bounds)) {
        throw 'Client or document geometry changed during the paging witness.'
    }
}

function Invoke-SupportPreviewEvidence($Executable, $EvidenceDirectory) {
    if ($env:GITHUB_ACTIONS -cne 'true' -or $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or
        $env:GITHUB_REPOSITORY -cne 'carbon-mine/carbon-desktop' -or
        $env:GITHUB_REF -cne 'refs/heads/codex/cdesk52-hosted-preview-focus-evidence' -or
        $env:HOST_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows' -or
        $env:RUNNER_ARCH -cne 'X64') { throw 'Run only on the manual Windows x64 evidence branch.' }
    if (Test-Path Env:CARBON_SUPPORT_PREVIEW_FIXTURE) { throw 'Unexpected inherited fixture seed.' }
    $exe = (Resolve-Path -LiteralPath $Executable).Path
    $runner = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
    $evidence = [IO.Path]::GetFullPath($EvidenceDirectory)
    if ((Split-Path -Parent $evidence) -cne $runner -or (Test-Path -LiteralPath $evidence)) {
        throw 'Expected an unused evidence directory directly under runner scratch.'
    }
    New-Item -ItemType Directory -Path $evidence > $null

    # Import only the capture implementation, never the screenshot workflow.
    if (!('System.Drawing.Bitmap' -as [type])) { Add-Type -AssemblyName System.Drawing.Common }
    $tokens = $errors = $null
    $capture = [System.Management.Automation.Language.Parser]::ParseFile(
        (Join-Path $PSScriptRoot 'capture-readme-screenshots.ps1'), [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw $errors[0] }
    $native = $capture.Find({ param($node)
        $node -is [System.Management.Automation.Language.StringConstantExpressionAst] -and
        $node.Value.Contains('public static class CarbonCaptureNative')
    }, $true)
    Add-Type -TypeDefinition $native.Value
    foreach ($name in 'Save-Capture', 'Get-BitmapStats', 'Assert-CaptureValid') {
        $helper = $capture.Find({ param($node)
            $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq $name
        }, $true)
        . ([scriptblock]::Create($helper.Extent.Text))
    }

    $light = @{}
    foreach ($theme in 'light', 'dark') {
        foreach ($mode in 'empty', 'populated') {
            $private = Join-Path $runner ('carbon-support-' + [Guid]::NewGuid().ToString('N'))
            foreach ($directory in 'temp', 'cwd', 'profile/local', 'profile/roaming') {
                [IO.Directory]::CreateDirectory((Join-Path $private $directory)) > $null
            }
            $fixture = Join-Path $private 'fixture'
            $seedStart = Get-SupportFixtureStart $exe $private $fixture
            foreach ($arg in '--seed-fixtures', 'default', '--seed-only') { $seedStart.ArgumentList.Add($arg) }
            $seed = [Diagnostics.Process]::Start($seedStart)
            try {
                if (!$seed.WaitForExit(30000) -or $seed.ExitCode -ne 0) { throw 'Disposable support fixture seed failed.' }
            } finally {
                if (!$seed.HasExited) { $seed.Kill(); [void]$seed.WaitForExit(5000) }
                $seed.Dispose()
            }
            [IO.File]::WriteAllText((Join-Path $fixture 'shell-appearance.json'), ('"{0}"' -f $theme))
            [IO.Directory]::CreateDirectory((Join-Path $fixture 'personal')) > $null
            [IO.File]::WriteAllText((Join-Path $fixture 'personal/library-mode.json'), '{"version":1,"mode":"instances"}')
            $ready = Join-Path $evidence "$theme-$mode.ready"
            $start = Get-SupportFixtureStart $exe $private $fixture
            if ($mode -eq 'populated') { $start.Environment['CARBON_SUPPORT_PREVIEW_FIXTURE'] = 'populated' }
            foreach ($arg in '--ready-file', $ready) { $start.ArgumentList.Add($arg) }
            $process = [Diagnostics.Process]::Start($start)
            try {
                Wait-Value { (Test-Path -LiteralPath $ready) -and ((Get-Content -Raw -LiteralPath $ready) -match '^CARBON_LIBRARY_READY [0-9]+\s*$') } 'Missing launcher readiness.' > $null
                $main = Wait-Value { Window-ForPrefix $process 'Carbon Desktop' } 'Missing disposable launcher.'
                Select-Surface $main 'Library'
                Select-Control (Wait-Value { Find-ControlPrefix $main 'Vanilla survival,' 'ListItem' } 'Missing disposable vanilla instance.')
                Select-DetailTab $main 'Overview'
                Invoke-Control (Wait-Invokable $main 'Setup diagnostics')
                $opener = Wait-Invokable $main 'Preview support bundle'
                $before = Get-SupportFixtureState $private
                $opener = Open-Popup { $opener } 'Missing Preview support bundle.'
                $opened = Get-OwnedPopup $process $main 'Support bundle preview' 'SupportPreview' $opener
                Assert-SupportPopup $opened $process
                Wait-Value { Named-Control $opened.Element 'Nothing has been saved or sent.' } 'Missing local-only scope label.' > $null

                $document = $null
                if ($mode -eq 'empty') {
                    Wait-Value { Named-Control $opened.Element 'No diagnostics have been recorded in this session.' } 'Missing exact empty state.' > $null
                    if (Named-Control $opened.Element 'Redacted support manifest and event log') { throw 'Empty preview exposed a document.' }
                } else {
                    $document = Wait-Value { Named-Control $opened.Element 'Redacted support manifest and event log' } 'Missing read-only document.'
                    $content = @(foreach ($item in $document.FindAll($scope::Descendants, $everything)) {
                        if ($item.Current.Name.StartsWith('----- manifest.json -----', [StringComparison]::Ordinal)) { $item.Current.Name }
                    })
                    if ($content.Count -ne 1 -or ([regex]::Matches($content[0], '"code":"jvm_ready"')).Count -ne 24 -or
                        $content[0] -cnotmatch '----- events\.jsonl -----' -or $content[0] -cmatch 'redaction\.md -----|file was written|written bundle') {
                        throw 'Unexpected synthetic event count or read-only preview content.'
                    }
                    $expected = @(0..23 | ForEach-Object { 1700000000000L + $_ })
                    $timestamps = @([regex]::Matches($content[0], '"ts_ms":(\d+)') | ForEach-Object { [long]$_.Groups[1].Value })
                    if (($timestamps -join ',') -cne ($expected -join ',')) { throw 'Unexpected synthetic event order.' }
                }
                $buttons = @(foreach ($item in $opened.Element.FindAll($scope::Descendants, $everything)) {
                    if ($item.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button) { $item.Current.Name }
                })
                if ($buttons -cnotcontains 'Close' -or @($buttons | Where-Object { $_ -cne 'Close' }).Count) {
                    throw 'Unexpected preview actions.'
                }

                if ($document) {
                    # The popup already exposes its Ready document, but no popup control has
                    # received Tab, SetFocus or a click. Sample and page at that original size.
                    $geometry = Get-SupportPagingGeometry $opened $document
                    $readPagingPixels = {
                        Assert-SupportPagingState $opened $process $document $geometry
                        $hash = Get-SupportScrollPixels $opened $geometry.Bounds
                        Assert-SupportPagingState $opened $process $document $geometry
                        $hash
                    }
                    $top = Wait-SupportPixelReceipt $readPagingPixels { $true } 'The initial preview did not paint a stable surface.'
                    Assert-SupportPagingState $opened $process $document $geometry
                    if (![GpuiTestWindows]::PostSupportPaging($opened.Hwnd, $process.Id, $opened.MainHwnd, 0x22)) {
                        throw 'Could not post PageDown to the focused owned preview.'
                    }
                    Wait-SupportPixelReceipt $readPagingPixels { param($hash) $hash -ne $top } 'PageDown did not settle on distinct pixels.' > $null
                    Assert-SupportPagingState $opened $process $document $geometry
                    if (![GpuiTestWindows]::PostSupportPaging($opened.Hwnd, $process.Id, $opened.MainHwnd, 0x21)) {
                        throw 'Could not post PageUp to the focused owned preview.'
                    }
                    Wait-SupportPixelReceipt $readPagingPixels { param($hash) $hash -eq $top } 'PageUp did not settle on the original pixels.' > $null
                    Write-Host 'Directed Windows key messages. Native GUI-thread active/focus HWND matched the foreground popup and UIA document/buttons had no keyboard focus.'
                    Write-Output "PASS $theme PageDown/PageUp before Tab or popup SetFocus."
                }

                foreach ($height in 520, 330) {
                    Assert-SupportPopup $opened $process
                    if (![GpuiTestWindows]::ResizeSupportPreview($opened.Hwnd, $process.Id, $opened.MainHwnd, $height)) {
                        throw 'Could not request the owned preview size.'
                    }
                    $actual = Wait-SupportPreviewSize $opened $process $height
                    $outer = [GpuiTestWindows]::WindowSize($opened.Hwnd)
                    Write-Host "$theme $mode requested=480x$height client=$($actual -join 'x') outer=$($outer -join 'x') dpi=96"
                    if ($document) {
                        $document.SetFocus()
                        Wait-Value { $document.Current.HasKeyboardFocus } 'Preview document did not receive keyboard focus.' > $null
                    }
                    Assert-SupportPopup $opened $process
                    Start-Sleep -Milliseconds 200
                    $shot = Join-Path $evidence "$theme-$mode-$height.png"
                    Save-Capture $opened.Hwnd $shot
                    $stats = Assert-CaptureValid $shot "$theme $mode $height"
                    $captureKey = "$mode-$height"
                    if ($theme -eq 'light') { $light[$captureKey] = $stats.luminanceMean }
                    elseif ($light[$captureKey] -le $stats.luminanceMean) { throw 'Expected a brighter light capture at the paired size.' }
                    Write-Host "Private capture SHA-256 $((Get-FileHash -LiteralPath $shot).Hash), mean luminance $($stats.luminanceMean)"
                }
                if ($document) {
                    $bounds = $document.Current.BoundingRectangle
                    $top = Wait-SupportPixelReceipt { Get-SupportScrollPixels $opened $bounds } { $true } 'The focused preview did not paint a stable surface.'
                    Assert-SupportPopup $opened $process
                    if (!$document.Current.HasKeyboardFocus) { throw 'Document focus changed before End.' }
                    [GpuiTestWindows]::PressInWindow($opened.Hwnd, 0x23)
                    if ($null -eq (Wait-RegionChange $opened.Hwnd $bounds $top -TimeoutMilliseconds 4000) -or
                        !$document.Current.HasKeyboardFocus) { throw 'End failed to scroll with focus retained.' }
                    Assert-SupportPopup $opened $process
                    [GpuiTestWindows]::PressInWindow($opened.Hwnd, 0x24)
                    Wait-Value { (Get-SupportScrollPixels $opened $bounds) -eq $top -and $document.Current.HasKeyboardFocus } 'Home did not restore the focused document surface.' > $null
                    Write-Host "Keyboard End moved and Home restored the focused $theme document."
                }
                Assert-SupportPopup $opened $process
                Step-PopupRoute $opened @('Close') 'escape'
                if (!(Wait-PopupGone $opened)) { throw 'One Escape did not close the owned support preview.' }
                Test-PopupReleased $process $main $opened 'SupportPreview' 'escape' > $null
                if ((Get-SupportFixtureState $private) -cne $before) {
                    throw 'The read-only preview changed persistent disposable data.'
                }
                Write-Output "PASS $theme ${mode}: owned preview, Escape and restored focus, unchanged fixture."
            } finally {
                if (!$process.HasExited) {
                    $process.Kill()
                    if (!$process.WaitForExit(5000)) { throw 'The disposable launcher did not exit.' }
                }
                $process.Dispose()
            }
        }
    }
}
