# Disk Atlas: what a DWM live thumbnail (the Alt-Tab and taskbar preview) of a
# window shows. Opens a small form, registers a DwmRegisterThumbnail of the
# target into it, waits, and saves the form's screen pixels as a PNG with the
# share of pixels that are not near-black. Read-only for the target window.
#
#   powershell.exe -File tools\window-probe\thumb.ps1 -Hwnd 0x1234 -Out <png>
param(
    [Parameter(Mandatory = $true)][string]$Hwnd,
    [Parameter(Mandatory = $true)][string]$Out
)

Add-Type -ReferencedAssemblies System.Drawing, System.Windows.Forms -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Windows.Forms;

public static class Thumb {
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] struct PROPS {
        public int dwFlags; public RECT rcDestination; public RECT rcSource;
        public byte opacity; public bool fVisible; public bool fSourceClientAreaOnly;
    }
    [DllImport("dwmapi.dll")] static extern int DwmRegisterThumbnail(IntPtr dst, IntPtr src, out IntPtr id);
    [DllImport("dwmapi.dll")] static extern int DwmUpdateThumbnailProperties(IntPtr id, ref PROPS p);
    [DllImport("dwmapi.dll")] static extern int DwmUnregisterThumbnail(IntPtr id);

    public static string Run(IntPtr src, string path) {
        var form = new Form { Width = 640, Height = 420, StartPosition = FormStartPosition.Manual,
            Left = 40, Top = 40, BackColor = Color.Black, FormBorderStyle = FormBorderStyle.None, TopMost = true };
        form.Show();
        IntPtr id;
        int hr = DwmRegisterThumbnail(form.Handle, src, out id);
        if (hr != 0) { form.Close(); return "register failed 0x" + hr.ToString("x"); }
        var p = new PROPS { dwFlags = 0x1 | 0x4 | 0x8, opacity = 255, fVisible = true,
            rcDestination = new RECT { L = 0, T = 0, R = 640, B = 420 } };
        DwmUpdateThumbnailProperties(id, ref p);
        var until = DateTime.Now.AddMilliseconds(1500);
        while (DateTime.Now < until) { Application.DoEvents(); System.Threading.Thread.Sleep(30); }
        double lit;
        using (var bmp = new Bitmap(640, 420)) {
            using (var g = Graphics.FromImage(bmp)) g.CopyFromScreen(form.Left, form.Top, 0, 0, bmp.Size);
            bmp.Save(path, ImageFormat.Png);
            long n = 0, on = 0;
            for (int y = 0; y < 420; y += 4) for (int x = 0; x < 640; x += 4) {
                var c = bmp.GetPixel(x, y); n++; if (c.R + c.G + c.B > 30) on++;
            }
            lit = (double)on / n;
        }
        DwmUnregisterThumbnail(id);
        form.Close();
        return string.Format("thumbnail lit {0:P0} -> {1}", lit, path);
    }
}
'@

[Thumb]::Run([IntPtr][Convert]::ToInt64($Hwnd, 16), $Out)
