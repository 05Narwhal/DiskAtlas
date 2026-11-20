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

"""Builds the Disk Atlas brand assets (decision Z11) into assets/brand/.

The mark is a disk platter seen at an angle. Its tracks are drawn as contour lines, the way a
map draws a hill, and one magenta pin stands on it. Colours come from the two built-in themes
(assets/themes/{night,day}/theme.toml) so the mark, the app and the installer agree.

Needs: Python 3.9+, Pillow, ImageMagick 7 (`magick`, with the librsvg SVG renderer) on PATH.
Run from anywhere:  python tools/brand/make_brand.py
Outputs (all checked in; rerun only when the design changes):
  assets/brand/mark-night.svg, mark-day.svg   full mark, for large sizes
  assets/brand/mark-small-night.svg, ...      simplified mark, for 16 to 32 px
  assets/brand/disk-atlas.ico                 16 20 24 32 48 64 256 (the exe, window and taskbar icon)
  assets/brand/disk-atlas.rc                  resource script that embeds the icon as resource 1
  assets/brand/wordmark-{night,day}.svg       one-line wordmark (text; the banner uses outlines from the font)
  assets/brand/installer-banner-{night,day}.png   wide banner on the theme background
  assets/brand/preview-{night,day}.png        the mark at 16, 32 and 256 px on the theme background
"""

import math
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "assets" / "brand"
FONT_BOLD = ROOT / "assets" / "fonts" / "AtkinsonHyperlegibleNext-Bold.ttf"
FONT_REG = ROOT / "assets" / "fonts" / "AtkinsonHyperlegibleNext-Regular.ttf"

# Theme values copied from assets/themes. `face` and `edge` are the platter top and its
# thickness, `track` the contour lines, `rim` the outline that keeps the dark mark readable on a
# dark taskbar, `pin` the one accent.
THEMES = {
    "night": dict(
        desk="#0B1113", sheet="#172124", face="#24323A", edge="#121A1C", track="#C9D6D2",
        rim="#C9D6D2", pin="#F25CA2", pin_dark="#C8207F", ink="#E4ECE9", ink2="#AEBBB7",
        track_alpha=0.55, rim_alpha=0.75,
    ),
    "day": dict(
        desk="#C9D2CF", sheet="#FAFBFA", face="#FFFFFF", edge="#C9D2CF", track="#2B3532",
        rim="#2B3532", pin="#B0166C", pin_dark="#8A1055", ink="#15201D", ink2="#46534F",
        track_alpha=0.50, rim_alpha=0.85,
    ),
}

TILT = -18.0  # degrees, the platter's long axis
SQUASH = 0.52  # minor / major axis ratio: the viewing angle
CX, CY = 128.0, 140.0  # centre of the top face in the 256 box
R = 112.0  # major radius of the top face
THICK = 13.0  # visible thickness of the platter
SMALL_SQUASH = 0.64  # the simplified mark is rounder so it keeps area at 16 px


def ring(scale, wobble, phase, n=120, squash=None):
    """Points of one contour ring. `wobble` bends it like a height line; the outer rim is round."""
    pts = []
    t = math.radians(TILT)
    for i in range(n):
        a = 2 * math.pi * i / n
        k = scale * (1 + wobble * math.sin(2 * a + phase) + wobble * 0.55 * math.sin(3 * a + phase * 1.7))
        x, y = k * R * math.cos(a), k * R * (SQUASH if squash is None else squash) * math.sin(a)
        pts.append((CX + x * math.cos(t) - y * math.sin(t), CY + x * math.sin(t) + y * math.cos(t)))
    return pts


def path(pts, dy=0.0):
    head = f"M{pts[0][0]:.2f} {pts[0][1] + dy:.2f}"
    body = "".join(f"L{x:.2f} {y + dy:.2f}" for x, y in pts[1:])
    return head + body + "Z"


def pin_path(x, y, h, w):
    """A map pin with its tip at (x, y): a round head of radius w over a short taper."""
    cy = y - h + w
    k = w * 0.5523
    return (
        f"M{x:.2f} {y:.2f}"
        f"C{x - w * 0.18:.2f} {y - h * 0.22:.2f} {x - w:.2f} {cy + w * 0.55:.2f} {x - w:.2f} {cy:.2f}"
        f"C{x - w:.2f} {cy - k:.2f} {x - k:.2f} {cy - w:.2f} {x:.2f} {cy - w:.2f}"
        f"C{x + k:.2f} {cy - w:.2f} {x + w:.2f} {cy - k:.2f} {x + w:.2f} {cy:.2f}"
        f"C{x + w:.2f} {cy + w * 0.55:.2f} {x + w * 0.18:.2f} {y - h * 0.22:.2f} {x:.2f} {y:.2f}Z"
    )


