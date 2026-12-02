# Full ordo reset: stops the ordo daemon and its windows, deletes every saved ordo session.
# Run from a plain PowerShell window that is NOT an ordo pane (and not the Claude session you want to keep).
# Lane sessions die with their windows and lose only the unit in progress; commits are safe.
$ErrorActionPreference = 'Continue'
$data = Join-Path $env:APPDATA 'ordo'

# 1. Delete saved sessions through ordo itself (while the daemon can still answer).
$ids = Get-ChildItem (Join-Path $data 'sessions') -Filter *.json -ErrorAction SilentlyContinue | ForEach-Object { $_.BaseName }
foreach ($id in $ids) { Write-Host "delete session $id"; ordo delete $id 2>&1 | Out-Null }

# 2. Stop the daemon by its pid, then every ordo process.
$d = Join-Path $data 'daemon.json'
if (Test-Path $d) {
    $procId = (Get-Content $d -Raw | ConvertFrom-Json).pid
    if ($procId) { Stop-Process -Id $procId -Force -ErrorAction SilentlyContinue }
}
Get-Process -Name ordo -ErrorAction SilentlyContinue | Stop-Process -Force

# 3. Leftovers: session files, scrollback, daemon files (models are kept).
Start-Sleep -Seconds 2
Remove-Item (Join-Path $data 'sessions\*') -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $data 'daemon.json'), (Join-Path $data 'daemon.singleton') -Force -ErrorAction SilentlyContinue

Write-Host 'ordo reset. Windows Terminal windows opened by ordo may still be open: close them by hand.'
Write-Host 'Check: ordo sessions  (should list none)'
