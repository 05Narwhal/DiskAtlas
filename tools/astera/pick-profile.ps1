# Picks the Astera agent profile a new lane session (or the manager) should start on, from the usage Astera records
# in %APPDATA%\Astera\account-usage.json. Julian's rule (2026-12-14): use the account with less usage left to lose,
# that is the one whose weekly limit resets soonest while it still has room; the profile then fails over to the other
# account by itself when a limit is hit.
#
#   pwsh -File tools\astera\pick-profile.ps1          # prints the profile name: main-first or secondary-first
#   pwsh -File tools\astera\pick-profile.ps1 -Explain # one line per account and why
#
# A session's account chain is fixed when it starts, so this runs each time a lane unit or the manager starts.
param([switch]$Explain, [int]$WeeklyFullAt = 97, [int]$SessionFullAt = 95)

$ErrorActionPreference = 'Stop'
$astera = Join-Path $env:APPDATA 'Astera'
$accounts = (Get-Content (Join-Path $astera 'accounts.json') -Raw | ConvertFrom-Json).accounts | Where-Object provider -eq 'claude'
$usage = Get-Content (Join-Path $astera 'account-usage.json') -Raw | ConvertFrom-Json -AsHashtable
$profileFor = @{ 'Main account' = 'main-first'; 'Secondary account' = 'secondary-first' }
$now = [DateTimeOffset]::UtcNow

$rows = foreach ($a in $accounts) {
    $u = $usage[$a.configDir]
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
$pick = if ($usable) {
    # Room left and the soonest weekly reset first: that headroom is lost at the reset. Ties: the less used one.
    $usable | Sort-Object WeeklyReset, Weekly | Select-Object -First 1
} else {
    # Every account is full: the one that frees up first.
    $rows | Sort-Object { if ($_.Session -ge $SessionFullAt) { $_.SessionReset } else { $_.WeeklyReset } } | Select-Object -First 1
}

if ($Explain) {
    foreach ($r in $rows) {
        '{0,-18} weekly {1,3}% (resets {2:MM-dd HH:mm} UTC)  session {3,3}%  {4}  read {5} min ago' -f $r.Label, $r.Weekly, $r.WeeklyReset.UtcDateTime, $r.Session, ($(if ($r.Usable) { 'usable' } else { 'full' })), $r.StaleMin
    }
    if (($rows | Measure-Object StaleMin -Minimum).Minimum -gt 120) { 'warning: the usage is over 2 hours old (Astera reads it while it runs)' }
    "pick: $($pick.Profile)"
} else { $pick.Profile }
