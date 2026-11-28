# The lane supervisor: a plain loop, no model. Runs in its own ordo pane "<plan>-super" (start-all opens it).
# Every 15 s it reads `ordo status`, `ordo agents` and the bottom of each lane pane, and:
#   fixes by itself  HANDOFF -> next unit; LANE-DONE -> /clear; all lanes done -> final unit; a dead session
#                    (pane back at the shell) -> relaunch with the resume prompt; API errors -> "continue" with
#                    backoff; usage limit -> wait for the reset, then "continue"; full context -> /compact, then
#                    a resume relaunch; a session idle without hand-off -> one nudge; a dead manager -> relaunch;
#                    low memory -> no launches until RAM is free.
#   raises an event  (events.jsonl, which the Haiku manager watches) for what needs judgment or Julian:
#                    permission prompts, raw ASK statuses, launch or command failures, stalls, repeated failures.
# All state is persisted in state.json, so a restart never skips or repeats a hand-off or an event.
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\supervise.ps1 -Plan tools\y3\plan.psd1 [-DryRun] [-Once]
param([Parameter(Mandatory)][string]$Plan, [switch]$DryRun, [switch]$Once)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
$pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')
$launch = Join-Path $PSScriptRoot 'launch.ps1'
$poll = 15; $idleMin = 8; $stallMin = 45; $maxResumes = 2
$state = Read-State $p
$ordoFails = 0; $lowMemAt = [datetime]::MinValue
$now = Get-Date

