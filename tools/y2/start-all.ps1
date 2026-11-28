# Run once, inside the ordo pane "y2-manager" (made by: ordo new --name y2-manager --cwd <repo>).
# Opens a pane per lane, starts each lane's unit, then turns this pane into the Haiku manager (which runs manager.ps1 in the background).
# Fresh run:            .\start-all.ps1     (defaults = each lane's first unit)
# Resume / some lanes:  .\start-all.ps1 -Units T2,U3     (comma list, no spaces; lane = first letter)
param([string[]]$Units = @('H2', 'T1', 'D1', 'L1', 'B1', 'U1'))
$ErrorActionPreference = 'Stop'
if (-not $env:ORDO_PANE) { throw 'Run this inside the ordo pane y2-manager (ORDO_PANE is not set).' }
$repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
$launch = Join-Path $repo 'tools\y2\launch-lane.ps1'

$map = @{}
foreach ($u in ($Units -join ',' -split '[,\s]+')) {
    if ($u) { $map[$u.Substring(0, 1).ToUpper()] = $u.ToUpper() }
}

foreach ($lane in 'H', 'T', 'D', 'L', 'B', 'U') {
    if (-not $map.ContainsKey($lane)) { continue }
    $pane = "y2-$($lane.ToLower())"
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

New-Item -ItemType File -Force X:\disk-atlas-testing\y2-manager.log | Out-Null
& $launch -Lane M
