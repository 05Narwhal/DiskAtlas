# Shared functions of the lane tooling (tools/lanes). Plan-agnostic: everything plan-specific is in a plan.psd1
# (see tools/y3/plan.psd1). Used by launch.ps1, start-all.ps1, supervise.ps1, watch.ps1, ask.ps1, answer.ps1.
$ErrorActionPreference = 'Continue'
$script:Ansi = '\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07'

function Import-Plan([string]$Path) {
    if (-not $Path) { $Path = $env:DISK_ATLAS_PLAN }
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
    $p
}

function Get-PaneName($plan, [string]$lane) {
    if ($lane -eq 'M') { return "$($plan.Name)-manager" }
    if ($lane -eq 'S!') { return "$($plan.Name)-super" }
    "$($plan.Name)-$($lane.ToLower())"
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
function Get-Statuses { Get-OrdoTable 'status' }
function Get-Foregrounds {
    # pane -> 'node' (a claude session runs) | 'shell' (back at the prompt) | other
    $t = Get-OrdoTable 'agents'
    if ($null -eq $t) { return $null }
    $res = @{}
    foreach ($k in $t.Keys) { $cols = $t[$k] -split '\s+'; $res[$k] = $(if ($cols.Count -ge 2) { $cols[1] } else { '' }) }
    $res
}
function Read-Pane([string]$pane, [int]$lines = 40) {
    $r = Invoke-Ordo @('read', $pane, '--lines', "$lines")
    if (-not $r.Ok) { return $null }
    $r.Text.TrimEnd()
}
function Send-Pane([string]$pane, [string]$text) { (Invoke-Ordo @('send', $pane, $text)).Ok }
function Stop-PaneTurn([string]$pane) { (Invoke-Ordo @('interrupt', $pane)).Ok }   # Esc/Ctrl-C to the pane: ends a running turn or a stuck command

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

function Get-FreeMemGB {
    try { [math]::Round((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB, 1) } catch { 99 }
}

Export-ModuleMember -Function *
