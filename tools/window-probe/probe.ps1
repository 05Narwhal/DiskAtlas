# Disk Atlas window probe (X3 S1).
#
# Lists every window a process owns, per thread, and checks that each one answers a
# message within a timeout, the way another app's SendMessage would need it to. A
# window whose thread does not pump messages stalls any app that sends to it (window
# enumerators such as Seelen, broadcasts, clipboard and DDE clients).
#
#   powershell.exe -File tools/window-probe/probe.ps1 -ProcId <pid> [-TimeoutMs 200]
#                  [-Watch <seconds>] [-Every <seconds>]
#
# Prints one line per window: thread, hwnd, kind (top/message-only/child), visibility,
# class, title, answer time or HUNG. Exit code 1 when any window failed to answer.
# With -Watch it repeats every -Every seconds and prints only failures and new windows.

param(
    [Parameter(Mandatory = $true)][int]$ProcId,
    [int]$TimeoutMs = 200,
    [int]$Watch = 0,
    [int]$Every = 5
)

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class DaProbe {
    delegate bool EnumProc(IntPtr hwnd, IntPtr lp);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr lp);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc f, IntPtr lp);
    [DllImport("user32.dll")] static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, IntPtr cls, IntPtr title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int InternalGetWindowText(IntPtr hwnd, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsHungAppWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(IntPtr hwnd, uint msg, IntPtr w, IntPtr l, uint flags, uint ms, out IntPtr result);

    public class Win {
        public long Hwnd; public uint Thread; public string Kind; public bool Visible;
        public string Class; public string Title; public long Ms; public bool Answered; public bool Hung;
    }

    static readonly IntPtr HWND_MESSAGE = new IntPtr(-3);

    public static List<Win> Probe(uint pid, uint timeoutMs) {
        var found = new List<KeyValuePair<IntPtr, string>>();
        EnumWindows((h, l) => {
            uint p; GetWindowThreadProcessId(h, out p);
            if (p == pid) {
                found.Add(new KeyValuePair<IntPtr, string>(h, "top"));
                EnumChildWindows(h, (c, l2) => { found.Add(new KeyValuePair<IntPtr, string>(c, "child")); return true; }, IntPtr.Zero);
            }
            return true;
        }, IntPtr.Zero);
        IntPtr after = IntPtr.Zero;
        for (int guard = 0; guard < 100000; guard++) {
            after = FindWindowExW(HWND_MESSAGE, after, IntPtr.Zero, IntPtr.Zero);
            if (after == IntPtr.Zero) break;
            uint p; GetWindowThreadProcessId(after, out p);
            if (p == pid) found.Add(new KeyValuePair<IntPtr, string>(after, "message"));
        }
        var list = new List<Win>();
        foreach (var kv in found) {
            var h = kv.Key; uint p;
            var w = new Win();
            w.Hwnd = h.ToInt64(); w.Kind = kv.Value;
            w.Thread = GetWindowThreadProcessId(h, out p);
            var sb = new StringBuilder(256); GetClassNameW(h, sb, 256); w.Class = sb.ToString();
            sb = new StringBuilder(256); InternalGetWindowText(h, sb, 256); w.Title = sb.ToString();
            w.Visible = IsWindowVisible(h);
            w.Hung = IsHungAppWindow(h);
            var watch = System.Diagnostics.Stopwatch.StartNew();
            IntPtr r;
            // SMTO_BLOCK (1) | SMTO_ABORTIFHUNG (2) would skip hung windows; plain
            // SMTO_NORMAL (0) waits the full timeout, which is what a peer app sees.
            w.Answered = SendMessageTimeoutW(h, 0 /* WM_NULL */, IntPtr.Zero, IntPtr.Zero, 0, timeoutMs, out r) != IntPtr.Zero;
            w.Ms = watch.ElapsedMilliseconds;
            list.Add(w);
        }
        return list;
    }
}
'@

function Format-Win($w) {
    $answer = if ($w.Answered) { "{0} ms" -f $w.Ms } else { "NO ANSWER" }
    if ($w.Hung) { $answer += " HUNG" }
    "{0,6} 0x{1:X8} {2,-7} {3,-3} {4,-36} {5,-30} {6}" -f $w.Thread, $w.Hwnd, $w.Kind,
        ($(if ($w.Visible) { "vis" } else { "-" })), $w.Class, $w.Title, $answer
}

$seen = @{}
$bad = $false
$end = (Get-Date).AddSeconds($Watch)
do {
    $wins = [DaProbe]::Probe([uint32]$ProcId, [uint32]$TimeoutMs)
    $stamp = Get-Date -Format "HH:mm:ss"
    if ($Watch -eq 0) {
        Write-Output ("thread hwnd       kind    vis class                                title                          answer")
    }
    foreach ($w in $wins) {
        $new = -not $seen.ContainsKey($w.Hwnd)
        $seen[$w.Hwnd] = $true
        $fail = (-not $w.Answered) -or $w.Hung
        if ($fail) { $bad = $true }
        if ($Watch -eq 0 -or $fail -or $new) {
            $prefix = if ($Watch -gt 0) { "$stamp " + $(if ($fail) { "FAIL " } else { "new  " }) } else { "" }
            Write-Output ($prefix + (Format-Win $w))
        }
    }
    if ($Watch -eq 0) {
        $threads = ($wins | Select-Object -ExpandProperty Thread -Unique).Count
        Write-Output ("{0} windows on {1} threads" -f $wins.Count, $threads)
        break
    }
    Start-Sleep -Seconds $Every
} while ((Get-Date) -lt $end)

if ($bad) { exit 1 } else { exit 0 }
