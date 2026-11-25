# X7 item 4, step 1: is the tearing band in the composed picture? Plays the first file of <Folder> in
# Quick Look, then grabs a vertical strip of the Quick Look window with ffmpeg's ddagrab (Desktop
# Duplication: what DWM composed, before scan-out) as raw BGRA, windowed and then full screen.
# tear.py reads the .raw files. Keys are sent only after 4 s with no user input.
# -Full: full screen only, entered 1 s after Quick Look opens (for a short clip).
param([string]$Exe, [string]$Folder, [string]$Ffmpeg, [string]$Out, [int]$Seconds = 6, [int]$Width = 256, [switch]$Full)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class TProbe {
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO p);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte sc, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    public static uint IdleMs() { var i = new LASTINPUTINFO(); i.cbSize = 8; GetLastInputInfo(ref i); return (uint)Environment.TickCount - i.dwTime; }
    public static void Key(byte vk, bool ext) { uint e = ext ? 1u : 0u; keybd_event(vk, 0, e, UIntPtr.Zero); keybd_event(vk, 0, e | 2, UIntPtr.Zero); }
    public static void Focus(IntPtr h) { keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); SetForegroundWindow(h); }
    // Visible windows of the process as "hwnd|title|l,t,r,b", in Z-order (topmost first).
    public static List<string> Windows(uint pid) {
        var o = new List<string>();
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) {
            var s = new StringBuilder(256); GetWindowText(h, s, 256); RECT r; GetWindowRect(h, out r);
            o.Add(h.ToInt64() + "|" + s + "|" + r.L + "," + r.T + "," + r.R + "," + r.B); } return true; }, IntPtr.Zero);
        return o; }
}
'@
[void][TProbe]::SetProcessDpiAwarenessContext([IntPtr]-4)   # per-monitor v2: physical pixels, as ddagrab
function Wait-Idle { while ([TProbe]::IdleMs() -lt 4000) { Start-Sleep -Milliseconds 500 } }
function Grab($phase, $rect) {
    $l, $t, $r, $b = $rect.Split(',') | ForEach-Object { [int]$_ }
    $l = [math]::Max($l, 0); $t = [math]::Max($t, 0)
    $h = [math]::Min($b, 1080) - $t; $h -= $h % 2
    $x = [int](($l + $r) / 2 - $Width / 2)
    $raw = "$Out.$phase.raw"
    & $Ffmpeg -hide_banner -loglevel error -y -f lavfi -i "ddagrab=output_idx=0:framerate=60:draw_mouse=0:offset_x=$($x):offset_y=$($t):video_size=$($Width)x$($h)" `
        -t $Seconds -vf 'hwdownload,format=bgra' -f rawvideo $raw
    "$phase w=$Width h=$h x=$x y=$t raw=$raw"
}
$log = New-Object System.Collections.Generic.List[string]
$p = Start-Process -FilePath $Exe -ArgumentList "`"$Folder`"" -PassThru
try {
    $main = $null
    for ($i = 0; $i -lt 100 -and -not $main; $i++) { Start-Sleep -Milliseconds 200; $w = [TProbe]::Windows([uint32]$p.Id); if ($w.Count) { $main = $w[0] } }
    if (-not $main) { throw 'no window' }
    Start-Sleep 3
    Wait-Idle
    [TProbe]::Focus([IntPtr][long]($main.Split('|')[0])); Start-Sleep -Milliseconds 400
    [TProbe]::Key(0x24, $true); Start-Sleep -Milliseconds 300   # Home: first item
    [TProbe]::Key(0x20, $false); Start-Sleep $(if ($Full) { 1 } else { 4 })   # Space: Quick Look, plays on open
    $w = [TProbe]::Windows([uint32]$p.Id); $log.Add("windows: " + ($w -join ' ;; '))
    $ql = $w | Where-Object { $_ -ne $main } | Select-Object -First 1
    if (-not $ql) { throw 'no Quick Look window' }
    if (-not $Full) { $log.Add((Grab 'windowed' $ql.Split('|')[2])); Wait-Idle }
    [TProbe]::Key(0x7A, $false); Start-Sleep 3                  # F11: full screen
    $w = [TProbe]::Windows([uint32]$p.Id); $log.Add("windows: " + ($w -join ' ;; '))
    $fs = $w | Where-Object { $_.Split('|')[0] -eq $ql.Split('|')[0] } | Select-Object -First 1
    $log.Add((Grab 'fullscreen' $fs.Split('|')[2]))
} finally {
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    $log | Set-Content "$Out.txt"
    $log
}
