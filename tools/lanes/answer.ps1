# The manager's side of an event: show it, deliver Julian's answer to the lane, or close it after a fix.
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Show e1128...            (the event in full: text, options, pane tail)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Id e1128... -Answer "Keep" (sends it to the lane, closes the event)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Id e1128... -Resolve "relaunched N3 with -Resume" (closes, sends nothing)
#   pwsh -File tools\lanes\answer.ps1 -Plan <plan> -Open                      (every open event, one line each)
# A permission event's answer is sent as typed (e.g. "1" or "2"), every other answer as
# "[Julian via manager, re <id>] <answer>".
param(
    [Parameter(Mandatory)][string]$Plan,
    [string]$Id, [string]$Show, [string]$Answer, [string]$Resolve, [switch]$Open
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan

if ($Open) {
    foreach ($e in (Get-OpenEvents $p)) { '{0} {1} {2} {3}: {4}' -f $e.id, $e.kind, $e.pane, $e.unit, $e.text }
    return
}
$key = if ($Show) { $Show } else { $Id }
$ev = @(Read-JsonLines $p.Events | Where-Object { $_.id -eq $key }) | Select-Object -First 1
if (-not $ev) { throw "No event '$key' in $($p.Events)" }
if ($Show) { $ev | ConvertTo-Json -Depth 5; return }

if ($PSBoundParameters.ContainsKey('Answer')) {
    $msg = if ($ev.kind -eq 'permission') { $Answer } else { "[Julian via manager, re $($ev.id)] $Answer" }
    if (-not (Send-Pane $ev.pane $msg)) { throw "ordo could not send to $($ev.pane); the event stays open" }
    Add-JsonLine $p.Answers ([ordered]@{ id = $ev.id; time = (Get-Date -Format 's'); answer = $Answer })
    Write-Log $p "ANSWER $($ev.id) -> $($ev.pane): $Answer"
    "Sent to $($ev.pane) and closed $($ev.id)."
} elseif ($Resolve) {
    Add-JsonLine $p.Answers ([ordered]@{ id = $ev.id; time = (Get-Date -Format 's'); resolved = $Resolve })
    Write-Log $p "RESOLVED $($ev.id): $Resolve"
    "Closed $($ev.id)."
} else { throw 'Give -Answer, -Resolve or -Show.' }
