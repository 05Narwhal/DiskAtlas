# Y1 session manager: a plain loop, no model. Run inside the ordo pane "y1-manager".
# When a lane sets `ordo status "HANDOFF <unit>"`, it exits that lane's claude and starts the next unit.
# Replaces the Haiku manager, which kept ending its turn with "waiting for the next event" text.
$ErrorActionPreference = 'Continue'
if (-not $env:ORDO_SESSION -and -not $env:ORDO_PANE) { throw 'Run this inside the ordo pane y1-manager.' }
$repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
$launch = Join-Path $repo 'tools\y1\launch-lane.ps1'
$log = 'X:\disk-atlas-testing\y1-manager.log'
$lanes = 'S', 'T', 'W', 'F', 'V', 'U'
$skip = @('F')      # lanes already finished in an earlier run: not waited for before unit Z (edit when resuming)
$handled = @{}      # pane -> the HANDOFF text already acted on (cleared once the status changes)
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
            $pane = "y1-$($lane.ToLower())"
            if ($l -match "(^|[^\w-])$pane([^\w-]|$)") {
                if ($l -match 'HANDOFF\s+([STWFVUZ]\d?)') { $res[$pane] = "HANDOFF $($Matches[1])" }
                elseif ($l -match 'LANE-DONE') { $res[$pane] = 'LANE-DONE' }
                elseif ($l -match 'ASK') { $res[$pane] = 'ASK' }
                elseif ($l -match 'WORKING') { $res[$pane] = 'WORKING' }
            }
        }
    }
    $res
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
    if (-not $zStarted -and (($lanes | Where-Object { $skip -notcontains $_ }) | Where-Object { $st["y1-$($_.ToLower())"] -ne 'LANE-DONE' }).Count -eq 0) {
        $zStarted = $true
        Restart-Pane 'y1-s' 'Z' 'Z'      # Z runs in the pane that was cleared last; any lane pane works
    }
    Start-Sleep -Seconds 20
}
