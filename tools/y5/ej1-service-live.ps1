# Y6 EJ1: the index service, installed for real, checked from a second, limited account and with malformed messages.
# Run elevated (the admin runner). No prompts, a limit on every wait, and it removes what it made.
#
# It needs disk-atlas-index.exe and probe.exe (release) in -Bin. It installs the service from
# %ProgramFiles%\DiskAtlas-y5y-test, makes a temporary local user (group Users) and a small tree under -Work.
# It refuses to start when a DiskAtlasIndex service already exists. It writes no disk or image.
param(
    [string]$Bin = 'X:\disk-atlas-testing\y5-y\bin',
    [string]$Work = 'X:\disk-atlas-testing\y5-y'
)
$ErrorActionPreference = 'Stop'

$serviceName = 'DiskAtlasIndex'
$user = 'da-y5y-probe'
$install = Join-Path $env:ProgramFiles 'DiskAtlas-y5y-test'
$data = Join-Path $env:ProgramData 'DiskAtlas'
$serviceLog = Join-Path $data 'logs\index-service.log'
$tree = Join-Path $Work 'tree'
$held = Join-Path $Work 'held'
$out = Join-Path $Work 'ej1-live.log'
$script:failed = 0

function Write-Line([string]$text) {
    Add-Content -LiteralPath $out -Value $text
    Write-Host $text
}

