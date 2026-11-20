# Disk Atlas: inspect how a process's top-level windows look to the shell
# (Alt-Tab, taskbar, Seelen, PowerToys). Read-only: it sends WM_GETICON and
# calls PrintWindow, nothing else.
#
#   powershell.exe -File tools\window-probe\inspect.ps1 -ProcId <pid> [-OutDir <dir>]
#
# For each visible top-level window: class, title, style, extended style,
# owner, WM_GETICON big/small, class icons, DWMWA_CLOAKED, the AppUserModelID
# from the window's property store, and how much of a PrintWindow
# capture is not black, with PW_RENDERFULLCONTENT and with flags 0 (what
# older thumbnail tools use), saved as a PNG in -OutDir.
param(
    [Parameter(Mandatory = $true)][int]$ProcId,
    [string]$OutDir = "$PSScriptRoot\..\..\target\probe"
)

Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;

public static class Inspect {
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
    [DllImport("user32.dll", EntryPoint = "GetClassLongPtrW")] public static extern IntPtr GetClassLongPtr(IntPtr h, int i);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(IntPtr h, uint m, IntPtr w, IntPtr l, uint f, uint t, out IntPtr r);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int size);
    [DllImport("shell32.dll")] static extern int SHGetPropertyStoreForWindow(IntPtr h, ref Guid iid, [MarshalAs(UnmanagedType.Interface)] out IPropertyStore ps);

    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential, Pack = 4)] public struct PROPERTYKEY { public Guid fmtid; public uint pid; }
    [StructLayout(LayoutKind.Sequential)] public struct PROPVARIANT { public ushort vt; ushort a, b, c; public IntPtr p; IntPtr p2; }
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IPropertyStore {
        int GetCount(out uint c);
        int GetAt(uint i, out PROPERTYKEY k);
        int GetValue(ref PROPERTYKEY k, out PROPVARIANT v);
        int SetValue(ref PROPERTYKEY k, ref PROPVARIANT v);
        int Commit();
    }

    public static List<IntPtr> TopLevel(uint pid) {
        var list = new List<IntPtr>();
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid) list.Add(h); return true; }, IntPtr.Zero);
        return list;
    }
    public static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassNameW(h, s, 256); return s.ToString(); }
    public static string Title(IntPtr h) { var s = new StringBuilder(512); GetWindowTextW(h, s, 512); return s.ToString(); }
    public static long Icon(IntPtr h, int kind) { IntPtr r; SendMessageTimeoutW(h, 0x7F, (IntPtr)kind, IntPtr.Zero, 2, 500, out r); return (long)r; }
    public static int Cloaked(IntPtr h) { int v; return DwmGetWindowAttribute(h, 14, out v, 4) == 0 ? v : -1; }
    public static string Aumid(IntPtr h) {
        try {
            var iid = new Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99");
            IPropertyStore ps;
            if (SHGetPropertyStoreForWindow(h, ref iid, out ps) != 0) return "(no store)";
            var key = new PROPERTYKEY { fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), pid = 5 };
            PROPVARIANT v;
            ps.GetValue(ref key, out v);
            Marshal.ReleaseComObject(ps);
            return v.vt == 31 ? Marshal.PtrToStringUni(v.p) : "(none)";
        } catch (Exception e) { return "(error " + e.Message + ")"; }
    }
    // Fraction of pixels that are not near-black in a PrintWindow capture.
    public static double Capture(IntPtr h, string path, uint flags) {
        RECT r; GetWindowRect(h, out r);
        int w = r.R - r.L, ht = r.B - r.T;
        if (w <= 0 || ht <= 0) return -1;
        using (var bmp = new Bitmap(w, ht, PixelFormat.Format32bppArgb)) {
            using (var g = Graphics.FromImage(bmp)) {
                var dc = g.GetHdc();
                PrintWindow(h, dc, flags);
                g.ReleaseHdc(dc);
            }
            bmp.Save(path, ImageFormat.Png);
            long lit = 0, n = 0;
            for (int y = 0; y < ht; y += 4) for (int x = 0; x < w; x += 4) {
                var c = bmp.GetPixel(x, y); n++;
                if (c.R + c.G + c.B > 30) lit++;
            }
            return n == 0 ? -1 : (double)lit / n;
        }
    }
}
'@

New-Item -ItemType Directory -Force $OutDir | Out-Null
foreach ($h in [Inspect]::TopLevel([uint32]$ProcId)) {
    if (-not [Inspect]::IsWindowVisible($h)) { continue }
    $style = [Inspect]::GetWindowLongPtr($h, -16).ToInt64()
    $ex = [Inspect]::GetWindowLongPtr($h, -20).ToInt64()
    $owner = [Inspect]::GetWindow($h, 4).ToInt64()
    $png = Join-Path $OutDir ("inspect-{0}-{1:x}.png" -f $ProcId, $h.ToInt64())
    $lit = [Inspect]::Capture($h, $png, 2)
    $plain = [Inspect]::Capture($h, ($png -replace '\.png$', '-plain.png'), 0)
    "hwnd 0x{0:x}  class '{1}'  title '{2}'" -f $h.ToInt64(), [Inspect]::Class($h), [Inspect]::Title($h)
    "  style 0x{0:x8}  exstyle 0x{1:x8}  owner 0x{2:x}" -f $style, $ex, $owner
    "  WM_GETICON big {0}  small {1}  small2 {2}  class icon {3}  class small {4}" -f [Inspect]::Icon($h, 1), [Inspect]::Icon($h, 0), [Inspect]::Icon($h, 2), [Inspect]::GetClassLongPtr($h, -14).ToInt64(), [Inspect]::GetClassLongPtr($h, -34).ToInt64()
    "  cloaked {0}  AUMID {1}" -f [Inspect]::Cloaked($h), [Inspect]::Aumid($h)
    "  PrintWindow lit: full content {0:P0}, plain (flags 0) {1:P0}  -> {2}" -f $lit, $plain, $png
}
