#!/usr/bin/env python3
"""Render assets/icons/icon.svg into PNG sizes + a Windows .ico.

Backend selection (first that works):
  cairosvg  — exact SVG rendering (preferred when installed)
  PIL       — hand-drawn replica of the SVG geometry
  pure      — dependency-free replica of the same geometry, rasterized with
              signed-distance functions using only the Python stdlib.
              This is what CI uses: building the icons never requires a
              pip install on any runner (or dev machine).

The .ico is assembled in pure Python (a PNG-in-ICO container), so that
step needs no image library either.
"""
from __future__ import annotations

import math
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ICON_DIR = os.path.join(os.path.dirname(HERE), "assets", "icons")
SVG = os.path.join(ICON_DIR, "icon.svg")

SIZES = [16, 24, 32, 48, 64, 128, 256]

# icon.svg palette. The SVG gradients are approximated with flat fills, the
# same simplification render_pil makes.
_DOC_FILL = (251, 244, 223)   # url(#doc) approximated flat (cream paper)
_DOC_EDGE = (217, 196, 143)   # #d9c48f
_GOLD = (240, 180, 41)        # #f0b429, url(#butter) approximated flat
_GREY = (217, 203, 159)       # #d9cb9f, the secondary text line
_FOLD = (242, 201, 76)        # #f2c94c, the butter-yellow dog-ear
_BUTTER_TOP = (253, 224, 71)   # #fde047, top face of the butter pat
_BUTTER_LEFT = (246, 196, 69)  # #f6c445, front-left face
_BUTTER_RIGHT = (227, 166, 46) # #e3a62e, front-right face (darkest)


def _load_svg_string() -> str:
    with open(SVG, "r", encoding="utf-8") as fh:
        return fh.read()


def render_cairosvg(size: int) -> bytes:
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

    # document (cream paper, warm outline)
    rr(24, 8, 208, 240, 28, fill=_DOC_FILL + (255,), outline=_DOC_EDGE + (255,), width=4)
    # butter-yellow dog-ear fold
    d.polygon([(232 * s, 60 * s), (172 * s, 8 * s), (172 * s, 60 * s)],
              fill=_FOLD + (255,))
    gold, grey = _GOLD + (255,), _GREY + (255,)
    # text lines (RTL-weighted: long run on the right)
    rr(150, 88, 58, 14, 7, fill=gold)
    rr(96, 88, 44, 14, 7, fill=grey)
    rr(124, 120, 84, 14, 7, fill=gold)
    rr(72, 120, 40, 14, 7, fill=grey)
    rr(150, 152, 58, 14, 7, fill=gold)
    rr(96, 152, 44, 14, 7, fill=grey)
    rr(136, 184, 72, 14, 7, fill=gold)
    rr(88, 184, 36, 14, 7, fill=grey)
    # pat of butter (isometric slab). The silhouette goes down first in
    # the darkest tone so the anti-aliased seams between the faces never
    # show the paper through.
    d.polygon([(p[0] * s, p[1] * s) for p in
               ((152, 180), (232, 180), (232, 208), (192, 234), (152, 208))],
              fill=_BUTTER_RIGHT + (255,))
    d.polygon([(p[0] * s, p[1] * s) for p in
               ((152, 180), (192, 206), (192, 234), (152, 208))],
              fill=_BUTTER_LEFT + (255,))
    d.polygon([(p[0] * s, p[1] * s) for p in
               ((192, 206), (232, 180), (232, 208), (192, 234))],
              fill=_BUTTER_RIGHT + (255,))
    d.polygon([(p[0] * s, p[1] * s) for p in
               ((192, 154), (232, 180), (192, 206), (152, 180))],
              fill=_BUTTER_TOP + (255,))

    from io import BytesIO

    buf = BytesIO()
    img.save(buf, format="PNG")
    return buf.getvalue()


# ---------------------------------------------------------------------------
# Dependency-free backend: rasterizes the icon.svg geometry with signed
# distance functions (anti-aliased, ~1px edge ramp) using only the stdlib.
# Design space is 256x256, scaled to the requested size.
# ---------------------------------------------------------------------------

def _png_bytes(width: int, height: int, rgba: bytes) -> bytes:
    """Encode raw RGBA rows into a PNG (stdlib zlib only)."""
    def chunk(tag: bytes, data: bytes) -> bytes:
        return (
            struct.pack(">I", len(data)) + tag + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    stride = width * 4
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # filter type 0 (None)
        raw += rgba[y * stride:(y + 1) * stride]
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def _ico_bytes(frames) -> bytes:
    """Assemble a Windows .ico holding PNG-compressed entries (Vista+)."""
    n = len(frames)
    head = [struct.pack("<HHH", 0, 1, n)]
    offset = 6 + 16 * n
    body = bytearray()
    for size, png in frames:
        dim = 0 if size >= 256 else size  # entry byte 0 means 256
        head.append(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset))
        body += png
        offset += len(png)
    return b"".join(head) + bytes(body)


