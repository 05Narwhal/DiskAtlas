# Starts one lane session, the final unit, the manager or the supervisor, from a plan file.
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\launch.ps1 -Plan tools\y3\plan.psd1 -Lane N -Unit N3
#   ... -Lane N -Unit N3 -Resume        (the unit's previous session died: the resume prompt is appended)
#   ... -Lane Z -Unit Z                  (final unit, main checkout)
#   ... -Lane M                          (the manager)    ... -Lane S!   (the supervisor loop, no model)
param(
    [Parameter(Mandatory)][string]$Plan,
    [Parameter(Mandatory)][string]$Lane,
    [string]$Unit = '',
    [switch]$Resume,
    [switch]$PromptOnly       # -Lane M only: the manager session is alive but never took its prompt; send just the prompt again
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
    if (Test-Astera) { & (Join-Path $PSScriptRoot 'supervise.ps1') -Plan $p.PlanFile -Plain }      # a hidden process: no screen to draw
    else { & (Join-Path $PSScriptRoot 'supervise.ps1') -Plan $p.PlanFile }
    exit $LASTEXITCODE
}
if ($Lane -eq 'M' -and (Test-Astera)) {
    # The manager as an Astera session titled <plan>-manager. Created without a prompt, so that /remote-control (Julian's phone)
    # is typed into an idle session; the prompt follows it. -Resume (the supervisor recreating a dead or stuck manager) adds
    # the resume text. Astera sends text once the session is quiet, so each step waits for the session to show its input box.
    $mgr = Get-PaneName $p 'M'
    $first = "Read $(Join-Path $PSScriptRoot 'manager.md') and do exactly what it says (it names scripts as tools/lanes/...: they are the ones in $PSScriptRoot). Plan file: $($p.PlanFile)"
    $first += " Transport: Astera, not ordo. Lane sessions are Astera sessions titled <plan>-<lane>; the ordo MCP tools (read_pane, send_message, broadcast, interrupt, list_agents) do not exist here: use `pwsh -NoProfile -File $PSScriptRoot\pane.ps1 -Plan $($p.PlanFile) -Pane <lane or pane name> -Read [-Lines n] | -Send `"text`" | -Interrupt | -List` instead (-Send to every lane: -Pane all). A lane's status is read from <Data>\status by ctl.ps1 -Status / answer.ps1 -Left. The supervisor runs as a hidden process (super.ps1 starts it), not in a pane. The admin runner's view is a normal window, not a pane."
    if ($Resume) { $first += " You are a RECREATED manager (the previous manager session died or got stuck): your context is empty. Read $($p.Events), $($p.Answers) and `pwsh -File $PSScriptRoot\answer.ps1 -Plan $($p.PlanFile) -Open`, then carry on exactly where it left off: arm the watch with -All, handle every open event, do not repeat an answer that has a line in answers.jsonl." }
    # manager-prompt.ok says the manager took its prompt: the supervisor sends the prompt again (-PromptOnly) when a live manager lacks it.
    $okFile = Join-Path $p.Data 'manager-prompt.ok'
    # The prompt goes in a file and the session gets one short line (Astera's guide: a long send is read as pasted text).
    $pdir = Join-Path $p.Data 'prompts'; New-Item -ItemType Directory -Force $pdir | Out-Null
    $pfile = Join-Path $pdir ('{0}-{1}.md' -f $mgr, (Get-Date -Format 'yyyyMMdd-HHmmss'))
    Set-Content -Path $pfile -Value $first -Encoding utf8
    $line = "Your task is in the file $pfile . Read it now and do exactly what it says; it is your first prompt."
    $ready = $false
    if ($PromptOnly) {
        $s = Find-AsteraSession $mgr
        if (-not $s -or -not $s.alive) { throw "manager: no live session to send the prompt to" }
    } else {
        Remove-Item $okFile -ErrorAction SilentlyContinue
        Set-Content -Path (Join-Path $p.Data 'manager-launched.txt') -Value (Get-Date).ToString('o')    # the supervisor judges the prompt only from this moment
        $s = Start-LaneSession $p $mgr $p.Repo '' $p.Manager.Model $p.Manager.Effort      # sets the model and effort through /model and /effort
        $ready = Wait-PaneIdle $mgr 80
        if ($ready) {
            [void](Send-Pane $mgr '/remote-control')
            # The bridge takes about 10 s to come up and a send into it is lost (2026-12-15): wait for its "is active" line, then for the input box.
            # A question about enabling Remote Control is answered yes (Resolve-RemoteControlPrompt) before the screen is judged: a screen that
            # says "not enabled ... would you like to enable it?" must not end the wait.
            for ($i = 0; $i -lt 25; $i++) {
                Start-Sleep -Seconds 2
                if (Resolve-RemoteControlPrompt $mgr) { continue }
                if ("$(Read-Pane $mgr 30)" -match 'remote-control is active|Remote Control.{0,20}(fail|unavailable)') { break }
            }
            [void](Wait-PaneIdle $mgr 40)
            # The phone lists a Remote Control session under the session's own name (a random one otherwise): give it the Astera tab's title,
            # "[Y5-M] Disk-Atlas". Typed alone, after /remote-control: with the name as an argument to /remote-control the model took it
            # for a prompt (2026-12-15). /rename may run a short turn of its own, so wait for the input box again before the prompt.
            [void](Send-Pane $mgr "/rename $(Get-SessionTitle $p $mgr)")
            Start-Sleep -Seconds 3
            [void](Wait-PaneIdle $mgr 40)
        } else { Write-Host "manager: the session did not show an input box in 80 s; /remote-control skipped, prompt sent anyway" }
    }
    if (-not (Send-PaneVerified $mgr $line)) { throw "manager session $($s.id) did not take its prompt (5 tries): Run launch.ps1 -Plan $($p.PlanFile) -Lane M -PromptOnly" }
    Set-Content -Path $okFile -Value (Get-Date).ToString('o')
    Write-Host "manager session $($s.id) $(if ($PromptOnly) { 'took its prompt' } else { 'started' })$(if ($ready) { ', /remote-control sent' }), prompt confirmed"
    exit 0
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

$template = if ($isFinal -and $p.Prompts.ContainsKey($Unit)) { $p.Prompts[$Unit] } else { $p.Prompts.Unit }   # a final unit added while running brings its prompt in the overlay
$prompt = $template
if ($Resume) { $prompt = "$prompt $($p.Prompts.Resume)" }
$prompt = $prompt.Replace('{lane}', $Lane).Replace('{lower}', $lower).Replace('{unit}', $Unit).Replace('{doc}', $p.PlanDoc).Replace('{progress}', $p.Progress)

if ($p.Notes -and $p.Notes.ContainsKey($Unit) -and $p.Notes[$Unit]) { $prompt = "$prompt Scope note for this unit (added by the manager or Julian): $($p.Notes[$Unit])" }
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
Set-LaneStatus $p $pane "WORKING $Unit"

if (Test-Astera) {
    # An Astera session has no lane environment and keeps no shell variables between commands: the preamble says where the tools are,
    # and the scripts find the plan (the active-plan pointer), the lane and the unit from the folder the session works in.
    $envs = @($p.Env.Keys | ForEach-Object { "$_=$($p.Env[$_])" }) -join ' '
    $pre = "[Lane session on Astera: lane $Lane, unit $Unit, pane name $pane.] Your shell has no DISK_ATLAS_* variables. Wherever the Rules say `$env:DISK_ATLAS_LANES\<script>.ps1 use $PSScriptRoot\<script>.ps1 (run as pwsh -NoProfile -File <path> ...), and wherever they say ordo status `"X`" run: pwsh -NoProfile -File $PSScriptRoot\status.ps1 `"X`". Run them from your own folder: the scripts take the plan, lane and unit from it, so pass no -Plan. If a script says it cannot tell your lane (a crate worktree outside the lane folder), name it: status.ps1 -Lane $Lane `"<status>`" and ask.ps1 -Lane $Lane -Kind ... (the same for every call)."
    if ($envs) { $pre += " When you build or test, set these first: $envs." }
    $model = if (@($p.OpusUnits) -contains $Unit) { 'opus' } else { $p.Model }
    $s = Start-LaneSession $p $pane (Get-Location).Path "$pre $prompt" $model $p.Effort[$Unit]      # model and effort are set through /model and /effort before the prompt"
    Write-Host "started $pane ($Unit) as Astera session $($s.id)"
    exit 0
}

$model = if (@($p.OpusUnits) -contains $Unit) { 'opus' } else { $p.Model }
# --remote-control: every session is also reachable from the Claude app / claude.ai/code.
claude --model $model --effort $p.Effort[$Unit] -n $name "--remote-control=$name" $prompt
exit $LASTEXITCODE
