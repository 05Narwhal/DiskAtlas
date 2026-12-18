# The lane supervisor: a plain loop, no model. Runs in its own ordo pane "<plan>-super" (start-all opens it).
# Every 15 s it reads `ordo status`, `ordo agents` and the bottom of each lane pane, and:
#   fixes by itself  HANDOFF -> next unit; LANE-DONE -> /clear; all lanes done -> final unit; a dead session
#                    (pane back at the shell) -> relaunch with the resume prompt; API errors -> "continue" with
#                    backoff; usage limit -> wait for the reset, then "continue"; full context -> /compact, then
#                    a resume relaunch; a session idle without hand-off -> one nudge; a dead manager -> relaunch;
#                    low memory -> no launches until RAM is free.
#   raises an event  (events.jsonl, which the manager watches) for what needs judgment or Julian:
#                    permission prompts, raw ASK statuses, launch or command failures, stalls, repeated failures.
# All state is persisted in state.json, so a restart never skips or repeats a hand-off or an event.
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\supervise.ps1 -Plan tools\y3\plan.psd1 [-DryRun] [-Once] [-Plain]
#   ... -Render [-Width 120 -Height 34]   draw one frame of the TUI (tui.ps1) from the files and exit (no ordo needed)
#   ... -Watch                            a live, read-only dashboard (the TUI of a running supervisor, redrawn every 2 s; q or Ctrl+C leaves it)
param([Parameter(Mandatory)][string]$Plan, [switch]$DryRun, [switch]$Once, [switch]$Plain, [switch]$Render, [switch]$Watch, [int]$Width = 0, [int]$Height = 0)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
$ast = [bool](Test-Astera)     # Transport = 'astera': sessions are Astera sessions (see lanes.psm1 "the transport adapter"); Astera itself waits out usage limits, retries API errors and resumes dead sessions
$pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')
$launch = Join-Path $PSScriptRoot 'launch.ps1'
. (Join-Path $PSScriptRoot 'tui.ps1')
if ($Render -or $Watch) {
    [Console]::OutputEncoding = [Text.Encoding]::UTF8
    $esc = [char]27
    if ($Watch) { [Console]::Out.Write("$esc[?1049h$esc[?25l$esc[2J") }
    try {
        do {
            $script:Tui.Lines.Clear()
            $script:Tui.Lines.AddRange([string[]]@(if (Test-Path $p.Log) { Get-Content $p.Log -Tail 300 -Encoding utf8 }))
            if ($Watch) {
                # statuses and which sessions are alive come from the files and Astera, like the running supervisor's own poll
                Update-TuiModel (Read-State $p) (Get-Statuses) (Get-Foregrounds) (Get-FreeMemGB)
                $spid = 0; if (Test-Path $p.Pid) { [void][int]::TryParse((Get-Content $p.Pid -Raw).Trim(), [ref]$spid) }
                $sproc = if ($spid) { Get-Process -Id $spid -ErrorAction SilentlyContinue } else { $null }
                if ($sproc) { $script:Tui.Started = $sproc.StartTime }
                $script:Tui.NextPoll = if (Test-Path $p.Heartbeat) { ([datetime](Get-Content $p.Heartbeat -Raw).Trim()).AddSeconds(5) } else { Get-Date }
            } else { Update-TuiModel (Read-State $p) $null $null (Get-FreeMemGB) }
            $w = if ($Width) { $Width } else { try { [Console]::WindowWidth - 1 } catch { 120 } }
            $h = if ($Height) { $Height } else { try { [Console]::WindowHeight } catch { 34 } }
            $frame = Get-TuiFrame $w $h
            if (-not $Watch) { [Console]::Out.Write(($frame -replace "^$esc\[H", '') + "`n"); break }
            [Console]::Out.Write($frame)
            $quit = $false
            for ($i = 0; $i -lt 40 -and -not $quit; $i++) {
                try { while ([Console]::KeyAvailable) { $k = [Console]::ReadKey($true); if ($k.KeyChar -in 'q', 'Q') { $quit = $true } } } catch { }
                Start-Sleep -Milliseconds 50
            }
            if ($quit) { break }
        } while ($true)
    } finally { if ($Watch) { [Console]::Out.Write("$esc[0m$esc[?25h$esc[?1049l") } }
    exit 0
}
# Timings (min unless named). The plan may override any of them with Supervisor = @{ PollSec = 5; ... } (and ctl.ps1 -Do reload).
$maxResumes = 2
$astMaxResumes = 6       # Astera: a session closed by an account roll is relaunched on its own; more than this in an hour is a loop, not a roll
function Set-Tuning {
    $t = if ($p.Supervisor) { $p.Supervisor } else { @{} }
    $script:poll = if ($t.PollSec) { [int]$t.PollSec } else { 5 }               # was 15: hand-offs and commands are picked up 3x sooner
    $script:idleMin = if ($t.IdleMin) { [double]$t.IdleMin } else { 6 }          # an idle pane is nudged after this long quiet
    $script:stallMin = if ($t.StallMin) { [double]$t.StallMin } else { 45 }
    $script:holdMin = if ($t.HoldMin) { [double]$t.HoldMin } else { 15 }
    $script:bgGraceMin = if ($t.BgGraceMin) { [double]$t.BgGraceMin } else { 4 }      # HANDOFF set, pane idle with only a background task: go ahead after this long
    $script:runGraceMin = if ($t.RunGraceMin) { [double]$t.RunGraceMin } else { 8 }   # HANDOFF set, pane still 'running': interrupt it after this long
    $script:readSec = if ($t.ReadSec) { [int]$t.ReadSec } else { 12 }            # a lane pane is read at most this often for health checks
}
Set-Tuning
# One supervisor per plan: a second one (a relaunch typed into a pane whose supervisor was only busy) exits.
$mutex = $null          # held until this process ends (Enter-LaneLock; the same mutex name this file has always used)
if (-not $DryRun) {
    $mutex = Enter-LaneLock (Get-SupervisorLockName $p)
    if (-not $mutex) {
        $other = if (Test-Path $p.Pid) { (Get-Content $p.Pid -Raw).Trim() } else { '?' }
        Write-Log $p "another supervisor already runs for $($p.Name) (pid $other): this one exits"
        exit 0
    }
    Set-Content -Path $p.Pid -Value $PID
}
$state = Read-State $p
$ordoFails = 0; $lowMemAt = [datetime]::MinValue; $laneErrs = @{}; $script:lastErr = ''
$now = Get-Date

