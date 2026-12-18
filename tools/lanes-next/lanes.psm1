# Shared functions of the lane tooling (tools/lanes). Plan-agnostic: everything plan-specific is in a plan.psd1
# (see tools/y3/plan.psd1). Used by launch.ps1, start-all.ps1, supervise.ps1, watch.ps1, ask.ps1, answer.ps1.
$ErrorActionPreference = 'Continue'
$script:Ansi = '\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07'

function Import-Plan([string]$Path) {
    if (-not $Path) { $Path = $env:DISK_ATLAS_PLAN }
    if (-not $Path) { $Path = Get-ActivePlanPath }       # Astera sessions have no lane environment: start-all.ps1 leaves a pointer
    if (-not $Path -or -not (Test-Path $Path)) { throw "Plan file not found: '$Path' (pass -Plan or set DISK_ATLAS_PLAN)" }
    $p = Import-PowerShellDataFile -Path $Path
    $p.PlanFile = (Resolve-Path $Path).Path
    foreach ($k in 'Name', 'Repo', 'Data', 'PlanDoc', 'Lanes', 'Effort', 'Prompts') {
        if (-not $p.ContainsKey($k)) { throw "Plan $Path lacks '$k'" }
    }
    if (-not $p.LaneOrder) { $p.LaneOrder = @($p.Lanes.Keys | Sort-Object) }
    New-Item -ItemType Directory -Force $p.Data | Out-Null
    $p.Log = Join-Path $p.Data 'supervisor.log'
    $p.Events = Join-Path $p.Data 'events.jsonl'
    $p.Answers = Join-Path $p.Data 'answers.jsonl'
    $p.State = Join-Path $p.Data 'state.json'
    $p.Heartbeat = Join-Path $p.Data 'heartbeat.txt'
    $p.Delivered = Join-Path $p.Data 'delivered.txt'
    $p.Pid = Join-Path $p.Data 'supervisor.pid'
    $p.Ledger = Join-Path $p.Data 'open-items.jsonl'    # every Open item a passed hand-off carried on (gate)
    $p.FinalCheck = Join-Path $p.Data 'final-check.md'
    if (-not $p.DevBranch) { $p.DevBranch = 'dev' }
    if (-not $p.GateOwners) { $p.GateOwners = @('hand-check') }   # non-unit owners an "unverified" item may have
    $p.Overlay = Join-Path $p.Data 'plan.overlay.json'
    $p.Transport = if ($p.Transport) { "$($p.Transport)".ToLower() } else { 'ordo' }       # 'ordo' (default) | 'astera' | 'wmux'
    if (@('ordo', 'astera', 'wmux') -notcontains $p.Transport) { throw "Plan ${Path}: Transport must be 'ordo', 'astera' or 'wmux', not '$($p.Transport)'" }
    $p.Panes = Join-Path $p.Data 'panes.json'            # wmux: pane name -> surfaceId (the only way a pane is found)
    $script:Transport = $p.Transport; $script:TPlan = $p
    Merge-PlanOverlay $p
    $ro = Get-RunOptions $p; if ([int]$ro.maxLanes -gt 0) { $p.MaxLanes = [int]$ro.maxLanes }     # an option can change how many lanes run at once
    $p
}

# ---- phases: the plan file is the plan as written; <Data>\plan.overlay.json holds what the manager changed while it
# runs (units added, removed, moved; efforts; per-unit notes; prompts of added final units). Every script that calls
# Import-Plan sees both, and the supervisor reloads when either file changes (Get-PlanSignature), so a phase added to
# a lane needs no restart. ctl.ps1 writes the overlay; nothing else does. ----
function Read-Overlay($plan) {
    # Step 3b adds the lane keys: lanes (letter -> branch, units), retired (letters), laneModel (letter -> model, profile).
    $o = @{ units = @(); removed = @(); effort = @{}; notes = @{}; prompts = @{}; order = @{}; lanes = @{}; retired = @(); laneModel = @{} }
    if (-not (Test-Path $plan.Overlay)) { return $o }
    $j = Get-Content $plan.Overlay -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
    if (-not $j) { return $o }
    foreach ($k in @($o.Keys)) { if ($j.ContainsKey($k) -and $null -ne $j[$k]) { $o[$k] = $j[$k] } }
    $o.units = @($o.units); $o.removed = @($o.removed); $o.retired = @($o.retired)
    $o
}
function Write-Overlay($plan, $o) {
    $tmp = "$($plan.Overlay).tmp"
    $o | ConvertTo-Json -Depth 6 | Set-Content -Path $tmp -Encoding utf8
    Move-Item -Force $tmp $plan.Overlay
}
function Merge-PlanOverlay($p) {
    # Applies the overlay to the plan in memory. A broken overlay throws (Import-Plan callers keep their old plan).
    $o = Read-Overlay $p
    $p.Notes = $o.notes
    # Lanes the manager added while the plan runs (ctl.ps1 -Do add-lane). A letter the plan file already has wins over the overlay.
    foreach ($l in @($o.lanes.Keys | Sort-Object)) {
        if ($p.Lanes.ContainsKey($l)) { continue }
        $d = $o.lanes[$l]
        $p.Lanes[$l] = @{ Branch = "$($d.branch)"; Units = @(@($d.units) | ForEach-Object { "$_" }); Added = $true }
        if (@($p.LaneOrder) -notcontains $l) { $p.LaneOrder = @($p.LaneOrder) + $l }
    }
    foreach ($l in @($p.Lanes.Keys)) { $p.Lanes[$l].Units = @($p.Lanes[$l].Units) }
    if ($p.Final) { $p.Final.Units = @($p.Final.Units) }
    foreach ($u in $o.removed) {
        foreach ($l in @($p.Lanes.Keys)) { $p.Lanes[$l].Units = @($p.Lanes[$l].Units | Where-Object { $_ -ne $u }) }
        if ($p.Final) { $p.Final.Units = @($p.Final.Units | Where-Object { $_ -ne $u }) }
    }
    foreach ($a in $o.units) {
        $list = if ($a.lane -eq 'Z') { if ($p.Final) { , @($p.Final.Units) } else { $null } } elseif ($p.Lanes.ContainsKey($a.lane)) { , @($p.Lanes[$a.lane].Units) } else { $null }
        if ($null -eq $list) { continue }
        $list = @($list)
        if ($list -contains $a.unit) { continue }
        $at = if ($a.after) { [array]::IndexOf($list, $a.after) } else { -1 }
        $new = if ($at -ge 0) { @($list[0..$at]) + $a.unit + @(if ($at + 1 -lt $list.Count) { $list[($at + 1)..($list.Count - 1)] }) } else { @($list) + $a.unit }
        if ($a.lane -eq 'Z') { $p.Final.Units = $new } else { $p.Lanes[$a.lane].Units = $new }
        if ($a.effort) { $p.Effort[$a.unit] = "$($a.effort)" }
    }
    # An explicit order for a lane (move-unit) wins over the insert order; units it does not name keep their place after it.
    foreach ($l in @($o.order.Keys)) {
        $want = @($o.order[$l]); $have = @(if ($l -eq 'Z') { $p.Final.Units } else { $p.Lanes[$l].Units })
        $new = @($want | Where-Object { $have -contains $_ }) + @($have | Where-Object { $want -notcontains $_ })
        if ($l -eq 'Z') { $p.Final.Units = $new } else { $p.Lanes[$l].Units = $new }
    }
    foreach ($k in @($o.effort.Keys)) { $p.Effort[$k] = "$($o.effort[$k])" }
    foreach ($k in @($o.prompts.Keys)) { $p.Prompts[$k] = "$($o.prompts[$k])" }
    # A retired lane leaves LaneOrder (nothing supervises, starts or waits for it) and joins Skip (the final unit and Test-PlanComplete ignore it).
    # Its Lanes entry stays, so its progress file and units can still be read.
    $p.Retired = @($o.retired | ForEach-Object { "$_" } | Where-Object { $_ })
    if ($p.Retired.Count) {
        $p.LaneOrder = @($p.LaneOrder | Where-Object { $p.Retired -notcontains $_ })
        $p.Skip = @(@($p.Skip) + $p.Retired | Where-Object { $_ } | Select-Object -Unique)
    }
    $p.LaneModel = $o.laneModel
}
# What a launch of this lane uses: the model and the profile (the account or the local Qwen server). Precedence for the model: a
# `ctl.ps1 -Do set-model` on the lane, then OpusUnits (a unit listed there runs on opus), then Lanes.<X>.Model in the plan file, then
# the plan's Model. The profile: set-model / move, then Lanes.<X>.Profile in the plan file, then '' (the account the shell has).
# The effort is not here: it is per unit (Effort[unit], which set-effort and set-model -Effort change).
function Get-LaneLaunchSettings($plan, [string]$lane, [string]$unit) {
    $base = @{}
    if ($lane -eq 'MGR') { if ($plan.Manager) { $base = $plan.Manager } }
    elseif ($plan.Lanes -and $plan.Lanes.ContainsKey($lane)) { $base = $plan.Lanes[$lane] }
    $ov = @{}; if ($plan.LaneModel -and $plan.LaneModel.ContainsKey($lane) -and $plan.LaneModel[$lane]) { $ov = $plan.LaneModel[$lane] }
    $model = if ($ov.model) { "$($ov.model)" } elseif ($unit -and @($plan.OpusUnits) -contains $unit) { 'opus' } elseif ($base.Model) { "$($base.Model)" } else { "$($plan.Model)" }
    $profile = if ($ov.profile) { "$($ov.profile)" } elseif ($base.Profile) { "$($base.Profile)" } else { '' }
    @{ Model = $model; Profile = $profile }
}
function Get-PlanSignature($plan) {
    # Changes when the plan file or the overlay does: what the supervisor compares each poll.
    $a = if (Test-Path $plan.PlanFile) { (Get-Item $plan.PlanFile).LastWriteTimeUtc.Ticks } else { 0 }
    $b = if (Test-Path $plan.Overlay) { (Get-Item $plan.Overlay).LastWriteTimeUtc.Ticks } else { 0 }
    $of = Join-Path $plan.Data 'options.json'
    $c = if (Test-Path $of) { (Get-Item $of).LastWriteTimeUtc.Ticks } else { 0 }
    "$a|$b|$c"
}
function Get-PlanUnitsMap($plan) {
    # lane -> 'U1,U2,...' for comparing two loads of the plan.
    $m = [ordered]@{}
    foreach ($l in $plan.LaneOrder) { $m[$l] = (@($plan.Lanes[$l].Units) -join ',') }
    if ($plan.Final) { $m['Z'] = (@($plan.Final.Units) -join ',') }
    $m
}

$script:ManagerKey = 'MGR'     # the manager's own key. A lane key is ONE letter (M and Y included), so no lane can ever be taken for the manager (2026-12-16: lane M opened a second manager)
function Get-PaneName($plan, [string]$lane) {
    if ($lane -eq $script:ManagerKey) { return "$($plan.Name)-manager" }
    if ($lane -eq 'S!') { return "$($plan.Name)-super" }
    "$($plan.Name)-$($lane.ToLower())"
}
# The Astera tab title of a pane: "[Y5-A] Disk-Atlas" for a lane, "[Y5] Manager" for the manager. The pane name (y5-manager) stays the
# internal key: sessions.json maps it to the session id, and a title is only the fallback when that id is gone.
function Get-SessionTitle($plan, [string]$pane) {
    $pre = "$($plan.Name)-"; $lane = if ($pane.StartsWith($pre)) { $pane.Substring($pre.Length) } else { $pane }
    if ($lane -eq 'manager') { return "[$($plan.Name.ToUpper())] Manager" }
    "[$($plan.Name.ToUpper())-$($lane.ToUpper())] Disk-Atlas"
}
function Get-PaneOfTitle($plan, [string]$title) {
    # the pane a session title belongs to: "[Y5] Manager", the lane form "[Y5-M] Disk-Atlas", or an older plain pane title; $null for anything else
    if ($title -eq "[$($plan.Name.ToUpper())] Manager") { return (Get-PaneName $plan $script:ManagerKey) }
    if ($title -match "^\[$([regex]::Escape($plan.Name.ToUpper()))-(?<l>[A-Z0-9!]+)\] Disk-Atlas$") { return (Get-PaneName $plan $Matches['l']) }
    # an older plain pane title (y5-a): only the plan's own panes. Any title that merely starts with "y5-" (a test session) is not a lane:
    # it showed up as a dead "pane" and kept y5.ps1 from ever reporting "all up" (2026-12-15).
    $known = @(foreach ($l in @($plan.LaneOrder) + @($script:ManagerKey, 'S!')) { Get-PaneName $plan $l }) + @(if ($plan.Final) { Get-PaneName $plan $plan.Final.Pane })
    if ($known -contains $title) { return $title }
    $null
}
# ---- lane waves (Y5): plan.MaxLanes caps the lanes running at once; Lanes.<X>.StartAfter = units (any lane) that must have passed
# their hand-off first (the ledger's `pass` lines, the supervisor's own record); Wave is informational. A lane that has a unit in
# the state is started; one that is LANE-DONE (ps.done) frees its slot. Plans without either key behave as before. ----
function Get-PassedUnits($plan) { @(Read-JsonLines $plan.Ledger | Where-Object { $_.pass } | ForEach-Object { "$($_.pass)" }) }
function Test-PlanComplete($plan) {
    # Complete = the final unit's hand-off passed (the ledger's `pass` line); a plan without a final unit: every lane that is not
    # skipped is LANE-DONE in the supervisor's state. The guardian stops watching when this is true, and only then.
    if ($plan.Final) { $last = @($plan.Final.Units)[-1]; return (@(Get-PassedUnits $plan) -contains "$last") }
    $sv = Read-State $plan
    if (-not $sv -or -not $sv.panes) { return $false }
    foreach ($l in @($plan.LaneOrder)) {
        if (@($plan.Skip) -contains $l) { continue }
        $pn = Get-PaneName $plan $l
        if (-not $sv.panes.ContainsKey($pn) -or -not $sv.panes[$pn].done) { return $false }
    }
    $true
}
function Start-GuardianProcess($plan) {
    # The guardian is a hidden pwsh process like the supervisor (no model, no window).
    $g = Join-Path $PSScriptRoot 'guardian.ps1'
    Start-Process pwsh -WindowStyle Hidden -WorkingDirectory $plan.Repo -PassThru -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $g, '-Plan', $plan.PlanFile)
}
function Test-WavePlan($plan) { [bool]($plan.MaxLanes -or @($plan.LaneOrder | Where-Object { @(@($plan.Lanes[$_].StartAfter) | Where-Object { $_ }).Count }).Count) }
function Test-LaneStarted($plan, $state, [string]$lane, $fg = $null) {
    $pane = Get-PaneName $plan $lane
    $ps = if ($state.panes -and $state.panes.ContainsKey($pane)) { $state.panes[$pane] } else { $null }
    [bool](($ps -and "$($ps.unit)") -or ($fg -and $fg.ContainsKey($pane)))
}
function Get-ActiveLaneCount($plan, $state, $fg = $null) {
    $n = 0
    foreach ($l in $plan.LaneOrder) {
        if (-not (Test-LaneStarted $plan $state $l $fg)) { continue }
        $pane = Get-PaneName $plan $l
        $ps = if ($state.panes.ContainsKey($pane)) { $state.panes[$pane] } else { $null }
        if (-not ($ps -and $ps.done)) { $n++ }
    }
    $n
}
function Get-LaneWaiting($plan, $state, [string]$lane, $fg = $null) {
    # '' when the lane is started or the plan has no waves; else 'waiting: after A1,B2' or 'waiting: slot' or 'eligible'.
    if (-not (Test-WavePlan $plan) -or (Test-LaneStarted $plan $state $lane $fg)) { return '' }
    $miss = @(@($plan.Lanes[$lane].StartAfter) | Where-Object { $_ -and (Get-PassedUnits $plan) -notcontains $_ })
    if ($miss.Count) { return "waiting: after $($miss -join ',')" }
    if ($plan.MaxLanes -and (Get-ActiveLaneCount $plan $state $fg) -ge [int]$plan.MaxLanes) { return 'waiting: slot' }
    'eligible'
}

function Get-LaneOfUnit($plan, [string]$unit) {
    foreach ($l in $plan.LaneOrder) { if (@($plan.Lanes[$l].Units) -contains $unit) { return $l } }
    if ($plan.Final -and @($plan.Final.Units) -contains $unit) { return 'Z' }
    $null
}

$script:LogSink = $null
function Set-LogSink([scriptblock]$sink) { $script:LogSink = $sink }   # supervise.ps1's TUI takes the lines
function Write-Log($plan, [string]$m) {
    $line = '{0}  {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $m
    Add-Content -Path $plan.Log -Value $line
    if ($script:LogSink) { & $script:LogSink $line } else { Write-Host $line }
}

