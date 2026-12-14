# The admin lane: an elevated runner for the jobs the manager queues (admin-run.ps1). a pane or session cannot be elevated,
# so this runs hidden (start-all.ps1 starts it with one UAC prompt, Start-AdminRunner; it needs neither ordo nor Astera) and admin-view.ps1
# shows it through admin-view.ps1 (status, queue, the running job's live output; S starts it, X stops it). By hand,
# from an elevated pwsh:
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\admin.ps1 -Plan tools\y3\plan.psd1
# It runs a job only when its script is in the plan's Admin.Allow list, or when Julian answered the job's event "Run"
# (answers.jsonl). Typed input does nothing: jobs come only from <Data>\admin\jobs. It shares no lock and no file with
# the unelevated tooling (a file or mutex made at high integrity could lock them out): it writes only <Data>\admin.
# Testing the tooling only: -Unelevated runs without admin rights, -Once exits when the queue is empty.
param([Parameter(Mandatory)][string]$Plan, [switch]$Unelevated, [switch]$Once)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin -and -not $Unelevated) { Write-Host 'admin.ps1 must run elevated (start-all.ps1 opens it with a UAC prompt).' -ForegroundColor Red; exit 1 }
if (-not $p.Admin) { Write-Host "$($p.PlanFile) has no Admin block." -ForegroundColor Red; exit 1 }
$mutex = [System.Threading.Mutex]::new($false, "Local\disk-atlas-admin-$($p.Name)")
$own = try { $mutex.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $true }
if (-not $own) { Write-Host 'Another admin runner already runs for this plan. This window can be closed.' -ForegroundColor Yellow; exit 0 }

$dir = Get-AdminDir $p
$jobs = Join-Path $dir 'jobs'; $results = Join-Path $dir 'results'
$hb = Join-Path $dir 'heartbeat.txt'; $log = Join-Path $dir 'admin.log'
$timeoutMin = if ($p.Admin.TimeoutMin) { [int]$p.Admin.TimeoutMin } else { 60 }
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$Host.UI.RawUI.WindowTitle = "[$($p.Title) - admin] Disk Atlas (elevated)"
Set-Content -Path (Join-Path $dir 'admin.pid') -Value $PID

function Beat { Set-Content -Path $hb -Value (Get-Date).ToString('o') }
function Say([string]$m, [string]$color = 'Gray') {
    $line = '{0}  {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $m
    Add-Content -Path $log -Value $line
    Write-Host $line -ForegroundColor $color
}
function Write-Result([string]$id, [hashtable]$r) {
    $tmp = Join-Path $results "$id.json.tmp"
    $r | ConvertTo-Json -Depth 4 | Set-Content -Path $tmp -Encoding utf8
    Move-Item -Force $tmp (Join-Path $results "$id.json")
}

Write-Host ''
Write-Host "  $($p.Title) admin lane  " -BackgroundColor DarkMagenta -ForegroundColor White -NoNewline
Write-Host "  elevated, jobs from $jobs" -ForegroundColor DarkGray
Write-Host "  runs without asking: $(@($p.Admin.Allow) -join ', ')" -ForegroundColor DarkGray
Write-Host "  anything else: only after Julian answers its event 'Run'. Timeout $timeoutMin min a job." -ForegroundColor DarkGray
Write-Host ''
Say 'admin runner started' 'DarkGray'