function New-PaneDefaults {
    @{ seen = -1; holds = @{}; doneAt = ''; reopened = $false; lastPass = ''; qlog = ''
       note = ''; noteSince = ''; limitTries = 0; nudgeCount = 0; clearedAt = ''; preClear = ''; clearChecked = $true
       restartFailAt = ''; restartFails = 0; forcePass = $false; forcedDone = $false
       mgrKey = ''; mgrNudges = 0; mgrNudgedAt = ''; mgrHash = ''; mgrHashAt = ''; promptRetryAt = ''
       pending = $null; deadSince = ''; noteKey = ''; hoKey = ''; hoSeenAt = ''; hoInterrupted = $false; hoFalseAt = ''; ignoreBusy = $false
       lastKind = ''; lastKindAt = ''; limitSince = ''; limitNudgeAt = ''
       trustAt = ''; pausedFor = ''; held = $null; switch = $null; acctLogKey = '' }
}
function Get-Ps([string]$pane) {
    if (-not $state.panes.ContainsKey($pane)) {
        $state.panes[$pane] = @{ unit = ''; launchId = 0; launchedAt = (Get-Date).ToString('o'); handled = ''; done = $false
            resumes = @(); nudged = -1; compacted = -1; lastNorm = ''; lastChange = (Get-Date).ToString('o')
            apiTries = 0; waitUntil = ''; waitWhy = ''; raised = @{}; deferSince = '' }
    }
    $ps = $state.panes[$pane]
    $d = New-PaneDefaults
    foreach ($k in $d.Keys) { if (-not $ps.ContainsKey($k)) { $ps[$k] = $d[$k] } }   # state from an older supervisor
    $ps
}
function Beat { if (-not $DryRun) { Set-Content -Path $p.Heartbeat -Value (Get-Date).ToString('o') } }
function Since([string]$iso) { if (-not $iso) { return [timespan]::MaxValue }; (Get-Date) - [datetime]$iso }
function Send([string]$pane, [string]$text) {
    if ($DryRun) { Write-Log $p "[dry] send $pane : $text"; return $true }
    Send-Pane $pane $text
}
function SendCmd([string]$pane, [string]$text) {
    # A slash command (/exit, /clear, /compact). On wmux the input box is emptied first: after an Esc the interrupted prompt returns to the box
    # and a "/exit" typed after it would be submitted as part of a message (probed 2026-12-17). Never typed into a permission or trust dialog.
    if ($DryRun) { Write-Log $p "[dry] send $pane : $text"; return $true }
    if (Send-PaneCommand $pane $text) { return $true }
    Write-Log $p "$pane  $text not sent: the input box could not be emptied, or a dialog is on screen"
    $false
}
function Raise-Once($ps, [string]$key, [string]$kind, [string]$pane, [string]$text, [hashtable]$extra = @{}) {
    $k = "$($ps.launchId)|$key"
    if ($ps.raised.ContainsKey($k)) { return }
    $ps.raised[$k] = $true
    $extra.unit = $ps.unit
    if ($DryRun) { Write-Log $p "[dry] event $kind $pane : $text"; return }
    [void](Add-Event $p $kind $pane $text $extra)
}
function Set-Note($pane, $ps, [string]$text) {
    # What the supervisor is waiting on for this pane, in words: logged when it changes, shown by ctl.ps1 -Status.
    # Counters in a note ("3 of 20 min quiet") change every poll: only a change of the words logs it and restarts its clock.
    $key = $text -replace '\d+', '#'
    if ("$($ps.noteKey)" -ne $key) { $ps.noteKey = $key; $ps.noteSince = (Get-Date).ToString('o'); if ($text) { Write-Log $p "$pane  $text" } }
    $ps.note = $text
}
function Get-PaneHash([string]$tail) {
    $norm = ((($tail -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -Last 15) -join "`n") -replace '\d', ''
    (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($norm))) -Algorithm MD5).Hash.Substring(0, 10)
}
function Bottom([string]$tail, [int]$n = 15) {
    (($tail -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -Last $n) -join "`n"
}
# A lane pane is read at most every $readSec s for the health checks (a poll is 5 s); hand-off checks read fresh (maxAge 0).
$script:paneCache = @{}
function Get-Tail([string]$pane, [int]$lines = 40, [int]$maxAge = -1) {
    if ($maxAge -lt 0) { $maxAge = $script:readSec }
    $c = $script:paneCache[$pane]
    if ($c -and $lines -le $c.lines -and ((Get-Date) - $c.at).TotalSeconds -lt $maxAge) { return $c.text }
    $t = Read-Pane $pane $lines
    $script:paneCache[$pane] = @{ at = Get-Date; lines = $lines; text = $t }
    $t
}

# The plan file or the overlay (phases the manager added through ctl.ps1) changed: load it again without a restart.
$script:planSig = Get-PlanSignature $p
function Sync-Plan([switch]$Force) {
    $sig = Get-PlanSignature $p
    if (-not $Force -and $sig -eq $script:planSig) { return 'unchanged' }
    $script:planSig = $sig                                  # a broken file is not retried every poll: only when it changes again
    try { $np = Import-Plan $p.PlanFile } catch {
        $m = "plan reload FAILED, the old plan stays: $($_.Exception.Message)"
        Write-Log $p $m
        if (-not $DryRun) { [void](Add-Event $p 'failure' '' "The plan file or its overlay does not load ($($_.Exception.Message)). The supervisor keeps the plan it had. Fix the file, or ctl.ps1 -Do remove-unit / add-unit with valid values." @{ unit = '' }) }
        return $m
    }
    $old = Get-PlanUnitsMap $p; $new = Get-PlanUnitsMap $np; $diff = @()
    foreach ($l in @($new.Keys)) {
        $o = @(if ($old.Contains($l)) { $old[$l] -split ',' | Where-Object { $_ } })
        $n = @($new[$l] -split ',' | Where-Object { $_ })
        $add = @($n | Where-Object { $o -notcontains $_ }); $del = @($o | Where-Object { $n -notcontains $_ })
        $mv = (-not $add.Count -and -not $del.Count -and ($o -join ',') -ne ($n -join ','))
        if ($add.Count -or $del.Count -or $mv) { $diff += "$l$(if ($add.Count) { ' +' + ($add -join ',') })$(if ($del.Count) { ' -' + ($del -join ',') })$(if ($mv) { ' reordered' })" }
    }
    $oldLanes = @($p.LaneOrder); $newLanes = @($np.LaneOrder)
    $la = @($newLanes | Where-Object { $oldLanes -notcontains $_ }); $lr = @($oldLanes | Where-Object { $newLanes -notcontains $_ })
    if ($la.Count) { $diff += "lanes added: $($la -join ',')" }
    if ($lr.Count) { $diff += "lanes retired: $($lr -join ',')" }
    $om = ConvertTo-Json -InputObject $p.LaneModel -Compress -Depth 4; $nm = ConvertTo-Json -InputObject $np.LaneModel -Compress -Depth 4
    if ($om -ne $nm) { $diff += "lane models: $nm" }
    $script:p = $np
    Set-Tuning
    $msg = "plan reloaded$(if ($diff.Count) { ': ' + ($diff -join '; ') } else { ' (no change in the units)' })"
    Write-Log $p $msg
    $msg
}

function Start-Launch([string]$pane, [string]$lane, [string]$unit, [bool]$resume, [string]$prof = '') {
    # The session in the pane is gone (or never was): start $unit in it, and note it in the state.
    $ps = Get-Ps $pane
    $ps.pending = $null; $ps.restartFailAt = ''; $ps.restartFails = 0
    if ($ast) {
        # launch.ps1 creates the Astera session (fresh context, profile from pick-profile.ps1, cwd = the lane worktree, title = the pane name).
        if ($DryRun) { Write-Log $p "[dry] launch $pane : $unit$(if ($resume) { ' (resume)' })" }
        else {
            $la = @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $launch, '-Plan', $p.PlanFile, '-Lane', $lane, '-Unit', $unit); if ($resume) { $la += '-Resume' }
            $lo = @(& pwsh @la 2>&1 | ForEach-Object { "$_" })
            if ($LASTEXITCODE -ne 0) {
                $ps.restartFailAt = (Get-Date).ToString('o'); $ps.restartFails = [int]$ps.restartFails + 1; $ps.handled = ''
                Raise-Once $ps "launchfail-$unit-$($ps.restartFails)" 'failure' $pane "Could not start $unit as an Astera session: $((($lo | Select-Object -Last 4) -join ' | ') -replace '\s+', ' '). It is tried again in 3 min. Fix: ctl.ps1 -Do restart -Pane $pane -Unit $unit" @{ tail = ($lo -join "`n") }
                return $false
            }
        }
    } else {
        $cmd = "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane $lane -Unit $unit" + $(if ($resume) { ' -Resume' } else { '' }) + $(if ($prof) { " -Profile $prof" } else { '' })
        [void](Send $pane $cmd)
    }
    if ($resume) { $ps.resumes = @(@($ps.resumes) + (Get-Date).ToString('o')) }
    $ps.unit = $unit; $ps.launchId = [int]$ps.launchId + 1; $ps.launchedAt = (Get-Date).ToString('o'); $ps.done = $false
    $ps.nudged = -1; $ps.compacted = -1; $ps.apiTries = 0; $ps.waitUntil = ''; $ps.lastChange = (Get-Date).ToString('o'); $ps.raised = @{}; $ps.forcedDone = $false
    $ps.holds = @{}; $ps.reopened = $false; $ps.nudgeCount = 0; $ps.limitTries = 0; $ps.note = ''; $ps.forcePass = $false; $ps.clearChecked = $true
    $ps.hoKey = ''; $ps.hoSeenAt = ''; $ps.hoInterrupted = $false; $ps.hoFalseAt = ''; $ps.ignoreBusy = $false; $ps.deadSince = ''
    Write-Log $p "$pane  $unit launched$(if ($resume) { ' (resume)' })"
    $true
}
function Step-Pending([string]$pane, $ps, $fg) {
    # A launch waits for the old session to leave (/exit). Each poll looks once: no blocking wait, so the other lanes, the
    # manager's commands and the heartbeat go on while a session shuts down (it took up to 90 s per launch before).
    $pd = $ps.pending; $age = (Since $pd.since).TotalSeconds
    if ($pd.quiet) {
        # The session leaves for quiet / light mode and nothing starts after it (the lane is paused, Step-Mode starts it again when the mode ends).
        if ($fg[$pane] -eq 'shell') { $ps.pending = $null; Write-Log $p "$pane  session ended: lane paused for $($script:modeSt.Eff) mode"; return }
        if ($DryRun) { return }
        if ($age -gt 20 -and [int]$pd.step -lt 1) { $pd.step = 1; [void](SendCmd $pane '/exit') }
        if ($age -gt 40 -and [int]$pd.step -lt 2) { $pd.step = 2; [void](Stop-PaneTurn $pane) }
        if ($age -gt 46 -and [int]$pd.step -lt 3) { $pd.step = 3; [void](SendCmd $pane '/exit') }
        if ($age -gt 90) { $ps.pending = $null; Write-Log $p "$pane  the session did not leave after /exit, an interrupt and /exit again: the lane stays paused for $($script:modeSt.Eff) mode with its session up" }
        return
    }
    if ($fg[$pane] -eq 'shell') {
        [void](Start-Launch $pane $pd.lane $pd.unit ([bool]$pd.resume) "$($pd.profile)")
        if ($pd.final) { $state.finalStarted = $true }     # set only now: a launch that never starts is tried again
        return
    }
    if ($DryRun) { return }
    if ($age -gt 20 -and [int]$pd.step -lt 1) { $pd.step = 1; [void](SendCmd $pane '/exit') }
    if ($age -gt 40 -and [int]$pd.step -lt 2) { $pd.step = 2; [void](Stop-PaneTurn $pane) }      # a running turn or shell task swallows /exit: interrupt it first
    if ($age -gt 46 -and [int]$pd.step -lt 3) { $pd.step = 3; [void](SendCmd $pane '/exit') }  # the Esc above brings the prompt back into the box: SendCmd empties it first
    if ($age -gt 90) {
        $ps.pending = $null; $ps.restartFailAt = (Get-Date).ToString('o'); $ps.restartFails = [int]$ps.restartFails + 1
        $ps.handled = ''                                    # the hand-off is judged again after the 3 min pause
        Raise-Once $ps "noexit-$($pd.unit)-$($ps.restartFails)" 'failure' $pane "Could not leave the claude session to start $($pd.unit) (/exit, an interrupt, /exit again; try $($ps.restartFails)). Fix: ctl.ps1 -Do restart -Pane $pane -Unit $($pd.unit)" @{ tail = (Bottom "$(Read-Pane $pane 25)" 12) }
        return
    }
    Set-Note $pane $ps "leaving the session to start $($pd.unit) ($([int]$age) s)"
}
function Step-Retiring($fg) {
    # A retired lane (ctl.ps1 -Do retire-lane, which also took it out of the plan): end its session with the /exit ladder (one look per poll,
    # like Step-Pending), then free its pane (the slot goes back to the layout; the shell stays for the next lane) and forget its state.
    if (-not $state.ContainsKey('retiring') -or -not $state.retiring) { return }
    foreach ($pane in @($state.retiring.Keys)) {
        $rt = $state.retiring[$pane]; $age = (Since $rt.since).TotalSeconds
        $here = $fg.ContainsKey($pane)
        if (-not $here -or $fg[$pane] -eq 'shell') {
            if ($DryRun) { Write-Log $p "[dry] $pane  would be freed (retired)"; continue }
            if ($here -and (Test-Wmux)) { [void](Set-WmuxTitle $pane "[$($p.Name.ToUpper())] free"); Remove-WmuxPane $pane }
            $state.panes.Remove($pane); $state.retiring.Remove($pane)
            Write-Log $p "$pane  retired: its session has ended$(if ($here -and (Test-Wmux)) { ', the pane is free' })"
            continue
        }
        if ($DryRun) { continue }
        if ([int]$rt.step -lt 1) { $rt.step = 1; if ($rt.force) { [void](Stop-PaneTurn $pane); Start-Sleep -Milliseconds 1500 }; [void](SendCmd $pane '/exit') }
        elseif ($age -gt 20 -and [int]$rt.step -lt 2) { $rt.step = 2; [void](Stop-PaneTurn $pane); Start-Sleep -Milliseconds 1500; [void](SendCmd $pane '/exit') }
        elseif ($age -gt 90 -and -not $rt.failed) {
            $rt.failed = $true
            [void](Add-Event $p 'failure' $pane "The session of the retired lane in $pane did not leave after /exit, an interrupt and /exit again. It keeps its pane until it does. Fix: pane.ps1 -Plan $($p.PlanFile) -Pane $pane -Interrupt, then -Send /exit" @{ unit = '' })
        }
    }
}
# ---- accounts, Qwen and pauses on wmux (step 4; WMUX-PLAN.md section 3 and "Julian's decisions after 3b") ----
# Every launch picks its account in Restart-Unit (Select-LaneProfile). This part moves a RUNNING lane whose account is full:
#  1. the lane's account reaches plan.Accounts.SwitchAtPercent (95 %, either window) or its limit banner shows (Set-ProfileLimit);
#  2. below the limit the lane is asked once to write its progress entry and commit; then, when its turn has ended (30 s idle) or after 5 min
#     (a limit that is already hit skips the ask: the lane cannot write anything, so the last committed entry is what carries on), the session is
#     closed with the /exit ladder and a FRESH session starts from the hand-off on the account Select-LaneProfile names (launch.ps1 -Resume: the
#     resume prompt plus the lane's last progress entry; never --resume or --continue);
#  3. nowhere to go (every account full, and the unit is not tagged runner / tests / tester): the lane is paused, ps.held keeps the launch, and
#     the PC sleeps through the wait when the run was started with -Sleep (Step-Sleep reads Get-AccountsFullUntil); the lane starts again by itself.
# The effective mode (fast | light | quiet), decided by Step-Mode from the run option `mode` and quiet.json (lanes.psm1, "quiet mode").
$script:modeSt = @{ Eff = 'fast'; SeenAt = (Get-Date); Games = @{ Quiet = @(); Light = @() }; At = [datetime]::MinValue; Applied = ''; StopDone = $false; EnteredAt = (Get-Date); Loaded = $false; FileDone = $false }
$script:llama = @{ At = [datetime]::MinValue; Ok = $false; StartAt = [datetime]::MinValue; Said = '' }
function Get-LlamaOk([bool]$need) {
    # Is the local server up? Cached 20 s. In quiet mode it counts as down (it is being stopped, or is already, and Qwen work must not be sent to
    # it). It is started here only in fast mode: a 9 GB model must not load while a game runs, so in light mode it is only reported.
    $l = $script:llama; $mode = $script:modeSt.Eff
    if ($mode -eq 'quiet') { return $false }
    if ((Since $l.At).TotalSeconds -gt 20) { $l.Ok = [bool](Test-LlamaHealthy); $l.At = Get-Date }
    if (-not $l.Ok -and $need -and -not $DryRun) {
        if ($mode -eq 'fast' -and (Since $l.StartAt).TotalMinutes -gt 5) {
            $l.StartAt = Get-Date
            Start-Process pwsh -WindowStyle Hidden -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $PSScriptRoot 'llama-start.ps1'))
            Write-Log $p 'local server (llama-server) is not running: llama-start.ps1 started (mode fast)'
        } elseif ($mode -ne 'fast' -and $l.Said -ne $mode) {
            $l.Said = $mode; Write-Log $p "local server (llama-server) is not running and work for Qwen is waiting: it is not started in $mode mode (llama-start.ps1 starts it by hand)"
        }
    }
    $l.Ok
}
function Stop-LlamaServer {
    # llama-stop.ps1 in-process (its pid file, never by name). LANES_LLAMA_STOP_DRY: tests only log. The 20 s cache is reset so nothing is routed to the dead server.
    if ($env:LANES_LLAMA_STOP_DRY) { Write-Log $p 'quiet mode: the local server would be stopped (LANES_LLAMA_STOP_DRY)'; return }
    $out = @(& (Join-Path $PSScriptRoot 'llama-stop.ps1') 2>&1 | ForEach-Object { "$_" })
    $script:llama.Ok = $false; $script:llama.At = Get-Date
    Write-Log $p "quiet mode: local server: $(($out | Select-Object -Last 2) -join ' | ')"
}
function Test-HoldNow([string]$unit, [string]$profile) {
    # A unit that may not run in the current mode (Test-QuietHold), plus: in light mode a local-profile unit waits for a server that is down
    # (light does not load the model, and a stop in an earlier quiet period leaves it down).
    $mode = $script:modeSt.Eff
    if (Test-QuietHold $p $mode $unit $profile) { return $true }
    ($mode -eq 'light' -and (Test-LocalProfile $profile) -and -not (Get-LlamaOk $false))
}
function Test-LocalSlotFree([string]$pane) {
    # Fewer lanes run on the local profile than the server has slots (llama.json Parallel; each slot is one lane's whole context).
    $n = 0; $loc = Get-LocalProfileName; if (-not $loc) { return $false }
    foreach ($l in $p.LaneOrder) {
        $pn = Get-PaneName $p $l
        if ($pn -ne $pane -and (Get-PaneProfile $pn) -eq $loc -and (Test-WmuxRunning $pn)) { $n++ }
    }
    $n -lt [int](Get-LlamaConfig).Parallel
}
function Step-Accounts($st, $fg) {
    if (-not (Test-Wmux)) { return }
    $pr = Get-LaneProfiles; if (-not $pr) { return }
    foreach ($lane in $p.LaneOrder) {
        $pane = Get-PaneName $p $lane
        try {
            $ps = Get-Ps $pane
            if ($ps.pausedFor -and -not $ps.paused) { $ps.pausedFor = ''; $ps.held = $null }          # resumed by ctl: the lane is not waiting for an account any more
            # A lane paused for lack of an account: go on as soon as one can take its (held) launch. Not tied to a live pane: the launch opens it.
            if ($ps.pausedFor -eq 'accounts') {
                if ($state.paused -or $ps.pending) { continue }
                $h = if ($ps.held) { $ps.held } else { @{ lane = $lane; unit = "$($ps.unit)"; resume = $true } }
                if (-not $h.unit) { continue }
                $sel = Select-LaneProfile $p $lane "$($h.unit)" (Test-LocalSlotFree $pane) (Get-LlamaOk (Test-LocalEligible $p "$($h.unit)"))
                if (-not $sel.Profile) { Set-Note $pane $ps "waiting for an account$(if ($sel.Until) { ' until ' + $sel.Until.ToString('HH:mm') }): $($sel.Reason)"; continue }
                Write-Log $p "$pane  an account is free ($($sel.Profile)): lane $lane continues with $($h.unit) as a fresh session"
                $ps.paused = $false; $ps.pausedFor = ''; $ps.held = $null; $ps.switch = $null
                $cur = "$($st[$pane])".Trim(); $oldId = [int]$ps.launchId
                if (Restart-Unit $pane $lane "$($h.unit)" ([bool]$h.resume) $fg) { $ps.handled = "$cur|$oldId" }      # the same marker the ctl restart sets: a hand-off is not launched twice
                continue
            }
            if (-not $fg.ContainsKey($pane) -or $fg[$pane] -ne 'node') { continue }
            if ($ps.done -or $ps.paused -or $state.paused -or $ps.pending) { continue }
            if ("$($st[$pane])" -match '^(HANDOFF|LANE-DONE|PAUSED)') { continue }                       # the hand-off launch selects the account itself
            $unit = "$($ps.unit)"; if (-not $unit) { continue }
            $cur = Get-PaneProfile $pane
            if (-not $cur) { $cur = "$($pr.source)" }          # started with no -Profile (by hand): it runs on the shell's account, which is the source profile (~/.claude) unless the shell was set otherwise
            if (-not $cur -or -not $pr.profiles.ContainsKey($cur) -or $pr.profiles[$cur].kind -ne 'claude') { continue }     # a local lane has no account to leave
            $cs = Get-ProfileState $p $cur
            if (-not $cs.Full) { if ($ps.switch) { Write-Log $p "$pane  $cur has room again: the switch is cancelled"; $ps.switch = $null }; continue }
            $sel = Select-LaneProfile $p $lane $unit (Test-LocalSlotFree $pane) (Get-LlamaOk (Test-LocalEligible $p $unit))
            if (-not $sel.Profile) {
                if ($sel.Local) { Set-Note $pane $ps "account $cur is full ($($cs.Why)); the move to Qwen waits: $($sel.Reason)"; continue }
                # Nowhere to go. The running turn goes on (it ends by itself at the limit); from now on nothing is nudged, handed off or restarted.
                $ps.paused = $true; $ps.pausedFor = 'accounts'; $ps.held = @{ lane = $lane; unit = $unit; resume = $true }
                $when = if ($sel.Until) { " until $($sel.Until.ToString('HH:mm'))" } else { '' }
                Write-Log $p "$pane  account $cur is full ($($cs.Why)) and $($sel.Reason)${when}: lane $lane is paused"
                Raise-Once $ps "acctpause-$unit-$(if ($sel.Until) { $sel.Until.ToString('MMddHHmm') })" 'info' $pane "Lane $lane is paused: $($sel.Reason)$when. It starts again by itself (a fresh session from its hand-off) when an account frees up." @{}
                continue
            }
            $hit = ($ps.lastKind -eq 'limit')
            if (-not $hit) {
                if (-not $ps.switch) {
                    $ps.switch = @{ since = (Get-Date).ToString('o'); to = $sel.Profile; from = $cur }
                    [void](Send $pane "[supervisor] This account is at its limit ($($cs.Why)). In a few minutes this session ends and unit $unit starts again as a FRESH session on another account, from your progress file. Finish the step you are on, update your progress entry for $unit (what is done, what is next, the Open block), commit it, then stop. Do not start anything large, and do not ask Julian.")
                    Write-Log $p "$pane  account $cur is full ($($cs.Why)): the lane is asked to write its progress entry; then it restarts on $($sel.Profile) ($($sel.Reason))"
                    Set-Note $pane $ps "account $cur is full: writing the progress entry, then a fresh session on $($sel.Profile)"
                    continue
                }
                $age = (Since $ps.switch.since).TotalMinutes
                $quietEnd = (@('idle', 'background') -contains $ps.lastKind) -and (Since $ps.lastChange).TotalSeconds -gt 30
                if (-not $quietEnd -and $age -lt 5) { continue }
            }
            Write-Log $p "$pane  switching lane $lane from $cur to $($sel.Profile): $($sel.Reason)$(if ($hit) { ' (the limit banner is on screen)' } elseif ($ps.switch -and (Since $ps.switch.since).TotalMinutes -ge 5) { ' (5 min after the ask)' })"
            if (Restart-Unit $pane $lane $unit $true $fg) { $ps.switch = $null }       # not started (memory, a failed exit): tried again at the next poll
        } catch {
            $m = "ERROR in the account check of ${pane}: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)"
            if ($script:lastErr -ne $m) { $script:lastErr = $m; Write-Log $p $m }
        }
    }
}
# ---- quiet mode (step 5; WMUX-PLAN.md section 6 "Modes") ----
# Every poll: the games on quiet.json's lists (looked up every 10 s) and the run option `mode` give the effective mode (Update-ModeState: heavier at once,
# lighter after LeaveMinutes). A change is logged, written to <Data>\mode.json (launch.ps1 reads it), put to the manager as an info event, and then:
#  - the lanes' trees go to BelowNormal (back to Normal in fast mode); cargo's job cap reaches only sessions launched afterwards (launch.ps1);
#  - quiet: the Qwen lanes and the tester units are asked out with the /exit ladder and paused (pausedFor 'quiet', the launch kept in ps.held), and the
#    local server is stopped once they are out (or after 90 s); light: only the tester units pause;
#  - leaving the mode: a lane paused for it starts again, by itself, as a fresh session (Restart-Unit), unless `ctl pause` holds it.
# A running Qwen turn ends with an API error when the server stops; the lane's last committed progress entry carries on.
function Step-Mode($st, $fg, $opts) {
    $ms = $script:modeSt; $cfg = Get-QuietConfig
    if (-not $ms.Loaded) {
        $ms.Loaded = $true; $m = Read-ModeFile $p                              # a restarted supervisor goes on from the mode on disk, not from fast
        if ($m -and "$($m.mode)" -in 'fast', 'light', 'quiet') {
            $ms.Eff = "$($m.mode)"; try { $ms.SeenAt = [datetime]$m.seenAt } catch { }
            if ($ms.Eff -ne 'fast') { $ms.Applied = 'loaded' }                  # lanes may still be lowered by the supervisor before: the first poll sets or restores them
        }
    }
    if (((Get-Date) - $ms.At).TotalSeconds -ge 10) { $ms.Games = Get-GameMatches $cfg; $ms.At = Get-Date }
    $names = @($ms.Games.Quiet) + @($ms.Games.Light)
    $old = $ms.Eff
    $changed = Update-ModeState $ms "$($opts.mode)" (Resolve-ModeTarget $ms.Games) (Get-Date) ([int]$cfg.LeaveMinutes)
    if ($changed -or -not $ms.FileDone) {
        $ms.FileDone = $true
        if (-not $DryRun) { Write-ModeFile $p $ms.Eff $ms.SeenAt $names $cfg }
    }
    if ($changed) {
        $ms.EnteredAt = Get-Date; $ms.StopDone = $false
        $why = if ($opts.mode -ne 'auto') { "the mode option is $($opts.mode)" } elseif ($names.Count) { "running: $($names -join ', ')" } else { "no listed game has run for $($cfg.LeaveMinutes) min" }
        Write-Log $p "mode: $old -> $($ms.Eff) ($why)"
        $txt = switch ($ms.Eff) {
            'quiet' { "Quiet mode ($why): lanes at BelowNormal and cargo -j$($cfg.QuietJobs) for new sessions, the local server stops, the Qwen and tester lanes pause. They start again by themselves (fresh sessions) $($cfg.LeaveMinutes) min after the game ends." }
            'light' { "Light mode ($why): lanes at BelowNormal and cargo -j$($cfg.LightJobs) for new sessions, tester lanes pause, the local server stays." }
            default { "Back to fast mode ($why): normal priority, paused lanes start again as fresh sessions." }
        }
        if (-not $DryRun) { [void](Add-Event $p 'info' '' $txt @{}) }
    }
    if ($ms.Applied -ne $ms.Eff) {
        if (-not $DryRun) {
            $roots = @(Get-LaneRoots $p)
            $n = if ($ms.Eff -eq 'fast') { if ($ms.Applied) { Set-TreePriority $roots 'Normal' } else { 0 } } else { Set-TreePriority $roots 'BelowNormal' }
            if ($n) { Write-Log $p "mode $($ms.Eff): $n process(es) of $($roots.Count) lane tree(s) set to $(if ($ms.Eff -eq 'fast') { 'Normal' } else { 'BelowNormal' })" }
        }
        $ms.Applied = $ms.Eff
    }
    if ($DryRun) { return }
    $anyOut = $false                                                          # a session that must leave for this mode is still up
    foreach ($lane in $p.LaneOrder) {
        $pane = Get-PaneName $p $lane
        if (-not $fg.ContainsKey($pane)) { continue }
        $ps = Get-Ps $pane
        try {
            if ($ps.pausedFor -eq 'quiet') {
                if (-not $ps.paused) { $ps.pausedFor = ''; $ps.held = $null; continue }          # resumed by ctl
                if ($ps.pending) { Step-Pending $pane $ps $fg; if ($ps.pending) { $anyOut = $true }; continue }
                $h = $ps.held; if (-not $h -or -not $h.unit) { continue }
                if (Test-HoldNow "$($h.unit)" (Get-PaneProfile $pane)) { Set-Note $pane $ps "paused for $($ms.Eff) mode ($($h.unit) waits)"; continue }
                if ($state.paused) { continue }
                Write-Log $p "$pane  $($ms.Eff) mode: lane $lane continues with $($h.unit) as a fresh session"
                $ps.paused = $false; $ps.pausedFor = ''; $ps.held = $null; Set-Note $pane $ps ''
                $cur = "$($st[$pane])".Trim(); $oldId = [int]$ps.launchId
                if (Restart-Unit $pane $lane "$($h.unit)" $true $fg) { $ps.handled = "$cur|$oldId" }
                continue
            }
            if ($ps.paused -or $state.paused -or $ps.done -or $ps.pending -or $fg[$pane] -ne 'node') { continue }
            $unit = "$($ps.unit)"; if (-not $unit) { continue }
            if (-not (Test-HoldNow $unit (Get-PaneProfile $pane))) { continue }
            $ps.paused = $true; $ps.pausedFor = 'quiet'; $ps.held = @{ lane = $lane; unit = $unit; resume = $true }
            [void](SendCmd $pane '/exit')
            $ps.pending = @{ lane = $lane; unit = $unit; resume = $true; since = (Get-Date).ToString('o'); step = 0; profile = ''; quiet = $true }
            $anyOut = $true
            Write-Log $p "$pane  $($ms.Eff) mode: lane $lane ($unit) leaves its session and is paused"
        } catch {
            $m = "ERROR in the mode check of ${pane}: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)"
            if ($script:lastErr -ne $m) { $script:lastErr = $m; Write-Log $p $m }
        }
    }
    if ($ms.Eff -eq 'quiet' -and -not $ms.StopDone -and (-not $anyOut -or ((Get-Date) - $ms.EnteredAt).TotalSeconds -gt 90)) {
        $ms.StopDone = $true; Stop-LlamaServer
    }
}
$script:heldLogged = ''
function Test-AccountsHeld([string]$what) {
    # $true while every Astera account is at its limit (pick-profile.ps1 -FullUntil): nothing is launched until the first one frees up, because a session
    # started now dies at once and Astera has no account to roll it to. Logged once per hold, not on every poll. Fails open (see Get-AccountsFullUntil).
    $until = Get-AccountsFullUntil $p
    if (-not $until) { $script:heldLogged = ''; return $false }
    $key = $until.ToString('MMddHHmm')
    if ($script:heldLogged -ne $key) { $script:heldLogged = $key; Write-Log $p "$what  launch held: every account is at its limit until $($until.ToString('HH:mm')) (local); nothing is started before then" }
    $true
}
function Restart-Unit([string]$pane, [string]$lane, [string]$unit, [bool]$resume, $fg) {
    # $true when the launch of $unit has started: sent at once when the pane is at the shell, else after the old session
    # exits (Step-Pending, next polls). $false when it must be tried again later (memory, a failed exit, no pane).
    $ps = Get-Ps $pane
    if ($ps.pending) { return $true }                      # already on its way
    # A failed /exit is not retried every poll.
    if ($ps.restartFailAt -and (Since $ps.restartFailAt).TotalMinutes -lt 3) { return $false }
    $prof = ''
    if (Test-Wmux) {
        # Every launch picks its account here (Select-LaneProfile): the lane's own, else another Claude account, else Qwen for a unit tagged
        # runner / tests / tester. Nowhere: the lane is paused (the launch is kept in ps.held) and Step-Accounts starts it when an account frees up.
        $sel = Select-LaneProfile $p $lane $unit (Test-LocalSlotFree $pane) (Get-LlamaOk (Test-LocalEligible $p $unit))
        if (-not $sel.Profile) {
            $ps.held = @{ lane = $lane; unit = $unit; resume = $resume }
            if ($sel.Local) { Set-Note $pane $ps "launch of $unit waits: $($sel.Reason)"; return $false }       # transient: tried again at the next poll
            if (-not $ps.paused) {
                $ps.paused = $true; $ps.pausedFor = 'accounts'
                $when = if ($sel.Until) { " until $($sel.Until.ToString('HH:mm'))" } else { '' }
                Write-Log $p "$pane  $unit not launched, lane paused: $($sel.Reason)$when"
                Raise-Once $ps "acctpause-$unit-$(if ($sel.Until) { $sel.Until.ToString('MMddHHmm') })" 'info' $pane "Lane $lane is paused: $($sel.Reason)$when. It starts again by itself (a fresh session) when an account frees up." @{}
            }
            return $false
        }
        $prof = $sel.Profile
        if (Test-HoldNow $unit $prof) {
            # A tester unit in light / quiet mode, or a Qwen unit in quiet mode: not launched; Step-Mode starts it again when the mode allows it.
            $ps.held = @{ lane = $lane; unit = $unit; resume = $resume }
            if (-not $ps.paused) { $ps.paused = $true; $ps.pausedFor = 'quiet'; Write-Log $p "$pane  $unit not launched, lane paused: $($script:modeSt.Eff) mode" }
            return $false
        }
        if ($ps.held) { $ps.held = $null }
    }
    elseif (Test-AccountsHeld "$pane  $unit") { return $false }
    if ((Get-FreeMemGB -Fresh) -lt $p.MinFreeGB) {
        if (-not $ps.deferSince) { $ps.deferSince = (Get-Date).ToString('o'); Write-Log $p "$pane  $unit deferred: low memory" }
        elseif ((Since $ps.deferSince).TotalMinutes -gt 15) { Raise-Once $ps "lowmem-$unit" 'info' $pane "Launch of $unit waits for free memory ($(Get-FreeMemGB) GB free, $($p.MinFreeGB) needed)" @{ push = $true } }
        return $false
    }
    $ps.deferSince = ''
    # The pane may not be open (a -Resume run skips finished lanes, and the final unit runs in one of their panes).
    if ($fg -and -not $fg.ContainsKey($pane) -and -not $DryRun -and -not $ast) {
        if (Test-Wmux) { try { [void](Open-WmuxPane $p $pane) } catch { Write-Log $p "$pane  wmux could not open the pane: $($_.Exception.Message)" } }
        else { & ordo spawn --name $pane --cwd $p.Repo 2>&1 | Out-Null }
        Start-Sleep -Seconds 5; Beat
        $f2 = Get-Foregrounds
        if (-not $f2 -or -not $f2.ContainsKey($pane)) { Raise-Once $ps "nopane-$unit" 'failure' $pane "Could not open the pane $pane to start $unit"; return $false }
        Write-Log $p "$pane  opened (it was not open) to start $unit"
    }
    if ($fg -and $fg[$pane] -eq 'node') {
        [void](SendCmd $pane '/exit')
        $ps.pending = @{ lane = $lane; unit = $unit; resume = $resume; since = (Get-Date).ToString('o'); step = 0; profile = $prof }
        Write-Log $p "$pane  leaving the session to start $unit$(if ($prof) { " on $prof" })"
        return $true
    }
    Start-Launch $pane $lane $unit $resume $prof
}

