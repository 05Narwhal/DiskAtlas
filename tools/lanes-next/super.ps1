# Makes sure the plan's supervisor runs, and says so in one line. The manager runs it on SUPERVISOR-DOWN instead
# of typing into the supervisor pane (a busy supervisor looks down; text typed into its pane would start a second
# one when it exits).
#   pwsh -NoLogo -File tools\lanes\super.ps1 -Plan tools\y3\plan.psd1
# Prints RUNNING (nothing done), STARTED (it was gone or hung and runs again) or FAILED: <why> (tell Julian).
param([Parameter(Mandatory)][string]$Plan)
$ErrorActionPreference = 'Continue'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
function Get-Age { if (Test-Path $p.Heartbeat) { ((Get-Date) - [datetime](Get-Content $p.Heartbeat -Raw).Trim()).TotalSeconds } else { 9999 } }

$superPid = if (Test-Path $p.Pid) { [int]((Get-Content $p.Pid -Raw).Trim()) } else { 0 }
$proc = if ($superPid -and (Test-PidAlive $superPid)) { Get-Process -Id $superPid -ErrorAction SilentlyContinue } else { $null }   # a reused pid (svchost) is not a supervisor
if ($proc -and (Get-Age) -lt 600) { "RUNNING: supervisor pid $superPid, heartbeat $([int](Get-Age)) s ago. Nothing to do."; return }
if ($proc) {
    Stop-Process -Id $superPid -Force -ErrorAction SilentlyContinue
    Write-Log $p "supervisor pid $superPid hung (no heartbeat for $([int](Get-Age)) s): stopped by super.ps1"
    Start-Sleep -Seconds 3
}

if (Test-Astera) {
    # Under Astera the supervisor is a hidden pwsh process (no pane): start it again and wait for its heartbeat.
    $before = Get-Age
    $np = Start-SupervisorProcess $p
    for ($i = 0; $i -lt 12; $i++) {
        Start-Sleep -Seconds 5
        if ((Get-Age) -lt 20 -and (Get-Age) -lt $before) { "STARTED: the supervisor runs again as a hidden process (pid $($np.Id), heartbeat $([int](Get-Age)) s ago)."; return }
    }
    "FAILED: started a hidden supervisor (pid $($np.Id)), but no heartbeat after 60 s. See $($p.Log)."
    exit 1
}
$pane = Get-PaneName $p 'S!'
$fg = Get-Foregrounds
if ($null -eq $fg) { "FAILED: the ordo daemon does not answer, so the supervisor cannot be started. Tell Julian (tools\lanes\reset-ordo.ps1 is his call)."; exit 1 }
if (-not $fg.ContainsKey($pane)) {
    & ordo spawn --name $pane --cwd $p.Repo 2>&1 | Out-Null
    Start-Sleep -Seconds 5
    $fg = Get-Foregrounds
    if (-not $fg -or -not $fg.ContainsKey($pane)) { "FAILED: could not open the pane $pane."; exit 1 }
}
if ($fg[$pane] -ne 'shell') {
    "FAILED: no supervisor process, but $pane is not at a shell prompt (foreground '$($fg[$pane])'). Its bottom: $((Read-Pane $pane 6) -replace '\s+', ' ')"
    exit 1
}
$before = Get-Age
$launch = Join-Path $PSScriptRoot 'launch.ps1'
if (-not (Send-Pane $pane "pwsh -NoLogo -ExecutionPolicy Bypass -File `"$launch`" -Plan `"$($p.PlanFile)`" -Lane S!")) { "FAILED: ordo could not send to $pane."; exit 1 }
for ($i = 0; $i -lt 12; $i++) {
    Start-Sleep -Seconds 5
    if ((Get-Age) -lt 20 -and (Get-Age) -lt $before) { "STARTED: the supervisor runs again in $pane (heartbeat $([int](Get-Age)) s ago)."; return }
}
"FAILED: launched in $pane, but no heartbeat after 60 s. Its bottom: $((Read-Pane $pane 8) -replace '\s+', ' ')"
exit 1
