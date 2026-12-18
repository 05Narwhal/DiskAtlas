# Integration test of the wmux transport (build step 3a): panes.json and surfaceId targeting, the layout, tab names, the locks.
#   pwsh -NoProfile -File tools\lanes-next\test-wmux.ps1          (wmux must be running; it is not the Y5 plan: scratch plan "wt")
# It makes a scratch plan, a scratch data folder under %TEMP% and a scratch wmux workspace, uses a FAKE claude (a script that records
# its arguments and sleeps), and removes all three at the end. It does select the scratch workspace for a moment (the second-manager
# check calls Show-WmuxPane, which is what it is for) and puts the workspace Julian was in back afterwards.
param([switch]$Keep)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$repo = (Resolve-Path (Join-Path $here '..\..')).Path
$tmp = Join-Path $env:TEMP "lanes-wt-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
$data = Join-Path $tmp 'data'; $fake = Join-Path $tmp 'fake'
New-Item -ItemType Directory -Force $data, $fake | Out-Null
$planFile = Join-Path $tmp 'plan.psd1'
@"
@{
    Name = 'wt'; Title = 'WT'; Repo = '$($repo -replace "'", "''")'; Data = '$($data -replace "'", "''")'; PlanDoc = 'x.md'; Progress = 'progress'
    Transport = 'wmux'; Model = 'sonnet'; Manager = @{ Model = 'sonnet'; Effort = 'high' }
    Wmux = @{ Slots = 2 }
    Env = @{ PATH = '$(($fake + ';' + $env:PATH) -replace "'", "''")' }
    LaneOrder = @('A', 'B', 'C')
    Lanes = @{ A = @{ Units = @('U1') }; B = @{ Units = @('U2') }; C = @{ Units = @('U3') } }
    Effort = @{ U1 = 'high'; U2 = 'medium'; U3 = 'low' }
    Tags = @{ U2 = 'runner' }
    Prompts = @{ Unit ='Lane {lane} unit {unit} of {doc}.'; Resume = 'Resume.' }
}
"@ | Set-Content $planFile -Encoding utf8
@'
$o = Join-Path $PSScriptRoot "claude-$($env:DISK_ATLAS_PANE).txt"
@("args: " + ($args -join ' | '), "pane=$env:DISK_ATLAS_PANE", "cfg=$env:CLAUDE_CONFIG_DIR", "lane=$env:DISK_ATLAS_LANE", "jobs=$env:CARGO_BUILD_JOBS", "prio=$((Get-Process -Id $PID).PriorityClass)") | Set-Content $o -Encoding utf8
Start-Sleep $(if ($env:FAKE_CLAUDE_SECONDS) { [int]$env:FAKE_CLAUDE_SECONDS } else { 8 })
'@ | Set-Content (Join-Path $fake 'claude.ps1') -Encoding utf8

# Step 4: usage files and the local server are faked, so the real accounts' numbers (and a real llama-server) never change what a check sees.
$usage = Join-Path $tmp 'usage'; New-Item -ItemType Directory -Force $usage | Out-Null
$env:LANES_USAGE_DIR = $usage; $env:LANES_LLAMA_OK = '1'
# Step 5: Julian's real game lists and a real llama-server must not change what a check sees (a Minecraft server was running during the first runs
# and put the scratch supervisor into quiet mode): an empty list until the quiet-mode section, and the server is never stopped, only logged.
'{ "Quiet": [], "Light": [], "LeaveMinutes": 5 }' | Set-Content (Join-Path $tmp 'quiet-empty.json') -Encoding utf8
$env:LANES_QUIET_CONFIG = (Join-Path $tmp 'quiet-empty.json'); $env:LANES_LLAMA_STOP_DRY = '1'
Import-Module (Join-Path $here 'lanes.psm1') -Force
$p = Import-Plan $planFile
$fail = 0
function Check([string]$name, [bool]$ok, [string]$detail = '') {
    if ($ok) { "  ok    $name" } else { $script:fail++; "  FAIL  $name   $detail" }
}
function Wait-Until([scriptblock]$cond, [int]$Sec = 40) { $end = (Get-Date).AddSeconds($Sec); while ((Get-Date) -lt $end) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 700 }; $false }
function Get-Active { $w = Invoke-Wmux @('list-workspaces'); @($w.Data.workspaces | Where-Object { $_.isActive })[0].id }
function Get-CustomTitles($ws) {
    $t = Invoke-Wmux @('tree', '--workspace', $ws); $h = @{}
    function Walk($n) { if ($n.type -eq 'leaf') { foreach ($s in @($n.surfaces)) { $h["$($s.id)"] = "$($s.customTitle)" } } else { foreach ($c in @($n.children)) { Walk $c } } }
    Walk $t.Data.tree; $h
}
$active0 = Get-Active
# No active workspace is refused (wmux may not run, or Julian's workspace would not be put back); a wmux that answers and has NO workspace at all
# has nothing to damage or restore, so the test may run in it (the scratch workspace is then closed again at the end).
$lw0 = Invoke-Wmux @('list-workspaces')
$emptyWmux = [bool]($lw0.Ok -and $lw0.Data -and @($lw0.Data.workspaces).Count -eq 0)
if (-not $active0 -and -not $emptyWmux) { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue; throw 'wmux has no active workspace (is it running?): nothing was changed' }
if ($emptyWmux) { 'note: wmux has no workspace at all; the scratch workspace is the only one and is closed at the end' }
$launch = Join-Path $here 'launch.ps1'
function Type-Launch([string]$pane, [string]$lane, [string]$unit, [int]$secs = 6) {
    $cmd = "`$env:PATH = '$fake;' + `$env:PATH; `$env:FAKE_CLAUDE_SECONDS = '$secs'; pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$planFile`" -Lane $lane$(if ($unit) { " -Unit $unit" })"
    Send-Pane $pane $cmd
}
$ws = ''
try {
    "wmux transport test, scratch plan wt, data $data"
    Check 'plan loads as wmux' ((Test-Wmux) -and $p.Transport -eq 'wmux' -and $p.Panes -eq (Join-Path $data 'panes.json'))
    Check 'status is file based' (Test-FileStatus)
    Check 'wmux answers' ((Invoke-Wmux @('ping')).Text -eq 'pong')

    "-- the layout"
    $m = Initialize-WmuxWorkspace $p
    $ws = $m.workspace
    Check 'workspace created' ([bool]$ws)
    Check 'new workspace did not take focus' ($emptyWmux -or (Get-Active) -eq $active0)
    $mn = Get-PaneName $p 'MGR'; $wn = Get-PaneName $p 'WATCH'
    Check 'manager and watch are in panes.json' ($m.panes.ContainsKey($mn) -and $m.panes.ContainsKey($wn))
    Check '2 slots from plan.Wmux.Slots' (@($m.slots).Count -eq 2) "slots=$(@($m.slots).Count)"
    $again = Initialize-WmuxWorkspace $p
    Check 'Initialize is idempotent' ($again.workspace -eq $ws -and @($again.slots).Count -eq 2)
    $titles = Get-CustomTitles $ws
    Check 'manager tab name' ($titles[(Get-WmuxSurface $mn)] -eq '[WT] Manager') $titles[(Get-WmuxSurface $mn)]
    Check 'watch tab name' ($titles[(Get-WmuxSurface $wn)] -eq '[WT] Watch') $titles[(Get-WmuxSurface $wn)]

    "-- opening panes (slots, then the tab fallback)"
    $sa = Open-WmuxPane $p (Get-PaneName $p 'A'); $sb = Open-WmuxPane $p (Get-PaneName $p 'B'); $sc = Open-WmuxPane $p (Get-PaneName $p 'C')
    Check 'A and B took the two slots' ($sa -and $sb -and $sa -ne $sb -and (@((Read-WmuxMap).slots | ForEach-Object { $_.surface }) -contains $sa))
    Check 'C (no slot left) got its own surface as a tab' ($sc -and $sc -ne $sa -and $sc -ne $sb) "sc=$sc"
    Check 'opening A again returns the same surface' ((Open-WmuxPane $p (Get-PaneName $p 'A')) -eq $sa)
    $fg = Get-Foregrounds
    Check 'every pane is a shell, none is running' ($fg.Count -eq 5 -and (@($fg.Values | Where-Object { $_ -ne 'shell' }).Count -eq 0)) (($fg.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' ')
    Check 'a lane tab has its short name' ((Get-CustomTitles $ws)[$sa] -eq '[WT-A]')

    "-- sending and reading (surfaceId only)"
    $pa = Get-PaneName $p 'A'
    $text = 'Write-Host ''Q1 "q" & % ^ | < > · ❯ Q2'''
    Check 'send accepted' (Send-Pane $pa $text)
    Check 'screen shows the text, special characters intact' (Wait-Until { (Read-Pane $pa 10) -match [regex]::Escape('Q1 "q" & % ^ | < > · ❯ Q2') } 20) (Read-Pane $pa 6)
    Check 'unknown pane: send and read refuse' (-not (Send-Pane 'wt-nope' 'x') -and $null -eq (Read-Pane 'wt-nope' 5) -and -not (Stop-PaneTurn 'wt-nope'))
    Check 'an empty pane name never reaches wmux' ((Get-WmuxSurface '') -eq '' -and -not (Send-Pane '' 'x'))
    # The guard in Invoke-Wmux: these must be refused BEFORE wmux is called (without --surface wmux would use the focused pane, Julian's).
    $refused = @(@('send', 'x'), @('send', '--surface', '', 'x'), @('send-key', 'enter'), @('read-screen'), @('rename-surface'), @('close-surface'), @('focus-surface', ''), @('split', '--down') |
            Where-Object { $r = Invoke-Wmux $_; (-not $r.Ok) -and $r.Text -like 'refused:*' })
    Check 'targetless send / send-key / read-screen / rename / close / focus / split are refused before wmux hears of them' ($refused.Count -eq 8) "refused $($refused.Count) of 8"
    Check 'select-workspace and close-workspace without an id are refused' ((Invoke-Wmux @('select-workspace')).Text -like 'refused:*' -and (Invoke-Wmux @('close-workspace', '')).Text -like 'refused:*')

    "-- a hidden process (the supervisor's situation: no console, no WMUX_SURFACE_ID) reads the same screen"
    $hid = Join-Path $tmp 'hidden.ps1'; $out = Join-Path $tmp 'hidden.out'
    "Import-Module '$here\lanes.psm1' -Force; `$null = Import-Plan '$planFile'; [IO.File]::WriteAllText('$out', (Read-Pane '$pa' 12), [Text.UTF8Encoding]::new(`$false))" | Set-Content $hid -Encoding utf8
    Start-Process pwsh -WindowStyle Hidden -Wait -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $hid)
    $got = if (Test-Path $out) { [IO.File]::ReadAllText($out) } else { '' }
    Check 'hidden process: UTF-8 round trip of · and ❯' ($got.Contains("$([char]0xB7)") -and $got.Contains("$([char]0x276F)")) $got

    "-- a lane session (fake claude): run file, tab name, profile, foreground"
    Check 'launch typed into pane A' (Type-Launch $pa 'A' 'U1' 7)
    Check 'A shows as running (node)' (Wait-Until { (Get-Foregrounds)[$pa] -eq 'node' } 40)
    Check 'A tab named with model and effort' (Wait-Until { (Get-CustomTitles $ws)[$sa] -eq "[WT-A] Sonnet $([char]0xB7) high" } 10) (Get-CustomTitles $ws)[$sa]
    $argsFile = Join-Path $fake "claude-$pa.txt"
    Check 'fake claude was started' (Wait-Until { Test-Path $argsFile } 15)
    $argsText = if (Test-Path $argsFile) { Get-Content $argsFile -Raw } else { '' }
    Check 'it got the lane''s model, effort, remote-control name and prompt' ($argsText -match '--model \| sonnet \| --effort \| high \| --remote-control=' -and $argsText -match 'Lane A unit U1 of x.md' -and $argsText -match "pane=$pa") $argsText
    Check 'A is back to shell after claude ends' (Wait-Until { (Get-Foregrounds)[$pa] -eq 'shell' } 30)
    Check 'the run file is gone' (-not (Test-Path (Get-RunFile $p $pa)))

    "-- locks"
    $mp = $mn
    Check 'launch typed into the manager pane' (Type-Launch $mp 'MGR' '' 40)
    Check 'manager runs' (Wait-Until { (Get-Foregrounds)[$mp] -eq 'node' } 40)
    $lock = Enter-LaneLock (Get-ManagerLockName $p)
    Check 'the manager lock is held by the live manager' ($null -eq $lock)
    if ($lock) { $lock.ReleaseMutex(); $lock.Dispose() }
    $pb = Get-PaneName $p 'B'
    [void](Type-Launch $pb 'MGR' '' 5)
    Check 'a second manager start exits without opening a claude' (Wait-Until { "$(Read-Pane $pb 12)" -match 'a manager already runs for plan wt' } 40) (Read-Pane $pb 8)
    Start-Sleep -Seconds 2
    Check 'the second start did not run claude in B' ((Get-Foregrounds)[$pb] -eq 'shell')
    Check 'the second start brought the manager workspace to the front' ((Get-Active) -eq $ws) (Get-Active)
    [void](Invoke-Wmux @('select-workspace', $active0))
    $titles = Get-CustomTitles $ws
    Check 'manager tab still named' ($titles[(Get-WmuxSurface $mn)] -eq '[WT] Manager') $titles[(Get-WmuxSurface $mn)]
    [void](Stop-PaneTurn $mp)
    $s1 = Enter-LaneLock (Get-SupervisorLockName $p)
    Check 'supervisor lock: the first start gets it' ($null -ne $s1)
    # a second PROCESS must not get it either: supervise.ps1 says so and ends
    $o2 = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $here 'supervise.ps1') -Plan $planFile -Plain 2>&1 | Out-String)
    Check 'a second supervise.ps1 exits at once' ($LASTEXITCODE -eq 0 -and ((Get-Content $p.Log -Raw -ErrorAction SilentlyContinue) -match 'another supervisor already runs')) $o2
    if ($s1) { $s1.ReleaseMutex(); $s1.Dispose() }
    $s3 = Enter-LaneLock (Get-SupervisorLockName $p)
    Check 'a released lock can be taken again' ($null -ne $s3)
    if ($s3) { $s3.ReleaseMutex(); $s3.Dispose() }

    "-- a surface that is gone is a dead lane, never re-found by name"
    [void](Invoke-Wmux @('close-surface', $sb))
    Check 'B is absent from the foregrounds' (Wait-Until { -not (Get-Foregrounds).ContainsKey($pb) } 10)
    $sb2 = Open-WmuxPane $p $pb
    Check 'opening B again gives a new surface' ($sb2 -and $sb2 -ne $sb) "old=$sb new=$sb2"
    Check 'B is a shell again' ((Get-Foregrounds)[$pb] -eq 'shell')

    "-- profile and the account in the tab name"
    $env:CLAUDE_CONFIG_DIR = $null
    [void](Set-LaneProfileEnv 'alt')
    Check 'profile alt sets CLAUDE_CONFIG_DIR' ($env:CLAUDE_CONFIG_DIR -like '*\.claude-account-2') $env:CLAUDE_CONFIG_DIR
    $env:CLAUDE_CONFIG_DIR = $null
    Check 'titles: alt = acct2, local = Qwen, advisor' ((Get-WmuxTitle $p 'wt-l' 'sonnet' 'high' 'opus' 'alt') -eq "[WT-L] Sonnet $([char]0xB7) high $([char]0xB7) adv Opus $([char]0xB7) acct2" -and (Get-WmuxTitle $p 'wt-w' '' '' '' 'local') -eq '[WT-W] Qwen 3.6')

    # ================= step 3b: lanes while the plan runs, and the sidebar asks =================
    "-- step 3b: the manager's first prompt and ask.ps1's manager pane"
    $mpFile = Join-Path $fake "claude-$mn.txt"
    $mpText = if (Test-Path $mpFile) { Get-Content $mpFile -Raw } else { '' }
    Check 'the wmux manager prompt names pane.ps1, ctl.ps1 and blocked.ps1 and the plan file' ($mpText -match 'pane\.ps1' -and $mpText -match 'ctl\.ps1' -and $mpText -match 'blocked\.ps1' -and $mpText -match [regex]::Escape($planFile) -and $mpText -match 'not ordo') $mpText
    $env:ORDO_PANE = ''
    $askOut = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -Command "`$env:DISK_ATLAS_PLAN='$planFile'; `$env:DISK_ATLAS_LANE='MGR'; `$env:DISK_ATLAS_PANE='$mn'; & '$here\ask.ps1' -Kind review -Text 'manager asks' 2>&1" | Out-String)
    Check 'ask.ps1 from the wmux manager files the event on the manager pane (no ORDO_PANE)' (@(Read-JsonLines $p.Events | Where-Object { $_.text -eq 'manager asks' -and $_.pane -eq $mn }).Count -eq 1) $askOut
    $askOut2 = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -Command "`$env:DISK_ATLAS_PLAN='$planFile'; `$env:DISK_ATLAS_LANE='MGR'; `$env:DISK_ATLAS_PANE=''; & '$here\ask.ps1' -Kind review -Text 'manager asks 2' 2>&1" | Out-String)
    Check 'ask.ps1 with no DISK_ATLAS_PANE but lane MGR still finds the manager pane' (@(Read-JsonLines $p.Events | Where-Object { $_.text -eq 'manager asks 2' -and $_.pane -eq $mn }).Count -eq 1) $askOut2
    $askOut3 = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -Command "`$env:DISK_ATLAS_PLAN='$planFile'; `$env:DISK_ATLAS_LANE=''; `$env:DISK_ATLAS_PANE=''; & '$here\ask.ps1' -Kind review -Text 'nobody'" 2>&1 | Out-String)
    Check 'ask.ps1 that cannot tell its pane refuses under wmux (no event)' (-not @(Read-JsonLines $p.Events | Where-Object { $_.text -eq 'nobody' }).Count -and ($askOut3 -replace '\x1b\[[0-9;]*[A-Za-z]', '') -match 'Could not tell') $askOut3

    "-- step 3b: a long fake manager (so the supervisor does not open a second one), then ctl + supervise.ps1 -Once"
    $ctl = Join-Path $here 'ctl.ps1'; $sup = Join-Path $here 'supervise.ps1'
    function Invoke-Ctl([string[]]$CtlArgs) { $o = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File $ctl -Plan $planFile @CtlArgs 2>&1 | Out-String); [pscustomobject]@{ Out = $o; Code = $LASTEXITCODE } }
    function Invoke-Super {
        for ($try = 1; $try -le 3; $try++) {
            $out = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File $sup -Plan $planFile -Once -Plain 2>&1 | Out-String)
            $lt = if (Test-Path $p.Log) { Get-Content $p.Log -Tail 3 -Encoding utf8 } else { @() }
            if (-not ($lt -match 'another supervisor already runs')) { return }
            # A lock clash means the last -Once process was still shutting down: say who holds it, wait, and run again (the check that follows needs a real poll).
            "  note: supervisor lock busy (try $try); holders: " + ((Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" | Where-Object { $_.CommandLine -match 'supervise' } | ForEach-Object { "$($_.ProcessId) $($_.CommandLine.Substring(0, [Math]::Min(120, $_.CommandLine.Length)))" }) -join ' ; ')
            Start-Sleep -Seconds 4
        }
    }
    function Get-Json([string]$f) { if (Test-Path $f) { Get-Content $f -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable } else { $null } }
    function Get-LogText { if (Test-Path $p.Log) { Get-Content $p.Log -Raw -Encoding utf8 } else { '' } }
    [void](Wait-Until { (Get-Foregrounds)[$mp] -eq 'shell' } 70)
    [void](Type-Launch $mp 'MGR' '' 400)
    Check 'the long fake manager runs' (Wait-Until { (Get-Foregrounds)[$mp] -eq 'node' } 40)

    "-- add-lane"
    $rejects = @(
        @('A', @('-Do', 'add-lane', '-Lane', 'A')), @('Z', @('-Do', 'add-lane', '-Lane', 'Z')), @('none', @('-Do', 'add-lane')),
        @('dup unit', @('-Do', 'add-lane', '-Lane', 'D', '-Units', 'U1')), @('bad unit', @('-Do', 'add-lane', '-Lane', 'D', '-Units', 'x1')),
        @('bad profile', @('-Do', 'add-lane', '-Lane', 'D', '-Profile', 'nope')), @('bad effort', @('-Do', 'add-lane', '-Lane', 'D', '-Effort', 'ultra')),
        @('bad branch', @('-Do', 'add-lane', '-Lane', 'D', '-Branch', 'a b')))
    $bad = @($rejects | Where-Object { $r = Invoke-Ctl $_[1]; -not ($r.Code -ne 0 -and $r.Out -match 'REFUSED') } | ForEach-Object { $_[0] })
    Check 'add-lane refuses an existing letter, Z, no letter, a taken unit, a bad unit, profile, effort and branch' ($bad.Count -eq 0) ($bad -join ', ')
    Check 'a refusal changes nothing (no overlay)' (-not (Test-Path $p.Overlay))
    # A LIVE supervisor (hidden, like the real one) for add-lane and set-model: only a process that is already running can log "plan reloaded: lanes added".
    $live = Start-Process pwsh -WindowStyle Hidden -PassThru -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $sup, '-Plan', $planFile, '-Plain')
    Check 'the live supervisor beats (heartbeat)' (Wait-Until { (Test-Path $p.Heartbeat) -and ((Get-Date) - [datetime](Get-Content $p.Heartbeat -Raw).Trim()).TotalSeconds -lt 10 } 40)
    $r = Invoke-Ctl @('-Do', 'add-lane', '-Lane', 'd', '-Units', 'D1,D2', '-Branch', 'wt-d-x', '-Profile', 'alt', '-Note', 'scope: test the thing')
    Check 'add-lane D accepted, with a start queued' ($r.Code -eq 0 -and $r.Out -match 'ADDED lane D' -and $r.Out -match 'QUEUED start of D1') $r.Out
    $p = Import-Plan $planFile
    Check 'the plan now has lane D with its units, efforts and scope note' (@($p.LaneOrder) -contains 'D' -and (@($p.Lanes.D.Units) -join ',') -eq 'D1,D2' -and $p.Effort.D1 -eq 'high' -and $p.Notes.D2 -match 'scope: test the thing' -and $p.Notes.D1 -match 'wt-d-x') ($p.LaneOrder -join ',')
    $ls = Get-LaneLaunchSettings $p 'D' 'D1'
    Check 'lane D launches on sonnet with the alt profile' ($ls.Model -eq 'sonnet' -and $ls.Profile -eq 'alt') "$($ls.Model) $($ls.Profile)"
    $dFile = Join-Path $fake 'claude-wt-d.txt'
    Check 'the live supervisor opened a pane for D and started D1 in it' (Wait-Until { Test-Path $dFile } 60) (Get-LogText)
    $log = Get-LogText
    Check 'the log says: plan reloaded, lanes added: D, and the start-lane command applied' ($log -match 'plan reloaded: .*lanes added: D' -and $log -match 'lane D started at D1') (($log -split "`n" | Select-Object -Last 8) -join ' | ')
    $dText = if (Test-Path $dFile) { Get-Content $dFile -Raw } else { '' }
    Check 'D1 got model, effort, the alt account, the lane prompt, the scope note and the wmux status preamble' ($dText -match '--model \| sonnet \| --effort \| high' -and $dText -match 'cfg=.*\.claude-account-2' -and $dText -match 'Lane D unit D1' -and $dText -match 'scope: test the thing' -and $dText -match 'status\.ps1') $dText
    $sd = Get-WmuxSurface 'wt-d'
    Check 'D has a surface of its own and the tab is named with the account' ($sd -and (Wait-Until { (Get-CustomTitles $ws)[$sd] -eq "[WT-D] Sonnet $([char]0xB7) high $([char]0xB7) acct2" } 15)) (Get-CustomTitles $ws)[$sd]
    Check 'panes.json records the profile of D' ((Read-WmuxMap).panes['wt-d'].profile -eq 'alt')
    Check 'D1 set its status to WORKING' ((Get-Statuses)['wt-d'] -eq 'WORKING D1') "$((Get-Statuses)['wt-d'])"
    Check 'the supervisor state knows D1' (Wait-Until { (Get-Json $p.State).panes['wt-d'].unit -eq 'D1' } 15)
    Check 'D is back at its shell' (Wait-Until { (Get-Foregrounds)['wt-d'] -eq 'shell' } 40)

    "-- set-model and move"
    $r = Invoke-Ctl @('-Do', 'set-model', '-Lane', 'D')
    Check 'set-model with nothing to set is refused' ($r.Code -ne 0 -and $r.Out -match 'REFUSED')
    $r = Invoke-Ctl @('-Do', 'set-model', '-Lane', 'D', '-Model', 'opus', '-Effort', 'low')
    Check 'set-model D opus, effort low' ($r.Code -eq 0 -and $r.Out -match 'SET lane D') $r.Out
    $p = Import-Plan $planFile
    $ls = Get-LaneLaunchSettings $p 'D' 'D2'
    Check 'the lane model wins, the profile stays, the other lanes are untouched, efforts follow' ($ls.Model -eq 'opus' -and $ls.Profile -eq 'alt' -and $p.Effort.D1 -eq 'low' -and $p.Effort.D2 -eq 'low' -and (Get-LaneLaunchSettings $p 'A' 'U1').Model -eq 'sonnet' -and $p.Effort.U1 -eq 'high') "$($ls.Model) $($ls.Profile) $($p.Effort.D1)"
    Check 'the live supervisor logs the lane model change' (Wait-Until { (Get-LogText) -match 'plan reloaded: .*lane models: .*opus' } 20) (($log -split "`n" | Select-Object -Last 4) -join ' | ')
    Stop-Process -Id $live.Id -Force -ErrorAction SilentlyContinue      # the process this test started; the -Once runs below need the supervisor lock
    Check 'the live supervisor is stopped and its lock is free' ($live.WaitForExit(15000) -and ($null -ne ($l2 = Enter-LaneLock (Get-SupervisorLockName $p)))) 'lock still held'
    if ($l2) { $l2.ReleaseMutex(); $l2.Dispose() }
    Remove-Item $dFile -ErrorAction SilentlyContinue
    [void](Type-Launch 'wt-d' 'D' 'D2' 5)
    Check 'D2 launches on opus with low effort (launch.ps1 reads the overlay)' (Wait-Until { (Test-Path $dFile) -and ((Get-Content $dFile -Raw) -match '--model \| opus \| --effort \| low') } 40) (Get-Content $dFile -Raw -ErrorAction SilentlyContinue)
    Check 'D is at its shell again' (Wait-Until { (Get-Foregrounds)['wt-d'] -eq 'shell' } 40)
    $r = Invoke-Ctl @('-Do', 'move', '-Lane', 'D')
    Check 'move without a profile is refused' ($r.Code -ne 0 -and $r.Out -match 'REFUSED')
    $r = Invoke-Ctl @('-Do', 'move', '-Lane', 'D', '-Profile', 'local')
    Check 'move D to the local profile queues a restart of D1' ($r.Code -eq 0 -and $r.Out -match 'QUEUED a restart of D1') $r.Out
    Remove-Item $dFile -ErrorAction SilentlyContinue
    Invoke-Super
    Check 'D1 restarted on the local server: no effort flag, the resume prompt, the Qwen tab, the profile in panes.json' (Wait-Until { (Test-Path $dFile) -and ((Get-Content $dFile -Raw) -match 'cfg=.*\.claude-local') } 60) (Get-Content $dFile -Raw -ErrorAction SilentlyContinue)
    $dText = if (Test-Path $dFile) { Get-Content $dFile -Raw } else { '' }
    Check 'the local session has no --effort and no --remote-control, and gets the resume prompt' ($dText -notmatch '--effort' -and $dText -notmatch 'remote-control' -and $dText -match 'Resume\.') $dText
    Check 'the Qwen tab name and the profile in panes.json' ((Wait-Until { (Get-CustomTitles $ws)[(Get-WmuxSurface 'wt-d')] -eq '[WT-D] Qwen 3.6' } 15) -and (Read-WmuxMap).panes['wt-d'].profile -eq 'local')
    Check 'D is at its shell again (after the local session)' (Wait-Until { (Get-Foregrounds)['wt-d'] -eq 'shell' } 40)

    "-- pause and resume"
    $r = Invoke-Ctl @('-Do', 'pause', '-Pane', 'Q')
    Check 'pause of a lane that does not exist is refused' ($r.Code -ne 0 -and $r.Out -match 'REFUSED')
    # D's session ended 10 minutes ago without a hand-off: the supervisor would relaunch it with the resume prompt, unless the lane is paused.
    $stt = Get-Json $p.State; $stt.panes['wt-d'].launchedAt = (Get-Date).AddMinutes(-10).ToString('o'); $stt.panes['wt-d'].resumes = @()
    $stt | ConvertTo-Json -Depth 6 | Set-Content $p.State -Encoding utf8
    $r = Invoke-Ctl @('-Do', 'pause', '-Pane', 'D')
    Check 'pause D queued' ($r.Code -eq 0 -and $r.Out -match 'QUEUED') $r.Out
    Remove-Item $dFile -ErrorAction SilentlyContinue
    Invoke-Super
    $stt = Get-Json $p.State
    Check 'D is paused in the state, with a note' ($stt.panes['wt-d'].paused -eq $true -and "$($stt.panes['wt-d'].note)" -match '^paused') "$($stt.panes['wt-d'].note)"
    Start-Sleep -Seconds 3
    Check 'a paused lane whose session ended is NOT relaunched' (-not (Test-Path $dFile) -and (Get-Foregrounds)['wt-d'] -eq 'shell')
    Check 'ctl -Status says PAUSED' ((Invoke-Ctl @('-Status')).Out -match 'PAUSED')
    $r = Invoke-Ctl @('-Do', 'resume', '-Pane', 'D')
    Invoke-Super
    $stt = Get-Json $p.State
    Check 'resume D: not paused any more' ($stt.panes['wt-d'].paused -eq $false) "$($stt.panes['wt-d'].paused)"
    Check 'the same dead lane IS relaunched once resumed (so the pause was what held it)' (Wait-Until { Test-Path $dFile } 40) (Get-LogText)
    Check 'D is at its shell again (after the relaunch)' (Wait-Until { (Get-Foregrounds)['wt-d'] -eq 'shell' } 40)
    $r = Invoke-Ctl @('-Do', 'pause', '-Pane', 'all'); Invoke-Super
    Check 'pause all sets the global flag' ((Get-Json $p.State).paused -eq $true -and (Invoke-Ctl @('-Status')).Out -match 'PAUSED: every lane')
    $r = Invoke-Ctl @('-Do', 'resume', '-Pane', 'all'); Invoke-Super
    Check 'resume all clears it' ((Get-Json $p.State).paused -eq $false)

    "-- mode"
    $r = Invoke-Ctl @('-Do', 'mode', '-Value', 'turbo')
    Check 'mode turbo is refused' ($r.Code -ne 0 -and $r.Out -match 'REFUSED')
    $r = Invoke-Ctl @('-Do', 'mode', '-Value', 'quiet')
    Check 'mode quiet is set' ($r.Code -eq 0 -and (Get-RunOptions $p).mode -eq 'quiet') $r.Out
    [void](Invoke-Ctl @('-Do', 'mode', '-Value', 'auto'))
    Check 'mode back to auto' ((Get-RunOptions $p).mode -eq 'auto')

    "-- retire-lane (the session ends, the pane is freed and reused)"
    $dSurface = Get-WmuxSurface 'wt-d'
    [void](Type-Launch 'wt-d' 'D' 'D1' 25)
    Check 'D runs a session again' (Wait-Until { (Get-Foregrounds)['wt-d'] -eq 'node' } 40)
    $stt = Get-Json $p.State; $stt.panes['wt-d'].unit = 'D1'; $stt.panes['wt-d'].done = $false
    $stt | ConvertTo-Json -Depth 6 | Set-Content $p.State -Encoding utf8
    $r = Invoke-Ctl @('-Do', 'retire-lane', '-Lane', 'D')
    Check 'retire-lane refuses a lane that works on a unit, and says -Force' ($r.Code -ne 0 -and $r.Out -match 'REFUSED' -and $r.Out -match '-Force') $r.Out
    Check 'the refusal retired nothing' (@((Read-Overlay $p).retired).Count -eq 0)
    $r = Invoke-Ctl @('-Do', 'retire-lane', '-Lane', 'D', '-Force')
    Check 'retire-lane -Force accepted' ($r.Code -eq 0 -and $r.Out -match 'RETIRED lane D' -and $r.Out -match 'D2') $r.Out
    $p = Import-Plan $planFile
    Check 'the plan no longer runs D: out of LaneOrder, in Skip and Retired' (@($p.LaneOrder) -notcontains 'D' -and @($p.Skip) -contains 'D' -and @($p.Retired) -contains 'D')
    $freed = $false
    for ($i = 0; $i -lt 14 -and -not $freed; $i++) { Invoke-Super; $freed = -not (Read-WmuxMap).panes.ContainsKey('wt-d'); if (-not $freed) { Start-Sleep -Seconds 2 } }
    Check 'the supervisor ended the session and freed the pane' $freed (Get-LogText)
    Check 'its surface is still there, named free, and its slot is open again' ((Get-WmuxSurfaceIds -Fresh).ContainsKey($dSurface) -and (Get-CustomTitles $ws)[$dSurface] -eq '[WT] free' -and @((Read-WmuxMap).slots | Where-Object { $_.name -eq 'wt-d' }).Count -eq 0)
    Check 'the state forgot the pane and the log says retired' (-not (Get-Json $p.State).panes.ContainsKey('wt-d') -and (Get-LogText) -match 'wt-d  retired')
    $r = Invoke-Ctl @('-Do', 'add-lane', '-Lane', 'D', '-Units', 'D9')
    Check 'a retired letter is not reused' ($r.Code -ne 0 -and $r.Out -match 'retired')
    Check 'ctl -Status lists the retired lane' ((Invoke-Ctl @('-Status')).Out -match 'Retired lanes: D')
    $r = Invoke-Ctl @('-Do', 'add-lane', '-Lane', 'E', '-Units', 'E1')
    Remove-Item (Join-Path $fake 'claude-wt-e.txt') -ErrorAction SilentlyContinue
    Invoke-Super
    Check 'a new lane E takes the pane D freed' (Wait-Until { (Get-WmuxSurface 'wt-e') -eq $dSurface } 40) "e=$(Get-WmuxSurface 'wt-e') d=$dSurface"
    Check 'E1 started there' (Wait-Until { Test-Path (Join-Path $fake 'claude-wt-e.txt') } 40)

    "-- the sidebar asks (report-agent): the manager's own pane"
    $o = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $here 'blocked.ps1') -Plan $planFile -Text 'Keep AFP streams?' -Options 'Keep|Drop|Ask me later' -Recommend Keep -Event e1 2>&1 | Out-String)
    Check 'blocked.ps1 raises the question on the manager pane' ($LASTEXITCODE -eq 0 -and $o -match '3 button') $o
    $as = Get-WmuxAgentState $mn
    Check 'the pane is blocked with the reason and 3 choices, recommended first' ($as.state -eq 'blocked' -and $as.blockedReason -eq 'Keep AFP streams?' -and @($as.choices).Count -eq 3 -and $as.choices[0].label -eq 'Keep (Recommended)') ($as | ConvertTo-Json -Depth 4 -Compress)
    Check 'a button types "[Julian via wmux, re e1] Keep" and Enter' ($as.choices[0].text -eq "[Julian via wmux, re e1] Keep`r")
    $o = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $here 'blocked.ps1') -Plan $planFile -Show 2>&1 | Out-String)
    Check 'blocked.ps1 -Show prints state and buttons' ($o -match 'state: blocked' -and $o -match 'Keep \(Recommended\)' -and $o -match '<Enter>') $o
    $o = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $here 'blocked.ps1') -Plan $planFile -Text 'Second?' -Options 'X|Y' -Keys 2>&1 | Out-String)
    $as = Get-WmuxAgentState $mn
    Check 'a second question replaces the first; -Keys sends the keys 1 and 2' ($as.blockedReason -eq 'Second?' -and @($as.choices).Count -eq 2 -and $as.choices[0].key -eq '1' -and $as.choices[1].key -eq '2') ($as | ConvertTo-Json -Depth 4 -Compress)
    Check 'more than 6 options, or a recommendation that is not an option, is refused' ((& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $here 'blocked.ps1') -Plan $planFile -Text 'q' -Options 'a|b|c|d|e|f|g' 2>&1 | Out-String) -match 'At most 6' -and (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $here 'blocked.ps1') -Plan $planFile -Text 'q' -Options 'a|b' -Recommend z 2>&1 | Out-String) -match 'not one of the options')
    $o = (& pwsh -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $here 'blocked.ps1') -Plan $planFile -Clear 2>&1 | Out-String)
    Check 'blocked.ps1 -Clear unblocks the pane' ($LASTEXITCODE -eq 0 -and (Get-WmuxAgentState $mn).state -eq 'idle') $o
    Check 'the agent-state verbs are refused without --surface' ((@(@('report-agent', '--blocked', 'x'), @('answer-agent', '--choice', 'o1'), @('agent-state'), @('report-agent', '--unblocked', '--surface', '') | Where-Object { (Invoke-Wmux $_).Text -like 'refused:*' }).Count -eq 4))

    "-- the buttons' bytes arrive in a pane (recorder in pane B; answer-agent clicks for us)"
    [void](Send-Pane $pb 'while ($true) { $l = Read-Host "in"; "GOT[$l]" }')
    Start-Sleep -Seconds 2
    $ch = @(New-WmuxChoices @('Keep', 'Drop') 'Keep' 'e7')
    Check 'Set-WmuxBlocked on pane B (the helper takes any pane)' (Set-WmuxBlocked $p 'B asks' $ch $pb)
    $sidB = Get-WmuxSurface $pb
    $ans = Invoke-Wmux @('answer-agent', '--surface', $sidB, '--choice', 'o1')
    # In a pwsh prompt the CR submits; a real Claude Code TUI only pastes it (see WMUX-PLAN.md "Step 3b"): this check says nothing about the manager pane.
    Check 'a text button types its text and a CR in a SHELL pane (not proof of submit in Claude Code)' ((Wait-Until { (Read-Pane $pb 12) -match 'GOT\[\[Julian via wmux, re e7\] Keep\]' } 15) -and $ans.Ok) (Read-Pane $pb 8)
    [void](Clear-WmuxBlocked $p $pb)
    Check 'Clear-WmuxBlocked' ((Get-WmuxAgentState $pb).state -eq 'idle')
    $chk = @(New-WmuxChoices @('First', 'Second') '' '' -Keys)
    [void](Set-WmuxBlocked $p 'B keys' $chk $pb)
    [void](Invoke-Wmux @('answer-agent', '--surface', $sidB, '--choice', 'o2'))
    Check 'a key button sends its key (no Enter): the "2" is typed, nothing is submitted' ((Wait-Until { (Read-Pane $pb 6) -match 'in: 2\s*$' } 15) -and (Read-Pane $pb 8) -notmatch 'GOT\[2\]') (Read-Pane $pb 8)
    [void](Clear-WmuxBlocked $p $pb)
    Check 'control characters in an option are flattened (no extra Enter can ride in a label)' ((@(New-WmuxChoices @("a`r`nb") '' 'e')[0].text) -eq "[Julian via wmux, re e] a b`r")

    "-- step 4: what a real Claude Code screen is (captured 2026-12-17, local profile)"
    $rule = '─' * 100
    $scrTrust = @"
