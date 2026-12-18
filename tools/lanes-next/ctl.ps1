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
# Lanes, while the plan runs (wmux step 3b: no restart; the lane commands write <Data>\plan.overlay.json like the phases, the supervisor reloads within one poll):
#   -Do add-lane    -Lane X [-Units X1,X2] [-Branch y5-x-name] [-Effort high] [-Model sonnet] [-Profile main|alt|local] [-Note "scope..."] [-NoStart]
#                   a new lane (one letter A-Y that no lane of the plan ever had; Z is the final unit). Its units are new ids. The lane's session creates its
#                   worktree (git worktree add .worktrees/<plan>-x -b <branch> dev, as every lane prompt says), and -Note is its scope (the plan document has
#                   no section for it). It is started at once (cap and StartAfter ignored) unless -NoStart; a plan with MaxLanes then starts it when a slot is free.
#   -Do retire-lane -Lane X [-Force]         the lane leaves the plan: its session ends (/exit), its pane is freed for the next lane, the plan no longer waits
#                   for it. Refused while it works on a unit (-Force interrupts it first: uncommitted work stays in its worktree). Its undone units never run;
#                   a lane with StartAfter on one of them would wait for ever (the command warns). A retired letter is not used again.
#   -Do set-model   -Lane X [-Model opus] [-Profile alt] [-Effort xhigh]      applies when the lane's NEXT unit is launched. Model precedence: this, then
#                   OpusUnits (a unit listed there runs on opus), then Lanes.<X>.Model in the plan file, then the plan's Model. -Effort sets the effort of the
#                   lane's units that are not done yet (set-effort still changes one unit). -Profile: main | alt | local (profiles.json; wmux only).
#   -Do move        -Lane X -Profile alt     set-model -Profile, then restart the lane's unit at once with the resume prompt (a fresh session on the other
#                   account: never --resume). A lane that has no session yet only gets the profile.
#   -Do pause [-Pane X|all] / -Do resume [-Pane X|all]    a paused lane gets no nudge, no restart, no hand-off launch and no wave start (the final unit waits
#                   too); a turn that is running goes on, and ctl restart / force-handoff still work. resume restarts the quiet clocks.
#   -Do mode -Value auto|fast|light|quiet    the run option 'mode'. auto follows quiet.json (Julian's game lists); the others force it. light: lanes at
#                   BelowNormal, cargo capped, tester lanes pause. quiet: light + the local server stops and the Qwen lanes pause. Paused lanes start
#                   again as fresh sessions when the mode ends (5 min after the last listed game in auto).
param([Parameter(Mandatory)][string]$Plan, [switch]$Status, [switch]$Phases, [string]$Do, [string]$Pane, [string]$Unit, [string]$Text,
      [double]$Minutes = 0, [string]$Why, [switch]$Send, [switch]$NoClear, [switch]$Resume, [switch]$Fresh, [switch]$Wait, [switch]$Log,
      [string]$Lane, [string]$After, [switch]$First, [string]$Effort, [string]$Note, [string]$Prompt, [switch]$Start,
      [string]$Key, [string]$Value,
      [string]$Units, [string]$Branch, [string]$Model, [string]$Profile, [switch]$Force, [switch]$NoStart)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan

function Resolve-PaneArg([string]$x) {
    if (-not $x) { return '' }
    if ($x -match '^(MGR|manager)$') { return Get-PaneName $p 'MGR' }          # the manager; a lane M or Y is just a lane letter
    if ($x -match '^[A-Za-z]$|^[A-Za-z]!$') { return Get-PaneName $p $x.ToUpper() }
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
function Test-PhaseUnit([string]$u) { $u -cmatch '^[A-Z]\d*[A-Za-z0-9]*$' -and $u.Length -le 8 }     # -cmatch: unit ids are capitals (the status regexes say so); -match would let "x1" in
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

# ---- lanes while the plan runs (step 3b). The overlay carries the plan change; the queue carries what the supervisor must DO (start, end a session). ----
function Test-ModelName([string]$m) { $m -match '^[A-Za-z0-9._\[\]-]+$' }
function Invoke-LaneCommand {
    $validEffort = 'low', 'medium', 'high', 'xhigh', 'max'
    $lane = if ($Lane) { $Lane.ToUpper() } else { '' }
    $state = Read-State $p
    $allUnits = @($p.Lanes.Keys | ForEach-Object { $p.Lanes[$_].Units }) + @(if ($p.Final) { $p.Final.Units })
    if ($Profile) {
        if (-not (Test-Wmux)) { return 'REFUSED: -Profile needs the wmux transport (profiles.json).' }
        $pr = Get-LaneProfiles
        if (-not $pr -or -not $pr.profiles.ContainsKey($Profile)) { return "REFUSED: unknown profile '$Profile' (profiles.json has: $(if ($pr) { @($pr.profiles.Keys) -join ', ' } else { 'no file' }))." }
    }
    if ($Model -and -not (Test-ModelName $Model)) { return "REFUSED: -Model '$Model' is not a model name (sonnet, opus, haiku, or a full id)." }
    if ($Effort -and $validEffort -notcontains $Effort) { return "REFUSED: -Effort must be one of $($validEffort -join ', ')." }
    $running = @($p.LaneOrder)
    switch ($Do) {
        'add-lane' {
            if ($lane -notmatch '^[A-Y]$') { return 'REFUSED: add-lane needs -Lane with one letter A to Y (Z is the final unit, and a lane key is always one letter).' }
            if (@($p.Retired) -contains $lane) { return "REFUSED: lane $lane was retired; its letter is not used again (its pane name, progress file and ledger lines are its own). Pick another letter." }
            if ($p.Lanes.ContainsKey($lane) -or $running -contains $lane) { return "REFUSED: lane $lane already exists in the plan." }
            $ids = @(if ($Units) { $Units -split '[,\s]+' | Where-Object { $_ } } else { "${lane}1" })
            foreach ($u in $ids) {
                if (-not (Test-PhaseUnit $u)) { return "REFUSED: '$u' is not a unit id (a capital letter, then letters or digits, at most 8 characters, e.g. ${lane}1)." }
                if ($allUnits -contains $u) { return "REFUSED: '$u' is already a unit of the plan." }
            }
            if (@($ids | Select-Object -Unique).Count -ne $ids.Count) { return 'REFUSED: -Units names a unit twice.' }
            $eff = if ($Effort) { $Effort } else { 'high' }
            $br = if ($Branch) { $Branch } else { "$($p.Name)-$($lane.ToLower())" }
            if ($br -notmatch '^[A-Za-z0-9._/-]+$') { return "REFUSED: -Branch '$br' is not a branch name." }
            $scope = "Lane $lane was added while the plan runs, so the plan document has no section for it. Branch $br (create it with the worktree: git worktree add .worktrees/$($p.Name)-$($lane.ToLower()) -b $br dev). $Note".Trim()
            Save-OverlayLocked {
                param($o)
                $o.lanes[$lane] = @{ branch = $br; units = @($ids) }
                foreach ($u in $ids) { $o.effort[$u] = $eff; $o.notes[$u] = $scope }
                if ($Model -or $Profile) { $lm = @{}; if ($Model) { $lm.model = $Model }; if ($Profile) { $lm.profile = $Profile }; $o.laneModel[$lane] = $lm }
            }
            $rid = Add-SupervisorCommand $p 'reload' '' @{}
            $script:laneLastId = $rid
            $pn = Get-PaneName $p $lane
            $msg = "ADDED lane $lane (units $($ids -join ', '), branch $br, effort $eff$(if ($Model) { ", model $Model" })$(if ($Profile) { ", profile $Profile" }))."
            if (-not $NoStart) { $script:laneLastId = Add-SupervisorCommand $p 'start-lane' $pn @{ unit = $ids[0] }; $msg += " QUEUED start of $($ids[0]) in $pn (the supervisor opens the pane and launches it within a poll)." }
            elseif (Test-WavePlan $p) { $msg += ' Not started: the wave starter launches it when a slot is free.' }
            else { $msg += " Not started: this plan has no waves, so start it with: ctl.ps1 -Do start-lane -Pane $lane." }
            return $msg
        }
        'retire-lane' {
            if ($lane -notmatch '^[A-Y]$' -or $running -notcontains $lane) { return "REFUSED: '$Lane' is not a lane that runs in this plan (lanes: $($running -join ', '))." }
            $pn = Get-PaneName $p $lane
            $ps = if ($state.panes.ContainsKey($pn)) { $state.panes[$pn] } else { $null }
            $fg = Get-Foregrounds
            $live = [bool]($fg -and $fg.ContainsKey($pn) -and $fg[$pn] -eq 'node')
            $left = @(Get-DoneUnits $p $lane); $undone = @($p.Lanes[$lane].Units | Where-Object { $left -notcontains $_ })
            if ($live -and $ps -and $ps.unit -and -not $ps.done -and -not $Force) { return "REFUSED: lane $lane is working on $($ps.unit). Let it hand off, or retire it with -Force (it is interrupted, then /exit; what it did not commit stays in its worktree)." }
            $dep = @($running | Where-Object { $_ -ne $lane -and @(@($p.Lanes[$_].StartAfter) | Where-Object { $undone -contains $_ }).Count })
            Save-OverlayLocked { param($o) $o.retired = @(@($o.retired) + $lane | Select-Object -Unique) }
            [void](Add-SupervisorCommand $p 'reload' '' @{})
            $script:laneLastId = Add-SupervisorCommand $p 'retire-lane' $pn @{ force = [bool]$Force }
            $msg = "RETIRED lane ${lane}: its undone units ($(if ($undone.Count) { $undone -join ', ' } else { 'none' })) will not run$(if ($live) { '; its session is ended (/exit) and its pane freed within a minute' } else { '; it has no live session, its pane is freed within a poll' })."
            if ($dep.Count) { $msg += " WARNING: lane(s) $($dep -join ', ') have StartAfter on units of lane ${lane} and would wait for ever: fix their StartAfter in the plan file." }
            return $msg
        }
        'set-model' {
            if ($lane -notmatch '^[A-Y]$' -or $running -notcontains $lane) { return "REFUSED: '$Lane' is not a lane that runs in this plan (lanes: $($running -join ', '))." }
            if (-not $Model -and -not $Profile -and -not $Effort) { return 'REFUSED: set-model needs -Model, -Profile or -Effort.' }
            $left = @(Get-DoneUnits $p $lane); $undone = @($p.Lanes[$lane].Units | Where-Object { $left -notcontains $_ })
            Save-OverlayLocked {
                param($o)
                if ($Model -or $Profile) { $lm = if ($o.laneModel.ContainsKey($lane)) { $o.laneModel[$lane] } else { @{} }; if ($Model) { $lm.model = $Model }; if ($Profile) { $lm.profile = $Profile }; $o.laneModel[$lane] = $lm }
                if ($Effort) { foreach ($u in $undone) { $o.effort[$u] = $Effort } }
            }
            $script:laneLastId = Add-SupervisorCommand $p 'reload' '' @{}
            return "SET lane ${lane}:$(if ($Model) { " model $Model" })$(if ($Profile) { " profile $Profile" })$(if ($Effort) { " effort $Effort for $($undone -join ', ')" }). It applies when the lane's next unit is launched (to switch the running session now: ctl.ps1 -Do restart -Pane $lane, or use -Do move for a profile)."
        }
        'move' {
            if ($lane -notmatch '^[A-Y]$' -or $running -notcontains $lane) { return "REFUSED: '$Lane' is not a lane that runs in this plan (lanes: $($running -join ', '))." }
            if (-not $Profile) { return 'REFUSED: move needs -Profile (main | alt | local): the account or server the lane moves to.' }
            Save-OverlayLocked { param($o) $lm = if ($o.laneModel.ContainsKey($lane)) { $o.laneModel[$lane] } else { @{} }; $lm.profile = $Profile; $o.laneModel[$lane] = $lm }
            [void](Add-SupervisorCommand $p 'reload' '' @{})
            $pn = Get-PaneName $p $lane
            $ps = if ($state.panes.ContainsKey($pn)) { $state.panes[$pn] } else { $null }
            if ($ps -and $ps.unit -and -not $ps.done) {
                $script:laneLastId = Add-SupervisorCommand $p 'restart' $pn @{}
                return "MOVED lane $lane to profile ${Profile}: QUEUED a restart of $($ps.unit) in $pn (its session ends with /exit, then a fresh session starts from the hand-off with the resume prompt)."
            }
            $script:laneLastId = (@(Read-JsonLines (Join-Path $p.Data 'commands.jsonl')) | Select-Object -Last 1).id
            return "SET lane $lane profile $Profile. The lane has no unit in flight, so nothing is restarted; its next launch uses it."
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
    $ro = Get-RunOptions $p
    "Options: autonomy=$($ro.autonomy) away=$($ro.away) sleep=$($ro.sleep) keepAwake=$($ro.keepAwake)$(if ($ro.maxLanes) { " maxLanes=$($ro.maxLanes)" })   (change: ctl.ps1 -Do set-option -Key <k> -Value <v>; list: -Do options)"
    $mf = Read-ModeFile $p
    "Mode: option $($ro.mode), effective $(if ($mf) { $mf.mode } else { 'fast (no mode.json yet)' })$(if ($mf -and @($mf.games).Count) { ' (' + (@($mf.games) -join ', ') + ' running)' })"
    $sf = Join-Path $p.Data 'sleep-status.txt'
    if ($ro.sleep -eq 'on' -and (Test-Path $sf)) { "Sleep: $((Get-Content $sf -Raw).Trim())" }
    $simf = Join-Path $p.Data 'simulate-full-until.txt'
    if (Test-Path $simf) { "TEST: every account is simulated as full until $((Get-Content $simf -Raw).Trim())" }
    $state = Read-State $p
    $st = Get-Statuses; $fg = Get-Foregrounds
    if ($state.paused) { 'PAUSED: every lane (ctl.ps1 -Do resume)' }
    if ($state.retiring -and $state.retiring.Count) { "Retiring: $(@($state.retiring.Keys) -join ', ') (their sessions are being ended)" }
    if (@($p.Retired).Count) { "Retired lanes: $(@($p.Retired) -join ', ')" }
    $wmap = if (Test-Wmux) { (Read-WmuxMap).panes } else { @{} }
    if ($null -eq $fg) { $fg = @{} }          # statuses are files and answer, the session host (Astera or ordo) may not: no live foregrounds then
    if ($null -eq $st) { $(if ($p.Transport -eq 'astera') { '(Astera does not answer from here: no live statuses)' } else { '(ordo does not answer from here: run this from inside an ordo pane to see live statuses)' }); $st = @{}; $fg = @{} }
    $rows = foreach ($lane in $p.LaneOrder) {
        $pane = Get-PaneName $p $lane
        $ps = if ($state.panes.ContainsKey($pane)) { $state.panes[$pane] } else { $null }
        $wt = Get-LaneWaiting $p $state $lane $fg
        if ($wt -and $wt -ne 'eligible') { [pscustomobject]@{ Pane = $pane; Unit = ''; Status = ''; Fg = ''; State = $wt; Quiet = '-' }; continue }
        if (-not $ps) { [pscustomobject]@{ Pane = $pane; Unit = ''; Status = "$($st[$pane])"; Fg = "$($fg[$pane])"; State = $(if ((Get-LaneWaiting $p $state $lane $fg)) { Get-LaneWaiting $p $state $lane $fg } else { 'not seen by the supervisor' }); Quiet = '-' }; continue }
        $bits = @()
        if ($ps.paused) { $bits += 'PAUSED' }
        if ($wmap.ContainsKey($pane) -and "$($wmap[$pane].profile)") { $bits += "profile $($wmap[$pane].profile)" }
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

# Run options (options.json), switched while the plan runs: the supervisor reads them every poll (no restart, no queue).
if ($Do -eq 'options') {
    $cur = Get-RunOptions $p
    foreach ($k in (Get-OptionNames)) { '{0,-17} {1,-6} {2}' -f $k, $cur[$k], (Get-OptionDoc $k) }
    return
}
if ($Do -eq 'set-option') {
    if (-not $Key) { 'REFUSED: set-option needs -Key and -Value (see: ctl.ps1 -Do options).'; exit 1 }
    $r = Set-RunOption $p $Key $Value
    if (-not $r.Ok) { "REFUSED: $($r.Message)"; exit 1 }
    Write-Log $p "OPTION $($r.Message) (ctl)"
    "SET $($r.Message). The supervisor applies it within one poll (5 s)."
    if ($Key -eq 'sleep' -and $r.New -eq 'on') { 'Sleep is on: the PC sleeps when every account is at its limit and nothing works, and wakes after the first reset. While it sleeps the phone cannot reach the manager.' }
    return
}
if ($Do -eq 'simulate-full') {
    # A test: pretend every account is full for -Minutes (default 8) so the sleep chain can be tried without using the real limits up.
    $mm = if ($Minutes -gt 0) { $Minutes } else { 8 }
    (Get-Date).AddMinutes($mm).ToString('o') | Set-Content -Path (Join-Path $p.Data 'simulate-full-until.txt') -Encoding utf8
    "SIMULATING: every account counts as full until $((Get-Date).AddMinutes($mm).ToString('HH:mm')) (launches are held; with option sleep=on the PC sleeps after sleepConfirmMin and wakes at that time + wakeMarginMin). Cancel: ctl.ps1 -Do simulate-off"
    return
}
if ($Do -eq 'simulate-off') { Remove-Item (Join-Path $p.Data 'simulate-full-until.txt') -ErrorAction SilentlyContinue; 'simulation ended'; return }

if ($Do -eq 'mode') {
    if (-not $Value) { 'REFUSED: mode needs -Value auto|fast|light|quiet.'; exit 1 }
    $r = Set-RunOption $p 'mode' $Value
    if (-not $r.Ok) { "REFUSED: $($r.Message)"; exit 1 }
    Write-Log $p "OPTION $($r.Message) (ctl mode)"
    "SET $($r.Message). The supervisor reads it every poll (5 s); what the modes do is in the header of this file."
    return
}
if (@('add-lane', 'retire-lane', 'set-model', 'move') -contains $Do) {
    $r = Invoke-LaneCommand
    $r
    if ("$r" -like 'REFUSED*') { exit 1 }
    $sp = if (Test-Path $p.Pid) { [int]((Get-Content $p.Pid -Raw).Trim()) } else { 0 }
    if (-not (Test-PidAlive $sp)) { 'WARNING: no supervisor process runs; it loads the overlay and the queue when it starts (tools\lanes\super.ps1).' }
    if ($Wait -and $script:laneLastId) {
        $d = Join-Path $p.Data 'commands.done.jsonl'
        for ($i = 0; $i -lt 24; $i++) {
            $x = @(Read-JsonLines $d | Where-Object { $_.id -eq $script:laneLastId }) | Select-Object -Last 1
            if ($x) { "APPLIED: $($x.result)"; break }
            Start-Sleep -Seconds 5
        }
    }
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
$valid = 'unstick', 'reload', 'clear-wait', 'continue', 'set-wait', 'mark-done', 'reopen', 'force-pass', 'lift-hold', 'restart', 'force-handoff', 'nudge', 'send', 'set-unit', 'reset-pane', 'forget-raised', 'set-final', 'start-lane', 'pause', 'resume'
if ($valid -notcontains $Do) { "REFUSED: unknown command '$Do'. Valid: $($valid -join ', '), add-lane, retire-lane, set-model, move, mode, add-unit, remove-unit, move-unit, set-effort, set-note, set-option, options"; exit 1 }
$pn = Resolve-PaneArg $Pane
if ($Do -in 'pause', 'resume') {
    $lanePanes = @($p.LaneOrder | ForEach-Object { Get-PaneName $p $_ })
    if ($pn -and $pn -ne 'all' -and $lanePanes -notcontains $pn) { "REFUSED: '$Pane' is not a lane that runs in this plan (lanes: $($p.LaneOrder -join ', '), or -Pane all)."; exit 1 }
    if ($pn -eq 'all') { $pn = '' }
}
if ($Do -notin 'set-final', 'reload', 'start-lane', 'pause', 'resume') {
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