function Step-Manager($fg) {
    # Astera: the manager is a session like the lanes, and this is "smart debugging of the main manager".
    #  not alive            -> recreated with a resume prompt (read the event ledger, carry on), at most 3 an hour
    #  alive, idle, an open event older than 10 min -> a short nudge naming the event ids (every 5 min)
    #  the same nudge twice and the same events still open, the manager idle again -> a 'manager-stuck' event, /exit, and the next poll recreates it
    # Not judged while it runs a turn or shows a dialog (a question to Julian, a permission prompt): then it is working or waiting for him.
    $mp = Get-PaneName $p 'MGR'; $mps = Get-Ps $mp
    $alive = $fg.ContainsKey($mp) -and $fg[$mp] -eq 'node'
    if (-not $alive) {
        $recent = @($mps.resumes | Where-Object { (Since $_).TotalHours -lt 1 }).Count
        if ((Since $mps.launchedAt).TotalMinutes -lt 3) { return }                       # a launch is on its way (it takes a while to boot)
        if ($recent -ge 5) { Raise-Once $mps 'mgrdead' 'failure' $mp 'The manager session is not alive and was recreated 5 times within an hour; not again. Start it: pwsh -File tools\lanes-next\launch.ps1 -Plan <plan> -Lane MGR -Resume' @{ push = $true }; return }
        if ($DryRun) { Write-Log $p "[dry] manager recreated"; return }
        if (Test-Grace) { return }                                                      # just woken: Astera may not list the session yet
        if (Test-AccountsHeld "$mp  manager") { return }
        [void](Start-ManagerProcess $p -Resume)
        $mps.resumes = @(@($mps.resumes) + (Get-Date).ToString('o')); $mps.launchedAt = (Get-Date).ToString('o'); $mps.launchId = [int]$mps.launchId + 1
        $mps.mgrKey = ''; $mps.mgrNudges = 0; $mps.mgrNudgedAt = ''
        Write-Log $p "$mp  manager not alive: recreated with the resume prompt"
        return
    }
    # Alive but it never took its prompt (launch.ps1 writes manager-prompt.ok once the prompt is confirmed; the 2026-12-15 rehearsal's
    # manager sat idle with nothing to do): send just the prompt again, at most every 6 minutes (the launch's own retries take ~4).
    $okFile = Join-Path $p.Data 'manager-prompt.ok'
    # Judged only from launch.ps1's own stamp (manager-launched.txt): the state's launchedAt can be days old (a restored state.json.good
    # made the supervisor resend the prompt one second after it started, 2026-12-15, racing the real launch).
    $stampFile = Join-Path $p.Data 'manager-launched.txt'
    $launchedAt = if (Test-Path $stampFile) { (Get-Content $stampFile -Raw).Trim() } else { '' }
    if ($launchedAt -and -not (Test-Path $okFile) -and (Since $launchedAt).TotalMinutes -ge 6 -and (Since $mps.promptRetryAt).TotalMinutes -ge 6) {
        if ($DryRun) { Write-Log $p "[dry] manager prompt sent again"; return }
        [void](Start-ManagerProcess $p -PromptOnly)
        $mps.promptRetryAt = (Get-Date).ToString('o')
        Write-Log $p "$mp  manager is alive but never took its prompt: sending it again"
        return
    }
    $tail = Get-Tail $mp 40 20
    if ($null -eq $tail) { return }
    if (Step-AccountDialog $mp $mps $tail) { return }
    $b = Bottom $tail 15
    $bn = $b -replace '\d', ''
    if ($bn -ne $mps.mgrHash) { $mps.mgrHash = $bn; $mps.mgrHashAt = (Get-Date).ToString('o') }
    $kind = Get-PaneKind $tail $pat
    $dialog = ($kind -eq 'permission') -or ($b -match $pat.ManagerDialog)
    # An event the manager has already put to Julian (answer.ps1 -Relayed) waits for him, not for the manager: no nudge, no recreate for it.
    $relayed = Get-RelayedIds $p
    $old = @(Get-OpenEvents $p | Where-Object { $_.kind -ne 'info' -and -not $relayed.ContainsKey("$($_.id)") -and $_.time -and ((Get-Date) - [datetime]$_.time).TotalMinutes -gt 10 })
    if (-not $old.Count -or $kind -eq 'running' -or $dialog -or (Since $mps.mgrHashAt).TotalMinutes -lt 2) {
        if (-not $old.Count -or $kind -eq 'running' -or $dialog) { $mps.mgrKey = ''; $mps.mgrNudges = 0; $mps.mgrNudgedAt = '' }
        return
    }
    $ids = @($old | ForEach-Object { $_.id } | Sort-Object)
    $key = $ids -join ','
    if ($mps.mgrKey -ne $key) { $mps.mgrKey = $key; $mps.mgrNudges = 0; $mps.mgrNudgedAt = '' }
    # The nudge itself changes the pane (its text is echoed), so "no change" is: the same events are still open and the manager is idle again.
    if ($mps.mgrNudgedAt -and (Since $mps.mgrNudgedAt).TotalMinutes -lt 5) { return }
    if ([int]$mps.mgrNudges -ge 2) {
        Raise-Once $mps "mgrstuck-$key" 'manager-stuck' $mp "The manager did not react to $($mps.mgrNudges) nudges about open event(s) $($ids -join ', ') (pane unchanged). The supervisor sent /exit and recreates it with the resume prompt." @{ push = $true; unit = '' }
        [void](Send $mp '/exit')
        $mps.mgrKey = ''; $mps.mgrNudges = 0; $mps.mgrNudgedAt = ''
        return
    }
    $shown = ($ids | Select-Object -First 6) -join ', '; if ($ids.Count -gt 6) { $shown += " (+$($ids.Count - 6) more)" }
    [void](Send $mp "[supervisor] Open event(s) older than 10 min and nobody has handled them: $shown. Run answer.ps1 -Open, then handle each as manager.md says (relay Julian's to him, fix the failures).")
    $mps.mgrNudges = [int]$mps.mgrNudges + 1; $mps.mgrNudgedAt = (Get-Date).ToString('o')
    Write-Log $p "$mp  manager idle with open event(s) ${shown}: nudge $($mps.mgrNudges)"
}