$rule
 Accessing workspace:
 C:\x\repo\.worktrees\ex-a
 Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open
 source project, or work from your team). If not, take a moment to review what's in this folder first.
 > No, exit
   Yes, I trust this folder and its repository
 enter to confirm · esc to cancel
"@
    $scrEmpty = "● READY`n✻ Cooked for 55s`n$rule [EX - A] Disk Atlas ─`n>   `n$rule`n  ⏵⏵ auto mode on (shift+tab to cycle)"
    $scrBack = "✻ Worked for 2s`n$rule [EX - A] Disk Atlas ─`n> Write a very long essay about the history of file systems, at least 3000 words, covering FAT, NTFS, HFS+,`n  APFS, ext4, XFS, Btrfs, ZFS and their journals, one section each. `n$rule`n  ⏵⏵ auto mode on"
    $scrRun = "✽ Simmering… (4s · ↓ 45 tokens · thinking)`n$rule [EX - A] Disk Atlas ─`n>  `n$rule`n  ⏵⏵ auto mode on (shift+tab to cycle) · esc to interrupt"
    $scrMenu = "Do you want to proceed?`n$rule`n❯ 1. Yes`n  2. No`n$rule"
    $scrShell = "▓   Julian   ~\repo  dev      18:04:35  ▓`n~#@❯                          ❮  1m 25.69s "
    $pt = Import-PowerShellDataFile (Join-Path $here 'patterns.psd1')
    Check 'the trust dialog is its own kind (it used to read as idle: "No, exit" is pre-selected)' ((Get-PaneKind $scrTrust $pt) -eq 'trust' -and (Get-PaneKind $scrEmpty $pt) -eq 'idle' -and (Get-PaneKind $scrRun $pt) -eq 'running')
    Check 'a menu or a shell is not mistaken for a trust dialog or an idle box' ((Get-PaneKind $scrMenu $pt) -eq 'permission' -and $null -eq (Get-PaneBoxText $scrShell) -and $null -eq (Get-PaneBoxText $scrTrust) -and $null -eq (Get-PaneBoxText $scrMenu))
    Check 'the input box: empty is "", a restored prompt is its whole text over its rows, a running turn has an empty box' ((Get-PaneBoxText $scrEmpty) -eq '' -and (Get-PaneBoxText $scrBack) -match '^Write a very long essay .*HFS\+, APFS, ext4, XFS.*each\.$' -and (Get-PaneBoxText $scrRun) -eq '')

    "-- step 4: Clear-PaneBox and Send-PaneCommand against a fake TUI (rules, a box, Ctrl+C clears, Ctrl+U clears a row, Enter submits)"
    @'
