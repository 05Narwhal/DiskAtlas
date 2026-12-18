# Stops a plan on wmux: the supervisor first (or it would relaunch what is ended), then every live session (a running turn is interrupted, then
# /exit through the input-box ladder), the local llama-server and the admin runner. The workspace and its shells stay open, so the next
# start.ps1 reuses panes.json. Nothing is ever killed by process name: the supervisor by its pid file, llama-server by its own pid file.
#   pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes-next\stop.ps1 -Plan tools\y5\plan.psd1
#   ... -KeepLlama       the local server keeps running
param([Parameter(Mandatory)][string]$Plan, [switch]$KeepLlama)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
if (-not (Test-Wmux)) { throw "stop.ps1 is for Transport = 'wmux' (this plan is '$($p.Transport)')." }
$pat = Import-PowerShellDataFile (Join-Path $PSScriptRoot 'patterns.psd1')

# 1. the supervisor
$sp = 0
if ((Test-Path $p.Pid) -and [int]::TryParse((Get-Content $p.Pid -Raw).Trim(), [ref]$sp) -and (Test-PidAlive $sp)) {
    Stop-Process -Id $sp -Force -ErrorAction SilentlyContinue
    $gone = $false; $end = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $end -and -not $gone) { $l = Enter-LaneLock (Get-SupervisorLockName $p); if ($l) { $l.ReleaseMutex(); $l.Dispose(); $gone = $true } else { Start-Sleep -Milliseconds 400 } }
    Write-Host $(if ($gone) { "supervisor: stopped (pid $sp)" } else { "supervisor: pid $sp is still alive after 15 s" })
} else { Write-Host 'supervisor: not running' }

# 2. the sessions: the Watch tab leaves with q; the manager and the lanes with /exit (after Esc when a turn is running)
if ($true) {
    $wp = Get-PaneName $p 'WATCH'
    $fg = Get-WmuxForegrounds
    $live = @(); if ($fg) { $live = @($fg.Keys | Where-Object { $fg[$_] -eq 'node' }) }
    foreach ($pane in $live) {
        if ($pane -eq $wp) { [void](Send-PaneKey $pane 'q'); continue }
        $t = Read-Pane $pane 40
        if ($null -ne $t -and (Get-PaneKind $t $pat) -eq 'running') { [void](Stop-PaneTurn $pane); Start-Sleep -Seconds 2 }
        if (-not (Send-PaneCommand $pane '/exit')) { Write-Host "$pane : not asked to exit (a dialog is up, or its input box could not be emptied): answer it, then run stop.ps1 again" }
    }
    $end = (Get-Date).AddSeconds(45); $left = @($live)
    while ($left.Count -and (Get-Date) -lt $end) { Start-Sleep -Seconds 1; $fg = Get-WmuxForegrounds; $left = @($left | Where-Object { $fg -and $fg[$_] -eq 'node' }) }
    foreach ($pane in $live) { Write-Host $(if ($left -contains $pane) { "$pane : still running after 45 s" } else { "$pane : ended" }) }
}

# 3. llama-server (in this process: a piped child would wait for the server), 4. the admin runner
if (-not $KeepLlama) { & (Join-Path $PSScriptRoot 'llama-stop.ps1') }
if ($p.Admin) { Stop-AdminRunner $p; Write-Host 'admin runner: asked to stop' }
Write-Host "stopped plan $($p.Name); the workspace stays open (start.ps1 reuses it)."
