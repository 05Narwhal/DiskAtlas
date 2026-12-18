# Transport 'astera' (plan key Transport): run it from any PowerShell, not an ordo pane: it starts the lane sessions, the manager
# session (<plan>-manager, then /remote-control), the hidden supervisor process and the admin runner, with its view in a normal window.
# Run once, inside the ordo pane "<plan>-manager" (ordo new --name <plan>-manager --cwd <repo>).
# Opens a pane per lane and starts its unit, opens the supervisor pane "<plan>-super", then turns this pane
# into the manager (the plan's Manager model).
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\start-all.ps1 -Plan tools\y3\plan.psd1
#   ... -Units N3,A4            resume: only these lanes, at these units (lane = the unit's lane in the plan)
#   ... -Fresh                  archive the previous run's events and state first (a new plan run)
#   ... -Resume                 pick up where the lanes left off: each lane restarts at its first unit without a progress
#                               entry, with the resume prompt (git status first, keep uncommitted work). Combine with
#                               -Units to resume only those. Use after a usage limit, a crash or an ordo reset.
#   ... -NoAdmin                do not open the elevated admin runner (it opens when the plan has an Admin block; one
#                               UAC prompt, in its own window: ordo panes cannot be elevated)
#   ... -AdminView             Astera only: also open the admin runner's view in its own window (off by default: Astera cannot
#                               put a shell in its grid, and a loose window is what Julian did not want; ctl.ps1 -Status shows the runner)
param([Parameter(Mandatory)][string]$Plan, [string[]]$Units = @(), [switch]$Fresh, [switch]$Resume, [switch]$NoAdmin, [switch]$AdminView)
if ($Fresh -and $Resume) { throw '-Fresh archives the run; -Resume continues it. Pick one.' }
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
if (Test-Wmux) { throw "Transport 'wmux': use start.ps1 (same parameters: -Fresh, -Resume, -Units, -NoAdmin). This script is the ordo and Astera start and is deprecated." }
if (-not (Test-Astera) -and -not $env:ORDO_PANE) { throw "Run this inside the ordo pane $(Get-PaneName $p 'MGR') (ORDO_PANE is not set)." }
$launch = Join-Path $PSScriptRoot 'launch.ps1'