$stop = Join-Path $dir 'stop'; $current = Join-Path $dir 'current.json'
Remove-Item $stop, $current -Force -ErrorAction SilentlyContinue
while ($true) {
    Beat
    if (Test-Path $stop) { Remove-Item $stop -Force -ErrorAction SilentlyContinue; Say 'admin runner stopped (stop file from admin-view)' 'DarkGray'; break }
    $next = Get-ChildItem $jobs -Filter '*.json' -File -ErrorAction SilentlyContinue | Sort-Object Name | Select-Object -First 1
    if (-not $next) { if ($Once) { break }; Start-Sleep -Seconds 2; continue }
    $id = $next.BaseName
    $job = try { Get-Content $next.FullName -Raw -Encoding utf8 | ConvertFrom-Json } catch { $null }
    Remove-Item $next.FullName -Force -ErrorAction SilentlyContinue
    $res = @{ job = $id; event = "$($job.event)"; from = "$($job.from)"; started = (Get-Date).ToString('o') }
    if (-not $job) { $res.refused = 'unreadable job file'; Write-Result $id $res; Say "$id refused: unreadable job file" 'Red'; continue }

    # Decide: allowlisted script, or Julian's "Run" on the job's event.
    $rel = if ($job.script) { Resolve-AdminScript $p "$($job.script)" } else { $null }
    $argList = @($job.args | Where-Object { $null -ne $_ } | ForEach-Object { "$_" })
    $allowed = Test-AdminAllowed $p $rel
    # Julian's "Run" approves the exact command of its event: the job must match the event, and run once.
    $approved = $false
    if ($job.event) {
        $ev = @(Read-JsonLines $p.Events | Where-Object { $_.id -eq "$($job.event)" }) | Select-Object -First 1
        $evRel = if ($ev -and $ev.script) { Resolve-AdminScript $p "$($ev.script)" } else { $null }
        $same = $ev -and ("$evRel" -eq "$rel") -and ((@($ev.args) -join "`n") -eq ($argList -join "`n")) -and ("$($ev.command)" -eq "$($job.command)")
        $ran = @(Get-ChildItem $results -Filter '*.json' -File -ErrorAction SilentlyContinue | Where-Object { $_.BaseName -ne $id } |
                ForEach-Object { try { Get-Content $_.FullName -Raw | ConvertFrom-Json } catch { } } | Where-Object { "$($_.event)" -eq "$($job.event)" }).Count
        if ($ran) { $res.refused = "event $($job.event) already had a job"; Write-Result $id $res; Say "$id refused: event $($job.event) already had a job" 'Red'; continue }
        $approved = $same -and ("$(Get-Answer $p "$($job.event)")" -match '^\s*Run\b')
    }
    $why = if ($job.script -and -not $rel) { "script '$($job.script)' is not a .ps1 under tools\ or the plan's Admin.Roots" }
           elseif (-not $allowed -and -not $approved) { "not in Admin.Allow, and no 'Run' from Julian on an event '$($job.event)' with exactly this command" }
           else { '' }
    if ($why) { $res.refused = $why; Write-Result $id $res; Say "$id refused: $why" 'Red'; continue }

    $outLog = Join-Path $results "$id.log"
    # A parameter name ("-Force") stays a token, every other argument is a single-quoted literal: no expansion, no
    # injection from an argument. A terminating error is written to the log too, and fails the job.
    $q = { param($t) "'" + ($t -replace "'", "''") + "'" }
    $call = if ($rel) { "& $(& $q (Get-AdminScriptPath $p $rel)) " + (($argList | ForEach-Object { if ($_ -match '^-[A-Za-z]\w*:?$') { $_ } else { & $q $_ } }) -join ' ') }
            else { "& { $($job.command) }" }
    $lg = & $q $outLog
    $body = "`$ErrorActionPreference = 'Continue'; `$global:LASTEXITCODE = 0; try { $call *>&1 | Tee-Object -FilePath $lg; exit `$LASTEXITCODE } catch { (`$_ | Out-String) | Tee-Object -FilePath $lg -Append; exit 1 }"
    $what = if ($rel) { "$rel $($argList -join ' ')" } else { "$($job.command)" }
    $res.what = $what
    Say "$id run ($(if ($allowed) { 'allowlisted' } else { "approved by Julian, $($job.event)" }), from $($job.from)): $what" 'Cyan'
    if ($job.why) { Write-Host "    why: $($job.why)" -ForegroundColor DarkGray }
    $enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($body))
    $t0 = Get-Date
    [ordered]@{ job = $id; what = $what; log = $outLog; started = $t0.ToString('o'); from = "$($job.from)" } | ConvertTo-Json | Set-Content -Path $current -Encoding utf8
    $proc = Start-Process pwsh -NoNewWindow -PassThru -WorkingDirectory $p.Repo -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $enc)
    $timedOut = $false
    while (-not $proc.WaitForExit(2000)) {
        Beat
        if (((Get-Date) - $t0).TotalMinutes -gt $timeoutMin) { $timedOut = $true; & taskkill /T /F /PID $proc.Id 2>&1 | Out-Null; break }
    }
    $proc.WaitForExit()
    $res.exit = if ($timedOut) { -1 } else { $proc.ExitCode }
    $res.seconds = [int]((Get-Date) - $t0).TotalSeconds
    $res.timedOut = $timedOut
    $res.log = $outLog
    $res.tail = if (Test-Path $outLog) { @(Get-Content $outLog -Tail 15 -Encoding utf8) -join "`n" } else { '' }
    Write-Result $id $res
    Remove-Item $current -Force -ErrorAction SilentlyContinue
    $c = if ($res.exit -eq 0) { 'Green' } else { 'Red' }
    Say "$id finished: exit $($res.exit)$(if ($timedOut) { " (timed out after $timeoutMin min, killed)" }) in $($res.seconds) s, log $outLog" $c
}
