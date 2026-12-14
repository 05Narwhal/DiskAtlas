# The manager's control of the supervisor: see what it thinks of each lane, and fix a state that got stuck, without
# editing state.json (the running supervisor rewrites it every poll and would undo the edit).
#   pwsh -NoLogo -File tools\lanes\ctl.ps1 -Plan tools\y4\plan.psd1 -Status
#   pwsh -NoLogo -File tools\lanes\ctl.ps1 -Plan tools\y4\plan.psd1 -Do <command> -Pane F [-Unit F8] [-Text "..."] [-Minutes 30] [-Wait]
# -Pane takes the lane letter (F) or the pane name (y4-f). A command is queued in commands.jsonl; the supervisor applies it
# within one poll (15 s) and logs "CMD ..." (-Wait shows the result). Commands queued while it is down run when it starts.
#
# Commands (-Do):
#   clear-wait   drop a stuck wait ("usage limit", "API error", "after /compact"); -Send also types "continue"
#   continue     clear-wait + type "continue" now (a limit that has really reset, a lane that sits idle after a wait)
#   set-wait     wait -Minutes [-Why "usage limit"] before the supervisor types "continue"
#   mark-done    LANE-DONE was not recognised: mark the lane done and /clear it (-NoClear: only mark it)
#   reopen       a lane marked done that works again: judge it at its next hand-off
#   force-pass   the next hand-off or LANE-DONE check of this pane passes without any check (a leftover step keeps the pane 'busy')
#   lift-hold    accept every gate hold the lane has (as if Julian answered "Accept as is")
#   restart      relaunch the pane's unit (-Unit to change it; -Fresh = without -Resume)
#   force-handoff -Unit <next> [-Resume]: launch that unit now in this pane, bypassing the checks
#   nudge        type -Text (or the standard idle nudge) into the pane
#   send         type -Text into the pane exactly
#   set-unit     fix the unit the supervisor believes the pane is on (-Unit)
#   reset-pane   forget transient state (waits, counters, raised events, holds); keeps unit, done and launch id
#   forget-raised events of this pane may be raised again
#   set-final    -Text true|false: whether the final unit counts as started
#   unstick      one command for "stuck, no idea why": drops a failed restart and a wait, lets a HANDOFF/LANE-DONE ignore a
#                pane that only looks busy (interrupting a running turn), or nudges an idle pane. Say what it did.
#   start-lane   start a lane that has not started (MaxLanes / StartAfter waves) now, whatever the cap and StartAfter say: -Pane X [-Unit X3]
#   reload       load the plan file and its overlay again now (the supervisor also does it by itself within a poll)
#
# Phases (units of a lane), while the supervisor runs: no restart. They are written to <Data>\plan.overlay.json, which every
# script reads together with the plan file; the supervisor reloads within one poll and logs "plan reloaded: ...".
#   -Phases                                  the plan as it runs now: per lane, each unit done / current / pending / added
#   -Do add-unit    -Lane X -Unit X10 [-After X9] [-Effort high] [-Note "scope..."] [-Start]
#                   (a final-lane unit: -Lane Z and -Prompt "the unit's prompt"). -Start also launches it now in the lane's
#                   pane, for a lane that has already finished (without it, a finished lane stays finished).
#   -Do remove-unit -Unit X10                (only a unit with no progress entry that no pane is on)
#   -Do move-unit   -Unit X10 -After X4      (or -First)
#   -Do set-effort  -Unit X10 -Effort high   -Do set-note -Unit X10 -Note "..."  (appended to that unit's prompt)
param([Parameter(Mandatory)][string]$Plan, [switch]$Status, [switch]$Phases, [string]$Do, [string]$Pane, [string]$Unit, [string]$Text,
      [double]$Minutes = 0, [string]$Why, [switch]$Send, [switch]$NoClear, [switch]$Resume, [switch]$Fresh, [switch]$Wait, [switch]$Log,
      [string]$Lane, [string]$After, [switch]$First, [string]$Effort, [string]$Note, [string]$Prompt, [switch]$Start)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan

