# The supervisor's terminal UI, dot-sourced by supervise.ps1 (it uses $p and lanes.psm1). One full frame per second
# on the alternate screen: a header, the log scrolling in the top part, and at the bottom the plan's progress bar,
# a bar per lane and the final unit, and the admin lane. Plain output instead with -DryRun, -Once, -Plain or a
# redirected stdout. Rendering never stops the supervisor: three failed frames in a row fall back to plain lines.
#   pwsh -File tools\lanes\supervise.ps1 -Plan tools\y3\plan.psd1 -Render [-Width 100 -Height 30]   one frame from the files

$script:Tui = @{ On = $false; Lines = [System.Collections.Generic.List[string]]::new(); Model = $null; Fails = 0
    Started = Get-Date; NextPoll = Get-Date; Esc = [char]27; Scroll = 0; LogH = 10 }
# Scrolling the log: the mouse wheel (alternate scroll mode, ESC[?1007h, makes the terminal send it as Up/Down on the
# alternate screen), Up/Down, PgUp/PgDn, Home (oldest) and End (follow the newest again).

# ---- palette (24-bit). Lanes get a hue each, in LaneOrder. ----
function Get-Sgr([int[]]$fg, [int[]]$bg = $null, [switch]$Bold) {
    $e = $script:Tui.Esc; $s = "$e[0m"
    if ($Bold) { $s += "$e[1m" }
    if ($fg) { $s += "$e[38;2;$($fg[0]);$($fg[1]);$($fg[2])m" }
    if ($bg) { $s += "$e[48;2;$($bg[0]);$($bg[1]);$($bg[2])m" }
    $s
}
$script:C = @{
    Text = @(214, 216, 224); Dim = @(118, 122, 138); Faint = @(78, 82, 96); Track = @(44, 47, 58); Head = @(32, 34, 44)
    Ok = @(126, 214, 150); Warn = @(240, 190, 92); Bad = @(240, 106, 106); Ask = @(214, 140, 250); Info = @(120, 180, 250)
    Lanes = @(@(94, 206, 214), @(118, 156, 255), @(190, 136, 255), @(255, 170, 96), @(240, 128, 184), @(160, 214, 110))
    Final = @(250, 214, 120); Admin = @(255, 120, 150)
}
function Get-LaneColor([string]$lane) {
    if ($lane -eq 'Z') { return $script:C.Final }
    $i = [array]::IndexOf(@($p.LaneOrder), $lane)
    if ($i -lt 0) { return $script:C.Text }
    $script:C.Lanes[$i % $script:C.Lanes.Count]
}

# ---- a row is a list of segments @(text, sgr); Out-Row cuts it to the width by visible characters. ----
function Out-Row([object[]]$segs, [int]$w, [int[]]$bg = $null) {
    $sb = [Text.StringBuilder]::new(); $left = $w
    foreach ($s in $segs) {
        if ($left -le 0) { break }
        $t = "$($s[0])"; if ($t.Length -gt $left) { $t = $t.Substring(0, [math]::Max(0, $left - 1)) + '…' }
        [void]$sb.Append($s[1]).Append($t); $left -= $t.Length
    }
    if ($bg -and $left -gt 0) { [void]$sb.Append((Get-Sgr $null $bg)).Append(' ' * $left) }
    [void]$sb.Append("$($script:Tui.Esc)[0m$($script:Tui.Esc)[K")
    $sb.ToString()
}
function Get-Bar([double]$done, [double]$part, [int]$cells, [int[]]$color) {
    # $done and $part are fractions 0..1: solid for done units, a dimmer run for the unit in progress, a track for
    # the rest.
    $eighths = @(' ')
    $dim = @([int]($color[0] * .45), [int]($color[1] * .45), [int]($color[2] * .45))
    # Whole cells only: Consolas and other console fonts lack the eighth blocks.
    $full = [math]::Max(0, [math]::Min($cells, [int][math]::Round($done * $cells))); $rem = 0
    $segs = @(, @(('█' * $full), (Get-Sgr $color $script:C.Track)))
    $used = $full
    if ($rem -and $used -lt $cells) { $segs += , @($eighths[$rem], (Get-Sgr $color $script:C.Track)); $used++ }
    $pc = [math]::Min($cells - $used, [int][math]::Round($part * $cells))
    if ($pc -gt 0) { $segs += , @(('▓' * $pc), (Get-Sgr $dim $script:C.Track)); $used += $pc }
    if ($cells - $used -gt 0) { $segs += , @((' ' * ($cells - $used)), (Get-Sgr $null $script:C.Track)) }
    , $segs                                  # one object: a single-segment bar must not unroll into its strings
}
function Format-Span([timespan]$t) {
    if ($t.TotalHours -ge 1) { '{0}h{1:00}m' -f [int][math]::Floor($t.TotalHours), $t.Minutes }
    elseif ($t.TotalMinutes -ge 1) { '{0}m' -f [int][math]::Floor($t.TotalMinutes) } else { '{0}s' -f [int]$t.TotalSeconds }
}

