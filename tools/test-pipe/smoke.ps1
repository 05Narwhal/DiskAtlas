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
[DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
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
function RefusedWith($request, $why) { try { $null = Send-Atlas $request; $false } catch { "$_" -like $why } }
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
    # Without writes, a menu item and a rename that change files are refused too.
    $null = Send-Atlas @{ cmd = 'menu'; name = 'beta.txt' }
    Check 'menu_pick Duplicate refused without writes' (Refused @{ cmd = 'menu_pick'; label = 'Duplicate'; submenu = 'More' })
    Check 'name_edit refused without writes' (Refused @{ cmd = 'name_edit'; text = 'other.txt' })
    $cache = (Get-ChildItem -Recurse -File "$scratch\local" -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
    Check 'no drive was indexed (cache under 5 MB)' ($cache -lt 5MB)

    # A second instance that may write, for the commands that change files or ask something.
    Stop-Process -Id $proc.Id -Force
    $null = New-Item -ItemType Directory -Force "$scratch\write\sub", "$scratch\appdata2", "$scratch\local2"
    'one' | Set-Content "$scratch\write\one.txt"
    # 239 bytes made with `7z a -mhe=on -ppipepass`: one file, inside.txt, names encrypted.
    [IO.File]::WriteAllBytes("$scratch\write\locked.7z", [Convert]::FromBase64String('N3q8ryccAARDLceKoAAAAAAAAAAvAAAAAAAAADGOeGsRIrRU8XKIVbZlqqVoqL6YwPQbTcAIAEydVZlQs1YITFE+i674TTHjUv+siJF2Sbk6F58NsrozdX0edAXqcxPCp88niPZGftfUriWUMKOhGWl6L7xyO42rc+StKvY3Wpk6umpg5L7dGxrYr5oHNSIhBHfpaP5I5GoXf2blRXQPeb1m45xW2nQhF3M1XlZNO6FYP6rZa9y4qu7k+8w4W9vOFwYgAQmAgAAHCwEAASQG8QcBElMP6ZDVQEGlljxXPuRL1VAF/wxyCgGMm1HRAAA='))
    $env:DISK_ATLAS_INSTANCE = $tag + 'w'
    $env:DISK_ATLAS_TEST_ROOT = "$scratch\write"
    $env:DISK_ATLAS_TEST_ALLOW_WRITES = '1'
    $env:APPDATA = "$scratch\appdata2"
    $env:LOCALAPPDATA = "$scratch\local2"
    [AtlasSmoke.Win]::Watch()
    $proc = Start-Process -FilePath (Resolve-Path $Exe) -PassThru
    [AtlasSmoke.Win]::Target = $proc.Id
    $deadline = [DateTime]::UtcNow.AddSeconds(40)
    while ($true) {
        try { $r = Send-Atlas @{ cmd = 'ping' } -TimeoutMs 1000; if ($r.windows -ge 1) { break } } catch {}
        if ([DateTime]::UtcNow -gt $deadline) { throw 'the second instance never answered' }
        Start-Sleep -Milliseconds 200
    }
    $null = Wait-AtlasIdle

    # menu, menu_pick
    $r = Send-Atlas @{ cmd = 'menu'; name = 'one.txt' }
    Check 'the row menu lists Quick Look and More' (@($r.menu.label) -contains 'Quick Look' -and @($r.menu.label) -contains 'More')
    Check 'menu_pick refuses Copy as path (the system clipboard)' (Refused @{ cmd = 'menu_pick'; label = 'Copy as path' })
    $null = Send-Atlas @{ cmd = 'menu_pick'; label = 'Duplicate'; submenu = 'More' }
    $null = Wait-AtlasState { $_.rows -eq 4 -and -not $_.busy } 'the duplicate'
    Check 'menu_pick Duplicate makes a copy' (@(Get-ChildItem "$scratch\write\one*.txt").Count -eq 2)
    $r = Send-Atlas @{ cmd = 'menu' }
    Check 'the folder menu offers New folder' (@($r.menu.label) -contains 'New folder')

    # copy and paste on the instance's own clipboard, `enter` between them
    # The system clipboard is the person's: its number does not move while the instance copies.
    $before = [AtlasSmoke.Win]::GetClipboardSequenceNumber()
    $null = Send-Atlas @{ cmd = 'select'; name = 'one.txt' }
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'copy' }
    Check 'copy leaves the system clipboard alone' ([AtlasSmoke.Win]::GetClipboardSequenceNumber() -eq $before)
    $null = Send-Atlas @{ cmd = 'enter'; name = 'sub' }
    $s = Wait-AtlasState { $_.load -eq 'ready' -and $_.crumbs[-1] -eq 'sub' } 'going into sub'
    Check 'enter goes into a folder' ($s.rows -eq 0)
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'paste' }
    $null = Wait-AtlasState { $_.rows -eq 1 -and -not $_.busy } 'the paste'
    Check 'paste copies the file' (Test-Path "$scratch\write\sub\one.txt")

    # answer: pasting it again asks what to do
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'paste' }
    $s = Wait-AtlasState { $null -ne $_.dialog } 'the conflict dialog'
    Check 'the conflict shows in state.dialog' (@($s.dialog.buttons) -contains 'Let me decide for each file')
    Check 'answer refuses a button that is not there' (Refused @{ cmd = 'answer'; button = 'No such button' })
    Check 'answer refuses a tick where there is nothing to tick' (Refused @{ cmd = 'answer'; button = 'Cancel'; tick = 'both' })
    $null = Send-Atlas @{ cmd = 'answer'; button = 'Let me decide for each file' }
    $null = Wait-AtlasState { $null -ne $_.dialog -and $_.dialog.chooser } 'the conflict chooser'
    $null = Send-Atlas @{ cmd = 'answer'; button = 'Continue'; tick = 'both' }
    $null = Wait-AtlasState { $null -eq $_.dialog -and -not $_.busy -and $_.rows -eq 2 } 'keeping both'
    Check 'answer keeps both files' (@(Get-ChildItem "$scratch\write\sub").Count -eq 2)

    # name_edit
    $null = Send-Atlas @{ cmd = 'select'; name = 'one.txt' }
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'rename' }
    $s = Wait-AtlasState { $null -ne $_.name_edit } 'the name editor'
    Check 'rename shows in state.name_edit' ($s.name_edit.name -eq 'one.txt')
    $null = Send-Atlas @{ cmd = 'name_edit'; text = 'renamed.txt' }
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    while (-not (Test-Path "$scratch\write\sub\renamed.txt") -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 100 }
    Check 'name_edit renames the file' ((Test-Path "$scratch\write\sub\renamed.txt") -and -not (Test-Path "$scratch\write\sub\one.txt"))

    # cut and paste_into, and what they refuse. `way-out` is a junction that leaves the root.
    $null = New-Item -ItemType Directory -Force "$scratch\write\into", "$scratch\outside\kept"
    $null = New-Item -ItemType Junction -Path "$scratch\write\way-out" -Target "$scratch\outside"
    'move me' | Set-Content "$scratch\write\move.txt"
    $null = Send-Atlas @{ cmd = 'open'; path = "$scratch\write" }
    $null = Wait-AtlasState { $_.load -eq 'ready' -and $_.crumbs[-1] -eq 'write' -and $_.rows -ge 6 } 'the new items in the root'
    $before = [AtlasSmoke.Win]::GetClipboardSequenceNumber()
    $null = Send-Atlas @{ cmd = 'select'; name = 'move.txt' }
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'cut' }
    Check 'cut leaves the system clipboard alone' ([AtlasSmoke.Win]::GetClipboardSequenceNumber() -eq $before)
    $null = Send-Atlas @{ cmd = 'select'; name = 'into' }
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'paste_into' }
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    while ((Test-Path "$scratch\write\move.txt") -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 100 }
    Check 'cut and paste_into move the file' ((Test-Path "$scratch\write\into\move.txt") -and -not (Test-Path "$scratch\write\move.txt"))
    $null = Wait-AtlasState { -not $_.busy } 'the move ending'
    $null = Send-Atlas @{ cmd = 'select'; name = 'one.txt' }
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'copy' }
    $null = Send-Atlas @{ cmd = 'select'; name = 'way-out' }
    Check 'paste_into refuses a junction' (RefusedWith @{ cmd = 'command'; id_of = 'paste_into' } '*through a link*')
    $null = Send-Atlas @{ cmd = 'enter'; name = 'way-out' }
    $null = Wait-AtlasState { $_.load -eq 'ready' -and $_.crumbs[-1] -eq 'way-out' } 'going through the junction'
    Check 'paste refused behind a junction' (RefusedWith @{ cmd = 'command'; id_of = 'paste' } '*not below*')
    # A cut there would move files from outside the root at the next paste.
    $null = Send-Atlas @{ cmd = 'select'; name = 'kept' }
    Check 'cut refused behind a junction' (RefusedWith @{ cmd = 'command'; id_of = 'cut' } '*not below*')
    $null = Send-Atlas @{ cmd = 'open'; path = "$scratch\write" }
    $null = Wait-AtlasState { $_.load -eq 'ready' -and $_.crumbs[-1] -eq 'write' } 'back to the root'
    Check 'nothing was written outside the root' (@(Get-ChildItem "$scratch\outside").Count -eq 1)
    # The junction goes before the folder is removed, so nothing is deleted through it.
    (Get-Item "$scratch\write\way-out").Delete()

    # password: a 7z whose names are encrypted asks when it is entered
    $null = Send-Atlas @{ cmd = 'open'; path = "$scratch\write" }
    $null = Wait-AtlasState { $_.load -eq 'ready' -and $_.crumbs[-1] -eq 'write' } 'back to the root'
    $null = Send-Atlas @{ cmd = 'enter'; name = 'locked.7z' }
    $s = Wait-AtlasState { $null -ne $_.prompt } 'the password question'
    Check 'the archive asks for a password' ($s.prompt.kind -eq 'archive' -and -not $s.prompt.wrong)
    $null = Send-Atlas @{ cmd = 'password'; text = 'not it' }
    $s = Wait-AtlasState { $null -ne $_.prompt -and $_.prompt.wrong -and -not $_.prompt.trying } 'the wrong password'
    Check 'a wrong password is said to be wrong' $s.prompt.wrong
    $null = Send-Atlas @{ cmd = 'password'; text = 'pipepass' }
    $null = Wait-AtlasState { $null -eq $_.prompt -and $_.load -eq 'ready' -and $_.rows -eq 1 } 'the archive opening'
    $null = Send-Atlas @{ cmd = 'select'; name = 'inside.txt' }
    Check 'the password opens the archive' ((Send-Atlas @{ cmd = 'state' }).selected[0].name -eq 'inside.txt')

    # settings: the storage page
    $null = Send-Atlas @{ cmd = 'settings'; section = 'storage' }
    $s = Wait-AtlasState { $null -ne $_.settings -and $_.settings.section -eq 'storage' } 'the storage page'
    Check 'settings opens the storage page' ($null -ne $s.settings.storage)
    Start-Sleep -Milliseconds 800
    $shot = Send-Atlas @{ cmd = 'shot'; name = 'smoke-storage'; window = 'settings' }
    Check 'storage page shot is a PNG file' ((Get-Item $shot.path).Length -gt 5000)

    # A second main window, named by `main`.
    $first = (Send-Atlas @{ cmd = 'state' }).main
    $null = Send-Atlas @{ cmd = 'command'; id_of = 'new_window' }
    $s = Wait-AtlasState { @($_.main_windows).Count -eq 2 } 'the second window'
    $second = @($s.main_windows) | Where-Object { $_ -ne $first } | Select-Object -First 1
    $null = Send-Atlas @{ cmd = 'open'; path = "$scratch\write\sub"; main = $second }
    $s = Wait-AtlasState { $_.load -eq 'ready' -and $_.crumbs[-1] -eq 'sub' } 'the second window opening sub' -Request @{ cmd = 'state'; main = $second }
    $one = Send-Atlas @{ cmd = 'state'; main = $first }
    Check 'each window is driven by its id' ($s.main -eq $second -and $one.crumbs[-1] -ne 'sub')
    Check 'an unknown window id is refused' (Refused @{ cmd = 'state'; main = 12345 })

    [AtlasSmoke.Win]::Stop()
    Check 'the writing instance was never on screen or in front' ([AtlasSmoke.Win]::ShownSeen -eq 0 -and [AtlasSmoke.Win]::FrontSeen -eq 0)
} finally {
    [AtlasSmoke.Win]::Stop()
    if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
    Start-Sleep -Milliseconds 500
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}
if ($fail) { throw "failed: $($fail -join '; ')" }
'smoke test passed'
