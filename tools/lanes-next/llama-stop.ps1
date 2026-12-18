# Stops the llama-server that llama-start.ps1 started (by its pid file, never by name), which frees its VRAM and RAM.
#   pwsh -NoProfile -File tools\lanes-next\llama-stop.ps1
$ErrorActionPreference = 'Stop'
$pidFile = Join-Path $env:LOCALAPPDATA 'lanes\llama\llama-server.pid'
if (-not (Test-Path $pidFile)) { 'No pid file: nothing started by llama-start.ps1.'; return }
$p = Get-Process -Id ([int](Get-Content $pidFile -Raw)) -ErrorAction SilentlyContinue
if ($p -and $p.ProcessName -eq 'llama-server') { Stop-Process -Id $p.Id -Force; $p.WaitForExit(15000) | Out-Null; "stopped llama-server pid $($p.Id)" }
else { 'llama-server was not running.' }
Remove-Item $pidFile -Force