# ---- the model: read once per poll (files, state), drawn every second. ----
function Update-TuiModel($state, $st, $fg, $free) {
    $m = @{ Lanes = @(); Free = $free; Events = 0; Asks = 0; Admin = $null; Final = $null; Time = Get-Date }
    try {
        $ev = @(Get-OpenEvents $p | Where-Object { $_.kind -ne 'info' })
        $m.Events = $ev.Count
        $m.Asks = @($ev | Where-Object { @('question', 'decide', 'review', 'run', 'permission') -contains $_.kind }).Count
        $m.EventList = @($ev | Select-Object -First 8)
    } catch { }
    foreach ($l in @($p.LaneOrder) + @(if ($p.Final) { 'Z' })) {
        $isZ = $l -eq 'Z'
        $units = if ($isZ) { @($p.Final.Units) } else { @($p.Lanes[$l].Units) }
        $pane = Get-PaneName $p $(if ($isZ) { $p.Final.Pane } else { $l })
        $ps = if ($state -and $state.panes -and $state.panes.ContainsKey($pane)) { $state.panes[$pane] } else { $null }
        $done = @(try { Get-DoneUnits $p $l } catch { })
        $s = if ($null -ne $st) { "$($st[$pane])".Trim() } else { '' }
        $cur = if ($ps) { "$($ps.unit)" } else { '' }
        $laneDone = [bool]($ps -and $ps.done)
        if ($isZ) {
            # The final pane belongs to a lane until the final unit starts.
            $started = [bool]($state -and $state.finalStarted)
            $laneDone = $started -and $done.Count -eq $units.Count -and $s -match 'LANE-DONE'
            if (-not $started -or @($units) -notcontains $cur) { $cur = '' }
            if (-not $started) { $s = '' }
        } elseif (@($units) -notcontains $cur) { $cur = '' }
        $active = $cur -and -not $laneDone -and $s -notmatch '^(HANDOFF|LANE-DONE)'
        $n = @($done).Count; $part = 0.0
        if ($active) { if ($done -contains $cur) { $n -= 1 }; $part = 1.0 }
        $holds = @(if ($ps -and $ps.holds) { $ps.holds.Keys | Where-Object { -not $ps.holds[$_].lifted } })
        $m.Lanes += @{ Lane = $l; Pane = $pane; Units = $units; Done = $done; Cur = $cur; Status = $s; LaneDone = $laneDone
            N = $n; Part = $part; Active = $active; Holds = $holds; Open = $(if ($null -ne $fg) { $fg.ContainsKey($pane) } else { $null })
            WaitUntil = $(if ($ps) { "$($ps.waitUntil)" }); WaitWhy = $(if ($ps) { "$($ps.waitWhy)" }); Since = $(if ($ps) { "$($ps.launchedAt)" })
            Branch = $(if (-not $isZ) { $p.Lanes[$l].Branch }); Started = $(if ($isZ) { [bool]($state -and $state.finalStarted) } else { $true }) }
    }
    if ($p.Admin) {
        try {
            $ad = Get-AdminDir $p
            $last = Get-ChildItem (Join-Path $ad 'results') -Filter '*.json' -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime | Select-Object -Last 1
            $lj = if ($last) { try { Get-Content $last.FullName -Raw | ConvertFrom-Json } catch { $null } } else { $null }
            $m.Admin = @{ Age = (Get-AdminAge $p); Queued = @(Get-ChildItem (Join-Path $ad 'jobs') -Filter '*.json' -File -ErrorAction SilentlyContinue).Count; Last = $lj }
        } catch { }
    }
    $script:Tui.Model = $m
}