function Resolve-PaneArg([string]$x) {
    if (-not $x) { return '' }
    if ($x -match '^[A-Za-z]$|^[A-Za-z]!$|^M$') { return Get-PaneName $p $x.ToUpper() }
    $x
}
function Format-Age($iso) {
    if (-not $iso) { return '-' }
    try { $m = ((Get-Date) - [datetime]$iso).TotalMinutes } catch { return '-' }
    if ($m -lt 90) { "$([int]$m) min" } else { '{0:N1} h' -f ($m / 60) }
}


function Get-PhaseRows {
    $state = Read-State $p
    $ov = Read-Overlay $p
    $added = @($ov.units | ForEach-Object { $_.unit })
    foreach ($l in @($p.LaneOrder) + @(if ($p.Final) { 'Z' })) {
        $units = @(if ($l -eq 'Z') { $p.Final.Units } else { $p.Lanes[$l].Units })
        $done = @(Get-DoneUnits $p $l)
        $pane = Get-PaneName $p $(if ($l -eq 'Z') { $p.Final.Pane } else { $l })
        $ps = if ($state.panes.ContainsKey($pane)) { $state.panes[$pane] } else { $null }
        $bits = foreach ($u in $units) {
            $m = if ($done -contains $u) { '[x]' } elseif ($ps -and $ps.unit -eq $u -and -not $ps.done) { '>' } else { '.' }
            "$m$u$(if ($added -contains $u) { '+' })"
        }
        $w = if ($l -ne 'Z') { Get-LaneWaiting $p $state $l } else { '' }
        [pscustomobject]@{ Lane = $l; Units = ($bits -join ' '); Lane_done = $(if ($ps -and $ps.done) { 'yes' } else { '' }); Waiting = $w }
    }
}
function Save-OverlayLocked([scriptblock]$edit) {
    $o = Read-Overlay $p; & $edit $o; Write-Overlay $p $o       # one manager writes it; the supervisor only reads
}
function Test-PhaseUnit([string]$u) { $u -match '^[A-Z]\d*[A-Za-z0-9]*$' -and $u.Length -le 8 }
function Invoke-PhaseCommand {
    $validEffort = 'low', 'medium', 'high', 'xhigh', 'max'
    $lanes = @($p.LaneOrder) + @(if ($p.Final) { 'Z' })
    $all = @($p.LaneOrder | ForEach-Object { $p.Lanes[$_].Units }) + @(if ($p.Final) { $p.Final.Units })
    $lane = if ($Lane) { $Lane.ToUpper() } else { '' }
    $state = Read-State $p
    switch ($Do) {
        'add-unit' {
            if (-not $lane -or $lanes -notcontains $lane) { return "REFUSED: add-unit needs -Lane (one of $($lanes -join ', '))." }
            if (-not $Unit -or -not (Test-PhaseUnit $Unit)) { return "REFUSED: add-unit needs -Unit with a short id such as X10." }
            if ($all -contains $Unit) { return "REFUSED: '$Unit' is already a unit of the plan." }
            $cur = @(if ($lane -eq 'Z') { $p.Final.Units } else { $p.Lanes[$lane].Units })
            if ($After -and $cur -notcontains $After) { return "REFUSED: -After '$After' is not a unit of lane $lane ($($cur -join ', '))." }
            $eff = if ($Effort) { $Effort } else { 'high' }
            if ($validEffort -notcontains $eff) { return "REFUSED: -Effort must be one of $($validEffort -join ', ')." }
            if ($lane -eq 'Z' -and -not $Prompt) { return 'REFUSED: a final-lane unit needs -Prompt (its prompt text; {doc} {progress} are filled in).' }
            Save-OverlayLocked {
                param($o)
                $o.units = @($o.units) + ,@{ lane = $lane; unit = $Unit; after = "$After"; effort = $eff; time = (Get-Date -Format 's') }
                if ($Note) { $o.notes[$Unit] = $Note }
                if ($Prompt) { $o.prompts[$Unit] = $Prompt }
            }
            $msg = "ADDED $Unit to lane $lane$(if ($After) { " after $After" } else { ' at the end' }), effort $eff."
            $pn = Get-PaneName $p $(if ($lane -eq 'Z') { $p.Final.Pane } else { $lane })
            $ps = if ($state.panes.ContainsKey($pn)) { $state.panes[$pn] } else { $null }
            if ($ps -and $ps.done -and -not $state.finalStarted -and $lane -ne 'Z' -and -not $Start) { $msg += " WARNING: lane $lane is finished, so nothing launches $Unit and the final unit will start without it. Add -Start (or run: ctl.ps1 -Do force-handoff -Pane $lane -Unit $Unit)." }
            if ($state.finalStarted -and $lane -ne 'Z') { $msg += " WARNING: the final unit has already started (its pane may be lane $($p.Final.Pane)'s): $Unit is not launched until that pane is free." }
            if ($Start) { $script:phaseStart = $Unit; $script:phaseLane = $lane }
            return $msg + " The plan document must describe $Unit (its Units table row) so the session can find its scope."
        }
        'remove-unit' {
            if (-not $Unit -or $all -notcontains $Unit) { return "REFUSED: '$Unit' is not a unit of the plan." }
            $ln = Get-LaneOfUnit $p $Unit
            if (@(Get-DoneUnits $p $ln) -contains $Unit) { return "REFUSED: $Unit has a progress entry (it was done)." }
            foreach ($k in $state.panes.Keys) { if ($state.panes[$k].unit -eq $Unit -and -not $state.panes[$k].done) { return "REFUSED: pane $k is on $Unit now." } }
            Save-OverlayLocked {
                param($o)
                $was = @($o.units | Where-Object { $_.unit -eq $Unit }).Count
                $o.units = @($o.units | Where-Object { $_.unit -ne $Unit })
                if (-not $was -and @($o.removed) -notcontains $Unit) { $o.removed = @($o.removed) + $Unit }
                foreach ($k in @($o.order.Keys)) { $o.order[$k] = @($o.order[$k] | Where-Object { $_ -ne $Unit }) }
            }
            return "REMOVED $Unit from lane $ln."
        }
        'move-unit' {
            if (-not $Unit -or $all -notcontains $Unit) { return "REFUSED: '$Unit' is not a unit of the plan." }
            if (-not $After -and -not $First) { return 'REFUSED: move-unit needs -After <unit> or -First.' }
            $ln = Get-LaneOfUnit $p $Unit
            $cur = @(if ($ln -eq 'Z') { $p.Final.Units } else { $p.Lanes[$ln].Units })
            if ($After -and $cur -notcontains $After) { return "REFUSED: -After '$After' is not in lane $ln ($($cur -join ', '))." }
            if ($After -eq $Unit) { return 'REFUSED: a unit cannot go after itself.' }
            if (@(Get-DoneUnits $p $ln) -contains $Unit) { return "REFUSED: $Unit is done." }
            $rest = @($cur | Where-Object { $_ -ne $Unit })
            $new = @(if ($First) { @($Unit) + $rest } else { $i = [array]::IndexOf($rest, $After); @($rest[0..$i]) + $Unit + @(if ($i + 1 -lt $rest.Count) { $rest[($i + 1)..($rest.Count - 1)] }) })
            Save-OverlayLocked { param($o) $o.order[$ln] = $new }
            return "MOVED $Unit in lane ${ln}: $($new -join ' ')"
        }
        'set-effort' {
            if (-not $Unit -or $all -notcontains $Unit) { return "REFUSED: '$Unit' is not a unit of the plan." }
            if ($validEffort -notcontains $Effort) { return "REFUSED: -Effort must be one of $($validEffort -join ', ')." }
            Save-OverlayLocked { param($o) $o.effort[$Unit] = $Effort }
            return "EFFORT of $Unit = $Effort (applies when it is next launched)."
        }
        'set-note' {
            if (-not $Unit -or $all -notcontains $Unit) { return "REFUSED: '$Unit' is not a unit of the plan." }
            if (-not $Note) { return 'REFUSED: set-note needs -Note.' }
            Save-OverlayLocked { param($o) $o.notes[$Unit] = $Note }
            return "NOTE for $Unit saved (appended to its prompt when it is next launched)."
        }
    }
}