def mark_svg(theme, small=False):
    c = THEMES[theme]
    # A point on the surface where the pin stands: off the hub, towards the upper right.
    t = math.radians(TILT)
    px_, py_ = 0.36 * R, -0.10 * R * (SMALL_SQUASH if small else SQUASH)
    pin_x = CX + px_ * math.cos(t) - py_ * math.sin(t)
    pin_y = CY + px_ * math.sin(t) + py_ * math.cos(t)
    if small:
        sq = SMALL_SQUASH
        rings = [(0.70, 0.04, 0.3), (0.40, 0.06, 1.4)]
        stroke, rim_w, pin_h, pin_w = 11.0, 13.0, 108.0, 40.0
        hub = 0.0
    else:
        rings = [(0.88, 0.012, 0.2), (0.74, 0.030, 1.1), (0.60, 0.048, 2.0), (0.46, 0.066, 2.9), (0.32, 0.084, 3.8)]
        sq = SQUASH
        stroke, rim_w, pin_h, pin_w = 3.6, 4.0, 82.0, 25.0
        hub = 0.12
    top = ring(1.0, 0.0, 0.0, squash=sq)
    parts = [
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">',
        f"<title>Disk Atlas ({theme})</title>",
        # Thickness: the face outline pushed down, then filled between.
        f'<path d="{path(top, THICK if not small else 20.0)}" fill="{c["edge"]}" stroke="{c["rim"]}" stroke-opacity="{c["rim_alpha"] * 0.8}" '
        f'stroke-width="{rim_w}" stroke-linejoin="round"/>',
        f'<path d="{path(top)}" fill="{c["face"]}" stroke="{c["rim"]}" stroke-opacity="{c["rim_alpha"]}" '
        f'stroke-width="{rim_w}" stroke-linejoin="round"/>',
    ]
    for scale, wob, ph in rings:
        parts.append(
            f'<path d="{path(ring(scale, wob, ph, squash=sq))}" fill="none" stroke="{c["track"]}" '
            f'stroke-opacity="{c["track_alpha"]}" stroke-width="{stroke}" stroke-linejoin="round"/>'
        )
    if hub:
        parts.append(
            f'<path d="{path(ring(hub, 0.0, 0.0, squash=sq))}" fill="{c["edge"]}" stroke="{c["track"]}" '
            f'stroke-opacity="{c["track_alpha"]}" stroke-width="{stroke}"/>'
        )
    # Shadow of the pin on the platter, then the pin.
    parts.append(
        f'<ellipse cx="{pin_x + 3:.2f}" cy="{pin_y + 1:.2f}" rx="{pin_w * 0.62:.2f}" ry="{pin_w * 0.26:.2f}" '
        f'fill="#000000" fill-opacity="0.28"/>'
    )
    parts.append(
        f'<path d="{pin_path(pin_x, pin_y, pin_h, pin_w)}" fill="{c["pin"]}" stroke="{c["pin_dark"]}" '
        f'stroke-width="{max(stroke * 0.5, 1.6)}" stroke-linejoin="round"/>'
    )
    parts.append(
        f'<circle cx="{pin_x:.2f}" cy="{pin_y - pin_h + pin_w:.2f}" r="{pin_w * 0.38:.2f}" fill="#FFFFFF"/>'
    )
    parts.append("</svg>")
    return "\n".join(parts)


def wordmark_svg(theme):
    c = THEMES[theme]
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 420 96" width="420" height="96">'
        f"<title>Disk Atlas</title>"
        f'<text x="0" y="68" font-family="Atkinson Hyperlegible Next, Atkinson Hyperlegible, sans-serif" '
        f'font-size="68" font-weight="700" fill="{c["ink"]}">Disk <tspan fill="{c["pin"]}">Atlas</tspan></text>'
        "</svg>\n"
    )


