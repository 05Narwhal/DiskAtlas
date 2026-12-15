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
    $p.Transport = if ($p.Transport) { "$($p.Transport)".ToLower() } else { 'ordo' }       # 'ordo' (default) | 'astera'
    if (@('ordo', 'astera') -notcontains $p.Transport) { throw "Plan ${Path}: Transport must be 'ordo' or 'astera', not '$($p.Transport)'" }
    $script:Transport = $p.Transport; $script:TPlan = $p
    Merge-PlanOverlay $p
    $p
}

# ---- phases: the plan file is the plan as written; <Data>\plan.overlay.json holds what the manager changed while it
# runs (units added, removed, moved; efforts; per-unit notes; prompts of added final units). Every script that calls
# Import-Plan sees both, and the supervisor reloads when either file changes (Get-PlanSignature), so a phase added to
# a lane needs no restart. ctl.ps1 writes the overlay; nothing else does. ----
function Read-Overlay($plan) {
    $o = @{ units = @(); removed = @(); effort = @{}; notes = @{}; prompts = @{}; order = @{} }
    if (-not (Test-Path $plan.Overlay)) { return $o }
    $j = Get-Content $plan.Overlay -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
    if (-not $j) { return $o }
    foreach ($k in @($o.Keys)) { if ($j.ContainsKey($k) -and $null -ne $j[$k]) { $o[$k] = $j[$k] } }
    $o.units = @($o.units); $o.removed = @($o.removed)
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
}
function Get-PlanSignature($plan) {
    # Changes when the plan file or the overlay does: what the supervisor compares each poll.
    $a = if (Test-Path $plan.PlanFile) { (Get-Item $plan.PlanFile).LastWriteTimeUtc.Ticks } else { 0 }
    $b = if (Test-Path $plan.Overlay) { (Get-Item $plan.Overlay).LastWriteTimeUtc.Ticks } else { 0 }
    "$a|$b"
}
function Get-PlanUnitsMap($plan) {
    # lane -> 'U1,U2,...' for comparing two loads of the plan.
    $m = [ordered]@{}
    foreach ($l in $plan.LaneOrder) { $m[$l] = (@($plan.Lanes[$l].Units) -join ',') }
    if ($plan.Final) { $m['Z'] = (@($plan.Final.Units) -join ',') }
    $m
}

function Get-PaneName($plan, [string]$lane) {
    if ($lane -eq 'M') { return "$($plan.Name)-manager" }
    if ($lane -eq 'S!') { return "$($plan.Name)-super" }
    "$($plan.Name)-$($lane.ToLower())"
}
# The Astera tab title of a pane: "[Y5-M] Disk-Atlas", "[Y5-A] Disk-Atlas" ... (the scheme the ordo tabs had). The pane name (y5-manager)
# stays the internal key: sessions.json maps it to the session id, and a title is only the fallback when that id is gone.
function Get-SessionTitle($plan, [string]$pane) {
    $pre = "$($plan.Name)-"; $lane = if ($pane.StartsWith($pre)) { $pane.Substring($pre.Length) } else { $pane }
    $lane = if ($lane -eq 'manager') { 'M' } else { $lane.ToUpper() }
    "[$($plan.Name.ToUpper())-$lane] Disk-Atlas"
}
function Get-PaneOfTitle($plan, [string]$title) {
    # the pane a session title belongs to: the new "[Y5-M] Disk-Atlas" form, or an older plain pane title; $null for anything else
    if ($title -match "^\[$([regex]::Escape($plan.Name.ToUpper()))-(?<l>[A-Z0-9!]+)\] Disk-Atlas$") { return (Get-PaneName $plan $Matches['l']) }
    # an older plain pane title (y5-a): only the plan's own panes. Any title that merely starts with "y5-" (a test session) is not a lane:
    # it showed up as a dead "pane" and kept y5.ps1 from ever reporting "all up" (2026-12-15).
    $known = @(foreach ($l in @($plan.LaneOrder) + @('M', 'S!')) { Get-PaneName $plan $l }) + @(if ($plan.Final) { Get-PaneName $plan $plan.Final.Pane })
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
        if (Test-Path $f) { $heads += @(Select-String -Path $f -Pattern '^##\s' -Encoding utf8 | ForEach-Object { $_.Line }) }
    }
    @($units | Where-Object { $u = $_; @($heads | Where-Object { $_ -match "\b$([regex]::Escape($u))\b" }).Count -gt 0 })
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
function Get-Statuses { if (Test-Astera) { Get-AsteraStatuses } else { Get-OrdoStatuses } }
function Get-Foregrounds { if (Test-Astera) { Get-AsteraForegrounds } else { Get-OrdoForegrounds } }
function Read-Pane([string]$pane, [int]$lines = 40) { if (Test-Astera) { Read-AsteraPane $pane $lines } else { Read-OrdoPane $pane $lines } }
function Send-Pane([string]$pane, [string]$text) { if (Test-Astera) { Send-AsteraPane $pane $text } else { Send-OrdoPane $pane $text } }
function Stop-PaneTurn([string]$pane) { if (Test-Astera) { Send-AsteraPane $pane ([string][char]27) -NoEnter } else { Stop-OrdoPaneTurn $pane } }

