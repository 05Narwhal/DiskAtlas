# Run once, inside the ordo pane "y1-manager" (made by: ordo new --name y1-manager --cwd <repo>).
# Opens the six lane panes, starts lane S first, the others after it, then turns this pane into the Haiku manager.
$ErrorActionPreference = 'Stop'
if (-not $env:ORDO_PANE) { throw 'Run this inside the ordo pane y1-manager (ORDO_PANE is not set).' }
$repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
$launch = Join-Path $repo 'tools\y1\launch-lane.ps1'
$first = @{ S = 'S1'; T = 'T1'; W = 'W1'; F = 'F1'; V = 'V1'; U = 'U1' }

foreach ($lane in 'S', 'T', 'W', 'F', 'V', 'U') {
    $pane = "y1-$($lane.ToLower())"
    ordo spawn --name $pane --cwd $repo
    Start-Sleep -Seconds 4            # let the pane's shell come up
    ordo send $pane "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Lane $lane -Unit $($first[$lane])"
    # Lane S gets a head start; the others follow 20 s apart so their first builds don't all start at once.
    Start-Sleep -Seconds ($(if ($lane -eq 'S') { 90 } else { 20 }))
}

New-Item -ItemType File -Force X:\disk-atlas-testing\y1-manager.log | Out-Null
& $launch -Lane M