function Step-AccountDialog([string]$pane, $ps, [string]$tail) {
    # The net under roll-rescue.ps1: a LIVE session that shows "This session belongs to another account" (a roll the rescuer missed, or one that
    # happened while it was down) is closed here, by Exit (Invoke-AccountDialogRescue), so the unit starts again in a clear session on the next
    # poll. Never "Copy ... and continue": that carries the whole context over (Julian, 2026-12-16). $true when the dialog is on screen.
    if (-not $ast -or -not (Get-AccountDialog $tail)) { return $false }
    if ($DryRun -or (Since $ps.dialogAt).TotalSeconds -lt 20) { return $true }
    $ps.dialogAt = (Get-Date).ToString('o')
    $s = Find-AsteraSession $pane
    if ($s -and $s.alive) { $r = Invoke-AccountDialogRescue "$($s.id)"; Write-Log $p "$pane  the account dialog was on screen: closed it ($r); the unit starts again in a clear session" }
    $true
}
$script:rescueTry = ''
function Ensure-Rescuer {
    # roll-rescue.ps1 answers the account dialog of a rolled session within seconds (this loop polls every 5 s and reads panes every 12 s: too slow).
    # Kept alive from here like the guardian; not once the plan is complete.
    if ($DryRun -or (Test-Path (Join-Path $p.Data 'plan-complete.txt'))) { return }
    $rp = Join-Path $p.Data 'rescue.pid'; $n = 0
    if ((Test-Path $rp) -and [int]::TryParse((Get-Content $rp -Raw).Trim(), [ref]$n) -and (Test-PidAlive $n)) { return }
    if ((Since $script:rescueTry).TotalSeconds -lt 60) { return }
    $script:rescueTry = (Get-Date).ToString('o')
    $g = Start-RescueProcess $p
    Write-Log $p "supervisor  the roll rescuer was not running: started it (pid $($g.Id))"
}
$script:guardTry = ''
function Ensure-Guardian {
    # The guardian (guardian.ps1) restarts this supervisor if it dies; this keeps the guardian alive, so each watches the other.
    # Not once the plan is complete (the guardian ended itself and wrote plan-complete.txt).
    if ($DryRun -or (Test-Path (Join-Path $p.Data 'plan-complete.txt'))) { return }
    $gp = Join-Path $p.Data 'guardian.pid'; $n = 0
    if ((Test-Path $gp) -and [int]::TryParse((Get-Content $gp -Raw).Trim(), [ref]$n) -and (Test-PidAlive $n)) { return }
    if ((Since $script:guardTry).TotalSeconds -lt 60) { return }
    $script:guardTry = (Get-Date).ToString('o')
    $g = Start-GuardianProcess $p
    Write-Log $p "supervisor  the guardian was not running: started it (pid $($g.Id))"
}
function Get-FirstUndone([string]$lane) {
    $done = @(Get-DoneUnits $p $lane)
    @($p.Lanes[$lane].Units) | Where-Object { $done -notcontains $_ } | Select-Object -First 1
}
function Start-WaveLane($fg) {
    # One lane per poll. A lane with every unit already having a progress entry is left alone (a -Resume skipped it).
    if (-not (Test-WavePlan $p) -or $state.paused) { return }
    foreach ($l in $p.LaneOrder) {
        if ((Get-LaneWaiting $p $state $l $fg) -ne 'eligible') { continue }
        if ((Get-Ps (Get-PaneName $p $l)).paused) { continue }
        $unit = Get-FirstUndone $l
        if (-not $unit) { continue }
        $pane = Get-PaneName $p $l
        if (Restart-Unit $pane $l $unit $false $fg) {
            $after = @($p.Lanes[$l].StartAfter) | Where-Object { $_ }
            [void](Add-Event $p 'info' $pane "lane-started $l (slot free$(if ($after) { ', after ' + ($after -join ',') })): $unit" @{ unit = $unit })
        }
        return                                                  # the next lane on the next poll (staggered; the memory check applies)
    }
}

function Hold($pane, $ps, [string]$check, [string]$key, [string]$laneMsg, [string]$eventText, [string[]]$options) {
    # One reason a hand-off waits. The lane gets $laneMsg once (when given). Julian gets a 'decide' event (marked
    # gate) at once when there is no lane message, else after $holdMin min. An answer starting with Proceed,
    # Accept or Move lifts the hold for this key; any other answer (Fix now, Wait) went to the lane, and the hold
    # waits for the key to change (the lane's fix), asking again after $holdMin min. Returns 'lifted:<answer>' or 'hold'.
    if (-not $ps.holds.ContainsKey($check) -or $ps.holds[$check].key -ne $key) {
        $ps.holds[$check] = @{ key = $key; since = (Get-Date).ToString('o'); event = ''; asked = 0; lifted = '' }
        if ($laneMsg) { [void](Send $pane $laneMsg) }
        Write-Log $p "$pane  hand-off of $($ps.unit) held ($check)$(if ($laneMsg) { ', lane told' })"
    }
    $h = $ps.holds[$check]
    if ($h.lifted) { return "lifted:$($h.lifted)" }
    if ($h.event) {
        $a = Get-Answer $p $h.event
        if ($null -eq $a) { return 'hold' }
        if ($a -match '^\s*(Proceed|Accept|Move)') { $h.lifted = $a; Write-Log $p "$pane  hold ($check) lifted: $a"; return "lifted:$a" }
        $h.event = ''; $h.since = (Get-Date).ToString('o'); return 'hold'
    }
    if (($h.asked -eq 0 -and -not $laneMsg) -or (Since $h.since).TotalMinutes -gt $holdMin) {
        $h.since = (Get-Date).ToString('o')
        if ($DryRun) { Write-Log $p "[dry] gate event $pane ($check): $eventText"; return 'hold' }
        # The safe choice is recommended: Fix now (the lane can still do it) or Wait (the lane was told what to do).
        $why = if ($options[0] -eq 'Fix now') { 'the session that knows the work can still finish it; Move or Accept only if it truly belongs elsewhere or does not matter' } else { 'the lane was told what to do and usually does it; Proceed only if it is stuck' }
        $h.event = Add-Event $p 'decide' $pane $eventText @{ unit = $ps.unit; options = $options; gate = $check; recommend = $options[0]; because = $why }
        $h.asked = [int]$h.asked + 1
    }
    'hold'
}

