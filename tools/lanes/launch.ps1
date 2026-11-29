# Starts one lane session, the final unit, the Haiku manager or the supervisor, from a plan file.
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\launch.ps1 -Plan tools\y3\plan.psd1 -Lane N -Unit N3
#   ... -Lane N -Unit N3 -Resume        (the unit's previous session died: the resume prompt is appended)
#   ... -Lane Z -Unit Z                  (final unit, main checkout)
#   ... -Lane M                          (the Haiku manager)    ... -Lane S!   (the supervisor loop, no model)
param(
    [Parameter(Mandatory)][string]$Plan,
    [Parameter(Mandatory)][string]$Lane,
    [string]$Unit = '',
    [switch]$Resume
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
foreach ($k in $p.Env.Keys) { Set-Item "env:$k" $p.Env[$k] }
$env:DISK_ATLAS_PLAN = $p.PlanFile
$env:DISK_ATLAS_LANES = $PSScriptRoot           # lanes call $env:DISK_ATLAS_LANES\ask.ps1, whatever their worktree has
$env:DISK_ATLAS_LANE = $Lane
$env:DISK_ATLAS_UNIT = $Unit
$name = "[$($p.Title) - $Lane] Disk Atlas"

if ($Lane -eq 'S!') {
    Set-Location $p.Repo
    & (Join-Path $PSScriptRoot 'supervise.ps1') -Plan $p.PlanFile
    exit $LASTEXITCODE
}
if ($Lane -eq 'M') {
    Set-Location $p.Repo
    $env:CLAUDE_CODE_DISABLE_ADVISOR_TOOL = '1'   # the manager never calls the Opus advisor
    claude --model $p.Manager.Model --effort $p.Manager.Effort -n $name "--remote-control=$name" "Read tools/lanes/manager.md and do exactly what it says. Plan file: $($p.PlanFile)"
    exit $LASTEXITCODE
}

$isFinal = $p.Final -and @($p.Final.Units) -contains $Unit
if (-not $isFinal) {
    if (-not $p.Lanes.ContainsKey($Lane)) { throw "Lane '$Lane' is not in $($p.PlanFile)" }
    if (@($p.Lanes[$Lane].Units) -notcontains $Unit) { throw "Unit '$Unit' is not in lane $Lane of $($p.PlanFile)" }
}
if (-not $p.Effort.ContainsKey($Unit)) { throw "Unit '$Unit' has no effort in $($p.PlanFile)" }

$lower = $Lane.ToLower()
$wt = Join-Path $p.Repo ".worktrees\$($p.Name)-$lower"
Set-Location ($(if (-not $isFinal -and (Test-Path $wt)) { $wt } else { $p.Repo }))

$template = if ($isFinal) { $p.Prompts[$Unit] } else { $p.Prompts.Unit }
$prompt = $template
if ($Resume) { $prompt = "$prompt $($p.Prompts.Resume)" }
$prompt = $prompt.Replace('{lane}', $Lane).Replace('{lower}', $lower).Replace('{unit}', $Unit).Replace('{doc}', $p.PlanDoc).Replace('{progress}', $p.Progress)

# What earlier hand-offs carried to this unit (supervise.ps1's gate writes the ledger). The first final unit also
# gets every item owned by hand-check (and the plan's other GateOwners), to resolve or put on the hand-check list.
$owners = @($Unit)
if ($isFinal -and $Unit -eq @($p.Final.Units)[0]) { $owners += @($p.GateOwners) }
$carried = @(Read-JsonLines $p.Ledger | Where-Object { $_.owner -and $owners -contains $_.owner })
if ($carried.Count) {
    $list = ($carried | Select-Object -First 20 | ForEach-Object {
            $t = "$($_.text)"; if ($t.Length -gt 220) { $t = $t.Substring(0, 220) + '…' }
            "($($_.kind), from $($_.from), owner $($_.owner)) $t" }) -join ' ;; '
    $more = if ($carried.Count -gt 20) { " (and $($carried.Count - 20) more in $($p.Ledger))" } else { '' }
    $prompt = "$prompt Carried to you by earlier hand-offs, each to finish or to list again in your Open block with a new owner: $list$more."
}
# Julian's questions from this pane that are still open: their answers arrive in this session.
$pane = Get-PaneName $p $(if ($isFinal) { $p.Final.Pane } else { $Lane })
$asked = @(Get-JulianOpen $p $pane)
if ($asked.Count) {
    $q = ($asked | ForEach-Object { "$($_.id) ($($_.unit)): $($_.text)" }) -join ' ;; '
    $prompt = "$prompt Questions to Julian from this lane are still open; the answer arrives here as '[Julian via manager, re <id> ...]', so act on it when it comes: $q."
}
# The status says this session has started, so the supervisor reads a later HANDOFF as this session's own.
try { & ordo status "WORKING $Unit" 2>&1 | Out-Null } catch { }

$model = if (@($p.OpusUnits) -contains $Unit) { 'opus' } else { $p.Model }
# --remote-control: every session is also reachable from the Claude app / claude.ai/code.
claude --model $model --effort $p.Effort[$Unit] -n $name "--remote-control=$name" $prompt
exit $LASTEXITCODE
