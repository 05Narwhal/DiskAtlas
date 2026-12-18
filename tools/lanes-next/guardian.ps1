# The guardian: a small hidden process (no model, no window) that keeps a plan from ever sitting with nothing running.
# It exists because the supervisor and the manager only watched each other: when both died together nothing started them again.
#   1. Every 20 s: the supervisor is running and beating (heartbeat), else it is started (a hung one is stopped first), at most 6 times an hour.
#   2. Every 60 s: if no lane works, nothing waits for Julian or the manager, and no hand-off is in progress, for 10 minutes: an
#      'info' event with a push says so (again at most every 30 min). The supervisor's own nudge ladder fixes single lanes; this
#      is the net under it.
#   3. It ends by itself when the plan is complete (Test-PlanComplete), and writes <Data>\plan-complete.txt.
# The supervisor starts the guardian again when it is missing (supervise.ps1 Ensure-Guardian), so each watches the other.
#   pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File tools\lanes-next\guardian.ps1 -Plan tools\y5\plan.psd1 [-Once]
param([Parameter(Mandatory)][string]$Plan, [switch]$Once)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
$pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')
$pidFile = Join-Path $p.Data 'guardian.pid'
$doneFile = Join-Path $p.Data 'plan-complete.txt'
$mutex = [System.Threading.Mutex]::new($false, "Local\disk-atlas-guardian-$($p.Name)")
$own = try { $mutex.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $true }
if (-not $own) { exit 0 }                                  # one guardian per plan
Set-Content -Path $pidFile -Value $PID
function Log([string]$m) { Write-Log $p "guardian  $m" }
function Get-BeatAge { if (Test-Path $p.Heartbeat) { try { return ((Get-Date) - [datetime](Get-Content $p.Heartbeat -Raw).Trim()).TotalSeconds } catch { } }; 99999 }

$restarts = [System.Collections.Generic.List[datetime]]::new()
$graceUntil = (Get-Date).AddSeconds(45)                     # right after a start the supervisor needs a moment to beat
$idleSince = $null; $lastAlert = [datetime]::MinValue; $lastIdleCheck = [datetime]::MinValue
$lastTick = Get-Date
Log 'started'
try {
    while ($true) {
        try {
            # This loop sleeps 20 s. A far longer gap means the PC slept (sleep mode, or Windows): the supervisor's heartbeat is as old as the
            # sleep, which is not a hang. Give it time to beat again before judging it, and hold the idle alert off too.
            $tickNow = Get-Date
            if (($tickNow - $lastTick).TotalSeconds -gt 120) {
                $graceUntil = $tickNow.AddMinutes(3); $idleSince = $null; $lastIdleCheck = $tickNow
                Log "the PC was away for $([int](($tickNow - $lastTick).TotalMinutes)) min (sleep): the supervisor gets 3 min to beat again before it is judged"
            }
            $lastTick = $tickNow
            if (Test-PlanComplete $p) {
                Set-Content -Path $doneFile -Value (Get-Date).ToString('o')
                Log 'the plan is complete: the guardian ends'
                break
            }
            # 1. the supervisor
            $sp = 0; if (Test-Path $p.Pid) { [void][int]::TryParse((Get-Content $p.Pid -Raw).Trim(), [ref]$sp) }
            $alive = $sp -and (Test-PidAlive $sp)
            $age = Get-BeatAge
            if ((Get-Date) -ge $graceUntil -and (-not $alive -or $age -gt 180)) {
                [void]$restarts.RemoveAll([Predicate[datetime]]{ param($t) ((Get-Date) - $t).TotalMinutes -gt 60 })
                if ($restarts.Count -ge 6) {
                    if (((Get-Date) - $lastAlert).TotalMinutes -gt 30) {
                        $lastAlert = Get-Date
                        [void](Add-Event $p 'failure' '' "The supervisor keeps dying: the guardian restarted it 6 times in an hour and stops trying until that hour passes. Look at the end of $($p.Log)." @{ push = $true })
                    }
                } else {
                    if ($alive) { Stop-Process -Id $sp -Force -ErrorAction SilentlyContinue; Log "supervisor pid $sp hung (no heartbeat for $([int]$age) s): stopped"; Start-Sleep -Seconds 2 }
                    $np = Start-SupervisorProcess $p
                    $restarts.Add((Get-Date)); $graceUntil = (Get-Date).AddSeconds(45)
                    Log "supervisor was $(if ($alive) { 'hung' } else { 'not running' }): started again (pid $($np.Id))"
                }
            }
            # 2. nothing running at all
            if (((Get-Date) - $lastIdleCheck).TotalSeconds -ge 60 -and (Get-Date) -ge $graceUntil) {
                $lastIdleCheck = Get-Date
                $fg = Get-Foregrounds; $st = Get-Statuses
                if ($null -ne $fg -and $null -ne $st) {
                    $busy = $false
                    foreach ($lane in @($p.LaneOrder) + @(if ($p.Final) { 'Z' })) {
                        $pane = Get-PaneName $p $(if ($lane -eq 'Z') { $p.Final.Pane } else { $lane })
                        if (-not $fg.ContainsKey($pane) -or $fg[$pane] -ne 'node') { continue }
                        if ("$($st[$pane])" -match '^(HANDOFF|LANE-DONE|ASK)') { $busy = $true; break }       # a hand-off, or a question, is being dealt with
                        $kind = Get-PaneKind "$(Read-Pane $pane 40)" $pat
                        if ($kind -in 'running', 'background', 'permission', 'limit', 'apierror') { $busy = $true; break }   # working, or waiting on a person or on Astera's retry
                    }
                    if (-not $busy -and @(Get-OpenEvents $p | Where-Object { $_.kind -ne 'info' }).Count) { $busy = $true }   # something waits for Julian or the manager
                    if (-not $busy -and $p.Admin) {
                        $q = Join-Path (Get-AdminDir $p) 'jobs'
                        if (@(Get-ChildItem $q -Filter '*.json' -File -ErrorAction SilentlyContinue).Count) { $busy = $true }   # an admin job is queued
                    }
                    if ($busy) { $idleSince = $null }
                    else {
                        if (-not $idleSince) { $idleSince = Get-Date }
                        $mins = ((Get-Date) - $idleSince).TotalMinutes
                        if ($mins -ge 10 -and ((Get-Date) - $lastAlert).TotalMinutes -ge 30) {
                            $lastAlert = Get-Date
                            Log "nothing has run for $([int]$mins) min and the plan is not complete: alert raised"
                            [void](Add-Event $p 'info' '' "$($p.Title): nothing has been running for $([int]$mins) minutes and the plan is not complete. Look: pwsh -File tools\y5\y5.ps1 -Status" @{ push = $true })
                        }
                    }
                }
            }
        } catch { Log "ERROR: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)" }
        if ($Once) { break }
        Start-Sleep -Seconds 20
    }
} finally {
    if ((Test-Path $pidFile) -and (Get-Content $pidFile -Raw).Trim() -eq "$PID") { Remove-Item $pidFile -ErrorAction SilentlyContinue }
    try { $mutex.ReleaseMutex() } catch { }
}