function Test-HandOff([string]$pane, [string]$lane, $ps, [string]$next, [bool]$isDone) {
    # A hand-off that waits is judged again after 10 s, not every poll (each judgement reads files and runs git).
    if (-not $ps.forcePass -and $ps.hoFalseAt -and (Since $ps.hoFalseAt).TotalSeconds -lt 10) { return $false }
    $script:noThrottle = $false
    $r = [bool](@(Test-HandOffCore $pane $lane $ps $next $isDone) | Select-Object -Last 1)
    $ps.hoFalseAt = if ($r -or $script:noThrottle) { '' } else { (Get-Date).ToString('o') }
    if ($r) { $ps.ignoreBusy = $false }
    $r
}
function Get-HandoffClock($pane, $ps) {
    # When the lane last had a reason to be working under a HANDOFF/LANE-DONE status: the status itself, a hold told it to
    # fix something, or Julian's answer to one of its events (C6 was told "Build it now in this session" hours after its
    # HANDOFF, and worked on under the same status).
    $t = if ($ps.hoSeenAt) { [datetime]$ps.hoSeenAt } else { Get-Date }
    foreach ($h in @($ps.holds.Values)) { if ($h.since -and [datetime]$h.since -gt $t) { $t = [datetime]$h.since } }
    $ids = @(Read-JsonLines $p.Events | Where-Object { $_.pane -eq $pane } | ForEach-Object { $_.id })
    if ($ids.Count) { foreach ($a in (Read-JsonLines $p.Answers)) { if ($ids -contains $a.id -and $a.time -and [datetime]$a.time -gt $t) { $t = [datetime]$a.time } } }
    $t
}
function Test-HandOffCore([string]$pane, [string]$lane, $ps, [string]$next, [bool]$isDone) {
    # $true when the hand-off (HANDOFF $next, or LANE-DONE when $isDone) may go ahead. The checks, in order:
    # the session's turn has ended; LANE-DONE has no open question of Julian's (its /clear would lose the answer's
    # context; a HANDOFF carries them into the next prompt instead, launch.ps1); the branch is on dev; the progress
    # entry has an Open block whose items all have a valid owner, and does not hide unfinished work (Test-UnitGate).
    $unit = $ps.unit
    if ($ps.forcePass) {                                       # ctl.ps1 -Do force-pass: the manager or Julian overrode every check
        $ps.forcePass = $false
        Add-JsonLine $p.Ledger ([ordered]@{ time = (Get-Date -Format 's'); pass = $unit; pane = $pane; how = 'forced by ctl' })
        Write-Log $p "$pane  $unit hand-off check skipped (force-pass)"
        return $true
    }
    $tail = Get-Tail $pane 40 0
    # A session that already ended (it finished and closed, or the PC / Astera was down) has nothing left to wait for: judge the hand-off from the files.
    if ($null -eq $tail -and $ast) { $sx = Find-AsteraSession $pane; if (-not $sx -or -not $sx.alive) { $tail = '' } }
    if ($null -eq $tail) { Set-Note $pane $ps "hand-off of $unit waits: the pane cannot be read"; return $false }
    $pk = Get-PaneKind $tail $pat
    # The status says the lane is finished ("Nothing after it"), so a pane that still looks busy is leftover, not work:
    #   permission  a dialog: Julian's, raised as an event (this used to wait silently behind the hand-off)
    #   background  only a background task of the session: the hand-off goes ahead once the pane has been quiet for
    #               $bgGraceMin min (20 when a hold told the lane to fix something; /exit ends the task)
    #   running     a wrap-up turn: interrupted after $runGraceMin min since the status was set (30 with a hold, when the
    #               lane may really be fixing something); the pane is then idle and the checks go on
    $bn = (Bottom $tail 15) -replace '\d', ''
    if ($bn -ne $ps.lastNorm) { $ps.lastNorm = $bn; $ps.lastChange = (Get-Date).ToString('o') }
    $sinceSet = if ($pk -in 'running', 'background') { ((Get-Date) - (Get-HandoffClock $pane $ps)).TotalMinutes } else { 0 }
    $hasHold = $ps.holds.Count -gt 0
    $what = if ($isDone) { 'LANE-DONE' } else { "HANDOFF $next" }
    if ($pk -eq 'permission') {
        $opts = @(((Bottom $tail 15) -split "`n") | ForEach-Object { if ($_ -match '^\s*[>❯]?\s*(\d)\.\s+(.+?)\s*$') { "$($Matches[1]). $($Matches[2])" } })
        $hh = (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($bn))) -Algorithm MD5).Hash.Substring(0, 8)
        Raise-Once $ps "perm-$hh" 'permission' $pane "Unit $unit ($what) is waiting at a permission prompt" @{ tail = (Bottom $tail 14); options = $opts }
        Set-Note $pane $ps "hand-off of $unit waits: a permission prompt (Julian)"
        return $false
    }
    if (-not $ps.ignoreBusy -and $pk -eq 'background') {
        $grace = if ($hasHold) { 20 } else { $bgGraceMin }
        $q = [math]::Min((Since $ps.lastChange).TotalMinutes, $sinceSet)
        if ($q -lt $grace) { Set-Note $pane $ps "hand-off of $unit waits: only a background task shows ($([int]$q) of $grace min quiet)"; return $false }
        Write-Log $p "$pane  $unit $what : a background task is left running and the pane was quiet $([int]$q) min: the hand-off goes ahead"
    }
    elseif (-not $ps.ignoreBusy -and $pk -eq 'running') {
        $grace = if ($hasHold) { 30 } else { $runGraceMin }
        if ($sinceSet -ge $grace -and $ps.hoInterrupted -ne $ps.launchId -and -not @(Get-JulianOpen $p $pane).Count) {
            $ps.hoInterrupted = $ps.launchId; $script:noThrottle = $true     # judged again at the next poll, not after the 10 s pause
            if (-not $DryRun) { [void](Stop-PaneTurn $pane) }
            Write-Log $p "$pane  $unit $what : the pane still ran $([int]$sinceSet) min after the status was set: turn interrupted"
        }
        Set-Note $pane $ps "hand-off of $unit waits: the session still shows 'running' ($([int]$sinceSet) min since the status)"
        if ($sinceSet -ge 12) { Raise-Once $ps "hostuck-running" 'stalled' $pane "The status of $unit says $what, but the pane has shown 'running' for $([int]$sinceSet) min even after an interrupt. Fix: ctl.ps1 -Do unstick -Pane $pane" @{ tail = (Bottom $tail 12) } }
        return $false
    }
    $finals = @(if ($p.Final) { $p.Final.Units })
    $isFinalUnit = $finals -contains $unit
    $isLast = $isFinalUnit -and $isDone -and $unit -eq $finals[-1]

    if ($isDone) {
        $q = @(Get-JulianOpen $p $pane)
        if ($q.Count) {
            $k = ($q.id -join ',')
            if ($ps.qlog -ne $k) { $ps.qlog = $k; Write-Log $p "$pane  LANE-DONE waits for Julian's answer to $k" }
            return $false
        }
    }

    $branches = if ($isLast) { @($p.LaneOrder | ForEach-Object { $p.Lanes[$_].Branch }) } elseif ($isFinalUnit) { @() } else { @($p.Lanes[$lane].Branch) }
    $off = @($branches | Where-Object { $_ -and -not (Test-OnDev $p $_) })
    if ($off.Count) {
        $heads = ($off | ForEach-Object { (& git -C $p.Repo rev-parse --short $_ 2>$null) }) -join ','
        $msg = "[supervisor] $($off -join ', ') has commits that are not on $($p.DevBranch). Rebase on $($p.DevBranch) and fast-forward it from the main checkout as the Rules say (if that is blocked, write why as a 'missing' item in your Open block and commit), then set your status again."
        $h = Hold $pane $ps 'merge' "$($ps.launchId)|$heads" $msg "$($p.Title) $lane ${unit}: the hand-off waits because $($off -join ', ') is not on $($p.DevBranch), and the lane has not merged it in $holdMin min." @('Wait', 'Proceed anyway')
        if ($h -eq 'hold') { return $false }
    }

    $file = Get-ProgressFile $p $lane $unit
    $entry = if ($ps.reopened) { Get-UnitEntry $file '' } else { Get-UnitEntry $file $unit }
    if ($ps.reopened -and $entry -and $entry.Hash -eq $ps.lastPass) { $entry = $null }   # no entry for the new work
    $ledger = @(Read-JsonLines $p.Ledger)
    $passed = @($ledger | Where-Object { $_.pass } | ForEach-Object { $_.pass })
    $g = Test-UnitGate $p $unit $entry $next $passed -Last:$isLast
    $target = if ($next) { $next } elseif ($finals.Count) { $finals[0] } else { 'hand-check' }
    $how = ''
    if (@('noentry', 'noopen') -contains $g.Status) {
        $what = if ($g.Status -eq 'noentry') { "no entry for $unit (a '## ' heading that names it)" } else { "no '**Open.**' block in its $unit entry" }
        $key = "$($ps.launchId)|$($g.Status)|$(if ($entry) { $entry.Hash })"
        $h = Hold $pane $ps 'progress' $key "[supervisor] Your progress file $file has $what. Add it as the Rules say (Open lists every missing or unverified item with its owner, or says none), commit, then set your status again." "$($p.Title) $lane ${unit}: the progress file still has $what." @('Wait', 'Proceed anyway')
        if ($h -eq 'hold') { return $false }
        $how = $h.Substring(7)
    } elseif ($g.Status -eq 'gate') {
        $more = if ($g.Problems.Count -gt 3) { " | (+$($g.Problems.Count - 3) more in $file)" } else { '' }
        $text = "$($p.Title) $lane $unit hands off with unfinished work: " + (($g.Problems | Select-Object -First 3) -join ' | ') + $more +
            ". Fix now = this session fixes it and hands off again; Move = carried into $target's prompt; Accept = closed as is."
        $opts = if ($isLast) { @('Fix now', 'Accept as is') } else { @('Fix now', "Move to $target", 'Accept as is') }
        $h = Hold $pane $ps 'progress' "$($ps.launchId)|gate|$($entry.Hash)" '' $text $opts
        if ($h -eq 'hold') { return $false }
        $how = $h.Substring(7)
    }

    # Passed: the ledger carries every owned item on (launch.ps1 puts them into the owner's prompt).
    $ev = if ($ps.holds.ContainsKey('progress')) { $ps.holds.progress.event } else { '' }
    $moved = $how -match '^\s*Move'
    foreach ($it in $g.Items) {
        $owner = if ($it.ok) { $it.owner } elseif ($moved) { $target } else { "accepted $ev" }
        Add-JsonLine $p.Ledger ([ordered]@{ time = (Get-Date -Format 's'); from = $unit; pane = $pane; kind = $it.kind; text = $it.text; owner = $owner })
    }
    if ($g.Items.Count -eq 0 -and $g.Status -eq 'gate') {
        foreach ($pr in $g.Problems) {
            $owner = if ($moved) { $target } else { "accepted $ev" }
            Add-JsonLine $p.Ledger ([ordered]@{ time = (Get-Date -Format 's'); from = $unit; pane = $pane; kind = 'note'; text = $pr; owner = $owner })
        }
    }
    Add-JsonLine $p.Ledger ([ordered]@{ time = (Get-Date -Format 's'); pass = $unit; pane = $pane; hash = $(if ($entry) { $entry.Hash }); how = $(if ($how) { $how } else { 'clean' }) })
    if ($entry) { $ps.lastPass = $entry.Hash }
    Set-Note $pane $ps ''
    Write-Log $p "$pane  $unit passed its hand-off check$(if ($how) { " ($how)" })"
    if ($isLast -and -not $DryRun) { Write-FinalCheck }
    $true
}

function Write-FinalCheck {
    # The plan's last check, after its last final unit: branches, every item the lanes carried, open events,
    # in one file, and one review event for Julian.
    $items = @(Read-JsonLines $p.Ledger | Where-Object { $_.owner })
    $out = @("# $($p.Title) final check, $(Get-Date -Format 'yyyy-MM-dd HH:mm')", '', '## Lane branches')
    $offN = 0
    foreach ($l in $p.LaneOrder) {
        $b = $p.Lanes[$l].Branch; $on = Test-OnDev $p $b; if (-not $on) { $offN++ }
        $out += "- ${b}: $(if ($on) { "on $($p.DevBranch)" } else { "NOT on $($p.DevBranch)" })"
    }
    $out += '', '## Items carried by the hand-off checks (kind, text, from unit -> owner)'
    foreach ($it in $items) { $out += "- [$($it.kind)] $($it.text) ($($it.from) -> $($it.owner))" }
    $open = @(Get-OpenEvents $p | Where-Object { $_.kind -ne 'info' })
    $out += '', "## Open events: $($open.Count)"
    foreach ($e in $open) { $out += "- $($e.id) $($e.kind) $($e.pane) $($e.unit): $($e.text)" }
    Set-Content -Path $p.FinalCheck -Value $out -Encoding utf8
    $hc = @($items | Where-Object { @($p.GateOwners) -contains $_.owner }).Count
    $acc = @($items | Where-Object { $_.owner -like 'accepted*' -or $_.owner -like 'Julian *' }).Count
    $rest = $items.Count - $hc - $acc
    $br = if ($offN) { "$offN lane branch(es) NOT on $($p.DevBranch)" } else { "every lane branch on $($p.DevBranch)" }
    [void](Add-Event $p 'review' '' "$($p.Title) final check: $br; $hc item(s) for your hand-check, $acc accepted, $rest carried through later units, $($open.Count) other open event(s). Full list: $($p.FinalCheck)" @{ unit = 'final'; options = @('Done', 'Not yet'); recommend = 'Not yet'; because = 'read final-check.md first: Done ends the plan' })
}
function Get-ResetTime([string]$text) {
    if ($text -notmatch $pat.ResetTime) { return $null }
    $t = $Matches['t'] -replace '\s', ''
    $d = $null
    foreach ($f in 'h:mmtt', 'htt', 'H:mm', 'HH:mm') { try { $d = [datetime]::ParseExact($t, $f, [Globalization.CultureInfo]::InvariantCulture); break } catch { } }
    if (-not $d) { return $null }
    # A reset time up to 3 h in the past has already happened (the banner is old): the caller tries at once. Further back: tomorrow.
    $r = (Get-Date).Date.Add($d.TimeOfDay); if ($r -lt (Get-Date).AddHours(-3)) { $r = $r.AddDays(1) }
    $r
}

