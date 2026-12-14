# Rehearsal admin job (allowlisted in rehearsal.psd1): proves the elevated runner works. Writes who it ran as and the time.
$dir = 'X:\disk-atlas-testing\y5-rehearsal'
New-Item -ItemType Directory -Force $dir | Out-Null
$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Set-Content -Path (Join-Path $dir 'admin.txt') -Value @((whoami), (Get-Date -Format 'o'), "elevated: $elevated")
"wrote $dir\admin.txt (elevated: $elevated)"
