# U2 checks: the full screen backdrop. Keys only after 4 s of idle input.
param([string]$Exe, [string]$Folder, [string]$Shots)
$ErrorActionPreference = 'Stop'
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Text;
public static class BProbe {
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO p);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte sc, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
    [DllImport("shell32.dll")] static extern int SHQueryUserNotificationState(out int s);
    public static int Shell() { int s; SHQueryUserNotificationState(out s); return s; }
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    public static uint IdleMs() { var i = new LASTINPUTINFO(); i.cbSize = 8; GetLastInputInfo(ref i); return (uint)Environment.TickCount - i.dwTime; }
    public static void Key(byte vk, bool ext) { uint e = ext ? 1u : 0u; keybd_event(vk, 0, e, UIntPtr.Zero); keybd_event(vk, 0, e | 2, UIntPtr.Zero); }
    public static void Down(byte vk) { keybd_event(vk, 0, 0, UIntPtr.Zero); }
    public static void Up(byte vk) { keybd_event(vk, 0, 2, UIntPtr.Zero); }
    public static void Focus(IntPtr h) { keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); SetForegroundWindow(h); }
    public static IntPtr Fg() { return GetForegroundWindow(); }
    public static IntPtr Next(IntPtr h) { return GetWindow(h, 2); }
    public static string Describe(IntPtr h) {
        var s = new StringBuilder(256); GetWindowText(h, s, 256); var c = new StringBuilder(256); GetClassName(h, c, 256); RECT r; GetWindowRect(h, out r);
        return h.ToInt64() + "|" + s + "|" + c + "|" + r.L + "," + r.T + "," + r.R + "," + r.B + "|vis=" + IsWindowVisible(h) + "|icon=" + IsIconic(h) + "|ex=0x" + GetWindowLong(h, -20).ToString("x"); }
    // Every top-level window of the process, visible or not.
    public static List<string> Windows(uint pid) {
        var o = new List<string>();
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid) { var c = new StringBuilder(256); GetClassName(h, c, 256);
            if (IsWindowVisible(h) || c.ToString() == "DiskAtlasFullScreenBackdrop") o.Add(Describe(h)); } return true; }, IntPtr.Zero);
        return o; }
    public static IntPtr Find(uint pid, string title) {
        IntPtr f = IntPtr.Zero;
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); var s = new StringBuilder(256); GetWindowText(h, s, 256);
            if (p == pid && IsWindowVisible(h) && s.ToString() == title) { f = h; return false; } return true; }, IntPtr.Zero);
        return f; }
    // Grabs the primary screen; returns how many pixels of the bottom row are not black.
    public static string Grab(string path, int w, int hgt) {
        using (var b = new Bitmap(w, hgt)) { using (var g = Graphics.FromImage(b)) g.CopyFromScreen(0, 0, 0, 0, b.Size);
            int lit = 0; for (int x = 0; x < w; x++) { var c = b.GetPixel(x, hgt - 1); if (c.R + c.G + c.B > 24) lit++; }
            int lit2 = 0; for (int x = 0; x < w; x++) { var c = b.GetPixel(x, hgt - 2); if (c.R + c.G + c.B > 24) lit2++; }
            if (path != "") b.Save(path); return "bottom-row-lit=" + lit + " row-above-lit=" + lit2; } }
}
'@
function Wait-Idle { while ([BProbe]::IdleMs() -lt 4000) { Start-Sleep -Milliseconds 500 } }
$log = New-Object System.Collections.Generic.List[string]
function Note($name) {
    $ql = [BProbe]::Find([uint32]$app.Id, 'Quick Look')
    $fg = [BProbe]::Fg()
    $log.Add("== $name shell-state=$([BProbe]::Shell()) fg=$([BProbe]::Describe($fg))")
    if ($ql -ne [IntPtr]::Zero) { $log.Add("   ql-next-below=$([BProbe]::Describe([BProbe]::Next($ql)))") }
    foreach ($w in [BProbe]::Windows([uint32]$app.Id)) { $log.Add("   $w") }
}
$app = Start-Process -FilePath $Exe -ArgumentList "`"$Folder`"" -PassThru
try {
    $main = [IntPtr]::Zero
    for ($i = 0; $i -lt 100 -and $main -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 200; $w = [BProbe]::Windows([uint32]$app.Id); if ($w.Count) { $main = [IntPtr][long]($w[0].Split('|')[0]) } }
    if ($main -eq [IntPtr]::Zero) { throw 'no window' }
    Start-Sleep 3; Wait-Idle
    [BProbe]::Focus($main); Start-Sleep -Milliseconds 400
    [BProbe]::Key(0x24, $true); Start-Sleep -Milliseconds 300   # Home
    [BProbe]::Key(0x20, $false); Start-Sleep 3                  # Space: Quick Look
    $ql = [BProbe]::Find([uint32]$app.Id, 'Quick Look'); if ($ql -eq [IntPtr]::Zero) { throw 'no Quick Look' }
    Wait-Idle; [BProbe]::Focus($ql); Start-Sleep -Milliseconds 400
    [BProbe]::Key(0x7A, $false); Start-Sleep 3                  # F11
    Note 'fullscreen'
    $log.Add("   grab: " + [BProbe]::Grab("$Shots\u2-fullscreen-dark.png", 1920, 1080))
    # Alt+Tab away and back.
    Wait-Idle
    [BProbe]::Down(0x12); [BProbe]::Key(0x09, $false); Start-Sleep -Milliseconds 300; [BProbe]::Up(0x12); Start-Sleep 1.5
    Note 'after-alt-tab'
    Wait-Idle; [BProbe]::Focus($ql); Start-Sleep 1
    Note 'back-to-quick-look'
    $log.Add("   grab: " + [BProbe]::Grab("", 1920, 1080))
    # Win+D and Win+D again.
    Wait-Idle
    [BProbe]::Down(0x5B); [BProbe]::Key(0x44, $false); [BProbe]::Up(0x5B); Start-Sleep 2
    Note 'after-win-d'
    $log.Add("   grab: " + [BProbe]::Grab("$Shots\u2-win-d.png", 1920, 1080))
    Wait-Idle
    [BProbe]::Down(0x5B); [BProbe]::Key(0x44, $false); [BProbe]::Up(0x5B); Start-Sleep 2
    Note 'after-win-d-again'
    # Leave full screen with Escape.
    Wait-Idle; [BProbe]::Focus($ql); Start-Sleep -Milliseconds 400
    [BProbe]::Key(0x1B, $false); Start-Sleep 1.5
    Note 'after-escape'
    # Full screen again, then close the window with Ctrl+W while in it.
    Wait-Idle; [BProbe]::Focus($ql); Start-Sleep -Milliseconds 400
    [BProbe]::Key(0x7A, $false); Start-Sleep 2
    Note 'fullscreen-again'
    Wait-Idle; [BProbe]::Focus($ql); Start-Sleep -Milliseconds 200
    [BProbe]::Down(0x11); [BProbe]::Key(0x57, $false); [BProbe]::Up(0x11); Start-Sleep 1.5
    Note 'after-ctrl-w'
} finally {
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    $log
}