[Console]::TreatControlCAsInput = $true
$buf = ''; $sub = Join-Path $PSScriptRoot 'tui-submitted.txt'
function Draw { Clear-Host; $r = '─' * 60; 'tui header'; $r; $rows = if ($buf.Length) { for ($i = 0; $i -lt $buf.Length; $i += 40) { $buf.Substring($i, [Math]::Min(40, $buf.Length - $i)) } } else { @('') }; $f = $true; foreach ($row in $rows) { if ($f) { "> $row"; $f = $false } else { "  $row" } }; $r; '  footer' }
Draw
while ($true) {
    $k = [Console]::ReadKey($true)
    if ($k.Key -eq 'C' -and ($k.Modifiers -band [ConsoleModifiers]::Control)) { $buf = ''; Draw; continue }
    if ($k.Key -eq 'U' -and ($k.Modifiers -band [ConsoleModifiers]::Control)) { $n = [Math]::Max(0, ([Math]::Ceiling($buf.Length / 40.0) - 1) * 40); $buf = $buf.Substring(0, $n); Draw; continue }
    if ($k.Key -eq 'Enter') { if ($buf -eq '/exit') { 'TUI-EXITED'; break }; Add-Content $sub $buf; $buf = ''; Draw; continue }
    if ($k.KeyChar -ge ' ') { $buf += $k.KeyChar; Draw }
}
'@ | Set-Content (Join-Path $fake 'fake-tui.ps1') -Encoding utf8
    $pc = Get-PaneName $p 'C'
    [void](Send-Pane $pc "pwsh -NoLogo -NoProfile -File `"$(Join-Path $fake 'fake-tui.ps1')`"")
    Check 'the fake TUI draws its box' (Wait-Until { (Read-Pane $pc 20) -match 'tui header' } 30) (Read-Pane $pc 12)
    [void](Send-WmuxPane $pc ('x' * 100) -NoEnter)
    Check 'the typed text sits in the box (100 chars, 3 rows)' (Wait-Until { ((Get-PaneBoxText (Read-Pane $pc 20)) -replace ' ', '').Length -eq 100 } 20) (Read-Pane $pc 12)
    Check 'Clear-PaneBox empties it (Ctrl+C on a non-empty box)' ((Clear-PaneBox $pc) -and (Get-PaneBoxText (Read-Pane $pc 20)) -eq '') (Read-Pane $pc 12)
    [void](Send-WmuxPane $pc ('y' * 100) -NoEnter); [void](Wait-Until { (Get-PaneBoxText (Read-Pane $pc 20)) -ne '' } 20)
    Check 'Ctrl+U takes one row of the box per key' ((Send-WmuxKey $pc 'u' -Ctrl) -and (Wait-Until { ((Get-PaneBoxText (Read-Pane $pc 20)) -replace ' ', '').Length -eq 80 } 15)) (Get-PaneBoxText (Read-Pane $pc 20))
    $sw = [Diagnostics.Stopwatch]::StartNew()
    Check 'Send-PaneCommand "/exit" clears the leftover text first, so it is the command and not part of a message' ((Send-PaneCommand $pc '/exit') -and (Wait-Until { (Read-Pane $pc 20) -match 'TUI-EXITED' } 20) -and -not (Test-Path (Join-Path $fake 'tui-submitted.txt'))) ((Read-Pane $pc 10) + " submitted: " + (Get-Content (Join-Path $fake 'tui-submitted.txt') -ErrorAction SilentlyContinue))
    [void](Send-Pane $pc 'echo shell-a; echo shell-b')
    [void](Wait-Until { (Read-Pane $pc 20) -match 'shell-b' } 15)
    Check 'a shell that scrolled on after the TUI left is not a box: nothing to clear, no key sent' ($null -eq (Get-PaneBoxText (Read-Pane $pc 30)) -and (Clear-PaneBox $pc)) (Read-Pane $pc 12)

    "-- step 4: usage files, account state and where a launch may run"
    function Set-FakeUsage([string]$leaf, $five, [double]$resetMin, $seven = 5, [double]$sevenResetMin = 4320) {
        $o = [ordered]@{ profile = $leaf; at = [DateTimeOffset]::Now.ToUnixTimeSeconds(); session = 'x'; model = 'claude-sonnet-5-5'; rate_limits = [ordered]@{
            five_hour = [ordered]@{ used_percentage = $five; resets_at = [DateTimeOffset]::Now.AddMinutes($resetMin).ToUnixTimeSeconds() }
            seven_day = [ordered]@{ used_percentage = $seven; resets_at = [DateTimeOffset]::Now.AddMinutes($sevenResetMin).ToUnixTimeSeconds() } } }
        $o | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $usage "$leaf.json") -Encoding utf8
    }
    $p = Import-Plan $planFile
    Set-FakeUsage '.claude' 96 120; Set-FakeUsage '.claude-account-2' 40 120
    $sm = Get-ProfileState $p 'main'; $sa = Get-ProfileState $p 'alt'
    Check 'main at 96 % is full until its reset; alt at 40 % is not; the local profile never is' ($sm.Full -and $sm.Until -gt (Get-Date).AddMinutes(100) -and -not $sa.Full -and -not (Get-ProfileState $p 'local').Full) "$($sm.Why)"
    Check 'a lane with no profile of its own goes to alt when main is full' ((Select-LaneProfile $p 'A' 'U1').Profile -eq 'alt')
    Set-FakeUsage '.claude' 40 120
    Check 'a lane goes back to main as soon as main has room (the choice is made at every launch)' ((Select-LaneProfile $p 'A' 'U1').Profile -eq 'main')
    Set-FakeUsage '.claude' 97 120; Set-FakeUsage '.claude-account-2' 97 200
    $selA = Select-LaneProfile $p 'A' 'U1'; $selB = Select-LaneProfile $p 'B' 'U2'
    Check 'both full: an UNTAGGED unit goes nowhere (Qwen never takes it), and the reset time is the first one' ($selA.Profile -eq '' -and -not $selA.Local -and $selA.Until -and [math]::Abs(($selA.Until - (Get-Date)).TotalMinutes - 120) -lt 3) "$($selA.Reason) $($selA.Until)"
    Check 'both full: a unit tagged runner goes to the local profile' ($selB.Profile -eq 'local' -and $selB.Local) $selB.Reason
    Check 'no free local slot, or no server: the tagged unit waits (transient), it is not sent to Claude' ((Select-LaneProfile $p 'B' 'U2' $false $true).Profile -eq '' -and (Select-LaneProfile $p 'B' 'U2' $false $true).Local -and (Select-LaneProfile $p 'B' 'U2' $true $false).Reason -match 'server')
    $fullUntil = Get-AccountsFullUntil $p
    Set-FakeUsage '.claude-account-2' 10 200
    Check 'Get-AccountsFullUntil (wmux) gives the first reset when every account is full, $null when one has room' ($fullUntil -gt (Get-Date).AddMinutes(100) -and $null -eq (Get-AccountsFullUntil $p))
    Set-FakeUsage '.claude' 99 -5
    Check 'a window whose reset has passed counts as reset (a stale file never holds work)' (-not (Get-ProfileState $p 'main').Full -and (Get-ProfileState $p 'main').Pct5 -eq 0)
    Set-FakeUsage '.claude' 20 120 99 600
    Check 'the weekly window counts too' ((Get-ProfileState $p 'main').Full -and (Get-ProfileState $p 'main').Why -match 'seven_day')
    Set-FakeUsage '.claude' 20 120
    Set-ProfileLimit $p 'main' (Get-Date).AddMinutes(30)
    Check 'a limit banner recorded on a lane makes the account full until its reset, whatever the file says' ((Get-ProfileState $p 'main').Full -and (Get-ProfileState $p 'main').Why -match 'banner')
    Remove-Item (Get-LimitsFile $p) -ErrorAction SilentlyContinue
    Remove-Item (Join-Path $usage '.claude-account-2.json') -ErrorAction SilentlyContinue
    Check 'no usage file at all: not full, and not known (never hold work for a missing file)' (-not (Get-ProfileState $p 'alt').Full -and -not (Get-ProfileState $p 'alt').Known)
    Set-FakeUsage '.claude-account-2' 40 120
    Set-Content (Join-Path $p.Data 'simulate-full-until.txt') -Value (Get-Date).AddMinutes(20).ToString('o')
    Check 'ctl simulate-full makes every Claude account full' ((Get-ProfileState $p 'main').Full -and (Get-ProfileState $p 'alt').Full -and -not (Get-ProfileState $p 'local').Full)
    Remove-Item (Join-Path $p.Data 'simulate-full-until.txt') -ErrorAction SilentlyContinue

    "-- step 4: the supervisor launches on the account Select-LaneProfile names (dead lanes relaunched with the resume prompt)"
    [void](Invoke-Ctl @('-Do', 'pause', '-Pane', 'all')); Invoke-Super; [void](Invoke-Ctl @('-Do', 'resume', '-Pane', 'all'))       # makes sure every lane has a state entry
    function Set-DeadLane([string]$lane, [string]$unit) {
        $pn = Get-PaneName $p $lane
        Remove-Item (Join-Path $fake "claude-$pn.txt") -ErrorAction SilentlyContinue
        [void](Send-Pane $pn 'Clear-Host'); Start-Sleep -Milliseconds 600
        $stt = Get-Json $p.State; $e = $stt.panes[$pn]
        $e.unit = $unit; $e.launchId = 5; $e.launchedAt = (Get-Date).AddMinutes(-10).ToString('o'); $e.resumes = @(); $e.done = $false; $e.paused = $false; $e.pausedFor = ''; $e.held = $null
        $e.restartFailAt = ''; $e.deadSince = ''; $e.pending = $null; $e.switch = $null; $e.handled = ''; $e.note = ''; $e.noteKey = ''
        $stt | ConvertTo-Json -Depth 6 | Set-Content $p.State -Encoding utf8
        Set-LaneStatus $p $pn "WORKING $unit"
    }
    foreach ($l in 'C', 'E') { $pn = Get-PaneName $p $l; $stt = Get-Json $p.State; if ($stt.panes.ContainsKey($pn)) { $stt.panes[$pn].done = $true; $stt | ConvertTo-Json -Depth 6 | Set-Content $p.State -Encoding utf8 } }       # only A and B are judged below
    $pa = Get-PaneName $p 'A'; $pb = Get-PaneName $p 'B'
    [void](Send-WmuxKey $pb 'c' -Ctrl); Start-Sleep -Seconds 1; [void](Send-Pane $pb 'Write-Output (3*14)')       # pane B still runs the byte recorder of the sidebar test
    Check 'pane B is back at a shell (the recorder ended)' (Wait-Until { (Read-Pane $pb 10) -match '(?m)^42\s*$' } 15) (Read-Pane $pb 8)
    [void](Wait-Until { (Get-Foregrounds)[$pa] -eq 'shell' -and (Get-Foregrounds)[$pb] -eq 'shell' } 60)
    Set-FakeUsage '.claude' 96 120; Set-FakeUsage '.claude-account-2' 40 120
    Set-DeadLane 'B' 'U2'; Invoke-Super
    $fb = Join-Path $fake "claude-$pb.txt"
    Check 'main is full: B (dead) is relaunched on alt, as a resume (the Resume prompt, the alt config folder)' (Wait-Until { (Test-Path $fb) -and ((Get-Content $fb -Raw) -match 'cfg=.*\.claude-account-2' -and (Get-Content $fb -Raw) -match 'Resume\.') } 50) ((Get-Content $fb -Raw -ErrorAction SilentlyContinue) + (Get-LogText).Substring([Math]::Max(0, (Get-LogText).Length - 400)))
    Check 'the pane records the profile it runs on, and the tab says acct2' ((Wait-Until { (Read-WmuxMap).panes[$pb].profile -eq 'alt' } 10) -and (Wait-Until { (Get-CustomTitles $ws)[(Get-WmuxSurface $pb)] -match 'acct2' } 10))
    [void](Wait-Until { (Get-Foregrounds)[$pb] -eq 'shell' } 40)
    Set-FakeUsage '.claude' 97 120; Set-FakeUsage '.claude-account-2' 97 200
    Set-DeadLane 'B' 'U2'; Invoke-Super
    Check 'both full: B (unit tagged runner) is relaunched on the local profile (no --effort)' (Wait-Until { (Test-Path $fb) -and ((Get-Content $fb -Raw) -match 'cfg=.*\.claude-local') -and ((Get-Content $fb -Raw) -notmatch '--effort') } 50) (Get-Content $fb -Raw -ErrorAction SilentlyContinue)
    [void](Wait-Until { (Get-Foregrounds)[$pb] -eq 'shell' } 40)
    $fa = Join-Path $fake "claude-$pa.txt"
    Set-DeadLane 'A' 'U1'; Invoke-Super
    $sa2 = (Get-Json $p.State).panes[$pa]
    Check 'both full: A (unit U1 is not tagged) is NOT launched; it is paused for an account, with its launch kept' ($sa2.paused -eq $true -and $sa2.pausedFor -eq 'accounts' -and $sa2.held.unit -eq 'U1' -and $sa2.held.resume -eq $true -and -not (Test-Path $fa)) "$($sa2 | ConvertTo-Json -Compress -Depth 3)"
    Check 'the log says why, and ctl -Status shows the lane as paused' ((Get-LogText) -match 'wt-a  U1 not launched, lane paused: every account is at its limit' -and (Invoke-Ctl @('-Status')).Out -match 'PAUSED|paused|waiting for an account')
    $pauseLines0 = [regex]::Matches((Get-LogText), 'wt-a  U1 not launched, lane paused').Count; Invoke-Super; Start-Sleep -Seconds 2
    Check 'while no account is free, nothing is launched (no spam either: the second poll adds no "paused" line)' (-not (Test-Path $fa) -and ([regex]::Matches((Get-LogText), 'wt-a  U1 not launched, lane paused').Count -eq $pauseLines0)) (((Get-Json $p.State).panes[$pa] | ConvertTo-Json -Compress -Depth 3) + ' LOG: ' + (((Get-LogText) -split "`n" | Where-Object { $_ -match 'wt-a|restored|supervisor (started|exiting)' } | Select-Object -Last 8) -join ' | '))
    Set-FakeUsage '.claude' 20 120
    Invoke-Super
    Check 'an account frees up: A starts by itself, as a fresh resume session on main, and is not paused any more' ((Wait-Until { (Test-Path $fa) -and ((Get-Content $fa -Raw) -match 'Resume\.') -and ((Get-Content $fa -Raw) -notmatch 'account-2|\.claude-local') } 50) -and (Get-Json $p.State).panes[$pa].paused -eq $false -and (Get-Json $p.State).panes[$pa].pausedFor -eq '') ((Get-Content $fa -Raw -ErrorAction SilentlyContinue) + ' ' + ((Get-Json $p.State).panes[$pa] | ConvertTo-Json -Compress -Depth 3))
    [void](Wait-Until { (Get-Foregrounds)[$pa] -eq 'shell' } 40)

    "-- step 4: a RUNNING lane whose account fills up: asked to write its entry, then a fresh session on the other account"
    Set-FakeUsage '.claude' 20 120; Set-FakeUsage '.claude-account-2' 20 120
    Set-DeadLane 'B' 'U2'
    $stt = Get-Json $p.State; $stt.panes[$pb].launchedAt = (Get-Date).AddMinutes(-10).ToString('o'); $stt | ConvertTo-Json -Depth 6 | Set-Content $p.State -Encoding utf8
    [void](Type-Launch $pb 'B' 'U2' 400)                       # a long fake session on its own account (the plan gives lane B no profile: main)
    Check 'B runs a long fake session' (Wait-Until { (Get-Foregrounds)[$pb] -eq 'node' } 40)
    [void](Wait-Until { (Read-WmuxMap).panes[$pb].profile -eq 'main' } 15)
    Set-FakeUsage '.claude' 96 120
    Invoke-Super
    $swl = (Get-Json $p.State).panes[$pb].switch
    Check 'main reaches 96 %: B is asked once to write its progress entry (a switch is open, nothing was restarted)' ($swl -and $swl.to -eq 'alt' -and (Get-LogText) -match 'wt-b  account main is full .*asked to write its progress entry; then it restarts on alt' -and (Get-Foregrounds)[$pb] -eq 'node') "$($swl | ConvertTo-Json -Compress)"
    Invoke-Super
    Check 'a second poll does not ask again' ([regex]::Matches((Get-LogText), 'asked to write its progress entry').Count -eq 1)
    $stt = Get-Json $p.State; $stt.panes[$pb].switch.since = (Get-Date).AddMinutes(-6).ToString('o'); $stt | ConvertTo-Json -Depth 6 | Set-Content $p.State -Encoding utf8
    Invoke-Super
    Check '5 minutes after the ask the switch goes ahead: the session is asked to leave (/exit) for a launch on alt' (((Get-Json $p.State).panes[$pb].pending.profile -eq 'alt') -and (Get-LogText) -match 'switching lane B from main to alt') "$(((Get-Json $p.State).panes[$pb].pending | ConvertTo-Json -Compress))"
    $rj = Get-Content (Get-RunFile $p $pb) -Raw | ConvertFrom-Json; Stop-Process -Id ([int]$rj.pid) -Force -ErrorAction SilentlyContinue     # the fake ignores /exit: end it the way a real exit would
    Remove-Item $fb -ErrorAction SilentlyContinue
    [void](Wait-Until { (Get-Foregrounds)[$pb] -eq 'shell' } 20)
    Invoke-Super
    Check 'the pending launch then starts on alt: a fresh session with the resume prompt' (Wait-Until { (Test-Path $fb) -and ((Get-Content $fb -Raw) -match 'cfg=.*\.claude-account-2' -and (Get-Content $fb -Raw) -match 'Resume\.') } 50) (Get-Content $fb -Raw -ErrorAction SilentlyContinue)
    [void](Wait-Until { (Get-Foregrounds)[$pb] -eq 'shell' } 40)

    "-- step 5: quiet mode (the game lists, the hysteresis, priorities, the tester and Qwen lanes, the server)"
    $envQ = $env:LANES_QUIET_CONFIG; Remove-Item Env:\LANES_QUIET_CONFIG; $realCfg = Get-QuietConfig; $env:LANES_QUIET_CONFIG = $envQ      # the file itself, not the empty scratch list
    Check 'the real quiet.json parses, has both lists filled and a positive LeaveMinutes (Julian edits its entries freely)' (@($realCfg.Quiet).Count -ge 1 -and @($realCfg.Light).Count -ge 1 -and [int]$realCfg.LeaveMinutes -gt 0) ($realCfg | ConvertTo-Json -Compress -Depth 4)
    $qc = Join-Path $tmp 'quiet.json'
    @'
{ "Quiet": ["Lanes-Test-Heavy.exe", { "Name": "lanes-test-host", "CommandLine": "127.0.0.1" }, { "Name": "lanes-test-host2", "CommandLine": "nomatch-xyz" }],
  "Light": ["lanes-test-light"], "LeaveMinutes": 5, "QuietJobs": 6, "LightJobs": 12 }
'@ | Set-Content $qc -Encoding utf8
    $env:LANES_QUIET_CONFIG = $qc; $env:LANES_LLAMA_STOP_DRY = '1'
    $cfgT = Get-QuietConfig
    Check 'a scratch quiet.json: names lose .exe and case, a CommandLine entry keeps its text' (@($cfgT.Quiet.Name) -contains 'lanes-test-heavy' -and @($cfgT.Quiet | Where-Object { $_.Name -eq 'lanes-test-host' }).CommandLine -eq '127.0.0.1' -and $cfgT.LightJobs -eq 12)
    function Start-FakeGame([string]$exe) {
        $x = Join-Path $tmp "$exe.exe"; if (-not (Test-Path $x)) { Copy-Item (Join-Path $env:SystemRoot 'System32\PING.EXE') $x }
        Start-Process $x -ArgumentList '-n', '150', '127.0.0.1' -WindowStyle Hidden -PassThru
    }
    $g0 = Get-GameMatches $cfgT
    Check 'no listed process runs: nothing matches, the target is fast' (@($g0.Quiet).Count -eq 0 -and @($g0.Light).Count -eq 0 -and (Resolve-ModeTarget $g0) -eq 'fast')
    $gh = Start-FakeGame 'lanes-test-heavy'; $gl = Start-FakeGame 'lanes-test-light'; $gx = Start-FakeGame 'lanes-test-host'; $gy = Start-FakeGame 'lanes-test-host2'
    Start-Sleep -Seconds 1
    $g1 = Get-GameMatches $cfgT
    Check 'a listed process on each list is found by its name (the .exe copy, the heavy one wins the target)' (@($g1.Quiet) -contains 'lanes-test-heavy' -and @($g1.Light) -contains 'lanes-test-light' -and (Resolve-ModeTarget $g1) -eq 'quiet') ($g1 | ConvertTo-Json -Compress)
    Check 'a CommandLine entry fires only when the command line contains its text (host: yes, host2: no)' (@($g1.Quiet) -contains 'lanes-test-host[127.0.0.1]' -and -not (@($g1.Quiet) -match 'host2'))
    foreach ($x in $gl, $gx, $gy) { Stop-Process -Id $x.Id -Force -ErrorAction SilentlyContinue }
    $t0 = Get-Date; $ms = @{ Eff = 'fast'; SeenAt = $t0 }
    $c1 = Update-ModeState $ms 'auto' 'quiet' $t0 5
    Check 'a heavier target is taken at once' ($c1 -and $ms.Eff -eq 'quiet')
    $c2 = Update-ModeState $ms 'auto' 'fast' $t0.AddMinutes(3) 5
    Check 'a lighter target waits LeaveMinutes (3 of 5 min: still quiet)' (-not $c2 -and $ms.Eff -eq 'quiet')
    $c2b = Update-ModeState $ms 'auto' 'quiet' $t0.AddMinutes(4) 5; $c3 = Update-ModeState $ms 'auto' 'fast' $t0.AddMinutes(8) 5
    Check 'seeing the heavy game again restarts the wait (4 min + 4 min is not 5 min after the last sighting)' (-not $c2b -and -not $c3 -and $ms.Eff -eq 'quiet')
    $c4 = Update-ModeState $ms 'auto' 'light' $t0.AddMinutes(9.5) 5
    Check '5 min after the last sighting quiet relaxes to what runs now (light), then to fast the same way' ($c4 -and $ms.Eff -eq 'light' -and (Update-ModeState $ms 'auto' 'fast' $t0.AddMinutes(15) 5) -and $ms.Eff -eq 'fast')
    $ms2 = @{ Eff = 'quiet'; SeenAt = $t0 }
    Check 'a forced mode applies at once, both ways, and ignores the lists' ((Update-ModeState $ms2 'fast' 'quiet' $t0 5) -and $ms2.Eff -eq 'fast' -and (Update-ModeState $ms2 'light' 'fast' $t0 5) -and $ms2.Eff -eq 'light')
    $pT = Import-Plan $planFile; $pT.Tags['U2'] = 'tester'
    Check 'Test-QuietHold: tester held in light and quiet, not in fast; a local unit only in quiet; a Claude unit never' ((Test-QuietHold $pT 'light' 'U2' 'main') -and (Test-QuietHold $pT 'quiet' 'U2' 'main') -and -not (Test-QuietHold $pT 'fast' 'U2' 'main') -and (Test-QuietHold $pT 'quiet' 'U1' 'local') -and -not (Test-QuietHold $pT 'light' 'U1' 'local') -and -not (Test-QuietHold $pT 'quiet' 'U1' 'main'))
    # priorities on a scratch tree only: a parent, its child, and an unrelated process that must not change
    $spawn = Join-Path $tmp 'spawn.ps1'; $kidFile = Join-Path $tmp 'kid.pid'
    'param([string]$PidFile) $c = Start-Process pwsh -PassThru -WindowStyle Hidden -ArgumentList "-NoProfile","-Command","Start-Sleep 60"; Set-Content $PidFile $c.Id; Start-Sleep 60' | Set-Content $spawn -Encoding utf8
    $par = Start-Process pwsh -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile', '-File', $spawn, $kidFile
    $unrel = Start-Process pwsh -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command', 'Start-Sleep 60'
    [void](Wait-Until { Test-Path $kidFile } 20); $kid = [int](Get-Content $kidFile -Raw)
    $n1 = Set-TreePriority @($par.Id) 'BelowNormal'
    $par.Refresh(); $kp = Get-Process -Id $kid; $up = Get-Process -Id $unrel.Id
    Check 'Set-TreePriority lowers the root and its child (and only them: the unrelated process stays Normal)' ($n1 -ge 2 -and $par.PriorityClass -eq 'BelowNormal' -and $kp.PriorityClass -eq 'BelowNormal' -and $up.PriorityClass -eq 'Normal') "n=$n1 root=$($par.PriorityClass) kid=$($kp.PriorityClass) other=$($up.PriorityClass)"
    $n2 = Set-TreePriority @($par.Id) 'Normal'; $par.Refresh(); $kp.Refresh()
    Check 'and puts them back to Normal' ($n2 -ge 2 -and $par.PriorityClass -eq 'Normal' -and $kp.PriorityClass -eq 'Normal')
    foreach ($x in $kid, $par.Id, $unrel.Id) { Stop-Process -Id $x -Force -ErrorAction SilentlyContinue }

    # the supervisor: a heavy game starts while lane B (unit U2, now a tester) has a long session and lane A is dead
    Set-Content $planFile -Value ((Get-Content $planFile -Raw) -replace "Tags = @\{ U2 = 'runner' \}", "Tags = @{ U2 = 'tester' }") -Encoding utf8
    Set-FakeUsage '.claude' 20 120; Set-FakeUsage '.claude-account-2' 20 120
    # The sessions of the step before may still run: a pane shell keeps the FAKE_CLAUDE_SECONDS of the last Type-Launch (400 s), so the fake that the
    # supervisor relaunched on alt is still sleeping. End them (the run file pids this test's panes got), or the typed launch below queues behind them.
    foreach ($pn in $pa, $pb) { if (Test-WmuxRunning $pn) { $rj0 = Get-Content (Get-RunFile $p $pn) -Raw | ConvertFrom-Json; Stop-Process -Id ([int]$rj0.pid) -Force -ErrorAction SilentlyContinue } }
    Check 'the fake sessions of the step before are gone (A and B are at their shells)' (Wait-Until { (Get-Foregrounds)[$pb] -eq 'shell' -and (Get-Foregrounds)[$pa] -eq 'shell' } 30)
    Set-DeadLane 'B' 'U2'
    $stt = Get-Json $p.State; $stt.panes[$pb].launchedAt = (Get-Date).AddMinutes(-10).ToString('o'); $stt | ConvertTo-Json -Depth 6 | Set-Content $p.State -Encoding utf8
    [void](Type-Launch $pb 'B' 'U2' 600)
    Check 'B runs a long fake session (U2 is a tester unit)' (Wait-Until { (Get-Foregrounds)[$pb] -eq 'node' } 40)
    [void](Wait-Until { (Test-Path (Get-RunFile $p $pb)) } 10)
    $brun = [int](Get-Content (Get-RunFile $p $pb) -Raw | ConvertFrom-Json).pid
    Set-DeadLane 'A' 'U1'; Remove-Item $fa -ErrorAction SilentlyContinue
    Invoke-Super
    $mj = Read-ModeFile $p
    Check 'a listed heavy game runs: mode.json says quiet with the quiet job cap, and the log says why' ($mj -and $mj.mode -eq 'quiet' -and $mj.jobs -eq 6 -and @($mj.games) -contains 'lanes-test-heavy' -and (Get-LogText) -match 'mode: fast -> quiet \(running: lanes-test-heavy\)') "$($mj | ConvertTo-Json -Compress) $(((Get-LogText) -split "`n" | Select-Object -Last 6) -join ' | ')"
    Check 'the tester lane B is paused for quiet with its launch kept, and is asked to leave (an /exit ladder that starts nothing)' ((Get-Json $p.State).panes[$pb].paused -eq $true -and (Get-Json $p.State).panes[$pb].pausedFor -eq 'quiet' -and (Get-Json $p.State).panes[$pb].held.unit -eq 'U2' -and (Get-Json $p.State).panes[$pb].pending.quiet -eq $true -and (Get-LogText) -match 'wt-b  quiet mode: lane B \(U2\) leaves its session') "$(((Get-Json $p.State).panes[$pb] | ConvertTo-Json -Compress -Depth 3))"
    Check 'the running session of B (the run file pid and below) went to BelowNormal' ((Get-Process -Id $brun -ErrorAction SilentlyContinue).PriorityClass -eq 'BelowNormal') "$((Get-Process -Id $brun -ErrorAction SilentlyContinue).PriorityClass)"
    Check 'a lane launched during quiet mode (A, dead) starts BelowNormal with CARGO_BUILD_JOBS=6' (Wait-Until { (Test-Path $fa) -and ((Get-Content $fa -Raw) -match 'jobs=6' -and (Get-Content $fa -Raw) -match 'prio=BelowNormal') } 50) (Get-Content $fa -Raw -ErrorAction SilentlyContinue)
    Stop-Process -Id $brun -Force -ErrorAction SilentlyContinue          # the fake ignores /exit: end it the way a real exit would
    [void](Wait-Until { (Get-Foregrounds)[$pb] -eq 'shell' } 20)
    [void](Wait-Until { (Get-Foregrounds)[$pa] -eq 'shell' } 40)
    Invoke-Super
    $sbq = (Get-Json $p.State).panes[$pb]
    Check 'the session left: the pending exit is cleared, B stays paused, nothing was relaunched, and the local server is stopped (dry-run line)' ($null -eq $sbq.pending -and $sbq.paused -eq $true -and $sbq.pausedFor -eq 'quiet' -and (Get-LogText) -match 'wt-b  session ended: lane paused for quiet mode' -and (Get-LogText) -match 'quiet mode: the local server would be stopped') "$($sbq.pending | ConvertTo-Json -Compress) fg=$((Get-Foregrounds)[$pb]) brun=$brun alive=$([bool](Get-Process -Id $brun -ErrorAction SilentlyContinue)) run=$(Get-Content (Get-RunFile $p $pb) -Raw -ErrorAction SilentlyContinue) screen=[$((Read-Pane $pb 6) -replace '\s+', ' ')] LOG: $(((Get-LogText) -split "`n" | Select-Object -Last 14) -join ' | ')"
    [void](Invoke-Ctl @('-Do', 'pause', '-Pane', 'A')); Invoke-Super          # the command is queued: the next poll applies it
    Check 'a lane paused with ctl pause is paused for nothing else (pausedFor empty)' ((Get-Json $p.State).panes[$pa].paused -eq $true -and (Get-Json $p.State).panes[$pa].pausedFor -eq '')
    Stop-Process -Id $gh.Id -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 800
    Invoke-Super
    Check 'the game is gone, 0 min later: still quiet (the 5 min hysteresis), B still paused' ((Read-ModeFile $p).mode -eq 'quiet' -and (Get-Json $p.State).panes[$pb].paused -eq $true)
    $m2 = Get-Content (Get-ModeFile $p) -Raw | ConvertFrom-Json; $m2.seenAt = (Get-Date).AddMinutes(-6).ToString('o'); $m2 | ConvertTo-Json | Set-Content (Get-ModeFile $p) -Encoding utf8
    Remove-Item $fb -ErrorAction SilentlyContinue
    Invoke-Super
    Check '6 min after the last sighting: back to fast, the log and mode.json say so' ((Read-ModeFile $p).mode -eq 'fast' -and (Read-ModeFile $p).jobs -eq 0 -and (Get-LogText) -match 'mode: quiet -> fast \(no listed game has run for 5 min\)')
    Check 'B starts again by itself as a fresh resume session at normal priority and no job cap, and is not paused any more' ((Wait-Until { (Test-Path $fb) -and ((Get-Content $fb -Raw) -match 'Resume\.') -and ((Get-Content $fb -Raw) -match 'prio=Normal') -and ((Get-Content $fb -Raw) -notmatch 'jobs=6') } 50) -and (Get-Json $p.State).panes[$pb].paused -eq $false -and (Get-Json $p.State).panes[$pb].pausedFor -eq '') "$(Get-Content $fb -Raw -ErrorAction SilentlyContinue) $(((Get-Json $p.State).panes[$pb] | ConvertTo-Json -Compress -Depth 3))"
    Check 'the lane paused with ctl pause is still paused: quiet mode never resumes what it did not pause' ((Get-Json $p.State).panes[$pa].paused -eq $true -and -not (Get-LogText).Contains('wt-a  fast mode: lane A continues'))
    [void](Invoke-Ctl @('-Do', 'resume', '-Pane', 'A'))
    function Stop-FakeSessions { foreach ($pn in $pa, $pb) { if (Test-WmuxRunning $pn) { $rj0 = Get-Content (Get-RunFile $p $pn) -Raw | ConvertFrom-Json; Stop-Process -Id ([int]$rj0.pid) -Force -ErrorAction SilentlyContinue } }; [void](Wait-Until { (Get-Foregrounds)[$pb] -eq 'shell' -and (Get-Foregrounds)[$pa] -eq 'shell' } 30) }
    Stop-FakeSessions                                   # the panes keep FAKE_CLAUDE_SECONDS=600: the relaunched fakes would sleep for 10 min
    # light mode, forced: a tester unit is not launched; back to fast and it starts
    $stops0 = [regex]::Matches((Get-LogText), 'the local server would be stopped').Count
    [void](Invoke-Ctl @('-Do', 'mode', '-Value', 'light'))
    Set-DeadLane 'B' 'U2'; Remove-Item $fb -ErrorAction SilentlyContinue
    Invoke-Super
    $sbl = (Get-Json $p.State).panes[$pb]
    Check 'mode light (forced): mode.json says light with the light cap; B (tester, dead) is NOT relaunched but paused for the mode' ((Read-ModeFile $p).mode -eq 'light' -and (Read-ModeFile $p).jobs -eq 12 -and $sbl.paused -eq $true -and $sbl.pausedFor -eq 'quiet' -and -not (Test-Path $fb) -and (Get-LogText) -match 'wt-b  U2 not launched, lane paused: light mode') "$(Read-ModeFile $p | ConvertTo-Json -Compress) $($sbl | ConvertTo-Json -Compress -Depth 3)"
    Check 'light mode does not stop the server' (([regex]::Matches((Get-LogText), 'the local server would be stopped')).Count -eq $stops0 -and $stops0 -ge 1)
    [void](Invoke-Ctl @('-Do', 'mode', '-Value', 'fast'))
    Invoke-Super
    Check 'mode fast (forced, at once): B starts again as a fresh session' (Wait-Until { (Test-Path $fb) -and ((Get-Content $fb -Raw) -match 'Resume\.') } 50) (Get-Content $fb -Raw -ErrorAction SilentlyContinue)
    [void](Invoke-Ctl @('-Do', 'mode', '-Value', 'auto'))
    Stop-FakeSessions
    Set-Content $planFile -Value ((Get-Content $planFile -Raw) -replace "Tags = @\{ U2 = 'tester' \}", "Tags = @{ U2 = 'runner' }") -Encoding utf8
    Remove-Item Env:\LANES_QUIET_CONFIG, Env:\LANES_LLAMA_STOP_DRY -ErrorAction SilentlyContinue

    "-- every new function on its FIRST call in a fresh hidden process (the first call of a process has failed before)"
    $hid2 = Join-Path $tmp 'hidden2.ps1'; $out2 = Join-Path $tmp 'hidden2.out'
    @"
Import-Module '$here\lanes.psm1' -Force; `$null = Import-Plan '$planFile'
`$r = @()
`$s = Get-WmuxAgentState '$mn'; `$r += "state1=`$(`$s.state)"                                       # the very first wmux call of this process
`$r += "settings=`$((Get-LaneLaunchSettings (Import-Plan '$planFile') 'A' 'U1').Model)"
`$r += "choices=`$(@(New-WmuxChoices @('x','y') 'x' 'e1').Count)"
`$r += "blocked=`$(Set-WmuxBlocked (Import-Plan '$planFile') 'hidden asks' @(New-WmuxChoices @('x') '' 'e1'))"
`$r += "state2=`$((Get-WmuxAgentState '$mn').state)"
`$r += "clear=`$(Clear-WmuxBlocked (Import-Plan '$planFile'))"
`$r += "prompt=`$((Get-WmuxManagerPrompt (Import-Plan '$planFile') '$here') -match 'blocked\.ps1')"
[IO.File]::WriteAllText('$out2', (`$r -join "``n"), [Text.UTF8Encoding]::new(`$false))
"@ | Set-Content $hid2 -Encoding utf8
    Start-Process pwsh -WindowStyle Hidden -Wait -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $hid2)
    $got2 = if (Test-Path $out2) { Get-Content $out2 -Raw } else { '' }
    Check 'hidden process: the first call (agent-state) answers, and every other new function works' ($got2 -match 'state1=idle' -and $got2 -match 'settings=sonnet' -and $got2 -match 'choices=2' -and $got2 -match 'blocked=True' -and $got2 -match 'state2=blocked' -and $got2 -match 'clear=True' -and $got2 -match 'prompt=True') $got2
} finally {
    Remove-Item Env:\LANES_USAGE_DIR, Env:\LANES_LLAMA_OK, Env:\LANES_QUIET_CONFIG, Env:\LANES_LLAMA_STOP_DRY -ErrorAction SilentlyContinue
    foreach ($gp in 'gh', 'gl', 'gx', 'gy', 'par', 'unrel') { $gv = Get-Variable -Name $gp -ValueOnly -ErrorAction SilentlyContinue; if ($gv -and $gv.Id) { Stop-Process -Id $gv.Id -Force -ErrorAction SilentlyContinue } }     # the scratch processes this test started, by the pids it got
    if ($ws -and -not $Keep) { [void](Invoke-Wmux @('close-workspace', $ws)) }
    if ($active0) { [void](Invoke-Wmux @('select-workspace', $active0)) }
    if (-not $Keep) { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }
}
""
if ($fail) { "$fail check(s) FAILED"; exit 1 } else { 'all checks passed'; exit 0 }