# ---- run options, the PC's sleep, and what a sleep does to the clocks (2026-12-15) ----
# Run options (options.json: autonomy, away, sleep, keepAwake, ...) are read every poll; ctl.ps1 -Do set-option and y5.ps1 write them.
$script:optSeen = $null
function Sync-Options {
    $o = Get-RunOptions $p
    if ($script:optSeen) {
        foreach ($k in @($o.Keys)) { if ("$($o[$k])" -ne "$($script:optSeen[$k])") { Write-Log $p "option $k = $($o[$k]) (was $($script:optSeen[$k]))" } }
    } else { Write-Log $p ("options: " + ((@($o.Keys) | Sort-Object | ForEach-Object { "$_=$($o[$_])" }) -join ' ')) }
    $script:optSeen = $o
    $o
}
$script:lastLoopAt = Get-Date
$script:graceUntil = [datetime]::MinValue
function Test-Grace { (Get-Date) -lt $script:graceUntil }      # right after a wake: the network and Astera are still coming back, so nothing is judged dead
function Reset-ClocksAfterSleep {
    # Every "N min quiet" in the state counts wall-clock time, and the PC was asleep: without this every lane looks stalled, every
    # dead-session timer has run out, and the manager gets nudged. Only the clocks that measure quiet are moved to now.
    $n = (Get-Date).ToString('o')
    foreach ($k in @($state.panes.Keys)) {
        $ps = $state.panes[$k]
        $ps.lastChange = $n
        foreach ($f in 'mgrHashAt', 'hoSeenAt', 'deadSince', 'deferSince', 'noteSince', 'limitSince') { if ($ps.ContainsKey($f) -and $ps[$f]) { $ps[$f] = $n } }
        $ps.mgrNudgedAt = ''; $ps.mgrNudges = 0
    }
}
$script:sleepSt = @{ condSince = $null; lastWake = [datetime]::MinValue; why = ''; failPushed = $false }
function Write-SleepStatus([string]$text) { if (-not $DryRun) { try { Set-Content -Path (Join-Path $p.Data 'sleep-status.txt') -Value ("{0}  {1}" -f (Get-Date -Format 's'), $text) -Encoding utf8 } catch { } } }
function Get-SleepBlocker($fg, $st) {
    # '' when nothing is working (every live lane shows its limit or sits idle, and has for a few minutes), else why not.
    $games = @($script:modeSt.Games.Quiet) + @($script:modeSt.Games.Light)
    if ($games.Count) { return "a listed game is running ($($games -join ', ')): the PC is in use" }
    foreach ($lane in $p.LaneOrder) {
        $pane = Get-PaneName $p $lane
        if (-not $fg.ContainsKey($pane)) { continue }
        $ps = Get-Ps $pane
        if ($ps.done -or "$($st[$pane])" -match '^PAUSED') { continue }
        if ($ps.pausedFor -eq 'accounts' -and $ps.paused) {
            # waiting for an account is the very thing the PC sleeps through; only a turn that is still running (it ends at the limit) is work
            $tl = Read-Pane $pane 30
            if ($tl -and (Get-PaneKind $tl $pat) -eq 'running') { return "$pane is still running a turn (paused for an account)" }
            continue
        }
        if ($ps.pending) { return "$pane is starting a unit" }
        if ($fg[$pane] -ne 'node') { continue }                    # a dead session does nothing: it is relaunched after the wake
        if ("$($st[$pane])" -match '^(HANDOFF|LANE-DONE)') { return "$pane has a hand-off in progress" }
        if (-not $ps.lastKindAt -or (Since $ps.lastKindAt).TotalSeconds -gt 90) { return "$pane was not read in the last 90 s" }
        if (@('limit', 'apierror', 'idle') -notcontains $ps.lastKind) { return "$pane is $($ps.lastKind)" }
        if ((Since $ps.lastChange).TotalMinutes -lt 3) { return "$pane changed $([int](Since $ps.lastChange).TotalMinutes) min ago" }
    }
    if ($p.Admin) {
        $ad = Get-AdminDir $p
        if (Test-Path (Join-Path $ad 'current.json')) { return 'an admin job is running' }
        if (@(Get-ChildItem (Join-Path $ad 'jobs') -Filter '*.json' -File -ErrorAction SilentlyContinue).Count) { return 'an admin job is queued' }
    }
    ''
}
function Step-Sleep($fg, $st, $o) {
    # Run option sleep=on (y5.ps1 -Sleep): when every account is at its limit and nothing works, put the PC to sleep and wake it a few
    # minutes after the first account frees up (sleep-pc.ps1 sets a Windows wake task). Every condition must hold for sleepConfirmMin.
    $ss = $script:sleepSt
    if ($o.sleep -ne 'on') { $ss.condSince = $null; return }
    if (Test-Path (Join-Path $p.Data 'plan-complete.txt')) { return }
    $until = Get-AccountsFullUntil $p
    if (-not $until) { if ($ss.condSince) { Write-Log $p 'sleep disarmed: an account has room again' }; $ss.condSince = $null; $ss.why = ''; Write-SleepStatus 'awake: an account has room'; return }
    $mins = ($until - (Get-Date)).TotalMinutes
    $why = ''
    if ($mins -lt [double]$o.sleepMinMin) { $why = "every account is full, but only for $([int]$mins) more min (sleepMinMin $($o.sleepMinMin))" }
    elseif (((Get-Date) - $ss.lastWake).TotalMinutes -lt [double]$o.sleepCooldownMin) { $why = "cooling down after the last wake ($($o.sleepCooldownMin) min)" }
    else {
        $why = Get-SleepBlocker $fg $st
        if (-not $why) {
            $idle = Get-UserIdleMinutes
            if ($idle -lt 0) { $why = 'Windows does not say how long the PC has been idle' }
            elseif ($idle -lt [double]$o.sleepIdleMin) { $why = "the PC was used $([int]$idle) min ago (sleepIdleMin $($o.sleepIdleMin))" }
        }
    }
    if ($why) {
        if ($ss.condSince) { Write-Log $p "sleep disarmed: $why" }
        $ss.condSince = $null
        if ($ss.why -ne $why) { $ss.why = $why; Write-Log $p "sleep waits: $why" }
        Write-SleepStatus "not sleeping: $why"
        return
    }
    $ss.why = ''
    $wake = $until.AddMinutes([double]$o.wakeMarginMin); $cap = (Get-Date).AddHours([double]$o.maxSleepHours)
    if ($wake -gt $cap) { $wake = $cap }
    if (-not $ss.condSince) { $ss.condSince = Get-Date; Write-Log $p "sleep armed: every account is full until $($until.ToString('HH:mm')), nothing works; the PC sleeps in $($o.sleepConfirmMin) min if that stays true (wake $($wake.ToString('HH:mm')))" }
    $held = ((Get-Date) - $ss.condSince).TotalMinutes
    if ($held -lt [double]$o.sleepConfirmMin) { Write-SleepStatus ("armed: sleeps in {0} min, wake {1}" -f [int]([double]$o.sleepConfirmMin - $held), $wake.ToString('HH:mm')); return }
    if ($DryRun) { Write-Log $p "[dry] would sleep now, wake $($wake.ToString('o'))"; return }
    Save-State $p $state                                       # the state is on disk before the PC freezes
    $js = [ordered]@{ sleptAt = (Get-Date -Format 's'); wakeAt = $wake.ToString('s'); until = $until.ToString('s') }
    $js | ConvertTo-Json | Set-Content -Path (Join-Path $p.Data 'sleep.json') -Encoding utf8
    Write-Log $p "SLEEP: every account is at its limit until $($until.ToString('HH:mm')); the PC sleeps now and wakes at $($wake.ToString('HH:mm'))"
    Write-SleepStatus "asleep since $(Get-Date -Format 'HH:mm'), wake $($wake.ToString('HH:mm'))"
    [void](Add-Event $p 'info' '' "The PC goes to sleep: every account is at its limit until $($until.ToString('HH:mm')). It wakes at $($wake.ToString('HH:mm')). While it sleeps the phone cannot reach the manager." @{})
    $out = @(& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'sleep-pc.ps1') -Plan $p.PlanFile -WakeAt $wake.ToString('o') 2>&1 | ForEach-Object { "$_" })
    $ss.lastWake = Get-Date; $ss.condSince = $null
    $last = if ($out.Count) { $out[-1] } else { '(no output)' }
    if ($LASTEXITCODE -ne 0 -or -not ($out -match 'awake again')) {
        Write-Log $p "SLEEP FAILED (not retried for $($o.sleepCooldownMin) min): $(($out | Select-Object -Last 3) -join ' | ')"
        if (-not $ss.failPushed) { $ss.failPushed = $true; [void](Add-Event $p 'info' '' "The PC could not be put to sleep ($last). It stays awake and the run goes on; fix: tools\y5\y5.ps1 -SleepCheck" @{ push = $true }) }
    } else {
        Write-Log $p "SLEEP over: $last"
        # The plan may name a script for the admin runner to run after every wake (Y5: tools/y5/fix-audio.ps1, Julian's PC loses its audio after some wakes).
        if ($p.AfterWake) {
            try { $aw = @(& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'admin-run.ps1') -Plan $p.PlanFile -Script "$($p.AfterWake)" -Why 'after a wake from sleep (the supervisor queued it)' 2>&1 | ForEach-Object { "$_" }); Write-Log $p "after the wake: $($p.AfterWake): $($aw | Select-Object -Last 1)" }
            catch { Write-Log $p "after the wake: could not queue $($p.AfterWake): $($_.Exception.Message)" }
        }
    }
    Write-SleepStatus "awake since $(Get-Date -Format 'HH:mm')"
}

function Invoke-SupervisorCommands($st, $fg) {
    # Applies what ctl.ps1 queued (commands.jsonl), once each, and logs the result (commands.done.jsonl). The manager
    # uses this instead of editing state.json, which this loop rewrites every poll.
    $file = Join-Path $p.Data 'commands.jsonl'
    if (-not (Test-Path $file)) { return }
    if (-not $state.ContainsKey('cmdSeen')) { $state.cmdSeen = @() }
    foreach ($c in @(Read-JsonLines $file)) {
        if (@($state.cmdSeen) -contains $c.id) { continue }
        $state.cmdSeen = @(@($state.cmdSeen) + $c.id | Select-Object -Last 300)
        $res = ''
        try {
            $a = @{}; if ($c.args) { foreach ($pr in $c.args.PSObject.Properties) { $a[$pr.Name] = $pr.Value } }
            $pane = "$($c.pane)"
            if ($c.cmd -eq 'reload') { $res = Sync-Plan -Force }
            elseif ($c.cmd -eq 'set-final') { $state.finalStarted = [bool]$a.value; $res = "finalStarted = $($state.finalStarted)" }
            elseif ($c.cmd -eq 'forget-command') { $res = 'ok' }
            elseif ($c.cmd -in 'pause', 'resume') {
                # pause: no hand-off launch, nudge, restart, wave start or final start for the lane (-Pane all: every lane). A turn that is running
                # is left alone, and a manual ctl restart / force-handoff still works. resume: the quiet clocks start again, so a pause is not
                # taken for a stall.
                $on = ($c.cmd -eq 'pause'); $targets = @()
                if (-not $pane -or $pane -eq 'all') { $state.paused = $on; $targets = @($p.LaneOrder | ForEach-Object { Get-PaneName $p $_ }); $what = 'all lanes' }
                else {
                    $ln0 = @($p.LaneOrder | Where-Object { (Get-PaneName $p $_) -eq $pane }) | Select-Object -First 1
                    if (-not $ln0) { throw "'$pane' is not a lane of the plan" }
                    (Get-Ps $pane).paused = $on; $targets = @($pane); $what = "lane $ln0"
                }
                if (-not $on) { foreach ($t in $targets) { if ($state.panes.ContainsKey($t)) { $tp = Get-Ps $t; $tp.lastChange = (Get-Date).ToString('o'); Set-Note $t $tp '' } } }
                $res = "$(if ($on) { 'paused' } else { 'resumed' }) $what"
            }
            elseif ($c.cmd -eq 'retire-lane') {
                # ctl.ps1 already wrote the overlay (the lane left LaneOrder when the plan reloaded). Here the session is ended and the pane freed.
                if (-not $pane) { throw 'retire-lane needs a pane' }
                if (-not $state.ContainsKey('retiring')) { $state.retiring = @{} }
                $state.retiring[$pane] = @{ since = (Get-Date).ToString('o'); step = 0; force = [bool]$a.force; failed = $false }
                $res = "retiring $pane$(if ($a.force) { ' (forced)' })"
            }
            elseif ($c.cmd -eq 'start-lane') {
                # Starts a lane now, whatever MaxLanes and StartAfter say.
                $ln = @($p.LaneOrder | Where-Object { (Get-PaneName $p $_) -eq $pane -or $_ -eq "$($c.pane)".ToUpper() }) | Select-Object -First 1
                if (-not $ln) { $res = "'$pane' is not a lane of the plan" }
                elseif ((Test-LaneStarted $p $state $ln $fg) -and -not (Get-Ps (Get-PaneName $p $ln)).done) { $res = "lane $ln is already started (use restart)" }
                else {
                    $unit = if ($a.unit) { "$($a.unit)" } else { Get-FirstUndone $ln }
                    if (-not $unit) { $res = "lane $ln has no unit left to start" }
                    elseif (Restart-Unit (Get-PaneName $p $ln) $ln $unit $false $fg) { $res = "lane $ln started at $unit (forced by ctl, cap and StartAfter ignored)" }
                    else { $res = "start of lane $ln did not start (memory or pane): see the log" }
                }
            }
            elseif (-not $state.panes.ContainsKey($pane) -and -not @($p.LaneOrder | Where-Object { (Get-PaneName $p $_) -eq $pane }).Count) { $res = "unknown pane '$pane' (known: $(@($state.panes.Keys) -join ', '))" }      # a lane of the plan that never ran has no state yet: Get-Ps makes it (start.ps1 queues a restart for every lane)
            else {
                $ps = Get-Ps $pane; $now = (Get-Date).ToString('o')
                switch ($c.cmd) {
                    { $_ -in 'clear-wait', 'continue' } {
                        $was = "$($ps.waitWhy) until $($ps.waitUntil)"
                        $ps.waitUntil = ''; $ps.waitWhy = ''; $ps.apiTries = 0; $ps.limitTries = 0; $ps.lastChange = $now
                        if ($c.cmd -eq 'continue' -or $a.send) { [void](Send $pane 'continue'); $res = "wait cleared ($was), 'continue' sent" } else { $res = "wait cleared ($was)" }
                    }
                    'set-wait' {
                        $ps.waitUntil = (Get-Date).AddMinutes([double]$a.minutes).ToString('o'); $ps.waitWhy = $(if ($a.why) { "$($a.why)" } else { 'usage limit' })
                        $res = "waits $($a.minutes) min ($($ps.waitWhy))"
                    }
                    'mark-done' {
                        $ps.done = $true; $ps.forcedDone = $true; $ps.doneAt = $now; $ps.reopened = $false; $ps.holds = @{}; $ps.waitUntil = ''; $ps.waitWhy = ''; Set-Note $pane $ps ''
                        if (-not $a.noclear) { [void](SendCmd $pane '/clear'); $ps.clearedAt = $now; $ps.clearChecked = $false; $res = "marked done, /clear sent" } else { $res = 'marked done (no /clear)' }
                    }
                    'reopen' { $ps.done = $false; $ps.forcedDone = $false; $ps.reopened = $true; $ps.holds = @{}; $res = 'reopened: judged again at its next hand-off' }
                    'unstick' {
                        # One command for "this lane is stuck and I do not know why": drops a failed/pending restart and a wait,
                        # lets a hand-off ignore a pane that only looks busy (interrupting a running turn), or nudges an idle pane.
                        $acts = @(); $s2 = "$($st[$pane])".Trim()
                        if ($ps.pending) { $ps.pending = $null; $acts += 'dropped a pending restart' }
                        if ($ps.waitUntil) { $acts += "cleared the wait ($($ps.waitWhy))"; $ps.waitUntil = ''; $ps.waitWhy = ''; $ps.apiTries = 0; $ps.limitTries = 0 }
                        $ps.restartFailAt = ''; $ps.hoFalseAt = ''; $ps.lastChange = $now
                        $tl = Get-Tail $pane 40 0; $k = if ($tl) { Get-PaneKind $tl $pat } else { 'unreadable' }
                        if ($s2 -match '^(HANDOFF|LANE-DONE)') {
                            $ps.ignoreBusy = $true; $acts += 'the hand-off now ignores a busy-looking pane (its other checks still run)'
                            if ($k -eq 'running') { [void](Stop-PaneTurn $pane); $acts += 'interrupted the running turn' }
                        } elseif (@('idle', 'background') -contains $k) {
                            [void](Send $pane "[supervisor] Your turn ended without the hand-off, LANE-DONE or an ask. If unit $($ps.unit) is done, do the end-of-session steps of the Rules; otherwise continue it."); $acts += 'nudged'
                        } elseif ($k -eq 'limit') { $acts += 'usage-limit text is on screen: the next poll sets the wait from it' }
                        $res = "unstick (status '$s2', pane shows $k): " + $(if ($acts.Count) { $acts -join '; ' } else { 'nothing to change' })
                    }
                    'force-pass' { $ps.forcePass = $true; $res = 'the next hand-off check of this pane passes unchecked' }
                    'lift-hold' { $n = 0; foreach ($k in @($ps.holds.Keys)) { $ps.holds[$k].lifted = 'Accept as is (ctl)'; $n++ }; $res = "$n hold(s) lifted" }
                    { $_ -in 'restart', 'force-handoff' } {
                        $unit = if ($a.unit) { "$($a.unit)" } else { "$($ps.unit)" }
                        $ln = Get-LaneOfUnit $p $unit
                        if (-not $ln) { $res = "'$unit' is not a unit of the plan" }
                        else {
                            $ps.restartFailAt = ''
                            $resume = if ($c.cmd -eq 'restart') { -not [bool]$a.fresh } else { [bool]$a.resume }
                            $cur = "$($st[$pane])".Trim(); $oldId = [int]$ps.launchId
                            if (Restart-Unit $pane $ln $unit $resume $fg) {
                                $ps.handled = "$cur|$oldId"                # the same value whether the launch went out now or after /exit
                                $res = if ($ps.pending) { "restart of $unit started: the old session is leaving (the launch follows within a minute)" } else { "launched $unit$(if ($resume) { ' (resume)' })" }
                            } else { $res = "launch of $unit did not start (memory, /exit or pane): see the log" }
                        }
                    }
                    'nudge' { $t = if ($a.text) { "$($a.text)" } else { "[supervisor] Your turn ended without the hand-off, LANE-DONE or an ask. Continue unit $($ps.unit), or do its end-of-session steps." }; [void](Send $pane $t); $ps.lastChange = $now; $res = 'nudge sent' }
                    'send' { [void](Send $pane "$($a.text)"); $ps.lastChange = $now; $res = 'sent' }
                    'set-unit' { $ps.unit = "$($a.unit)"; $res = "unit = $($ps.unit)" }
                    'forget-raised' { $ps.raised = @{}; $res = 'events may be raised again' }
                    'reset-pane' {
                        $ps.waitUntil = ''; $ps.waitWhy = ''; $ps.apiTries = 0; $ps.limitTries = 0; $ps.nudgeCount = 0; $ps.nudged = -1; $ps.compacted = -1
                        $ps.raised = @{}; $ps.holds = @{}; $ps.deferSince = ''; $ps.restartFailAt = ''; $ps.restartFails = 0; $ps.forcePass = $false
                        $ps.lastChange = $now; Set-Note $pane $ps ''; $res = 'transient state reset (unit, done and launch id kept)'
                    }
                    default { $res = "unknown command '$($c.cmd)'" }
                }
            }
        } catch { $res = "ERROR: $($_.Exception.Message)" }
        Write-Log $p "CMD $($c.id) $($c.cmd) $($c.pane): $res"
        if (-not $DryRun) { Add-JsonLine (Join-Path $p.Data 'commands.done.jsonl') ([ordered]@{ id = $c.id; time = (Get-Date -Format 's'); result = $res }) }
    }
}

