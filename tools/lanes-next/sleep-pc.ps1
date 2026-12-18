# Puts this PC to sleep (S3, never hibernate) and wakes it at a set time. Used by the supervisor when run option `sleep` is on and every
# account is at its limit; also by hand for the set-up checks. Nothing here runs unless someone or the supervisor calls it.
#   pwsh -NoProfile -File tools\lanes-next\sleep-pc.ps1 -Check                      what is ready and what is not (changes nothing)
#   pwsh -NoProfile -File tools\lanes-next\sleep-pc.ps1 -Setup                      allow wake timers on AC (powercfg, current plan)
#   pwsh -NoProfile -File tools\lanes-next\sleep-pc.ps1 -Test [-TestMinutes 2]      sleep for N minutes and report whether the timer woke the PC
#   pwsh -NoProfile -File tools\lanes-next\sleep-pc.ps1 -Plan <plan> -WakeAt <iso>  what the supervisor calls: register the wake task, sleep, clean up
#   pwsh -NoProfile -File tools\lanes-next\sleep-pc.ps1 -Cleanup                    remove the wake task
# Why a Scheduled Task and not a timer in this process: the task is owned by Windows, so the wake happens even if this process is gone, and
# `powercfg /waketimers` shows it. Why SetSuspendState(false, ...) and not `rundll32 powrprof.dll,SetSuspendState`: with hibernation enabled
# (it is on this PC) rundll32 hibernates, and a hibernated PC does not run a wake task the same way.
param(
    [string]$Plan = '', [string]$WakeAt = '', [switch]$Check, [switch]$Setup, [switch]$Test, [int]$TestMinutes = 2,
    [switch]$Cleanup, [switch]$NoSleep, [string]$TaskName = 'DiskAtlasLanesWake'
)
$ErrorActionPreference = 'Continue'
function Say([string]$m) { Write-Host $m }

