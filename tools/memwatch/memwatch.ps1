<#
.SYNOPSIS
  Samples one process's memory once a second into a CSV (X2 S1, decision Y12).

.DESCRIPTION
  Columns: time, seconds since start, private bytes (commit charged to the process), working
  set, handles, threads, the process's GPU dedicated and shared memory, and the system's
  "% Committed Bytes In Use". Stops when the process exits, after -Seconds, or on Ctrl+C.
  Prints the peak of each column at the end. Read-only: it never touches the process.

.EXAMPLE
  powershell.exe -File tools/memwatch/memwatch.ps1 -ProcId 12345 -Out shots/mem.csv
#>
param(
    [Parameter(Mandatory = $true)][int]$ProcId,
    [int]$Seconds = 3600,
    [string]$Out = "memwatch-$ProcId.csv"
)

$ErrorActionPreference = 'Stop'
$mb = 1MB
$gpuPattern = "pid_$($ProcId)_*"
$rows = New-Object System.Collections.Generic.List[object]
$start = Get-Date

function Get-GpuMemory {
    # One instance per adapter and engine: sum them. Missing counters (no GPU, old Windows) read as 0.
    $dedicated = 0.0; $shared = 0.0
    try {
        $samples = (Get-Counter -Counter @(
                "\GPU Process Memory($gpuPattern)\Dedicated Usage",
                "\GPU Process Memory($gpuPattern)\Shared Usage") -ErrorAction Stop).CounterSamples
        foreach ($s in $samples) {
            if ($s.Path -like '*dedicated usage') { $dedicated += $s.CookedValue } else { $shared += $s.CookedValue }
        }
    } catch { }
    return @($dedicated, $shared)
}

"time,seconds,private_mb,working_set_mb,handles,threads,gpu_dedicated_mb,gpu_shared_mb,system_commit_pct" |
    Set-Content -Path $Out -Encoding utf8

while ($true) {
    $p = Get-Process -Id $ProcId -ErrorAction SilentlyContinue
    if (-not $p) { Write-Host "process $ProcId has exited"; break }
    $elapsed = [int]((Get-Date) - $start).TotalSeconds
    if ($elapsed -gt $Seconds) { break }
    $gpu = Get-GpuMemory
    $commit = 0.0
    try { $commit = (Get-Counter '\Memory\% Committed Bytes In Use' -ErrorAction Stop).CounterSamples[0].CookedValue } catch { }
    $row = [pscustomobject]@{
        time             = (Get-Date).ToString('HH:mm:ss')
        seconds          = $elapsed
        private_mb       = [math]::Round($p.PrivateMemorySize64 / $mb, 1)
        working_set_mb   = [math]::Round($p.WorkingSet64 / $mb, 1)
        handles          = $p.HandleCount
        threads          = $p.Threads.Count
        gpu_dedicated_mb = [math]::Round($gpu[0] / $mb, 1)
        gpu_shared_mb    = [math]::Round($gpu[1] / $mb, 1)
        system_commit_pct = [math]::Round($commit, 1)
    }
    $rows.Add($row)
    "$($row.time),$($row.seconds),$($row.private_mb),$($row.working_set_mb),$($row.handles),$($row.threads),$($row.gpu_dedicated_mb),$($row.gpu_shared_mb),$($row.system_commit_pct)" |
        Add-Content -Path $Out -Encoding utf8
    Start-Sleep -Milliseconds 1000
}

if ($rows.Count -gt 0) {
    $peak = foreach ($c in 'private_mb', 'working_set_mb', 'handles', 'threads', 'gpu_dedicated_mb', 'gpu_shared_mb', 'system_commit_pct') {
        [pscustomobject]@{ column = $c; first = $rows[0].$c; peak = ($rows | Measure-Object -Property $c -Maximum).Maximum; last = $rows[-1].$c }
    }
    $peak | Format-Table -AutoSize | Out-String | Write-Host
}
Write-Host "samples: $($rows.Count) -> $Out"
