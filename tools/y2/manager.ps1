# Y2 session manager: a plain loop, no model. Run inside the ordo pane "y2-manager".
# When a lane sets `ordo status "HANDOFF <unit>"`, it exits that lane's claude and starts the next unit.
# When a lane needs Julian (`ordo status "ASK <question>"`, or a permission prompt is visible in its pane),
# the question is written to $questions and the script exits with code 3 so the manager relays it to Julian
# (chat question + phone alert). The manager restarts the script after relaying; questions already pending at
# start are treated as relayed, and HANDOFF statuses already present at start are not acted on again.
# Replaces the Haiku manager, which kept ending its turn with "waiting for the next event" text.
$ErrorActionPreference = 'Continue'
if (-not $env:ORDO_SESSION -and -not $env:ORDO_PANE) { throw 'Run this inside the ordo pane y2-manager.' }
$repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
$launch = Join-Path $repo 'tools\y2\launch-lane.ps1'
$log = 'X:\disk-atlas-testing\y2-manager.log'
$questions = 'X:\disk-atlas-testing\y2-questions.txt'
$lanes = 'H', 'T', 'D', 'L', 'B', 'U'
$skip = @()      # lanes already finished in an earlier run: not waited for before unit Z (edit when resuming)
$handled = @{}      # pane -> the HANDOFF text already acted on (cleared once the status changes)
$asked = @{}        # pane|question -> true once it has been written to $questions
$done = @{}
$zStarted = $false

function Write-Log($m) {
    $line = "{0}  {1}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $m
    Add-Content -Path $log -Value $line
    Write-Host $line
}
function Get-Statuses {
    $raw = (& ordo status 2>&1 | Out-String) -replace '\x1b\[[0-9;]*[A-Za-z]', ''
    $res = @{}
    foreach ($l in ($raw -split "`r?`n")) {
        foreach ($lane in $lanes) {
            $pane = "y2-$($lane.ToLower())"
            if ($l -match "(^|[^\w-])$pane([^\w-]|$)") {
                if ($l -match 'HANDOFF\s+([HTDLBUZ]\d?)') { $res[$pane] = "HANDOFF $($Matches[1])" }
                elseif ($l -match 'LANE-DONE') { $res[$pane] = 'LANE-DONE' }
                elseif ($l -match 'ASK\s*(.*)') { $res[$pane] = 'ASK ' + $Matches[1].Trim() }
                elseif ($l -match 'WORKING') { $res[$pane] = 'WORKING' }
            }
        }
    }
    $res
}
function Get-PromptText($pane) {
    # A permission or confirmation prompt visible at the bottom of a lane pane, or $null.
    $out = (& ordo read $pane --lines 8 2>&1 | Out-String) -replace '\x1b\[[0-9;]*[A-Za-z]', ''
    if ($out -match '(Do you want to[^\r\n]*|\(y/n\)[^\r\n]*|Allow once[^\r\n]*|Press Enter to continue[^\r\n]*|Would you like to[^\r\n]*)') { return $Matches[1].Trim() }
    $null
}
function Get-Pending($st) {
    # Every lane that currently needs Julian: its ASK text, or a visible prompt while WORKING.
    $found = @()
    foreach ($lane in $lanes) {
        $pane = "y2-$($lane.ToLower())"
        $s = $st[$pane]; $text = $null
        if ($s -like 'ASK*') { $text = $s.Substring(3).Trim(); if (-not $text) { $text = '(lane asked, no text)' } }
        elseif ($s -eq 'WORKING') { $text = Get-PromptText $pane }
        if ($text) { $found += [pscustomobject]@{ Pane = $pane; Text = $text; Key = "$pane|$text" } }
    }
    ,$found
}
function Restart-Pane($pane, $lane, $unit) {
    & ordo send $pane '/exit' | Out-Null
    for ($try = 0; $try -lt 2; $try++) {
        for ($i = 0; $i -lt 6; $i++) {
            Start-Sleep -Seconds 10
            $out = ((& ordo read $pane --lines 4 2>&1 | Out-String) -replace '\x1b\[[0-9;]*[A-Za-z]', '').TrimEnd()
            $last = ($out -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 1)
            if ($last -match '^PS .*>\s*$') { break }
        }
        if ($last -match '^PS .*>\s*$') { break }
        & ordo send $pane '/exit' | Out-Null
    }
    & ordo send $pane "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Lane $lane -Unit $unit" | Out-Null
    Write-Log "$pane  $unit launched (prompt seen: $($last -match '^PS .*>\s*$'))"
}

Write-Log 'manager started'
# Startup: what is already pending or handed off has been seen before, so do not act on it again.
$boot = Get-Statuses
foreach ($pane in $boot.Keys) { if ($boot[$pane] -like 'HANDOFF *') { $handled[$pane] = $boot[$pane] } }
foreach ($p in (Get-Pending $boot)) { $asked[$p.Key] = $true; Write-Log "already pending at start (not re-raised): $($p.Pane): $($p.Text)" }

while ($true) {
    $st = Get-Statuses
    foreach ($pane in @($handled.Keys)) { if ($st[$pane] -ne $handled[$pane]) { $handled.Remove($pane) } }
    foreach ($pane in $st.Keys) {
        $s = $st[$pane]
        if ($s -like 'HANDOFF *' -and -not $handled.ContainsKey($pane)) {
            $unit = $s.Substring(8).Trim()
            $handled[$pane] = $s
            Restart-Pane $pane $unit.Substring(0, 1) $unit
        } elseif ($s -eq 'LANE-DONE' -and -not $done.ContainsKey($pane)) {
            $done[$pane] = $true
            # A finished lane is cleared and left empty, so Julian can see at a glance that it is done.
            Start-Sleep -Seconds 15
            & ordo send $pane '/clear' | Out-Null
            Write-Log "$pane  LANE-DONE, cleared"
        }
    }
    # Lanes that need Julian: one line per item in the queue file, then exit so the manager relays them.
    $new = @(Get-Pending $st | Where-Object { -not $asked.ContainsKey($_.Key) })
    if ($new.Count -gt 0) {
        foreach ($q in $new) {
            $asked[$q.Key] = $true
            Add-Content -Path $questions -Value ("{0}  {1}  {2}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $q.Pane, $q.Text)
            Write-Log "QUESTION $($q.Pane): $($q.Text)"
        }
        Write-Log "exit 3: $($new.Count) question(s) for Julian in $questions"
        exit 3
    }
    if (-not $zStarted -and (($lanes | Where-Object { $skip -notcontains $_ }) | Where-Object { $st["y2-$($_.ToLower())"] -ne 'LANE-DONE' }).Count -eq 0) {
        $zStarted = $true
        Restart-Pane 'y2-h' 'Z' 'Z'      # Z runs in the pane that was cleared last; any lane pane works
    }
    Start-Sleep -Seconds 20
}
