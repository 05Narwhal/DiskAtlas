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

"""Cuts the Disk Atlas brand assets out of the two source pictures in assets/brand/.

`source.png` is the dark set and `source-light.png` the light set (Julian, 2026-11-21). Each
holds the logo on the left and the wide banner on the right, on a transparent background.
Nothing is redrawn or resampled up: every output is a crop of its source at its own pixel
size, except the icon sizes, which are scaled down from the logo crop.

Needs: Python 3.9+, Pillow, NumPy. Run from anywhere:  python tools/brand/make_brand.py
Outputs (all checked in; rerun only when a source changes). Each name has a `-light` twin made
from source-light.png; the plain name is the dark set:
  assets/brand/logo.png               the logo, square canvas, transparent, no scaling
  assets/brand/banner.png             the banner as drawn, rounded corners on transparent
  assets/brand/installer-banner.png   the banner cropped inside its rounded corners (opaque
                                      rectangle), what the installer shows
  assets/brand/disk-atlas.ico         16 20 24 32 48 64 128 256 (exe, window and taskbar icon)
  assets/brand/disk-atlas.rc          resource script: the dark icon is resource 1 (exe file icon
                                      and window class), the light one resource 2 (the app swaps
                                      the window icon to it in the Day theme)
"""

import struct
from io import BytesIO
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "assets" / "brand"
# (source file, suffix of every output name)
SETS = (("source.png", ""), ("source-light.png", "-light"))

ICON_SIZES = (16, 20, 24, 32, 48, 64, 128, 256)
# Share of the icon canvas left empty on each side, so the folder does not touch the edge.
ICON_MARGIN = 0.03
# Pixels with alpha above this count as part of a shape when the source is split.
ALPHA_FLOOR = 8


def runs(flags):
    """Start and end of each stretch of True values."""
    found, start = [], None
    for i, flag in enumerate(flags):
        if flag and start is None:
            start = i
        elif not flag and start is not None:
            found.append((start, i - 1))
            start = None
    if start is not None:
        found.append((start, len(flags) - 1))
    return found


def split_source(image):
    """(logo box, banner box) as (left, top, right, bottom), right and bottom exclusive."""
    alpha = np.array(image)[:, :, 3] > ALPHA_FLOOR
    # A one pixel wide anti-aliasing fringe can sit beside the banner; a real shape is wider.
    stretches = [r for r in runs(alpha.any(axis=0)) if r[1] - r[0] >= 8]
    if len(stretches) != 2:
        raise SystemExit(f"expected the logo and the banner, found {len(stretches)} shapes")
    boxes = []
    for left, right in stretches:
        rows = np.where(alpha[:, left : right + 1].any(axis=1))[0]
        boxes.append((left, int(rows.min()), right + 1, int(rows.max()) + 1))
    return boxes[0], boxes[1]


def square(image):
    """The image centred on a transparent square canvas, no scaling."""
    side = max(image.size)
    canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    canvas.paste(image, ((side - image.width) // 2, (side - image.height) // 2))
    return canvas


def opaque_inset(banner):
    """Smallest inset from the banner edge at which the border ring is fully opaque."""
    alpha = np.array(banner)[:, :, 3]
    for inset in range(min(banner.size) // 4):
        ring = np.concatenate(
            [
                alpha[inset, inset : alpha.shape[1] - inset],
                alpha[alpha.shape[0] - 1 - inset, inset : alpha.shape[1] - inset],
                alpha[inset : alpha.shape[0] - inset, inset],
                alpha[inset : alpha.shape[0] - inset, alpha.shape[1] - 1 - inset],
            ]
        )
        if ring.min() >= 250:
            return inset
    raise SystemExit("the banner has no opaque border")


def icon_frame(logo, size):
    """One icon size: the logo scaled to fit inside the margin, as PNG bytes."""
    inner = max(1, round(size * (1 - 2 * ICON_MARGIN)))
    # Work in premultiplied alpha so the dark edge does not bleed into transparent pixels.
    scaled = logo.convert("RGBa").resize((inner, inner), Image.LANCZOS).convert("RGBA")
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    offset = (size - inner) // 2
    canvas.paste(scaled, (offset, offset))
    data = BytesIO()
    canvas.save(data, format="PNG", optimize=True)
    return data.getvalue()


def write_ico(path, frames):
    """An .ico of PNG frames, 256 stored as 0 as the format asks."""
    header = struct.pack("<HHH", 0, 1, len(frames))
    offset = 6 + 16 * len(frames)
    entries, blobs = b"", b""
    for size, png in frames:
        entries += struct.pack(
            "<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), offset + len(blobs)
        )
        blobs += png
    path.write_bytes(header + entries + blobs)


def build(source_name, suffix):
    source = Image.open(OUT / source_name).convert("RGBA")
    logo_box, banner_box = split_source(source)

    logo = square(source.crop(logo_box))
    logo.save(OUT / f"logo{suffix}.png", optimize=True)

    banner = source.crop(banner_box)
    banner.save(OUT / f"banner{suffix}.png", optimize=True)

    inset = opaque_inset(banner)
    installer = banner.crop((inset, inset, banner.width - inset, banner.height - inset))
    installer.convert("RGB").save(OUT / f"installer-banner{suffix}.png", optimize=True)

    write_ico(OUT / f"disk-atlas{suffix}.ico", [(s, icon_frame(logo, s)) for s in ICON_SIZES])
    print(
        f"{source_name}: logo {logo.size}, banner {banner.size}, "
        f"installer banner {installer.size} (inset {inset})"
    )


def main():
    for source_name, suffix in SETS:
        build(source_name, suffix)
    (OUT / "disk-atlas.rc").write_text(
        "// Resource 1 is the icon GPUI looks up for the window class, so the exe file, the\n"
        "// taskbar, Alt-Tab and the title bar all use it (the dark logo). Resource 2 is the light\n"
        "// logo; the app sets it as the window icon while the Day theme is on\n"
        "// (platform/window_icon.rs). Written by tools/brand/make_brand.py.\n"
        '1 ICON "disk-atlas.ico"\n'
        '2 ICON "disk-atlas-light.ico"\n',
        newline="\n",
    )


if __name__ == "__main__":
    main()
