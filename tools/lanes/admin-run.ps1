# The manager queues a job for the elevated admin runner (admin.ps1). Never elevated itself, never runs anything.
#   pwsh -File tools/lanes/admin-run.ps1 -Plan <plan> -Event <id>                       a lane's 'admin' event
#   pwsh -File tools/lanes/admin-run.ps1 -Plan <plan> -Script tools/y3/check-ntfs.ps1 -ScriptArgs '-Force' -Why "..."
#   pwsh -File tools/lanes/admin-run.ps1 -Plan <plan> -Command "chkdsk X: /scan" -Why "..."   (always needs Julian)
#   pwsh -File tools/lanes/admin-run.ps1 -Plan <plan> -Status                             runner state, queued jobs
# Prints one line:
#   QUEUED <job> ...         the runner takes it; its result arrives in the Monitor stream as "ADMIN <job> ..."
#   NEEDS-JULIAN <event> ... not allowlisted: relay that event to Julian ("Run" / "Refuse"); after "Run", run this
#                            again with -Event <event> and it queues
#   ALREADY <job> ...        that event already has a job (queued or done): nothing queued
#   REFUSED: <why>           nothing queued
# A job queued while the runner is down waits; the line says so (only Julian can start it: a UAC prompt).
param(
    [Parameter(Mandatory)][string]$Plan,
    [string]$Event = '', [string]$Script = '', [string[]]$ScriptArgs = @(), [string]$Command = '', [string]$Why = '',
    [switch]$Status
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
if (-not $p.Admin) { 'REFUSED: the plan has no Admin block (no admin lane).'; exit 1 }
$dir = Get-AdminDir $p
$age = Get-AdminAge $p
$down = if ($age -gt 60) { " The admin runner is DOWN (no heartbeat for $([int]$age) s): Julian must start it at the PC (UAC): pwsh -File tools\lanes\admin.ps1 -Plan $($p.PlanFile) from an elevated pwsh, or Start-AdminRunner." } else { '' }

if ($Status) {
    $q = @(Get-ChildItem (Join-Path $dir 'jobs') -Filter '*.json' -File -ErrorAction SilentlyContinue)
    "admin runner: $(if ($down) { "DOWN (no heartbeat for $([int]$age) s)" } else { 'up' }); queued jobs: $($q.Count) $(($q.BaseName) -join ' ')"
    return
}

$ev = $null
if ($Event -and ($Script -or $Command -or $ScriptArgs.Count)) { 'REFUSED: with -Event the job is exactly what the event says; give no -Script, -ScriptArgs or -Command.'; exit 1 }
if ($Event) {
    # One job per event: a manager restart re-emits open events, which must not run a job twice.
    foreach ($f in @(Get-ChildItem (Join-Path $dir 'jobs'), (Join-Path $dir 'results') -Filter '*.json' -File -ErrorAction SilentlyContinue)) {
        $j = try { Get-Content $f.FullName -Raw -Encoding utf8 | ConvertFrom-Json } catch { $null }
        if ($j -and "$($j.event)" -eq $Event) {
            $state = if ($f.DirectoryName -like '*jobs') { 'is queued' } elseif ($j.refused) { "was refused: $($j.refused)" } else { "ran: exit $($j.exit), log $($j.log)" }
            "ALREADY $($j.job) : event $Event already has a job, which $state. Nothing queued."; return
        }
    }
    $ev = @(Read-JsonLines $p.Events | Where-Object { $_.id -eq $Event }) | Select-Object -First 1
    if (-not $ev) { "REFUSED: no event '$Event'."; exit 1 }
    if (-not $Script) { $Script = "$($ev.script)" }
    if (-not $ScriptArgs.Count -and $ev.args) { $ScriptArgs = @($ev.args) }
    if (-not $Command) { $Command = "$($ev.command)" }
    if (-not $Why) { $Why = "$($ev.text)" }
}
$ScriptArgs = @($ScriptArgs | ForEach-Object { $_ })
if (-not $Script -and -not $Command) { 'REFUSED: give -Script or -Command (or an -Event that has one).'; exit 1 }
if ($Script -and $Command) { 'REFUSED: -Script or -Command, not both.'; exit 1 }

$rel = if ($Script) { Resolve-AdminScript $p $Script } else { $null }
if ($Script -and -not $rel) { "REFUSED: '$Script' is not a .ps1 under tools\ or under the plan's Admin.Roots ($(@($p.Admin.Roots) -join ', ')), or it does not exist."; exit 1 }
$what = if ($rel) { "$rel $($ScriptArgs -join ' ')".Trim() } else { $Command }

if (-not (Test-AdminAllowed $p $rel)) {
    # Julian decides. A lane's own 'admin' event, or a new one for the manager's request, carries the Run/Refuse.
    $answer = if ($Event) { Get-Answer $p $Event } else { $null }
    if ($answer -match '^\s*Refuse') { "REFUSED: Julian answered '$answer' to $Event."; exit 1 }
    if ($answer -notmatch '^\s*Run\b') {
        # Julian approves the exact command, so the question must show it (the event text is only the reason).
        if (-not $Event) {
            $Event = Add-Event $p 'admin' '' "Run as admin: $what$(if ($Why) { " ($Why)" })" @{ unit = ''; options = @('Run', 'Refuse'); recommend = 'Run'; script = $rel; args = $ScriptArgs; command = $Command }
        }
        "NEEDS-JULIAN $Event : not in Admin.Allow. Ask Julian 'Run' or 'Refuse' for exactly this command: $what  ||  After 'Run', run admin-run.ps1 -Event $Event again."
        return
    }
}

$job = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + ('{0:x3}' -f (Get-Random -Maximum 4096))
$obj = [ordered]@{ job = $job; time = (Get-Date -Format 's'); event = $Event; from = $(if ($ev) { "$($ev.pane)" } else { 'manager' })
    script = $rel; args = $ScriptArgs; command = $(if ($rel) { '' } else { $Command }); why = $Why }
$tmp = Join-Path $dir "jobs\$job.tmp"
$obj | ConvertTo-Json -Depth 4 | Set-Content -Path $tmp -Encoding utf8
Move-Item $tmp (Join-Path $dir "jobs\$job.json")
"QUEUED $job : $what$(if ($Event) { " (event $Event)" }). The result arrives as 'ADMIN $job ...'.$down"
