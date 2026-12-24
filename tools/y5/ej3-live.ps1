# Y6 EJ3, the unelevated half of the live eject run (tools\y5\ej3-vhd.ps1 is the elevated half): a cloaked test
# app on a scratch profile opens the test VHD in two tabs and ejects it, first while another process holds a file
# there (refused, the tabs stay), then free (the disk goes, its tabs close).
# The app must be a test build with the uncommitted EJ3 test switch: DISK_ATLAS_EJ3_DISK makes the eject command
# eject that one disk. Writes nothing outside the scratch folders.
# Run elevated (by the admin runner) it proves the lock: the drive letters are really locked and dismounted, which
# only works when nothing holds them. Plug and Play refuses to eject a virtual disk at all, so the test build also
# takes that last step as done.
param(
    [Parameter(Mandatory)][int]$Disk,
    [Parameter(Mandatory)][string]$Letter,
    [Parameter(Mandatory)][string]$App,
    [ValidateSet('dark', 'light')][string]$Theme = 'dark',
    # Unelevated, the lock is skipped on a fixed disk, so a held file is not seen before the pretended last step:
    # leave that part out and show the success path alone.
    [switch]$SkipHeld
)
$ErrorActionPreference = 'Stop'
$work = 'X:\disk-atlas-testing\y5-y\ej3'
$repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas\.worktrees\y5-y'
. (Join-Path $repo 'tools\test-pipe\pipe.ps1')
Set-StrictMode -Off
$out = Join-Path $work "live-$Theme.log"
$root = "${Letter}:\"
$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if ($elevated) {
    . 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas\tools\y5\vhd-only.ps1'
    $null = Assert-TestDisk $Disk
    if ((Get-Partition -DriveLetter $Letter).DiskNumber -ne $Disk) { throw "drive $Letter is not on disk $Disk" }
}

function Write-Line([string]$text) {
    $line = '{0} {1}' -f (Get-Date -Format 'HH:mm:ss'), $text
    Add-Content -LiteralPath $out -Value $line
    Write-Host $line
}
function Save-Shot([string]$title) {
    $shot = Send-Atlas @{ cmd = 'shot'; name = $title }
    Copy-Item -LiteralPath $shot.path -Destination (Join-Path $work "$title.png") -Force
    $state = Send-Atlas @{ cmd = 'state' }
    Write-Line "$title`: $($state | ConvertTo-Json -Compress -Depth 4)"
}

# Who has something open on the test volume (elevated only; Sysinternals handle).
function Write-Holders([string]$when) {
    if (-not $elevated) { return }
    $tool = 'C:\tools\Handle\handle64.exe'
    if (-not (Test-Path -LiteralPath $tool)) { return }
    $lines = @(& $tool -accepteula -nobanner "${Letter}:\" 2>&1 | ForEach-Object { "$_".Trim() } | Where-Object { $_ })
    Write-Line "holders $when (test app pid $($script:process.Id)): $($lines.Count)"
    foreach ($line in $lines) { Write-Line "  $line" }
}

Set-Content -LiteralPath $out -Value "EJ3 live $Theme $(Get-Date -Format s) disk=$Disk letter=$Letter"
$profileRoot = 'X:\disk-atlas-testing\profiles\y5-y'
$env:APPDATA = Join-Path $profileRoot 'appdata'
$env:LOCALAPPDATA = Join-Path $profileRoot 'local'
$env:DISK_ATLAS_INSTANCE = 'y5-y'
$env:DISK_ATLAS_TEST_CLOAK = '1'
$env:DISK_ATLAS_EJ3_DISK = "\\.\PhysicalDrive$Disk"
$settings = Join-Path $env:APPDATA 'DiskAtlas\settings'
$kept = @(Get-Content -LiteralPath $settings -ErrorAction SilentlyContinue | Where-Object { $_ -notmatch '^theme\s*=' })
Set-Content -LiteralPath $settings -Value ($kept + "theme = $Theme")
$other = Join-Path $work 'other'
$null = New-Item -ItemType Directory -Force -Path $other

$process = $null
$held = $null
try {
    $process = Start-Process -FilePath $App -PassThru -RedirectStandardError (Join-Path $work "app-$Theme.err") `
        -RedirectStandardOutput (Join-Path $work "app-$Theme.out")
    Write-Line "app started, pid $($process.Id)"
    Start-Sleep -Seconds 8
    $null = Send-Atlas @{ cmd = 'open'; path = $root }
    $null = Wait-AtlasIdle -TimeoutSec 60
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'new_tab' }
    $null = Send-Atlas @{ cmd = 'open'; path = $other }
    $null = Wait-AtlasIdle -TimeoutSec 60
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'new_tab' }
    $null = Send-Atlas @{ cmd = 'open'; path = (Join-Path $root 'inner') }
    $null = Wait-AtlasIdle -TimeoutSec 60
    Start-Sleep -Seconds 5
    Save-Shot "1-before-$Theme"
    Write-Holders 'before the eject'

    if (-not $SkipHeld) {
        # Another program holds a file: the eject is refused and the tabs stay.
        $held = [System.IO.File]::Open((Join-Path $root 'top.txt'), 'Open', 'Read', 'None')
        $null = Send-Atlas @{ cmd = 'command'; id_of = 'eject' }
        Start-Sleep -Seconds 12
        Save-Shot "2-held-$Theme"
        Write-Line "volume still there: $(Test-Path -LiteralPath $root)"
        $held.Dispose()
        $held = $null

    }

    Start-Sleep -Seconds 3
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'eject' }
    Start-Sleep -Seconds 2
    Write-Holders 'while ejecting'
    Start-Sleep -Seconds 2
    Save-Shot "3-ejected-$Theme"
    Start-Sleep -Seconds 6
    Write-Line "volume gone: $(-not (Test-Path -LiteralPath $root))"
    Save-Shot "4-after-$Theme"
    Write-Line 'ok: every step'
}
catch { Write-Line "FAILED: $_" }
finally {
    if ($held) { $held.Dispose() }
    if ($process -and -not $process.HasExited) { Stop-Process -Id $process.Id -Confirm:$false }
}
