# SPDX-License-Identifier: MPL-2.0
#requires -Version 7.4
param([string]$Exe,[string]$Clip,[string]$OutputDir)
$ErrorActionPreference='Stop'
$folder=New-Item -ItemType Directory -Path $OutputDir
$info=[Diagnostics.ProcessStartInfo]::new($Exe)
$info.UseShellExecute=$false
$info.CreateNoWindow=$true
$info.RedirectStandardError=$true
foreach($a in @($Clip,'surface','16')) {$info.ArgumentList.Add($a)}
$proc=[Diagnostics.Process]::Start($info)
$log=$proc.StandardError.ReadToEndAsync()
try {
    Start-Sleep -Seconds 3
    $samples=Get-Counter "\GPU Engine(pid_$($proc.Id)_*)\Utilization Percentage" -SampleInterval 1 -MaxSamples 6 -ErrorAction Continue
    foreach ($row in $samples) {
        foreach ($counter in $row.CounterSamples) {
            $name=$counter.InstanceName
            if ($name -match 'engtype_(?<engine>[^_]+)$' -and $counter.Status -in 0,1) {
                [pscustomobject]@{time=$row.Timestamp.ToString('HH:mm:ss.fff');engine=$matches.engine;percent=$counter.CookedValue;instance=$name}|
                    Export-Csv (Join-Path $folder.FullName engines.csv) -Append
            }
        }
    }
    if (!$proc.WaitForExit(20000)){throw 'Window still open'}
} finally {
    if(!$proc.HasExited){$proc.Kill();$proc.WaitForExit()}
    $log.Result |Set-Content (Join-Path $folder.FullName renderer.log)
}
