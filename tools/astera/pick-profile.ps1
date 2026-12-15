# Picks the Astera agent profile a new lane session (or the manager) should start on, from the usage Astera records
# in %APPDATA%\Astera\account-usage.json. Julian's rule (2026-12-14): use the account with less usage left to lose,
# that is the one whose weekly limit resets soonest while it still has room; the profile then fails over to the other
# account by itself when a limit is hit.
#
#   pwsh -File tools\astera\pick-profile.ps1          # prints the profile name: main-first or secondary-first
#   pwsh -File tools\astera\pick-profile.ps1 -Explain # one line per account and why
#
# A session's account chain is fixed when it starts, so this runs each time a lane unit or the manager starts.
# "Full" is 100 %, not less: a margin (97 / 95 before 2026-12-15) left the last 2-3 % of Main's week unused. The usage is read every few minutes and
# may lag, so an account at 99 % is still picked; when its limit is really hit, Astera's own chain (the profile's account order) rolls the
# session onto the other account by itself and resumes it.
# -SessionSoftAt (2026-12-15): a NEW session does not start on an account whose 5-hour window is at or above this (88 %) while the other account is
# below it. The sessions already running there carry on to 100 %, so nothing is left unused, and they are the ones that meet the roll (a roll
# kills or interrupts a session); the new ones start on the account with room and are not caught by it. When both are at or above the soft limit,
# the one with the lower session % is picked, so the two fill up together. Weekly usage is not softened: it only decides between accounts that
# are both below the soft limit (the soonest weekly reset first, as before).
# -FullUntil: for the lane supervisor. Prints nothing when some account can run a session; when every account is at its limit it prints the
# time (ISO 8601) the first one frees up, so the supervisor holds launches until then instead of starting sessions that die at once (2026-12-15:
# both accounts hit the 5-hour limit and the manager was recreated every 3 minutes into it).
param([switch]$Explain, [switch]$FullUntil, [int]$WeeklyFullAt = 100, [int]$SessionFullAt = 100, [int]$SessionSoftAt = 88)

$ErrorActionPreference = 'Stop'
$astera = Join-Path $env:APPDATA 'Astera'
$accounts = (Get-Content (Join-Path $astera 'accounts.json') -Raw | ConvertFrom-Json).accounts | Where-Object provider -eq 'claude'
$usage = Get-Content (Join-Path $astera 'account-usage.json') -Raw | ConvertFrom-Json -AsHashtable
$profileFor = @{ 'Main account' = 'main-first'; 'Secondary account' = 'secondary-first' }
$now = [DateTimeOffset]::UtcNow

# account-usage.json is only rewritten while Astera reads it (it was 3 hours old on 2026-12-15, after Main hit its 5-hour limit: every restarted
# session was put on Main again, rolled to Secondary and died on Claude Code's "Started as another account" dialog). Every Claude session also
# leaves its last rate limits in %APPDATA%\Astera\statusline\<session>.json (the statusline hook), written at each turn, so the newest of those
# per account wins over the file when it is newer than the file's own read.
function Get-StatuslineUsage([string]$configDir) {
    $dir = Join-Path $astera 'statusline'
    if (-not (Test-Path $dir)) { return $null }
    $prefix = ($configDir.TrimEnd('\') + '\').ToLowerInvariant()
    foreach ($f in (Get-ChildItem $dir -Filter *.json -File | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 60)) {
        try { $j = Get-Content $f.FullName -Raw | ConvertFrom-Json } catch { continue }
        if (-not $j.rate_limits -or -not $j.transcript_path -or -not ("$($j.transcript_path)".ToLowerInvariant().StartsWith($prefix))) { continue }
        $fh = $j.rate_limits.five_hour; $sd = $j.rate_limits.seven_day
        $one = { param($x) if ($x -and $null -ne $x.used_percentage) { @{ usedPercent = [double]$x.used_percentage; resetsAt = [DateTimeOffset]::FromUnixTimeSeconds([long]$x.resets_at).ToString('o') } } else { $null } }
        return @{ session = (& $one $fh); weekly = (& $one $sd); readAt = $f.LastWriteTimeUtc.ToString('o') }
    }
    $null
}

$rows = foreach ($a in $accounts) {
    $u = $usage[$a.configDir]
    $fresh = Get-StatuslineUsage $a.configDir
    if ($fresh -and (-not $u -or [DateTimeOffset]::Parse($fresh.readAt) -gt [DateTimeOffset]::Parse($u.readAt))) {
        $merged = @{ session = $u.session; weekly = $u.weekly; readAt = $fresh.readAt }
        if ($fresh.session) { $merged.session = $fresh.session }
        if ($fresh.weekly) { $merged.weekly = $fresh.weekly }
        $u = $merged
    }
    if (-not $u -or -not $profileFor[$a.label]) { continue }
    $wReset = if ($u.weekly.resetsAt) { [DateTimeOffset]::Parse($u.weekly.resetsAt) } else { $now.AddDays(7) }
    $sReset = if ($u.session.resetsAt) { [DateTimeOffset]::Parse($u.session.resetsAt) } else { $now }
    $weekly = if ($wReset -le $now) { 0 } else { [double]$u.weekly.usedPercent }      # a reset that passed frees the week
    $session = if ($sReset -le $now) { 0 } else { [double]$u.session.usedPercent }
    $age = $now - [DateTimeOffset]::Parse($u.readAt)
    [pscustomobject]@{
        Label = $a.label; Profile = $profileFor[$a.label]; Weekly = $weekly; Session = $session
        WeeklyReset = $wReset; SessionReset = $sReset; Usable = ($weekly -lt $WeeklyFullAt -and $session -lt $SessionFullAt)
        StaleMin = [int]$age.TotalMinutes
    }
}
if (-not $rows) { Write-Error 'no usage known for any account: open Astera once so it reads the usage'; exit 2 }

$usable = @($rows | Where-Object Usable)
if ($FullUntil) {
    if ($usable.Count) { return }
    $free = $rows | ForEach-Object { if ($_.Session -ge $SessionFullAt) { $_.SessionReset } else { $_.WeeklyReset } } | Sort-Object | Select-Object -First 1
    $free.ToString('o'); return
}
$roomy = @($usable | Where-Object { $_.Session -lt $SessionSoftAt })
$pick = if ($roomy) {
    # Room left and the soonest weekly reset first: that headroom is lost at the reset. Ties: the less used one.
    $roomy | Sort-Object WeeklyReset, Weekly | Select-Object -First 1
} elseif ($usable) {
    # Every usable account is past the soft limit: the one with the most of its 5-hour window left.
    $usable | Sort-Object Session, WeeklyReset | Select-Object -First 1
} else {
    # Every account is full: the one that frees up first.
    $rows | Sort-Object { if ($_.Session -ge $SessionFullAt) { $_.SessionReset } else { $_.WeeklyReset } } | Select-Object -First 1
}

if ($Explain) {
    foreach ($r in $rows) {
        '{0,-18} weekly {1,3}% (resets {2:MM-dd HH:mm} UTC)  session {3,3}%  {4}  read {5} min ago' -f $r.Label, $r.Weekly, $r.WeeklyReset.UtcDateTime, $r.Session, ($(if (-not $r.Usable) { 'full' } elseif ($r.Session -ge $SessionSoftAt) { 'past soft limit' } else { 'usable' })), $r.StaleMin
    }
    if (($rows | Measure-Object StaleMin -Minimum).Minimum -gt 120) { 'warning: the usage is over 2 hours old (Astera reads it while it runs)' }
    "pick: $($pick.Profile)"
} else { $pick.Profile }