# ---- progress: which units have an entry ("## " heading naming them) in the lane's progress file. ----
function Get-DoneUnits($plan, [string]$lane) {
    # Read from the main checkout and the lane worktree. A heading may name several units ("## S4 and S5: ...").
    $lower = $lane.ToLower()
    $units = if ($lane -eq 'Z') { @($plan.Final.Units) } else { @($plan.Lanes[$lane].Units) }
    $heads = @()
    foreach ($root in @($plan.Repo, (Join-Path $plan.Repo ".worktrees\$($plan.Name)-$lower"))) {
        $f = Join-Path $root "$($plan.Progress)\lane-$lower.md"
        # "## From A4 ...: (unit M4)" is another unit's note to this lane, not an entry for the unit it names.
        if (Test-Path $f) { $heads += @(Select-String -Path $f -Pattern '^##\s' -Encoding utf8 | ForEach-Object { $_.Line } | Where-Object { $_ -notmatch '^##\s+From\s' }) }
    }
    @($units | Where-Object { $u = $_; @($heads | Where-Object { $_ -match "\b$([regex]::Escape($u))\b" }).Count -gt 0 })
}

# ---- resume (start-all.ps1 -Resume): what each lane needs after the supervisor and the manager were down. The lane's own words (its status
# file) and its progress file are the truth for what happened meanwhile; the supervisor's state is only what it had seen. Returns
#   @{ Action = 'done' | 'supervisor' | 'launch'; Unit; SetStatus; Why }
#   done        the supervisor already marked the lane LANE-DONE
#   supervisor  the lane finished something the supervisor never processed (a HANDOFF, a LANE-DONE, or a unit whose progress entry has its
#               Open block but whose session ended before it set the status: SetStatus is that status). No session is started here: the
#               supervisor runs the hand-off gate and launches the next unit in a clear session (a finished unit is NOT reopened)
#   launch      the unit is unfinished: restart it at Unit with the resume prompt ----
function Get-LaneResumeAction($plan, $state, [string]$lane, $statuses) {
    $pane = Get-PaneName $plan $lane
    $ps = if ($state.panes -and $state.panes.ContainsKey($pane)) { $state.panes[$pane] } else { $null }
    $units = @($plan.Lanes[$lane].Units)
    if ($ps -and $ps.done) { return @{ Action = 'done'; Why = 'LANE-DONE already processed' } }
    $st = if ($statuses -and $statuses.ContainsKey($pane)) { "$($statuses[$pane])".Trim() } else { '' }
    if ($st -match '^LANE-DONE') { return @{ Action = 'supervisor'; Why = 'its status says LANE-DONE and the supervisor has not processed it' } }
    if ($st -match '^HANDOFF\s+(\S+)') {
        $x = $Matches[1]; $mine = "$st|$(if ($ps) { [int]$ps.launchId } else { 0 })"
        if ((-not $ps -or "$($ps.handled)" -ne $mine) -and (Get-LaneOfUnit $plan $x)) { return @{ Action = 'supervisor'; Why = "its status says HANDOFF $x and the supervisor has not processed it" } }
    }
    $done = @(Get-DoneUnits $plan $lane)
    $first = @($units | Where-Object { $done -notcontains $_ } | Select-Object -First 1)
    $unit = if ($ps -and $ps.unit -and $units -contains $ps.unit) { "$($ps.unit)" } elseif ($first.Count) { "$($first[0])" } else { '' }
    if (-not $unit) { return @{ Action = 'supervisor'; SetStatus = 'LANE-DONE'; Why = 'every unit has a progress entry' } }
    if ($done -contains $unit) {
        $entry = Get-UnitEntry (Get-ProgressFile $plan $lane $unit) $unit
        $g = Test-UnitGate $plan $unit $entry '' @()
        if ($g.Status -ne 'noentry' -and $g.Status -ne 'noopen') {          # the entry is complete (it has its Open block): the session ended after its work, before its last status
            $i = [array]::IndexOf($units, $unit); $next = if ($i + 1 -lt $units.Count) { $units[$i + 1] } else { '' }
            $ns = if ($next) { "HANDOFF $next" } else { 'LANE-DONE' }
            return @{ Action = 'supervisor'; SetStatus = $ns; Unit = $unit; Why = "$unit has its progress entry with the Open block, but the session ended before it set its status (was '$st')" }
        }
    }
    @{ Action = 'launch'; Unit = $unit; Why = "$unit is unfinished" }
}

