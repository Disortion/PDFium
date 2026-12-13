#!/usr/bin/env python3
"""Render assets/icons/icon.svg into PNG sizes + a Windows .ico.

Uses cairosvg if available; falls back to a hand-drawn PIL replica (same
geometry as the SVG) so the build never depends on an unavailable renderer.
"""
from __future__ import annotations

import os

HERE = os.path.dirname(os.path.abspath(__file__))
ICON_DIR = os.path.join(os.path.dirname(HERE), "assets", "icons")
SVG = os.path.join(ICON_DIR, "icon.svg")

SIZES = [16, 24, 32, 48, 64, 128, 256]


def _load_svg_string() -> str:
    with open(SVG, "r", encoding="utf-8") as fh:
        return fh.read()


def render_cairosvg(size: int) -> "bytes":
    import cairosvg

    return cairosvg.svg2png(bytestring=_load_svg_string().encode("utf-8"),
                            output_width=size, output_height=size)


def render_pil(size: int) -> bytes:
    """Replica of icon.svg with PIL primitives (gradient approximated flat)."""
    from PIL import Image, ImageDraw

    s = size / 256.0
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    def rr(x, y, w, h, r, fill=None, outline=None, width=1):
        d.rounded_rectangle([x * s, y * s, (x + w) * s, (y + h) * s],
                            radius=r * s, fill=fill, outline=outline,
                            width=max(1, int(width * s)))

    # document
    rr(24, 8, 208, 240, 28, fill=(244, 247, 252, 255), outline=(203, 213, 225, 255), width=4)
    # fold
    d.polygon([(232 * s, 60 * s), (172 * s, 8 * s), (172 * s, 60 * s)],
              fill=(203, 213, 225, 255))
    blue, grey = (37, 99, 235, 255), (148, 163, 184, 255)
    # text lines (RTL-weighted: long run on the right)
    rr(150, 88, 58, 14, 7, fill=blue)
    rr(96, 88, 44, 14, 7, fill=grey)
    rr(124, 120, 84, 14, 7, fill=blue)
    rr(72, 120, 40, 14, 7, fill=grey)
    rr(150, 152, 58, 14, 7, fill=blue)
    rr(96, 152, 44, 14, 7, fill=grey)
    rr(136, 184, 72, 14, 7, fill=blue)
    rr(88, 184, 36, 14, 7, fill=grey)
    # magnifier
    cx, cy = 196 * s, 196 * s
    r = 34 * s
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=(255, 255, 255, 255),
              outline=(29, 78, 216, 255), width=max(2, int(12 * s)))
    # handle
    hx, hy = (196 + 24) * s, (196 + 38) * s
    d.rounded_rectangle([hx, hy, hx + 20 * s, hy + 52 * s], radius=10 * s,
                        fill=(29, 78, 216, 255))
    # arabic swoosh inside lens
    d.arc([cx - 18 * s, cy - 18 * s, cx + 18 * s, cy + 18 * s], 200, 80,
          fill=(37, 99, 235, 255), width=max(2, int(7 * s)))

    from io import BytesIO

    buf = BytesIO()
    img.save(buf, format="PNG")
    return buf.getvalue()


def main() -> None:
    try:
        render = render_cairosvg
        render(64)  # probe
        backend = "cairosvg"
    except Exception:
        render = render_pil
        backend = "pil"
    print(f"icon backend: {backend}")

    frames = []
    for sz in SIZES:
        png = render(sz)
        path = os.path.join(ICON_DIR, f"icon-{sz}.png")
        with open(path, "wb") as fh:
            fh.write(png)
        frames.append((sz, png))
        print(f"wrote {path} ({len(png)} bytes)")

    ico_path = os.path.join(ICON_DIR, "icon.ico")
    from PIL import Image

    imgs = [Image.open(_bytes_io(png)) for _, png in frames]
    imgs[0].save(ico_path, format="ICO",
                 append_images=imgs[1:],
                 sizes=[(sz, sz) for sz, _ in frames])
    print(f"wrote {ico_path}")

    # Android launcher icons (mipmap-*dpi). Android can scale any single
    # density, but shipping the right size per bucket keeps the launcher
    # crisp. sizes: mdpi=48, hdpi=72, xhdpi=96, xxhdpi=144, xxxhdpi=192.
    buckets = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}
    res_root = os.path.join(os.path.dirname(HERE), "android", "app", "src", "main", "res")
    for dpi, want in buckets.items():
        # render at the exact bucket size (no resampling artifacts)
        png = render(want)
        d = os.path.join(res_root, f"mipmap-{dpi}")
        os.makedirs(d, exist_ok=True)
        path = os.path.join(d, "ic_launcher.png")
        with open(path, "wb") as fh:
            fh.write(png)
        print(f"wrote {path}")


def _bytes_io(data: bytes):
    from io import BytesIO

    return BytesIO(data)


if __name__ == "__main__":
    main()