function Get-Ps([string]$pane) {
    if (-not $state.panes.ContainsKey($pane)) {
        $state.panes[$pane] = @{ unit = ''; launchId = 0; launchedAt = (Get-Date).ToString('o'); handled = ''; done = $false
            resumes = @(); nudged = -1; compacted = -1; lastNorm = ''; lastChange = (Get-Date).ToString('o')
            apiTries = 0; waitUntil = ''; waitWhy = ''; raised = @{}; deferSince = '' }
    }
    $state.panes[$pane]
}
function Since([string]$iso) { if (-not $iso) { return [timespan]::MaxValue }; (Get-Date) - [datetime]$iso }
function Send([string]$pane, [string]$text) {
    if ($DryRun) { Write-Log $p "[dry] send $pane : $text"; return $true }
    Send-Pane $pane $text
}
function Raise-Once($ps, [string]$key, [string]$kind, [string]$pane, [string]$text, [hashtable]$extra = @{}) {
    $k = "$($ps.launchId)|$key"
    if ($ps.raised.ContainsKey($k)) { return }
    $ps.raised[$k] = $true
    $extra.unit = $ps.unit
    if ($DryRun) { Write-Log $p "[dry] event $kind $pane : $text"; return }
    [void](Add-Event $p $kind $pane $text $extra)
}
function Bottom([string]$tail, [int]$n = 15) {
    (($tail -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -Last $n) -join "`n"
}
function Restart-Unit([string]$pane, [string]$lane, [string]$unit, [bool]$resume, $fg) {
    $ps = Get-Ps $pane
    if ((Get-FreeMemGB) -lt $p.MinFreeGB) {
        if (-not $ps.deferSince) { $ps.deferSince = (Get-Date).ToString('o'); Write-Log $p "$pane  $unit deferred: low memory" }
        elseif ((Since $ps.deferSince).TotalMinutes -gt 15) { Raise-Once $ps "lowmem-$unit" 'info' $pane "Launch of $unit waits for free memory ($(Get-FreeMemGB) GB free, $($p.MinFreeGB) needed)" @{ push = $true } }
        return $false
    }
    $ps.deferSince = ''
    if ($fg -and $fg[$pane] -eq 'node') {
        [void](Send $pane '/exit')
        $back = $false
        for ($i = 0; $i -lt 9 -and -not $DryRun; $i++) {
            Start-Sleep -Seconds 10
            $f = Get-Foregrounds
            if ($f -and $f[$pane] -eq 'shell') { $back = $true; break }
            if ($i -eq 4) { [void](Send $pane '/exit') }
        }
        if (-not $back -and -not $DryRun) { Raise-Once $ps "noexit-$unit" 'failure' $pane "Could not leave the claude session to start $unit (/exit sent twice)"; return $false }
    }
    $cmd = "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane $lane -Unit $unit" + $(if ($resume) { ' -Resume' } else { '' })
    [void](Send $pane $cmd)
    if ($resume) { $ps.resumes = @(@($ps.resumes) + (Get-Date).ToString('o')) }
    $ps.unit = $unit; $ps.launchId = [int]$ps.launchId + 1; $ps.launchedAt = (Get-Date).ToString('o'); $ps.done = $false
    $ps.nudged = -1; $ps.compacted = -1; $ps.apiTries = 0; $ps.waitUntil = ''; $ps.lastChange = (Get-Date).ToString('o'); $ps.raised = @{}
    Write-Log $p "$pane  $unit launched$(if ($resume) { ' (resume)' })"
    $true
}
function Get-ResetTime([string]$text) {
    if ($text -notmatch $pat.ResetTime) { return $null }
    $t = $Matches['t'] -replace '\s', ''
    $d = $null
    foreach ($f in 'h:mmtt', 'htt', 'H:mm', 'HH:mm') { try { $d = [datetime]::ParseExact($t, $f, [Globalization.CultureInfo]::InvariantCulture); break } catch { } }
    if (-not $d) { return $null }
    $r = (Get-Date).Date.Add($d.TimeOfDay); if ($r -lt (Get-Date)) { $r = $r.AddDays(1) }
    $r
}

Write-Log $p "supervisor started$(if ($DryRun) { ' (dry run)' }) for $($p.PlanFile)"
while ($true) {
    Set-Content -Path $p.Heartbeat -Value (Get-Date).ToString('o')
    $st = Get-Statuses; $fg = Get-Foregrounds
    if ($null -eq $st -or $null -eq $fg) {
        $ordoFails++
        if ($ordoFails -eq 4) { [void](Add-Event $p 'info' '' 'The ordo daemon does not answer (4 polls in a row). Lanes keep running; the supervisor is blind until it answers.' @{ push = $true }) }
        if ($Once) { break }; Start-Sleep -Seconds $poll; continue
    }
    $ordoFails = 0
    $free = Get-FreeMemGB
    if ($free -lt 2 -and ((Get-Date) - $lowMemAt).TotalMinutes -gt 30) {
        $lowMemAt = Get-Date
        [void](Add-Event $p 'info' '' "Low memory: $free GB free. Builds and tests may be killed." @{ push = $true })
    }

    # The manager pane: relaunch it when its claude has exited (at most 3 times an hour).
    $mp = Get-PaneName $p 'M'; $mps = Get-Ps $mp
    if ($fg[$mp] -eq 'shell' -and @($mps.resumes | Where-Object { (Since $_).TotalHours -lt 1 }).Count -lt 3) {
        [void](Send $mp "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane M")
        $mps.resumes = @(@($mps.resumes) + (Get-Date).ToString('o')); Write-Log $p "$mp  manager relaunched"
    }

    foreach ($lane in $p.LaneOrder) {
        $pane = Get-PaneName $p $lane
        if (-not $fg.ContainsKey($pane)) { continue }            # lane not opened in this run
        $ps = Get-Ps $pane
        $s = "$($st[$pane])".Trim(); $f = $fg[$pane]
        if (-not $ps.unit -and $s -match '^(WORKING|ASK)\s+([A-Z]\d+\w*)') { $ps.unit = $Matches[2] }

        if ($s -match '^HANDOFF\s+(\S+)') {
            $next = $Matches[1]
            # The key holds the launch id of the session that set it: a restart of this script never repeats or
            # skips a hand-off, and the next unit's own HANDOFF (after its launch) is a new key.
            if ($ps.handled -ne "$s|$($ps.launchId)" -and $ps.handled -ne "$s|$([int]$ps.launchId - 1)") {
                $key = "$s|$($ps.launchId)"
                $nl = Get-LaneOfUnit $p $next
                if (-not $nl) { $ps.handled = $key; Raise-Once $ps "badunit-$next" 'failure' $pane "Handed off to '$next', which is not a unit of the plan"; continue }
                if (Restart-Unit $pane $nl $next $false $fg) { $ps.handled = $key }
                continue
            }
            # Already launched. The status stays HANDOFF until the new session sets WORKING: after 2 minutes the
            # health checks below judge it (a failed launch shows as a shell, a silent session as idle).
        }
        if ($s -match 'LANE-DONE') {
            if (-not $ps.done) { $ps.done = $true; [void](Send $pane '/clear'); Write-Log $p "$pane  LANE-DONE, cleared" }
            continue
        }
        if ($s -match '^PAUSED') { continue }                     # Julian paused it: left alone until resumed
        if ($ps.done -or (Since $ps.launchedAt).TotalSeconds -lt 120) { continue }
        if (-not $s -or $s -eq '-') { if ($ps.launchId -eq 0) { continue } }

        if ($f -eq 'shell') {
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

        $tail = Read-Pane $pane 40
        if ($null -eq $tail) { continue }
        $b = Bottom $tail 15
        if ($ps.waitUntil) {
            if ((Get-Date) -lt [datetime]$ps.waitUntil) { continue }
            Write-Log $p "$pane  wait over ($($ps.waitWhy)): continue"
            $ps.waitUntil = ''; [void](Send $pane 'continue'); $ps.lastChange = (Get-Date).ToString('o'); continue
        }
        $norm = ($b -replace '\d', '')
        if ($norm -ne $ps.lastNorm) { $ps.lastNorm = $norm; $ps.lastChange = (Get-Date).ToString('o') }
        $quiet = (Since $ps.lastChange).TotalMinutes
        $kind = Get-PaneKind $tail $pat

        if ($kind -eq 'running') {
            $ps.apiTries = 0
            if ($quiet -gt $stallMin) { Raise-Once $ps "stall-$($ps.lastChange)" 'stalled' $pane "Unit $($ps.unit): a running step has shown no change for $([int]$quiet) min" @{ tail = (Bottom $b 12) } }
            continue
        }
        if ($kind -eq 'permission') {
            $opts = @(($b -split "`n") | ForEach-Object { if ($_ -match '^\s*[>❯]?\s*(\d)\.\s+(.+?)\s*$') { "$($Matches[1]). $($Matches[2])" } })
            $h = (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($norm))) -Algorithm MD5).Hash.Substring(0, 8)
            Raise-Once $ps "perm-$h" 'permission' $pane "Unit $($ps.unit) is waiting at a permission prompt" @{ tail = (Bottom $b 14); options = $opts }
            continue
        }
        if ($kind -eq 'limit') {
            $r = Get-ResetTime $b; if (-not $r) { $r = (Get-Date).AddMinutes(30) }
            $ps.waitUntil = $r.AddMinutes(3).ToString('o'); $ps.waitWhy = 'usage limit'
            Raise-Once $ps "limit-$($r.ToString('MMddHH'))" 'info' $pane "Usage limit: unit $($ps.unit) continues by itself at $($r.AddMinutes(3).ToString('HH:mm'))" @{ push = $true }
            continue
        }
        if ($kind -eq 'context') {
            if ($ps.compacted -ne $ps.launchId) {
                $ps.compacted = $ps.launchId; [void](Send $pane '/compact')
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
            $known = @(Get-OpenEvents $p | Where-Object { $_.pane -eq $pane -and $text -like "$($_.id)*" }).Count -gt 0
            if (-not $known) { Raise-Once $ps "ask-$text" 'question' $pane $(if ($text) { $text } else { '(the lane asked without text: read its pane)' }) @{ tail = (Bottom $b 10) } }
            continue
        }
        # Idle while its own background task runs (a long build or test): legitimate, judged like a running step.
        if ($kind -eq 'background') {
            if ($quiet -gt $stallMin) { Raise-Once $ps "bgstall-$($ps.lastChange)" 'stalled' $pane "Unit $($ps.unit): waiting on a background task with no change for $([int]$quiet) min" @{ tail = (Bottom $b 12) } }
            continue
        }
        # Idle with no question, no error and no hand-off: the session ended its turn too early.
        if ($quiet -gt $idleMin) {
            if ($ps.nudged -ne $ps.launchId) {
                $ps.nudged = $ps.launchId; $ps.lastChange = (Get-Date).ToString('o')
                [void](Send $pane "[supervisor] Your turn ended without the hand-off, LANE-DONE or an ask. If unit $($ps.unit) is done, do the end-of-session steps of the Rules; if you need Julian, use `$env:DISK_ATLAS_LANES\ask.ps1; otherwise continue the unit.")
                Write-Log $p "$pane  idle $([int]$quiet) min: nudged"
            } else {
                Raise-Once $ps 'stopped' 'stopped' $pane "Unit $($ps.unit) is idle again after a nudge" @{ tail = (Bottom $b 12) }
            }
        }
    }

    # Every lane done: the final unit, once, in the plan's final pane.
    if ($p.Final -and -not $state.finalStarted) {
        $open = @($p.LaneOrder | Where-Object { @($p.Skip) -notcontains $_ } | Where-Object { -not (Get-Ps (Get-PaneName $p $_)).done })
        if ($open.Count -eq 0) {
            $fp = Get-PaneName $p $p.Final.Pane
            if (Restart-Unit $fp 'Z' $p.Final.Units[0] $false $fg) { $state.finalStarted = $true }
        }
    }
    if (-not $DryRun) { Save-State $p $state }
    if ($Once) { break }
    Start-Sleep -Seconds $poll
}
