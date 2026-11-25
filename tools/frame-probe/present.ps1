# S2 measurement: a PresentMon trace of the Quick Look window, windowed vs full screen, with phase marks.
# PresentMon (Intel, MIT) is not shipped or downloaded by this script: pass the path of PresentMon-2.x-x64.exe.
# Keys and mouse are sent only after 4 s with no user input. Writes <Out>.csv (PresentMon) and <Out>.phases.txt.
param([string]$Exe, [string]$Folder, [string]$PresentMon, [string]$Out, [int]$Seconds = 10, [switch]$Orbit, [string]$Ffmpeg, [switch]$Shrink)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
public static class PProbe {
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO p);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte sc, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, int dx, int dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    // The shell's view: 2 = busy (a full-screen app), 3 = D3D full screen, 5 = accepts notifications.
    [DllImport("shell32.dll")] static extern int SHQueryUserNotificationState(out int s);
    public static int Shell() { int s; SHQueryUserNotificationState(out s); return s; }
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int ht, uint f);
    // -Shrink: the window one pixel short of its rectangle at the bottom (SWP_NOZORDER | SWP_NOACTIVATE).
    public static bool Resize(IntPtr h, int dh) { RECT r; GetWindowRect(h, out r); return SetWindowPos(h, IntPtr.Zero, r.L, r.T, r.R - r.L, r.B - r.T + dh, 0x14); }
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    public static uint IdleMs() { var i = new LASTINPUTINFO(); i.cbSize = 8; GetLastInputInfo(ref i); return (uint)Environment.TickCount - i.dwTime; }
    public static void Key(byte vk, bool ext) { uint e = ext ? 1u : 0u; keybd_event(vk, 0, e, UIntPtr.Zero); keybd_event(vk, 0, e | 2, UIntPtr.Zero); }
    public static void Move(int x, int y) { SetCursorPos(x, y); }
    public static void Down() { mouse_event(2, 0, 0, 0, UIntPtr.Zero); }
    public static void Up() { mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
    public static uint ForegroundPid() { uint p; GetWindowThreadProcessId(GetForegroundWindow(), out p); return p; }
    public static void Focus(IntPtr h) { keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); SetForegroundWindow(h); }
    public static List<string> Windows(uint pid) {
        var o = new List<string>();
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) {
            var s = new StringBuilder(256); GetWindowText(h, s, 256); RECT r; GetWindowRect(h, out r);
            o.Add(h.ToInt64() + "|" + s + "|" + r.L + "," + r.T + "," + r.R + "," + r.B); } return true; }, IntPtr.Zero);
        return o; }
    // QPC now, in ms (the clock PresentMon's --qpc_time_ms column uses).
    public static double QpcMs() { return Stopwatch.GetTimestamp() * 1000.0 / Stopwatch.Frequency; }
}
'@
function Wait-Idle { while ([PProbe]::IdleMs() -lt 4000) { Start-Sleep -Milliseconds 500 } }
$phases = New-Object System.Collections.Generic.List[string]
function Mark($name) { $phases.Add(('{0:F3} {1}' -f [PProbe]::QpcMs(), $name)) }
# What reached the screen: desktop duplication of a 320x240 patch at the Quick Look centre, duplicates
# dropped (mpdecimate), one showinfo line per changed frame into <Out>.<name>.cap.txt.
function Capture($name, $s) {
    $w = [PProbe]::Windows([uint32]$app.Id) | Where-Object { $_ -match '\|Quick Look\|' } | Select-Object -First 1
    $r = $w.Split('|')[2].Split(',') | ForEach-Object { [int]$_ }
    $x = [int](($r[0] + $r[2]) / 2) - 160; $y = [int](($r[1] + $r[3]) / 2) - 120
    $ErrorActionPreference = 'Continue'   # ffmpeg logs to stderr; PowerShell 5 would stop on it
    & $Ffmpeg -hide_banner -nostats -f lavfi -i "ddagrab=output_idx=0:framerate=60:offset_x=$($x):offset_y=$($y):video_size=320x240" `
        -t $s -vf 'hwdownload,format=bgra,mpdecimate,showinfo' -f null - 2>&1 |
        ForEach-Object { "$_" } | Where-Object { $_ -match 'showinfo.*pts_time' } | Set-Content "$Out.$name.cap.txt"
}
# Hold still for $s seconds (capturing the screen when -Ffmpeg is given), or (-Orbit) drag across the window centre.
function Hold($s, $name) {
    if (-not $Orbit) { if ($Ffmpeg) { Capture $name $s } else { Start-Sleep $s }; return }
    $w = [PProbe]::Windows([uint32]$app.Id) | Where-Object { $_ -match '\|Quick Look\|' } | Select-Object -First 1
    $r = $w.Split('|')[2].Split(',') | ForEach-Object { [int]$_ }
    $cx = [int](($r[0] + $r[2]) / 2); $cy = [int](($r[1] + $r[3]) / 2)
    [PProbe]::Move($cx, $cy); [PProbe]::Down()
    $sw = [Diagnostics.Stopwatch]::StartNew(); $i = 0
    while ($sw.Elapsed.TotalSeconds -lt $s) { $i++; [PProbe]::Move($cx + [int](200 * [math]::Sin($i / 30.0)), $cy); Start-Sleep -Milliseconds 8 }
    [PProbe]::Up()
}
$env:RUST_LOG = 'info,disk_atlas=debug'
$app = Start-Process -FilePath $Exe -ArgumentList "`"$Folder`"" -PassThru
$pm = $null
try {
    $main = $null
    for ($i = 0; $i -lt 100 -and -not $main; $i++) { Start-Sleep -Milliseconds 200; $w = [PProbe]::Windows([uint32]$app.Id); if ($w.Count) { $main = $w[0] } }
    if (-not $main) { throw 'no window' }
    if ($PresentMon) { $pm = Start-Process -FilePath $PresentMon -PassThru -WindowStyle Hidden -ArgumentList @(
        '--process_id', $app.Id, '--output_file', "`"$Out.csv`"", '--qpc_time_ms', '--write_display_metadata',
        '--session_name', 'DiskAtlasS2', '--stop_existing_session', '--no_console_stats', '--terminate_on_proc_exit') }
    Start-Sleep 3
    Wait-Idle
    [PProbe]::Focus([IntPtr][long]($main.Split('|')[0])); Start-Sleep -Milliseconds 400
    [PProbe]::Key(0x24, $true); Start-Sleep -Milliseconds 300   # Home: first item
    [PProbe]::Key(0x20, $false); Start-Sleep 4                  # Space: Quick Look (media plays on open)
    $phases.Add("windows: " + ([PProbe]::Windows([uint32]$app.Id) -join ' ;; '))
    $phases.Add("windowed shell-state=$([PProbe]::Shell())")
    Mark 'windowed'; Hold $Seconds 'windowed'
    Wait-Idle
    # The user may have clicked elsewhere meanwhile: F11 must reach Quick Look.
    $ql = [IntPtr][long](([PProbe]::Windows([uint32]$app.Id) | Where-Object { $_ -match '\|Quick Look\|' } | Select-Object -First 1).Split('|')[0])
    [PProbe]::Focus($ql); Start-Sleep -Milliseconds 400
    [PProbe]::Key(0x7A, $false); Mark 'to-fullscreen'; Start-Sleep 3   # F11
    $phases.Add("windows: " + ([PProbe]::Windows([uint32]$app.Id) -join ' ;; '))
    $phases.Add("fg-is-app=$([PProbe]::ForegroundPid() -eq $app.Id) shell-state=$([PProbe]::Shell())")
    Mark 'fullscreen'; Hold $Seconds 'fullscreen'
    if ($Shrink) {
        $ql = [IntPtr][long](([PProbe]::Windows([uint32]$app.Id) | Where-Object { $_ -match '\|Quick Look\|' } | Select-Object -First 1).Split('|')[0])
        $phases.Add("shrink=$([PProbe]::Resize($ql, -1)) " + ([PProbe]::Windows([uint32]$app.Id) -join ' ;; ')); Start-Sleep 2
        $phases.Add("shrunk shell-state=$([PProbe]::Shell())")
        Mark 'fullscreen-shrunk'; Hold $Seconds 'fullscreen-shrunk'
        $phases.Add("grow=$([PProbe]::Resize($ql, 1))"); Start-Sleep 2
        Mark 'fullscreen-again'; Hold $Seconds 'fullscreen-again'
    }
    Wait-Idle
    # Pointer wakes the controls, then they fade and the cursor hides.
    Mark 'fullscreen-pointer'; [PProbe]::Move(900, 500); Start-Sleep -Milliseconds 200; [PProbe]::Move(960, 540); Start-Sleep 6
    Wait-Idle
    if (-not $Orbit) { [PProbe]::Key(0x20, $false) }             # Space: pause
    Mark 'fullscreen-paused'; Start-Sleep 5
    [PProbe]::Key(0x1B, $false); Mark 'to-windowed'; Start-Sleep 2   # Esc
    Mark 'windowed-paused'; Start-Sleep 4
    Mark 'end'
} finally {
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    if ($pm) { if (-not $pm.WaitForExit(10000)) { Stop-Process -Id $pm.Id -Force -ErrorAction SilentlyContinue } }
    $phases | Set-Content "$Out.phases.txt"
    $phases
}
