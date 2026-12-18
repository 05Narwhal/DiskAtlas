# The manager's side of an event: show it, deliver Julian's answer to the lane, or close it after a fix.
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Show e1128...            (the event in full: text, options, pane tail)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Id e1128... -Answer "Keep" (sends it to the lane, closes the event)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Id e1128... -Resolve "relaunched N3 with -Resume" (closes, sends nothing)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Open                      (every open event, one line each)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Left                      (what is left: lanes, holds, events, carried items)
# A permission event's answer is sent as typed (e.g. "1" or "2"), every other answer as
# "[Julian via manager, re <id>: "<the question>"] <answer>". A hand-off gate's Proceed / Accept / Move is not sent
# (the supervisor lifts its hold); its "Fix now" is.
#   ... -Id e1128... -Answer "Move to Z" -DecidedBy advisor -Because "why"    (the manager settled a TECHNICAL event itself: run option autonomy=auto,
#       and never a creative / scope / bug / irreversible one, a run or a review; the lane is told who decided; logged to decisions.md)
#   ... -Id e1128... -Resolve "deferred to the hand-check list" -DecidedBy manager -Because "why"   (closes and logs the same way)
#   ... -Relayed e1128...                  (the manager has put this event to Julian while he is away: it stays open, no more nudges for it)
#   ... -Decisions [-Last 30]              (what the manager decided on its own, newest last)
param(
    [Parameter(Mandatory)][string]$Plan,
    [string]$Id, [string]$Show, [string]$Answer, [string]$Resolve, [switch]$Open, [switch]$Left,
    [ValidateSet('', 'advisor', 'recommendation', 'manager')][string]$DecidedBy = '', [string]$Because = '',
    [string]$Relayed = '', [switch]$Decisions, [int]$Last = 30,
    # Julian's own words beside the option he picked (AskUserQuestion's notes or his "Other" text), verbatim.
    [string]$Notes = '',
    # Answer an event that already has an answer (Julian changed his mind). Never for a re-emitted event.
    [switch]$Force
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan

$decisionsFile = Join-Path $p.Data 'decisions.md'
function Add-Decision($ev, [string]$what, [string]$by, [string]$why) {
    # One bullet per decision the manager made without Julian: Julian reads it when he is back (answer.ps1 -Decisions).
    $q = "$($ev.text)" -replace '\s+', ' '; if ($q.Length -gt 220) { $q = $q.Substring(0, 220) + '…' }
    $line = '- {0}  {1}  {2} {3}  [{4}{5}]  {6}  =>  {7}  ({8}: {9})' -f (Get-Date -Format 'yyyy-MM-dd HH:mm'), $ev.id, $ev.pane, $ev.unit, $ev.kind, $(if ($ev.gate) { "/$($ev.gate)" }), $q, $what, $by, $why
    Add-Content -Path $decisionsFile -Value $line -Encoding utf8
}
if ($Decisions) {
    if (-not (Test-Path $decisionsFile)) { 'No decisions were made without Julian yet.'; return }
    Get-Content $decisionsFile -Encoding utf8 -Tail $Last
    return
}
if ($Relayed) {
    $rev = @(Read-JsonLines $p.Events | Where-Object { $_.id -eq $Relayed }) | Select-Object -First 1
    if (-not $rev) { throw "No event '$Relayed' in $($p.Events)" }
    if (@(Read-JsonLines $p.Answers | Where-Object { $_.id -eq $Relayed }).Count) { "$Relayed is already closed."; return }
    Add-JsonLine (Join-Path $p.Data 'relayed.jsonl') ([ordered]@{ id = $rev.id; time = (Get-Date -Format 's') })
    Write-Log $p "RELAYED $($rev.id) to Julian (stays open until he answers)"
    "Marked $($rev.id) as put to Julian: it stays open, and the supervisor stops nudging for it."
    return
}
if ($Open) {
    $rel = Get-RelayedIds $p
    foreach ($e in (Get-OpenEvents $p)) { '{0} {1} {2} {3}: {4}{5}' -f $e.id, $e.kind, $e.pane, $e.unit, $e.text, $(if ($rel.ContainsKey("$($e.id)")) { "  [relayed to Julian $($rel["$($e.id)"])]" }) }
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
    # Y3: the manager paraphrased answers ("Julian: ...", "Done. Julian ran it: ..."), answered one event with
    # Julian's reply to another, and dropped words from options. Only his option, or his words, go to the lane.
    $Answer = ($Answer -replace '\s*\(Recommended\)\s*$', '').Trim()
    $prior = @(Read-JsonLines $p.Answers | Where-Object { $_.id -eq $ev.id })
    if ($prior.Count -and -not $Force) { throw "$($ev.id) is already closed ($(($prior[-1].answer, $prior[-1].resolved | Where-Object { $_ }) -join '')). Do not answer it again; if Julian changed his mind, -Force." }
    if (-not $Answer) { throw 'Empty answer: pass the option Julian picked, or his own words.' }
    if ($Answer -match '^(?i)(julian\b|julian''s|he (said|says|answered)|the user)|(?i)\bjulian (ran|said|says|wants|answered)\b') {
        throw "Pass Julian's words, not a report about them ('$Answer'). The option he picked goes to -Answer, his own extra words to -Notes, unchanged. Your own notes go nowhere (or -Resolve for a fix event)."
    }
    if ($Answer -match '\s{2,}|<[a-z ]+>') { throw "The answer has a gap or a placeholder ('$Answer'): copy the option exactly as Julian picked it." }
    $opts = @($ev.options | Where-Object { $_ } | ForEach-Object { ("$_" -replace '\s*\(Recommended\)\s*$', '').Trim() })
    if ($ev.kind -eq 'permission') {
        if ($Answer -notmatch '^\d$') { throw "A permission answer is the option number only (e.g. 1), not '$Answer'." }
    } elseif ($opts.Count -and -not ($opts | Where-Object { $_ -eq $Answer }) -and $Answer -notmatch '^Other: ') {
        throw "'$Answer' is not one of $($ev.id)'s options: $($opts -join ' | '). Pass the option exactly, or 'Other: <Julian''s words verbatim>' when he typed his own answer. If his reply is about something else, do not answer this event: leave it open and act on what he said."
    }
    if ($DecidedBy) {
        # The manager settles it (with the advisor). Code-enforced limits, so a manager that misjudges cannot take Julian's decisions:
        $ro = Get-RunOptions $p
        if ($ro.autonomy -ne 'auto') { throw "Run option autonomy is '$($ro.autonomy)': Julian decides every event. Put this one to him." }
        if ($ev.kind -in 'run', 'review') { throw "A $($ev.kind) event needs Julian's hands or eyes: do not answer it. Defer it: answer.ps1 -Id $($ev.id) -Resolve 'deferred to the hand-check list' -DecidedBy manager -Because '...', and tell the lane to list it as an Open item owned by hand-check." }
        if ($ev.category -in 'creative', 'scope', 'bug', 'irreversible') { throw "The lane tagged this event '$($ev.category)': that is Julian's decision, not the manager's." }
        if (-not $Because -or $Because.Trim().Length -lt 10) { throw '-Because needs the reason in a sentence (what the advisor said): it goes into decisions.md for Julian.' }
        if ($ev.kind -eq 'permission') {
            $line = @($ev.options | Where-Object { "$_" -match "^\s*$([regex]::Escape($Answer))\." }) | Select-Object -First 1
            if ("$line" -match "(?i)don.t ask again|always|all (edits|commands)|allow all") { throw "Never pick a standing permission ('$line'): choose the single-use option, or put it to Julian." }
        }
    } elseif ($Because) { throw '-Because belongs with -DecidedBy.' }
    if ($Notes) { $Answer = "$Answer. Julian's note: $($Notes.Trim())" }
    # The question goes with the answer: the session that reads it may not be the one that asked (a new unit,
    # a resume, a cleared context).
    $q = "$($ev.text)"; if ($q.Length -gt 300) { $q = $q.Substring(0, 300) + '…' }
    $msg = if ($ev.kind -eq 'permission') { $Answer }
           elseif ($DecidedBy) { "[manager decision ($DecidedBy), Julian is away, re $($ev.id): `"$q`"] $Answer. Why: $Because" }
           else { "[Julian via manager, re $($ev.id): `"$q`"] $Answer" }
    # A gate's Proceed / Accept / Move only lifts the supervisor's hold; the lane is not told (it would start a turn).
    # An admin event's Run / Refuse is for the runner: the lane gets the job's result instead (typing "Run" into it
    # could make it run the script itself, unelevated).
    $silent = (-not $ev.pane) -or ($ev.gate -and $Answer -match '^\s*(Proceed|Accept|Move)') -or ($ev.kind -eq 'admin')
    if (-not $silent) {
        if ($ev.gate -and $Answer -match '^\s*Fix') { $msg += " Fix the items in this session, rewrite your Open block, commit and fast-forward, then set your status again." }
        if (-not (Send-Pane $ev.pane $msg)) { throw "could not send to $($ev.pane) ($($p.Transport)); the event stays open" }
    }
    $al = [ordered]@{ id = $ev.id; time = (Get-Date -Format 's'); answer = $Answer }
    if ($DecidedBy) { $al.decidedBy = $DecidedBy; $al.because = $Because }
    Add-JsonLine $p.Answers $al
    if ($DecidedBy) { Add-Decision $ev $Answer $DecidedBy $Because }
    Write-Log $p "ANSWER $($ev.id) -> $(if ($silent) { 'supervisor only' } else { $ev.pane }): $Answer$(if ($DecidedBy) { " (decided by $DecidedBy)" })"
    $qs = "$($ev.text)"; if ($qs.Length -gt 140) { $qs = $qs.Substring(0, 140) + '…' }
    # Echoed so the manager can see at once whether this answer belongs to this question.
    if ($silent) { "Closed $($ev.id) ($($ev.pane) $($ev.unit); no message to a lane: the supervisor or the runner acts on it). Q: $qs  A: $Answer" }
    else { "Sent to $($ev.pane) ($($ev.unit)) and closed $($ev.id). Q: $qs  A: $Answer" }
} elseif ($Resolve) {
    $rl = [ordered]@{ id = $ev.id; time = (Get-Date -Format 's'); resolved = $Resolve }
    if ($DecidedBy) { $rl.decidedBy = $DecidedBy; $rl.because = $Because }
    Add-JsonLine $p.Answers $rl
    if ($DecidedBy) { Add-Decision $ev $Resolve $DecidedBy $Because }
    Write-Log $p "RESOLVED $($ev.id): $Resolve"
    "Closed $($ev.id)."
} else { throw 'Give -Answer, -Resolve or -Show.' }
