#!/usr/bin/env python3
# Disk Atlas - A cross-platform filesystem explorer.
#
# Copyright (C) 2026 Julian A. Loy.
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful,
# but WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
#
# See the LICENSE file for the full license text.
"""Makes small textured models for checking the 3D viewer (X4 P4, item 1).

    python tools/test-models/make_textured_models.py <output folder>

Writes, all original and free to use:
  cube.obj + cube.mtl + checker.png   a cube with a UV-mapped checker texture (two materials:
                                      the checker on five faces, a flat red on the sixth)
  coloured.ply                        a tetrahedron with one colour per vertex, ASCII
  textured.ply + checker.png          the cube with per-face texcoords and a TextureFile comment
  checker.glb                         the cube with the checker embedded (one primitive, base
                                      colour factor white)
"""
import json
import struct
import sys
import zlib
from pathlib import Path


def png(width, height, pixel):
    """A PNG of `pixel(x, y) -> (r, g, b)`."""
    rows = b"".join(
        b"\x00" + b"".join(bytes(pixel(x, y)) for x in range(width)) for y in range(height)
    )

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def checker(x, y):
    # 8 x 8 squares of 16 px on a 128 px picture; a gradient so a flipped or swapped picture shows.
    on = ((x // 16) + (y // 16)) % 2 == 0
    if on:
        return (230, 60 + y, 40)  # warm, brighter down the picture
    return (30, 90, 170 + x // 2)  # cool, brighter to the right


# Corners of the unit cube, faces as quads (counter-clockwise seen from outside).
CORNERS = [(-1, -1, -1), (1, -1, -1), (1, 1, -1), (-1, 1, -1), (-1, -1, 1), (1, -1, 1), (1, 1, 1), (-1, 1, 1)]
FACES = [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (2, 3, 7, 6), (1, 2, 6, 5), (3, 0, 4, 7)]
# u right, v UP (OBJ and PLY convention); corners of a face map to the picture's corners.
QUAD_UV = [(0, 0), (1, 0), (1, 1), (0, 1)]


def write_obj(out):
    lines = ["mtllib cube.mtl"]
    lines += [f"v {x} {y} {z}" for x, y, z in CORNERS]
    lines += [f"vt {u} {v}" for u, v in QUAD_UV]
    for n, face in enumerate(FACES):
        lines.append("usemtl red" if n == 5 else "usemtl checker")
        lines.append("f " + " ".join(f"{c + 1}/{k + 1}" for k, c in enumerate(face)))
    (out / "cube.obj").write_text("\n".join(lines) + "\n")
    (out / "cube.mtl").write_text(
        "newmtl checker\nKd 1 1 1\nmap_Kd checker.png\n\nnewmtl red\nKd 0.8 0.1 0.1\n"
    )


def write_ply(out):
    tetra = [(1, 1, 1), (1, -1, -1), (-1, 1, -1), (-1, -1, 1)]
    colours = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0)]
    faces = [(0, 1, 2), (0, 3, 1), (0, 2, 3), (1, 3, 2)]
    text = ["ply", "format ascii 1.0", "element vertex 4", "property float x", "property float y",
            "property float z", "property uchar red", "property uchar green", "property uchar blue",
            "element face 4", "property list uchar int vertex_indices", "end_header"]
    text += [f"{x} {y} {z} {r} {g} {b}" for (x, y, z), (r, g, b) in zip(tetra, colours)]
    text += [f"3 {a} {b} {c}" for a, b, c in faces]
    (out / "coloured.ply").write_text("\n".join(text) + "\n")

    header = ["ply", "format ascii 1.0", "comment TextureFile checker.png", "element vertex 8",
              "property float x", "property float y", "property float z", "element face 6",
              "property list uchar int vertex_indices", "property list uchar float texcoord", "end_header"]
    body = [f"{x} {y} {z}" for x, y, z in CORNERS]
    for face in FACES:
        uv = " ".join(f"{u} {v}" for u, v in QUAD_UV)
        body.append(f"4 {' '.join(map(str, face))} 8 {uv}")
    (out / "textured.ply").write_text("\n".join(header + body) + "\n")


def write_glb(out, image):
    positions, uvs, indices = [], [], []
    for face in FACES:
        base = len(positions)
        for k, c in enumerate(face):
            positions.append(CORNERS[c])
            u, v = QUAD_UV[k]
            uvs.append((u, 1 - v))  # glTF: v down
        indices += [base, base + 1, base + 2, base, base + 2, base + 3]
    pos_bytes = b"".join(struct.pack("<3f", *p) for p in positions)
    uv_bytes = b"".join(struct.pack("<2f", *t) for t in uvs)
    idx_bytes = b"".join(struct.pack("<H", i) for i in indices)
    pad = lambda b: b + b"\x00" * (-len(b) % 4)
    blob = pad(pos_bytes) + pad(uv_bytes) + pad(idx_bytes) + pad(image)
    off_uv = len(pad(pos_bytes))
    off_idx = off_uv + len(pad(uv_bytes))
    off_img = off_idx + len(pad(idx_bytes))
    doc = {
        "asset": {"version": "2.0"},
        "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "TEXCOORD_0": 1}, "indices": 2, "material": 0}]}],
        "materials": [{"pbrMetallicRoughness": {"baseColorFactor": [1, 1, 1, 1], "baseColorTexture": {"index": 0}}}],
        "textures": [{"source": 0}], "images": [{"bufferView": 3, "mimeType": "image/png"}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": len(positions), "type": "VEC3",
             "min": [-1, -1, -1], "max": [1, 1, 1]},
            {"bufferView": 1, "componentType": 5126, "count": len(uvs), "type": "VEC2"},
            {"bufferView": 2, "componentType": 5123, "count": len(indices), "type": "SCALAR"},
        ],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": len(pos_bytes)},
            {"buffer": 0, "byteOffset": off_uv, "byteLength": len(uv_bytes)},
            {"buffer": 0, "byteOffset": off_idx, "byteLength": len(idx_bytes)},
            {"buffer": 0, "byteOffset": off_img, "byteLength": len(image)},
        ],
        "buffers": [{"byteLength": len(blob)}],
    }
    js = json.dumps(doc).encode()
    js += b" " * (-len(js) % 4)
    total = 12 + 8 + len(js) + 8 + len(blob)
    data = b"glTF" + struct.pack("<II", 2, total)
    data += struct.pack("<I", len(js)) + b"JSON" + js
    data += struct.pack("<I", len(blob)) + b"BIN\x00" + blob
    (out / "checker.glb").write_bytes(data)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    image = png(128, 128, checker)
    (out / "checker.png").write_bytes(image)
    write_obj(out)
    write_ply(out)
    write_glb(out, image)
    print("wrote", ", ".join(sorted(p.name for p in out.iterdir())))


main()