# ---- the admin runner (admin.ps1, elevated, outside ordo). It shares no lock or file with the rest: jobs go in
# <Data>\admin\jobs, it writes only <Data>\admin (results, logs, heartbeat). See README "The admin lane". ----
function Get-AdminDir($plan) { $d = Join-Path $plan.Data 'admin'; foreach ($s in 'jobs', 'results') { New-Item -ItemType Directory -Force (Join-Path $d $s) | Out-Null }; $d }
function Get-AdminAge($plan) {
    $hb = Join-Path (Get-AdminDir $plan) 'heartbeat.txt'
    if (-not (Test-Path $hb)) { return 99999 }
    try { ((Get-Date) - [datetime](Get-Content $hb -Raw).Trim()).TotalSeconds } catch { 99999 }
}
function Resolve-AdminScript($plan, [string]$script) {
    # A script named in a job: a .ps1 under the repo's tools folder, given relative to the repo ("tools/y4/x.ps1") or by
    # file name when that is unique among the allowlist's exact entries; or (from Y4) an absolute path under one of the
    # plan's Admin.Roots (lanes' test folders, e.g. X:\disk-atlas-testing). Returns the repo-relative path, or the
    # absolute one, with '/'; $null when it is neither or does not exist.
    $s = ($script -replace '\\', '/').Trim().Trim('"', "'")
    if ($s -match '^[A-Za-z]:/') {
        $full = [IO.Path]::GetFullPath($s)
        foreach ($root in @($plan.Admin.Roots)) {
            if (-not $root) { continue }
            $r = [IO.Path]::GetFullPath($root).TrimEnd('\') + '\'
            if ($full.StartsWith($r, [StringComparison]::OrdinalIgnoreCase) -and $full -like '*.ps1' -and (Test-Path $full -PathType Leaf)) { return ($full -replace '\\', '/') }
        }
        # An absolute path inside the repo's tools folder is taken as its repo-relative form.
        $repo = [IO.Path]::GetFullPath($plan.Repo).TrimEnd('\') + '\'
        if (-not $full.StartsWith($repo, [StringComparison]::OrdinalIgnoreCase)) { return $null }
        $s = $full.Substring($repo.Length) -replace '\\', '/'
    }
    $rel = $s -replace '^\./', ''
    $allow = @($plan.Admin.Allow | ForEach-Object { $_ -replace '\\', '/' } | Where-Object { $_ -notmatch '[*?]' })
    if ($allow -notcontains $rel) { $m = @($allow | Where-Object { ($_ -split '/')[-1] -eq $rel }); if ($m.Count -eq 1) { $rel = $m[0] } }
    $full = [IO.Path]::GetFullPath((Join-Path $plan.Repo $rel))
    $tools = [IO.Path]::GetFullPath((Join-Path $plan.Repo 'tools')) + '\'
    if (-not $full.StartsWith($tools, [StringComparison]::OrdinalIgnoreCase) -or $full -notlike '*.ps1' -or -not (Test-Path $full -PathType Leaf)) { return $null }
    $rel
}
# The file to run for a resolved script (repo-relative or absolute).
function Get-AdminScriptPath($plan, [string]$rel) { if ($rel -match '^[A-Za-z]:/') { $rel -replace '/', '\' } else { Join-Path $plan.Repo $rel } }
# Allow entries are exact paths or wildcards ('tools/y4/*.ps1', 'X:/disk-atlas-testing/y4-*/*.ps1'), '/' or '\'.
function Test-AdminAllowed($plan, [string]$rel) {
    if (-not $rel) { return $false }
    foreach ($a in @($plan.Admin.Allow)) { if ($a -and $rel -like ($a -replace '\\', '/')) { return $true } }
    $false
}
function Start-AdminRunner($plan, [switch]$Visible) {
    # Starts the elevated runner: one UAC prompt on Julian's screen (he must be at the PC). Hidden by default: the ordo
    # pane <plan>-admin (admin-view.ps1) shows it. conhost, not pwsh, is started so that Windows Terminal (the default
    # terminal) does not take the console and ignore the hidden window style.
    $runner = Join-Path $PSScriptRoot 'admin.ps1'
    $cmd = "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$runner`" -Plan `"$($plan.PlanFile)`""
    $style = if ($Visible) { 'Normal' } else { 'Hidden' }
    Start-Process conhost.exe -Verb RunAs -WindowStyle $style -WorkingDirectory $plan.Repo -ArgumentList $cmd
}
function Stop-AdminRunner($plan) { Set-Content -Path (Join-Path (Get-AdminDir $plan) 'stop') -Value (Get-Date).ToString('o') }

# ---- the ordo main window ("center"): its size from the plan, whatever ordo restored or read from its environment. ----
function Set-OrdoCenter($plan, [switch]$DryRun) {
    # Finds the center window (title = the session's name or "ordo", in Windows Terminal, not one of the panes) and
    # sets its visible frame to Ordo.CenterW x Ordo.CenterH px, centered in its monitor's work area. ordo follows a
    # moved center and re-tiles the panes around it. Returns a one-line report.
    if (-not $plan.Ordo -or -not $plan.Ordo.CenterW) { return 'ordo center: no Ordo block in the plan' }
    if (-not ('OrdoWin' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class OrdoWin {
    public delegate bool P(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
    [DllImport("user32.dll")] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int c);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int hh, uint f);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr h, uint f);
    [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr m, ref MONITORINFO i);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int s);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct MONITORINFO { public int cb; public RECT mon, work; public uint flags; }
    public static IntPtr[] Find(string[] titles, uint[] pids) {
        var r = new System.Collections.Generic.List<IntPtr>();
        EnumWindows((h, l) => { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); uint pid; GetWindowThreadProcessId(h, out pid);
            if (Array.IndexOf(titles, sb.ToString()) >= 0 && Array.IndexOf(pids, pid) >= 0) r.Add(h); return true; }, IntPtr.Zero);
        return r.ToArray();
    }
    public static string Place(IntPtr h, int w, int hh) {
        if (IsIconic(h)) ShowWindow(h, 9);   // SW_RESTORE
        var mi = new MONITORINFO(); mi.cb = Marshal.SizeOf(typeof(MONITORINFO));
        GetMonitorInfo(MonitorFromWindow(h, 2), ref mi);   // MONITOR_DEFAULTTONEAREST
        var wa = mi.work;
        RECT win, vis; GetWindowRect(h, out win);
        // The visible frame is smaller than the window rect by the invisible resize borders: size the visible part.
        int dl = 0, dt = 0, dr = 0, db = 0;
        if (DwmGetWindowAttribute(h, 9, out vis, Marshal.SizeOf(typeof(RECT))) == 0) { dl = vis.L - win.L; dt = vis.T - win.T; dr = win.R - vis.R; db = win.B - vis.B; }
        int x = wa.L + (wa.R - wa.L - w) / 2 - dl, y = wa.T + (wa.B - wa.T - hh) / 2 - dt;
        SetWindowPos(h, IntPtr.Zero, x, y, w + dl + dr, hh + dt + db, 0x0014);   // NOZORDER | NOACTIVATE
        return string.Format("{0}x{1} at {2},{3}", w, hh, x + dl, y + dt);
    }
}
'@
    }
    $pids = [uint32[]]@(Get-Process WindowsTerminal -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
    $titles = @('ordo'); if ($env:ORDO_SESSION) { $titles += $env:ORDO_SESSION }
    $hs = @([OrdoWin]::Find([string[]]$titles, $pids))
    if ($hs.Count -ne 1) { return "ordo center: found $($hs.Count) windows titled $($titles -join ' / ') (needs exactly one); size not set" }
    if ($DryRun) { return "ordo center: found window $($hs[0]); would set $($plan.Ordo.CenterW)x$($plan.Ordo.CenterH)" }
    "ordo center: " + [OrdoWin]::Place($hs[0], [int]$plan.Ordo.CenterW, [int]$plan.Ordo.CenterH)
}

# ---- ordo wrappers. ordo prints "ordo: ..." and still exits 0 when the daemon does not answer. ----
function Invoke-Ordo([string[]]$OrdoArgs) {
    $out = (& ordo @OrdoArgs 2>&1 | Out-String) -replace $script:Ansi, ''
    [pscustomobject]@{ Ok = ($out -notmatch '(?m)^ordo: '); Text = $out }
}
function Get-OrdoTable([string]$cmd) {
    # Parses `ordo status` / `ordo agents`: first column = pane, rest of the line = value. $null on failure.
    $r = Invoke-Ordo @($cmd)
    if (-not $r.Ok) { return $null }
    $res = @{}
    foreach ($l in ($r.Text -split "`r?`n" | Select-Object -Skip 1)) {
        if ($l -match '^(\S+)\s+(.*?)\s*$') { $res[$Matches[1]] = $Matches[2] }
    }
    $res
}
function Get-OrdoStatuses { Get-OrdoTable 'status' }
function Get-OrdoForegrounds {
    # pane -> 'node' (a claude session runs) | 'shell' (back at the prompt) | other
    $t = Get-OrdoTable 'agents'
    if ($null -eq $t) { return $null }
    $res = @{}
    foreach ($k in $t.Keys) { $cols = $t[$k] -split '\s+'; $res[$k] = $(if ($cols.Count -ge 2) { $cols[1] } else { '' }) }
    $res
}
function Read-OrdoPane([string]$pane, [int]$lines = 40) {
    $r = Invoke-Ordo @('read', $pane, '--lines', "$lines")
    if (-not $r.Ok) { return $null }
    $r.Text.TrimEnd()
}
function Send-OrdoPane([string]$pane, [string]$text) { (Invoke-Ordo @('send', $pane, $text)).Ok }
function Stop-OrdoPaneTurn([string]$pane) { (Invoke-Ordo @('interrupt', $pane)).Ok }   # Esc/Ctrl-C to the pane: ends a running turn or a stuck command


# ---- the transport adapter (from Y5). Every script calls these five and never ordo or astera directly:
#   Get-Statuses  Get-Foregrounds  Read-Pane  Send-Pane  Stop-PaneTurn   (+ Set-LaneStatus, Start-LaneSession, Stop-LaneSession)
# The plan's Transport picks the implementation ('ordo' = a pane per session; 'astera' = an Astera session whose title is the
# pane name). Import-Plan sets it, so any script that imported a plan gets the right one. A pane name is `<plan>-<lane>`.
# Astera: <Data>\sessions.json maps pane -> session id (refreshed from `sessions list` by title when an id is gone);
# <Data>\status\<pane>.json is what status.ps1 wrote ({text, at}); alive = 'node' and not alive = 'shell' for the supervisor. ----
function Test-Astera { $script:Transport -eq 'astera' }
function Test-Wmux { $script:Transport -eq 'wmux' }
# Three transports, so two questions that used to be one: a lane's status is a FILE under Astera and wmux (only ordo has `ordo status`),
# and only Astera creates a session from outside (wmux, like ordo, types launch.ps1 into the pane's shell).
function Test-FileStatus { $script:Transport -ne 'ordo' }
function Get-Statuses { if (Test-FileStatus) { Get-AsteraStatuses } else { Get-OrdoStatuses } }
function Get-Foregrounds { if (Test-Astera) { Get-AsteraForegrounds } elseif (Test-Wmux) { Get-WmuxForegrounds } else { Get-OrdoForegrounds } }
function Read-Pane([string]$pane, [int]$lines = 40) { if (Test-Astera) { Read-AsteraPane $pane $lines } elseif (Test-Wmux) { Read-WmuxPane $pane $lines } else { Read-OrdoPane $pane $lines } }
function Send-Pane([string]$pane, [string]$text) { if (Test-Astera) { Send-AsteraPane $pane $text } elseif (Test-Wmux) { Send-WmuxPane $pane $text } else { Send-OrdoPane $pane $text } }
function Stop-PaneTurn([string]$pane) { if (Test-Astera) { Send-AsteraPane $pane ([string][char]27) -NoEnter } elseif (Test-Wmux) { Stop-WmuxPaneTurn $pane } else { Stop-OrdoPaneTurn $pane } }

# A lane's own words: `ordo status "..."` under ordo, <Data>\status\<pane>.json under Astera and wmux (status.ps1, launch.ps1, ask.ps1).
function Set-LaneStatus($plan, [string]$pane, [string]$text) {
    if ($plan.Transport -eq 'ordo') { try { & ordo status $text 2>&1 | Out-Null } catch { }; return }
    $dir = Join-Path $plan.Data 'status'; New-Item -ItemType Directory -Force $dir | Out-Null
    $f = Join-Path $dir "$pane.json"; $tmp = "$f.tmp"
    [ordered]@{ text = $text; at = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ss.fffZ') } | ConvertTo-Json -Compress | Set-Content -Path $tmp -Encoding utf8
    Move-Item -Force $tmp $f
}
function Get-AsteraStatuses {
    $dir = Join-Path $script:TPlan.Data 'status'; $res = @{}
    foreach ($f in @(Get-ChildItem $dir -Filter '*.json' -File -ErrorAction SilentlyContinue)) {
        $j = try { Get-Content $f.FullName -Raw -Encoding utf8 | ConvertFrom-Json } catch { $null }
        if ($j -and "$($j.text)".Trim()) { $res[$f.BaseName] = "$($j.text)".Trim() }
    }
    $res
}

# ---- the wmux transport (WMUX-PLAN.md section 4; build step 3a). ----
# A pane is a wmux SURFACE, found only by the surfaceId in <Data>\panes.json (pane name -> surface). There is no title lookup: a lane
# named M can never be taken for the manager, and a surface that is gone is a dead lane (it is given a new slot, never guessed from a name).
# Like ordo, a wmux pane is a shell that stays at its prompt after claude exits; the supervisor types `pwsh launch.ps1 ...` into it.
# Probed 2026-12-17 (wmux 1.98): `send` types the text and does NOT press Enter (send-key enter does); `agent status` still says "running"
# long after its command exited, so liveness is "the surface exists (list-surfaces) AND launch.ps1's run file names a live pwsh";
# `layout agents --count N --anchor-surface S` leaves S on the left (coordinator ratio) and returns N NEW blank panes with their surfaceIds;
# `rename-surface` keeps "·". NEVER use `split`, or any command without --surface/--workspace: they act on the ACTIVE workspace or on the
# caller's own pane (a probe split Julian's Disk Atlas Y5 workspace that way). Every call here passes its target, and Invoke-Wmux REFUSES
# split and any send / send-key / read-screen / rename-surface / close-surface / focus-surface that names no surface (wmux would use the
# focused pane); it also drops WMUX_SURFACE_ID from the child's environment, so the caller's own pane is never a silent default.
$script:Wmux = $null
function Get-WmuxCli {
    if ($script:Wmux) { return $script:Wmux }
    # Not wmux.cmd: cmd.exe re-reads & | < > ^ % in free text. The node client is run directly (the way wmux.ps1 does it on 7.3+).
    $cli = if ($env:WMUX_CLI -and (Test-Path $env:WMUX_CLI)) { $env:WMUX_CLI } else { Join-Path $env:LOCALAPPDATA 'Programs\wmux\resources\cli\wmux.js' }
    if (-not (Test-Path $cli)) { throw "wmux CLI not found at $cli (set WMUX_CLI)" }
    $node = ''; $electron = $false
    if ($env:WMUX_NODE -and (Test-Path $env:WMUX_NODE)) { $node = $env:WMUX_NODE; $electron = [bool]$env:WMUX_NODE_ELECTRON }
    if (-not $node) { $c = @(Get-Command node -CommandType Application -ErrorAction SilentlyContinue)[0]; if ($c) { $node = $c.Source } }
    if (-not $node) { $exe = Join-Path $env:LOCALAPPDATA 'Programs\wmux\wmux.exe'; if (Test-Path $exe) { $node = $exe; $electron = $true } }
    if (-not $node) { throw 'neither node nor wmux.exe was found to run the wmux CLI with' }
    try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch { }       # "·" and "❯" in titles and screens
    $script:Wmux = @{ Node = $node; Cli = $cli; Electron = $electron }
    $script:Wmux                  # returned on the first call too: an assignment alone returns nothing (the first Invoke-Wmux of every process failed with it)
}
function Invoke-Wmux([string[]]$WmuxArgs) {
    # Data = the parsed JSON reply (wmux prints JSON for everything except ping); Ok is false for a non-zero exit, "Error: ..." and "not running".
    # The guard that matters: wmux sends to the FOCUSED pane (Julian's) when `send`, `send-key` or `read-screen` get no surface, and the
    # id-taking verbs would act on the caller's own pane. So a call that names no surface is refused here, before wmux hears of it.
    $verb = if ($WmuxArgs.Count) { $WmuxArgs[0] } else { '' }
    $why = ''
    if ($verb -eq 'split') { $why = '`split` acts on the active workspace and is never used' }
    elseif (@('send', 'send-key', 'read-screen', 'report-agent', 'answer-agent', 'agent-state', 'report-metadata', 'report-session', 'release-agent', 'report-subagent') -contains $verb) { $i =[array]::IndexOf($WmuxArgs, '--surface'); if ($i -lt 0 -or $i + 1 -ge $WmuxArgs.Count -or -not "$($WmuxArgs[$i + 1])".Trim()) { $why = "$verb needs --surface <id>" } }
    elseif (@('rename-surface', 'close-surface', 'focus-surface', 'select-workspace', 'close-workspace') -contains $verb) { if ($WmuxArgs.Count -lt 2 -or -not "$($WmuxArgs[1])".Trim() -or "$($WmuxArgs[1])".StartsWith('-')) { $why = "$verb needs an id" } }
    if ($why) { return [pscustomobject]@{ Ok = $false; Text = "refused: $why"; Data = $null } }
    $w = Get-WmuxCli
    $saveSurf = $env:WMUX_SURFACE_ID; $saveEl = $env:ELECTRON_RUN_AS_NODE
    Remove-Item Env:\WMUX_SURFACE_ID -ErrorAction SilentlyContinue
    try {
        if ($w.Electron) { $env:ELECTRON_RUN_AS_NODE = '1' }
        $out = (& $w.Node $w.Cli @WmuxArgs 2>&1 | Out-String); $code = $LASTEXITCODE
    } finally {
        if ($null -ne $saveSurf) { $env:WMUX_SURFACE_ID = $saveSurf }
        if ($w.Electron) { if ($null -ne $saveEl) { $env:ELECTRON_RUN_AS_NODE = $saveEl } else { Remove-Item Env:\ELECTRON_RUN_AS_NODE -ErrorAction SilentlyContinue } }
    }
    $text = "$out".Trim()
    $ok = ($code -eq 0) -and ($text -notmatch '^(Error|Usage)\b') -and ($text -notmatch 'wmux is not running')
    $data = $null
    if ($ok -and $text.StartsWith('{')) { try { $data = $text | ConvertFrom-Json } catch { } }
    [pscustomobject]@{ Ok = $ok; Text = $text; Data = $data }
}

# <Data>\panes.json: { workspace, panes: { <pane name>: { surface, pane, title, profile, opened } }, slots: [ { pane, surface, name } ] }.
# `profile` is what step 4's account switch reads and writes; `slots` are the blank layout panes a lane takes when it opens (name = who).
function Read-WmuxMap {
    $m = @{ workspace = ''; panes = @{}; slots = @() }
    $f = $script:TPlan.Panes
    if (Test-Path $f) {
        $j = try { Get-Content $f -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable } catch { $null }
        if ($j) { foreach ($k in @($m.Keys)) { if ($j.ContainsKey($k) -and $null -ne $j[$k]) { $m[$k] = $j[$k] } }; $m.slots = @($m.slots) }
    }
    $m
}
function Edit-WmuxMap([scriptblock]$Edit) {
    # Read, change and write under one lock, tmp then move: the supervisor, the manager's tools and a starting lane all touch it. Step 4's
    # --replace-tab changes a surface id, so nobody caches an id across calls: every operation reads the file again.
    $plan = $script:TPlan
    $mx = [System.Threading.Mutex]::new($false, "Local\disk-atlas-lanes-panes-$($plan.Name)")
    $own = try { $mx.WaitOne(10000) } catch [System.Threading.AbandonedMutexException] { $true }
    if (-not $own) { $mx.Dispose(); throw 'panes.json stayed locked for 10 s' }
    try {
        $m = Read-WmuxMap
        & $Edit $m
        $tmp = "$($plan.Panes).$PID.tmp"
        $m | ConvertTo-Json -Depth 6 | Set-Content -Path $tmp -Encoding utf8
        Move-Item -Force $tmp $plan.Panes
    } finally { $mx.ReleaseMutex(); $mx.Dispose() }
}
function Get-WmuxSurface([string]$pane) {
    # '' when the pane is not in panes.json. Every wmux operation refuses an empty id (see the header).
    $m = Read-WmuxMap
    if ($pane -and $m.panes.ContainsKey($pane)) { "$($m.panes[$pane].surface)" } else { '' }
}
$script:WmuxSurf = @{ At = [datetime]::MinValue; Ids = $null; Ws = '' }
function Get-WmuxSurfaceIds([switch]$Fresh) {
    # surfaceId -> paneId of the lanes workspace, kept 3 s (one supervisor poll asks several times). @{} when the workspace is gone, $null when
    # wmux does not answer (the supervisor is blind then, which is not the same as every lane being dead).
    $m = Read-WmuxMap
    if (-not $m.workspace) { return @{} }
    $c = $script:WmuxSurf
    if (-not $Fresh -and $c.Ids -and $c.Ws -eq $m.workspace -and ((Get-Date) - $c.At).TotalSeconds -lt 3) { return $c.Ids }
    $r = Invoke-Wmux @('list-surfaces', '--workspace', "$($m.workspace)")
    if (-not $r.Ok -or $null -eq $r.Data) {
        $script:WmuxSurf = @{ At = [datetime]::MinValue; Ids = $null; Ws = '' }
        $w = Invoke-Wmux @('list-workspaces')
        if ($w.Ok -and $w.Data -and -not @($w.Data.workspaces | Where-Object { $_.id -eq $m.workspace }).Count) { return @{} }
        return $null
    }
    $ids = @{}; foreach ($s in @($r.Data.surfaces)) { $ids["$($s.id)"] = "$($s.paneId)" }
    $script:WmuxSurf = @{ At = Get-Date; Ids = $ids; Ws = "$($m.workspace)" }
    $ids
}
# launch.ps1 writes <Data>\running\<pane>.json (its own pid) before it starts claude and removes it after: that is how a pane that
# runs a session ('node') is told from one back at its shell prompt ('shell').
function Get-RunFile($plan, [string]$pane) { Join-Path (Join-Path $plan.Data 'running') "$pane.json" }
function Set-LaneRunning($plan, [string]$pane, [string]$unit, [string]$profile) {
    $f = Get-RunFile $plan $pane; New-Item -ItemType Directory -Force (Split-Path $f) | Out-Null
    [ordered]@{ pid = $PID; unit = $unit; profile = $profile; at = (Get-Date).ToString('o') } | ConvertTo-Json -Compress | Set-Content -Path $f -Encoding utf8
}
function Clear-LaneRunning($plan, [string]$pane) {
    $f = Get-RunFile $plan $pane
    if (Test-Path $f) { $j = try { Get-Content $f -Raw | ConvertFrom-Json } catch { $null }; if (-not $j -or [int]$j.pid -eq $PID) { Remove-Item $f -ErrorAction SilentlyContinue } }
}
function Test-WmuxRunning([string]$pane) {
    $f = Get-RunFile $script:TPlan $pane
    if (-not (Test-Path $f)) { return $false }
    $j = try { Get-Content $f -Raw | ConvertFrom-Json } catch { $null }
    [bool]($j -and (Test-PidAlive ([int]$j.pid)))
}
function Get-WmuxForegrounds {
    # pane -> 'node' | 'shell'; a pane whose surface is gone is absent (the supervisor opens it again). $null when wmux does not answer.
    $ids = Get-WmuxSurfaceIds
    if ($null -eq $ids) { return $null }
    $m = Read-WmuxMap; $res = @{}
    foreach ($k in $m.panes.Keys) {
        if (-not $ids.ContainsKey("$($m.panes[$k].surface)")) { continue }
        $res[$k] = if (Test-WmuxRunning $k) { 'node' } else { 'shell' }
    }
    $res
}
function Read-WmuxPane([string]$pane, [int]$lines = 40) {
    $sid = Get-WmuxSurface $pane; if (-not $sid) { return $null }
    $r = Invoke-Wmux @('read-screen', '--surface', $sid, '--lines', "$lines")
    if (-not $r.Ok -or $null -eq $r.Data) { return $null }
    "$($r.Data.text)".TrimEnd()
}
function Send-WmuxPane([string]$pane, [string]$text, [switch]$NoEnter) {
    # Types the text, then presses Enter as its own key (a short pause between: a TUI takes the text as a paste first).
    # Known limit: text that contains a literal "--surface <x>" is eaten by the CLI's flag parser; the tooling never sends that.
    $sid = Get-WmuxSurface $pane; if (-not $sid) { return $false }
    if ($text.Length) { if (-not (Invoke-Wmux @('send', '--surface', $sid, $text)).Ok) { return $false } }
    if ($NoEnter) { return $true }
    Start-Sleep -Milliseconds 250
    (Invoke-Wmux @('send-key', 'enter', '--surface', $sid)).Ok
}
function Stop-WmuxPaneTurn([string]$pane) {
    $sid = Get-WmuxSurface $pane; if (-not $sid) { return $false }
    (Invoke-Wmux @('send-key', 'esc', '--surface', $sid)).Ok
}
function Show-WmuxPane([string]$pane) {
    # Brings the pane's workspace and tab to the front (a second manager start does this instead of opening another).
    $m = Read-WmuxMap; $sid = Get-WmuxSurface $pane
    if (-not $sid -or -not $m.workspace) { return $false }
    [void](Invoke-Wmux @('select-workspace', "$($m.workspace)"))
    (Invoke-Wmux @('focus-surface', $sid)).Ok
}

# ---- the input box and the dialogs of a real Claude Code TUI (step 4; checked against it on 2026-12-17, local profile) ----
# Probed facts the code stands on:
#  - after Esc the interrupted prompt comes BACK into the input box (wrapped over several rows), so a following "/exit" is appended to it and
#    submitted as a message; any text left in the box breaks every slash command the supervisor types (/exit, /clear, /compact).
#  - Ctrl+C on a NON-empty box clears all of it in one key; Ctrl+U clears one visual row per press. Ctrl+C on an empty box showed nothing
#    here, but in Claude Code it may arm "press again to exit", so it is never sent to an empty box.
#  - the box is the lines between the last two horizontal rules; its first row starts with "> " (continuation rows are indented 2).
#  - the trust dialog has no number keys; "No, exit" is pre-selected; Down then Enter picks "Yes, I trust this folder and its repository".
#    Trusting the repository once covers every worktree under it (a second worktree started with no dialog).
function Send-WmuxKey([string]$pane, [string]$key, [switch]$Ctrl) {
    $sid = Get-WmuxSurface $pane; if (-not $sid) { return $false }
    $a = @('send-key', $key); if ($Ctrl) { $a += '--ctrl' }
    (Invoke-Wmux ($a + @('--surface', $sid))).Ok
}
function Send-PaneKey([string]$pane, [string]$key, [switch]$Ctrl) { if (Test-Wmux) { Send-WmuxKey $pane $key -Ctrl:$Ctrl } else { $false } }
function Get-PaneBoxText([string]$screen) {
    # The text in the input box ('' when it is empty); $null when the screen shows no input box (a shell, a dialog, the trust screen).
    $lines = @("$screen" -split "`r?`n"); $rules = @()
    for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match '^─{10,}|─{20,}\s*$') { $rules += $i } }
    if ($rules.Count -lt 2 -or $rules[-1] - $rules[-2] -lt 2) { return $null }
    $box = @($lines[($rules[-2] + 1)..($rules[-1] - 1)])
    # a live box is the last thing on the screen (its footer is 1 or 2 lines): more text after it means the TUI has gone and a shell scrolled on
    $after = if ($rules[-1] + 1 -lt $lines.Count) { @($lines[($rules[-1] + 1)..($lines.Count - 1)] | Where-Object { $_.Trim() }) } else { @() }
    if ($after.Count -gt 3) { return $null }
    if ($box[0] -notmatch '^[>❯]') { return $null }                      # a dialog between two rules (a menu cursor is "❯ 1. ...": numbered)
    if ($box[0] -match '^[>❯]\s*\d+\.\s') { return $null }
    (($box | ForEach-Object { ($_ -replace '^[>❯]\s?', '') -replace '^  ', '' }) -join ' ').Trim()
}
function Clear-PaneBox([string]$pane) {
    # $true when the pane's input box is empty (or there is nothing to clear: no box, a running turn); $false when it could not be emptied or
    # a dialog is up (a command must never be typed into a permission or trust dialog). Ctrl+C twice, then Ctrl+U per row; each key is checked.
    if (-not (Test-Wmux)) { return $true }
    $pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')
    for ($i = 0; $i -lt 3; $i++) {
        $t = Read-Pane $pane 40
        if ($null -eq $t) { return $false }
        $kind = Get-PaneKind $t $pat
        if ($kind -in 'permission', 'trust') { return $false }
        if ($kind -eq 'running') { return $true }
        $box = Get-PaneBoxText $t
        if ($null -eq $box -or $box -eq '') { return $true }
        if ($i -lt 2) { [void](Send-WmuxKey $pane 'c' -Ctrl) } else { for ($k = 0; $k -lt 8; $k++) { [void](Send-WmuxKey $pane 'u' -Ctrl) } }
        Start-Sleep -Milliseconds 400
    }
    $t = Read-Pane $pane 40; $b = if ($null -ne $t) { Get-PaneBoxText $t } else { 'x' }
    ($null -eq $b -or $b -eq '')
}
function Send-PaneCommand([string]$pane, [string]$text) {
    # Types a command ("/exit", "/clear", "/compact") the way Send-Pane does, but first makes sure the input box is empty. $false when it is not.
    if (-not (Clear-PaneBox $pane)) { return $false }
    Send-Pane $pane $text
}
function Resolve-TrustDialog([string]$pane) {
    # Answers "Do you trust this folder" with "Yes": Down until the cursor is on the Yes row, then Enter. Returns what it did ('' = no dialog).
    $pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')
    $t = Read-Pane $pane 40
    if ($null -eq $t -or (Get-PaneKind $t $pat) -ne 'trust') { return '' }
    for ($i = 0; $i -lt 3; $i++) {
        $cursor = @(($t -split "`r?`n") | Where-Object { $_ -match '^\s*[>❯]\s' } | Select-Object -Last 1)
        if ($cursor.Count -and "$($cursor[0])" -match 'Yes') { break }
        [void](Send-WmuxKey $pane 'down'); Start-Sleep -Milliseconds 400
        $t = Read-Pane $pane 40; if ($null -eq $t) { return 'unreadable' }
    }
    if (-not (@(($t -split "`r?`n") | Where-Object { $_ -match '^\s*[>❯]\s.*Yes' }).Count)) { return 'cursor not on Yes: left alone' }
    [void](Send-WmuxKey $pane 'enter')
    'trusted'
}

# ---- asking Julian from the sidebar (step 3b): `report-agent --blocked <reason> --choices <json>` on the MANAGER's surface makes the wmux
# sidebar show "Needs you" and one button per choice; a click types the choice's bytes into the manager's pane (`answer-agent` does the same
# from the CLI). Probed 2026-12-17 on wmux 1.98: a `text` choice is typed and not submitted by wmux; a trailing CR (JSON "\r") submits at a
# pwsh prompt but NOT in Claude Code, which takes the text as a paste: it only lands in the input box (checked against the real TUI). For a
# Claude Code pane use `key` choices ("1", "2", ... for an AskUserQuestion dialog; "y", "enter"), which are single key presses; a second --blocked REPLACES the first (one question at a time); an answer clears
# the choices but the pane stays blocked until `report-agent --unblocked`; `agent-state --surface` reads the choices back. ----
function New-WmuxChoices([string[]]$Options, [string]$Recommend = '', [string]$Event = '', [switch]$Keys) {
    # One choice per option, in the order given (the caller puts the recommendation first). -Keys: choice i sends the key "i", for a question the
    # manager also put to Julian with AskUserQuestion (that dialog takes the number of an option). Else the choice types
    # "[Julian via wmux, re <event>] <option>" and presses Enter, which the manager reads like any message from Julian.
    $i = 0; $out = @()
    foreach ($o in @($Options | Where-Object { "$_".Trim() })) {
        $i++
        $t = ("$o" -replace '[\x00-\x1f]+', ' ').Trim()
        $label = if ($Recommend -and $t -eq $Recommend) { "$t (Recommended)" } else { $t }
        $c = [ordered]@{ id = "o$i"; label = $label }
        if ($Keys) { $c.key = "$i" } else { $c.text = "[Julian via wmux$(if ($Event) { ", re $Event" })] $t`r" }
        $out += , $c
    }
    $out
}
function Get-WmuxAgentState([string]$pane) {
    $sid = Get-WmuxSurface $pane; if (-not $sid) { return $null }
    $r = Invoke-Wmux @('agent-state', '--surface', $sid)
    if ($r.Ok -and $r.Data -and $r.Data.state) { $r.Data.state } else { $null }
}
function Set-WmuxBlocked($plan, [string]$Text, $Choices, [string]$pane = '') {
    # Marks a pane as waiting for Julian, with answer buttons. The manager's pane by default. $true when wmux accepted it.
    if (-not $pane) { $pane = Get-PaneName $plan 'MGR' }
    $sid = Get-WmuxSurface $pane; if (-not $sid) { return $false }
    $args2 = @('report-agent', '--blocked', $Text)
    if (@($Choices).Count) { $args2 += @('--choices', (ConvertTo-Json -InputObject @($Choices) -Compress -Depth 4)) }
    $args2 += @('--surface', $sid)
    $r = Invoke-Wmux $args2
    $r.Ok -and $r.Data -and $r.Data.state -eq 'blocked'
}
function Clear-WmuxBlocked($plan, [string]$pane = '') {
    if (-not $pane) { $pane = Get-PaneName $plan 'MGR' }
    $sid = Get-WmuxSurface $pane; if (-not $sid) { return $false }
    (Invoke-Wmux @('report-agent', '--unblocked', '--surface', $sid)).Ok
}
# The wmux manager's first prompt: the same job as the Astera one in launch.ps1 (the ordo MCP tools do not exist here), plus ctl.ps1's lane commands.
function Get-WmuxManagerPrompt($plan, [string]$dir) {
    $pf = $plan.PlanFile
    "Read $(Join-Path $dir 'manager.md') and do exactly what it says (the scripts it names as tools/lanes/... are the ones in $dir). Plan file: $pf" +
    " Transport: wmux, not ordo and not Astera. Lane sessions are tabs of one wmux workspace; the ordo MCP tools (read_pane, send_message, broadcast, interrupt, list_agents) do not exist here: use ``pwsh -NoProfile -File $dir\pane.ps1 -Plan $pf -Pane <lane letter or pane name> -Read [-Lines n] | -Send `"text`" | -Interrupt | -List`` instead (-Send to every lane: -Pane all). A lane's status is read from $($plan.Data)\status by ctl.ps1 -Status / answer.ps1 -Left. The supervisor runs as a hidden process, not in a pane." +
    " Change the lanes while the plan runs only with ctl.ps1 (-Do add-lane | retire-lane | set-model | move | pause | resume | mode; see its header): never edit plan.psd1, state.json or panes.json, and never find a pane by its tab title or call wmux send / split without --surface." +
    " When you ask Julian with AskUserQuestion, also show the same options as sidebar buttons first: ``pwsh -NoProfile -File $dir\blocked.ps1 -Plan $pf -Text `"<the question>`" -Options `"A|B|C`" [-Recommend A] [-Event <event id>] -Keys`` (the options in the order of the AskUserQuestion, so button i sends the key i), and ``blocked.ps1 -Plan $pf -Clear`` once you have his answer. One question at a time: a second blocked.ps1 replaces the first."
}

# ---- tab names: "[Y5] Manager", "[Y5] Watch", "[Y5-L] Sonnet · high · adv Opus", "[Y5-W] Qwen 3.6". The name is a label for Julian only. ----
function Get-LaneProfiles { $f = if ($env:LANES_PROFILES) { $env:LANES_PROFILES } else { Join-Path $PSScriptRoot 'profiles.json' }; if (Test-Path $f) { try { Get-Content $f -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable } catch { $null } } else { $null } }
function Get-WmuxTitle($plan, [string]$pane, [string]$model = '', [string]$effort = '', [string]$advisor = '', [string]$profile = '') {
    $pre = $plan.Name.ToUpper()
    $key = if ($pane.StartsWith("$($plan.Name)-")) { $pane.Substring($plan.Name.Length + 1) } else { $pane }
    if ($key -eq 'manager') { return "[$pre] Manager" }
    if ($key -eq 'watch') { return "[$pre] Watch" }
    $head = "[$pre-$($key.ToUpper())]"
    $pr = Get-LaneProfiles; $d = $null
    if ($profile -and $pr -and $pr.profiles.ContainsKey($profile)) { $d = $pr.profiles[$profile] }
    if ($d -and $d.kind -eq 'local') { return "$head $($d.label)" }                  # a Qwen lane has no effort and no advisor
    $ti = (Get-Culture).TextInfo; $parts = @()
    if ($model) { $parts += $ti.ToTitleCase($model.ToLower()) }
    if ($effort) { $parts += $effort.ToLower() }
    if ($advisor) { $parts += "adv $($ti.ToTitleCase($advisor.ToLower()))" }
    if ($d -and $profile -ne $pr.source -and $d.label) { $parts += "$($d.label)" }
    if (-not $parts.Count) { return $head }
    "$head $($parts -join " $([char]0xB7) ")"
}
function Set-WmuxTitle([string]$pane, [string]$title) {
    $sid = Get-WmuxSurface $pane; if (-not $sid) { return $false }
    $ok = (Invoke-Wmux @('rename-surface', $sid, $title)).Ok
    if ($ok) { Edit-WmuxMap { param($m) if ($m.panes.ContainsKey($pane)) { $m.panes[$pane].title = $title } } }
    $ok
}
function Set-LaneProfileEnv([string]$name) {
    # The account a lane's claude runs on: CLAUDE_CONFIG_DIR of the profile in profiles.json (the local Qwen profile's other settings are
    # in its own settings.json, written by sync-profiles.ps1). '' leaves the environment alone (the account the shell already has).
    if (-not $name) { return $null }
    $pr = Get-LaneProfiles
    if (-not $pr -or -not $pr.profiles.ContainsKey($name)) { throw "unknown profile '$name' (profiles.json)" }
    $env:CLAUDE_CONFIG_DIR = ("$($pr.profiles[$name].dir)" -replace '^~', ($HOME -replace '\\', '/')) -replace '/', '\'
    $pr.profiles[$name]
}

# ---- the layout: one wmux workspace per plan. The manager is the anchor (left, plan.Wmux.CoordinatorRatio 0.35); `layout agents` makes the
# lane slots to its right; Watch is a tab in the manager's pane (plan.Wmux.Watch = 'tab', the default) or a full-width bottom row ('row':
# the CLI cannot split one named pane, so the row is the nearest to the plan's picture and it takes half the height). ----
function Initialize-WmuxWorkspace($plan) {
    # Idempotent: a live workspace in panes.json is returned as it is. A new workspace does not take focus from the one Julian is in.
    $m = Read-WmuxMap
    $w = Invoke-Wmux @('list-workspaces')
    if (-not $w.Ok -or $null -eq $w.Data) { throw "wmux does not answer: $($w.Text)" }
    if ($m.workspace -and @($w.Data.workspaces | Where-Object { $_.id -eq $m.workspace }).Count) { return $m }
    $cfg = if ($plan.Wmux) { $plan.Wmux } else { @{} }
    $row = ("$($cfg.Watch)" -eq 'row')
    $n = if ($cfg.Slots) { [int]$cfg.Slots } elseif ($plan.MaxLanes) { [int]$plan.MaxLanes } else { @($plan.LaneOrder).Count }
    $n = [Math]::Max(1, [Math]::Min(10, $n))
    $ratio = if ($cfg.CoordinatorRatio) { "$($cfg.CoordinatorRatio)" } else { '0.35' }
    $title = if ($cfg.Workspace) { "$($cfg.Workspace)" } else { "[$($plan.Name.ToUpper())] Lanes" }
    $r = Invoke-Wmux @('new-workspace', '--title', $title, '--panes', $(if ($row) { '2' } else { '1' }), '--layout', 'rows', '--cwd', $plan.Repo)
    if (-not $r.Ok -or -not $r.Data.workspaceId) { throw "wmux new-workspace failed: $($r.Text)" }
    $ws = "$($r.Data.workspaceId)"
    try {
        $ls = @((Invoke-Wmux @('list-surfaces', '--workspace', $ws)).Data.surfaces)
        if (-not $ls.Count) { throw 'the new workspace has no surface' }
        $mgr = $ls[0]
        $lay = Invoke-Wmux @('layout', 'agents', '--count', "$n", '--coordinator-ratio', $ratio, '--anchor-surface', "$($mgr.id)", '--workspace', $ws)
        if (-not $lay.Ok -or -not $lay.Data.newPanes) { throw "wmux layout agents failed: $($lay.Text)" }
        $watch = $null
        if ($row -and $ls.Count -ge 2) { $watch = @{ surface = "$($ls[1].id)"; pane = "$($ls[1].paneId)" } }
        elseif (-not $row) {
            $t = Invoke-Wmux @('new-surface', '--type', 'terminal', '--pane', "$($mgr.paneId)", '--background')
            if ($t.Ok -and $t.Data -and $t.Data.surfaceId) { $watch = @{ surface = "$($t.Data.surfaceId)"; pane = "$($mgr.paneId)" } }
        }
        $now = (Get-Date).ToString('o')
        $mn = Get-PaneName $plan 'MGR'; $wn = Get-PaneName $plan 'WATCH'
        Edit-WmuxMap {
            param($mm)
            $mm.workspace = $ws
            $mm.panes = @{}
            $mm.panes[$mn] = @{ surface = "$($mgr.id)"; pane = "$($mgr.paneId)"; title = ''; profile = ''; opened = $now }
            if ($watch) { $mm.panes[$wn] = @{ surface = $watch.surface; pane = $watch.pane; title = ''; profile = ''; opened = $now } }
            $mm.slots = @($lay.Data.newPanes | ForEach-Object { @{ pane = "$($_.paneId)"; surface = "$($_.surfaceId)"; name = '' } })
        }
        [void](Set-WmuxTitle $mn (Get-WmuxTitle $plan $mn))
        if ($watch) { [void](Set-WmuxTitle $wn (Get-WmuxTitle $plan $wn)) }
        if ($mgr -and $watch -and -not $row) { [void](Invoke-Wmux @('focus-surface', "$($mgr.id)")) }          # the new tab came to the front: the manager is what is shown
    } catch {
        [void](Invoke-Wmux @('close-workspace', $ws))                  # no half-built workspace is left for the next call to trust
        $m0 = Read-WmuxMap; if ($m0.workspace -eq $ws) { Edit-WmuxMap { param($mm) $mm.workspace = ''; $mm.panes = @{}; $mm.slots = @() } }
        throw
    }
    $script:WmuxSurf = @{ At = [datetime]::MinValue; Ids = $null; Ws = '' }
    Read-WmuxMap
}
function Open-WmuxPane($plan, [string]$pane) {
    # The surface of $pane: the one panes.json names when it still exists, else the first free slot of the layout (a lane that is added later
    # than the slots allow gets a tab in the last slot's pane instead). Returns the surfaceId and never opens a second surface for a live pane.
    [void](Initialize-WmuxWorkspace $plan)
    $ids = Get-WmuxSurfaceIds -Fresh
    if ($null -eq $ids) { throw 'wmux does not answer' }
    $m = Read-WmuxMap
    if ($m.panes.ContainsKey($pane) -and $ids.ContainsKey("$($m.panes[$pane].surface)")) { return "$($m.panes[$pane].surface)" }
    $got = @{ sid = ''; pid = '' }
    Edit-WmuxMap {
        param($mm)
        $live = @($mm.slots | Where-Object { $ids.ContainsKey("$($_.surface)") })
        $mm.slots = $live                                                          # a slot whose pane Julian closed is forgotten
        $free = @($live | Where-Object { -not $_.name -or $_.name -eq $pane })
        if ($free.Count) { $free[0].name = $pane; $got.sid = "$($free[0].surface)"; $got.pid = "$($free[0].pane)" }
    }
    if (-not $got.sid) {
        $anchor = @(Read-WmuxMap | ForEach-Object { $_.slots }) | Select-Object -Last 1
        $paneId = if ($anchor) { "$($anchor.pane)" } else { '' }
        if (-not $paneId) { throw "no free slot and no pane to add a tab to for $pane" }
        $t = Invoke-Wmux @('new-surface', '--type', 'terminal', '--pane', $paneId, '--background')
        if (-not $t.Ok -or -not $t.Data -or -not $t.Data.surfaceId) { throw "wmux new-surface failed for ${pane}: $($t.Text)" }
        $got.sid = "$($t.Data.surfaceId)"; $got.pid = $paneId
        Edit-WmuxMap { param($mm) $mm.slots = @($mm.slots) + @(@{ pane = $paneId; surface = $got.sid; name = $pane }) }
    }
    Edit-WmuxMap { param($mm) $mm.panes[$pane] = @{ surface = $got.sid; pane = $got.pid; title = ''; profile = ''; opened = (Get-Date).ToString('o') } }
    $script:WmuxSurf = @{ At = [datetime]::MinValue; Ids = $null; Ws = '' }
    [void](Set-WmuxTitle $pane (Get-WmuxTitle $plan $pane))
    $got.sid
}
function Remove-WmuxPane([string]$pane) {
    # A retired lane: its slot is free again; the surface stays (its shell is still there) for the next lane to take.
    Edit-WmuxMap { param($mm) $mm.panes.Remove($pane); foreach ($s in $mm.slots) { if ($s.name -eq $pane) { $s.name = '' } } }
}

# ---- named locks (a mutex the process holds for its life; abandoned = the holder died = free). Returns the mutex, or $null when another
# process holds it. The CALLER keeps the returned object (a module variable would be dropped by a second Import-Module -Force). ----
function Enter-LaneLock([string]$Name) {
    $m = [System.Threading.Mutex]::new($false, "Local\$Name")
    $own = try { $m.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $true }
    if ($own) { $m } else { $m.Dispose(); $null }
}
function Get-ManagerLockName($plan) { "disk-atlas-lanes-$($plan.Name)-manager" }
function Get-SupervisorLockName($plan) { "disk-atlas-super-$($plan.Name)" }       # the name supervise.ps1 has always used

# Which lane, pane and unit the calling session is. Ordo sessions have DISK_ATLAS_LANE/UNIT in their environment; an Astera
# session has none (and its shell does not keep variables between commands), so it is read from the folder it works in:
# <repo>\.worktrees\<plan>-<lane> is that lane, the repo itself is the final unit's session (the final pane).
function Get-ActivePlanPath {
    $f = Join-Path $env:LOCALAPPDATA 'disk-atlas-lanes\active-plan.txt'
    if (Test-Path $f) { $t = (Get-Content $f -Raw).Trim(); if ($t -and (Test-Path $t)) { return $t } }
    $null
}
function Set-ActivePlanPath([string]$planFile) {
    $d = Join-Path $env:LOCALAPPDATA 'disk-atlas-lanes'; New-Item -ItemType Directory -Force $d | Out-Null
    Set-Content -Path (Join-Path $d 'active-plan.txt') -Value $planFile -Encoding utf8
}
function Get-LaneContext($plan, [string]$Cwd = '') {
    $lane = $env:DISK_ATLAS_LANE; $unit = $env:DISK_ATLAS_UNIT
    if ($env:DISK_ATLAS_PANE) { $pane = $env:DISK_ATLAS_PANE }
    elseif ($lane) { $pane = if ($lane -eq 'Z' -and $plan.Final) { Get-PaneName $plan $plan.Final.Pane } else { Get-PaneName $plan $lane } }
    else {
        if (-not $Cwd) { $Cwd = (Get-Location).Path }
        $cwdN = [IO.Path]::GetFullPath($Cwd).TrimEnd('\') + '\'
        foreach ($l in $plan.LaneOrder) {
            $wt = [IO.Path]::GetFullPath((Join-Path $plan.Repo ".worktrees\$($plan.Name)-$($l.ToLower())")).TrimEnd('\') + '\'
            if ($cwdN.StartsWith($wt, [StringComparison]::OrdinalIgnoreCase)) { $lane = $l; $pane = Get-PaneName $plan $l; break }
        }
        if (-not $pane) {
            # A crate worktree: ...\atlas-<crate>-<plan><lane> (atlas-ntfs-y5n = lane N of plan y5), the folder or one above the cwd.
            $dir = [IO.Path]::GetFullPath($Cwd).TrimEnd('\')
            while ($dir -and -not $pane) {
                $leaf = Split-Path $dir -Leaf
                if ($leaf -match "^atlas-.+-$([regex]::Escape($plan.Name))(?<l>[a-z0-9]+)$") {
                    $cand = $Matches['l'].ToUpper()
                    if (@($plan.LaneOrder) -contains $cand) { $lane = $cand; $pane = Get-PaneName $plan $cand }
                }
                $parent = Split-Path $dir -Parent
                if (-not $parent -or $parent -eq $dir) { break }
                $dir = $parent
            }
        }
        if (-not $pane -and $plan.Final) {
            $repoN = [IO.Path]::GetFullPath($plan.Repo).TrimEnd('\') + '\'
            if ($cwdN.StartsWith($repoN, [StringComparison]::OrdinalIgnoreCase)) { $lane = 'Z'; $pane = Get-PaneName $plan $plan.Final.Pane }
        }
    }
    if (-not $unit -and $pane -and (Test-Path $plan.State)) {
        $sv = try { Get-Content $plan.State -Raw | ConvertFrom-Json -AsHashtable } catch { $null }
        if ($sv -and $sv.panes -and $sv.panes.ContainsKey($pane)) { $unit = "$($sv.panes[$pane].unit)" }
    }
    [pscustomobject]@{ Lane = $lane; Pane = $pane; Unit = $unit }
}

# ---- Astera: the CLI, the session map, and the five operations. ----
function Get-AsteraCli {
    if ($env:ASTERA_CLI) { return $env:ASTERA_CLI }
    Join-Path $env:APPDATA 'Astera\orch\astera.cmd'
}
function Invoke-Astera([string[]]$AsteraArgs, [string]$InText = $null) {
    # One CLI call. Text for --text/--prompt goes through stdin (`-`): no cmd.exe quoting of & | % ^ or newlines.
    # Returns Ok, Data (the parsed "data"), Text (the raw output).
    $old = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [Text.Encoding]::UTF8
        $cli = Get-AsteraCli
        $raw = if ($null -ne $InText) { ($InText | & $cli @AsteraArgs 2>&1 | Out-String) } else { (& $cli @AsteraArgs 2>&1 | Out-String) }
    } catch { return [pscustomobject]@{ Ok = $false; Data = $null; Text = "$($_.Exception.Message)" } }
    finally { [Console]::OutputEncoding = $old }
    $raw = $raw -replace $script:Ansi, ''
    $a = $raw.IndexOf('{'); $b = $raw.LastIndexOf('}')
    if ($a -lt 0 -or $b -le $a) { return [pscustomobject]@{ Ok = $false; Data = $null; Text = $raw } }
    $j = try { $raw.Substring($a, $b - $a + 1) | ConvertFrom-Json -AsHashtable } catch { $null }
    if (-not $j) { return [pscustomobject]@{ Ok = $false; Data = $null; Text = $raw } }
    [pscustomobject]@{ Ok = ($j.ok -eq $true); Data = $j.data; Text = $raw }
}
$script:AsteraList = @{ At = [datetime]::MinValue; Items = $null }
function Get-AsteraSessions([switch]$Fresh) {
    # `sessions list`, kept 3 s (a supervisor poll reads statuses, foregrounds and panes: one call, not ten). $null when Astera does not answer.
    if (-not $Fresh -and $script:AsteraList.Items -and ((Get-Date) - $script:AsteraList.At).TotalSeconds -lt 3) { return $script:AsteraList.Items }
    $r = Invoke-Astera @('sessions', 'list')
    if (-not $r.Ok -or $null -eq $r.Data -or $null -eq $r.Data.sessions) {
        $script:AsteraList = @{ At = [datetime]::MinValue; Items = $null }
        $script:AsteraLastErr = "sessions list: ok=$($r.Ok) data=$($null -ne $r.Data) len=$("$($r.Text)".Length) text=$((("$($r.Text)" -replace '\s+', ' ').Trim()).Substring(0, [Math]::Min(160, ("$($r.Text)" -replace '\s+', ' ').Trim().Length)))"
        return $null
    }
    $script:AsteraLastErr = ''
    $script:AsteraList = @{ At = Get-Date; Items = @($r.Data.sessions) }
    $script:AsteraList.Items
}
function Get-AsteraLastError { "$script:AsteraLastErr" }       # why the last `sessions list` failed (the supervisor logs it when it goes blind)
function Read-AsteraMap { $f = Join-Path $script:TPlan.Data 'sessions.json'; if (Test-Path $f) { try { $m = Get-Content $f -Raw | ConvertFrom-Json -AsHashtable; if ($m) { return $m } } catch { } }; @{} }
function Save-AsteraMap($map) {
    $f = Join-Path $script:TPlan.Data 'sessions.json'; $tmp = "$f.tmp"
    $map | ConvertTo-Json | Set-Content -Path $tmp -Encoding utf8; Move-Item -Force $tmp $f
}
function Set-AsteraSessionId([string]$pane, [string]$id) {
    $m = Read-AsteraMap; $m[$pane] = $id; Save-AsteraMap $m
    $script:AsteraList.At = [datetime]::MinValue                    # the next list call asks again
}
function Find-AsteraSession([string]$pane, $list = $null) {
    # The session of a pane: its id from sessions.json; when that id is not in the list any more, the session with the pane's
    # title (a live one first, else the last listed), and the map is corrected. $null when there is none.
    if ($null -eq $list) { $list = Get-AsteraSessions }
    if ($null -eq $list) { return $null }
    $m = Read-AsteraMap
    $mapped = $null
    if ($m.ContainsKey($pane)) { $mapped = @($list | Where-Object { $_.id -eq $m[$pane] }) | Select-Object -First 1; if ($mapped -and $mapped.alive) { return $mapped } }
    # The mapped session is gone or ended. A roll to the other account (Astera "rolled A -> B") ends A and starts B under the same title, so a
    # live session with the pane's title wins over the dead mapped one: without this the supervisor saw the pane as dead while B ran, and
    # started a second session beside it (2026-12-15).
    $disp = Get-SessionTitle $script:TPlan $pane
    $c = @($list | Where-Object { $_.title -eq $pane -or $_.title -eq $disp })
    $s = @($c | Where-Object { $_.alive }) | Select-Object -Last 1
    if (-not $s) { if ($mapped) { return $mapped }; $s = $c | Select-Object -Last 1 }
    if (-not $s) { return $null }
    Set-AsteraSessionId $pane $s.id
    $s
}
function Get-AsteraForegrounds {
    # pane -> 'node' (the session is alive) | 'shell' (it ended). Panes: those in sessions.json plus any session titled <plan>-*.
    $list = Get-AsteraSessions
    if ($null -eq $list) { return $null }
    $names = @{}; foreach ($k in (Read-AsteraMap).Keys) { $names[$k] = $true }
    foreach ($s in $list) { $pn = Get-PaneOfTitle $script:TPlan "$($s.title)"; if ($pn) { $names[$pn] = $true } }
    $res = @{}
    foreach ($n in $names.Keys) { $s = Find-AsteraSession $n $list; if ($s) { $res[$n] = $(if ($s.alive) { 'node' } else { 'shell' }) } }
    $res
}
function Read-AsteraPane([string]$pane, [int]$lines = 40) {
    $s = Find-AsteraSession $pane
    if (-not $s) { return $null }
    $r = Invoke-Astera @('sessions', 'read', '--id', "$($s.id)", '--lines', "$lines")
    if (-not $r.Ok -or $null -eq $r.Data) { return $null }
    $rows = @(@($r.Data.scrollback) + @($r.Data.screen) | Where-Object { $null -ne $_ } | ForEach-Object { "$_" })
    # the scrollback is above the screen, oldest first; the tail is what a pane's bottom means
    ((@($rows | Select-Object -Last $lines) -join "`n") -replace $script:Ansi, '').TrimEnd()
}
function Send-AsteraPane([string]$pane, [string]$text, [switch]$NoEnter) {
    $s = Find-AsteraSession $pane
    if (-not $s -or -not $s.alive) { return $false }
    $a = @('sessions', 'send', '--id', "$($s.id)", '--text', '-'); if ($NoEnter) { $a += '--no-enter' }
    $ok = (Invoke-Astera $a $text).Ok
    $script:AsteraList.At = [datetime]::MinValue                    # what a send changes (an /exit) shows in the next list
    if ($ok -and $text -match '^\s*/(exit|clear|quit)\s*$') { Resolve-ExitDialog $pane }
    $ok
}
function Resolve-ExitDialog([string]$pane) {
    # /exit and /clear in a session that has a background task (the manager's Monitor, a lane's shell task) open Claude Code's
    # "Background work is running ... 1. Exit and stop tasks / 2. Move to background / 3. Stay" menu, and nobody is there to answer it:
    # the session sat stuck (2026-12-15). Look for it for a few seconds and take option 1 (stop the tasks): that is what an /exit or a
    # /clear of a lane means. Three looks without the menu and it did not come; a session that ended needs nothing.
    for ($i = 0; $i -lt 6; $i++) {
        Start-Sleep -Milliseconds 1500
        $s = Find-AsteraSession $pane (Get-AsteraSessions -Fresh)
        if (-not $s -or -not $s.alive) { return }
        $t = "$(Read-AsteraPane $pane 30)"
        if ($t -match 'Background work is running|will stop when you exit|Exit and stop tasks') {
            [void](Invoke-Astera @('sessions', 'send', '--id', "$($s.id)", '--text', '-') '1')
            return
        }
        if ($i -ge 2) { return }
    }
}
function Read-AsteraId([string]$id, [int]$lines = 30) {
    $r = Invoke-Astera @('sessions', 'read', '--id', $id, '--lines', "$lines")
    if (-not $r.Ok -or $null -eq $r.Data) { return $null }
    $rows = @(@($r.Data.scrollback) + @($r.Data.screen) | Where-Object { $null -ne $_ } | ForEach-Object { "$_" })
    ((@($rows | Select-Object -Last $lines) -join "`n") -replace $script:Ansi, '').TrimEnd()
}
function Get-AccountDialog([string]$text) {
    # Claude Code's dialog on a session that was rolled to the other account: "This session belongs to another account / Started as X /
    # Logged in as Y" and three choices, "Exit Claude Code" (pre-selected), "Change login", "Copy to <mail> and continue". $null when it is not
    # on screen, else @{ Selected = the highlighted choice }. Only the text from "Started as" on is read (the input box's own '>' is above it).
    $m = [regex]::Match("$text", '(?is)(belongs to another account|Started as\s+another account)')
    if (-not $m.Success) { return $null }
    $sel = ''
    foreach ($l in ("$text".Substring($m.Index) -split "`r?`n")) { if ($l -match '^\s*[>❯›]\s+(\S.*?)\s*$') { $sel = $Matches[1] } }
    @{ Selected = $sel }
}
function Invoke-AccountDialogRescue([string]$id) {
    # Closes the dialog above by EXITING Claude Code, never by "Copy to <mail> and continue" (Julian, 2026-12-16: a copy carries the whole
    # context over, which costs tokens; the unit restarts in a clear session on the account with room instead, with the resume prompt, and the
    # supervisor does that within seconds of the session ending). The session also must not sit at "Exit Claude Code ... enter to confirm" for a
    # person to fix: Enter is sent when the highlighted line is "Exit Claude Code", Esc ("esc to exit" in the footer) when anything else is; Enter
    # is NEVER sent on "Change login" (a browser login) or on the Copy choice. Retried until the session has ended.
    # Keys (tested 2026-12-15 on a live session): a CR through stdin with --no-enter is Enter; ESC as the --text argument is Esc.
    # Returns 'none' (no dialog on screen), 'exited' (the session ended) or 'failed' (still there after 7 tries; the supervisor tries again).
    $esc = [string][char]27
    for ($k = 0; $k -lt 7; $k++) {
        $d = Get-AccountDialog (Read-AsteraId $id 30)
        if (-not $d) { return $(if ($k) { 'exited' } else { 'none' }) }
        if ($d.Selected -match '(?i)^Exit Claude Code' -and $k -lt 4) { [void](Invoke-Astera @('sessions', 'send', '--id', $id, '--text', '-', '--no-enter') "`r") }
        else { [void](Invoke-Astera @('sessions', 'send', '--id', $id, '--text', $esc, '--no-enter')) }
        Start-Sleep -Milliseconds 1500
        $s = @(Get-AsteraSessions -Fresh | Where-Object { $_.id -eq $id }) | Select-Object -First 1
        if (-not $s -or -not $s.alive) { return 'exited' }
    }
    'failed'
}
function Start-RescueProcess($plan) {
    # roll-rescue.ps1: a hidden pwsh that answers the account dialog within a second or two of a roll (the supervisor polls too slowly for that).
    $g = Join-Path $PSScriptRoot 'roll-rescue.ps1'
    Start-Process pwsh -WindowStyle Hidden -WorkingDirectory $plan.Repo -PassThru -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $g, '-Plan', $plan.PlanFile)
}
function Get-AsteraProfile($plan) {
    # tools\astera\pick-profile.ps1 prints main-first or secondary-first: run at every session start (a session's account chain is fixed then).
    if ($env:ASTERA_PROFILE) { return $env:ASTERA_PROFILE }
    $script = if ($plan.Astera -and $plan.Astera.ProfileScript) { $plan.Astera.ProfileScript } else { Join-Path $plan.Repo 'tools\astera\pick-profile.ps1' }
    $out = @(& pwsh -NoLogo -NoProfile -File $script 2>&1 | ForEach-Object { "$_".Trim() } | Where-Object { $_ })
    $name = if ($out.Count) { $out[-1] } else { '' }
    if ($LASTEXITCODE -ne 0 -or $name -notmatch '^[\w.-]+$') { throw "pick-profile.ps1 gave no profile ($($out -join ' | '))" }
    $name
}
$script:fullUntilCache = @{ at = [datetime]::MinValue; until = $null }
function Get-AccountsFullUntil($plan) {
    # $null when some account can still run a session; else the [datetime] (local) the first account frees up. The supervisor holds every launch
    # until then: a session started while all accounts are at their limit dies at once and Astera has nowhere to roll it (2026-12-15).
    # Asked at most once a minute (it starts a pwsh). Any failure answers $null: never hold launches because the check itself broke.
    # A test can pretend every account is full: ctl.ps1 -Do simulate-full -Minutes N writes <Data>\simulate-full-until.txt (a local time);
    # it ends by itself and is deleted once that time has passed. Nothing writes it unless a person or the manager asks.
    $sim = Join-Path $plan.Data 'simulate-full-until.txt'
    if (Test-Path $sim) {
        $t = [datetime]::MinValue
        if ([datetime]::TryParse((Get-Content $sim -Raw).Trim(), [ref]$t) -and $t -gt (Get-Date)) { return $t }
        Remove-Item $sim -ErrorAction SilentlyContinue
    }
    if (Test-Wmux) { return (Get-WmuxAccountsFullUntil $plan) }       # wmux: the usage files, not Astera's pick-profile.ps1 (which fails open here)
    if (((Get-Date) - $script:fullUntilCache.at).TotalSeconds -lt 60) { return $script:fullUntilCache.until }
    $until = $null
    try {
        if (-not $env:ASTERA_PROFILE) {
            $script = if ($plan.Astera -and $plan.Astera.ProfileScript) { $plan.Astera.ProfileScript } else { Join-Path $plan.Repo 'tools\astera\pick-profile.ps1' }
            $out = @(& pwsh -NoLogo -NoProfile -File $script -FullUntil 2>$null | ForEach-Object { "$_".Trim() } | Where-Object { $_ })
            if ($LASTEXITCODE -eq 0 -and $out.Count) { $t = [DateTimeOffset]::MinValue; if ([DateTimeOffset]::TryParse($out[-1], [ref]$t) -and $t -gt [DateTimeOffset]::Now) { $until = $t.LocalDateTime } }
        }
    } catch { $until = $null }
    $script:fullUntilCache = @{ at = (Get-Date); until = $until }
    $until
}
# ---- accounts and usage on wmux (step 4) ----
# The statusline wrapper (~/.claude/scripts/lane-usage.mjs, shared by every profile) writes <usage dir>\<config folder name>.json:
#   { profile, at (epoch s), session, model, rate_limits: { five_hour: { used_percentage, resets_at (epoch s) }, seven_day: { ... } } | null }
# rate_limits is null for the local profile and before a session's first reply. A file is only as fresh as the last reply of a session on that
# account, so a window whose resets_at has passed counts as reset (0 %), never as full. An account is FULL when either window is at or above
# plan.Accounts.SwitchAtPercent (95) until that window's resets_at, or while <Data>\limits.json (a lane showed the limit banner) says so, or
# while the simulate-full test hook (ctl.ps1 -Do simulate-full) runs. No data = not full (never hold work because a file is missing).
# Tests point LANES_USAGE_DIR and LANES_PROFILES at scratch copies.
function Get-UsageDir { if ($env:LANES_USAGE_DIR) { $env:LANES_USAGE_DIR } else { Join-Path $env:LOCALAPPDATA 'claude-lanes\usage' } }
function Get-ProfileNames([string]$kind = '') {
    # The profiles of profiles.json of a kind ('claude' | 'local'), the source profile (main) first.
    $pr = Get-LaneProfiles; if (-not $pr) { return @() }
    $all = @($pr.profiles.Keys | Where-Object { -not $kind -or $pr.profiles[$_].kind -eq $kind } | Sort-Object)
    @(@($all | Where-Object { $_ -eq $pr.source }) + @($all | Where-Object { $_ -ne $pr.source }))
}
function Get-LocalProfileName { @(Get-ProfileNames 'local')[0] }
function ConvertFrom-UsageEpoch($e) { if ($null -eq $e -or "$e" -eq '') { return $null }; [DateTimeOffset]::FromUnixTimeSeconds([long]$e).LocalDateTime }
function Get-ProfileUsage([string]$name) {
    $pr = Get-LaneProfiles; if (-not $pr -or -not $pr.profiles.ContainsKey($name)) { return $null }
    $leaf = Split-Path (("$($pr.profiles[$name].dir)") -replace '[\\/]+$', '') -Leaf
    $f = Join-Path (Get-UsageDir) "$leaf.json"
    if (-not (Test-Path $f)) { return $null }
    try { $j = Get-Content $f -Raw -Encoding utf8 | ConvertFrom-Json } catch { return $null }
    if (-not $j -or -not $j.rate_limits) { return $null }
    [pscustomobject]@{ Name = $name; At = (ConvertFrom-UsageEpoch $j.at); FiveHour = $j.rate_limits.five_hour; SevenDay = $j.rate_limits.seven_day }
}
function Get-LimitsFile($plan) { Join-Path $plan.Data 'limits.json' }
function Set-ProfileLimit($plan, [string]$name, [datetime]$until) {
    # A lane showed the limit banner on this profile: it is full until then, whatever the usage file says (it may be stale).
    $f = Get-LimitsFile $plan; $h = @{}
    if (Test-Path $f) { try { $h = Get-Content $f -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable } catch { $h = @{} }; if (-not $h) { $h = @{} } }
    $h[$name] = $until.ToString('o'); $tmp = "$f.tmp"; $h | ConvertTo-Json | Set-Content -Path $tmp -Encoding utf8; Move-Item -Force $tmp $f
}
function Get-ProfileState($plan, [string]$name) {
    # @{ Name; Full; Until; Pct5; Pct7; Known; Why }. Local profiles are never full (they have no account; the server's health is Test-LlamaHealthy).
    $thr = if ($plan.Accounts -and $plan.Accounts.SwitchAtPercent) { [double]$plan.Accounts.SwitchAtPercent } else { 95 }
    $st = @{ Name = $name; Full = $false; Until = $null; Pct5 = $null; Pct7 = $null; Known = $false; Why = '' }
    $pr = Get-LaneProfiles
    if ($pr -and $pr.profiles.ContainsKey($name) -and $pr.profiles[$name].kind -ne 'claude') { return $st }
    $now = Get-Date
    $mark = { param($until, $why) $st.Full = $true; if (-not $st.Until -or $until -gt $st.Until) { $st.Until = $until }; $st.Why = if ($st.Why) { "$($st.Why); $why" } else { $why } }
    $sim = Join-Path $plan.Data 'simulate-full-until.txt'
    if (Test-Path $sim) { $t = [datetime]::MinValue; if ([datetime]::TryParse((Get-Content $sim -Raw).Trim(), [ref]$t) -and $t -gt $now) { & $mark $t 'simulated (ctl simulate-full)' } }
    $u = Get-ProfileUsage $name
    if ($u) {
        foreach ($w in @(@{ n = 'five_hour'; v = $u.FiveHour; k = 'Pct5' }, @{ n = 'seven_day'; v = $u.SevenDay; k = 'Pct7' })) {
            if (-not $w.v -or $null -eq $w.v.used_percentage) { continue }
            $st.Known = $true
            $reset = ConvertFrom-UsageEpoch $w.v.resets_at
            $pct = if ($reset -and $reset -le $now) { 0 } else { [double]$w.v.used_percentage }      # the window has reset since the file was written
            $st[$w.k] = $pct
            if ($pct -ge $thr) { & $mark $(if ($reset) { $reset } else { $now.AddMinutes(30) }) "$($w.n) $([int]$pct)% until $(if ($reset) { $reset.ToString('HH:mm') } else { '?' })" }
        }
    }
    $lf = Get-LimitsFile $plan
    if (Test-Path $lf) {
        try { $h = Get-Content $lf -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable } catch { $h = $null }
        if ($h -and $h.ContainsKey($name)) { $t = [datetime]::MinValue; if ([datetime]::TryParse("$($h[$name])", [ref]$t) -and $t -gt $now) { & $mark $t "the limit banner showed, until $($t.ToString('HH:mm'))" } }
    }
    $st
}
function Get-WmuxAccountsFullUntil($plan) {
    # $null when some Claude account can take work (or none is known); else the time the first one frees up.
    $names = @(Get-ProfileNames 'claude'); if (-not $names.Count) { return $null }
    $until = $null
    foreach ($n in $names) { $s = Get-ProfileState $plan $n; if (-not $s.Full) { return $null }; if (-not $until -or $s.Until -lt $until) { $until = $s.Until } }
    $until
}
function Get-LlamaConfig { $c = @{ Port = 8080; Parallel = 2 }; $f = Join-Path $PSScriptRoot 'llama.json'; if (Test-Path $f) { try { $j = Get-Content $f -Raw | ConvertFrom-Json; foreach ($k in @($c.Keys)) { if ($null -ne $j.$k) { $c[$k] = $j.$k } } } catch { } }; $c }
function Test-LlamaHealthy { if ($env:LANES_LLAMA_OK) { return $true }; $c = Get-LlamaConfig; try { (Invoke-RestMethod "http://127.0.0.1:$($c.Port)/health" -TimeoutSec 2).status -eq 'ok' } catch { $false } }
function Get-UnitTag($plan, [string]$unit) { if ($plan.Tags -and $plan.Tags.ContainsKey($unit)) { "$($plan.Tags[$unit])".ToLower() } else { '' } }

# ---- quiet mode (build step 5; WMUX-PLAN.md section 6 "Modes") ----
# Three effective modes. fast: everything runs. light (a light game runs): the lanes drop to BelowNormal priority and cargo is capped at LightJobs, the
# server stays loaded, tester lanes pause. quiet (a heavy game runs): as light with QuietJobs, and the local server is stopped (its VRAM goes back to the
# game) and the Qwen lanes pause too. The option `mode` is auto | fast | light | quiet: auto follows tools\lanes-next\quiet.json (Julian's lists of game
# processes: no guessing from full-screen windows, 2026-12-17), the others force the mode. Entering a heavier mode is immediate; leaving one waits
# LeaveMinutes without a process of that tier (a launcher restarts its exe). The supervisor writes the mode to <Data>\mode.json for launch.ps1.
function ConvertTo-GameEntry($e) {
    $name = if ($e -is [string]) { "$e" } else { "$($e.Name)" }
    $name = ($name.Trim().ToLowerInvariant() -replace '\.exe$', '') -replace "'", ''
    if (-not $name) { return $null }
    $cl = if ($e -isnot [string] -and $e.CommandLine) { "$($e.CommandLine)".ToLowerInvariant() } else { '' }
    @{ Name = $name; CommandLine = $cl }
}
function Get-QuietConfig {
    # quiet.json next to this module (LANES_QUIET_CONFIG: a scratch file for tests). Entries: "Name" (with or without .exe, any case) or
    # { "Name": "javaw", "CommandLine": "minecraft" } (the process name AND the text in its command line, for a generic host such as javaw).
    $c = @{ Quiet = @(); Light = @(); LeaveMinutes = 5; QuietJobs = 6; LightJobs = 12 }
    $f = if ($env:LANES_QUIET_CONFIG) { $env:LANES_QUIET_CONFIG } else { Join-Path $PSScriptRoot 'quiet.json' }
    if (Test-Path $f) {
        try {
            $j = Get-Content $f -Raw -Encoding utf8 | ConvertFrom-Json
            foreach ($k in 'LeaveMinutes', 'QuietJobs', 'LightJobs') { if ($null -ne $j.$k -and [int]$j.$k -gt 0) { $c[$k] = [int]$j.$k } }
            foreach ($k in 'Quiet', 'Light') { $c[$k] = @(@($j.$k) | Where-Object { $_ } | ForEach-Object { ConvertTo-GameEntry $_ } | Where-Object { $_ }) }
        } catch { }
    }
    $c
}
function Get-GameMatches($cfg) {
    # Which listed processes run now: @{ Quiet = @('name'...); Light = @(...) }. One process list; the command line is only read for an entry that has
    # a CommandLine text and whose process exists.
    $r = @{ Quiet = @(); Light = @() }
    if (-not (@($cfg.Quiet).Count + @($cfg.Light).Count)) { return $r }
    $running = @{}
    foreach ($pr in (Get-Process -ErrorAction SilentlyContinue)) { $running[$pr.ProcessName.ToLowerInvariant()] = $true }
    $cmd = @{}
    foreach ($tier in 'Quiet', 'Light') {
        foreach ($e in @($cfg[$tier])) {
            if (-not $running.ContainsKey($e.Name)) { continue }
            if ($e.CommandLine) {
                if (-not $cmd.ContainsKey($e.Name)) { $cmd[$e.Name] = @(Get-CimInstance Win32_Process -Filter "Name='$($e.Name).exe'" -ErrorAction SilentlyContinue | ForEach-Object { "$($_.CommandLine)".ToLowerInvariant() }) }
                if (-not @($cmd[$e.Name] | Where-Object { $_.Contains($e.CommandLine) }).Count) { continue }
            }
            $r[$tier] += "$($e.Name)$(if ($e.CommandLine) { '[' + $e.CommandLine + ']' })"
        }
    }
    $r
}
function Resolve-ModeTarget($games) { if (@($games.Quiet).Count) { 'quiet' } elseif (@($games.Light).Count) { 'light' } else { 'fast' } }
function Update-ModeState($ms, [string]$forced, [string]$target, [datetime]$now, [int]$leaveMin) {
    # $ms = @{ Eff; SeenAt }. Updates Eff (fast | light | quiet) and returns $true when it changed. SeenAt is the last time the target was at least
    # as heavy as Eff; a lighter target takes over only LeaveMinutes after that. A forced mode applies at once, both ways.
    $rank = @{ fast = 0; light = 1; quiet = 2 }; $old = $ms.Eff
    if ($forced -and $forced -ne 'auto') { $new = $forced; $ms.SeenAt = $now }
    elseif ($rank[$target] -ge $rank[$old]) { $new = $target; $ms.SeenAt = $now }
    elseif (($now - $ms.SeenAt).TotalMinutes -ge $leaveMin) { $new = $target }
    else { $new = $old }
    $ms.Eff = $new
    $new -ne $old
}
function Test-QuietHold($plan, [string]$mode, [string]$unit, [string]$profile) {
    # $true when a unit may not run in this mode: a tester unit (it drives the app and its GPU) in light and quiet, and anything on the local
    # profile in quiet (the server is stopped then).
    if ($mode -ne 'light' -and $mode -ne 'quiet') { return $false }
    if ($unit -and (Get-UnitTag $plan $unit) -eq 'tester') { return $true }
    if ($mode -eq 'quiet' -and (Test-LocalProfile $profile)) { return $true }
    $false
}
function Test-LocalProfile([string]$profile) {
    if (-not $profile) { return $false }
    $pr = Get-LaneProfiles
    [bool]($pr -and $pr.profiles.ContainsKey($profile) -and $pr.profiles[$profile].kind -eq 'local')
}
function Get-ModeFile($plan) { Join-Path $plan.Data 'mode.json' }
function Read-ModeFile($plan) {
    $f = Get-ModeFile $plan
    if (Test-Path $f) { try { return (Get-Content $f -Raw -Encoding utf8 | ConvertFrom-Json) } catch { } }
    $null
}
function Write-ModeFile($plan, [string]$mode, [datetime]$seenAt, [string[]]$games, $cfg) {
    $jobs = switch ($mode) { 'quiet' { [int]$cfg.QuietJobs } 'light' { [int]$cfg.LightJobs } default { 0 } }
    $f = Get-ModeFile $plan; $tmp = "$f.tmp"
    [ordered]@{ mode = $mode; jobs = $jobs; since = (Get-Date).ToString('o'); seenAt = $seenAt.ToString('o'); games = @($games) } | ConvertTo-Json | Set-Content -Path $tmp -Encoding utf8
    Move-Item -Force $tmp $f
}
function Set-LaunchMode($plan) {
    # launch.ps1, at the start: in light and quiet this process (and so claude and every cargo it starts) runs at BelowNormal and cargo gets the
    # job cap. A child inherits its parent's priority class when it is created (probed 2026-12-17); a process that already runs does not change.
    $m = Read-ModeFile $plan
    if (-not $m -or "$($m.mode)" -notin 'light', 'quiet') { return '' }
    if ([int]$m.jobs -gt 0) { $env:CARGO_BUILD_JOBS = "$([int]$m.jobs)" }
    try { (Get-Process -Id $PID).PriorityClass = 'BelowNormal' } catch { }
    "$($m.mode)"
}
function Get-LaneRoots($plan) {
    # The pids launch.ps1 recorded in <Data>\running\*.json (the lanes, the manager, the dashboard) that are alive.
    @(Get-ChildItem (Join-Path $plan.Data 'running') -Filter '*.json' -File -ErrorAction SilentlyContinue | ForEach-Object {
        try { [int](Get-Content $_.FullName -Raw | ConvertFrom-Json).pid } catch { 0 }
    } | Where-Object { $_ -gt 0 -and (Test-PidAlive $_) })
}
function Get-DescendantPids([int[]]$roots) {
    # The roots and everything below them (one process list for the whole walk).
    $kids = @{}
    foreach ($x in (Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId -ErrorAction SilentlyContinue)) {
        $pp = [int]$x.ParentProcessId; if (-not $kids.ContainsKey($pp)) { $kids[$pp] = [System.Collections.Generic.List[int]]::new() }; $kids[$pp].Add([int]$x.ProcessId)
    }
    $seen = [System.Collections.Generic.HashSet[int]]::new(); $q = [System.Collections.Generic.Queue[int]]::new()
    foreach ($r in $roots) { if ($seen.Add($r)) { $q.Enqueue($r) } }
    while ($q.Count) { $id = $q.Dequeue(); if ($kids.ContainsKey($id)) { foreach ($k in $kids[$id]) { if ($seen.Add($k)) { $q.Enqueue($k) } } } }
    @($seen)
}
function Set-TreePriority([int[]]$roots, [string]$to) {
    # to = BelowNormal: every Normal process in the trees goes down. to = Normal: every BelowNormal one goes back. Anything else is left alone.
    # Returns how many processes changed. Only the trees of the given roots, never a process found by name.
    $from = if ($to -eq 'BelowNormal') { 'Normal' } else { 'BelowNormal' }; $n = 0
    foreach ($id in (Get-DescendantPids $roots)) {
        try { $pr = Get-Process -Id $id -ErrorAction Stop; if ($pr.PriorityClass -eq $from) { $pr.PriorityClass = $to; $n++ } } catch { }
    }
    $n
}
# Qwen only takes work that is tagged for it in the plan (plan key Tags = @{ 'R3' = 'runner'; ... }); an untagged unit only ever runs on Claude.
function Test-LocalEligible($plan, [string]$unit) { (Get-UnitTag $plan $unit) -in 'runner', 'tests', 'tester' }
function Select-LaneProfile($plan, [string]$lane, [string]$unit, [bool]$LocalFree = $true, [bool]$LlamaOk = $true) {
    # Where a launch of $unit in $lane may run: @{ Profile; Reason; Until; Local }. Profile '' = nowhere right now (Reason says why).
    #  1. the lane's own profile (set-model / move, then the plan's Lanes.X.Profile), when it is a Claude account that is not full; a lane set to
    #     the local profile stays there when its unit qualifies;  2. the other Claude accounts, main first;  3. the local profile, only for a
    #     unit tagged runner / tests / tester, only when the server answers and a slot is free;  4. nowhere: the caller pauses the lane.
    # Called at every launch, so a lane that was moved to Qwen goes back to Claude at its next hand-off, never in the middle of a unit.
    $claude = @(Get-ProfileNames 'claude'); $local = Get-LocalProfileName
    if (-not $claude.Count) { return @{ Profile = ''; Reason = 'no profiles.json: the shell account is used'; Until = $null; Local = $false } }
    $pref = (Get-LaneLaunchSettings $plan $lane $unit).Profile
    $eligible = Test-LocalEligible $plan $unit
    $toLocal = {
        if (-not $LlamaOk) { return @{ Profile = ''; Reason = 'waiting for the local server (llama-server)'; Until = $null; Local = $true } }
        if (-not $LocalFree) { return @{ Profile = ''; Reason = 'every local slot is in use'; Until = $null; Local = $true } }
        $tag = Get-UnitTag $plan $unit
        @{ Profile = $local; Reason = $(if ($tag) { "local Qwen ($tag work)" } else { 'local Qwen (the lane is set to it)' }); Until = $null; Local = $true }
    }
    # A lane that is SET to the local profile (the plan's Lanes.X.Profile, or a ctl move / set-model by the manager or Julian) stays there: the tag
    # limits only the automatic fallback below, never a choice a person made.
    if ($local -and $pref -eq $local) { return (& $toLocal) }
    $order = @(if ($pref -and $claude -contains $pref) { $pref }) + @($claude | Where-Object { $_ -ne $pref })
    foreach ($c in $order) { $s = Get-ProfileState $plan $c; if (-not $s.Full) { return @{ Profile = $c; Reason = $(if ($c -eq $pref) { 'its own account' } else { "$pref is full: $c" }); Until = $null; Local = $false } } }
    if ($local -and $eligible) { return (& $toLocal) }
    @{ Profile = ''; Reason = "every account is at its limit and $unit is not tagged runner, tests or tester, so Qwen does not take it"; Until = (Get-WmuxAccountsFullUntil $plan); Local = $false }
}
function Get-PaneProfile([string]$pane) { $m = Read-WmuxMap; if ($m.panes.ContainsKey($pane) -and $m.panes[$pane].profile) { "$($m.panes[$pane].profile)" } else { '' } }
function Wait-PaneIdle([string]$pane, [int]$Seconds = 80) {
    # $true once the session shows its empty input box (not running, no dialog): text can be typed into it.
    $pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')
    $end = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $end) {
        Start-Sleep -Seconds 2
        $t = Read-Pane $pane 30
        if ($t -and (Get-PaneKind $t $pat) -eq 'idle' -and $t -match '(?m)^\s*[>❯]') { return $true }
    }
    $false
}
function Send-PaneVerified([string]$pane, [string]$text, [int]$Tries = 5) {
    # Sends $text and checks the session took it: its screen shows the start of the text, or it is working. A send that was
    # refused or lost (the session was still connecting /remote-control, or showed a dialog) is tried again once its input
    # box shows. Found 2026-12-15: a fixed 8 s wait after /remote-control let the manager's one send fall into the bridge's
    # 10 s start-up, nothing noticed it, and the manager sat idle with no instructions.
    # "Landed" = the session left its empty input box (it runs a turn). Reading the text back from the screen does not work: the prompt
    # scrolls away once tools run, which made an earlier version retype it into a live AskUserQuestion dialog (2026-12-15).
    # Never type into a session that is not idle: a busy session after an earlier try means that try was taken.
    for ($i = 0; $i -lt $Tries; $i++) {
        if (-not (Wait-PaneIdle $pane 40)) { return ($i -gt 0) }
        if (Send-Pane $pane $text) {
            for ($k = 0; $k -lt 10; $k++) { Start-Sleep -Seconds 2; if (-not (Test-PaneIdle $pane)) { return $true } }
        }
        Start-Sleep -Seconds 3
    }
    $false
}
function Resolve-RemoteControlPrompt([string]$pane) {
    # Claude Code can ask "Would you like to enable / activate Remote Control?" around /remote-control; nobody is there to answer it
    # (2026-12-15: the manager waited at it until Julian did). Answer yes. $true when a prompt was answered. Never touches a screen
    # that says Remote Control is already active, and only a question that names Remote Control.
    $t = "$(Read-Pane $pane 30)"
    if ($t -match '(?i)remote-control is active') { return $false }
    if ($t -notmatch '(?i)remote[- ]control') { return $false }
    if ($t -notmatch '(?i)(would you like|do you want|want to|enable|activate|turn on)[^\r\n]*\?') { return $false }
    $key = if ($t -match '\(y/n\)') { 'y' } else { '1' }          # "1. Yes" is the first choice of Claude Code's menus
    [void](Send-Pane $pane $key)
    $true
}
function Test-PaneIdle([string]$pane) {
    $pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')
    $t = Read-Pane $pane 30
    [bool]($t -and (Get-PaneKind $t $pat) -eq 'idle' -and $t -match '(?m)^\s*[>❯]')
}
function Set-SessionModel([string]$pane, [string]$model, [string]$effort) {
    # Claude Code's own slash commands, typed into the new session (sessions create has no model or effort flag). NOTE: both save
    # the choice as the account's default for new sessions, so a caller holds the 'Local\disk-atlas-lanes-model' lock and the
    # next session started by this tooling sets its own.
    if ($model) { [void](Send-Pane $pane "/model $model"); Start-Sleep -Seconds 3 }
    if ($effort) { [void](Send-Pane $pane "/effort $effort"); Start-Sleep -Seconds 3 }
}
function Start-LaneSession($plan, [string]$pane, [string]$cwd, [string]$prompt = '', [string]$model = '', [string]$effort = '') {
    # A new Astera session titled $pane, in $cwd, on the profile pick-profile.ps1 names; the id goes into sessions.json.
    # Returns the session (id, title, ...). Throws with Astera's message when it fails.
    $profile = Get-AsteraProfile $plan
    $line = ''; $file = ''          # set only when there is a prompt. Without this, a caller's own $line was typed into the session (2026-12-15: the manager got its prompt before /remote-control)
    $a = @('sessions', 'create', '--agent-profile', $profile, '--cwd', $cwd, '--title', (Get-SessionTitle $plan $pane))
    if ($prompt) {
        # Astera refuses a terminal session's --prompt that has a quote, & | < > ^ % or a line break (it goes on a command line):
        # the real prompt is written to <Data>\prompts\<pane>-<time>.md and the session is told to read it.
        $dir = Join-Path $plan.Data 'prompts'; New-Item -ItemType Directory -Force $dir | Out-Null
        $file = Join-Path $dir ('{0}-{1}.md' -f $pane, (Get-Date -Format 'yyyyMMdd-HHmmss'))
        Set-Content -Path $file -Value $prompt -Encoding utf8
        if ($file -match '["&|<>^%]') { throw "the prompt file path has a character Astera refuses on a command line: $file" }
        $line = "Your task is in the file $file . Read it now and do exactly what it says; it is your first prompt."
    }
    # With a model or effort to set (plan key Astera.SetModel = $false turns it off): create without a prompt, set them through
    # /model and /effort once the input box shows, then send the prompt line. A lock keeps two starts from overwriting each
    # other's account default in between.
    $setModel = ($model -or $effort) -and -not ($plan.Astera -and $plan.Astera.SetModel -eq $false)
    if ($line -and -not $setModel) { $a += @('--prompt', $line) }
    $lock = $null
    if ($setModel) { $lock = [System.Threading.Mutex]::new($false, 'Local\disk-atlas-lanes-model'); try { [void]$lock.WaitOne(180000) } catch [System.Threading.AbandonedMutexException] { } }
    try {
    $r = Invoke-Astera $a
    if (-not $r.Ok -or $null -eq $r.Data) { throw "astera sessions create failed for $pane : $(($r.Text -replace '\s+', ' ').Trim())" }
    $s = if ($r.Data.id) { $r.Data } elseif ($r.Data.session) { $r.Data.session } else { $null }
    if (-not $s -or -not $s.id) { throw "astera sessions create for $pane returned no session id: $(($r.Text -replace '\s+', ' ').Trim())" }
    Set-AsteraSessionId $pane "$($s.id)"
    if ($setModel) {
        if (Wait-PaneIdle $pane 80) { Set-SessionModel $pane $model $effort }
        if ($line) { [void](Send-Pane $pane $line) }
    }
    $s
    } finally { if ($lock) { try { $lock.ReleaseMutex() } catch { }; $lock.Dispose() } }
}
function Stop-LaneSession([string]$pane) { Send-Pane $pane '/exit' }     # Astera has no close command: the session ends itself

function Start-SupervisorProcess($plan) {
    # The supervisor under Astera is a hidden pwsh process, not a pane (launch.ps1 -Lane S! runs it with -Plain).
    $launch = Join-Path $PSScriptRoot 'launch.ps1'
    # It must not inherit the starting session's Astera variables: it outlives that session.
    $keep = @{}
    # (and the wmux surface it was started from: a wmux call without --surface would otherwise type into that pane)
    foreach ($v in 'ASTERA_SESSION', 'ASTERA_GATEWAY_GRANT', 'ASTERA_LOOPBACK', 'ASTERA_HOOK_OUT', 'ASTERA_STATUSLINE_OUT', 'WMUX_SURFACE_ID') {
        $keep[$v] = [Environment]::GetEnvironmentVariable($v); [Environment]::SetEnvironmentVariable($v, $null)
    }
    try { Start-Process pwsh -WindowStyle Hidden -WorkingDirectory $plan.Repo -PassThru -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $launch, '-Plan', $plan.PlanFile, '-Lane', 'S!') }
    finally { foreach ($v in $keep.Keys) { [Environment]::SetEnvironmentVariable($v, $keep[$v]) } }
}
function Start-ManagerProcess($plan, [switch]$Resume, [switch]$PromptOnly) {
    # The manager session is created by launch.ps1 -Lane MGR; started detached so a caller that must not block (the supervisor) does not.
    # -PromptOnly: the session is alive but never took its prompt (manager-prompt.ok is missing): only the prompt is sent again.
    $launch = Join-Path $PSScriptRoot 'launch.ps1'
    $a = @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $launch, '-Plan', $plan.PlanFile, '-Lane', $script:ManagerKey); if ($Resume) { $a += '-Resume' }; if ($PromptOnly) { $a += '-PromptOnly' }
    Start-Process pwsh -WindowStyle Hidden -WorkingDirectory $plan.Repo -PassThru -ArgumentList $a
}

