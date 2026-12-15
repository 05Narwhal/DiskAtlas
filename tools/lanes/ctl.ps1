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
param([Parameter(Mandatory)][string]$Plan, [switch]$Status, [string]$Do, [string]$Pane, [string]$Unit, [string]$Text,
      [double]$Minutes = 0, [string]$Why, [switch]$Send, [switch]$NoClear, [switch]$Resume, [switch]$Fresh, [switch]$Wait, [switch]$Log)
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

if ($Status -or -not $Do) {
    $hb = if (Test-Path $p.Heartbeat) { ((Get-Date) - [datetime](Get-Content $p.Heartbeat -Raw).Trim()).TotalSeconds } else { 99999 }
    $sp = if (Test-Path $p.Pid) { [int]((Get-Content $p.Pid -Raw).Trim()) } else { 0 }
    $alive = Test-PidAlive $sp
    $sv = if ($alive -and $hb -lt 120) { "RUNNING (pid $sp, heartbeat $([int]$hb) s ago)" } elseif ($alive) { "HUNG? (pid $sp, no heartbeat for $([int]$hb) s)" } else { "DOWN (no supervisor process; last heartbeat $([int]($hb / 60)) min ago): run tools\lanes\super.ps1" }
    "Supervisor: $sv"
    $state = Read-State $p
    $st = Get-Statuses; $fg = Get-Foregrounds
    if ($null -eq $st) { '(ordo does not answer from here: run this from inside an ordo pane to see live statuses)'; $st = @{}; $fg = @{} }
    $rows = foreach ($lane in $p.LaneOrder) {
        $pane = Get-PaneName $p $lane
        $ps = if ($state.panes.ContainsKey($pane)) { $state.panes[$pane] } else { $null }
        if (-not $ps) { [pscustomobject]@{ Pane = $pane; Unit = ''; Status = "$($st[$pane])"; Fg = "$($fg[$pane])"; State = 'not seen by the supervisor'; Quiet = '-' }; continue }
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

$valid = 'clear-wait', 'continue', 'set-wait', 'mark-done', 'reopen', 'force-pass', 'lift-hold', 'restart', 'force-handoff', 'nudge', 'send', 'set-unit', 'reset-pane', 'forget-raised', 'set-final'
if ($valid -notcontains $Do) { "REFUSED: unknown command '$Do'. Valid: $($valid -join ', ')"; exit 1 }
$pn = Resolve-PaneArg $Pane
if ($Do -ne 'set-final') {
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