function Get-LaneLabel($ln) {
    # The words after a lane's bar: what it is doing, in one short colored phrase.
    $c = $script:C
    if ($ln.Open -eq $false -and -not $ln.LaneDone) { return , @('not open', (Get-Sgr $c.Faint)) }
    if ($ln.Lane -eq 'Z' -and -not $ln.Started) { return , @('starts when every lane is done', (Get-Sgr $c.Faint)) }
    if ($ln.LaneDone -and -not $ln.Holds.Count -or ($ln.LaneDone -and $ln.Status -notmatch '^(HANDOFF|WORKING)')) { return , @('lane done', (Get-Sgr $c.Ok)) }
    if ($ln.Holds.Count) { return , @("$($ln.Cur) held: $($ln.Holds -join ', ') (Julian)", (Get-Sgr $c.Bad)) }
    if ($ln.WaitUntil) {
        $wu = [datetime]$ln.WaitUntil
        if ($wu -gt (Get-Date)) { return , @("$($ln.WaitWhy) · resumes $($wu.ToString('HH:mm')) (in $(Format-Span ($wu - (Get-Date))))", (Get-Sgr $c.Warn)) }
    }
    $s = $ln.Status
    if ($ln.LaneDone -or $s -match 'LANE-DONE') { return , @('lane done', (Get-Sgr $c.Ok)) }
    if ($s -match '^ASK') { return , @("asks Julian · $($ln.Cur)", (Get-Sgr $c.Ask)) }
    if ($s -match '^PAUSED') { return , @("paused · $($ln.Cur)", (Get-Sgr $c.Warn)) }
    if ($s -match '^HANDOFF\s+(\S+)') { return , @("hand-off → $($Matches[1])", (Get-Sgr $c.Info)) }
    if ($ln.Active) {
        $age = if ($ln.Since) { ' · ' + (Format-Span ((Get-Date) - [datetime]$ln.Since)) } else { '' }
        return , @("● $($ln.Cur)$age", (Get-Sgr (Get-LaneColor $ln.Lane) -Bold))
    }
    if ($s -and $s -ne '-') { return , @($s, (Get-Sgr $c.Dim)) }
    , @('idle', (Get-Sgr $c.Faint))
}

function Get-LogSegs([string]$line) {
    # "yyyy-MM-dd HH:mm:ss  <pane>  <text>" -> time dim, pane in its lane's color, the text by what it says.
    $c = $script:C
    if ($line -notmatch '^\d{4}-\d\d-\d\d (\d\d:\d\d:\d\d)  (.*)$') { return , @(, @($line, (Get-Sgr $c.Text))) }
    $t = $Matches[1]; $rest = $Matches[2]
    $segs = @(, @("$t ", (Get-Sgr $c.Faint)))
    $color = $c.Text
    if ($rest -match '^EVENT') { $color = $c.Warn }
    elseif ($rest -match '^ANSWER') { $color = $c.Ask }
    elseif ($rest -match '(?i)fail|error|died|hung|refused|not on dev') { $color = $c.Bad }
    elseif ($rest -match '(?i)passed|LANE-DONE|launched|lifted|STARTED') { $color = $c.Ok }
    elseif ($rest -match '(?i)usage limit|deferred|nudged|held|waits') { $color = $c.Dim }
    if ($rest -match "^($([regex]::Escape($p.Name))-(\w+))\s+(.*)$") {
        $lane = $Matches[2].ToUpper(); $lc = if ($lane -eq 'MANAGER' -or $lane -eq 'SUPER') { $c.Dim } else { Get-LaneColor $lane }
        $segs += , @(('{0,-11} ' -f $Matches[1]), (Get-Sgr $lc -Bold)); $rest = $Matches[3]
    }
    $segs += , @($rest, (Get-Sgr $color)); , $segs
}

