# The manager's event stream, run under Claude Code's Monitor tool: one stdout line per new event, which wakes
# the manager. It also watches the supervisor's heartbeat. Killing it loses nothing (events are in files).
#   pwsh -NoLogo -File tools\lanes\watch.ps1 -Plan tools\y3\plan.psd1 [-All]
# -All: also re-emit open events delivered before (use it on the manager's first arm after a (re)start).
param([Parameter(Mandatory)][string]$Plan, [switch]$All)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
$out = [Console]::Out
function Emit([string]$line) { $out.WriteLine($line); $out.Flush() }

$delivered = @{}
# -All re-emits open events, never an admin result that was delivered (it would re-message a lane).
if (Test-Path $p.Delivered) { foreach ($l in Get-Content $p.Delivered) { $k = $l.Trim(); if (-not $All -or $k -like 'admin:*') { $delivered[$k] = $true } } }
$downAt = [datetime]::MinValue; $adminDownAt = [datetime]::MinValue
Emit "WATCHING $($p.Title): $(@(Get-OpenEvents $p).Count) open event(s)"
while ($true) {
    foreach ($e in (Get-OpenEvents $p)) {
        if ($delivered.ContainsKey($e.id)) { continue }
        $delivered[$e.id] = $true
        Add-Content -Path $p.Delivered -Value $e.id
        $push = if ($e.push) { ' [push]' } else { '' }
        Emit ('EVENT {0} {1} {2} {3}{4}: {5}' -f $e.id, $e.kind, $e.pane, $e.unit, $push, ($e.text -replace '\s+', ' '))
        if ($e.kind -eq 'info') { Add-JsonLine $p.Answers ([ordered]@{ id = $e.id; time = (Get-Date -Format 's'); resolved = 'delivered' }) }
    }
    # The admin lane: each finished job once ("ADMIN <job> ..."), and a runner that is down while jobs wait.
    if ($p.Admin) {
        $ad = Get-AdminDir $p
        foreach ($r in (Get-ChildItem (Join-Path $ad 'results') -Filter '*.json' -File -ErrorAction SilentlyContinue | Sort-Object Name)) {
            $key = "admin:$($r.BaseName)"
            if ($delivered.ContainsKey($key)) { continue }
            $j = try { Get-Content $r.FullName -Raw -Encoding utf8 | ConvertFrom-Json } catch { $null }
            if (-not $j) { continue }                                     # being written: next round
            $delivered[$key] = $true; Add-Content -Path $p.Delivered -Value $key
            $last = if ($j.tail) { (@("$($j.tail)" -split "`n" | Where-Object { $_.Trim() }) | Select-Object -Last 1) } else { '' }
            if ($j.refused) { Emit ('ADMIN {0} event {1} from {2}: REFUSED: {3}' -f $j.job, $(if ($j.event) { $j.event } else { '-' }), $j.from, $j.refused) }
            else { Emit ('ADMIN {0} event {1} from {2}: exit {3}{4} in {5} s, log {6} | {7}' -f $j.job, $(if ($j.event) { $j.event } else { '-' }), $j.from, $j.exit, $(if ($j.timedOut) { ' (timed out)' } else { '' }), $j.seconds, $j.log, ($last -replace '\s+', ' ')) }
        }
        $queued = @(Get-ChildItem (Join-Path $ad 'jobs') -Filter '*.json' -File -ErrorAction SilentlyContinue).Count
        if ($queued -and (Get-AdminAge $p) -gt 60 -and ((Get-Date) - $adminDownAt).TotalMinutes -gt 60) {
            $adminDownAt = Get-Date
            Emit "ADMIN-DOWN: $queued job(s) wait, but the elevated admin runner is not running. Only Julian can start it (UAC at the PC)."
        }
    }
    # Down = its process is gone (and the heartbeat is old), or it is hung (no heartbeat for 10 min). A busy one
    # (a launch waits up to 90 s for /exit) is neither.
    $age = if (Test-Path $p.Heartbeat) { ((Get-Date) - [datetime](Get-Content $p.Heartbeat -Raw).Trim()).TotalSeconds } else { 9999 }
    $alive = $false
    if (Test-Path $p.Pid) { $sp = 0; if ([int]::TryParse((Get-Content $p.Pid -Raw).Trim(), [ref]$sp)) { $alive = [bool](Get-Process -Id $sp -ErrorAction SilentlyContinue) } }
    $why = if (-not $alive -and $age -gt 120) { "process gone, no heartbeat for $([int]$age) s" } elseif ($age -gt 600) { "hung, no heartbeat for $([int]$age) s" } else { '' }
    if ($why -and ((Get-Date) - $downAt).TotalMinutes -gt 10) {
        $downAt = Get-Date
        Emit "SUPERVISOR-DOWN: $why (pane $(Get-PaneName $p 'S!'))"
    }
    Start-Sleep -Seconds 5
}