if ($Fresh) {
    $old = Join-Path $p.Data ("archive-" + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    New-Item -ItemType Directory -Force $old | Out-Null
    foreach ($f in $p.Events, $p.Answers, $p.State, $p.Delivered, $p.Log, $p.Ledger, $p.FinalCheck, $p.Pid, $p.Heartbeat, (Join-Path $p.Data 'sessions.json'), (Join-Path $p.Data 'status'), (Join-Path $p.Data 'relayed.jsonl'), (Join-Path $p.Data 'decisions.md'), (Join-Path $p.Data 'sleep.json'), (Join-Path $p.Data 'sleep-status.txt')) { if (Test-Path $f) { Move-Item $f $old } }
}

$map = [ordered]@{}
if ($Resume -and $Units.Count -eq 0) {
    # Pick up where each lane left off. The supervisor's state knows best: a lane it has not marked done resumes at
    # the unit it last launched (a unit may have its progress entry and still lack its hand-off). Without state, the
    # first unit that has no progress entry (Get-DoneUnits: both checkouts); a lane with every entry is skipped.
    # Work done while the supervisor and the manager were down is read from the lanes' own status files and progress files
    # (Get-LaneResumeAction): a lane that handed off, said LANE-DONE, or finished its unit and ended before setting a status is
    # NOT restarted at that unit; its status is set where needed and the supervisor, started below, runs the hand-off gate and
    # launches whatever comes next in a clear session.
    $sv = Read-State $p
    $stm = Get-Statuses
    $viaSupervisor = @()
    foreach ($l in $p.LaneOrder) {
        $a = Get-LaneResumeAction $p $sv $l $stm
        switch ($a.Action) {
            'done' { Write-Host "lane $l : LANE-DONE, not started" }
            'supervisor' {
                $pn = Get-PaneName $p $l
                if ($a.SetStatus) { Set-LaneStatus $p $pn $a.SetStatus; Write-Host "lane $l : $($a.Why): status set to '$($a.SetStatus)'; the supervisor judges it" }
                else { Write-Host "lane $l : $($a.Why); the supervisor judges it" }
                $viaSupervisor += $l
            }
            'launch' { $map[$l] = $a.Unit }
        }
    }
    if ($map.Count -eq 0 -and $viaSupervisor.Count -eq 0) { throw 'Nothing to resume: every lane has finished its units (the final unit starts by itself).' }
    Write-Host ("resume at: " + (($map.Keys | ForEach-Object { "$_=$($map[$_])" }) -join ', ') + $(if ($viaSupervisor.Count) { "; settled by the supervisor: $($viaSupervisor -join ', ')" }))
}
elseif ($Units.Count -eq 0) { foreach ($l in $p.LaneOrder) { $map[$l] = $p.Lanes[$l].Units[0] } }
else {
    foreach ($u in ($Units -join ',' -split '[,\s]+' | Where-Object { $_ })) {
        $l = Get-LaneOfUnit $p $u.ToUpper()
        if (-not $l) { throw "Unit $u is not in $($p.PlanFile)" }
        $map[$l] = $u.ToUpper()
    }
}

# Lane waves: only lanes without StartAfter (units not passed yet), at most MaxLanes of them, in LaneOrder; the supervisor starts the rest.
if ($Units.Count -eq 0 -and (Test-WavePlan $p)) {
    $passed = Get-PassedUnits $p; $keep = [ordered]@{}
    foreach ($l in @($map.Keys)) {
        $miss = @(@($p.Lanes[$l].StartAfter) | Where-Object { $_ -and $passed -notcontains $_ })
        if ($miss.Count) { Write-Host "lane $l : waits for $($miss -join ',') (the supervisor starts it)"; continue }
        if ($p.MaxLanes -and ($keep.Count + @($viaSupervisor).Count) -ge [int]$p.MaxLanes) { Write-Host "lane $l : waits for a free slot (MaxLanes $($p.MaxLanes); the supervisor starts it)"; continue }
        $keep[$l] = $map[$l]
    }
    $map = $keep
}

# The supervisor's state must match what this run launches. With no supervisor running (start-all starts it below),
# a lane started on a unit that is not its interrupted one (a new unit, or one added to the plan after the lane was
# done) gets fresh state: otherwise the supervisor would still judge it as the old, finished unit. -Resume applies
# only to a unit that was interrupted (the state's last unit of that lane, not done); a new unit gets the unit prompt.
$sv = Read-State $p
$superAlive = $false
if (Test-Path $p.Pid) { $sp0 = 0; if ([int]::TryParse((Get-Content $p.Pid -Raw).Trim(), [ref]$sp0)) { $superAlive = [bool](Get-Process -Id $sp0 -ErrorAction SilentlyContinue) } }
$resumeOf = @{}
foreach ($l in @($map.Keys)) {
    $pn = Get-PaneName $p $l
    $ps = if ($sv.panes) { $sv.panes[$pn] } else { $null }
    $interrupted = $ps -and -not $ps.done -and "$($ps.unit)" -eq $map[$l]
    $resumeOf[$l] = [bool]($Resume -and $interrupted)
    if (-not $interrupted -and $ps -and -not $superAlive) {
        $ps.unit = $map[$l]; $ps.done = $false; $ps.reopened = $false; $ps.holds = @{}; $ps.handled = ''; $ps.raised = @{}
        $ps.launchId = [int]$ps.launchId + 1; $ps.launchedAt = (Get-Date).ToString('o'); $ps.doneAt = ''; $ps.waitUntil = ''
        Write-Host "lane $l : state set to the new unit $($map[$l])"
    } elseif (-not $interrupted -and $ps -and $superAlive) {
        Write-Host "lane $l : a supervisor is running, so its state was not reset for $($map[$l]); stop it first if $l was done"
    }
}
if (-not $superAlive) { Save-State $p $sv }
if ($Resume) { Write-Host ("resume prompt for: " + ((@($map.Keys | Where-Object { $resumeOf[$_] }) | ForEach-Object { $map[$_] }) -join ', ') + "; new units get the unit prompt") }

if (Test-Astera) {
    Set-ActivePlanPath $p.PlanFile                       # status.ps1 and ask.ps1 find the plan from this (an Astera session has no environment)
    if ($p.Admin -and -not $NoAdmin) {
        if ((Get-AdminAge $p) -lt 30) { Write-Host 'admin runner: already running' }
        else {
            Write-Host 'admin runner: starting it elevated and hidden (answer the UAC prompt)'
            try { Start-AdminRunner $p } catch { Write-Host "admin runner: not started ($($_.Exception.Message)). Run admin-view.ps1 and press S to try again." }
        }
        if ($AdminView) { Start-Process pwsh -WorkingDirectory $p.Repo -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $PSScriptRoot 'admin-view.ps1'), '-Plan', $p.PlanFile) }   # a normal window
    }
    foreach ($l in $map.Keys) {
        $la = @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $launch, '-Plan', $p.PlanFile, '-Lane', $l, '-Unit', $map[$l]); if ($resumeOf[$l]) { $la += '-Resume' }
        Write-Host (@(& pwsh @la 2>&1) -join "`n")
        if ($LASTEXITCODE -ne 0) { Write-Host "lane $l : NOT started (see above)" }
        Start-Sleep -Seconds 20       # stagger the first builds
    }
    # The manager before the supervisor (the supervisor watches it), then the supervisor as a hidden process.
    Write-Host (@(& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File $launch -Plan $p.PlanFile -Lane MGR 2>&1) -join "`n")
    if ($LASTEXITCODE -ne 0) { Write-Host 'manager: NOT confirmed (see above); the supervisor sends its prompt again within 3 minutes' }   # was ignored before 2026-12-15
    $sup = Start-SupervisorProcess $p
    Write-Host "supervisor: hidden pwsh pid $($sup.Id) (log $($p.Log))"
    return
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

