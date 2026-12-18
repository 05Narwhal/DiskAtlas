# One command for Y5 on Astera. Run it from any PowerShell (not an ordo pane), Astera open:
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y5\y5.ps1              start Y5 (a new run)
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y5\y5.ps1 -Resume      pick up after a crash, a reboot or a limit
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y5\y5.ps1 -Rehearse    the two-toy-lane rehearsal instead of Y5
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y5\y5.ps1 -Status      what every lane is doing
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\y5\y5.ps1 -Stop        end the sessions, the supervisor and the admin runner
# It checks Astera and the account profile, makes the progress folder, starts everything (one UAC prompt for the admin runner),
# then waits until the supervisor runs, the manager took its prompt and every session is alive, and fixes what it can.
# -AdminView also opens the admin runner's view in its own window (off by default: Astera has no way to put a shell in its grid).
#   ... -Watch      only the live dashboard (the supervisor's TUI, wide layout for Astera's bottom panel); q leaves it, nothing stops
#   ... -NoWatch    start, verify and return, without going into the dashboard afterwards
#   ... -Sleep      start with SLEEP MODE ON: when every account is at its limit and nothing works, the PC sleeps and wakes itself after the first
#                   reset. Never on by itself: every start without -Sleep switches it off again (also after -Resume). Needs -SleepSetup and a
#                   passed -SleepTest once. Switch it on or off later by telling the manager, or: ctl.ps1 -Do set-option -Key sleep -Value on|off
#   ... -SleepCheck   what the PC still needs for sleep mode (changes nothing)     -SleepSetup   allow wake timers on AC (powercfg)
#   ... -SleepTest    the PC sleeps for 2 minutes and the script reports whether the wake timer woke it (run it with your hands off the PC)
#   ... -Tokens       what TokenEconomizer learned and saved so far (no model call)
param([switch]$Rehearse, [switch]$Resume, [switch]$Status, [switch]$Stop, [switch]$AdminView, [switch]$Watch, [switch]$NoWatch,
      [switch]$Sleep, [switch]$SleepCheck, [switch]$SleepSetup, [switch]$SleepTest, [switch]$Tokens)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$lanes = Join-Path $repo 'tools\lanes-next'
$planFile = Join-Path $repo $(if ($Rehearse) { 'tools\y5\rehearsal.psd1' } else { 'tools\y5\plan.psd1' })
Import-Module (Join-Path $lanes 'lanes.psm1') -Force
$p = Import-Plan $planFile
function Say([string]$m) { Write-Host "[y5] $m" -ForegroundColor Cyan }
function Run-Lanes([string]$script, [string[]]$a = @()) { & pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $lanes $script) -Plan $planFile @a }
function Get-SupervisorPid { if (Test-Path $p.Pid) { $n = 0; if ([int]::TryParse((Get-Content $p.Pid -Raw).Trim(), [ref]$n) -and (Test-PidAlive $n)) { return $n } }; 0 }
$okFile = Join-Path $p.Data 'manager-prompt.ok'

if ($Status) { Run-Lanes 'ctl.ps1' @('-Status'); Run-Lanes 'pane.ps1' @('-List'); return }
if ($Watch) { Run-Lanes 'supervise.ps1' @('-Watch'); return }

