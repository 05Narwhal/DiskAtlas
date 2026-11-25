# S2: per-phase summary of a present.ps1 trace (<Base>.csv from PresentMon, <Base>.phases.txt marks).
param([string]$Base)
$ErrorActionPreference = 'Stop'
$rows = Import-Csv "$Base.csv"
$marks = Get-Content "$Base.phases.txt" | Where-Object { $_ -match '^\d' } | ForEach-Object { $a = $_.Split(' ', 2); [pscustomobject]@{ T = [double]$a[0]; Name = $a[1] } }
function Q([double[]]$a) {
    if (-not $a.Count) { return 'n=0' }
    $s = $a | Sort-Object; $n = $s.Count
    'n={0} p5={1:N1} p50={2:N1} p95={3:N1} max={4:N1}' -f $n, $s[[int]($n*0.05)], $s[[int]($n*0.5)], $s[[int][math]::Min($n-1, $n*0.95)], $s[-1]
}
function Hist([double[]]$a) { ($a | Group-Object { [math]::Round($_ / 4) * 4 } | Sort-Object { [double]$_.Name } | ForEach-Object { "$($_.Name):$($_.Count)" }) -join ' ' }
foreach ($chain in ($rows | Group-Object SwapChainAddress)) {
'#### swap chain {0} ({1} presents)' -f $chain.Name, $chain.Count
for ($i = 0; $i -lt $marks.Count - 1; $i++) {
    $m = $marks[$i]; $end = $marks[$i + 1].T
    $p = @($chain.Group | Where-Object { $t = [double]$_.CPUStartQPCTimeInMs; $t -ge $m.T -and $t -lt $end })
    if (-not $p.Count) { continue }
    $secs = ($end - $m.T) / 1000
    $modes = ($p | Group-Object PresentMode | ForEach-Object { "$($_.Name)=$($_.Count)" }) -join ', '
    $flips = 0; for ($j = 1; $j -lt $p.Count; $j++) { if ($p[$j].PresentMode -ne $p[$j-1].PresentMode) { $flips++ } }
    $bp = [double[]]@($p | Where-Object { $_.MsBetweenPresents -ne 'NA' } | ForEach-Object { [double]$_.MsBetweenPresents })
    $bd = [double[]]@($p | Where-Object { $_.MsBetweenDisplayChange -ne 'NA' } | ForEach-Object { [double]$_.MsBetweenDisplayChange })
    $dropped = @($p | Where-Object { $_.MsUntilDisplayed -eq 'NA' }).Count
    '== {0} ({1:N1} s): presents/s={2:N1} displayed/s={3:N1} dropped={4} | modes: {5} | mode changes={6}' -f $m.Name, $secs, ($p.Count / $secs), ($bd.Count / $secs), $dropped, $modes, $flips
    '   between presents: {0} | {1}' -f (Q $bp), (Hist $bp)
    '   between display changes: {0} | {1}' -f (Q $bd), (Hist $bd)
}
}
# On-screen frames from present.ps1 -Ffmpeg: distinct frames of the Quick Look centre, in vblanks (16.7 ms).
foreach ($cap in Get-ChildItem "$Base.*.cap.txt" -ErrorAction SilentlyContinue) {
    $t = [double[]]@(Get-Content $cap | ForEach-Object { if ($_ -match 'pts_time:\s*([\d.]+)') { [double]$Matches[1] } })
    if ($t.Count -lt 2) { "#### screen $($cap.Name): $($t.Count) frames"; continue }
    $d = [double[]]@(for ($i = 1; $i -lt $t.Count; $i++) { ($t[$i] - $t[$i-1]) * 1000 })
    $v = ($d | Group-Object { [math]::Round($_ / 16.667) } | Sort-Object { [int]$_.Name } | ForEach-Object { "$($_.Name)v:$($_.Count)" }) -join ' '
    '#### screen {0}: distinct frames/s={1:N1} | intervals {2} | in vblanks {3}' -f $cap.Name, (($t.Count - 1) / ($t[-1] - $t[0])), (Q $d), $v
}
