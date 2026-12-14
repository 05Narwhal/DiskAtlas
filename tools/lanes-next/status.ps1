# A lane's status under the Astera transport (the replacement for `ordo status "..."`):
#   pwsh -NoProfile -File "$env:DISK_ATLAS_LANES\status.ps1" 'WORKING E3'      (also HANDOFF <next>, LANE-DONE, PAUSED <unit>)
# Writes <Data>\status\<pane>.json {text, at (ISO-8601 UTC)}, which the supervisor, ctl.ps1 and answer.ps1 read. The plan, the
# lane and the unit come from the environment when set, else from the active-plan pointer (start-all.ps1 writes it) and the
# folder this runs in (a lane's worktree, or the repo for the final unit). -Pane overrides the pane; -Plan the plan file.
param([Parameter(Mandatory, Position = 0)][string]$Text, [string]$Plan = '', [string]$Pane = '', [string]$Lane = '')
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
if (-not $Pane -and $Lane) { $Pane = if ($Lane.ToUpper() -eq 'Z' -and $p.Final) { Get-PaneName $p $p.Final.Pane } else { Get-PaneName $p $Lane } }   # explicit form: status.ps1 -Lane N 'WORKING N1'
if (-not $Pane) {
    $ctx = Get-LaneContext $p
    $Pane = $ctx.Pane
    if (-not $Pane) { throw "Could not tell which lane this is from the folder '$((Get-Location).Path)'. Run it from your lane worktree, or pass -Pane <plan>-<lane>." }
}
Set-LaneStatus $p $Pane $Text
"status of ${Pane}: $Text"