# The main window's size first (ordo may have restored a saved size, or read none), then the admin lane, while
# Julian is at the PC for its UAC prompt: the runner runs hidden, the ordo pane <plan>-admin shows it.
try { Write-Host (Set-OrdoCenter $p) } catch { Write-Host "ordo center: not set ($($_.Exception.Message))" }
if ($p.Admin -and -not $NoAdmin) {
    if ((Get-AdminAge $p) -lt 30) { Write-Host 'admin runner: already running' }
    else {
        Write-Host 'admin runner: starting it elevated and hidden (answer the UAC prompt)'
        try { Start-AdminRunner $p } catch { Write-Host "admin runner: not started ($($_.Exception.Message)). Press S in the $(Get-PaneName $p 'admin') pane to try again." }
    }
    $ap = Get-PaneName $p 'admin'
    Open-Pane $ap
    ordo send $ap "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$(Join-Path $PSScriptRoot 'admin-view.ps1')`" -Plan `"$($p.PlanFile)`"" | Out-Null
}

foreach ($l in $map.Keys) {
    $pane = Get-PaneName $p $l
    Open-Pane $pane
    $lane = if ($l -eq 'Z') { 'Z' } else { $l }
    $rs = if ($resumeOf[$l]) { ' -Resume' } else { '' }
    ordo send $pane "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane $lane -Unit $($map[$l])$rs" | Out-Null
    Start-Sleep -Seconds 20       # stagger the first builds
}
# The final unit runs in a lane's pane: open it now if this run skipped that lane (the supervisor starts the unit there).
if ($p.Final) { $fp = Get-PaneName $p $p.Final.Pane; if (-not $map.Contains($p.Final.Pane)) { Open-Pane $fp } }
$sp = Get-PaneName $p 'S!'
Open-Pane $sp
try { Write-Host (Set-OrdoCenter $p) } catch { }        # again, now that every pane is tiled around it
ordo send $sp "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane S!" | Out-Null

& $launch -Plan $p.PlanFile -Lane MGR