def render_pure(size: int) -> bytes:
    """Replica of icon.svg with no third-party dependencies (see module doc)."""
    s = size / 256.0
    w = h = size
    buf = [0.0] * (w * h * 4)  # premultiplied RGBA floats

    def blend(px: int, py: int, rgb, cov: float) -> None:
        if cov <= 0.0:
            return
        if cov > 1.0:
            cov = 1.0
        i = (py * w + px) * 4
        inv = 1.0 - cov
        buf[i] = rgb[0] * cov + buf[i] * inv
        buf[i + 1] = rgb[1] * cov + buf[i + 1] * inv
        buf[i + 2] = rgb[2] * cov + buf[i + 2] * inv
        buf[i + 3] = cov + buf[i + 3] * inv

    def paint(bbox, fn) -> None:
        x0, y0, x1, y1 = bbox
        for py in range(max(0, int(math.floor(y0))), min(h, int(math.ceil(y1)) + 1)):
            for px in range(max(0, int(math.floor(x0))), min(w, int(math.ceil(x1)) + 1)):
                rgb, cov = fn(px, py)
                blend(px, py, rgb, cov)

    def smooth(d: float) -> float:
        """Coverage from a signed pixel distance (negative inside the shape)."""
        if d <= -0.5:
            return 1.0
        if d >= 0.5:
            return 0.0
        return 0.5 - d

    def sd_round(px, py, cx, cy, hx, hy, r):
        """Signed distance to a rounded rectangle centred at (cx, cy)."""
        qx = abs(px - cx) - (hx - r)
        qy = abs(py - cy) - (hy - r)
        return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - r

    def rr(x, y, rw, rh, r, fill=None, outline=None, width=4):
        """Rounded rectangle in 256-space (SVG <rect rx=...>)."""
        cx, cy = (x + rw / 2.0) * s, (y + rh / 2.0) * s
        hx, hy = rw * s / 2.0, rh * s / 2.0
        rad = r * s
        pad = 2.0 + (max(1.0, width * s) / 2.0 if outline is not None else 0.0)
        bbox = (cx - hx - pad, cy - hy - pad, cx + hx + pad, cy + hy + pad)
        if fill is not None:
            paint(bbox, lambda px, py: (fill, smooth(sd_round(px, py, cx, cy, hx, hy, rad))))
        if outline is not None:
            half = max(1.0, width * s) / 2.0

            def edge(px, py):
                return outline, smooth(abs(sd_round(px, py, cx, cy, hx, hy, rad)) - half)

            paint(bbox, edge)

    def polygon(pts, fill):
        P = [(a * s, b * s) for a, b in pts]
        n = len(P)
        area2 = 0.0
        for i in range(n):
            x1, y1 = P[i]
            x2, y2 = P[(i + 1) % n]
            area2 += x1 * y2 - x2 * y1
        sign = 1.0 if area2 >= 0.0 else -1.0

        def fn(px, py):
            d = -1e30
            for i in range(n):
                ax, ay = P[i]
                bx, by = P[(i + 1) % n]
                ex, ey = bx - ax, by - ay
                cr = (px - ax) * ey - (py - ay) * ex
                d = max(d, sign * cr / math.hypot(ex, ey))
            return fill, smooth(d)

        xs = [p[0] for p in P]
        ys = [p[1] for p in P]
        paint((min(xs) - 2.0, min(ys) - 2.0, max(xs) + 2.0, max(ys) + 2.0), fn)

    # --- document (fill + 4px outline, like the SVG rect) ---
    rr(24, 8, 208, 240, 28, fill=_DOC_FILL, outline=_DOC_EDGE, width=4)
    # --- butter-yellow dog-ear fold ---
    polygon(((232, 60), (172, 8), (172, 60)), _FOLD)
    # --- text lines (RTL-weighted: heavy/colored runs on the right) ---
    rr(150, 88, 58, 14, 7, fill=_GOLD)
    rr(96, 88, 44, 14, 7, fill=_GREY)
    rr(124, 120, 84, 14, 7, fill=_GOLD)
    rr(72, 120, 40, 14, 7, fill=_GREY)
    rr(150, 152, 58, 14, 7, fill=_GOLD)
    rr(96, 152, 44, 14, 7, fill=_GREY)
    rr(136, 184, 72, 14, 7, fill=_GOLD)
    rr(88, 184, 36, 14, 7, fill=_GREY)
    # --- pat of butter (isometric slab): the silhouette goes down first
    # in the darkest tone so the anti-aliased seams between the faces
    # never show the paper through, then the three faces on top ---
    polygon(((152, 180), (232, 180), (232, 208), (192, 234), (152, 208)),
            _BUTTER_RIGHT)
    polygon(((152, 180), (192, 206), (192, 234), (152, 208)), _BUTTER_LEFT)
    polygon(((192, 206), (232, 180), (232, 208), (192, 234)), _BUTTER_RIGHT)
    polygon(((192, 154), (232, 180), (192, 206), (152, 180)), _BUTTER_TOP)

    # --- encode (un-premultiply the floats into straight RGBA bytes) ---
    out = bytearray(w * h * 4)
    for i in range(w * h):
        a = buf[i * 4 + 3]
        if a <= 0.004:  # < 1/255: keep fully transparent
            continue
        if a > 1.0:
            a = 1.0
        out[i * 4 + 3] = int(a * 255.0 + 0.5)
        q = 1.0 / a  # un-premultiply (color channels are on a 0..255 scale)
        for k in range(3):
            v = buf[i * 4 + k] * q
            out[i * 4 + k] = 255 if v >= 255.0 else int(v + 0.5)
    return _png_bytes(w, h, bytes(out))


def pick_renderer():
    """First backend whose probe render succeeds; pure never fails."""
    for render, name in ((render_cairosvg, "cairosvg"), (render_pil, "pil")):
        try:
            render(64)  # cheap probe, discarded
            return render, name
        except Exception:
            continue
    return render_pure, "pure-python"


def main() -> None:
    render, backend = pick_renderer()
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
    with open(ico_path, "wb") as fh:
        fh.write(_ico_bytes(frames))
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


if __name__ == "__main__":
    main()
