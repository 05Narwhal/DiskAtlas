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
if (-not $All -and (Test-Path $p.Delivered)) { foreach ($l in Get-Content $p.Delivered) { $delivered[$l.Trim()] = $true } }
$downAt = [datetime]::MinValue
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
    $age = if (Test-Path $p.Heartbeat) { ((Get-Date) - [datetime](Get-Content $p.Heartbeat -Raw).Trim()).TotalSeconds } else { 9999 }
    if ($age -gt 120 -and ((Get-Date) - $downAt).TotalMinutes -gt 10) {
        $downAt = Get-Date
        Emit "SUPERVISOR-DOWN: no heartbeat for $([int]$age) s (pane $(Get-PaneName $p 'S!'))"
    }
    Start-Sleep -Seconds 5
}
