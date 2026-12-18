# Starts the local Qwen server the `local` profile talks to (WMUX-PLAN.md section 6). Idempotent: if it already answers, it only reports.
#   pwsh -NoProfile -File tools\lanes-next\llama-start.ps1 [-NCpuMoe 24] [-Ctx 131072] [-Parallel 2] [-Port 8080] [-NoWait]
# Settings that were measured live in llama.json next to this script (written by hand after a benchmark); parameters override it.
# The model is the Unsloth UD-Q4_K_M GGUF, found through $env:LLAMA_MODEL or the default path below. The vision projector is left
# out (--no-mmproj): the lanes need text and tools, and it would cost VRAM.
# State (pid, logs) goes to %LOCALAPPDATA%\lanes\llama. Stop with llama-stop.ps1.
param(
    [int]$NCpuMoe = -1, [int]$Ctx = 0, [int]$Parallel = 0, [int]$Port = 0, [int]$Threads = 0,
    [string]$Model = '', [string]$Exe = '', [switch]$NoWait, [int]$WaitSeconds = 240
)
$ErrorActionPreference = 'Stop'
$cfg = @{ NCpuMoe = 24; Ctx = 131072; Parallel = 2; Port = 8080; Threads = 12 }
$cfgFile = Join-Path $PSScriptRoot 'llama.json'
if (Test-Path $cfgFile) { $j = Get-Content $cfgFile -Raw | ConvertFrom-Json; foreach ($k in @($cfg.Keys)) { if ($null -ne $j.$k) { $cfg[$k] = $j.$k } } }
if ($NCpuMoe -ge 0) { $cfg.NCpuMoe = $NCpuMoe }; if ($Ctx -gt 0) { $cfg.Ctx = $Ctx }; if ($Parallel -gt 0) { $cfg.Parallel = $Parallel }
if ($Port -gt 0) { $cfg.Port = $Port }; if ($Threads -gt 0) { $cfg.Threads = $Threads }
if (-not $Model) { $Model = if ($env:LLAMA_MODEL) { $env:LLAMA_MODEL } else { Join-Path $env:USERPROFILE 'Downloads\Models\unsloth\Qwen3.6-35B-A3B-GGUF\Qwen3.6-35B-A3B-UD-Q4_K_M.gguf' } }
if (-not (Test-Path $Model)) { throw "Model not found: $Model (set `$env:LLAMA_MODEL or pass -Model)." }
$exe = if ($Exe) { $Exe } elseif ($j -and $j.Exe) { $j.Exe } else { (Get-Command llama-server -ErrorAction SilentlyContinue).Source }
if (-not $exe -or -not (Test-Path $exe)) { throw 'llama-server not found: set Exe in llama.json, pass -Exe, or put it on PATH.' }

$dir = Join-Path $env:LOCALAPPDATA 'lanes\llama'; New-Item -ItemType Directory -Force $dir | Out-Null
$pidFile = Join-Path $dir 'llama-server.pid'
function Test-Health { try { (Invoke-RestMethod "http://127.0.0.1:$($cfg.Port)/health" -TimeoutSec 2).status -eq 'ok' } catch { $false } }

if (Test-Health) { "llama-server already answers on port $($cfg.Port)."; return }
if (Test-Path $pidFile) {                      # a server that is still loading, or a stale pid
    $old = Get-Process -Id ([int](Get-Content $pidFile -Raw)) -ErrorAction SilentlyContinue
    if ($old -and $old.ProcessName -eq 'llama-server') { 'llama-server is already loading; waiting for it.'; $proc = $old }
}
if (-not $proc) {
    $srvArgs = @('-m', "`"$Model`"",'--alias', 'qwen3.6', '--no-mmproj', '-ngl', '99', '--n-cpu-moe', $cfg.NCpuMoe,
        '-c', $cfg.Ctx, '--parallel', $cfg.Parallel, '-fa', 'on', '--cache-type-k', 'q8_0', '--cache-type-v', 'q8_0',
        '--fit', 'off', '--jinja', '--host', '127.0.0.1', '--port', $cfg.Port, '--threads', $cfg.Threads)
    $proc = Start-Process $exe -ArgumentList $srvArgs -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput (Join-Path $dir 'llama-server.out.log') -RedirectStandardError (Join-Path $dir 'llama-server.err.log')
    $proc.Id | Set-Content $pidFile
    "started llama-server pid $($proc.Id) (n-cpu-moe $($cfg.NCpuMoe), ctx $($cfg.Ctx), slots $($cfg.Parallel))"
}
if ($NoWait) { return }
$t = [Diagnostics.Stopwatch]::StartNew()
while ($t.Elapsed.TotalSeconds -lt $WaitSeconds) {
    if ($proc.HasExited) { throw "llama-server ended with code $($proc.ExitCode). See $dir\llama-server.err.log" }
    if (Test-Health) { 'ready after {0:n0} s on http://127.0.0.1:{1}' -f $t.Elapsed.TotalSeconds, $cfg.Port; return }
    Start-Sleep -Milliseconds 500
}
throw "llama-server did not become ready in $WaitSeconds s. See $dir\llama-server.err.log"
