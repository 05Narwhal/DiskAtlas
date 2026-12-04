#!/usr/bin/env python3
"""F3 measurement: what fsck.exfat does with one file listed under two names (a rename cut after the new set).
   f3-dup.py <dir>  (needs <dir>/m/pop.img from f3-measure.py)"""
import os, struct, subprocess, shutil, sys
D = sys.argv[1]; M = os.path.join(D, "m")
def sh(*a):
    r = subprocess.run(a, capture_output=True, text=True); return r.returncode, (r.stdout + r.stderr).strip()
def setsum(b):
    s = 0
    for i, x in enumerate(b):
        if i in (2, 3): continue
        s = ((0x8000 if s & 1 else 0) + (s >> 1) + x) & 0xFFFF
    return s
def hashname(name):
    h = 0
    for b in name.upper().encode("utf-16le"):
        h = ((0x8000 if h & 1 else 0) + (h >> 1) + b) & 0xFFFF
    return h
src = os.path.join(M, "pop.img"); img = os.path.join(M, "dup.img"); shutil.copyfile(src, img)
b = open(img, "rb").read(512)
heap = struct.unpack_from("<I", b, 88)[0] * 512; root = struct.unpack_from("<I", b, 96)[0]
spc = 1 << b[109]; root_off = heap + (root - 2) * spc * 512
with open(img, "r+b") as fh:
    fh.seek(root_off); d = bytearray(fh.read(32 * 24))
    # slots: 0 label,1 type 0x20,2 bitmap,3 upcase, sets: empty(4), one(7), three(10), Folder(13); end at 16
    i = 16
    assert d[i * 32] == 0, d[i * 32]
    for src_slot, newname in ((10, "threx.bin"), (13, "Foldex")):
        # copy the set at src_slot
        n = 1 + d[src_slot * 32 + 1]
        s = bytearray(d[src_slot * 32:(src_slot + n) * 32])
        units = newname.encode("utf-16le")
        s[66:66 + len(units)] = units
        s[32 + 4:32 + 6] = struct.pack("<H", hashname(newname))
        s[2:4] = struct.pack("<H", setsum(s))
        d[i * 32:(i + n) * 32] = s; i += n
    fh.seek(root_off); fh.write(d)
print("dup root slots written; fsck -n:", sh("fsck.exfat", "-n", img))
rc, out = sh("fsck.exfat", "-y", img); print("fsck -y:", rc); print(out)
print("fsck -n after:", sh("fsck.exfat", "-n", img))
# what survived: mount and compare
mnt = os.path.join(M, "mnt2"); os.makedirs(mnt, exist_ok=True)
rc, out = sh("mount", "-o", "loop,ro", img, mnt); print("mount:", rc, out)
if rc == 0:
    for root_, dirs, files in os.walk(mnt):
        for f in files:
            p = os.path.join(root_, f); print("  ", p[len(mnt):], os.path.getsize(p))
    sh("umount", mnt)