function Get-Cut([object[]]$segs, [int]$w) {
    # the segments cut to $w visible characters (like Out-Row), and how many it used
    $out = @(); $left = $w
    foreach ($s in $segs) {
        if ($left -le 0) { break }
        $t = "$($s[0])"; if ($t.Length -gt $left) { $t = $t.Substring(0, [math]::Max(0, $left - 1)) + '…' }
        $out += , @($t, $s[1]); $left -= $t.Length
    }
    @{ Segs = $out; Len = ($w - $left) }
}
function Join-Cols([object[]]$l, [int]$lw, [object[]]$r, [int]$rw, [int]$w) {
    $a = Get-Cut $l $lw; $b = Get-Cut $r $rw
    $segs = @($a.Segs) + @(, @((' ' * ($lw - $a.Len)), '')) + @(, @(' │ ', (Get-Sgr $script:C.Faint))) + @($b.Segs)
    Out-Row $segs $w
}
function Get-TuiWideBody([int]$w, [int]$h) {
    # The rows under the header, h-1 of them: the left column is the plan bar, a bar per lane, the admin runner and what waits for
    # Julian; the right column is the log (scrollable like the tall layout).
    $c = $script:C; $m = $script:Tui.Model
    $L = [math]::Min(104, [math]::Max(84, [int]($w * 0.42))); $logW = $w - $L - 3      # not $R: PowerShell variables are case-insensitive and $r holds a row
    $lanes = if ($m) { @($m.Lanes) } else { @() }
    $left = [System.Collections.Generic.List[object]]::new()
    $left.Add(@(@(' progress ', (Get-Sgr $c.Dim)), @(('─' * [math]::Max(0, $L - 10)), (Get-Sgr $c.Faint))))
    $total = 0; $sum = 0.0
    foreach ($ln in $lanes) { $total += @($ln.Units).Count; $sum += $ln.N + 0.5 * $ln.Part }
    $frac = if ($total) { $sum / $total } else { 0 }
    $barW = [math]::Max(8, [math]::Min(36, $L - 9 - 7 - 34))
    $pr = @(@(' ', ''), @((("$($p.Name)".ToUpper().PadRight(9)).Substring(0, 9)), (Get-Sgr $c.Text -Bold)))
    $pr += Get-Bar $frac 0 $barW $c.Ok
    $pr += , @((' {0,3}%' -f [int][math]::Floor($frac * 100)), (Get-Sgr $c.Text -Bold))
    $pr += , @("  $([math]::Floor($sum))/$total units", (Get-Sgr $c.Dim))
    $active = @($lanes | Where-Object { $_.Active }).Count
    if ($active) { $pr += , @(" · $active working", (Get-Sgr $c.Dim)) }
    $left.Add($pr)
    foreach ($ln in $lanes) {
        $col = Get-LaneColor $ln.Lane; $n = @($ln.Units).Count
        $label = if ($ln.Lane -eq 'Z') { 'Z final' } else { "$($ln.Lane) $(($ln.Branch -split '-')[-1])" }
        $r = @(@(' ', ''), @(('{0,-9}' -f $label), (Get-Sgr $col -Bold)))
        $r += Get-Bar ($ln.N / [math]::Max(1, $n)) ($ln.Part / [math]::Max(1, $n)) $barW $col
        $r += , @((' {0,2}/{1,-2} ' -f $ln.N, $n), (Get-Sgr $c.Dim))
        $r += , (Get-LaneLabel $ln)
        $left.Add($r)
    }
    if ($p.Admin) {
        $a = if ($m) { $m.Admin } else { $null }
        $r = @(@(' ', ''), @(('{0,-9}' -f 'admin'), (Get-Sgr $c.Admin -Bold)))
        if (-not $a) { $r += , @('?', (Get-Sgr $c.Faint)) }
        else {
            $upA = $a.Age -lt 60
            $r += , @($(if ($upA) { '● runner up' } else { '○ runner down' }), (Get-Sgr $(if ($upA) { $c.Ok } elseif ($a.Queued) { $c.Bad } else { $c.Faint })))
            $r += , @(" · $($a.Queued) queued", (Get-Sgr $(if ($a.Queued) { $c.Warn } else { $c.Dim })))
            if ($a.Last) { $lt = if ($a.Last.refused) { 'refused' } else { "exit $($a.Last.exit)" }; $r += , @(" · last $lt", (Get-Sgr $(if ($a.Last.refused -or $a.Last.exit) { $c.Bad } else { $c.Dim }))) }
        }
        $left.Add($r)
    }
    $left.Add(@(@(' waiting ', (Get-Sgr $c.Dim)), @(('─' * [math]::Max(0, $L - 9)), (Get-Sgr $c.Faint))))
    $evs = if ($m -and $m.EventList) { @($m.EventList) } else { @() }
    if (-not $evs.Count) { $left.Add(@(, @(' nothing is waiting for Julian or the manager', (Get-Sgr $c.Faint)))) }
    foreach ($ev in $evs) {
        $ask = @('question', 'decide', 'review', 'run', 'permission') -contains $ev.kind
        $left.Add(@(@(' ● ', (Get-Sgr $(if ($ask) { $c.Ask } else { $c.Warn }) -Bold)), @("$($ev.kind) ", (Get-Sgr $(if ($ask) { $c.Ask } else { $c.Warn }))), @("$($ev.pane) ", (Get-Sgr $c.Dim)), @("$($ev.text)", (Get-Sgr $c.Text))))
    }
    # the log, right
    $logH = [math]::Max(1, $h - 2)
    $script:Tui.LogH = $logH
    $lines = $script:Tui.Lines
    $maxScroll = [math]::Max(0, $lines.Count - $logH)
    if ($script:Tui.Scroll -gt $maxScroll) { $script:Tui.Scroll = $maxScroll }
    # Rows are built by assignment, never by an if-expression: that unrolls a one-segment row into its characters.
    $tl = [System.Collections.Generic.List[object]]::new()
    $tl.Add(@(' log ', (Get-Sgr $c.Dim)))
    $used = 5
    if ($script:Tui.Scroll -gt 0) { $hint = "↑ $($script:Tui.Scroll) back · End follows "; $tl.Add(@($hint, (Get-Sgr $c.Warn))); $used += $hint.Length }
    $tl.Add(@(('─' * [math]::Max(0, $logW - $used)), (Get-Sgr $c.Faint)))
    $title = $tl.ToArray()
    $from = [math]::Max(0, $lines.Count - $logH - $script:Tui.Scroll)
    $out = [System.Collections.Generic.List[string]]::new()
    for ($i = 0; $i -lt ($h - 1); $i++) {
        $lseg = @(); if ($i -lt $left.Count) { $lseg = $left[$i] }
        $rseg = @()
        if ($i -eq 0) { $rseg = $title }
        else { $k = $from + $i - 1; if ($k -lt $lines.Count) { $rseg = @(, @(' ', '')) + (Get-LogSegs $lines[$k]) } }
        $out.Add((Join-Cols $lseg $L $rseg $logW $w))
    }
    $out
}

