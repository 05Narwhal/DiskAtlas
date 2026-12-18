# Integration test of start.ps1 and stop.ps1 (build step 6): a scratch plan "st" (not "wt": test-wmux.ps1's mutexes), a scratch data folder
# under %TEMP%, a scratch wmux workspace, a FAKE claude that ends on /exit, no Admin block, and -KeepLlama (the real llama-server is never touched).
#   pwsh -NoProfile -File tools\lanes-next\test-start.ps1     (wmux must be running; do not run it at the same time as test-wmux.ps1)
param([switch]$Keep)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$repo = (Resolve-Path (Join-Path $here '..\..')).Path
$tmp = Join-Path $env:TEMP "lanes-st-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
$data = Join-Path $tmp 'data'; $fake = Join-Path $tmp 'fake'; $usage = Join-Path $tmp 'usage'
New-Item -ItemType Directory -Force $data, $fake, $usage | Out-Null
$planFile = Join-Path $tmp 'plan.psd1'
@"
@{
    Name = 'st'; Title = 'ST'; Repo = '$($repo -replace "'", "''")'; Data = '$($data -replace "'", "''")'; PlanDoc = 'x.md'; Progress = 'progress'
    Transport = 'wmux'; Model = 'sonnet'; Manager = @{ Model = 'sonnet'; Effort = 'high' }
    Wmux = @{ Slots = 2 }
    Env = @{ PATH = '$(($fake + ';' + $env:PATH) -replace "'", "''")' }
    MaxLanes = 2                  # a wave plan (Y5 is one): C waits for U1, which never passes in this test
    LaneOrder = @('A', 'B', 'C')
    Lanes = @{ A = @{ Units = @('U1') }; B = @{ Units = @('U2') }; C = @{ Units = @('U3'); StartAfter = @('U1') } }
    Effort = @{ U1 = 'high'; U2 = 'medium'; U3 = 'low' }
    Prompts = @{ Unit ='Lane {lane} unit {unit} of {doc}.'; Resume = 'Resume.' }
}
"@ | Set-Content $planFile -Encoding utf8
# A fake claude: records how it was started, then lives until a line "/exit" arrives on its console (what Send-PaneCommand types).
@'
$o = Join-Path $PSScriptRoot "claude-$($env:DISK_ATLAS_PANE).txt"
Add-Content (Join-Path $PSScriptRoot "starts-$($env:DISK_ATLAS_PANE).txt") 'x'     # one line per start: a second start of the same lane shows
@("args: " + ($args -join ' | '), "pane=$env:DISK_ATLAS_PANE", "cfg=$env:CLAUDE_CONFIG_DIR", "lane=$env:DISK_ATLAS_LANE", "started=$((Get-Date).ToString('o'))") | Set-Content $o -Encoding utf8
while ($null -ne ($l = [Console]::ReadLine())) { if ($l.Trim() -eq '/exit') { break } }
'@ | Set-Content (Join-Path $fake 'claude.ps1') -Encoding utf8

$env:LANES_USAGE_DIR = $usage; $env:LANES_LLAMA_OK = '1'
Import-Module (Join-Path $here 'lanes.psm1') -Force
$p = Import-Plan $planFile
$fail = 0
function Check([string]$name, [bool]$ok, [string]$detail = '') { if ($ok) { "  ok    $name" } else { $script:fail++; "  FAIL  $name   $detail" } }
function Wait-Until([scriptblock]$cond, [int]$Sec = 40) { $end = (Get-Date).AddSeconds($Sec); while ((Get-Date) -lt $end) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 700 }; $false }
function Get-Active { $w = Invoke-Wmux @('list-workspaces'); @($w.Data.workspaces | Where-Object { $_.isActive })[0].id }
function Invoke-Script([string]$script, [string[]]$more) {
    # Hidden, with its output in files: a child that starts the hidden supervisor must not be piped (the supervisor would inherit the pipe).
    $out = Join-Path $tmp "run-$([guid]::NewGuid().ToString('N').Substring(0, 6)).out"
    $a = @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $here $script), '-Plan', $planFile) + $more
    $pr = Start-Process pwsh -WindowStyle Hidden -PassThru -ArgumentList $a -RedirectStandardOutput $out -RedirectStandardError "$out.err"
    $done = $pr.WaitForExit(300000)
    [pscustomobject]@{ Code = $(if ($done) { $pr.ExitCode } else { -1 }); Out = $(if (Test-Path $out) { (Get-Content $out -Raw) } else { '' }) + $(if (Test-Path "$out.err") { (Get-Content "$out.err" -Raw) } else { '' }) }
}
function Test-Lock { $l = Enter-LaneLock (Get-SupervisorLockName $p); if ($l) { $l.ReleaseMutex(); $l.Dispose(); $false } else { $true } }