# A pid file can outlive its process and the number can be reused (Windows does): alive means a PowerShell process.
function Test-PidAlive([int]$ProcessId) {
    if ($ProcessId -le 0) { return $false }
    $pr = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    [bool]($pr -and $pr.ProcessName -match '^(pwsh|powershell)$')
}

# ---- the supervisor's command queue (ctl.ps1 appends, the supervisor applies on its next poll). ----
# A direct edit of state.json is overwritten by the running supervisor; a command is applied by it, logged, and never lost.
function Add-SupervisorCommand($plan, [string]$cmd, [string]$pane, [hashtable]$args2 = @{}) {
    $c = [ordered]@{ id = ('c' + (Get-Date -Format 'MMddHHmmss') + ('{0:x2}' -f (Get-Random -Maximum 256))); time = (Get-Date -Format 's'); cmd = $cmd; pane = $pane; args = $args2 }
    Add-JsonLine (Join-Path $plan.Data 'commands.jsonl') $c
    $c.id
}

# ---- events: one JSON object per line. Writers: the supervisor and ask.ps1 (lanes). ----
function New-EventId { 'e' + (Get-Date -Format 'MMddHHmmss') + ('{0:x3}' -f (Get-Random -Maximum 4096)) }
function Use-Lock([scriptblock]$body) {
    $m = [System.Threading.Mutex]::new($false, 'Local\disk-atlas-lanes-files')
    [void]$m.WaitOne(5000)
    try { & $body } finally { $m.ReleaseMutex(); $m.Dispose() }
}
function Add-JsonLine([string]$file, $obj) {
    $json = $obj | ConvertTo-Json -Compress -Depth 5
    Use-Lock { Add-Content -Path $file -Value $json -Encoding utf8 }
}
function Read-JsonLines([string]$file) {
    if (-not (Test-Path $file)) { return @() }
    @(Get-Content $file -Encoding utf8 | Where-Object { $_.Trim() } | ForEach-Object { try { $_ | ConvertFrom-Json } catch { } })
}
function Add-Event($plan, [string]$kind, [string]$pane, [string]$text, [hashtable]$extra = @{}) {
    # kind: question | review | decide | permission (Julian answers) ; failure | stalled | stopped (the manager fixes) ; info
    $e = [ordered]@{ id = (New-EventId); time = (Get-Date -Format 's'); kind = $kind; pane = $pane; text = $text }
    foreach ($k in $extra.Keys) { $e[$k] = $extra[$k] }
    Add-JsonLine $plan.Events $e
    Write-Log $plan "EVENT $($e.id) $kind $pane : $text"
    $e.id
}
function Get-OpenEvents($plan) {
    $closed = @{}
    foreach ($a in (Read-JsonLines $plan.Answers)) { $closed[$a.id] = $true }
    @(Read-JsonLines $plan.Events | Where-Object { -not $closed.ContainsKey($_.id) })
}