if (-not ($DryRun -or $Once -or $Plain -or [Console]::IsOutputRedirected)) { Start-Tui }
Write-Log $p "supervisor started$(if ($DryRun) { ' (dry run)' }) for $($p.PlanFile)"
try {
while ($true) {
    Beat
    # A long gap between polls means the PC slept (or this process was frozen): move the quiet-clocks, and give Astera 3 min to come back.
    $loopNow = Get-Date; $gap = ($loopNow - $script:lastLoopAt).TotalSeconds; $script:lastLoopAt = $loopNow
    if ($gap -gt 600) {
        Write-Log $p "supervisor  resumed after $([int]($gap / 60)) min without a poll (the PC slept or this process was frozen): clocks reset, 3 min grace"
        $script:graceUntil = $loopNow.AddMinutes(3); Reset-ClocksAfterSleep
    }
    $opts = Sync-Options
    if ($opts.keepAwake -eq 'on' -and -not $DryRun) { try { Set-KeepAwake } catch { } }       # Windows' own idle sleep must not end the run
    $st = Get-Statuses; $fg = Get-Foregrounds
    if ($null -eq $st -or $null -eq $fg) {
        $ordoFails++
        # A supervisor that stays blind does nothing: no relaunch of a dead lane or of the manager (2026-12-16: it sat blind for 13+ min after an account
        # change while four lanes and the manager were dead, and logged nothing). Say why every minute, and after 5 min end the process: the guardian
        # starts a fresh one, which has no stale state.
        if ($ast -and ($ordoFails -eq 2 -or $ordoFails % 12 -eq 0)) { Write-Log $p "supervisor  blind for $ordoFails polls: statuses $(if ($null -ne $st) { 'ok' } else { 'null' }), sessions $(if ($null -ne $fg) { 'ok' } else { 'null' }); $(Get-AsteraLastError)" }
        if ($ast -and $ordoFails -ge 60 -and -not $DryRun -and -not $Once) { Write-Log $p "supervisor  blind for $ordoFails polls (5 min): ending so the guardian starts a fresh supervisor"; exit 3 }
        if ($ordoFails -eq 4 -and -not (Test-Grace)) { [void](Add-Event $p 'info' '' $(if ($ast) { 'Astera does not answer (4 polls in a row). Lanes keep running; the supervisor is blind until it answers.' } else { 'The ordo daemon does not answer (4 polls in a row). Lanes keep running; the supervisor is blind until it answers.' }) @{ push = $true }) }
        if ($script:Tui.On) { try { Update-TuiModel $state $null $null $null } catch { } }
        if ($Once) { break }; Wait-Tui $poll; continue
    }
    $ordoFails = 0
    $free = Get-FreeMemGB
    if ($free -lt 2 -and ((Get-Date) - $lowMemAt).TotalMinutes -gt 30) {
        $lowMemAt = Get-Date
        [void](Add-Event $p 'info' '' "Low memory: $free GB free. Builds and tests may be killed." @{ push = $true })
    }

    # The manager pane: relaunch it when its claude has exited (at most 3 times an hour).
    try { [void](Sync-Plan) } catch { Write-Log $p "ERROR reloading the plan: $($_.Exception.Message)" }
    try { Invoke-SupervisorCommands $st $fg } catch { Write-Log $p "ERROR applying commands: $($_.Exception.Message)" }
    try { Step-Retiring $fg } catch { Write-Log $p "ERROR retiring a lane: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)" }
    try { Step-Mode $st $fg $opts } catch { Write-Log $p "ERROR in the mode check: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)" }
    try { Step-Accounts $st $fg } catch { Write-Log $p "ERROR in the account switch: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)" }
    $mp = Get-PaneName $p 'MGR'; $mps = Get-Ps $mp
    if ($ast) { try { Ensure-Guardian } catch { Write-Log $p "ERROR in the guardian check: $($_.Exception.Message)" } }
    if ($ast) { try { Ensure-Rescuer } catch { Write-Log $p "ERROR in the rescuer check: $($_.Exception.Message)" } }
    if ($ast) { try { Step-Manager $fg } catch { Write-Log $p "ERROR in the manager check: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)" } }
    elseif ($fg[$mp] -eq 'shell' -and @($mps.resumes | Where-Object { (Since $_).TotalHours -lt 1 }).Count -lt 3) {
        [void](Send $mp "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane MGR")
        $mps.resumes = @(@($mps.resumes) + (Get-Date).ToString('o')); Write-Log $p "$mp  manager relaunched"
    }

    foreach ($lane in $p.LaneOrder) {
        $pane = Get-PaneName $p $lane
        try {
        if (-not $fg.ContainsKey($pane)) { continue }            # lane not opened in this run
        $ps = Get-Ps $pane
        $s = "$($st[$pane])".Trim(); $f = $fg[$pane]
        if ($state.paused -or $ps.paused) { if ($ps.pausedFor -notin 'accounts', 'quiet') { Set-Note $pane $ps $(if ($state.paused) { 'paused (every lane): ctl.ps1 -Do resume' } else { 'paused: ctl.ps1 -Do resume -Pane ' + $lane }) }; continue }   # pausedFor accounts: Step-Accounts keeps its own note   # nothing is done for it; a running turn goes on
        if ($ps.pending) { Step-Pending $pane $ps $fg; continue }   # a launch waits for the old session to exit
        if ($s -match '^(HANDOFF|LANE-DONE)') {
            $hk = "$s|$($ps.launchId)"                            # when this session's status was first seen: the hand-off ladder counts from it
            if ($ps.hoKey -ne $hk) { $ps.hoKey = $hk; $ps.hoSeenAt = (Get-Date).ToString('o'); $ps.hoInterrupted = $false; $ps.ignoreBusy = $false }
        }
        if (-not $ps.unit -and $s -match '^(WORKING|ASK)\s+([A-Z]\d+\w*)') { $ps.unit = $Matches[2] }
        if ($s -match '^(WORKING|ASK)') {
            $ps.seen = $ps.launchId                               # this session has started (launch.ps1 sets WORKING)
            if ($ps.done -and -not $ps.forcedDone) {              # more work after LANE-DONE: judged again when it ends
                $ps.done = $false; $ps.reopened = $true; $ps.holds = @{}
                Write-Log $p "$pane  working again after LANE-DONE: reopened"
                if ($state.finalStarted) { Raise-Once $ps "reopen-$($ps.doneAt)" 'info' $pane "Lane $lane is working again after LANE-DONE, and the final unit has already started" @{ push = $true } }
            }
        }

        if ($s -match '^HANDOFF\s+(\S+)') {
            $next = $Matches[1]
            # The key holds the launch id of the session that set it: a restart of this script never repeats or
            # skips a hand-off. The HANDOFF that launched this session still shows until launch.ps1 sets WORKING
            # ($stale); once this session has shown WORKING, any HANDOFF is its own, even one naming its own unit
            # (a part 2: "HANDOFF U3" from U3).
            $mine = "$s|$($ps.launchId)"
            $stale = $ps.handled -eq "$s|$([int]$ps.launchId - 1)" -and $ps.seen -ne $ps.launchId
            if ($ps.handled -ne $mine -and -not $stale) {
                $nl = Get-LaneOfUnit $p $next
                if (-not $nl) {
                    # Not marked handled: the plan is reloaded when a phase is added, and the next poll launches it.
                    Raise-Once $ps "badunit-$next" 'failure' $pane "Handed off to '$next', which is not a unit of the plan (yet). If it is a new phase: ctl.ps1 -Do add-unit -Lane <lane> -Unit $next -After <unit> -Effort high [-Note '...'] (the supervisor picks it up within one poll and launches it by itself)"
                    Set-Note $pane $ps "hand-off to $next waits: not a unit of the plan (add it with ctl.ps1 -Do add-unit)"
                    continue
                }
                if (-not (Test-HandOff $pane $lane $ps $next $false)) { continue }   # held: the lane or Julian has it
                if (Restart-Unit $pane $nl $next $false $fg) { $ps.handled = $mine }
                continue
            }
            if ($stale -and (Since $ps.launchedAt).TotalMinutes -gt 5 -and $fg[$pane] -eq 'node') {
                Raise-Once $ps "nostart-$next" 'failure' $pane "The launch of $next was sent over 5 min ago, but the session has not set WORKING (status still '$s')" @{ tail = (Bottom "$(Read-Pane $pane 25)" 12) }
            }
            # Otherwise already launched: after 2 minutes the health checks below judge it (a failed launch shows
            # as a shell, a silent session as idle).
        }
        if ($s -match 'LANE-DONE') {
            if ($ps.done) {
                # The status can stay LANE-DONE while the lane works on (the manager or Julian asked for more): a
                # running turn reopens it, and it is checked again when it ends.
                if (-not $ps.clearChecked -and $ps.clearedAt -and (Since $ps.clearedAt).TotalSeconds -gt 25) {
                    # /clear typed into a busy or dialog-covered pane does nothing: look once, send it again if the pane did not change.
                    $ps.clearChecked = $true
                    $t2 = Read-Pane $pane 40
                    if ($t2 -and $ps.preClear -and (Get-PaneHash $t2) -eq $ps.preClear -and (Get-PaneKind $t2 $pat) -eq 'idle') {
                        [void](SendCmd $pane '/clear'); Write-Log $p "$pane  /clear did not change the pane: sent again"
                    }
                }
                if ((Since $ps.doneAt).TotalSeconds -gt 90) {
                    $t = Get-Tail $pane 40 0
                    if ($t -and (Get-PaneKind $t $pat) -eq 'running') {
                        $ps.done = $false; $ps.reopened = $true; $ps.holds = @{}
                        Write-Log $p "$pane  running again after LANE-DONE: reopened"
                        if ($state.finalStarted) { Raise-Once $ps "reopen-$($ps.doneAt)" 'info' $pane "Lane $lane is working again after LANE-DONE, and the final unit has already started" @{ push = $true } }
                    }
                }
                continue
            }
            if (-not (Test-HandOff $pane $lane $ps '' $true)) { continue }
            $ps.done = $true; $ps.doneAt = (Get-Date).ToString('o'); $ps.reopened = $false
            $t0 = Get-Tail $pane 40 0; $ps.preClear = $(if ($t0) { Get-PaneHash $t0 } else { '' })
            [void](SendCmd $pane '/clear'); $ps.clearedAt = (Get-Date).ToString('o'); $ps.clearChecked = $false
            Set-Note $pane $ps ''; Write-Log $p "$pane  LANE-DONE, cleared"
            continue
        }
        if ($s -match '^PAUSED') { continue }                     # Julian paused it: left alone until resumed
        if ($ps.done -and $ps.forcedDone -and (Since $ps.doneAt).TotalSeconds -gt 90) {
            # Marked done by ctl while its status still says something else: only a running turn reopens it.
            $t = Get-Tail $pane 40 0
            if ($t -and (Get-PaneKind $t $pat) -eq 'running') { $ps.done = $false; $ps.forcedDone = $false; $ps.reopened = $true; $ps.holds = @{}; Write-Log $p "$pane  running again after a forced done: reopened" }
        }
        if ((Test-Wmux) -and $f -eq 'node' -and -not $ps.done -and (Since $ps.launchedAt).TotalMinutes -lt 10 -and (Since $ps.trustAt).TotalSeconds -gt 15) {
            # A profile that has not seen this repo yet shows "Do you trust this folder" at the start, with "No, exit" pre-selected (it reads as an idle
            # input box, and a nudge or an Enter would quit the session): answer Yes. Trusting the repository once covers its worktrees.
            $tt = Get-Tail $pane 40 3
            if ($tt -and (Get-PaneKind $tt $pat) -eq 'trust') {
                $ps.trustAt = (Get-Date).ToString('o')
                $tr = if ($DryRun) { '[dry]' } else { Resolve-TrustDialog $pane }
                Write-Log $p "$pane  the trust dialog was on screen (profile $(Get-PaneProfile $pane)): $tr"
                continue
            }
        }
        if ($ps.done -or (Since $ps.launchedAt).TotalSeconds -lt 120) { continue }
        if (-not $s -or $s -eq '-') { if ($ps.launchId -eq 0) { continue } }

        if ($f -eq 'shell') {
            if (Test-Grace) { continue }                                   # just woken from sleep: a session Astera has not listed yet is not dead
            if ($ast) {
                # A session that ended. Astera does NOT bring it back: an account roll ends the old session, and the new one closes itself at Claude Code's
                # "Started as another account" dialog (Exit pre-selected, confirmed by Astera's auto-prompt) unless roll-rescue.ps1 answered it first.
                # The pane must not wait for a person: relaunch the unit with the resume prompt once it has been down 40 s (the rescuer and Astera
                # get that long; a rolled session that lives again under the pane's title is seen as alive and never gets here). The account comes
                # from pick-profile.ps1 at launch, and nothing is launched while every account is full (Restart-Unit holds). Not more than
                # $astMaxResumes an hour, and a gap that grows with each one, so a session that dies at once cannot spin.
                if (-not $ps.deadSince) { $ps.deadSince = (Get-Date).ToString('o'); Write-Log $p "$pane  session of $($ps.unit) ended: relaunch in 15 s unless it comes back"; continue }
                if ((Since $ps.deadSince).TotalSeconds -lt 15) { continue }
                $unitLane = Get-LaneOfUnit $p $ps.unit
                if (-not $ps.unit -or -not $unitLane) { Raise-Once $ps 'shellerr' 'failure' $pane "The session is gone and the unit '$($ps.unit)' is not a unit of the plan; Fix: ctl.ps1 -Do restart -Pane $pane -Unit <unit>"; continue }
                $rs = @($ps.resumes | Where-Object { (Since $_).TotalHours -lt 1 })
                if ($rs.Count -ge $astMaxResumes) { Raise-Once $ps 'deadloop' 'failure' $pane "Unit $($ps.unit) ended $astMaxResumes times within an hour and was relaunched each time; not again. Fix: ctl.ps1 -Do restart -Pane $pane" @{ push = $true }; continue }
                if ($rs.Count -and (Since ($rs | Select-Object -Last 1)).TotalSeconds -lt (45 * $rs.Count)) { continue }
                if (Restart-Unit $pane $unitLane $ps.unit $true $fg) { Write-Log $p "$pane  session of $($ps.unit) was gone: relaunched with the resume prompt" }
                continue
            }
            $tail = Read-Pane $pane 25
            $b = if ($tail) { Bottom $tail 15 } else { '' }
            $unitLane = Get-LaneOfUnit $p $ps.unit
            if ($b -match $pat.LaunchError -or -not $ps.unit -or -not $unitLane) {
                Raise-Once $ps 'shellerr' 'failure' $pane "The session is gone and the pane shows an error (unit $($ps.unit))" @{ tail = (Bottom $b 12) }
            } elseif (@($ps.resumes | Where-Object { (Since $_).TotalHours -lt 1 }).Count -lt $maxResumes) {
                [void](Restart-Unit $pane $unitLane $ps.unit $true $fg)
            } else {
                Raise-Once $ps 'deadloop' 'failure' $pane "Unit $($ps.unit) died $maxResumes times within an hour; not relaunched again" @{ tail = (Bottom $b 12) }
            }
            continue
        }
        if ($f -ne 'node') { continue }
        if ($ps.deadSince) { $ps.deadSince = ''; Write-Log $p "$pane  the session is alive again" }

        $tail = Get-Tail $pane 40
        if ($null -eq $tail) { continue }
        if (Step-AccountDialog $pane $ps $tail) { continue }
        $b = Bottom $tail 15
        $kind = Get-PaneKind $tail $pat
        $ps.lastKind = $kind; $ps.lastKindAt = (Get-Date).ToString('o')      # Step-Sleep reads these
        if ($kind -ne 'limit') { $ps.limitSince = '' }
        if ($ps.waitUntil) {
            # A wait is re-checked against the pane every poll: a wait that outlives its cause was how lanes stuck on
            # "usage limit" (the session was running again, the limit text had gone, or the reset time had been misread).
            $due = (Get-Date) -ge [datetime]$ps.waitUntil
            $selfClear = @('usage limit', 'API error') | Where-Object { "$($ps.waitWhy)" -like "$_*" }
            if ($selfClear -and $kind -eq 'running') {
                Write-Log $p "$pane  wait ($($ps.waitWhy)) cleared: the session is running again"
                $ps.waitUntil = ''; $ps.waitWhy = ''; $ps.lastChange = (Get-Date).ToString('o'); Set-Note $pane $ps ''; continue
            }
            if ("$($ps.waitWhy)" -eq 'usage limit' -and $kind -ne 'limit') {
                Write-Log $p "$pane  wait (usage limit) cleared: the limit text is gone from the pane ($kind)"
                $ps.waitUntil = ''; $ps.waitWhy = ''; $ps.lastChange = (Get-Date).ToString('o'); Set-Note $pane $ps ''
                if ($kind -eq 'idle') { [void](Send $pane 'continue') }   # nothing was sent after the reset: do it now
                continue
            }
            if (-not $due) { Set-Note $pane $ps "waiting ($($ps.waitWhy)) until $(([datetime]$ps.waitUntil).ToString('HH:mm'))"; continue }
            Write-Log $p "$pane  wait over ($($ps.waitWhy)): continue"
            $ps.waitUntil = ''; [void](Send $pane 'continue'); $ps.lastChange = (Get-Date).ToString('o'); Set-Note $pane $ps ''; continue
        }
        $norm = ($b -replace '\d', '')
        if ($norm -ne $ps.lastNorm) { $ps.lastNorm = $norm; $ps.lastChange = (Get-Date).ToString('o') }
        $quiet = (Since $ps.lastChange).TotalMinutes

        if ($kind -eq 'running') {
            if ($quiet -gt 1) { $ps.limitTries = 0 }
            $ps.apiTries = 0; $ps.nudgeCount = 0; Set-Note $pane $ps ''
            if ($quiet -gt $stallMin) { Raise-Once $ps "stall-$($ps.lastChange)" 'stalled' $pane "Unit $($ps.unit): a running step has shown no change for $([int]$quiet) min" @{ tail = (Bottom $b 12) } }
            continue
        }
        if ($kind -eq 'permission') {
            $opts = @(($b -split "`n") | ForEach-Object { if ($_ -match '^\s*[>❯]?\s*(\d)\.\s+(.+?)\s*$') { "$($Matches[1]). $($Matches[2])" } })
            $h = (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($norm))) -Algorithm MD5).Hash.Substring(0, 8)
            Raise-Once $ps "perm-$h" 'permission' $pane "Unit $($ps.unit) is waiting at a permission prompt" @{ tail = (Bottom $b 14); options = $opts }
            continue
        }
        if ($kind -eq 'trust') {                                      # later than the first 10 min (a lane that was moved to a profile that has not seen the repo)
            if ((Since $ps.trustAt).TotalSeconds -gt 15) { $ps.trustAt = (Get-Date).ToString('o'); $tr = if ($DryRun) { '[dry]' } else { Resolve-TrustDialog $pane }; Write-Log $p "$pane  the trust dialog was on screen: $tr" }
            continue
        }
        if ($kind -eq 'limit' -and (Test-Wmux)) {
            # On wmux the account switch owns a usage limit (Step-Accounts): here the banner is only recorded, so the account counts as full until
            # its reset even when the usage file is stale. A banner that outlives the recorded reset gets one "continue" every 10 min.
            $rp = Get-PaneProfile $pane
            if ($rp) {
                $rst = Get-ResetTime $b
                $until = if ($rst) { $rst.AddMinutes(3) } else { (Get-Date).AddMinutes(30) }
                if ($until -gt (Get-Date)) { if (-not $DryRun) { Set-ProfileLimit $p $rp $until }; Set-Note $pane $ps "the usage limit shows on $rp until $($until.ToString('HH:mm')): the account switch moves this lane" }
                elseif ((Since $ps.limitNudgeAt).TotalMinutes -gt 10) { $ps.limitNudgeAt = (Get-Date).ToString('o'); [void](Send $pane 'continue'); Write-Log $p "$pane  the limit banner is older than its reset: sent 'continue'" }
            }
            continue
        }
        if ($ast -and ($kind -eq 'limit' -or $kind -eq 'apierror')) {
            # Astera waits out a usage limit (and rolls to the other account), retries an API error and resumes: nothing to do here.
            Set-Note $pane $ps $(if ($kind -eq 'limit') { 'the usage limit shows: Astera handles it (waits for the reset or rolls the account)' } else { 'an API error shows: Astera retries it' })
            if ($kind -eq 'limit') {
                # Safety net under Astera's own "continuing automatically at <time>": a banner still on screen 8 min after some account has room
                # (the reset passed, or the PC slept through it) gets one "continue", then again every 10 min. A "continue" into a session that is
                # still limited only shows the banner again.
                if (-not $ps.limitSince) { $ps.limitSince = (Get-Date).ToString('o') }
                elseif ((Since $ps.limitSince).TotalMinutes -gt 8 -and (Since $ps.limitNudgeAt).TotalMinutes -gt 10 -and -not (Get-AccountsFullUntil $p)) {
                    [void](Send $pane 'continue'); $ps.limitNudgeAt = (Get-Date).ToString('o')
                    Write-Log $p "$pane  the limit banner is still up and an account has room: sent 'continue'"
                }
            }
            continue
        }
        if ($kind -eq 'limit') {
            $r = Get-ResetTime $b
            $target = if ($r) { $r.AddMinutes(3) } else { (Get-Date).AddMinutes(30) }
            if ($target -lt (Get-Date)) {
                # The reset time has passed but the banner is still there: try now, then back off 5, 10, ... 30 min.
                $target = if ([int]$ps.limitTries -eq 0) { Get-Date } else { (Get-Date).AddMinutes([Math]::Min(5 * [int]$ps.limitTries, 30)) }
            }
            $ps.limitTries = [int]$ps.limitTries + 1
            $ps.waitUntil = $target.ToString('o'); $ps.waitWhy = 'usage limit'
            Raise-Once $ps "limit-$($target.ToString('MMddHH'))" 'info' $pane "Usage limit: unit $($ps.unit) continues by itself at $($target.ToString('HH:mm'))" @{ push = ([int]$ps.limitTries -le 1) }
            continue
        }
        if ($kind -eq 'context') {
            if ($ps.compacted -ne $ps.launchId) {
                $ps.compacted = $ps.launchId; [void](SendCmd $pane '/compact')
                $ps.waitUntil = (Get-Date).AddMinutes(3).ToString('o'); $ps.waitWhy = 'after /compact'
                Write-Log $p "$pane  context full: /compact"
            } else {
                Write-Log $p "$pane  context full again: resume relaunch"
                [void](Restart-Unit $pane (Get-LaneOfUnit $p $ps.unit) $ps.unit $true $fg)
            }
            continue
        }
        if ($kind -eq 'apierror') {
            $backoff = @(30, 120, 300)
            if ($ps.apiTries -lt $backoff.Count) {
                $ps.waitUntil = (Get-Date).AddSeconds($backoff[$ps.apiTries]).ToString('o'); $ps.waitWhy = "API error, try $($ps.apiTries + 1)"
                $ps.apiTries++; Write-Log $p "$pane  API error: continue in $($backoff[$ps.apiTries - 1]) s"
            } else {
                Raise-Once $ps 'apierr' 'failure' $pane "Unit $($ps.unit): API errors persist after 3 retries" @{ tail = (Bottom $b 12) }
            }
            continue
        }
        if ($s -like 'ASK*') {
            $text = $s.Substring(3).Trim()
            $known = @(Read-JsonLines $p.Events | Where-Object { $_.pane -eq $pane -and $text -like "$($_.id)*" }).Count -gt 0
            if (-not $known) { Raise-Once $ps "ask-$text" 'question' $pane $(if ($text) { $text } else { '(the lane asked without text: read its pane)' }) @{ tail = (Bottom $b 10) }; continue }
            # Julian's question is still open: wait for him. Answered (the status can stay ASK): judged like any idle session below.
            if (@(Get-JulianOpen $p $pane).Count) { Set-Note $pane $ps "waiting for Julian's answer"; continue }
        }
        # Idle while its own background task runs (a long build or test): legitimate, judged like a running step.
        if ($kind -eq 'background') {
            if ($quiet -gt $stallMin) { Raise-Once $ps "bgstall-$($ps.lastChange)" 'stalled' $pane "Unit $($ps.unit): waiting on a background task with no change for $([int]$quiet) min" @{ tail = (Bottom $b 12) } }
            continue
        }
        # Idle (no turn running, no background shell, no question, no error, no hand-off, not cleared): the session ended
        # its turn too early. A ladder, each rung after $idleMin quiet minutes: nudge, a sharper nudge, a 'stopped' event for
        # the manager (with the ctl commands that fix it), then the event again every 4th nudge. Any change in the pane
        # (the lane answering) resets it, so a lane that works after a nudge is never escalated.
        if ($quiet -gt $idleMin) {
            $n = [int]$ps.nudgeCount
            $ps.nudgeCount = $n + 1; $ps.lastChange = (Get-Date).ToString('o'); $ps.nudged = $ps.launchId
            $askRef = if ($ast) { "$PSScriptRoot\ask.ps1" } else { '$env:DISK_ATLAS_LANES\ask.ps1' }
            $setStatus = if ($ast -or (Test-Wmux)) { "pwsh -NoProfile -File $PSScriptRoot\status.ps1 'HANDOFF <next>' (or 'LANE-DONE')" } else { 'ordo status HANDOFF <next> or LANE-DONE' }
            $msg = if ($n -eq 0) {
                "[supervisor] Your turn ended without the hand-off, LANE-DONE or an ask. If unit $($ps.unit) is done, do the end-of-session steps of the Rules; if you need Julian, use $askRef; otherwise continue the unit."
            } else {
                "[supervisor] You are still idle (nudge $($n + 1)). Do one of these now: continue unit $($ps.unit) with your next step; or finish it (progress entry with its Open block, then $setStatus as your last action); or ask Julian with ask.ps1. Do not answer with text only."
            }
            if ($n -ge 2) { Raise-Once $ps "stopped-$([int]($n / 4))" 'stopped' $pane "Unit $($ps.unit) is idle ($([int]$quiet) min each, $($n + 1) nudges, no shell running, not cleared). Manager: read the pane; ctl.ps1 -Do nudge -Pane $pane -Text '...' or -Do restart -Pane $pane" @{ tail = (Bottom $b 12) } }
            [void](Send $pane $msg)
            Set-Note $pane $ps "idle: nudge $($n + 1) sent"
        } elseif ($quiet -gt 2) { Set-Note $pane $ps "idle (no shell, not cleared): nudge after $idleMin min quiet" }
        } catch {
            # One lane's error must not stop the others or end the supervisor (a silent death left lanes stuck).
            $m = "ERROR in lane $lane ($pane): $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)"
            if ($script:lastErr -ne $m) { $script:lastErr = $m; Write-Log $p $m }
            $laneErrs[$pane] = [int]$laneErrs[$pane] + 1
            if ($laneErrs[$pane] -eq 20) { [void](Add-Event $p 'failure' $pane "The supervisor fails on this lane every poll: $m. Other lanes are unaffected. Try: ctl.ps1 -Do reset-pane -Pane $pane" @{ unit = $(if ($state.panes.ContainsKey($pane)) { $state.panes[$pane].unit }) }) }
        }
    }

    # Lane waves: while fewer than MaxLanes lanes run, start the next lane (LaneOrder) whose StartAfter units have passed.
    try { Start-WaveLane $fg } catch { Write-Log $p "ERROR starting a wave lane: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)" }

    # Run option sleep=on: every account at its limit and nothing working -> the PC sleeps until the first account frees up.
    try { Step-Sleep $fg $st $opts } catch { Write-Log $p "ERROR in the sleep check: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)" }

    # Every lane done: the final unit, once, in the plan's final pane.
    if ($p.Final -and -not $state.finalStarted -and -not $state.paused) {
        $open = @($p.LaneOrder | Where-Object { @($p.Skip) -notcontains $_ } | Where-Object { -not (Get-Ps (Get-PaneName $p $_)).done })
        if ($open.Count -eq 0) {
            $fp = Get-PaneName $p $p.Final.Pane
            $fps = Get-Ps $fp
            if (-not $fps.pending -and (Restart-Unit $fp 'Z' $p.Final.Units[0] $false $fg)) {
                if ($fps.pending) { $fps.pending.final = $true } else { $state.finalStarted = $true }
            }
        }
    }
    if (-not $DryRun) { Save-State $p $state }
    if ($script:Tui.On) { try { Update-TuiModel $state $st $fg $free } catch { } }
    if ($Once) { break }
    Wait-Tui $poll
}
} catch {
    $m = "FATAL: the supervisor stopped: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)`n$($_.ScriptStackTrace)"
    Add-Content -Path $p.Log -Value ('{0}  {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $m)
    try { Stop-Tui } catch { }
    Write-Host $m
    throw
} finally { Stop-Tui; if (-not $DryRun) { Add-Content -Path $p.Log -Value ('{0}  supervisor exiting' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) } }