def rasterize(svg_text, size, tmp):
    """SVG text -> RGBA PIL image at size x size, through ImageMagick's librsvg renderer."""
    src = Path(tmp) / "in.svg"
    dst = Path(tmp) / "out.png"
    src.write_text(svg_text, encoding="utf-8")
    # `rsvg:` forces the librsvg delegate; density scales the 256 viewBox to `size`.
    density = 72.0 * size / 256.0
    subprocess.run(
        ["magick", "-background", "none", "-density", f"{density:.3f}", f"rsvg:{src}", "-resize",
         f"{size}x{size}", f"PNG32:{dst}"],
        check=True,
    )
    return Image.open(dst).convert("RGBA")


def mark_at(theme, size, tmp):
    return rasterize(mark_svg(theme, small=size <= 32), size, tmp)


def hex_rgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))


def banner(theme, tmp):
    """Wide installer banner, 960 x 240, on the theme's sheet colour."""
    c = THEMES[theme]
    w, h = 960, 240
    img = Image.new("RGBA", (w, h), hex_rgb(c["sheet"]) + (255,))
    # A few contour lines wander across the right third, the same idea as the mark, very faint
    # and fading in from the left so they never run under the text. Drawn on their own layer
    # because ImageDraw replaces pixels instead of blending.
    t = hex_rgb(c["track"])
    lines = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    ld = ImageDraw.Draw(lines)
    for i in range(6):
        prev = None
        for j in range(0, 321, 4):
            x = 640 + j
            y = h * 0.5 + 34 * math.sin(j / 53.0 + i * 0.8) * (0.4 + 0.18 * i) + (i - 2.5) * 24
            alpha = int(52 * min(1.0, j / 120.0))
            if prev:
                ld.line([prev, (x, y)], fill=t + (alpha,), width=2)
            prev = (x, y)
    img.alpha_composite(lines)
    d = ImageDraw.Draw(img)
    mark = mark_at(theme, 192, tmp)
    img.alpha_composite(mark, (36, (h - 192) // 2))
    big = ImageFont.truetype(str(FONT_BOLD), 76)
    small = ImageFont.truetype(str(FONT_REG), 26)
    x0 = 252
    d.text((x0, 62), "Disk", font=big, fill=hex_rgb(c["ink"]))
    d.text((x0 + d.textlength("Disk", font=big) + 20, 62), "Atlas", font=big, fill=hex_rgb(c["pin"]))
    d.text((x0 + 3, 158), "Read the disks your computer can't.", font=small, fill=hex_rgb(c["ink2"]))
    return img


def preview(theme, tmp):
    """The mark at 16, 32 and 256 px (shown at 1x and, for 16 and 32, also at 4x) on the theme background."""
    c = THEMES[theme]
    w, h = 256 + 32 + 128 + 64 + 5 * 24, 256 + 48
    img = Image.new("RGBA", (w, h), hex_rgb(c["desk"]) + (255,))
    x = 24
    for size, scale in ((256, 1), (32, 4), (16, 8)):
        m = mark_at(theme, size, tmp)
        if scale != 1:
            m = m.resize((size * scale, size * scale), Image.NEAREST)
        img.alpha_composite(m, (x, (h - m.height) // 2))
        x += m.width + 24
    # And the real pixel sizes, small, on the same background.
    x = 24
    for size in (16, 32):
        img.alpha_composite(mark_at(theme, size, tmp), (x, h - size - 8))
        x += size + 12
    return img.convert("RGB")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        for theme in THEMES:
            (OUT / f"mark-{theme}.svg").write_text(mark_svg(theme), encoding="utf-8")
            (OUT / f"mark-small-{theme}.svg").write_text(mark_svg(theme, small=True), encoding="utf-8")
            (OUT / f"wordmark-{theme}.svg").write_text(wordmark_svg(theme), encoding="utf-8")
            banner(theme, tmp).convert("RGB").save(OUT / f"installer-banner-{theme}.png", optimize=True)
            preview(theme, tmp).save(OUT / f"preview-{theme}.png", optimize=True)
        # The icon follows the dark mark: its light rim reads on a light or a dark taskbar.
        sizes = (16, 20, 24, 32, 48, 64, 256)
        frames = [mark_at("night", s, tmp) for s in sizes]
        frames[-1].save(OUT / "disk-atlas.ico", format="ICO", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
    (OUT / "disk-atlas.rc").write_text(
        "// Resource 1 is the icon GPUI looks up for the window class, so the taskbar, Alt-Tab and the\n"
        "// title bar all use it. Written by tools/brand/make_brand.py.\n"
        '1 ICON "disk-atlas.ico"\n',
        encoding="utf-8",
    )
    print("wrote", OUT)


if __name__ == "__main__":
    sys.exit(main())