if ($Phases) {
    Get-PhaseRows | Format-Table -AutoSize -Wrap | Out-String -Width 220
    '[x] done (progress entry)   > current   . pending   + after a unit = added while running (plan.overlay.json)'
    return
}
if ($Status -or -not $Do) {
    $hb = if (Test-Path $p.Heartbeat) { ((Get-Date) - [datetime](Get-Content $p.Heartbeat -Raw).Trim()).TotalSeconds } else { 99999 }
    $sp = if (Test-Path $p.Pid) { [int]((Get-Content $p.Pid -Raw).Trim()) } else { 0 }
    $alive = Test-PidAlive $sp
    $sv = if ($alive -and $hb -lt 120) { "RUNNING (pid $sp, heartbeat $([int]$hb) s ago)" } elseif ($alive) { "HUNG? (pid $sp, no heartbeat for $([int]$hb) s)" } else { "DOWN (no supervisor process; last heartbeat $([int]($hb / 60)) min ago): run tools\lanes\super.ps1" }
    "Supervisor: $sv"
    $state = Read-State $p
    $st = Get-Statuses; $fg = Get-Foregrounds
    if ($null -eq $st) { $(if ($p.Transport -eq 'astera') { '(Astera does not answer from here: no live statuses)' } else { '(ordo does not answer from here: run this from inside an ordo pane to see live statuses)' }); $st = @{}; $fg = @{} }
    $rows = foreach ($lane in $p.LaneOrder) {
        $pane = Get-PaneName $p $lane
        $ps = if ($state.panes.ContainsKey($pane)) { $state.panes[$pane] } else { $null }
        $wt = Get-LaneWaiting $p $state $lane $fg
        if ($wt -and $wt -ne 'eligible') { [pscustomobject]@{ Pane = $pane; Unit = ''; Status = ''; Fg = ''; State = $wt; Quiet = '-' }; continue }
        if (-not $ps) { [pscustomobject]@{ Pane = $pane; Unit = ''; Status = "$($st[$pane])"; Fg = "$($fg[$pane])"; State = $(if ((Get-LaneWaiting $p $state $lane $fg)) { Get-LaneWaiting $p $state $lane $fg } else { 'not seen by the supervisor' }); Quiet = '-' }; continue }
        $bits = @()
        if ($ps.done) { $bits += "DONE since $(Format-Age $ps.doneAt) ago" }
        if ($ps.waitUntil) { $bits += "WAIT $($ps.waitWhy) until $(([datetime]$ps.waitUntil).ToString('HH:mm'))" }
        foreach ($k in @($ps.holds.Keys)) { $h = $ps.holds[$k]; $bits += "HOLD $k$(if ($h.lifted) { ' (lifted)' } elseif ($h.event) { " (Julian: $($h.event))" })" }
        if ($ps.restartFails) { $bits += "restart failed x$($ps.restartFails)" }
        if ($ps.note) { $bits += "note: $($ps.note)" }
        if (-not $bits) { $bits = @('ok') }
        [pscustomobject]@{ Pane = $pane; Unit = $ps.unit; Status = "$($st[$pane])"; Fg = "$($fg[$pane])"; State = ($bits -join '; '); Quiet = (Format-Age $ps.lastChange) }
    }
    $rows | Format-Table -AutoSize -Wrap | Out-String -Width 220
    $open = @(Get-OpenEvents $p | Where-Object { $_.kind -ne 'info' })
    "Open events: $($open.Count)$(if ($open.Count) { ' (' + (($open | ForEach-Object { "$($_.id) $($_.kind) $($_.pane)" }) -join ', ') + ')' })"
    "Final unit started: $($state.finalStarted)"
    $q = Join-Path $p.Data 'commands.jsonl'; $d = Join-Path $p.Data 'commands.done.jsonl'
    $doneIds = @(Read-JsonLines $d | ForEach-Object { $_.id })
    $waiting = @(Read-JsonLines $q | Where-Object { $doneIds -notcontains $_.id })
    "Commands queued, not yet applied: $($waiting.Count)"
    if ($Log) { ''; '--- supervisor.log, last 25 lines ---'; Get-Content $p.Log -Tail 25 -Encoding utf8 }
    return
}

