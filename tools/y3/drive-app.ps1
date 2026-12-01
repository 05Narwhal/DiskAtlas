# Drives ONE process's windows of Disk Atlas (by pid, never by title). Run with Windows PowerShell 5.1:
#   powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools\y3\drive-app.ps1 <cmd> <pid> <window: index|title part> ...
#   cmds: idle | wins <pid> | shot <pid> <win> <out.png> | click <pid> <win> <x> <y> [right|double] | move <pid> <win> <x> <y>
#         type <pid> <win> <lowercase text> | vk <pid> <win> <virtual key> | close <pid> <win> | size <pid> <win> <w> <h>
#         chord <pid> <win> ctrl+v (real keys, refused unless the user has been idle 8 s) | realtype <pid> <win> <text> (same)
# Coordinates are pixels of the PrintWindow image. Posted mouse input never moves the cursor. Findings (Z3):
#  - a posted click on a sidebar PINNED row opens the sidebar customizer (its 800 ms hold clock never sees the release);
#    shot.ps1 click (a real click, only while the user is idle) opens the row normally. Everything else answered posted clicks.
#  - WM_CHAR does nothing in GPUI text fields: `type` posts key messages (lowercase letters, digits, - . space only);
#    for anything else put the text on the clipboard and use `chord ... ctrl+v`.
#  - Launch the app with APPDATA and LOCALAPPDATA pointed at a scratch folder; a debug build opens DISK_ATLAS_OPEN_IMAGE=<path>.
# Z3 driver: targets ONE pid's windows only. Usage: pwsh -File z3.ps1 <cmd> [args]
#  idle | wins <pid> | shot <pid> <idx|title> <out> | click <pid> <idx> <x> <y> [right|double] | key <pid> <idx> <chord> | text <pid> <idx> <s> | size <pid> <idx> <w> <h>
param([Parameter(Position=0)][string]$Cmd,[Parameter(ValueFromRemainingArguments)][string[]]$A)
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text; using System.Drawing;
public static class Z3 {
  delegate bool EP(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EP p, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int hh, uint f);
  [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LII i);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte sc, uint fl, UIntPtr x);
  [DllImport("kernel32.dll")] static extern uint GetTickCount();
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L,T,R,B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X,Y; }
  [StructLayout(LayoutKind.Sequential)] struct LII { public uint cb, t; }
  public static void Dpi() { try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch {} }
  public static double IdleSec() { var i = new LII(); i.cb = 8; GetLastInputInfo(ref i); return (GetTickCount() - i.t) / 1000.0; }
  public static List<IntPtr> Wins(uint pid) {
    var l = new List<IntPtr>();
    EnumWindows((h, x) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); if (sb.Length > 0) l.Add(h); } return true; }, IntPtr.Zero);
    return l;
  }
  public static string Title(IntPtr h) { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); return sb.ToString(); }
  public static RECT Rect(IntPtr h) { RECT r; GetWindowRect(h, out r); return r; }
  public static void Shot(IntPtr h, string path) {
    RECT r; GetWindowRect(h, out r); int w = r.R - r.L, hh = r.B - r.T;
    using (var b = new Bitmap(w, hh)) { using (var g = Graphics.FromImage(b)) { IntPtr dc = g.GetHdc(); PrintWindow(h, dc, 2); g.ReleaseHdc(dc); } b.Save(path, System.Drawing.Imaging.ImageFormat.Png); }
  }
  static IntPtr LP(int x, int y) { return (IntPtr)((y << 16) | (x & 0xFFFF)); }
  // x,y are pixels of the PrintWindow image (window-rect origin)
  public static void Click(IntPtr h, int x, int y, bool right, bool dbl) {
    RECT r; GetWindowRect(h, out r); POINT p = new POINT(); ClientToScreen(h, ref p);
    int cx = x - (p.X - r.L), cy = y - (p.Y - r.T);
    uint d = right ? 0x204u : 0x201u, u = right ? 0x205u : 0x202u; IntPtr w = right ? (IntPtr)2 : (IntPtr)1;
    PostMessage(h, 0x200, IntPtr.Zero, LP(cx, cy)); System.Threading.Thread.Sleep(80);
    for (int n = 0; n < (dbl ? 2 : 1); n++) { PostMessage(h, d, w, LP(cx, cy)); System.Threading.Thread.Sleep(50); PostMessage(h, u, IntPtr.Zero, LP(cx, cy)); System.Threading.Thread.Sleep(60); }
  }
  public static void Text(IntPtr h, string s) { foreach (char c in s) { PostMessage(h, 0x102, (IntPtr)c, IntPtr.Zero); System.Threading.Thread.Sleep(20); } }
  [DllImport("user32.dll")] static extern uint MapVirtualKey(uint c, uint t);
  public static void VK(IntPtr h, int vk) { uint sc = MapVirtualKey((uint)vk, 0); int lp = 1 | (int)(sc << 16); PostMessage(h, 0x100, (IntPtr)vk, (IntPtr)lp); System.Threading.Thread.Sleep(40); PostMessage(h, 0x101, (IntPtr)vk, (IntPtr)unchecked(lp | (1 << 30) | (int)0x80000000)); System.Threading.Thread.Sleep(40); }
  public static void Type(IntPtr h, string s) { foreach (char c in s) { int vk = char.IsLetter(c) ? char.ToUpper(c) : c == ' ' ? 0x20 : c == '.' ? 0xBE : c == (char)92 ? 0xDC : c == '-' ? 0xBD : c == ':' ? 0xBA : c; VK(h, vk); } }
  public static void PM(IntPtr h, uint m) { PostMessage(h, m, IntPtr.Zero, IntPtr.Zero); }
  public static void Move(IntPtr h, int x, int y) {
    RECT r; GetWindowRect(h, out r); POINT p = new POINT(); ClientToScreen(h, ref p);
    int cx = x - (p.X - r.L), cy = y - (p.Y - r.T);
    for (int i = 0; i < 6; i++) { PostMessage(h, 0x200, IntPtr.Zero, LP(cx + (i % 2), cy)); System.Threading.Thread.Sleep(120); }
  }
  public static void Size(IntPtr h, int w, int hh) { SetWindowPos(h, IntPtr.Zero, 0, 0, w, hh, 0x16); }
  public static bool Chord(IntPtr h, int[] mods, int vk, bool ext) {
    if (IdleSec() < 8) return false;
    Fg(h); System.Threading.Thread.Sleep(250);
    foreach (var m in mods) keybd_event((byte)m, 0, 0, UIntPtr.Zero);
    keybd_event((byte)vk, 0, ext ? 1u : 0u, UIntPtr.Zero); System.Threading.Thread.Sleep(40); keybd_event((byte)vk, 0, (ext ? 1u : 0u) | 2u, UIntPtr.Zero);
    for (int i = mods.Length - 1; i >= 0; i--) keybd_event((byte)mods[i], 0, 2, UIntPtr.Zero);
    return true;
  }
  [DllImport("user32.dll")] static extern short VkKeyScan(char c);
  public static bool RealType(IntPtr h, string s) {
    if (IdleSec() < 8) return false;
    Fg(h); System.Threading.Thread.Sleep(300);
    foreach (char c in s) {
      if (IdleSec() < 1.5 && false) return false;
      short k = VkKeyScan(c); int vk = k & 0xFF; bool sh = (k & 0x100) != 0;
      if (sh) keybd_event(0x10, 0, 0, UIntPtr.Zero);
      keybd_event((byte)vk, 0, 0, UIntPtr.Zero); keybd_event((byte)vk, 0, 2, UIntPtr.Zero);
      if (sh) keybd_event(0x10, 0, 2, UIntPtr.Zero);
      System.Threading.Thread.Sleep(25);
    }
    return true;
  }
  public static void Fg(IntPtr h) { keybd_event(0x12,0,0,UIntPtr.Zero); keybd_event(0x12,0,2,UIntPtr.Zero); SetForegroundWindow(h); }
}
'@
[Z3]::Dpi()
function Get-W($pidn,$sel){ $w=[Z3]::Wins([uint32]$pidn); if($sel -match '^\d+$'){ return $w[[int]$sel] } else { foreach($h in $w){ if([Z3]::Title($h) -like "*$sel*"){return $h} } } }
switch($Cmd){
 'idle' { '{0:N1}' -f [Z3]::IdleSec() }
 'wins' { $i=0; foreach($h in [Z3]::Wins([uint32]$A[0])){ $r=[Z3]::Rect($h); "{0}: '{1}' {2}x{3} at {4},{5}" -f $i,[Z3]::Title($h),($r.R-$r.L),($r.B-$r.T),$r.L,$r.T; $i++ } }
 'shot' { $h=Get-W $A[0] $A[1]; [Z3]::Shot($h,$A[2]); $A[2] }
 'click' { $h=Get-W $A[0] $A[1]; [Z3]::Click($h,[int]$A[2],[int]$A[3],($A[4] -eq 'right'),($A[4] -eq 'double')) }
 'text' { $h=Get-W $A[0] $A[1]; [Z3]::Text($h,$A[2]) }
 'vk' { $h=Get-W $A[0] $A[1]; [Z3]::VK($h,[int]$A[2]) }
 'chord' { $h=Get-W $A[0] $A[1]; $m=@(); foreach($x in ($A[2] -split '\+')[0..(([int](($A[2] -split '\+').Count))-2)]){ if(($A[2] -split '\+').Count -gt 1){ $m += @{ctrl=0x11;shift=0x10;alt=0x12}[$x] } }; $k=($A[2] -split '\+')[-1]; $vk=if($k.Length -eq 1){[int][char]$k.ToUpper()}else{@{enter=13;esc=27;delete=46;tab=9;f2=113;f5=116;backspace=8}[$k]}; if(-not [Z3]::Chord($h,[int[]]$m,$vk,($k -eq 'delete'))){'USER ACTIVE: not sent'} }
 'type' { $h=Get-W $A[0] $A[1]; [Z3]::Type($h,$A[2]) }
 'close' { $h=Get-W $A[0] $A[1]; [Z3]::PM($h,0x10) }
 'realtype' { $h=Get-W $A[0] $A[1]; if(-not [Z3]::RealType($h,$A[2])){'USER ACTIVE: not sent'} }
 'move' { $h=Get-W $A[0] $A[1]; [Z3]::Move($h,[int]$A[2],[int]$A[3]) }
 'size' { $h=Get-W $A[0] $A[1]; [Z3]::Size($h,[int]$A[2],[int]$A[3]) }
}
