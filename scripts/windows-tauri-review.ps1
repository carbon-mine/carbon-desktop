param([Parameter(Mandatory)][string]$Executable,
    [ValidateSet('Library','Copy','Fresh')][string]$Journey='Library')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type 'using System; using System.Runtime.InteropServices; public static class ReviewButton { [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l); }'
function Wait-ReviewControl($name, $type, [switch]$Absent) {
    $until = [DateTime]::UtcNow.AddSeconds(30)
    $condition = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $name)
    do {
        $match = $root.FindAll([Windows.Automation.TreeScope]::Descendants, $condition) |
            Where-Object { !$type -or $_.Current.ControlType.ProgrammaticName -eq "ControlType.$type" } |
            Select-Object -First 1
        if ($Absent -and !$match) { return }
        if (!$Absent -and $match) { return $match }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $until)
    throw "Unexpected control state for $name (absent=$Absent)"
}
function Invoke-ReviewButton($name) {
    $control = Wait-ReviewControl $name Button
    $control.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
$fixture = if ($Journey -eq 'Library') { '--comparison-review' } else { '--migration-review' }
$app = Start-Process -FilePath (Resolve-Path $Executable) -ArgumentList $fixture -WindowStyle Hidden -PassThru
try {
    $until = [DateTime]::UtcNow.AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 250
        $app.Refresh()
        if ($app.HasExited) { throw 'Review launcher exited during startup' }
    } while (!$app.MainWindowHandle -and [DateTime]::UtcNow -lt $until)
    if (!$app.MainWindowHandle) { throw 'Missing review window' }
    $root = [Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
    if ($Journey -ne 'Library') {
        Invoke-ReviewButton 'Review copy'
        $null = Wait-ReviewControl 'Copy library' Button
        Invoke-ReviewButton 'Back'
        if ($Journey -eq 'Copy') {
            Invoke-ReviewButton 'Review copy'
            Invoke-ReviewButton 'Copy library'
        } else {
            Invoke-ReviewButton ("Start fresh" + [char]0x2026)
            Invoke-ReviewButton 'Create empty library'
        }
        $instances = Wait-ReviewControl 'Instances' Button
        $instances.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Toggle()
        if ($Journey -eq 'Copy') {
            $null = Wait-ReviewControl 'Recovery fixture' Text
        } else {
            $null = Wait-ReviewControl 'No local instances' Text
            Wait-ReviewControl 'Recovery fixture' Text -Absent
        }
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(10000) -or $app.ExitCode -ne 0) { throw 'Unclean exit' }
        Write-Output "Disposable $Journey journey passed."
        return
    }
    $null = Wait-ReviewControl 'All instances' List
    $null = Wait-ReviewControl 'Vanilla survival' Text
    # The accessible maximize button exposes TogglePattern via aria-pressed.
    foreach ($label in @('Maximize window', 'Restore window')) {
        $control = Wait-ReviewControl $label Button
        $control.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Toggle()
    }
    $null = Wait-ReviewControl 'Maximize window' Button
    Invoke-ReviewButton "Review instance 001 Vanilla $([char]183) 1.21.1"
    $null = Wait-ReviewControl 'Review instance 001' Text
    # Exercise the real folder bridge only in this disposable comparison root.
    $manager = Wait-ReviewControl 'Manage folders' Button
    $manager.GetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Invoke-ReviewButton 'New folder'
    $folderName = Wait-ReviewControl 'Folder name' Edit
    $folderName.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue('Disposable folder')
    Invoke-ReviewButton 'Create folder'
    $null = Wait-ReviewControl 'Disposable folder folder, Instances'
    Invoke-ReviewButton 'Close library folders'
    $null = Wait-ReviewControl 'Disposable folder' Button
    Invoke-ReviewButton 'New instance'
    $null = Wait-ReviewControl 'New vanilla instance' Window
    $cancel = Wait-ReviewControl 'Cancel'
    $button = $cancel.Current
    if ($button.ProcessId -ne $app.Id -or $button.ClassName -ne 'Button' -or !$button.NativeWindowHandle) {
        throw 'Expected the native Cancel button in this fixture process'
    }
    # Native dialog buttons can lack InvokePattern. Send BM_CLICK only to the verified control.
    if (![ReviewButton]::PostMessage($button.NativeWindowHandle, 245, 0, 0)) { throw 'Cancel failed' }
    Wait-ReviewControl 'New vanilla instance' Window -Absent
    $null = Wait-ReviewControl 'Review instance 001' Text
    if (!$app.CloseMainWindow() -or !$app.WaitForExit(10000) -or $app.ExitCode -ne 0) { throw 'Unclean exit' }
    Write-Output 'Disposable Tauri library listed, selected, cancelled and closed.'
} finally {
    if (!$app.HasExited) {
        $null = $app.CloseMainWindow()
        if (!$app.WaitForExit(5000)) { $app.Kill() }
    }
    $app.Dispose()
}