function Get-TuiFrame([int]$w, [int]$h) {
    $c = $script:C; $m = $script:Tui.Model; $rows = [System.Collections.Generic.List[string]]::new()
    $hd = Get-Sgr $c.Text $c.Head
    # Header.
    $up = Format-Span ((Get-Date) - $script:Tui.Started)
    $next = [math]::Max(0, [int]($script:Tui.NextPoll - (Get-Date)).TotalSeconds)
    $hdr = @(@(' ◆ ', (Get-Sgr (Get-LaneColor $p.LaneOrder[0]) $c.Head -Bold)), @("$($p.Title) supervisor", (Get-Sgr $c.Text $c.Head -Bold)),
        @("   up $up · next poll ${next}s", (Get-Sgr $c.Dim $c.Head)))
    if ($m) {
        if ($null -ne $m.Free) { $hdr += , @(" · $($m.Free) GB free", (Get-Sgr $(if ($m.Free -lt $p.MinFreeGB) { $c.Warn } else { $c.Dim }) $c.Head)) }
        $hdr += , @(" · ", (Get-Sgr $c.Dim $c.Head))
        $hdr += , @($(if ($m.Asks) { "$($m.Asks) for Julian" } else { 'nothing for Julian' }), (Get-Sgr $(if ($m.Asks) { $c.Ask } else { $c.Dim }) $c.Head))
        if ($m.Events -gt $m.Asks) { $hdr += , @(" · $($m.Events - $m.Asks) for the manager", (Get-Sgr $c.Warn $c.Head)) }
    }
    $rows.Add((Out-Row $hdr $w $c.Head))

    # A wide terminal (Astera's bottom panel on an ultra-wide screen is ~230 columns by ~17 rows): lanes on the left, the log on the right.
    if ($w -ge 140) {
        foreach ($r in (Get-TuiWideBody $w $h)) { $rows.Add($r) }
        $e = $script:Tui.Esc
        return "$e[H" + (($rows | Select-Object -First $h) -join "`r`n") + "$e[0m"
    }

    # Bottom panel height: its title, the plan bar, one row per lane (+ final), the admin lane.
    $lanes = if ($m) { @($m.Lanes) } else { @() }
    $panel = 2 + $lanes.Count + $(if ($p.Admin) { 1 } else { 0 })
    $logH = [math]::Max(1, $h - 1 - 1 - $panel)
    $lines = $script:Tui.Lines
    $script:Tui.LogH = $logH
    $maxScroll = [math]::Max(0, $lines.Count - $logH)
    if ($script:Tui.Scroll -gt $maxScroll) { $script:Tui.Scroll = $maxScroll }
    $title = @(, @(' log ', (Get-Sgr $c.Dim)))          # by assignment: an if-expression would unroll the one-segment row into its characters
    if ($script:Tui.Scroll -gt 0) { $title = @(@(' log ', (Get-Sgr $c.Dim)), @("↑ $($script:Tui.Scroll) lines back · End follows again ", (Get-Sgr $c.Warn))) }
    $rows.Add((Out-Row ($title + @(, @(('─' * $w), (Get-Sgr $c.Faint)))) $w))
    $from = [math]::Max(0, $lines.Count - $logH - $script:Tui.Scroll)
    for ($i = 0; $i -lt $logH; $i++) {
        $k = $from + $i
        $rows.Add($(if ($k -lt $lines.Count) { Out-Row (@(, @(' ', '')) + (Get-LogSegs $lines[$k])) $w } else { Out-Row @() $w }))
    }

    # Progress panel.
    $rows.Add((Out-Row @(@(' progress ', (Get-Sgr $c.Dim)), @(('─' * $w), (Get-Sgr $c.Faint))) $w))
    $total = 0; $sum = 0.0
    foreach ($ln in $lanes) { $total += @($ln.Units).Count; $sum += $ln.N + 0.5 * $ln.Part }
    $frac = if ($total) { $sum / $total } else { 0 }
    $nameW = 10; $countW = 7
    $barW = [math]::Max(10, [math]::Min(48, $w - $nameW - $countW - 30))
    $plan = @(@(' ', ''), @(('{0,-9}' -f $p.Title), (Get-Sgr $c.Text -Bold)))
    $plan += Get-Bar ($sum / [math]::Max(1, $total)) 0 $barW $c.Ok
    $plan += , @((' {0,3}%' -f [int][math]::Floor($frac * 100)), (Get-Sgr $c.Text -Bold))
    $plan += , @("  $([math]::Floor($sum))/$total units", (Get-Sgr $c.Dim))
    $active = @($lanes | Where-Object { $_.Active }).Count
    $plan += , @($(if ($active) { " · $active working" } else { '' }), (Get-Sgr $c.Dim))
    $rows.Add((Out-Row $plan $w))
    foreach ($ln in $lanes) {
        $col = Get-LaneColor $ln.Lane
        $n = @($ln.Units).Count
        $label = if ($ln.Lane -eq 'Z') { 'Z final' } else { "$($ln.Lane) $(($ln.Branch -split '-')[-1])" }
        $r = @(@(' ', ''), @(('{0,-9}' -f $label), (Get-Sgr $col -Bold)))
        $r += Get-Bar ($ln.N / [math]::Max(1, $n)) ($ln.Part / [math]::Max(1, $n)) $barW $col
        $r += , @((' {0,2}/{1,-2} ' -f $ln.N, $n), (Get-Sgr $c.Dim))
        $r += , (Get-LaneLabel $ln)
        # Unit chips when there is room: ✓ done, ● current, · to do.
        $chips = @()
        foreach ($u in $ln.Units) {
            if ($ln.Active -and $u -eq $ln.Cur) { $chips += , @(" ●$u", (Get-Sgr $col -Bold)) }
            elseif ($ln.Done -contains $u) { $chips += , @(" ✓$u", (Get-Sgr $c.Faint)) }
            else { $chips += , @(" ·$u", (Get-Sgr $c.Dim)) }
        }
        $used = 1 + 9 + $barW + 7 + "$((Get-LaneLabel $ln)[0])".Length
        $chipLen = ($chips | ForEach-Object { "$($_[0])".Length } | Measure-Object -Sum).Sum
        if ($w - $used - 3 -ge $chipLen) { $r += , @((' ' * ($w - $used - $chipLen - 1)), ''); $r += $chips }
        $rows.Add((Out-Row $r $w))
    }
    if ($p.Admin) {
        $a = if ($m) { $m.Admin } else { $null }
        $r = @(@(' ', ''), @(('{0,-9}' -f 'admin'), (Get-Sgr $c.Admin -Bold)))
        if (-not $a) { $r += , @('?', (Get-Sgr $c.Faint)) }
        else {
            $upA = $a.Age -lt 60
            $r += , @($(if ($upA) { '● elevated runner up' } else { '○ runner down (Julian starts it: UAC)' }), (Get-Sgr $(if ($upA) { $c.Ok } elseif ($a.Queued) { $c.Bad } else { $c.Faint })))
            $r += , @(" · $($a.Queued) queued", (Get-Sgr $(if ($a.Queued) { $c.Warn } else { $c.Dim })))
            if ($a.Last) {
                $lt = if ($a.Last.refused) { "refused" } else { "exit $($a.Last.exit)" }
                $r += , @(" · last $($a.Last.job) $lt", (Get-Sgr $(if ($a.Last.refused -or $a.Last.exit) { $c.Bad } else { $c.Dim })))
            }
        }
        $rows.Add((Out-Row $r $w))
    }
    $e = $script:Tui.Esc
    "$e[H" + (($rows | Select-Object -First $h) -join "`r`n") + "$e[0m"
}

