# The manager's read_pane / send_message / interrupt for the Astera transport (the ordo MCP tools do not exist there).
#   pwsh -NoProfile -File tools\lanes\pane.ps1 -Plan <plan> -Pane N -Read [-Lines 30]
#   pwsh -NoProfile -File tools\lanes\pane.ps1 -Plan <plan> -Pane N -Send "[manager] ..."      (-Pane all: every lane)
#   pwsh -NoProfile -File tools\lanes\pane.ps1 -Plan <plan> -Pane N -Interrupt
#   pwsh -NoProfile -File tools\lanes\pane.ps1 -Plan <plan> -List                               (pane, session id, alive, status)
# -Pane takes the lane letter (N) or the pane name (y5-n). Text is typed into the session, so read it first: a permission
# prompt or a question takes the text as its answer.
param([Parameter(Mandatory)][string]$Plan, [string]$Pane = '', [switch]$Read, [int]$Lines = 30, [string]$Send = '', [switch]$Interrupt, [switch]$List)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
function Resolve-PaneName([string]$n) {
    if ($n -like "$($p.Name)-*") { return $n }
    if ($n -eq 'MGR' -or $n -eq 'manager') { return (Get-PaneName $p 'MGR') }      # 'M' is lane M, not the manager
    Get-PaneName $p $n
}
if ($List) {
    $fg = Get-Foregrounds; $st = Get-Statuses
    if ($null -eq $fg) { 'The session host does not answer.'; exit 1 }
    $map = if (Test-Astera) { Read-AsteraMap } elseif (Test-Wmux) { $wm = (Read-WmuxMap).panes; $h = @{}; foreach ($k in $wm.Keys) { $h[$k] = $wm[$k].surface }; $h } else { @{} }     # wmux: pane -> surfaceId
    foreach ($k in ($fg.Keys | Sort-Object)) { '{0}  {1}  {2}  {3}' -f $k, $(if ($map.ContainsKey($k)) { $map[$k] } else { '-' }), $(if ($fg[$k] -eq 'node') { 'alive' } else { 'ended' }), $st[$k] }
    return
}
if (-not $Pane) { throw 'Give -Pane (a lane letter, a pane name, or all with -Send).' }
if ($Read) { $t = Read-Pane (Resolve-PaneName $Pane) $Lines; if ($null -eq $t) { 'FAILED: cannot read that session (not found, or it ended).'; exit 1 } else { $t }; return }
if ($Interrupt) { if (Stop-PaneTurn (Resolve-PaneName $Pane)) { 'interrupted' } else { 'FAILED'; exit 1 }; return }
if ($Send) {
    $names = if ($Pane -eq 'all') { @($p.LaneOrder | ForEach-Object { Get-PaneName $p $_ }) } else { @(Resolve-PaneName $Pane) }
    $fg = Get-Foregrounds
    foreach ($n in $names) {
        if ($Pane -eq 'all' -and ($null -eq $fg -or $fg[$n] -ne 'node')) { "$n : skipped (not running)"; continue }
        "$n : $(if (Send-Pane $n $Send) { 'sent' } else { 'FAILED (not found or ended)' })"
    }
    return
}
throw 'Give -Read, -Send, -Interrupt or -List.'