# ---- persisted supervisor state (survives restarts, so nothing is handled twice or skipped). ----
function Read-State($plan) {
    # A torn or corrupt state.json must not reset every lane to "never seen": fall back to the last good copy.
    foreach ($f in @($plan.State, "$($plan.State).good")) {
        if (Test-Path $f) {
            try { $s = Get-Content $f -Raw | ConvertFrom-Json -AsHashtable; if ($s -and $s.panes) { if ($f -ne $plan.State) { Write-Log $plan "state.json unreadable: restored from $f" }; return $s } } catch { }
        }
    }
    @{ panes = @{}; finalStarted = $false }
}
function Save-State($plan, $state) {
    $tmp = "$($plan.State).tmp"
    $state | ConvertTo-Json -Depth 6 | Set-Content -Path $tmp -Encoding utf8
    if ((Get-Item $tmp).Length -lt 20) { return }                       # an empty write: keep the old file
    if (Test-Path $plan.State) { Copy-Item -Force $plan.State "$($plan.State).good" }
    Move-Item -Force $tmp $plan.State
}

function Get-PaneKind([string]$tail, $pat) {
    # What a claude pane shows, by precedence. Errors and limits count only near the bottom (last 8 lines), so an
    # old message scrolled up does not trigger again; a permission dialog is tall, so it gets 15 lines.
    $lines = @(($tail -split "`r?`n") | Where-Object { $_.Trim() })
    $b15 = ($lines | Select-Object -Last 15) -join "`n"
    $b8 = ($lines | Select-Object -Last 8) -join "`n"
    if ($b8 -match $pat.Running) { return 'running' }
    if ($pat.Trust -and (($lines | Select-Object -Last 25) -join "`n") -match $pat.Trust) { return 'trust' }
    if ($b15 -match $pat.Permission) { return 'permission' }
    if ($b8 -match $pat.UsageLimit) { return 'limit' }
    if ($b8 -match $pat.Context) { return 'context' }
    if ($b8 -match $pat.ApiError) { return 'apierror' }
    if ($b8 -match $pat.Background) { return 'background' }
    'idle'
}

