# The roll rescuer: a small hidden process (no model, no window) that keeps a lane session alive when Astera rolls it to the other account.
#
# What happens at a usage limit (Astera's %APPDATA%\Astera\rolling.log): "limit detected ... rolled <old> -> <new> account=<other>". The new
# session starts Claude Code on the other account, which shows "This session belongs to another account" with three choices: "Exit Claude Code"
# (pre-selected), "Change login", "Copy to <mail> and continue". Astera's auto-prompt presses Enter on it 10-30 s later and takes Exit, so the
# session closes: every rolled lane died (2026-12-15) and had to be restarted by hand.
# This process watches rolling.log (every second), and for each new session of this plan's lanes answers the dialog with "Copy to ... and
# continue" (Invoke-AccountDialogRescue: Enter only on that choice, never on "Change login"). Once the session shows its input box again and
# has not started working by itself, it is told to continue.
# If the rescue does not work, nothing is lost: the supervisor relaunches a lane whose session is dead (supervise.ps1) on the account that has room.
# Started by the supervisor (Ensure-Rescuer); one per plan; ends when the plan is complete.
#   pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File tools\lanes-next\roll-rescue.ps1 -Plan tools\y5\plan.psd1 [-Once]
param([Parameter(Mandatory)][string]$Plan, [switch]$Once, [string]$RollingLog = '')
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
$pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')
$pidFile = Join-Path $p.Data 'rescue.pid'
$mutex = [System.Threading.Mutex]::new($false, "Local\disk-atlas-rescue-$($p.Name)")
$own = try { $mutex.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $true }
if (-not $own) { exit 0 }                                  # one rescuer per plan
Set-Content -Path $pidFile -Value $PID
function Log([string]$m) { Write-Log $p "rescue  $m" }
$rolling = if ($RollingLog) { $RollingLog } else { Join-Path $env:APPDATA 'Astera\rolling.log' }

function Read-NewLines([ref]$offset) {
    # What was appended to rolling.log since $offset (bytes); a shorter file (rotated) is read again from its start.
    if (-not (Test-Path $rolling)) { return @() }
    $fs = $null
    try {
        $fs = [IO.File]::Open($rolling, 'Open', 'Read', 'ReadWrite')
        if ($fs.Length -lt $offset.Value) { $offset.Value = 0 }
        if ($fs.Length -eq $offset.Value) { return @() }
        [void]$fs.Seek($offset.Value, 'Begin')
        $buf = [byte[]]::new([int]($fs.Length - $offset.Value)); $n = $fs.Read($buf, 0, $buf.Length)
        $offset.Value += $n
        return @([Text.Encoding]::UTF8.GetString($buf, 0, $n) -split "`r?`n")
    } catch { return @() } finally { if ($fs) { $fs.Dispose() } }
}

$offset = if (Test-Path $rolling) { (Get-Item $rolling).Length } else { 0 }      # history is not replayed: only rolls from now on
$pending = @{}                                              # new session id -> @{ since; pane; phase; copiedAt; old; acc }
Log "started (watching $rolling)"
try {
    while ($true) {
        try {
            if (Test-PlanComplete $p) { Log 'the plan is complete: the rescuer ends'; break }
            foreach ($l in (Read-NewLines ([ref]$offset))) {
                if ($l -match 'rolled\s+(?<old>[0-9a-f-]{36})\s+\S+\s+(?<new>[0-9a-f-]{36})\s+account=(?<acc>.*)$') {
                    $pending[$Matches['new']] = @{ since = Get-Date; pane = ''; phase = 'dialog'; copiedAt = $null; old = $Matches['old']; acc = $Matches['acc'].Trim() }
                }
            }
            if ($pending.Count) {
                $list = Get-AsteraSessions -Fresh
                foreach ($id in @($pending.Keys)) {
                    $e = $pending[$id]; $age = ((Get-Date) - $e.since).TotalSeconds
                    $s = if ($list) { @($list | Where-Object { $_.id -eq $id }) | Select-Object -First 1 } else { $null }
                    if (-not $s) { if ($age -gt 30) { $pending.Remove($id) }; continue }
                    if (-not $e.pane) {
                        $e.pane = Get-PaneOfTitle $p "$($s.title)"
                        if (-not $e.pane) {      # the rolled session may not carry the title: the one it replaced does
                            $o = @($list | Where-Object { $_.id -eq $e.old }) | Select-Object -First 1
                            if ($o) { $e.pane = Get-PaneOfTitle $p "$($o.title)" }
                        }
                        if (-not $e.pane) { $pending.Remove($id); continue }                 # not one of this plan's sessions
                        Log "$($e.pane)  rolled to $($e.acc): answering the account dialog"
                    }
                    if (-not $s.alive) { Log "$($e.pane)  the rolled session ended before it could be answered; the supervisor relaunches the unit"; $pending.Remove($id); continue }
                    if ($e.phase -eq 'dialog') {
                        $r = Invoke-AccountDialogRescue $id
                        if ($r -eq 'copied') { $e.phase = 'copied'; $e.copiedAt = Get-Date; Log "$($e.pane)  continues on $($e.acc) (Copy to the account and continue)" }
                        elseif ($r -eq 'failed') { Log "$($e.pane)  could not answer the account dialog; the supervisor relaunches the unit if the session closes"; $pending.Remove($id) }
                        elseif ($age -gt 60) { Log "$($e.pane)  no account dialog appeared in 60 s: nothing to do"; $pending.Remove($id) }
                        continue
                    }
                    if ($e.phase -eq 'copied') {
                        # Give Astera's own "Continue the work" (rolling.json) a chance, then continue the session if it still sits at its input box.
                        $since = ((Get-Date) - $e.copiedAt).TotalSeconds
                        if ($since -lt 12) { continue }
                        $t = Read-AsteraId $id 30
                        $kind = if ($t) { Get-PaneKind $t $pat } else { '' }
                        if ($kind -eq 'running' -or $kind -eq 'limit' -or $since -gt 120) { Log "$($e.pane)  after the roll: $(if ($kind) { $kind } else { 'unreadable' })"; $pending.Remove($id); continue }
                        if ($kind -eq 'idle' -and $t -match '(?m)^\s*[>❯]') {
                            [void](Invoke-Astera @('sessions', 'send', '--id', $id, '--text', '-') 'Continue the work')
                            Log "$($e.pane)  idle after the roll: told to continue"
                            $pending.Remove($id)
                        }
                    }
                }
            }
        } catch { Log "ERROR: $($_.Exception.Message) @ line $($_.InvocationInfo.ScriptLineNumber)" }
        if ($Once) { break }
        Start-Sleep -Milliseconds 1000
    }
} finally {
    if ((Test-Path $pidFile) -and (Get-Content $pidFile -Raw).Trim() -eq "$PID") { Remove-Item $pidFile -ErrorAction SilentlyContinue }
    try { $mutex.ReleaseMutex() } catch { }
}
