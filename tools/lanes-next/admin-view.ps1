# The admin lane's view: shows the hidden elevated runner (admin.ps1). Under ordo it runs in the pane <plan>-admin, under Astera
# start-all.ps1 opens it in an ordinary pwsh window (the title is <plan>-admin either way). It needs neither ordo nor Astera.
# Never elevated, runs nothing itself. Redraws every second: the runner's state, the queue, the running job's live
# output (or the last job's), and the runner's log.
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\admin-view.ps1 -Plan tools\y3\plan.psd1
# Keys: S start the runner (UAC prompt on this PC)   X stop it   V start it visible instead (to watch it directly)
param([Parameter(Mandatory)][string]$Plan, [switch]$Render, [int]$Width = 0, [int]$Height = 0)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
. (Join-Path $PSScriptRoot 'tui.ps1')                       # Get-Sgr, Out-Row, the palette
if (-not $p.Admin) { Write-Host "$($p.PlanFile) has no Admin block (no admin lane)."; exit 1 }
$dir = Get-AdminDir $p
$c = $script:C; $e = [char]27; $note = ''; $noteAt = [datetime]::MinValue

function Get-Tail([string]$file, [int]$n) {
    if (-not $file -or -not (Test-Path $file)) { return @() }
    try { @(Get-Content $file -Tail $n -Encoding utf8 -ErrorAction Stop) } catch { @() }   # the runner may be writing it
}
function Get-AdminFrame([int]$w, [int]$h) {
    $rows = [System.Collections.Generic.List[string]]::new()
    $age = Get-AdminAge $p
    $up = $age -lt 60
    $queued = @(Get-ChildItem (Join-Path $dir 'jobs') -Filter '*.json' -File -ErrorAction SilentlyContinue)
    $cur = $null; if (Test-Path (Join-Path $dir 'current.json')) { $cur = try { Get-Content (Join-Path $dir 'current.json') -Raw | ConvertFrom-Json } catch { $null } }
    $last = Get-ChildItem (Join-Path $dir 'results') -Filter '*.json' -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime | Select-Object -Last 1
    $lj = if ($last) { try { Get-Content $last.FullName -Raw | ConvertFrom-Json } catch { $null } } else { $null }

    $hdr = @(@(' ◆ ', (Get-Sgr $c.Admin $c.Head -Bold)), @("$($p.Title) admin lane", (Get-Sgr $c.Text $c.Head -Bold)))
    $hdr += , @($(if ($up) { '   ● elevated runner up' } else { '   ○ runner down' }), (Get-Sgr $(if ($up) { $c.Ok } elseif ($queued.Count) { $c.Bad } else { $c.Dim }) $c.Head))
    $hdr += , @(" · $($queued.Count) queued", (Get-Sgr $(if ($queued.Count) { $c.Warn } else { $c.Dim }) $c.Head))
    $rows.Add((Out-Row $hdr $w $c.Head))
    $keys = if ($up) { ' X stop the runner' } else { ' S start the runner (UAC on this PC) · V start it visible' }
    $rows.Add((Out-Row @(@($keys, (Get-Sgr $c.Dim)), @($(if ($note -and ((Get-Date) - $noteAt).TotalSeconds -lt 20) { "   $note" } else { '' }), (Get-Sgr $c.Warn))) $w))

    # The job: running (live output) or the last one.
    $body = $h - 2 - 1 - 7                                   # header, keys, job title, log block
    if ($cur) {
        $t = [int]((Get-Date) - [datetime]$cur.started).TotalSeconds
        $rows.Add((Out-Row @(@(' running ', (Get-Sgr $c.Info -Bold)), @("$($cur.job) · $($cur.what) · from $($cur.from) · ${t}s ", (Get-Sgr $c.Text)), @(('─' * $w), (Get-Sgr $c.Faint))) $w))
        $out = @(Get-Tail $cur.log $body)
    } elseif ($lj) {
        $res = if ($lj.refused) { "refused: $($lj.refused)" } else { "exit $($lj.exit) in $($lj.seconds)s" }
        $rows.Add((Out-Row @(@(' last job ', (Get-Sgr $c.Dim -Bold)), @("$($lj.job) · $($lj.what) · ", (Get-Sgr $c.Text)), @("$res ", (Get-Sgr $(if ($lj.refused -or $lj.exit) { $c.Bad } else { $c.Ok }))), @(('─' * $w), (Get-Sgr $c.Faint))) $w))
        $out = @(Get-Tail "$($lj.log)" $body)
    } else {
        $rows.Add((Out-Row @(@(' no job yet ', (Get-Sgr $c.Dim)), @(('─' * $w), (Get-Sgr $c.Faint))) $w))
        $out = @()
    }
    for ($i = 0; $i -lt $body; $i++) { $rows.Add($(if ($i -lt $out.Count) { Out-Row @(, @(" $($out[$i] -replace "$e\[[0-9;?]*[A-Za-z]", '')", (Get-Sgr $c.Text))) $w } else { Out-Row @() $w })) }

    $rows.Add((Out-Row @(@(' runner log ', (Get-Sgr $c.Dim)), @(('─' * $w), (Get-Sgr $c.Faint))) $w))
    $log = @(Get-Tail (Join-Path $dir 'admin.log') 6)
    for ($i = 0; $i -lt 6; $i++) {
        $l = if ($i -lt $log.Count) { $log[$i] } else { '' }
        $col = if ($l -match 'refused|exit [1-9-]|timed out') { $c.Bad } elseif ($l -match 'exit 0') { $c.Ok } elseif ($l -match ' run ') { $c.Info } else { $c.Dim }
        $rows.Add((Out-Row @(, @(" $($l -replace '^\d{4}-\d\d-\d\d ', '')", (Get-Sgr $col))) $w))
    }
    "$e[H" + (($rows | Select-Object -First $h) -join "`r`n") + "$e[0m"
}

if ($Render) {
    $w = if ($Width) { $Width } else { 100 }; $h = if ($Height) { $Height } else { 24 }
    [Console]::OutputEncoding = [Text.Encoding]::UTF8
    [Console]::Out.Write(((Get-AdminFrame $w $h) -replace "^$e\[H", '') + "`n"); exit 0
}

[Console]::OutputEncoding = [Text.Encoding]::UTF8
$Host.UI.RawUI.WindowTitle = Get-PaneName $p 'admin'
[Console]::Out.Write("$e[?1049h$e[?25l$e[2J")
try {
    while ($true) {
        try {
            while ([Console]::KeyAvailable) {
                $k = [Console]::ReadKey($true)
                switch ("$($k.KeyChar)".ToUpper()) {
                    'S' { try { Start-AdminRunner $p; $note = 'start sent: answer the UAC prompt' } catch { $note = "not started: $($_.Exception.Message)" }; $noteAt = Get-Date }
                    'V' { try { Start-AdminRunner $p -Visible; $note = 'start sent (visible window): answer the UAC prompt' } catch { $note = "not started: $($_.Exception.Message)" }; $noteAt = Get-Date }
                    'X' { Stop-AdminRunner $p; $note = 'stop sent: the runner ends after its current job'; $noteAt = Get-Date }
                }
            }
        } catch { }
        try { $w = [Console]::WindowWidth - 1; $h = [Console]::WindowHeight; if ($w -ge 30 -and $h -ge 12) { [Console]::Out.Write((Get-AdminFrame $w $h)); [Console]::Out.Flush() } } catch { }
        Start-Sleep -Milliseconds 1000
    }
} finally { [Console]::Out.Write("$e[0m$e[?25h$e[?1049l") }