$active0 = Get-Active
$lw0 = Invoke-Wmux @('list-workspaces')
$emptyWmux = [bool]($lw0.Ok -and $lw0.Data -and @($lw0.Data.workspaces).Count -eq 0)
if (-not $active0 -and -not $emptyWmux) { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue; throw 'wmux has no active workspace (is it running?): nothing was changed' }
$apf = Join-Path $env:LOCALAPPDATA 'disk-atlas-lanes\active-plan.txt'
$apBefore = if (Test-Path $apf) { Get-Content $apf -Raw } else { $null }
$ws = ''; $decoy = ''
if (-not $active0) {
    # An empty wmux has no workspace Julian is in, so -NoFocus would prove nothing: a decoy is made active (and closed again at the end).
    $dr = Invoke-Wmux @('new-workspace', '--title', '[ST] decoy', '--panes', '1', '--cwd', $repo)
    if ($dr.Ok -and $dr.Data.workspaceId) { $decoy = "$($dr.Data.workspaceId)"; [void](Invoke-Wmux @('select-workspace', $decoy)); $active0 = $decoy }
}
try {
    "-- first start"
    $r = Invoke-Script 'start.ps1' @('-NoFocus')
    Check 'start.ps1 ends with exit 0' ($r.Code -eq 0) "$($r.Code): $($r.Out)"
    $m = Read-WmuxMap; $ws = "$($m.workspace)"
    Check 'a workspace was made and panes.json names the manager, Watch and two slots' ($ws -and $m.panes.ContainsKey('st-manager') -and $m.panes.ContainsKey('st-watch') -and @($m.slots).Count -eq 2) ($m | ConvertTo-Json -Depth 4 -Compress)
    if ($active0) { Check 'the workspace Julian was in was not switched (-NoFocus)' ((Get-Active) -eq $active0) "active now $(Get-Active)" }
    else { 'note: no decoy workspace could be made, so the focus check is skipped' }
    $mf = Join-Path $fake 'claude-st-manager.txt'; $af = Join-Path $fake 'claude-st-a.txt'; $bf = Join-Path $fake 'claude-st-b.txt'
    Check 'the manager runs (fake claude started in its pane)' (Wait-Until { Test-Path $mf } 30) $r.Out
    Check 'lane A and lane B run, each in its own pane, with their unit prompts' ((Wait-Until { (Test-Path $af) -and (Test-Path $bf) } 90) -and (Get-Content $af -Raw) -match 'Lane A unit U1' -and (Get-Content $bf -Raw) -match 'Lane B unit U2') $r.Out
    $fg = Get-WmuxForegrounds
    $starts = @('a', 'b') | ForEach-Object { $f = Join-Path $fake "starts-st-$_.txt"; if (Test-Path $f) { @(Get-Content $f).Count } else { 0 } }
    $logTxt = if (Test-Path $p.Log) { Get-Content $p.Log -Raw } else { '' }
    Check 'wave plan: each first-wave lane was started exactly once (fake claude and supervisor log), the waiting lane C not at all' (($starts -join ',') -eq '1,1' -and ([regex]::Matches($logTxt, 'st-a\s+U1 launched')).Count -eq 1 -and ([regex]::Matches($logTxt, 'st-b\s+U2 launched')).Count -eq 1 -and -not (Test-Path (Join-Path $fake 'claude-st-c.txt'))) "starts $($starts -join ',')`n$logTxt"
    Check 'the manager, Watch, A and B all read as running' ($fg['st-manager'] -eq 'node' -and $fg['st-watch'] -eq 'node' -and $fg['st-a'] -eq 'node' -and $fg['st-b'] -eq 'node') (($fg.Keys | ForEach-Object { "$_=$($fg[$_])" }) -join ' ')
    Check 'one supervisor runs, with its pid file and lock' ((Test-Lock) -and (Test-Path $p.Pid) -and (Test-PidAlive ([int](Get-Content $p.Pid -Raw).Trim()))) ''
    $pid1 = (Get-Content $p.Pid -Raw).Trim()
    $cmds1 = @(Read-JsonLines (Join-Path $p.Data 'commands.jsonl')).Count
    Check 'two restart commands were queued (one per lane), none for the manager' ($cmds1 -eq 2) "$cmds1"
    $mAt = (Get-Item $mf).LastWriteTimeUtc; $runW = (Get-Content (Get-RunFile $p 'st-watch') -Raw)
    Check 'the Watch tab is titled and the manager tab too' ((Read-WmuxMap).panes['st-watch'].title -match 'Watch' -and (Read-WmuxMap).panes['st-manager'].title -match 'Manager')

    "-- second start (idempotent)"
    $wsCount = @((Invoke-Wmux @('list-workspaces')).Data.workspaces).Count
    $r2 = Invoke-Script 'start.ps1' @('-NoFocus')
    Check 'the second start ends with exit 0 and says what it left alone' ($r2.Code -eq 0 -and $r2.Out -match 'manager: already running' -and $r2.Out -match 'watch: already running' -and $r2.Out -match 'supervisor: already running') $r2.Out
    Check 'still one supervisor (same pid), no new commands, the manager and Watch were not started again' (((Get-Content $p.Pid -Raw).Trim() -eq $pid1) -and @(Read-JsonLines (Join-Path $p.Data 'commands.jsonl')).Count -eq $cmds1 -and (Get-Item $mf).LastWriteTimeUtc -eq $mAt -and (Get-Content (Get-RunFile $p 'st-watch') -Raw) -eq $runW) ''
    Check 'no second workspace was made, and panes.json still has the same workspace' ((Read-WmuxMap).workspace -eq $ws -and @((Invoke-Wmux @('list-workspaces')).Data.workspaces).Count -eq $wsCount)
    $r3 = Invoke-Script 'start.ps1' @('-NoFocus', '-Fresh')
    Check '-Fresh is refused while a supervisor runs' ($r3.Code -ne 0 -and $r3.Out -match 'run stop\.ps1 first') $r3.Out

    "-- stop"
    $r4 = Invoke-Script 'stop.ps1' @('-KeepLlama')
    Check 'stop.ps1 ends with exit 0' ($r4.Code -eq 0) "$($r4.Code): $($r4.Out)"
    Check 'the supervisor is dead and its lock is free' ((-not (Test-Lock)) -and -not (Test-PidAlive ([int]$pid1))) $r4.Out
    Check 'every session ended: the panes are back at their shells' (Wait-Until { $f = Get-WmuxForegrounds; $f -and $f['st-manager'] -eq 'shell' -and $f['st-watch'] -eq 'shell' -and $f['st-a'] -eq 'shell' -and $f['st-b'] -eq 'shell' } 30) $r4.Out
    Check 'the workspace and its panes.json are still there' (((Invoke-Wmux @('list-workspaces')).Data.workspaces | Where-Object { $_.id -eq $ws }) -and (Read-WmuxMap).workspace -eq $ws)

    "-- start again after a stop (the workspace is reused)"
    Remove-Item $mf, $af, $bf -ErrorAction SilentlyContinue
    $r5 = Invoke-Script 'start.ps1' @('-NoFocus')
    Check 'a start after a stop reuses the workspace and starts the manager again' ($r5.Code -eq 0 -and (Read-WmuxMap).workspace -eq $ws -and (Wait-Until { Test-Path $mf } 30)) $r5.Out
    [void](Invoke-Script 'stop.ps1' @('-KeepLlama'))
    Check 'the end state: the supervisor is dead again' (-not (Test-Lock))
    $apAfter = if (Test-Path $apf) { Get-Content $apf -Raw } else { $null }
    Check 'active-plan.txt (the Astera pointer) was not touched' ($apBefore -eq $apAfter)
} finally {
    $sp = 0; if ((Test-Path $p.Pid) -and [int]::TryParse((Get-Content $p.Pid -Raw).Trim(), [ref]$sp) -and (Test-PidAlive $sp)) { Stop-Process -Id $sp -Force -ErrorAction SilentlyContinue }
    Remove-Item Env:\LANES_USAGE_DIR, Env:\LANES_LLAMA_OK -ErrorAction SilentlyContinue
    if ($ws -and -not $Keep) { [void](Invoke-Wmux @('close-workspace', $ws)) }
    if ($decoy -and -not $Keep) { [void](Invoke-Wmux @('close-workspace', $decoy)) }
    if ($active0 -and $active0 -ne $decoy) { [void](Invoke-Wmux @('select-workspace', $active0)) }
    if (-not $Keep) { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }
}
""
if ($fail) { "$fail check(s) FAILED"; exit 1 } else { 'all checks passed'; exit 0 }
