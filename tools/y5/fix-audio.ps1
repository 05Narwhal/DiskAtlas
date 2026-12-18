# Restarts the Windows audio stack. Julian's PC sometimes wakes from sleep with no audio at all (no player starts, nothing reaches the
# headphones; for about two years; his manual fix is switching Windows accounts and back). This is the cheap thing to try first: it runs
# elevated through the admin runner (tools/y5/*.ps1 is on its allowlist), and the supervisor queues it after every planned sleep.
# UNPROVEN as a fix for that bug: the first real use shows whether it helps (the output below says what the services did).
#   admin-run.ps1 -Plan tools\y5\plan.psd1 -Script tools/y5/fix-audio.ps1 -Why "audio after a wake"
$ErrorActionPreference = 'Continue'
function Show([string]$when) { Get-Service Audiosrv, AudioEndpointBuilder | ForEach-Object { '{0}  {1,-22} {2}' -f $when, $_.Name, $_.Status } }
Show 'before'
try { Restart-Service -Name AudioEndpointBuilder -Force -ErrorAction Stop; 'AudioEndpointBuilder restarted (Audiosrv depends on it and restarts with it)' } catch { "restart failed: $($_.Exception.Message)" }
try { Start-Service -Name Audiosrv -ErrorAction Stop } catch { }
Start-Sleep -Seconds 3
Show 'after '
$out = Get-CimInstance Win32_SoundDevice -ErrorAction SilentlyContinue | ForEach-Object { '{0}  status {1}' -f $_.Name, $_.Status }
if ($out) { 'sound devices:'; $out }
