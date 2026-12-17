# Smoke test of the test pipe, and the example of how a test script is written.
# Starts its own cloaked instance on scratch folders (never the real settings, library or a
# device), drives it through the pipe, and stops only the process it started.
#
#   cargo build -p disk-atlas --features test-driver --bin disk-atlas
#   pwsh -File tools\test-pipe\smoke.ps1

param([string]$Exe = (Join-Path $PSScriptRoot '..\..\target\debug\disk-atlas.exe'))

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'pipe.ps1')

$tag = 'smoke' + $PID
$scratch = Join-Path ([IO.Path]::GetTempPath()) "atlas-smoke-$PID"
$null = New-Item -ItemType Directory -Force "$scratch\files", "$scratch\appdata", "$scratch\local"
'alpha' | Set-Content "$scratch\files\alpha-note.txt"
'beta' | Set-Content "$scratch\files\beta.txt"
'gamma' | Set-Content "$scratch\files\gamma-note.txt"

$env:DISK_ATLAS_TEST_CLOAK = '1'
$env:DISK_ATLAS_INSTANCE = $tag
$env:DISK_ATLAS_TEST_ROOT = "$scratch\files"
$env:APPDATA = "$scratch\appdata"
$env:LOCALAPPDATA = "$scratch\local"
Remove-Item Env:DISK_ATLAS_TEST_ALLOW_WRITES -ErrorAction SilentlyContinue

$proc = Start-Process -FilePath (Resolve-Path $Exe) -PassThru
$fail = @()
function Check($what, $ok) { if ($ok) { "ok   $what" } else { $script:fail += $what; "FAIL $what" } }
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(40)
    while ($true) {
        try { $r = Send-Atlas @{ cmd = 'ping' } -TimeoutMs 1000; if ($r.windows -ge 1) { break } } catch {}
        if ([DateTime]::UtcNow -gt $deadline) { throw 'the app never answered' }
        Start-Sleep -Milliseconds 200
    }
    $null = Send-Atlas @{ cmd = 'open'; path = "$scratch\files" }
    $s = Wait-AtlasIdle
    Check 'folder lists 3 rows' ($s.rows -eq 3)
    $null = Send-Atlas @{ cmd = 'select'; name = 'beta.txt' }
    $s = Send-Atlas @{ cmd = 'state' }
    Check 'select picks beta.txt' ($s.selected_count -eq 1 -and $s.selected[0].name -eq 'beta.txt')
    $null = Send-Atlas @{ cmd = 'search'; text = 'note' }
    $s = Wait-AtlasSearch -Text 'note'
    Check 'search finds 2 notes' ($s.rows -eq 2)
    $shot = Send-Atlas @{ cmd = 'shot'; name = 'smoke' }
    Check 'shot is a PNG file' ((Get-Item $shot.path).Length -gt 5000)
    $refused = $false
    try { $null = Send-Atlas @{ cmd = 'command'; id_of = 'delete_permanently' } } catch { $refused = $true }
    Check 'delete_permanently refused' $refused
    $outside = $false
    try { $null = Send-Atlas @{ cmd = 'open'; path = $env:windir } } catch { $outside = $true }
    Check 'path outside DISK_ATLAS_TEST_ROOT refused' $outside
} finally {
    if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}
if ($fail) { throw "failed: $($fail -join '; ')" }
'smoke test passed'