function Show-Tui {
    if (-not $script:Tui.On) { return }
    try {
        $w = [Console]::WindowWidth; $h = [Console]::WindowHeight
        if ($w -lt 30 -or $h -lt 8) { return }
        [Console]::Out.Write((Get-TuiFrame ($w - 1) $h)); [Console]::Out.Flush()
        $script:Tui.Fails = 0
    } catch {
        $script:Tui.Fails++
        if ($script:Tui.Fails -ge 3) { Stop-Tui; Write-Host "TUI off after 3 failed frames: $($_.Exception.Message)" }
    }
}
function Start-Tui {
    [Console]::OutputEncoding = [Text.Encoding]::UTF8
    $e = $script:Tui.Esc
    if (Test-Path $p.Log) { foreach ($l in (Get-Content $p.Log -Tail 1000 -Encoding utf8)) { $script:Tui.Lines.Add($l) } }
    Set-LogSink { param($line)
        $script:Tui.Lines.Add($line)
        if ($script:Tui.Scroll -gt 0) { $script:Tui.Scroll++ }          # scrolled back: the view stays put
        if ($script:Tui.Lines.Count -gt 2000) { $script:Tui.Lines.RemoveRange(0, 500) }
        if (-not $script:Tui.On) { Write-Host $line } }
    [Console]::Out.Write("$e[?1049h$e[?25l$e[?1007h$e[2J"); $script:Tui.On = $true
}
function Stop-Tui {
    if (-not $script:Tui.On) { return }
    $script:Tui.On = $false
    $e = $script:Tui.Esc
    [Console]::Out.Write("$e[0m$e[?1007l$e[?25h$e[?1049l")
    # Leave the last lines readable in the pane (super.ps1 reports a dead supervisor's bottom to Julian).
    $script:Tui.Lines | Select-Object -Last 12 | ForEach-Object { Write-Host $_ }
}
function Read-TuiKeys {
    # $true when a key moved the log. Wheel notches arrive as Up/Down (usually 3 per notch).
    $moved = $false
    try {
        while ([Console]::KeyAvailable) {
            $k = [Console]::ReadKey($true)
            $page = [math]::Max(1, $script:Tui.LogH - 1)
            switch ($k.Key) {
                'UpArrow' { $script:Tui.Scroll += 1 }
                'DownArrow' { $script:Tui.Scroll -= 1 }
                'PageUp' { $script:Tui.Scroll += $page }
                'PageDown' { $script:Tui.Scroll -= $page }
                'Home' { $script:Tui.Scroll = $script:Tui.Lines.Count }
                'End' { $script:Tui.Scroll = 0 }
                default { continue }
            }
            $moved = $true
        }
    } catch { }                                                     # no console input (redirected): no scrolling
    if ($script:Tui.Scroll -lt 0) { $script:Tui.Scroll = 0 }
    $moved
}
function Wait-Tui([int]$seconds) {
    # The poll's sleep: redraw every second (timers, resizes) and at once when the log is scrolled.
    $script:Tui.NextPoll = (Get-Date).AddSeconds($seconds)
    if (-not $script:Tui.On) { Start-Sleep -Seconds $seconds; return }
    $drawn = [datetime]::MinValue
    while ((Get-Date) -lt $script:Tui.NextPoll) {
        if ((Read-TuiKeys) -or ((Get-Date) - $drawn).TotalMilliseconds -ge 1000) { Show-Tui; $drawn = Get-Date }
        Start-Sleep -Milliseconds 50
    }
}
