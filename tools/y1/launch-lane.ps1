# Starts one Y1 lane session (or the manager) with the right model, effort, name and prompt.
# Usage: pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y1\launch-lane.ps1 -Lane S -Unit S1
#        pwsh ... -Lane Z -Unit Z        (final checks, main checkout)
#        pwsh ... -Lane M                (the Haiku manager)
param(
    [Parameter(Mandatory)][ValidateSet('S', 'T', 'W', 'F', 'V', 'U', 'Z', 'M')][string]$Lane,
    [string]$Unit = ''
)
$ErrorActionPreference = 'Stop'
$repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
$effort = @{
    S1 = 'high'; S2 = 'high'; S3 = 'medium'; S4 = 'medium'
    T1 = 'high'; T2 = 'medium'; T3 = 'medium'
    W1 = 'high'; W2 = 'high'; W3 = 'medium'
    F1 = 'high'; F2 = 'medium'; F3 = 'medium'
    V1 = 'high'; V2 = 'medium'; V3 = 'medium'
    U1 = 'medium'; U2 = 'medium'; U3 = 'high'
    Z = 'medium'
}
$name = "[Y1 - $Lane] Disk Atlas"   # lane letter: S T W F V U, Z final, M manager
$env:CARGO_BUILD_JOBS = '4'

if ($Lane -eq 'M') {
    Set-Location $repo
    $env:CLAUDE_CODE_DISABLE_ADVISOR_TOOL = '1'   # the manager never calls the Opus advisor
    # Haiku supervisor: the waiting is done by manager.ps1 (a script it starts in the background), not by the model.
    claude --model haiku --effort low -n $name "--remote-control=$name" 'Read tools/y1/manager.md and do exactly what it says.'
    exit $LASTEXITCODE
}

if (-not $effort.ContainsKey($Unit)) { throw "Unknown unit '$Unit'" }
if ($Unit -ne 'Z' -and $Unit.Substring(0, 1) -ne $Lane) { throw "Unit $Unit is not in lane $Lane" }

$l = $Lane.ToLower()
$wt = Join-Path $repo ".worktrees\y1-$l"
Set-Location ($(if ($Lane -ne 'Z' -and (Test-Path $wt)) { $wt } else { $repo }))

if ($Lane -eq 'Z') {
    $prompt = 'Unit Z of .claude/docs/y1-lanes.md. Read the Rules and the Unit Z section there, then the last entry of each .claude/docs/y1-progress/lane-*.md. The spec is approved: no process skills. End with the hand-off block and the ordo status the Rules name.'
} else {
    $prompt = "Lane $Lane of .claude/docs/y1-lanes.md. Do unit $Unit only. Read the Rules there, then .claude/docs/y1-progress/lane-$l.md if it exists, then spec §0, §1 and your lane's section. The spec is approved: no process skills. Use the advisor only at the moments the Rules name. End with the hand-off block and the ordo status the Rules name."
}
# --remote-control: every session is also reachable from the Claude app / claude.ai/code.
claude --model sonnet --effort $effort[$Unit] -n $name "--remote-control=$name" $prompt
exit $LASTEXITCODE