# --- sleep mode set-up and tests, and TokenEconomizer ---
$sleepScript = Join-Path $lanes 'sleep-pc.ps1'
$sleepOk = Join-Path $env:LOCALAPPDATA 'DiskAtlas\sleep-test-ok.txt'       # written by a passed -SleepTest: this PC's wake timer is proven
function Invoke-TE([string[]]$a) {
    # TokenEconomizer (C:\tools\claude_skills\TokenEconomizer, a Claude Code plugin shared by every Astera account folder): per repository, no model call.
    $j = Join-Path $env:USERPROFILE '.tokeneconomizer\bin\te.json'
    if (-not (Test-Path $j)) { return @('TokenEconomizer has not run yet (start a Claude Code session once in this repository)') }
    $l = Get-Content $j -Raw | ConvertFrom-Json
    @(& $l.python -X utf8 $l.bootstrap cli --host claude --cwd $repo @a 2>&1 | ForEach-Object { "$_" })
}
if ($SleepCheck) { & pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File $sleepScript -Check; if (Test-Path $sleepOk) { "sleep test: passed $((Get-Content $sleepOk -Raw).Trim())" } else { 'sleep test: not run yet (y5.ps1 -SleepTest)' }; exit $LASTEXITCODE }
if ($SleepSetup) { & pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File $sleepScript -Setup; return }
if ($SleepTest) {
    Say 'The PC goes to sleep for about 2 minutes in 10 seconds. Keep your hands off the keyboard and mouse: a touch wakes it early and the test proves nothing.'
    Start-Sleep -Seconds 10
    $out = @(& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File $sleepScript -Test -TestMinutes 2 2>&1 | ForEach-Object { "$_" })
    $out | ForEach-Object { Say $_ }
    if ($out -match 'TEST PASSED') { New-Item -ItemType Directory -Force (Split-Path $sleepOk) | Out-Null; Set-Content -Path $sleepOk -Value (Get-Date -Format 's'); Say 'Sleep mode is proven on this PC. Start the run with: y5.ps1 -Sleep' }
    else { Say 'Not proven. y5.ps1 -SleepCheck lists what to fix; the BIOS "RTC alarm / wake on RTC" may be off.' }
    return
}
if ($Tokens) { Invoke-TE @('status') | ForEach-Object { Write-Host $_ }; return }

function Get-GuardianPid { $gp = Join-Path $p.Data 'guardian.pid'; if (Test-Path $gp) { $n = 0; if ([int]::TryParse((Get-Content $gp -Raw).Trim(), [ref]$n) -and (Test-PidAlive $n)) { return $n } }; 0 }

