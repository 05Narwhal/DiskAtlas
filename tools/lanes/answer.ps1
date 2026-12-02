# The manager's side of an event: show it, deliver Julian's answer to the lane, or close it after a fix.
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Show e1128...            (the event in full: text, options, pane tail)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Id e1128... -Answer "Keep" (sends it to the lane, closes the event)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Id e1128... -Resolve "relaunched N3 with -Resume" (closes, sends nothing)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Open                      (every open event, one line each)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Left                      (what is left: lanes, holds, events, carried items)
# A permission event's answer is sent as typed (e.g. "1" or "2"), every other answer as
# "[Julian via manager, re <id>: "<the question>"] <answer>". A hand-off gate's Proceed / Accept / Move is not sent
# (the supervisor lifts its hold); its "Fix now" is.
param(
    [Parameter(Mandatory)][string]$Plan,
    [string]$Id, [string]$Show, [string]$Answer, [string]$Resolve, [switch]$Open, [switch]$Left
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan

if ($Open) {
    foreach ($e in (Get-OpenEvents $p)) { '{0} {1} {2} {3}: {4}' -f $e.id, $e.kind, $e.pane, $e.unit, $e.text }
    return
}
if ($Left) {
    # What is left, from the files only: each lane's state, open events, and the items the hand-off checks carried.
    $st = Get-Statuses
    $sv = if (Test-Path $p.State) { Get-Content $p.State -Raw | ConvertFrom-Json -AsHashtable } else { @{ panes = @{} } }
    foreach ($l in $p.LaneOrder) {
        $pane = Get-PaneName $p $l; $ps = $sv.panes[$pane]
        $holds = if ($ps -and $ps.holds) { (@($ps.holds.Keys | Where-Object { -not $ps.holds[$_].lifted }) -join ',') } else { '' }
        '{0}: status "{1}", unit {2}, done {3}, branch {4} {5}{6}' -f $pane, $(if ($st) { $st[$pane] } else { '?' }), $ps.unit, [bool]$ps.done,
            $p.Lanes[$l].Branch, $(if (Test-OnDev $p $p.Lanes[$l].Branch) { 'on dev' } else { 'NOT on dev' }), $(if ($holds) { ", held: $holds" })
    }
    "final started: $([bool]$sv.finalStarted)"
    $openEv = @(Get-OpenEvents $p | Where-Object { $_.kind -ne 'info' })   # not $open: that is the -Open switch
    "open events: $($openEv.Count)"; foreach ($e in $openEv) { '  {0} {1} {2} {3}: {4}' -f $e.id, $e.kind, $e.pane, $e.unit, $e.text }
    $items = @(Read-JsonLines $p.Ledger | Where-Object { $_.owner })
    "carried items: $($items.Count)"; foreach ($it in $items) { '  [{0}] {1} ({2} -> {3})' -f $it.kind, $it.text, $it.from, $it.owner }
    if (Test-Path $p.FinalCheck) { "final check: $($p.FinalCheck)" }
    return
}
$key = if ($Show) { $Show } else { $Id }
$ev = @(Read-JsonLines $p.Events | Where-Object { $_.id -eq $key }) | Select-Object -First 1
if (-not $ev) { throw "No event '$key' in $($p.Events)" }
if ($Show) { $ev | ConvertTo-Json -Depth 5; return }

if ($PSBoundParameters.ContainsKey('Answer')) {
    # The question goes with the answer: the session that reads it may not be the one that asked (a new unit,
    # a resume, a cleared context).
    $q = "$($ev.text)"; if ($q.Length -gt 300) { $q = $q.Substring(0, 300) + '…' }
    $msg = if ($ev.kind -eq 'permission') { $Answer } else { "[Julian via manager, re $($ev.id): `"$q`"] $Answer" }
    # A gate's Proceed / Accept / Move only lifts the supervisor's hold; the lane is not told (it would start a turn).
    # An admin event's Run / Refuse is for the runner: the lane gets the job's result instead (typing "Run" into it
    # could make it run the script itself, unelevated).
    $silent = (-not $ev.pane) -or ($ev.gate -and $Answer -match '^\s*(Proceed|Accept|Move)') -or ($ev.kind -eq 'admin')
    if (-not $silent) {
        if ($ev.gate -and $Answer -match '^\s*Fix') { $msg += " Fix the items in this session, rewrite your Open block, commit and fast-forward, then set your status again." }
        if (-not (Send-Pane $ev.pane $msg)) { throw "ordo could not send to $($ev.pane); the event stays open" }
    }
    Add-JsonLine $p.Answers ([ordered]@{ id = $ev.id; time = (Get-Date -Format 's'); answer = $Answer })
    Write-Log $p "ANSWER $($ev.id) -> $(if ($silent) { 'supervisor only' } else { $ev.pane }): $Answer"
    if ($silent) { "Closed $($ev.id) (no message to a lane: the supervisor acts on it)." } else { "Sent to $($ev.pane) and closed $($ev.id)." }
} elseif ($Resolve) {
    Add-JsonLine $p.Answers ([ordered]@{ id = $ev.id; time = (Get-Date -Format 's'); resolved = $Resolve })
    Write-Log $p "RESOLVED $($ev.id): $Resolve"
    "Closed $($ev.id)."
} else { throw 'Give -Answer, -Resolve or -Show.' }