function Get-Answer($plan, [string]$id) {
    # The answer or resolution an event got, or $null while it is open.
    $a = @(Read-JsonLines $plan.Answers | Where-Object { $_.id -eq $id }) | Select-Object -Last 1
    if (-not $a) { return $null }
    if ($a.answer) { "$($a.answer)" } else { "$($a.resolved)" }
}
$script:JulianKinds = @('question', 'decide', 'review', 'run', 'permission')
function Get-JulianOpen($plan, [string]$pane) {
    # Julian's open events raised from this pane (not the supervisor's own gate events).
    @(Get-OpenEvents $plan | Where-Object { $_.pane -eq $pane -and $script:JulianKinds -contains $_.kind -and -not $_.gate })
}

# ---- the hand-off gate: a unit may hand off only when its progress entry says what it left open. ----
# Every unit's progress entry ends with an Open block (the lane rules in README.md):
#   **Open.** none
# or
#   **Open.**
#   - missing: <spec'd but not built, or a target missed> -> <a later unit of the plan | Julian e1129...>
#   - unverified: <built but not driven or checked> -> <any later unit | Z | hand-check | Julian e1129...>
function Get-ProgressFile($plan, [string]$lane, [string]$unit) {
    $isFinal = $plan.Final -and @($plan.Final.Units) -contains $unit
    if ($isFinal) { return (Join-Path $plan.Repo (Join-Path $plan.Progress 'lane-z.md')) }
    $wt = Join-Path $plan.Repo ".worktrees\$($plan.Name)-$($lane.ToLower())"
    $base = if (Test-Path $wt) { $wt } else { $plan.Repo }
    Join-Path $base (Join-Path $plan.Progress "lane-$($lane.ToLower()).md")
}
function Get-UnitEntry([string]$path, [string]$unit) {
    # The progress entry from the last "## " heading that names $unit (or, with $unit empty, the last "## "
    # heading) to the end of the file. $null when there is none.
    if (-not (Test-Path $path)) { return $null }
    $lines = @(Get-Content $path -Encoding utf8)
    $rx = if ($unit) { "^##\s.*\b$([regex]::Escape($unit))\b" } else { '^##\s' }
    for ($i = $lines.Count - 1; $i -ge 0; $i--) {
        if ($lines[$i] -match $rx) {
            $body = if ($i + 1 -le $lines.Count - 1) { $lines[($i + 1)..($lines.Count - 1)] -join "`n" } else { '' }
            $text = "$($lines[$i])`n$body"
            $hash = (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($text))) -Algorithm MD5).Hash.Substring(0, 10)
            return [pscustomobject]@{ Heading = $lines[$i]; Body = $body; Hash = $hash }
        }
    }
    $null
}
$script:Unfinished = '\*\*(Left|Not done|Not driven|Still open|To do)\b|\bnot (yet )?(done|driven|built|wired|compiled|tested|fixed|finished|merged)\b|\bleft ?over\b|\bfollow-?up\b|\bpending\b|\buntested\b|\b(under|below|misses|missed|short of) the [\w .:/-]{0,30}(target|budget)\b|\b(under|below|short of) \d+(\.\d+)?(:1| ?%| ?ms)?(?!\w)|\bTODO\b|\bstill (missing|open|to do)\b|\bnot on dev\b|\bplease (look|check|confirm)\b|\bto confirm\b|\bguess(es|ed)?\b'
function Test-UnitGate($plan, [string]$unit, $entry, [string]$next, [string[]]$passed = @(), [switch]$Last) {
    # Judges a unit's progress entry. Returns Status ok | noentry | noopen | gate, the parsed Items and the
    # Problems (one line each). $next: the unit it hands off to ('' after the lane's last unit). $passed: units
    # whose gate already passed (an item cannot go back to them). -Last: the plan's last final unit (strict).
    $r = [pscustomobject]@{ Status = 'ok'; Items = @(); Problems = @() }
    if (-not $entry) { $r.Status = 'noentry'; return $r }
    $lines = @($entry.Body -split "`n")
    $at = -1
    for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match '^\*\*Open\.\*\*') { $at = $i } }
    if ($at -lt 0) { $r.Status = 'noopen'; return $r }
    $finals = @(if ($plan.Final) { $plan.Final.Units })
    $units = @($plan.Lanes.Values | ForEach-Object { $_.Units }) + $finals
    $isFinal = $finals -contains $unit
    $blockEnd = $at
    for ($j = $at + 1; $j -lt $lines.Count; $j++) {
        $l = $lines[$j]
        if ($l -match '^\s*[-*]\s+(.+?)\s*$') { $blockEnd = $j; $r.Items += $Matches[1]; continue }
        if (-not $l.Trim() -and $r.Items.Count -eq 0) { continue }
        break
    }
    $parsed = @()
    foreach ($it in $r.Items) {
        if ($it -notmatch '^(?<k>missing|unverified)\s*:\s*(?<t>.+?)\s*(->|→)\s*(?<o>\S.*?)\s*$') {
            $r.Problems += "not in the form 'missing|unverified: <what> -> <owner>': $it"; continue
        }
        $k = $Matches['k']; $t = $Matches['t']; $o = $Matches['o']
        $ok = $false
        if ($o -match '^Julian\s+e\d{10,}\w*$') { $ok = $true }                  # Julian accepted it (event id)
        elseif ($units -contains $o) {
            $okUnit = ($passed -notcontains $o -or $o -eq $next) -and ($o -ne $unit -or $o -eq $next)
            if ($k -eq 'missing') { $ok = $okUnit -and ($finals -notcontains $o) -and -not $isFinal }
            else { $ok = $okUnit -and -not $Last }
        }
        elseif (@($plan.GateOwners) -contains $o) { $ok = ($k -eq 'unverified') }
        if (-not $ok) {
            $why = if ($k -eq 'missing') { 'missing work may go only to a later unit that builds it, or to Julian''s accept' } else { 'not a later unit, Z, or ' + (@($plan.GateOwners) -join '/') }
            $r.Problems += "${k}: $t -> $o ($why)"
        }
        $parsed += [pscustomobject]@{ kind = $k; text = $t; owner = $o; ok = $ok }
    }
    $r.Items = $parsed
    $first = ($lines[$at] -replace '^\*\*Open\.\*\*', '').Trim()
    if ($r.Items.Count -eq 0 -and $first -notmatch '^none\b') { $r.Problems += "the Open block has no items and does not say 'none'" }
    if ($r.Items.Count -eq 0) {
        # Backstop: "none", yet the note says something is unfinished.
        $rest = @($lines | Select-Object -First $at) + @(if ($blockEnd + 1 -lt $lines.Count) { $lines[($blockEnd + 1)..($lines.Count - 1)] })
        $rest = @($entry.Heading) + $rest
        foreach ($l in $rest) {
            if ($l -match $script:Unfinished) {
                $s = $l.Trim(); if ($s.Length -gt 140) { $s = $s.Substring(0, 140) + '…' }
                $r.Problems += "Open says none, but the note says: $s"
            }
        }
    }
    if ($r.Problems.Count) { $r.Status = 'gate' }
    $r
}
function Test-OnDev($plan, [string]$branch) {
    # $true when $branch has nothing that dev lacks (or does not exist yet). git exits 1 for "not an ancestor".
    & git -C $plan.Repo rev-parse --verify --quiet "refs/heads/$branch" 2>$null | Out-Null
    if ($LASTEXITCODE -ne 0) { return $true }
    & git -C $plan.Repo merge-base --is-ancestor $branch $plan.DevBranch 2>$null
    $LASTEXITCODE -ne 1
}

