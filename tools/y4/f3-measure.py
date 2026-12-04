#!/usr/bin/env python3
"""F3 measurements on exFAT images (run as root in WSL). Read-only on its inputs: works on copies.
   f3-measure.py <dir>   uses <dir>/f3-exfat-4k.img; writes scratch copies under <dir>/m/"""
import os, struct, subprocess, sys, shutil
D = sys.argv[1]; M = os.path.join(D, "m"); os.makedirs(M, exist_ok=True)
def sh(*a, **k):
    r = subprocess.run(a, capture_output=True, text=True, **k); return r.returncode, (r.stdout + r.stderr).strip()
def boot(img):
    b = open(img, "rb").read(512)
    f = dict(vol_len=struct.unpack_from("<Q", b, 72)[0], fat_off=struct.unpack_from("<I", b, 80)[0], fat_len=struct.unpack_from("<I", b, 84)[0],
             heap_off=struct.unpack_from("<I", b, 88)[0], clusters=struct.unpack_from("<I", b, 92)[0], root=struct.unpack_from("<I", b, 96)[0],
             flags=struct.unpack_from("<H", b, 106)[0], bps=1 << b[108], spc=1 << b[109], fats=b[110], pct=b[112])
    f["cs"] = f["bps"] * f["spc"]; return f
def cl_off(f, c): return (f["heap_off"] + (c - 2) * f["spc"]) * f["bps"]
def slots(img, f, cluster, n=32):
    with open(img, "rb") as fh:
        fh.seek(cl_off(f, cluster)); d = fh.read(n * 32)
    return [d[i:i + 32] for i in range(0, len(d), 32)]
def show(img, f, cluster=None, n=24):
    for i, s in enumerate(slots(img, f, cluster or f["root"], n)):
        if s[0] == 0: print(f"  [{i}] end"); break
        t = s[0]
        if t == 0x81: print(f"  [{i}] bitmap  flags={s[1]} first={struct.unpack_from('<I',s,20)[0]} len={struct.unpack_from('<Q',s,24)[0]}")
        elif t == 0x82: print(f"  [{i}] upcase  chk={struct.unpack_from('<I',s,4)[0]:#x} first={struct.unpack_from('<I',s,20)[0]} len={struct.unpack_from('<Q',s,24)[0]}")
        elif t == 0x83: print(f"  [{i}] label   n={s[1]}")
        elif t == 0x85: print(f"  [{i}] file    secondary={s[1]} chk={struct.unpack_from('<H',s,2)[0]:#x} attr={struct.unpack_from('<H',s,4)[0]:#x} tz={s[22]:#x},{s[23]:#x},{s[24]:#x}")
        elif t == 0xC0: print(f"  [{i}] stream  flags={s[1]:#x} namelen={s[3]} hash={struct.unpack_from('<H',s,4)[0]:#x} valid={struct.unpack_from('<Q',s,8)[0]} first={struct.unpack_from('<I',s,20)[0]} len={struct.unpack_from('<Q',s,24)[0]}")
        elif t == 0xC1: print(f"  [{i}] name    {s[2:32].decode('utf-16le').rstrip(chr(0))!r}")
        else: print(f"  [{i}] type {t:#x}")
def fsck(img, mode="-n"):
    rc, out = sh("fsck.exfat", mode, img); return rc, out
base = os.path.join(D, "f3-exfat-4k.img")
img = os.path.join(M, "pop.img"); shutil.copyfile(base, img)
f = boot(img); print("== mkfs.exfat 4k boot:", f)
print("== blank root:"); show(img, f)
# populate through the kernel driver
mnt = os.path.join(M, "mnt"); os.makedirs(mnt, exist_ok=True)
rc, out = sh("mount", "-o", "loop", img, mnt); print("mount:", rc, out)
if rc == 0:
    open(f"{mnt}/empty.txt", "wb").close()
    open(f"{mnt}/one.bin", "wb").write(b"x")
    open(f"{mnt}/three.bin", "wb").write(os.urandom(4096 * 3 + 1))
    os.mkdir(f"{mnt}/Folder"); open(f"{mnt}/Folder/in.txt", "wb").write(b"hello")
    sh("sync"); sh("umount", mnt)
print("== kernel-written root:"); show(img, f)
print("== fsck clean:", fsck(img))
# damage experiments, each on a fresh copy
def fresh(name):
    p = os.path.join(M, name); shutil.copyfile(img, p); return p
def patch(p, off, data):
    with open(p, "r+b") as fh: fh.seek(off); fh.write(data)
root_off = cl_off(f, f["root"])
def report(name, p, note):
    print(f"== {name}: {note}")
    rc, out = fsck(p, "-n"); print("   -n :", rc, out.splitlines()[-1] if out else "")
    rc, out = fsck(p, "-y"); print("   -y :", rc, " | ".join(out.splitlines()[-6:]))
    rc, out = fsck(p, "-n"); print("   -n after -y:", rc, out.splitlines()[-1] if out else "")
    q = p; show(q, f, None, 24)
# A lost cluster: a free bitmap bit set (cluster near the end)
p = fresh("lost.img"); bm_first = None
for i, s in enumerate(slots(p, f, f["root"], 24)):
    if s[0] == 0x81: bm_first = struct.unpack_from("<I", s, 20)[0]
last = f["clusters"] + 1; bit = last - 2
off = cl_off(f, bm_first) + bit // 8
with open(p, "rb") as fh: fh.seek(off); b = fh.read(1)[0]
patch(p, off, bytes([b | (1 << (bit % 8))])); report("lost cluster (bitmap bit with no owner)", p, f"cluster {last}")
# B orphaned secondaries: clear the in-use bit of the primary of file 'three.bin'
p = fresh("orphan.img")
sl = slots(p, f, f["root"], 24)
idx = [i for i, s in enumerate(sl) if s[0] == 0x85]
patch(p, root_off + idx[1] * 32, bytes([0x05])); report("orphan C0/C1 slots (primary not in use)", p, f"primary {idx[1]} -> 0x05")
# C bad SetChecksum on file 0
p = fresh("badsum.img"); patch(p, root_off + idx[2] * 32 + 2, b"\x34\x12"); report("wrong SetChecksum", p, f"primary {idx[2]}")
# D VolumeDirty
p = fresh("dirty.img"); patch(p, 106, struct.pack("<H", f["flags"] | 2)); report("VolumeDirty", p, "flag set")
# E data length wrong (stream len not a multiple... ) : valid length > data length
p = fresh("validlen.img"); patch(p, root_off + (idx[1] + 1) * 32 + 8, struct.pack("<Q", 10**9)); report("ValidDataLength > DataLength", p, "stream of 2nd file")
# F a set whose primary is in use but a FAT chain differs: NoFatChain cleared on a contiguous file (no FAT entries)
p = fresh("nofatchain.img")
st = slots(p, f, f["root"], 24)[idx[2] + 1]
patch(p, root_off + (idx[2] + 1) * 32 + 1, bytes([st[1] & ~2]))
# the checksum must follow, so recompute
def setsum(b):
    s = 0
    for i, x in enumerate(b):
        if i in (2, 3): continue
        s = ((0x8000 if s & 1 else 0) + (s >> 1) + x) & 0xFFFF
    return s
with open(p, "rb") as fh:
    fh.seek(root_off + idx[2] * 32); n = 1 + fh.read(32)[1]; fh.seek(root_off + idx[2] * 32); whole = fh.read(32 * n)
patch(p, root_off + idx[2] * 32 + 2, struct.pack("<H", setsum(whole)))
report("NoFatChain cleared where the FAT has no chain (checksum fixed)", p, f"file at primary {idx[2]}")