if ($Stop) {
    $gd = Get-GuardianPid                                   # the guardian first: it would start the supervisor again
    if ($gd) { Say "stopping the guardian (pid $gd) first, so nothing restarts what is stopped here"; Stop-Process -Id $gd -Force -ErrorAction SilentlyContinue }
    $sp = Get-SupervisorPid
    if ($sp) { Say "stopping the supervisor (pid $sp) first, so it does not recreate the manager"; Stop-Process -Id $sp -Force -ErrorAction SilentlyContinue }
    # A start still in progress (y5.ps1, start-all.ps1, launch.ps1 for this plan) would recreate what is stopped here: end those first.
    $leaf = Split-Path $planFile -Leaf
    Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" | Where-Object { $_.ProcessId -ne $PID -and $_.CommandLine -like "*$leaf*" -and $_.CommandLine -match 'y5\.ps1|lanes-next\\(start-all|launch|supervise|guardian)\.ps1' } |
        ForEach-Object { Say "ending the launcher process $($_.ProcessId)"; Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    # The roll rescuer (a hidden pwsh kept alive by the supervisor) is not matched above: left running it holds the per-plan mutex, so the next run's rescuer would exit at once.
    $rp = Join-Path $p.Data 'rescue.pid'; $rn = 0
    if ((Test-Path $rp) -and [int]::TryParse((Get-Content $rp -Raw).Trim(), [ref]$rn) -and $rn) {
        $rproc = Get-CimInstance Win32_Process -Filter "ProcessId=$rn" -ErrorAction SilentlyContinue
        if ($rproc -and $rproc.CommandLine -match 'roll-rescue\.ps1') { Say "ending the roll rescuer (pid $rn)"; Stop-Process -Id $rn -Force -ErrorAction SilentlyContinue; Remove-Item $rp -ErrorAction SilentlyContinue }
    }
    Say 'ending the lane sessions and the manager'
    Run-Lanes 'pane.ps1' @('-Pane', 'all', '-Send', '/exit')
    Run-Lanes 'pane.ps1' @('-Pane', (Get-PaneName $p 'MGR'), '-Send', '/exit')
    Start-Sleep -Seconds 5
    foreach ($s in @(Get-AsteraSessions -Fresh | Where-Object { $_.alive -and (Get-PaneOfTitle $p "$($_.title)") })) {      # a session with a monitor running asks "Exit and stop tasks?": answer 1
        $pn = Get-PaneOfTitle $p "$($s.title)"
        if ("$(Read-Pane $pn 25)" -match 'Exit and stop tasks') { [void](Send-Pane $pn '1') }
    }
    [void](Set-RunOption $p 'sleep' 'off')                  # a stopped run never leaves sleep mode on
    Remove-Item (Join-Path $p.Data 'simulate-full-until.txt') -ErrorAction SilentlyContinue
    & pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File $sleepScript -Cleanup 2>&1 | ForEach-Object { Say "$_" }      # no wake task left behind
    New-Item -ItemType Directory -Force (Join-Path $p.Data 'admin') | Out-Null
    Set-Content -Path (Join-Path $p.Data 'admin\stop') -Value (Get-Date).ToString('o')   # the admin runner ends after its current job
    Say 'stopped (the admin runner ends after its current job)'
    return
}

# --- preflight ---
$ap = Join-Path $env:APPDATA 'Astera\app.pid'
$appPid = 0; if (Test-Path $ap) { [void][int]::TryParse((Get-Content $ap -Raw).Trim(), [ref]$appPid) }
if (-not $appPid -or -not (Get-Process -Id $appPid -ErrorAction SilentlyContinue)) { throw 'Astera is not running: open it first, then run this again.' }
$st = & (Get-AsteraCli) status 2>&1 | Out-String
if ($LASTEXITCODE -ne 0) { throw "Astera's Host does not answer: $($st.Trim())" }
Say 'account profile:'
& pwsh -NoLogo -NoProfile -File (Join-Path $repo 'tools\astera\pick-profile.ps1') -Explain 2>&1 | ForEach-Object { Write-Host "       $_" }
if (-not $Rehearse) { New-Item -ItemType Directory -Force (Join-Path $repo '.claude\docs\y5-progress') | Out-Null }
$sup = Get-SupervisorPid
if ($sup -and -not $Resume) { throw "$($p.Title) is already running (supervisor pid $sup). Use -Status to look, -Resume to add missing lanes, or -Stop first." }

# --- run options for this start ---
# Sleep mode is explicit: only -Sleep switches it on, and every start without it switches it off (a resume never inherits it).
if ($Sleep) {
    & pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File $sleepScript -Check 2>&1 | ForEach-Object { Say "       $_" }
    if ($LASTEXITCODE -ne 0) { throw 'Sleep mode is not ready on this PC (see above): the PC would sleep and might not wake. Run y5.ps1 -SleepSetup, then y5.ps1 -SleepTest. Starting without -Sleep is always possible.' }
    if (-not (Test-Path $sleepOk)) { Say 'WARNING: y5.ps1 -SleepTest has never passed on this PC: the wake timer is unproven. Starting anyway because the check above is clean.' }
}
$so = Set-RunOption $p 'sleep' $(if ($Sleep) { 'on' } else { 'off' })
Say "sleep mode: $(if ($Sleep) { 'ON (the PC sleeps when every account is at its limit and wakes after the first reset)' } else { 'off' })"
[void](Set-RunOption $p 'away' 'off')      # questions to Julian are Claude Code's own AskUserQuestion dialog (Julian, 2026-12-16); tell the manager "I'm leaving" for the push-and-go-on mode
$ro = Get-RunOptions $p
Say "manager autonomy: $($ro.autonomy) (technical events settled by the manager and the advisor), away mode: $($ro.away). Change any of it by telling the manager, or: ctl.ps1 -Do options"
# TokenEconomizer: facts without model calls, earlier sessions imported, lane-driven tool pruning protected for the manager's tools. Idempotent.
try {
    [void](Invoke-TE @('config', 'set', 'microskills=envfacts', 'history_import=on', 'toolprune_protect=Monitor,PushNotification,AskUserQuestion,ToolSearch,Skill,Task,Agent,TaskStop,ScheduleWakeup'))
    $tl = @(Invoke-TE @('status') | Where-Object { $_ -match 'sessions|config' } | Select-Object -First 2)
    Say "TokenEconomizer: $(($tl | ForEach-Object { $_.Trim() }) -join ' | ')"
} catch { Say "TokenEconomizer settings were not applied: $($_.Exception.Message)" }

# --- start ---
if (-not $Resume) { Remove-Item (Join-Path $p.Data 'plan-complete.txt') -ErrorAction SilentlyContinue }     # a new run is not complete
$a = @(); $a += $(if ($Resume) { '-Resume' } else { '-Fresh' }); if ($AdminView) { $a += '-AdminView' }
Say "starting $($p.Title) (one UAC prompt: the elevated admin runner, hidden)"
& pwsh -NoLogo -ExecutionPolicy Bypass -File (Join-Path $lanes 'start-all.ps1') -Plan $planFile @a
if ($LASTEXITCODE -ne 0) { throw "start-all.ps1 failed (exit $LASTEXITCODE), see above" }

# --- verify, and fix what can be fixed ---
Say 'checking that everything came up (up to 5 minutes)'
$deadline = (Get-Date).AddMinutes(5); $promptRetried = $false; $started = Get-Date; $good = $false
while ((Get-Date) -lt $deadline) {
    Start-Sleep -Seconds 10
    $supOk = [bool](Get-SupervisorPid)
    $mgrOk = Test-Path $okFile
    $fg = Get-Foregrounds
    $dead = if ($fg) { @($fg.Keys | Where-Object { $fg[$_] -ne 'node' } | Sort-Object) } else { @('(Astera did not answer)') }
    $adminOk = (-not $p.Admin) -or ((Get-AdminAge $p) -lt 30)
    $guardOk = [bool](Get-GuardianPid)
    Write-Host ("       supervisor: {0}   guardian: {1}   manager prompt: {2}   admin runner: {3}   sessions not alive: {4}" -f $(if ($supOk) { 'up' } else { 'DOWN' }), $(if ($guardOk) { 'up' } else { 'starting' }), $(if ($mgrOk) { 'confirmed' } else { 'waiting' }), $(if ($adminOk) { 'up' } else { 'DOWN' }), $(if ($dead.Count) { $dead -join ', ' } else { 'none' }))
    if (-not $mgrOk -and -not $promptRetried -and ((Get-Date) - $started).TotalSeconds -gt 150) {
        Say 'the manager has not confirmed its prompt: sending it again'
        & pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $lanes 'launch.ps1') -Plan $planFile -Lane MGR -PromptOnly; $promptRetried = $true
    }
    if ($supOk -and $guardOk -and $mgrOk -and $adminOk -and -not $dead.Count) { $good = $true; break }
}
if ($good) { Say 'all up. Questions reach your phone through the manager session (Remote Control; the session title is shown in the Claude app). Tell the manager to change anything while it runs, for example "sleep mode on", "sleep mode off", "ask me about everything", "run 4 lanes at once".' }
else { Run-Lanes 'ctl.ps1' @('-Status'); Say 'NOT everything is up (see the status line above); the dashboard shows what is running. If a part stays down: -Stop, then start again.' }
if ($NoWatch) { Say 'Look any time with: pwsh -File tools\y5\y5.ps1 -Watch   (or -Status)'; if (-not $good) { exit 1 }; return }
Say 'opening the live dashboard (q leaves it; nothing stops). Open it again any time with: pwsh -File tools\y5\y5.ps1 -Watch'
Start-Sleep -Seconds 2
Run-Lanes 'supervise.ps1' @('-Watch')
