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

# The instance's windows that are on a desktop: visible and not cloaked. A test instance has none,
# and is never in front.
Add-Type -Namespace AtlasSmoke -Name Win -MemberDefinition @'
public delegate bool Each(System.IntPtr w, System.IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumWindows(Each each, System.IntPtr l);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr w, out uint pid);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr w);
[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(System.IntPtr w, int what, out int value, int size);
public static int Shown(uint pid) {
    int count = 0;
    EnumWindows((w, l) => {
        uint owner; GetWindowThreadProcessId(w, out owner);
        int cloaked = 0; DwmGetWindowAttribute(w, 14, out cloaked, 4);
        if (owner == pid && IsWindowVisible(w) && cloaked == 0) count++;
        return true;
    }, System.IntPtr.Zero);
    return count;
}
public static uint Front() { uint pid; GetWindowThreadProcessId(GetForegroundWindow(), out pid); return pid; }
// Polls every millisecond or so, so a window that flashes up for a moment is still seen.
static volatile bool watching;
static System.Threading.Thread watcher;
public static int ShownSeen, FrontSeen;
public static volatile uint Target;
public static void Watch() {
    watching = true;
    watcher = new System.Threading.Thread(() => {
        while (watching) {
            uint pid = Target;
            if (pid != 0 && Shown(pid) > 0) ShownSeen++;
            if (pid != 0 && Front() == pid) FrontSeen++;
            System.Threading.Thread.Sleep(1);
        }
    });
    watcher.IsBackground = true;
    watcher.Start();
}
public static void Stop() { watching = false; if (watcher != null) watcher.Join(); }
'@

# Watched from before the launch: the main window is the first that could show or take the front.
[AtlasSmoke.Win]::Watch()
$proc = Start-Process -FilePath (Resolve-Path $Exe) -PassThru
[AtlasSmoke.Win]::Target = $proc.Id
$fail = @()
function Check($what, $ok) { if ($ok) { "ok   $what" } else { $script:fail += $what; "FAIL $what" } }
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(40)
    while ($true) {
        try { $r = Send-Atlas @{ cmd = 'ping' } -TimeoutMs 1000; if ($r.windows -ge 1) { break } } catch {}
        if ([DateTime]::UtcNow -gt $deadline) { throw 'the app never answered' }
        Start-Sleep -Milliseconds 200
    }
    # A confined instance never lists the real Home: its first folder is the test root.
    $s = Wait-AtlasIdle
    Check 'starts in the test root' ($s.crumbs[-1] -eq (Split-Path -Leaf $env:DISK_ATLAS_TEST_ROOT))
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
    $null = Send-Atlas @{ cmd = 'search'; text = '' }
    $null = Wait-AtlasIdle
    function Refused($request) { try { $null = Send-Atlas $request; $false } catch { $true } }
    Check 'new_folder refused without writes' (Refused @{ cmd = 'command'; id_of = 'new_folder' })
    Check 'paste refused' (Refused @{ cmd = 'command'; id_of = 'paste' })
    # The other windows: each opens cloaked, and shows in `other_windows` and in a shot.
    $null = Send-Atlas @{ cmd = 'select'; name = 'beta.txt' }
    foreach ($one in @(@('quick_look', 'quick_look'), @('open_settings', 'settings'), @('properties', 'properties'))) {
        $command, $window = $one
        $null = Send-Atlas @{ cmd = 'command'; id_of = $command }
        Start-Sleep -Milliseconds 1500
        $s = Send-Atlas @{ cmd = 'state' }
        Check "$window window is open" (@($s.other_windows) -contains $window)
        $shot = Send-Atlas @{ cmd = 'shot'; name = "smoke-$window"; window = $window }
        Check "$window shot is a PNG file" ((Get-Item $shot.path).Length -gt 5000)
    }
    # A window opened again is as big as before: its bounds are remembered and restored.
    $sizes = foreach ($round in 1..3) {
        $null = Send-Atlas @{ cmd = 'command'; id_of = 'quick_look' }
        Start-Sleep -Milliseconds 1500
        if (@((Send-Atlas @{ cmd = 'state' }).other_windows) -notcontains 'quick_look') {
            $null = Send-Atlas @{ cmd = 'command'; id_of = 'quick_look' }
            Start-Sleep -Milliseconds 1500
        }
        $shot = Send-Atlas @{ cmd = 'shot'; name = "smoke-again-$round"; window = 'quick_look' }
        "$($shot.width)x$($shot.height)"
    }
    Check "a window opened again keeps its size ($($sizes -join ', '))" (@($sizes | Select-Object -Unique).Count -eq 1)
    # Asking for Settings again must not bring it forward.
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'open_settings' }
    Start-Sleep -Milliseconds 500
    [AtlasSmoke.Win]::Stop()
    Check 'no window was ever on screen' ([AtlasSmoke.Win]::ShownSeen -eq 0)
    Check 'the instance was never in front' ([AtlasSmoke.Win]::FrontSeen -eq 0)
    "     (samples on screen: $([AtlasSmoke.Win]::ShownSeen), in front: $([AtlasSmoke.Win]::FrontSeen))"
    # A command the view shown does not take is an error, not silently lost.
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'show_space_map' }
    Start-Sleep -Milliseconds 800
    Check 'view is the space map' ((Send-Atlas @{ cmd = 'state' }).view -eq 'space_map')
    Check 'select_all is refused in the space map' (Refused @{ cmd = 'command'; id_of = 'select_all' })
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'show_list' }
    Start-Sleep -Milliseconds 800
    Check 'show_list leaves the space map' ((Send-Atlas @{ cmd = 'state' }).view -eq 'list')
    $cache = (Get-ChildItem -Recurse -File "$scratch\local" -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
    Check 'no drive was indexed (cache under 5 MB)' ($cache -lt 5MB)
} finally {
    [AtlasSmoke.Win]::Stop()
    if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}
if ($fail) { throw "failed: $($fail -join '; ')" }
'smoke test passed'
