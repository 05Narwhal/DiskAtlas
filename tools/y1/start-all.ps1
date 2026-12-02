# Run once, inside the ordo pane "y1-manager" (made by: ordo new --name y1-manager --cwd <repo>).
# Opens a pane per lane, starts each lane's unit, then turns this pane into the Haiku manager (which runs manager.ps1 in the background).
# Resume after a stop:  .\start-all.ps1     (defaults = where the 2026-11-28 run stopped; F is done)
# Only some lanes:      .\start-all.ps1 -Units W2,U3     (comma list, no spaces; lane = first letter)
# Fresh run:            .\start-all.ps1 -Units S1,T1,W1,F1,V1,U1
param([string[]]$Units = @('S2', 'T1', 'W2', 'V2', 'U3'))
$ErrorActionPreference = 'Stop'
if (-not $env:ORDO_PANE) { throw 'Run this inside the ordo pane y1-manager (ORDO_PANE is not set).' }
$repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
$launch = Join-Path $repo 'tools\y1\launch-lane.ps1'

$map = @{}
foreach ($u in ($Units -join ',' -split '[,\s]+')) {
    if ($u) { $map[$u.Substring(0, 1).ToUpper()] = $u.ToUpper() }
}

foreach ($lane in 'S', 'T', 'W', 'F', 'V', 'U') {
    if (-not $map.ContainsKey($lane)) { continue }
    $pane = "y1-$($lane.ToLower())"
    # A spawn can time out (25 s) while ordo re-tiles; retry until the pane exists.
    for ($try = 0; $try -lt 4; $try++) {
        if (-not ((ordo agents 2>&1 | Out-String) -match [regex]::Escape($pane))) {
            ordo spawn --name $pane --cwd $repo
            Start-Sleep -Seconds 4
        }
        if ((ordo agents 2>&1 | Out-String) -match [regex]::Escape($pane)) { break }
    }
    ordo send $pane "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Lane $lane -Unit $($map[$lane])"
    Start-Sleep -Seconds 20       # stagger the first builds
}

New-Item -ItemType File -Force X:\disk-atlas-testing\y1-manager.log | Out-Null
& $launch -Lane M
