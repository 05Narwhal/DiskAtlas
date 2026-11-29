# Run once, inside the ordo pane "<plan>-manager" (ordo new --name <plan>-manager --cwd <repo>).
# Opens a pane per lane and starts its unit, opens the supervisor pane "<plan>-super", then turns this pane
# into the Haiku manager.
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\start-all.ps1 -Plan tools\y3\plan.psd1
#   ... -Units N3,A4            resume: only these lanes, at these units (lane = the unit's lane in the plan)
#   ... -Fresh                  archive the previous run's events and state first (a new plan run)
param([Parameter(Mandatory)][string]$Plan, [string[]]$Units = @(), [switch]$Fresh)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
if (-not $env:ORDO_PANE) { throw "Run this inside the ordo pane $(Get-PaneName $p 'M') (ORDO_PANE is not set)." }
$launch = Join-Path $PSScriptRoot 'launch.ps1'

if ($Fresh) {
    $old = Join-Path $p.Data ("archive-" + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    New-Item -ItemType Directory -Force $old | Out-Null
    foreach ($f in $p.Events, $p.Answers, $p.State, $p.Delivered, $p.Log, $p.Ledger, $p.FinalCheck, $p.Pid, $p.Heartbeat) { if (Test-Path $f) { Move-Item $f $old } }
}

$map = [ordered]@{}
if ($Units.Count -eq 0) { foreach ($l in $p.LaneOrder) { $map[$l] = $p.Lanes[$l].Units[0] } }
else {
    foreach ($u in ($Units -join ',' -split '[,\s]+' | Where-Object { $_ })) {
        $l = Get-LaneOfUnit $p $u.ToUpper()
        if (-not $l) { throw "Unit $u is not in $($p.PlanFile)" }
        $map[$l] = $u.ToUpper()
    }
}

function Open-Pane([string]$pane) {
    # A spawn can time out while ordo re-tiles; retry until the pane exists.
    for ($try = 0; $try -lt 4; $try++) {
        if (((ordo agents 2>&1 | Out-String) -match "(?m)^$([regex]::Escape($pane))\s")) { return }
        ordo spawn --name $pane --cwd $p.Repo | Out-Null
        Start-Sleep -Seconds 4
    }
    throw "ordo could not open pane $pane"
}

foreach ($l in $map.Keys) {
    $pane = Get-PaneName $p $l
    Open-Pane $pane
    $lane = if ($l -eq 'Z') { 'Z' } else { $l }
    ordo send $pane "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane $lane -Unit $($map[$l])" | Out-Null
    Start-Sleep -Seconds 20       # stagger the first builds
}
$sp = Get-PaneName $p 'S!'
Open-Pane $sp
ordo send $sp "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane S!" | Out-Null

& $launch -Plan $p.PlanFile -Lane M