function Remove-WakeTask { try { Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false -ErrorAction Stop; $true } catch { $false } }
function Get-WakeTimersAc {
    # 0 Disable, 1 Enable, 2 Important wake timers only
    $q = powercfg /query SCHEME_CURRENT SUB_SLEEP bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d 2>$null | Out-String
    if ($q -match 'Current AC Power Setting Index:\s*0x([0-9a-fA-F]+)') { return [Convert]::ToInt32($Matches[1], 16) }
    -1
}
function Register-WakeTask([datetime]$at, [string]$logFile) {
    # Runs as the current user, interactive, no elevation. The action only writes a line: waking is the point, the supervisor does the rest.
    $cmd = "Add-Content -LiteralPath '$logFile' -Value ('{0} wake task ran' -f (Get-Date -Format o))"
    $action = New-ScheduledTaskAction -Execute 'pwsh.exe' -Argument "-NoLogo -NoProfile -WindowStyle Hidden -Command `"$cmd`""
    $trigger = New-ScheduledTaskTrigger -Once -At $at
    $settings = New-ScheduledTaskSettingsSet -WakeToRun -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Minutes 5)
    $principal = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Limited
    [void](Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force -ErrorAction Stop)
}
function Invoke-Suspend {
    if (-not ('DiskAtlas.Suspend' -as [type])) {
        Add-Type -Namespace DiskAtlas -Name Suspend -MemberDefinition '[DllImport("powrprof.dll", SetLastError=true)] public static extern bool SetSuspendState(bool hibernate, bool forceCritical, bool disableWakeEvent);'
    }
    [DiskAtlas.Suspend]::SetSuspendState($false, $false, $false)      # hibernate = false: sleep (S3); disableWakeEvent = false: wake events stay armed
}
function Get-LastWakeSource([datetime]$since) {
    try {
        $e = Get-WinEvent -FilterHashtable @{ LogName = 'System'; ProviderName = 'Microsoft-Windows-Power-Troubleshooter'; Id = 1; StartTime = $since.AddMinutes(-1) } -MaxEvents 1 -ErrorAction Stop
        if ($e.Message -match 'Wake Source:\s*(.+)') { return $Matches[1].Trim() }
        return 'unknown (event has no wake source)'
    } catch { 'unknown (could not read the System log)' }
}

if ($Cleanup) { if (Remove-WakeTask) { Say "removed the task $TaskName" } else { Say "no task $TaskName" }; return }

if ($Setup) {
    # Changes the CURRENT power plan only: wake timers allowed when plugged in. Nothing else.
    $cur = Get-WakeTimersAc
    if ($cur -eq 1) { Say 'wake timers are already enabled on AC' }
    else {
        powercfg /setacvalueindex SCHEME_CURRENT SUB_SLEEP bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d 1
        powercfg /setactive SCHEME_CURRENT
        Say "wake timers on AC: was $cur, now $(Get-WakeTimersAc) (1 = enabled)"
    }
    Say 'Still by hand: Settings > Accounts > Sign-in options > "If you have been away, when should Windows require you to sign in again?" = Never; pause Windows Update for the trip.'
    return
}

if ($Check) {
    $script:bad = 0
    function Row([string]$what, [bool]$ok, [string]$detail) { Say ('{0,-34} {1}  {2}' -f $what, $(if ($ok) { 'OK ' } else { 'FIX' }), $detail); if (-not $ok) { $script:bad++ } }
    $a = powercfg /a 2>$null | Out-String
    $s3 = $a -match '(?s)available on this system:.*?Standby \(S3\)'
    Row 'Sleep (S3)' $s3 $(if ($s3) { 'Standby (S3) is available' } else { 'Standby (S3) is not available: this PC cannot sleep the way the supervisor needs (check Modern Standby / BIOS)' })
    $w = Get-WakeTimersAc
    Row 'Wake timers on AC' ($w -eq 1) $(if ($w -eq 1) { 'enabled' } else { "value $w (0 = Disable, 2 = important only): run sleep-pc.ps1 -Setup" })
    $hib = $a -match '(?s)available on this system:.*?Hibernate'
    Say ('{0,-34} --   {1}' -f 'Hibernate', $(if ($hib) { 'enabled (fine: this script asks for sleep, never hibernate)' } else { 'off' }))
    # A "hibernate after N min of sleep" timer would turn a long sleep into a hibernate partway through (a wake from hibernate is not proven here).
    $hq = powercfg /query SCHEME_CURRENT SUB_SLEEP 9d7815a6-7ee4-497e-8888-515a05f02364 2>$null | Out-String
    $hs = if ($hq -match 'Current AC Power Setting Index:\s*0x([0-9a-fA-F]+)') { [Convert]::ToInt32($Matches[1], 16) } else { -1 }
    Row 'Hibernate-after-sleep timer (AC)' ($hs -eq 0) $(if ($hs -eq 0) { 'never (0): a long sleep stays a sleep' } else { "$hs s: set it to 0 for the trip: powercfg /setacvalueindex SCHEME_CURRENT SUB_SLEEP 9d7815a6-7ee4-497e-8888-515a05f02364 0; powercfg /setactive SCHEME_CURRENT" })
    $idle = -1
    try { Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force; $idle = Get-UserIdleMinutes } catch { }
    Row 'Idle time readable' ($idle -ge 0) $(if ($idle -ge 0) { ('{0:N1} min since the last key or mouse input' -f $idle) } else { 'GetLastInputInfo failed: the supervisor would never sleep' })
    $okTask = $false; $why = ''
    try { Register-WakeTask (Get-Date).AddDays(2) (Join-Path $env:TEMP 'diskatlas-wake-check.log'); $okTask = $true; [void](Remove-WakeTask) } catch { $why = $_.Exception.Message }
    Row 'Wake task can be registered' $okTask $(if ($okTask) { 'as the current user, no elevation (a test task was made and removed)' } else { $why })
    $armed = (powercfg /devicequery wake_armed 2>$null | Where-Object { $_.Trim() } | Select-Object -First 4) -join '; '
    Say ('{0,-34} --   {1} ... (a key or mouse nudge wakes it early: the supervisor then waits 15 min before sleeping again)' -f 'Devices that can wake the PC', $armed)
    Say 'By hand, not checkable from here: sign-in after sleep = Never; Windows Update paused; BIOS "RTC wake / Resume by alarm" on (run -Test to prove it).'
    if ($script:bad) { Say "$($script:bad) thing(s) to fix"; exit 1 }
    Say 'ready (run -Test once before relying on it)'
    return
}

# --- sleeping: -Test or the supervisor's call ---
$dataDir = $env:TEMP
if ($Plan) { Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force; $p = Import-Plan $Plan; $dataDir = $p.Data }
$wakeLog = Join-Path $dataDir 'wake.log'
$at = if ($Test) { (Get-Date).AddMinutes([Math]::Max(2, $TestMinutes)) } elseif ($WakeAt) { [datetime]::Parse($WakeAt) } else { throw 'give -WakeAt <time>, or -Test, -Check, -Setup, -Cleanup' }
if ($at -lt (Get-Date).AddMinutes(1.5)) { throw "the wake time $($at.ToString('o')) is less than 90 s away: refused (Windows needs a moment to arm the timer)" }
Register-WakeTask $at $wakeLog
$t0 = Get-Date
Say ("{0}  wake task set for {1}; going to sleep" -f $t0.ToString('HH:mm:ss'), $at.ToString('yyyy-MM-dd HH:mm:ss'))
if ($NoSleep) { Say 'NoSleep: the PC was not put to sleep (the task stays; -Cleanup removes it)'; return }
Start-Sleep -Seconds 3                                           # the line above reaches its file before the PC freezes
$r = Invoke-Suspend
$t1 = Get-Date
$late = ($t1 - $at).TotalSeconds
# Windows writes its "resumed from sleep" event (with the wake source) seconds to tens of seconds AFTER the resume, and the wake task's own
# line in wake.log comes a moment later still: look for either for up to 90 s (30 s for the supervisor) before saying the source is unknown.
$src = ''; $taskRan = $false
$tries = if ($Test) { 18 } else { 6 }
for ($i = 0; $i -lt $tries; $i++) {
    $src = Get-LastWakeSource $t0
    if (Test-Path $wakeLog) { $taskRan = [bool](Get-Content $wakeLog -Tail 5 -ErrorAction SilentlyContinue | Where-Object { $_ -match 'wake task ran' -and ([datetime]($_ -split ' ')[0]) -ge $at.AddSeconds(-90) }) }
    if ($src -match 'Timer' -or $taskRan) { break }
    Start-Sleep -Seconds 5
}
if ($taskRan -and $src -notmatch 'Timer') { $src = "$src; the wake task itself ran at its time (wake.log)" }
if ($r -eq $false -and ($t1 - $t0).TotalSeconds -lt 20) { Say 'SetSuspendState returned False at once: Windows refused to sleep (no shutdown privilege, a policy, or a program blocking sleep: powercfg /requests). The wake timer was not tested.' }
[void](Remove-WakeTask)
Say ("{0}  awake again (SetSuspendState returned {1}); planned wake {2}, actual {3:N0} s {4}; wake source: {5}" -f $t1.ToString('HH:mm:ss'), $r, $at.ToString('HH:mm:ss'), [Math]::Abs($late), $(if ($late -ge 0) { 'after it' } else { 'before it (woken early)' }), $src)
if ($Test) { if ($src -match 'Timer|wake task itself ran') { Say 'TEST PASSED: the wake timer woke the PC.' } else { Say 'TEST NOT PROVEN: the PC did not report a timer wake. If you touched it, run again hands off; else check wake timers (-Check) and the BIOS RTC alarm.'; exit 1 } }
