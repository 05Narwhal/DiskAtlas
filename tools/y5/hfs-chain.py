#!/usr/bin/env python3
"""Disk Atlas Y5 N4: chain the hard links of an HFS+ image the way Mac OS X 10.5 and later does.

Linux's driver writes no chain, so tools/y5/hfs-native.sh adds one to one of its volumes: every
link record and its iNode<n> get flag 0x20, the iNode the first link's ID at byte 4, and each link
the ID of the one before and after it in its owner and group fields. fsck.hfsplus judges that
chain before and after our writer removes names from it. Usage: hfs-chain.py <image file>
"""
import struct
import sys


def main(path):
    with open(path, "rb") as f:
        d = bytearray(f.read())

    def u16(o):
        return struct.unpack_from(">H", d, o)[0]

    def u32(o):
        return struct.unpack_from(">I", d, o)[0]

    block = u32(1024 + 40)
    fork = 1024 + 272  # the catalog file's fork data
    blocks = []
    for i in range(8):
        start, count = u32(fork + 16 + i * 8), u32(fork + 20 + i * 8)
        blocks += range(start, start + count)
    if len(blocks) != u32(fork + 12):
        sys.exit("the catalog has overflow extents, which this script does not follow")

    def at(offset):  # catalog offset -> image offset
        return blocks[offset // block] * block + offset % block

    node_size = u16(at(14 + 18))
    node = u32(at(14 + 10))  # the first leaf
    links, targets = {}, {}
    while node:
        base = node * node_size
        data = b"".join(d[at(o) : at(o) + block] for o in range(base - base % block, base + node_size, block))
        data = data[base % block :][:node_size]
        for r in range(struct.unpack_from(">H", data, 10)[0]):
            key = struct.unpack_from(">H", data, node_size - 2 * (r + 1))[0]
            record = key + 2 + struct.unpack_from(">H", data, key)[0]
            if struct.unpack_from(">H", data, record)[0] != 2:
                continue
            units = struct.unpack_from(">H", data, key + 6)[0]
            name = data[key + 8 : key + 8 + 2 * units].decode("utf-16-be", "replace")
            if data[record + 48 : record + 56] == b"hlnkhfs+":
                reference = struct.unpack_from(">I", data, record + 44)[0]
                links.setdefault(reference, []).append(base + record)
            elif name.startswith("iNode") and name[5:].isdigit():
                targets[int(name[5:])] = base + record
        node = struct.unpack_from(">I", data, 0)[0]

    if not links:
        sys.exit("no hard links on this volume")

    def put(offset, fmt, value):  # a record field: none of them straddles a block
        struct.pack_into(fmt, d, at(offset), value)

    def get(offset, fmt):
        return struct.unpack_from(fmt, d, at(offset))[0]

    for reference, records in links.items():
        target = targets[reference]
        for record in records + [target]:
            put(record + 2, ">H", get(record + 2, ">H") | 0x20)
        ids = [get(record + 8, ">I") for record in records]
        put(target + 4, ">I", ids[0])
        for i, record in enumerate(records):
            put(record + 32, ">I", ids[i - 1] if i else 0)
            put(record + 36, ">I", ids[i + 1] if i + 1 < len(ids) else 0)

    with open(path, "wb") as f:
        f.write(d)
    print("chained", {reference: len(records) for reference, records in links.items()})


if __name__ == "__main__":
    main(sys.argv[1])