$phaseCmds = 'add-unit', 'remove-unit', 'move-unit', 'set-effort', 'set-note'
if ($phaseCmds -contains $Do) {
    $r = Invoke-PhaseCommand
    $r
    if ("$r" -like 'REFUSED*') { exit 1 }
    $rid = Add-SupervisorCommand $p 'reload' '' @{}          # logged by the supervisor ("plan reloaded: ..."); it would notice the file anyway
    if ($script:phaseStart) {
        $pn = Get-PaneName $p $(if ($script:phaseLane -eq 'Z') { $p.Final.Pane } else { $script:phaseLane })
        $sid = Add-SupervisorCommand $p 'force-handoff' $pn @{ unit = $script:phaseStart }
        "QUEUED $sid (start $($script:phaseStart) in $pn)"
    }
    $sp = if (Test-Path $p.Pid) { [int]((Get-Content $p.Pid -Raw).Trim()) } else { 0 }
    if (-not (Test-PidAlive $sp)) { 'WARNING: no supervisor process runs; it loads the overlay when it starts (tools\lanes\super.ps1).' }
    if ($Wait) {
        $d = Join-Path $p.Data 'commands.done.jsonl'
        for ($i = 0; $i -lt 12; $i++) {
            $x = @(Read-JsonLines $d | Where-Object { $_.id -eq $rid }) | Select-Object -Last 1
            if ($x) { "APPLIED: $($x.result)"; break }
            Start-Sleep -Seconds 2
        }
    }
    return
}
$valid = 'unstick', 'reload', 'clear-wait', 'continue', 'set-wait', 'mark-done', 'reopen', 'force-pass', 'lift-hold', 'restart', 'force-handoff', 'nudge', 'send', 'set-unit', 'reset-pane', 'forget-raised', 'set-final', 'start-lane'
if ($valid -notcontains $Do) { "REFUSED: unknown command '$Do'. Valid: $($valid -join ', ')"; exit 1 }
$pn = Resolve-PaneArg $Pane
if ($Do -notin 'set-final', 'reload', 'start-lane') {
    if (-not $pn) { 'REFUSED: -Pane is required (a lane letter such as F, or the pane name).'; exit 1 }
    $state = Read-State $p
    if (-not $state.panes.ContainsKey($pn)) { "REFUSED: the supervisor has no pane '$pn' (known: $(@($state.panes.Keys) -join ', '))."; exit 1 }
}
if (($Do -in 'force-handoff', 'set-unit') -and -not $Unit) { "REFUSED: $Do needs -Unit."; exit 1 }
if ($Do -eq 'set-wait' -and $Minutes -le 0) { 'REFUSED: set-wait needs -Minutes.'; exit 1 }
if ($Do -eq 'send' -and -not $Text) { 'REFUSED: send needs -Text.'; exit 1 }
$a = @{}
if ($Unit) { $a.unit = $Unit }
if ($Text) { if ($Do -eq 'set-final') { $a.value = ($Text -eq 'true') } else { $a.text = $Text } }
if ($Minutes) { $a.minutes = $Minutes }
if ($Why) { $a.why = $Why }
if ($Send) { $a.send = $true }
if ($NoClear) { $a.noclear = $true }
if ($Resume) { $a.resume = $true }
if ($Fresh) { $a.fresh = $true }
$id = Add-SupervisorCommand $p $Do $pn $a
"QUEUED $id ($Do $pn)"
$sp = if (Test-Path $p.Pid) { [int]((Get-Content $p.Pid -Raw).Trim()) } else { 0 }
if (-not (Test-PidAlive $sp)) { 'WARNING: no supervisor process runs; the command waits until it starts (tools\lanes\super.ps1).' }
if ($Wait) {
    $d = Join-Path $p.Data 'commands.done.jsonl'
    for ($i = 0; $i -lt 24; $i++) {
        $r = @(Read-JsonLines $d | Where-Object { $_.id -eq $id }) | Select-Object -Last 1
        if ($r) { "APPLIED: $($r.result)"; return }
        Start-Sleep -Seconds 5
    }
    'NOT APPLIED within 2 min: the supervisor is busy (a launch waits up to 90 s) or down. Check: ctl.ps1 -Status'
}
