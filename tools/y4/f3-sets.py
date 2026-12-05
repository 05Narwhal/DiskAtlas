#!/usr/bin/env python3
"""F3 measurement: do the entry sets a foreign writer made cross a sector (or cluster) boundary of their folder?
   f3-sets.py <image or fixed VHD> [partition offset in bytes]   reads only."""
import struct, sys
path = sys.argv[1]; base = int(sys.argv[2]) if len(sys.argv) > 2 else 0
f = open(path, "rb")
if base == 0 and path.endswith(".vhd"):
    f.seek(446 + 8); base = struct.unpack("<I", f.read(4))[0] * 512
def rd(off, n):
    f.seek(base + off); return f.read(n)
b = rd(0, 512)
assert b[3:11] == b"EXFAT   ", b[3:11]
bps = 1 << b[108]; cs = bps << b[109]
fat = struct.unpack_from("<I", b, 80)[0] * bps; heap = struct.unpack_from("<I", b, 88)[0] * bps
n = struct.unpack_from("<I", b, 92)[0]; root = struct.unpack_from("<I", b, 96)[0]
def nxt(c): return struct.unpack("<I", rd(fat + c * 4, 4))[0]
def chain(first, contiguous, length):
    out = []; c = first
    if contiguous:
        return list(range(first, first + max(1, -(-length // cs))))
    while 2 <= c <= n + 1 and len(out) < 1 << 20:
        out.append(c); c = nxt(c)
        if c >= 0xFFFFFFF7: break
    return out
stats = dict(primary_last_slot=0, sets=0, cross_sector=0, cross_cluster=0, cross_cluster_nonadjacent=0, dirs=0)
queue = [(root, False, 0, "/")]
while queue:
    first, contiguous, length, p = queue.pop()
    cl = chain(first, contiguous, length); stats["dirs"] += 1
    data = b"".join(rd(heap + (c - 2) * cs, cs) for c in cl)
    i = 0; slots = len(data) // 32
    while i < slots:
        t = data[i * 32]
        if t == 0: break
        if t == 0x85:
            cnt = data[i * 32 + 1]
            stats["sets"] += 1
            if i % (bps // 32) == bps // 32 - 1: stats["primary_last_slot"] += 1
            last = i + cnt
            if i * 32 // bps != last * 32 // bps + 0 and (i * 32) // bps != ((last + 1) * 32 - 1) // bps:
                stats["cross_sector"] += 1
            ci, cj = (i * 32) // cs, ((last + 1) * 32 - 1) // cs
            if ci != cj:
                stats["cross_cluster"] += 1
                if cl[ci] + 1 != cl[cj]: stats["cross_cluster_nonadjacent"] += 1
            s = data[(i + 1) * 32:(i + 2) * 32]
            if data[i * 32 + 4] & 0x10 and len(s) == 32:
                fl = s[1]; fc = struct.unpack_from("<I", s, 20)[0]; ln = struct.unpack_from("<Q", s, 24)[0]
                queue.append((fc, bool(fl & 2), ln, p))
            i += cnt + 1
        else:
            i += 1
print(path, "bps", bps, "cluster", cs, stats)
