# Y5 (26.2.0-beta): what only a person can check

One list for Julian, made from the run's open items, the lanes' last Open blocks and `y6/hand-check.md`. The release
goes out before these (Julian, 2026-12-24). Nothing here needs a Mac or a disc burner; those are at the end.

## In the app (real mouse and keyboard, a few minutes each)

1. Rename in search results and on a disk image with writing on: the name field stays on its file.
2. Damaged SquashFS or cramfs image, rebuild: the rebuilt image opens and reads.
3. Click a sidebar place while a locked volume's question is open, and "Unlock…" asked from another place. Unlock a
   password volume and give its password.
4. Sidebar customising: drag feedback (gap, tint, "New section" box), dropping a folder on a section, Tab to a
   heading and Enter. Is the feel right?
5. Column view: Alt-drag a column edge resizes all; does it feel like Finder?
6. Quick Look with real key presses; drag in Quick Look and the side preview with a real mouse.
7. Copy and paste (Ctrl+C/V) in: permissions account, sidebar rename, Settings fields, PDF Find and password,
   archive and unlock password, the file picker field.
8. Copy, move, replace and rename files by hand on a written disk image; drag a file from another program onto a
   volume row and a tab header.
9. A greyed "Enable writing" shows why on hover.
10. "Open in app", "Show in folder" and drag-out for a file whose path needs `\\?\` (a name ending in a dot).
11. A narrow window hides Preview behind "…": should it stay on the bar?
12. HTML preview's rendered page; hover, drag and drop, typing with an input method.
13. Properties "Read by" and "Writing" rows, dark and light; "Encrypted (EFS)" wording against `icacls`.
14. After a graphics driver reset the 3D preview says "Preview stopped" or recovers and the app stays up.

## Windows

15. Default file manager round trip: turn it on, "Show in folder" from a browser, turn it off; what Explorer's own
    window shows for .7z, .rar, .tar, .gz.
16. AutoPlay with your phone or a USB stick, on and off.
17. Eject a real USB stick and a USB disk, elevated and not, and see "can be removed safely".
18. A real restart with the index service installed; a size or date search on a drive it built. Sign out or shut
    down with the app running, start again: folder sizes are still there.
19. The next uninstall: Explorer integrations and the Hop firewall rule are gone.
20. The Windows certificate store EFS provider (it raises a trust dialog).

## Hop (two machines)

21. Find each other, pair, send; speed against `robocopy` to a share and `iperf3`; sleep and a pulled cable during a
    send.

## Real devices and disks (every "real devices" cell stays unproven until then)

22. A USB stick: FAT32 near 4 GB; which formats go through Windows.
23. A phone or camera: a drop onto its row; an F2FS card or phone volume.
24. Unplug a phone while its folder lists; open a share whose server is off: the window stays usable.
25. A network or removable drive: folder sizes and the space map with sizes off.
26. Physical disks, read only: ZFS pools, LVM groups, Btrfs sets, Storage Spaces, Dynamic Disks made by Windows 10
    or 11, NTFS replay after a real power cut, cold scan times.
27. The HFS+ writable mount's check on a large real volume.

## Website

30. disk-atlas.julianloy.com on your phone, and with "reduce motion" on: the formats ring, its window, the new
    copy.

## Files only you have

28. A real Android `system.img`, a DISM-made `install.wim`.

## Decide

29. UDF repair inside a write stays not supported (the capability notes say what is refused instead). Acceptable?

## No Mac (listed so the gap is known; do not try these)

UDF written by macOS or Nero; APFS writes judged by a Mac; HFS+ journal replay, journal initialisation, names above
U+FFFF, repairs judged by First Aid, resource forks; Fusion Drive; sparse bundle writing; the macOS default viewer
and builds (including `atlas-hop` with `aws-lc-rs`).
