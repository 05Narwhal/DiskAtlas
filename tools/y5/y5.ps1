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
param([switch]$Rehearse, [switch]$Resume, [switch]$Status, [switch]$Stop, [switch]$AdminView, [switch]$Watch, [switch]$NoWatch)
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
    Say 'ending the lane sessions and the manager'
    Run-Lanes 'pane.ps1' @('-Pane', 'all', '-Send', '/exit')
    Run-Lanes 'pane.ps1' @('-Pane', (Get-PaneName $p 'M'), '-Send', '/exit')
    Start-Sleep -Seconds 5
    foreach ($s in @(Get-AsteraSessions -Fresh | Where-Object { $_.alive -and (Get-PaneOfTitle $p "$($_.title)") })) {      # a session with a monitor running asks "Exit and stop tasks?": answer 1
        $pn = Get-PaneOfTitle $p "$($s.title)"
        if ("$(Read-Pane $pn 25)" -match 'Exit and stop tasks') { [void](Send-Pane $pn '1') }
    }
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
        & pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $lanes 'launch.ps1') -Plan $planFile -Lane M -PromptOnly; $promptRetried = $true
    }
    if ($supOk -and $guardOk -and $mgrOk -and $adminOk -and -not $dead.Count) { $good = $true; break }
}
if ($good) { Say 'all up. Questions reach your phone through the manager session (Remote Control; the session title is shown in the Claude app).' }
else { Run-Lanes 'ctl.ps1' @('-Status'); Say 'NOT everything is up (see the status line above); the dashboard shows what is running. If a part stays down: -Stop, then start again.' }
if ($NoWatch) { Say 'Look any time with: pwsh -File tools\y5\y5.ps1 -Watch   (or -Status)'; if (-not $good) { exit 1 }; return }
Say 'opening the live dashboard (q leaves it; nothing stops). Open it again any time with: pwsh -File tools\y5\y5.ps1 -Watch'
Start-Sleep -Seconds 2
Run-Lanes 'supervise.ps1' @('-Watch')
