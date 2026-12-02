#!/usr/bin/env python3
# Disk Atlas Y4: put a bare file system image into a fixed VHD with an MBR and one partition, for the Windows check
# queue (tools/y4/check-win.ps1; Windows shows a bare file system on a VHD as uninitialised).
#   python -I tools/y4/wrap-vhd.py <fs image> <out.vhd> --type fat12|fat16|fat32|exfat|udf|ntfs
#   python -I tools/y4/wrap-vhd.py --unwrap <vhd> <out image>          the partition's bytes back
# Layout: MBR, partition at sector 2048, the image, then the 512-byte VHD footer (Microsoft's "Virtual Hard Disk
# Image Format Specification"). 512-byte sectors only: the format has no others.
import argparse
import shutil
import struct
import sys
import time
import uuid

START = 2048
TYPES = {"fat12": 0x01, "fat16": 0x0E, "fat32": 0x0C, "exfat": 0x07, "udf": 0x07, "ntfs": 0x07}


def footer(size):
    total = min(size // 512, 65535 * 16 * 255)
    if total >= 65535 * 16 * 63:
        spt, heads, cth = 255, 16, total // 255
    else:
        spt = 17
        cth = total // spt
        heads = max((cth + 1023) // 1024, 4)
        if cth >= heads * 1024 or heads > 16:
            spt, heads = 31, 16
            cth = total // spt
        if cth >= heads * 1024:
            spt, heads = 63, 16
            cth = total // spt
    f = bytearray(512)
    struct.pack_into(">8sIIQI4sI4sQQHBBI", f, 0, b"conectix", 2, 0x00010000, 2**64 - 1,
                     int(time.time()) - 946684800, b"datl", 0x00010000, b"Wi2k", size, size,
                     cth // heads, heads, spt, 2)
    f[68:84] = uuid.uuid4().bytes
    struct.pack_into(">I", f, 64, ~sum(f) & 0xFFFFFFFF)
    return bytes(f)


def wrap(src, out, kind):
    with open(src, "rb") as s:
        s.seek(0, 2)
        length = s.tell()
        sectors = (length + 511) // 512
        # A whole number of MiB, as Windows' own VHDs.
        size = ((START + sectors) * 512 + (1 << 20) - 1) >> 20 << 20
        mbr = bytearray(512)
        struct.pack_into("<I", mbr, 440, uuid.uuid4().int & 0xFFFFFFFF)
        struct.pack_into("<B3sB3sII", mbr, 446, 0, b"\xfe\xff\xff", TYPES[kind], b"\xfe\xff\xff", START, sectors)
        mbr[510:512] = b"\x55\xaa"
        with open(out, "xb") as t:
            t.write(mbr)
            s.seek(0)
            t.seek(START * 512)
            first = s.read(512)
            boot = bytearray(first)
            # FAT, exFAT and NTFS record where their partition starts ("hidden sectors"). FAT and NTFS: 32 bits at
            # 0x1C. exFAT keeps a 64-bit PartitionOffset at 0x40 which 0 leaves unused, so it stays as it is.
            if kind in ("fat12", "fat16", "fat32", "ntfs") and len(boot) == 512:
                struct.pack_into("<I", boot, 0x1C, START)
            t.write(boot)
            shutil.copyfileobj(s, t, 1 << 20)
            if kind == "fat32" and len(boot) == 512:
                # The backup boot sector (BPB_BkBootSec, 0x32) must stay equal.
                backup, bps = struct.unpack_from("<H", boot, 0x32)[0], struct.unpack_from("<H", boot, 11)[0]
                if 0 < backup < 0xFFFF and bps in (512, 1024, 2048, 4096) and (backup + 1) * bps <= length:
                    t.seek(START * 512 + backup * bps + 0x1C)
                    t.write(struct.pack("<I", START))
            t.seek(size)
            t.write(footer(size))


def unwrap(vhd, out):
    with open(vhd, "rb") as s:
        mbr = s.read(512)
        if mbr[510:512] != b"\x55\xaa":
            sys.exit("no MBR")
        s.seek(0, 2)
        end = s.tell()
        for i in range(4):
            kind, start, sectors = struct.unpack_from("<4xB3xII", mbr, 446 + 16 * i)
            if kind and kind != 0xEE and sectors:
                break
        else:
            sys.exit("no MBR partition")
        if (start + sectors) * 512 > end:
            sys.exit("the partition passes the end of the file")
        s.seek(start * 512)
        left = sectors * 512
        with open(out, "xb") as t:
            while left:
                b = s.read(min(left, 1 << 20))
                if not b:
                    sys.exit("short read")
                t.write(b)
                left -= len(b)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("source")
    a.add_argument("out")
    a.add_argument("--type", choices=sorted(TYPES))
    a.add_argument("--unwrap", action="store_true")
    o = a.parse_args()
    if o.unwrap:
        unwrap(o.source, o.out)
    elif not o.type:
        a.error("--type is required")
    else:
        wrap(o.source, o.out, o.type)


main()
