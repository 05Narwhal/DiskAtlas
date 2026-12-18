# Starts a plan on wmux (Transport = 'wmux'): the workspace and its layout, the manager, the Watch tab, the hidden supervisor and the admin
# runner, then the lanes. Idempotent: run it again and it only starts what is not running (it never types into a live session).
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes-next\start.ps1 -Plan tools\y5\plan.psd1
#   ... -Fresh                  archive the previous run's events and state first (a new plan run); refused while a supervisor runs
#   ... -Resume                 each lane restarts at its first unit without a progress entry, as a fresh session with the resume prompt
#   ... -Units N3,A4            only these lanes, at these units (a live session of such a lane is restarted)
#   ... -Mode auto|fast|light|quiet   the run option `mode` (auto follows quiet.json; the supervisor starts llama-server by itself, in fast mode, when Qwen work waits)
#   ... -NoAdmin                do not start the elevated admin runner (one UAC prompt, at the PC)
#   ... -NoFocus                leave the workspace Julian is looking at alone (the default brings the manager's tab to the front at the end)
# The lanes are started by the SUPERVISOR (a `restart` command, see Invoke-SupervisorCommands), not typed in here: that way every launch
# goes through Select-LaneProfile (an account that is full, the Qwen tag gate) and opens its own pane. start.ps1 only types into a pane
# whose run file says it is at a shell (the manager, the Watch tab).
param(
    [Parameter(Mandatory)][string]$Plan,
    [string[]]$Units = @(), [switch]$Fresh, [switch]$Resume,
    [ValidateSet('', 'auto', 'fast', 'light', 'quiet')][string]$Mode = '',
    [switch]$NoAdmin, [switch]$NoFocus
)
if ($Fresh -and $Resume) { throw '-Fresh archives the run; -Resume continues it. Pick one.' }
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
if (-not (Test-Wmux)) { throw "start.ps1 is for Transport = 'wmux' (this plan is '$($p.Transport)'): use start-all.ps1." }
$launch = Join-Path $PSScriptRoot 'launch.ps1'
$typed = { param([string]$extra) "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" $extra" }

# wmux must answer (its first call in a new process has failed before: three tries).
$ok = $false
for ($i = 0; $i -lt 3 -and -not $ok; $i++) { $w = Invoke-Wmux @('list-workspaces'); $ok = [bool]($w.Ok -and $null -ne $w.Data); if (-not $ok) { Start-Sleep -Seconds 2 } }
if (-not $ok) { throw "wmux does not answer ($($w.Text)): start wmux first." }

function Test-SupervisorAlive {
    $l = Enter-LaneLock (Get-SupervisorLockName $p)
    if ($l) { $l.ReleaseMutex(); $l.Dispose(); return $false }
    $true
}
$superAliveAtStart = Test-SupervisorAlive
if ($Fresh -and $superAliveAtStart) { throw "-Fresh: a supervisor is running for plan $($p.Name); run stop.ps1 first (its state would be overwritten)." }
if ($Fresh) {
    $old = Join-Path $p.Data ("archive-" + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    New-Item -ItemType Directory -Force $old | Out-Null
    foreach ($f in $p.Events, $p.Answers, $p.State, $p.Delivered, $p.Log, $p.Ledger, $p.FinalCheck, $p.Pid, $p.Heartbeat, (Join-Path $p.Data 'sessions.json'), (Join-Path $p.Data 'status'), (Join-Path $p.Data 'relayed.jsonl'), (Join-Path $p.Data 'decisions.md'), (Join-Path $p.Data 'sleep.json'), (Join-Path $p.Data 'sleep-status.txt'), (Join-Path $p.Data 'commands.jsonl'), (Join-Path $p.Data 'commands.done.jsonl')) { if (Test-Path $f) { Move-Item $f $old } }
}

# ---- which lane starts at which unit (the same rules as start-all.ps1) ----
$map = [ordered]@{}
$viaSupervisor = @()
if ($Resume -and $Units.Count -eq 0) {
    $sv = Read-State $p; $stm = Get-Statuses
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
# The supervisor's state must match what this run launches (only when no supervisor runs, or it would overwrite the file).
$sv = Read-State $p
$resumeOf = @{}
foreach ($l in @($map.Keys)) {
    $pn = Get-PaneName $p $l
    $ps = if ($sv.panes) { $sv.panes[$pn] } else { $null }
    $interrupted = $ps -and -not $ps.done -and "$($ps.unit)" -eq $map[$l]
    $resumeOf[$l] = [bool]($Resume -and $interrupted)
    if (-not $interrupted -and $ps -and -not $superAliveAtStart) {
        $ps.unit = $map[$l]; $ps.done = $false; $ps.reopened = $false; $ps.holds = @{}; $ps.handled = ''; $ps.raised = @{}
        $ps.launchId = [int]$ps.launchId + 1; $ps.launchedAt = (Get-Date).ToString('o'); $ps.doneAt = ''; $ps.waitUntil = ''
        Write-Host "lane $l : state set to the new unit $($map[$l])"
    }
}
if (-not $superAliveAtStart) { Save-State $p $sv }

# ---- the run's mode, the admin runner, the workspace ----
if ($Mode) { $r = Set-RunOption $p 'mode' $Mode; Write-Host "mode: $($r.Message)" }
if ($p.Admin -and -not $NoAdmin) {
    if ((Get-AdminAge $p) -lt 30) { Write-Host 'admin runner: already running' }
    else {
        Write-Host 'admin runner: starting it elevated and hidden (answer the UAC prompt)'
        try { Start-AdminRunner $p } catch { Write-Host "admin runner: not started ($($_.Exception.Message)). Run start.ps1 again, or admin-view.ps1 and press S." }
    }
}
$aw = @($w.Data.workspaces | Where-Object { $_.isActive }); $active0 = if ($aw.Count) { "$($aw[0].id)" } else { '' }
function Restore-Focus { if ($NoFocus -and $active0) { [void](Invoke-Wmux @('select-workspace', $active0)) } }    # building the layout focuses the new workspace
$m = Initialize-WmuxWorkspace $p
Restore-Focus
Write-Host "workspace: $($m.workspace) ($(@($m.slots).Count) lane slots)"
$mp = Get-PaneName $p 'MGR'; $wp = Get-PaneName $p 'WATCH'
$fg = Get-WmuxForegrounds
if ($null -eq $fg) { throw 'wmux stopped answering' }

# ---- the manager, first: the supervisor's wmux branch types a launch into a manager pane it finds at its shell ----
if ($fg[$mp] -eq 'node') { Write-Host 'manager: already running' }
else {
    if (-not (Get-WmuxSurface $mp)) { [void](Open-WmuxPane $p $mp) }
    [void](Send-Pane $mp (& $typed '-Lane MGR'))
    $up = $false; $end = (Get-Date).AddSeconds(60)
    while ((Get-Date) -lt $end -and -not $up) { Start-Sleep -Milliseconds 700; $up = ((Get-WmuxForegrounds)[$mp] -eq 'node') }
    Write-Host $(if ($up) { 'manager: started' } else { 'manager: NOT confirmed within 60 s (see its tab); the supervisor does not retype it while the pane runs something' })
}
# ---- Watch: a tab with the supervisor's dashboard. launch.ps1 -Lane W! writes its run file, so a second start sees it is live ----
if (-not (Get-WmuxSurface $wp)) { Write-Host 'watch: no tab (plan.Wmux.Watch)' }
elseif ((Get-WmuxForegrounds)[$wp] -eq 'node') { Write-Host 'watch: already running' }
else { [void](Send-Pane $wp (& $typed '-Lane W!')); Write-Host 'watch: started' }

# ---- the lanes: their restart commands are written BEFORE a new supervisor starts. A supervisor that came up first would start the first-wave lanes of a
# MaxLanes / StartAfter plan itself (Start-WaveLane), and a command queued meanwhile would restart the session it had just started. Commands are applied
# before the wave starter in every poll, and a lane they launch counts as started. They go out within one poll, about 5 s apart (Restart-Unit opens each pane). ----
$queued = @()
if ($superAliveAtStart -and $Units.Count -eq 0) { Write-Host 'lanes: a supervisor was already running, so it keeps them (a dead lane is relaunched by it); -Units restarts one lane' }
else {
    $fg = Get-WmuxForegrounds
    foreach ($l in $map.Keys) {
        $pn = Get-PaneName $p $l
        if ($fg[$pn] -eq 'node' -and $Units.Count -eq 0) { Write-Host "lane $l : already running"; continue }
        [void](Add-SupervisorCommand $p 'restart' $pn @{ unit = $map[$l]; fresh = (-not $resumeOf[$l]) })
        $queued += $l
        Write-Host "lane $l : queued $($map[$l])$(if ($resumeOf[$l]) { ' (resume)' })"
    }
}

# ---- the supervisor: a hidden process, one per plan (its lock) ----
if (Test-SupervisorAlive) { Write-Host 'supervisor: already running' }
else {
    $sup = Start-SupervisorProcess $p
    $end = (Get-Date).AddSeconds(30); while ((Get-Date) -lt $end -and -not (Test-SupervisorAlive)) { Start-Sleep -Milliseconds 500 }
    Write-Host $(if (Test-SupervisorAlive) { "supervisor: hidden pwsh pid $($sup.Id) (log $($p.Log))" } else { "supervisor: NOT confirmed within 30 s (see $($p.Log))" })
}
if ($queued.Count) {
    $end = (Get-Date).AddSeconds(60 + 15 * $queued.Count)
    $pending = @($queued)
    while ($pending.Count -and (Get-Date) -lt $end) {
        Start-Sleep -Seconds 2
        $fg = Get-WmuxForegrounds
        $pending = @($pending | Where-Object { $fg[(Get-PaneName $p $_)] -ne 'node' })
    }
    foreach ($l in $queued) { if ($pending -contains $l) { Write-Host "lane $l : NOT running yet (paused for an account, a low-memory wait or an error: see $($p.Log))" } else { Write-Host "lane $l : running" } }
}
if ($NoFocus) { Restore-Focus } else { [void](Show-WmuxPane $mp) }
Write-Host "started plan $($p.Name). Status: pwsh -NoProfile -File $PSScriptRoot\ctl.ps1 -Plan $($p.PlanFile) -Status   Stop: stop.ps1 -Plan $($p.PlanFile)"