# A lane's own words: `ordo status "..."` under ordo, <Data>\status\<pane>.json under Astera (status.ps1, launch.ps1, ask.ps1).
function Set-LaneStatus($plan, [string]$pane, [string]$text) {
    if ($plan.Transport -ne 'astera') { try { & ordo status $text 2>&1 | Out-Null } catch { }; return }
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
    if (-not $r.Ok -or $null -eq $r.Data -or $null -eq $r.Data.sessions) { $script:AsteraList = @{ At = [datetime]::MinValue; Items = $null }; return $null }
    $script:AsteraList = @{ At = Get-Date; Items = @($r.Data.sessions) }
    $script:AsteraList.Items
}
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
    # Answers the dialog above with "Copy to <mail> and continue", which keeps the session and its conversation on the new account.
    # Astera's own auto-prompt presses Enter on the pre-selected "Exit Claude Code" 10-30 s after a roll, which closes the session (2026-12-15:
    # every rolled lane died, the supervisor saw a dead pane, and the lanes sat until a person restarted them). Enter is sent ONLY when the
    # highlighted line is the Copy choice, so "Change login" (a browser login) can never be taken. Down moves through the three choices.
    # Keys (tested 2026-12-15 on a live session): ESC[B as the --text argument moves the highlight; a CR through stdin with --no-enter is Enter.
    # Returns 'none' (no dialog on screen), 'copied' (the dialog is gone after Enter) or 'failed' (not answered; the supervisor's relaunch is the net).
    $esc = [string][char]27
    for ($k = 0; $k -lt 7; $k++) {
        $d = Get-AccountDialog (Read-AsteraId $id 30)
        if (-not $d) { return $(if ($k) { 'copied' } else { 'none' }) }
        if ($d.Selected -match '(?i)^Copy to\b.*\band continue\b') {
            [void](Invoke-Astera @('sessions', 'send', '--id', $id, '--text', '-', '--no-enter') "`r")
            Start-Sleep -Milliseconds 1500
            return $(if (Get-AccountDialog (Read-AsteraId $id 30)) { 'failed' } else { 'copied' })
        }
        [void](Invoke-Astera @('sessions', 'send', '--id', $id, '--text', "$esc[B", '--no-enter'))
        Start-Sleep -Milliseconds 500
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
    Start-Process pwsh -WindowStyle Hidden -WorkingDirectory $plan.Repo -PassThru -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $launch, '-Plan', $plan.PlanFile, '-Lane', 'S!')
}
function Start-ManagerProcess($plan, [switch]$Resume, [switch]$PromptOnly) {
    # The manager session is created by launch.ps1 -Lane M; started detached so a caller that must not block (the supervisor) does not.
    # -PromptOnly: the session is alive but never took its prompt (manager-prompt.ok is missing): only the prompt is sent again.
    $launch = Join-Path $PSScriptRoot 'launch.ps1'
    $a = @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $launch, '-Plan', $plan.PlanFile, '-Lane', 'M'); if ($Resume) { $a += '-Resume' }; if ($PromptOnly) { $a += '-PromptOnly' }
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

Export-ModuleMember -Function *