# Runs a program with a time limit, copies what it printed, and counts a failure.
function Invoke-Step([string]$title, [string]$exe, [string[]]$arguments, [int]$seconds) {
    Write-Line "== $title"
    $stdout = Join-Path $Work 'step.out'
    $stderr = Join-Path $Work 'step.err'
    $p = Start-Process -FilePath $exe -ArgumentList $arguments -PassThru -NoNewWindow `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr
    $null = $p.Handle
    $code = -1
    if ($p.WaitForExit($seconds * 1000)) { $code = $p.ExitCode }
    else {
        $p.Kill()
        Write-Line "TIMEOUT after $seconds s"
    }
    foreach ($f in $stdout, $stderr) {
        foreach ($line in @(Get-Content -LiteralPath $f -ErrorAction SilentlyContinue)) { Write-Line "  $line" }
        Remove-Item -LiteralPath $f -ErrorAction SilentlyContinue
    }
    Write-Line "== exit ${code}: $title"
    if ($code -ne 0) { $script:failed += 1 }
}

# Waits for one "indexed" or "skipped" line per local NTFS drive.
function Wait-Indexed {
    $drives = @(Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | Where-Object FileSystem -eq 'NTFS' |
            ForEach-Object { $_.DeviceID.TrimEnd(':') })
    Write-Line "waiting for the service to index: $($drives -join ', ')"
    $started = Get-Date
    do {
        Start-Sleep -Seconds 2
        $lines = @(Get-Content -LiteralPath $serviceLog -ErrorAction SilentlyContinue)
        $missing = @($drives | Where-Object { $d = $_; -not ($lines -match "\] ${d}: (indexed|skipped)") })
    } while ($missing -and ((Get-Date) - $started).TotalSeconds -lt 600)
    if ($missing) {
        Write-Line "FAILED: not indexed after 600 s: $($missing -join ', ')"
        $script:failed += 1
    }
    Write-Line ("indexed after {0:N0} s" -f ((Get-Date) - $started).TotalSeconds)
    Get-Process -Name 'disk-atlas-index' -ErrorAction SilentlyContinue |
        ForEach-Object { Write-Line ("service working set: {0:N0} MB" -f ($_.WorkingSet64 / 1MB)) }
}

function Remove-Tree {
    if (Test-Path -LiteralPath $tree) {
        icacls.exe $tree /reset /T /C /Q | Out-Null
        Remove-Item -LiteralPath $tree -Recurse -Force
    }
}

function Remove-Held {
    if (Test-Path -LiteralPath $held) {
        icacls.exe $held /reset /T /C /Q | Out-Null
        Remove-Item -LiteralPath $held -Recurse -Force
    }
}

# public\ for every user; private\ (with sub\) without the limited account; later\ is closed by the probe.
function New-Tree {
    Remove-Tree
    foreach ($dir in 'public', 'private\sub', 'later') {
        New-Item -ItemType Directory -Force -Path (Join-Path $tree $dir) | Out-Null
    }
    foreach ($file in 'public\everyone.txt', 'private\secret-name.txt', 'private\sub\deeper-name.txt', 'later\before.txt') {
        Set-Content -LiteralPath (Join-Path $tree $file) -Value 'x'
    }
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $owners = '*S-1-5-18:(OI)(CI)F', '*S-1-5-32-544:(OI)(CI)F', "*${me}:(OI)(CI)F"
    icacls.exe $tree /inheritance:r /grant:r @owners '*S-1-5-32-545:(OI)(CI)RX' | Out-Null
    icacls.exe (Join-Path $tree 'private') /inheritance:r /grant:r @owners | Out-Null
}

function Remove-ProbeUser {
    try { ([ADSI]"WinNT://$env:COMPUTERNAME").Delete('User', $user) } catch { }
}

$identity = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
if (-not $identity.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    'REFUSED: needs an elevated shell (run through the admin runner).'; exit 1
}
if (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) {
    "REFUSED: a $serviceName service already exists. Nothing was changed."; exit 1
}
foreach ($exe in 'disk-atlas-index.exe', 'probe.exe') {
    if (-not (Test-Path -LiteralPath (Join-Path $Bin $exe))) { "REFUSED: $Bin\$exe is missing."; exit 1 }
}

New-Item -ItemType Directory -Force -Path $Work | Out-Null
Set-Content -LiteralPath $out -Value "EJ1 live test, $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$dataExisted = Test-Path -LiteralPath $data
Write-Line "ProgramData\DiskAtlas existed before: $dataExisted"

try {
    New-Item -ItemType Directory -Force -Path $install | Out-Null
    foreach ($exe in 'disk-atlas-index.exe', 'probe.exe') {
        Copy-Item -LiteralPath (Join-Path $Bin $exe) -Destination $install -Force
    }
    $indexExe = Join-Path $install 'disk-atlas-index.exe'
    $probeExe = Join-Path $install 'probe.exe'

    # A temporary limited account; its password lives only in this process.
    Remove-ProbeUser
    $bytes = [byte[]]::new(18)
    [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $password = 'Aa1!' + [Convert]::ToBase64String($bytes)
    $account = ([ADSI]"WinNT://$env:COMPUTERNAME").Create('User', $user)
    $account.SetPassword($password)
    $account.SetInfo()
    $users = ([Security.Principal.SecurityIdentifier]'S-1-5-32-545').Translate([Security.Principal.NTAccount]).Value.Split('\')[-1]
    ([ADSI]"WinNT://$env:COMPUTERNAME/$users,group").Add("WinNT://$env:COMPUTERNAME/$user,user")
    Write-Line "made the temporary user $user (group $users)"

    Invoke-Step 'install' $indexExe @('install') 60
    foreach ($query in 'qsidtype', 'qprivs', 'query') {
        sc.exe $query $serviceName | ForEach-Object { Write-Line "  $_" }
    }

    Wait-Indexed

    # A folder held open across the reinstall: its permissions change before it (the journal says so) and
    # after it (NTFS writes nothing more while the handle stays), which takes the limited account out.
    Remove-Held
    New-Item -ItemType Directory -Force -Path $held | Out-Null
    Set-Content -LiteralPath (Join-Path $held 'held-name.txt') -Value 'x'
    $watcher = [IO.FileSystemWatcher]::new($held)
    $watcher.EnableRaisingEvents = $true
    icacls.exe $held /grant '*S-1-5-32-546:(RX)' | Out-Null

    # Installing over a running service, as an update does: stop, change, start again.
    foreach ($line in @(Get-Content -LiteralPath $serviceLog -ErrorAction SilentlyContinue)) { Write-Line "  $line" }
    Invoke-Step 'install again over the running service' $indexExe @('install') 60
    Wait-Indexed

    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    icacls.exe $held /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' "*${me}:(OI)(CI)F" | Out-Null
    Start-Sleep -Seconds 8
    $env:PROBE_PASSWORD = $password
    Invoke-Step "probe as $user after a change to a held folder" $probeExe @('--user', $user, $Work.Substring(0, 1)) 900
    $watcher.Dispose()

    foreach ($dir in $Work.Substring(0, 3), (Split-Path $Work), $Work) {
        icacls.exe $dir | ForEach-Object { Write-Line "  $_" }
    }
    $volume = $Work.Substring(0, 1)

    New-Tree
    Start-Sleep -Seconds 8
    Invoke-Step 'probe as this (elevated) account' $probeExe @('--root', $tree, $volume) 900

    New-Tree
    Start-Sleep -Seconds 8
    $env:PROBE_PASSWORD = $password
    Invoke-Step "probe as $user, test tree on ${volume}:" $probeExe @('--user', $user, '--root', $tree, $volume) 900
    Invoke-Step "probe as $user, drive C:" $probeExe @('--user', $user, 'C') 900

    $status = (Get-Service -Name $serviceName).Status
    Write-Line "service after the probes: $status"
    if ($status -ne 'Running') { $script:failed += 1 }
}
catch {
    Write-Line "FAILED: $($_.Exception.Message)"
    Write-Line $_.ScriptStackTrace
    $script:failed += 1
}
finally {
    $env:PROBE_PASSWORD = $null
    Write-Line '== service log'
    foreach ($line in @(Get-Content -LiteralPath $serviceLog -ErrorAction SilentlyContinue)) { Write-Line "  $line" }
    $indexExe = Join-Path $install 'disk-atlas-index.exe'
    if (Test-Path -LiteralPath $indexExe) { Invoke-Step 'uninstall' $indexExe @('uninstall') 60 }
    Remove-ProbeUser
    foreach ($try in 1..10) {
        if (-not (Test-Path -LiteralPath $install)) { break }
        try { Remove-Item -LiteralPath $install -Recurse -Force } catch { Start-Sleep -Seconds 1 }
    }
    try { Remove-Tree } catch { Write-Line "could not remove the tree: $($_.Exception.Message)" }
    if ($watcher) { $watcher.Dispose() }
    try { Remove-Held } catch { Write-Line "could not remove the held folder: $($_.Exception.Message)" }
    if (-not $dataExisted -and (Test-Path -LiteralPath $data)) {
        try { Remove-Item -LiteralPath $data -Recurse -Force }
        catch { Write-Line "could not remove ${data}: $($_.Exception.Message)" }
    }
    $left = @()
    if (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) { $left += 'service' }
    if (Test-Path -LiteralPath $install) { $left += $install }
    try { if ([ADSI]::Exists("WinNT://$env:COMPUTERNAME/$user,user")) { $left += "user $user" } } catch { }
    Write-Line "left behind: $(if ($left) { $left -join ', ' } else { 'nothing' })"
    Write-Line "failed steps: $($script:failed)"
}
exit ([int]($script:failed -gt 0))
