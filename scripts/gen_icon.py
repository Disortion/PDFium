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
_DOC_FILL = (244, 247, 252)   # url(#doc) approximated flat
_DOC_EDGE = (203, 213, 225)   # #cbd5e1
_BLUE = (37, 99, 235)         # #2563eb, the UI accent
_BLUE_DARK = (29, 78, 216)    # #1d4ed8, url(#edge) end
_GREY = (148, 163, 184)       # #94a3b8
_WHITE = (255, 255, 255)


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

    def circle(cx, cy, r, fill=None, outline=None, width=12):
        cx, cy, rad = cx * s, cy * s, r * s
        half = max(2.0, width * s) / 2.0 if outline is not None else 0.0
        pad = 2.0 + half
        bbox = (cx - rad - pad, cy - rad - pad, cx + rad + pad, cy + rad + pad)
        if fill is not None:
            paint(bbox, lambda px, py: (fill, smooth(math.hypot(px - cx, py - cy) - rad)))
        if outline is not None:
            def ring(px, py):
                return outline, smooth(abs(math.hypot(px - cx, py - cy) - rad) - half)

            paint(bbox, ring)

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

    def arc_band(cx, cy, r, start_deg, sweep_deg, fill, width):
        """Thick arc (the Arabic swoosh inside the lens), PIL angle convention."""
        cx, cy, rad = cx * s, cy * s, r * s
        half = max(2.0, width * s) / 2.0
        pad = 2.0 + half
        bbox = (cx - rad - pad, cy - rad - pad, cx + rad + pad, cy + rad + pad)

        def fn(px, py):
            dx, dy = px - cx, py - cy
            dist = math.hypot(dx, dy)
            band = abs(dist - rad) - half
            theta = math.degrees(math.atan2(dy, dx))  # 0° at 3 o'clock, clockwise
            rel = (theta - start_deg) % 360.0
            if rel <= sweep_deg:
                over = -1e30  # inside the angular range: no constraint
            else:
                over = math.radians(min(rel - sweep_deg, 360.0 - rel)) * dist
            return fill, smooth(max(band, over))

        paint(bbox, fn)

    def handle(cx, cy, fill):
        """Magnifier handle: SVG's 20x52 r=10 rect at local (24,38), rotated
        -45° about its corner. Each pixel is inverse-rotated to test it."""
        pvx, pvy = (cx + 24.0) * s, (cy + 38.0) * s
        c45 = math.cos(math.pi / 4.0)
        s45 = math.sin(math.pi / 4.0)
        hhx, hhy, rad = 10.0 * s, 26.0 * s, 10.0 * s
        reach = math.hypot(20.0, 52.0) * s + 2.0
        bbox = (pvx - reach, pvy - reach, pvx + reach, pvy + reach)

        def fn(px, py):
            dx, dy = px - pvx, py - pvy
            lx = c45 * dx - s45 * dy  # inverse of rotate(-45°)
            ly = s45 * dx + c45 * dy
            return fill, smooth(sd_round(lx, ly, hhx, hhy, hhx, hhy, rad))

        paint(bbox, fn)

    # --- document (fill + 4px outline, like the SVG rect) ---
    rr(24, 8, 208, 240, 28, fill=_DOC_FILL, outline=_DOC_EDGE, width=4)
    # --- dog-ear fold ---
    polygon([(232, 60), (172, 8), (172, 60)], _DOC_EDGE)
    # --- text lines (RTL-weighted: heavy/colored runs on the right) ---
    rr(150, 88, 58, 14, 7, fill=_BLUE)
    rr(96, 88, 44, 14, 7, fill=_GREY)
    rr(124, 120, 84, 14, 7, fill=_BLUE)
    rr(72, 120, 40, 14, 7, fill=_GREY)
    rr(150, 152, 58, 14, 7, fill=_BLUE)
    rr(96, 152, 44, 14, 7, fill=_GREY)
    rr(136, 184, 72, 14, 7, fill=_BLUE)
    rr(88, 184, 36, 14, 7, fill=_GREY)
    # --- magnifier (white lens + dark-blue ring) ---
    circle(196, 196, 34, fill=_WHITE, outline=_BLUE_DARK, width=12)
    # --- handle (rotated 45°, down-right; canvas-clipped like the viewBox) ---
    handle(196, 196, _BLUE_DARK)
    # --- arabic swoosh inside the lens ---
    arc_band(196, 196, 18, 200, 240, _BLUE, 7)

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
