# Shared functions of the lane tooling (tools/lanes). Plan-agnostic: everything plan-specific is in a plan.psd1
# (see tools/y3/plan.psd1). Used by launch.ps1, start-all.ps1, supervise.ps1, watch.ps1, ask.ps1, answer.ps1.
$ErrorActionPreference = 'Continue'
$script:Ansi = '\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07'

function Import-Plan([string]$Path) {
    if (-not $Path) { $Path = $env:DISK_ATLAS_PLAN }
    if (-not $Path -or -not (Test-Path $Path)) { throw "Plan file not found: '$Path' (pass -Plan or set DISK_ATLAS_PLAN)" }
    $p = Import-PowerShellDataFile -Path $Path
    $p.PlanFile = (Resolve-Path $Path).Path
    foreach ($k in 'Name', 'Repo', 'Data', 'PlanDoc', 'Lanes', 'Effort', 'Prompts') {
        if (-not $p.ContainsKey($k)) { throw "Plan $Path lacks '$k'" }
    }
    if (-not $p.LaneOrder) { $p.LaneOrder = @($p.Lanes.Keys | Sort-Object) }
    New-Item -ItemType Directory -Force $p.Data | Out-Null
    $p.Log = Join-Path $p.Data 'supervisor.log'
    $p.Events = Join-Path $p.Data 'events.jsonl'
    $p.Answers = Join-Path $p.Data 'answers.jsonl'
    $p.State = Join-Path $p.Data 'state.json'
    $p.Heartbeat = Join-Path $p.Data 'heartbeat.txt'
    $p.Delivered = Join-Path $p.Data 'delivered.txt'
    $p
}

function Get-PaneName($plan, [string]$lane) {
    if ($lane -eq 'M') { return "$($plan.Name)-manager" }
    if ($lane -eq 'S!') { return "$($plan.Name)-super" }
    "$($plan.Name)-$($lane.ToLower())"
}
function Get-LaneOfUnit($plan, [string]$unit) {
    foreach ($l in $plan.LaneOrder) { if (@($plan.Lanes[$l].Units) -contains $unit) { return $l } }
    if ($plan.Final -and @($plan.Final.Units) -contains $unit) { return 'Z' }
    $null
}

function Write-Log($plan, [string]$m) {
    $line = '{0}  {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $m
    Add-Content -Path $plan.Log -Value $line
    Write-Host $line
}

# ---- ordo wrappers. ordo prints "ordo: ..." and still exits 0 when the daemon does not answer. ----
function Invoke-Ordo([string[]]$OrdoArgs) {
    $out = (& ordo @OrdoArgs 2>&1 | Out-String) -replace $script:Ansi, ''
    [pscustomobject]@{ Ok = ($out -notmatch '(?m)^ordo: '); Text = $out }
}
function Get-OrdoTable([string]$cmd) {
    # Parses `ordo status` / `ordo agents`: first column = pane, rest of the line = value. $null on failure.
    $r = Invoke-Ordo @($cmd)
    if (-not $r.Ok) { return $null }
    $res = @{}
    foreach ($l in ($r.Text -split "`r?`n" | Select-Object -Skip 1)) {
        if ($l -match '^(\S+)\s+(.*?)\s*$') { $res[$Matches[1]] = $Matches[2] }
    }
    $res
}
function Get-Statuses { Get-OrdoTable 'status' }
function Get-Foregrounds {
    # pane -> 'node' (a claude session runs) | 'shell' (back at the prompt) | other
    $t = Get-OrdoTable 'agents'
    if ($null -eq $t) { return $null }
    $res = @{}
    foreach ($k in $t.Keys) { $cols = $t[$k] -split '\s+'; $res[$k] = $(if ($cols.Count -ge 2) { $cols[1] } else { '' }) }
    $res
}
function Read-Pane([string]$pane, [int]$lines = 40) {
    $r = Invoke-Ordo @('read', $pane, '--lines', "$lines")
    if (-not $r.Ok) { return $null }
    $r.Text.TrimEnd()
}
function Send-Pane([string]$pane, [string]$text) { (Invoke-Ordo @('send', $pane, $text)).Ok }

# ---- events: one JSON object per line. Writers: the supervisor and ask.ps1 (lanes). ----
function New-EventId { 'e' + (Get-Date -Format 'MMddHHmmss') + ('{0:x3}' -f (Get-Random -Maximum 4096)) }
function Use-Lock([scriptblock]$body) {
    $m = [System.Threading.Mutex]::new($false, 'Local\disk-atlas-lanes-files')
    [void]$m.WaitOne(5000)
    try { & $body } finally { $m.ReleaseMutex(); $m.Dispose() }
}
function Add-JsonLine([string]$file, $obj) {
    $json = $obj | ConvertTo-Json -Compress -Depth 5
    Use-Lock { Add-Content -Path $file -Value $json -Encoding utf8 }
}
function Read-JsonLines([string]$file) {
    if (-not (Test-Path $file)) { return @() }
    @(Get-Content $file -Encoding utf8 | Where-Object { $_.Trim() } | ForEach-Object { try { $_ | ConvertFrom-Json } catch { } })
}
function Add-Event($plan, [string]$kind, [string]$pane, [string]$text, [hashtable]$extra = @{}) {
    # kind: question | review | decide | permission (Julian answers) ; failure | stalled | stopped (the manager fixes) ; info
    $e = [ordered]@{ id = (New-EventId); time = (Get-Date -Format 's'); kind = $kind; pane = $pane; text = $text }
    foreach ($k in $extra.Keys) { $e[$k] = $extra[$k] }
    Add-JsonLine $plan.Events $e
    Write-Log $plan "EVENT $($e.id) $kind $pane : $text"
    $e.id
}
function Get-OpenEvents($plan) {
    $closed = @{}
    foreach ($a in (Read-JsonLines $plan.Answers)) { $closed[$a.id] = $true }
    @(Read-JsonLines $plan.Events | Where-Object { -not $closed.ContainsKey($_.id) })
}

# ---- persisted supervisor state (survives restarts, so nothing is handled twice or skipped). ----
function Read-State($plan) {
    if (Test-Path $plan.State) { try { return (Get-Content $plan.State -Raw | ConvertFrom-Json -AsHashtable) } catch { } }
    @{ panes = @{}; finalStarted = $false }
}
function Save-State($plan, $state) {
    $tmp = "$($plan.State).tmp"
    $state | ConvertTo-Json -Depth 6 | Set-Content -Path $tmp -Encoding utf8
    Move-Item -Force $tmp $plan.State
}

function Get-PaneKind([string]$tail, $pat) {
    # What a claude pane shows, by precedence. Errors and limits count only near the bottom (last 8 lines), so an
    # old message scrolled up does not trigger again; a permission dialog is tall, so it gets 15 lines.
    $lines = @(($tail -split "`r?`n") | Where-Object { $_.Trim() })
    $b15 = ($lines | Select-Object -Last 15) -join "`n"
    $b8 = ($lines | Select-Object -Last 8) -join "`n"
    if ($b8 -match $pat.Running) { return 'running' }
    if ($b15 -match $pat.Permission) { return 'permission' }
    if ($b8 -match $pat.UsageLimit) { return 'limit' }
    if ($b8 -match $pat.Context) { return 'context' }
    if ($b8 -match $pat.ApiError) { return 'apierror' }
    if ($b8 -match $pat.Background) { return 'background' }
    'idle'
}

function Get-FreeMemGB {
    try { [math]::Round((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB, 1) } catch { 99 }
}

Export-ModuleMember -Function *
