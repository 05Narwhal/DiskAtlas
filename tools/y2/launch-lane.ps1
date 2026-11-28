# Starts one Y2 lane session (or the manager) with the right model, effort, name and prompt.
# Usage: pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y2\launch-lane.ps1 -Lane H -Unit H2
#        pwsh ... -Lane Z -Unit Z        (final checks, main checkout)
#        pwsh ... -Lane M                (the Haiku manager)
param(
    [Parameter(Mandatory)][ValidateSet('H', 'T', 'D', 'L', 'B', 'U', 'Z', 'M')][string]$Lane,
    [string]$Unit = ''
)
$ErrorActionPreference = 'Stop'
$repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
$effort = @{
    H1 = 'medium'; H2 = 'high'; H3 = 'high'; H4 = 'high'; H5 = 'high'
    T1 = 'medium'; T2 = 'high'; T3 = 'high'
    D1 = 'high'; D2 = 'medium'; D3 = 'high'; D4 = 'high'
    L1 = 'high'; L2 = 'medium'; L3 = 'medium'
    B1 = 'medium'; B2 = 'medium'; B3 = 'high'
    U1 = 'medium'; U2 = 'medium'; U3 = 'high'
    Z = 'medium'; Z2 = 'medium'
}
$name = "[Y2 - $Lane] Disk Atlas"   # lane letter: H T D L B U, Z final, M manager
$env:CARGO_BUILD_JOBS = '4'

if ($Lane -eq 'M') {
    Set-Location $repo
    $env:CLAUDE_CODE_DISABLE_ADVISOR_TOOL = '1'   # the manager never calls the Opus advisor
    # Haiku supervisor: the waiting is done by manager.ps1 (a script it starts in the background), not by the model.
    claude --model haiku --effort low -n $name "--remote-control=$name" 'Read tools/y2/manager.md and do exactly what it says.'
    exit $LASTEXITCODE
}

if (-not $effort.ContainsKey($Unit)) { throw "Unknown unit '$Unit'" }
if ($Unit -notlike 'Z*' -and $Unit.Substring(0, 1) -ne $Lane) { throw "Unit $Unit is not in lane $Lane" }

$l = $Lane.ToLower()
$wt = Join-Path $repo ".worktrees\y2-$l"
Set-Location ($(if ($Lane -ne 'Z' -and (Test-Path $wt)) { $wt } else { $repo }))

if ($Unit -eq 'Z2') {
    $prompt = 'Unit Z2 of .claude/docs/y2-lanes.md (the part of unit Z that Z handed off: the docs site and the hand-check list). Read the Rules and the Unit Z section there, then the Z entry in .claude/docs/y2-progress/lane-z.md. The spec is approved: no process skills. End with the hand-off block and the ordo status the Rules name.'
} elseif ($Lane -eq 'Z') {
    $prompt = 'Unit Z of .claude/docs/y2-lanes.md. Read the Rules and the Unit Z section there, then the last entry of each .claude/docs/y2-progress/lane-*.md. The spec is approved: no process skills. End with the hand-off block and the ordo status the Rules name.'
} else {
    $prompt = "Lane $Lane of .claude/docs/y2-lanes.md. Do unit $Unit only. Read the Rules there, then .claude/docs/y2-progress/lane-$l.md if it exists, then spec §0, §1 and your lane's section. The spec is approved: no process skills. Use the advisor only at the moments the Rules name. End with the hand-off block and the ordo status the Rules name."
}
# --remote-control: every session is also reachable from the Claude app / claude.ai/code.
claude --model sonnet --effort $effort[$Unit] -n $name "--remote-control=$name" $prompt
exit $LASTEXITCODE