$script:FreeMem = @{ At = [datetime]::MinValue; Gb = 99 }
function Get-FreeMemGB {
    # A CIM query costs ~300 ms: at 5 s polls it is read at most every 20 s (a launch re-reads it: -Fresh).
    param([switch]$Fresh)
    if (-not $Fresh -and ((Get-Date) - $script:FreeMem.At).TotalSeconds -lt 20) { return $script:FreeMem.Gb }
    $gb = try { [math]::Round((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB, 1) } catch { 99 }
    $script:FreeMem = @{ At = Get-Date; Gb = $gb }
    $gb
}

# ---- run options (2026-12-15): what Julian or the manager switches while a plan runs, without touching the plan file. One file,
# <Data>\options.json (a missing file means every default). Written by ctl.ps1 -Do set-option and by y5.ps1 at a start; read by the
# supervisor every poll and by answer.ps1. ----
$script:OptionSpec = [ordered]@{
    autonomy         = @{ Default = 'auto'; Allowed = @('auto', 'ask'); Doc = 'auto: the manager settles technical events with the advisor and asks Julian only for creative, scope, unclear-bug and irreversible ones. ask: every event goes to Julian (the way it ran before).' }
    away             = @{ Default = 'off'; Allowed = @('on', 'off'); Doc = 'off (default since 2026-12-16): the manager asks Julian with Claude Code''s own AskUserQuestion (options, the recommendation first) and its notification, never with a PushNotification and chat text. on: events for Julian are pushed once and stay open while the manager keeps working; he answers in the chat.' }
    sleep            = @{ Default = 'off'; Allowed = @('on', 'off'); Doc = 'on: the supervisor puts the PC to sleep when every account is at its limit and wakes it when the first one frees up. Off unless y5.ps1 -Sleep started the run.' }
    keepAwake        = @{ Default = 'on'; Allowed = @('on', 'off'); Doc = 'on: the supervisor keeps Windows from sleeping on its own while the run is going.' }
    sleepMinMin      = @{ Default = 20; Min = 5; Max = 1440; Doc = 'sleep only when the wait is at least this many minutes.' }
    sleepIdleMin     = @{ Default = 10; Min = 0; Max = 240; Doc = 'sleep only when nobody touched keyboard or mouse for this many minutes.' }
    sleepConfirmMin  = @{ Default = 5; Min = 1; Max = 60; Doc = 'every condition must hold this many minutes before the PC sleeps.' }
    wakeMarginMin    = @{ Default = 3; Min = 1; Max = 30; Doc = 'wake this many minutes after the account frees up.' }
    maxSleepHours    = @{ Default = 12; Min = 1; Max = 72; Doc = 'longest single sleep; the PC wakes then and looks again.' }
    sleepCooldownMin = @{ Default = 15; Min = 5; Max = 240; Doc = 'after a wake, no new sleep for this many minutes.' }
    maxLanes         = @{ Default = 0; Min = 0; Max = 12; Doc = 'lanes running at once; 0 = the plan file value (MaxLanes).' }
    mode             = @{ Default = 'auto'; Allowed = @('auto', 'fast', 'light', 'quiet'); Doc = 'auto: follow tools\lanes-next\quiet.json: quiet while a process on its Quiet list runs (a heavy game), light while one on its Light list runs, fast otherwise (back to a lighter mode only after LeaveMinutes). fast: force the full speed. light: lanes at BelowNormal and cargo capped, the local server stays, tester lanes pause. quiet: light with a lower cap, and the local server is stopped (its VRAM is freed) and the Qwen lanes pause.' }
}
function Test-OptionValue([string]$key, $value) {
    # The normalised value, or $null when it is not valid for that key.
    if (-not $script:OptionSpec.Contains($key)) { return $null }
    $s = $script:OptionSpec[$key]; $v = "$value".Trim().ToLowerInvariant()
    if ($s.Allowed) {
        if ($s.Allowed -contains 'on') { if ($v -in 'on', 'true', 'yes', '1') { $v = 'on' } elseif ($v -in 'off', 'false', 'no', '0') { $v = 'off' } }
        if ($s.Allowed -contains $v) { return $v }
        return $null
    }
    $n = 0
    if ([int]::TryParse($v, [ref]$n) -and $n -ge $s.Min -and $n -le $s.Max) { return $n }
    $null
}
function Get-RunOptions($plan) {
    $o = @{}; foreach ($k in $script:OptionSpec.Keys) { $o[$k] = $script:OptionSpec[$k].Default }
    $f = Join-Path $plan.Data 'options.json'
    if (Test-Path $f) {
        try {
            $j = Get-Content $f -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
            foreach ($k in @($j.Keys)) { $v = Test-OptionValue $k $j[$k]; if ($null -ne $v) { $o[$k] = $v } }
        } catch { }
    }
    $o
}
function Get-OptionNames { @($script:OptionSpec.Keys) }
function Get-OptionDoc([string]$key) { if ($script:OptionSpec.Contains($key)) { "$($script:OptionSpec[$key].Doc)" } else { '' } }
function Set-RunOption($plan, [string]$key, $value) {
    # Writes one option (atomically). Returns @{ Ok; Message }. An unknown key or a bad value changes nothing.
    if (-not $script:OptionSpec.Contains($key)) { return @{ Ok = $false; Message = "unknown option '$key'. Known: $($script:OptionSpec.Keys -join ', ')" } }
    $v = Test-OptionValue $key $value
    if ($null -eq $v) {
        $s = $script:OptionSpec[$key]
        return @{ Ok = $false; Message = "'$value' is not valid for $key ($(if ($s.Allowed) { $s.Allowed -join ' | ' } else { "a number from $($s.Min) to $($s.Max)" }))" }
    }
    $cur = Get-RunOptions $plan; $old = $cur[$key]; $cur[$key] = $v
    $f = Join-Path $plan.Data 'options.json'
    $out = [ordered]@{}; foreach ($k in $script:OptionSpec.Keys) { $out[$k] = $cur[$k] }
    $tmp = "$f.tmp"; $out | ConvertTo-Json | Set-Content -Path $tmp -Encoding utf8; Move-Item -Force $tmp $f
    @{ Ok = $true; Message = "$key = $v (was $old)"; Old = $old; New = $v }
}
function Get-RelayedIds($plan) {
    # Events the manager has already put to Julian while he is away (answer.ps1 -Relayed): they stay open until he answers, but the
    # supervisor no longer nudges or recreates the manager for them. id -> time.
    $m = @{}
    foreach ($r in (Read-JsonLines (Join-Path $plan.Data 'relayed.jsonl'))) { if ($r.id) { $m["$($r.id)"] = "$($r.time)" } }
    $m
}

# ---- the PC: how long nobody touched it, and keeping Windows from sleeping by itself. ----
function Initialize-Win32Power {
    if ('DiskAtlas.Win32Power' -as [type]) { return }
    Add-Type -Namespace DiskAtlas -Name Win32Power -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
[DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO plii);
[DllImport("kernel32.dll")] static extern uint GetTickCount();
[DllImport("kernel32.dll")] static extern uint SetThreadExecutionState(uint esFlags);
public static double IdleMinutes() { LASTINPUTINFO i = new LASTINPUTINFO(); i.cbSize = (uint)Marshal.SizeOf(typeof(LASTINPUTINFO)); if (!GetLastInputInfo(ref i)) return -1; return (GetTickCount() - i.dwTime) / 60000.0; }
public static void KeepAwake() { SetThreadExecutionState(0x00000001); }
'@
}
function Get-UserIdleMinutes { Initialize-Win32Power; [DiskAtlas.Win32Power]::IdleMinutes() }   # -1 when Windows will not say
function Set-KeepAwake { Initialize-Win32Power; [DiskAtlas.Win32Power]::KeepAwake() }          # ES_SYSTEM_REQUIRED once: call it every poll

Export-ModuleMember -Function *
