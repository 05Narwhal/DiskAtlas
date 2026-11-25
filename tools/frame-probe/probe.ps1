# S2 measurement: DwmFlush cadence (GPUI's frame clock) and the app's shown fps, windowed vs fullscreen.
param([string]$Exe, [string]$Folder, [string]$Out, [int]$Seconds = 10, [string]$Shot)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
public static class Probe {
    [DllImport("dwmapi.dll")] static extern int DwmFlush();
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO p);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte sc, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct DEVMODE {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName;
        public short dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra; public int dmFields;
        public int x, y, o, f; public short c, d, yr, tt, col;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName;
        public short lp; public int bpp, pw, ph, df, freq;
        public int a, b, c2, d2, e, f2, g, h; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettings(string dev, int mode, ref DEVMODE dm);
    public static int Refresh() { var d = new DEVMODE(); d.dmSize = (short)Marshal.SizeOf(typeof(DEVMODE)); return EnumDisplaySettings(null, -1, ref d) ? d.freq : -1; }
    public static uint IdleMs() { var i = new LASTINPUTINFO(); i.cbSize = 8; GetLastInputInfo(ref i); return (uint)Environment.TickCount - i.dwTime; }
    public static void Key(byte vk, bool ext) { uint e = ext ? 1u : 0u; keybd_event(vk, 0, e, UIntPtr.Zero); keybd_event(vk, 0, e | 2, UIntPtr.Zero); }
    public static uint ForegroundPid() { uint p; GetWindowThreadProcessId(GetForegroundWindow(), out p); return p; }
    public static void Focus(IntPtr h) { keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); SetForegroundWindow(h); }
    public static List<string> Windows(uint pid) {
        var o = new List<string>();
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) {
            var s = new StringBuilder(256); GetWindowText(h, s, 256); RECT r; GetWindowRect(h, out r);
            o.Add(h.ToInt64() + "|" + s + "|" + r.L + "," + r.T + "," + r.R + "," + r.B); } return true; }, IntPtr.Zero);
        return o; }
    // Intervals between DwmFlush returns, in ms.
    public static double[] Flushes(int seconds) {
        var o = new List<double>(); var sw = Stopwatch.StartNew(); double last = 0;
        while (sw.Elapsed.TotalSeconds < seconds) { DwmFlush(); double t = sw.Elapsed.TotalMilliseconds; o.Add(t - last); last = t; }
        o.RemoveAt(0); return o.ToArray(); }
}
'@
function Stats($name, [double[]]$a) {
    $s = $a | Sort-Object; $n = $s.Count
    $hist = $a | Group-Object { [math]::Round($_ / 2) * 2 } | Sort-Object { [double]$_.Name } | ForEach-Object { "$($_.Name)ms:$($_.Count)" }
    "{0}: n={1} mean={2:N2} p5={3:N2} p50={4:N2} p95={5:N2} max={6:N2} | {7}" -f $name, $n, ($a | Measure-Object -Average).Average, $s[[int]($n*0.05)], $s[[int]($n*0.5)], $s[[int]($n*0.95)], $s[-1], ($hist -join ' ')
}
function Wait-Idle { while ([Probe]::IdleMs() -lt 4000) { Start-Sleep -Milliseconds 500 } }
$log = New-Object System.Collections.Generic.List[string]
$log.Add("refresh(EnumDisplaySettings)=$([Probe]::Refresh())")
$log.Add((Stats 'desktop-idle' ([Probe]::Flushes(5))))
$env:RUST_LOG = 'info,disk_atlas=debug'
$p = Start-Process -FilePath $Exe -ArgumentList "`"$Folder`"" -PassThru
try {
    $main = $null
    for ($i = 0; $i -lt 100 -and -not $main; $i++) { Start-Sleep -Milliseconds 200; $w = [Probe]::Windows([uint32]$p.Id); if ($w.Count) { $main = $w[0] } }
    if (-not $main) { throw 'no window' }
    Start-Sleep 3
    Wait-Idle
    [Probe]::Focus([IntPtr][long]($main.Split('|')[0])); Start-Sleep -Milliseconds 400
    [Probe]::Key(0x24, $true); Start-Sleep -Milliseconds 300   # Home: first item
    [Probe]::Key(0x20, $false); Start-Sleep 4                  # Space: Quick Look, plays on open
    $log.Add("windows: " + ([Probe]::Windows([uint32]$p.Id) -join ' ;; '))
    $log.Add("fg-is-app=$([Probe]::ForegroundPid() -eq $p.Id)")
    $log.Add((Stats 'windowed-playing' ([Probe]::Flushes($Seconds))))
    Wait-Idle
    [Probe]::Key(0x7A, $false); Start-Sleep 3                  # F11: full screen
    $log.Add("windows: " + ([Probe]::Windows([uint32]$p.Id) -join ' ;; '))
    $log.Add("fg-is-app=$([Probe]::ForegroundPid() -eq $p.Id)")
    $log.Add((Stats 'fullscreen-playing' ([Probe]::Flushes($Seconds))))
    Wait-Idle
    [Probe]::Key(0x20, $false); Start-Sleep 2                  # Space: pause, in full screen
    $log.Add((Stats 'fullscreen-paused' ([Probe]::Flushes(5))))
    [Probe]::Key(0x1B, $false); Start-Sleep 2                  # Esc: leave full screen
    $log.Add((Stats 'windowed-paused' ([Probe]::Flushes(5))))
} finally {
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    $log | Set-Content $Out
    $log
}
