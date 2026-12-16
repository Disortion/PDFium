#!/usr/bin/env python3
"""Regenerate src/ui/lucide.rs from the official lucide-static icons.

Downloads each icon's SVG from lucide-static (ISC license), flattens every
path / circle / line / rect / polyline / polygon into stroked polylines in
Lucide's 24px viewBox, and emits the `paths()` match table that
`src/ui/icons.rs` paints. The result is committed, so a normal build never
needs the network; rerun this script only when the icon set changes.

    python3 scripts/gen_lucide.py [--version 1.92.0] [--out src/ui/lucide.rs]

The enum variants live in `ICONS` below together with the lucide icon name
each one maps to — that table is the single source of truth for which
Lucide icon the app draws.
"""

from __future__ import annotations

import argparse
import math
import re
import sys
import urllib.request
import xml.etree.ElementTree as ET

BASE_URL = "https://unpkg.com/lucide-static@{version}/icons/{name}.svg"

# Enum variant -> lucide icon name. Keep in sync with `Icon` in icons.rs.
ICONS: list[tuple[str, str]] = [
    # Chrome.
    ("Open", "folder-open"),
    ("Search", "search"),
    ("Close", "x"),
    ("Settings", "settings"),
    ("Print", "printer"),
    # The whiteboard surface.
    ("Board", "presentation"),
    ("Palette", "palette"),
    # View.
    ("ZoomIn", "zoom-in"),
    ("ZoomOut", "zoom-out"),
    ("FitWidth", "move-horizontal"),
    ("FitPage", "scan"),
    # Ink.
    ("Pen", "pen"),
    ("Marker", "paintbrush-vertical"),
    ("Highlighter", "highlighter"),
    ("TextSelect", "text-select"),
    ("Line", "slash"),
    ("Rectangle", "rectangle-horizontal"),
    ("Circle", "circle"),
    ("Triangle", "triangle"),
    ("Diamond", "diamond"),
    ("Arrow", "arrow-up-right"),
    ("Star", "star"),
    ("Heart", "heart"),
    ("Cloud", "cloud"),
    # The connect toggle: two nodes joined by a stroke.
    ("Snap", "spline"),
    ("Eraser", "eraser"),
    # Top-strip history, then palette actions.
    ("Undo", "undo-2"),
    ("Redo", "redo-2"),
    ("Clear", "trash-2"),
    ("Done", "check"),
    ("Save", "save"),
    # Page.
    ("Prev", "chevron-left"),
    ("Next", "chevron-right"),
    # File browser + tabs.
    ("Up", "arrow-up"),
    ("Folder", "folder"),
    ("File", "file-text"),
    ("Plus", "plus"),
    ("Shield", "shield-check"),
    # On-screen keyboard.
    ("Keyboard", "keyboard"),
    ("Backspace", "delete"),
]

SEGMENTS_PER_CURVE = 16  # cubic / quadratic Bezier flattening
SEGMENTS_PER_CIRCLE = 24  # points on a full circle
SEGMENTS_PER_ARC = 20  # points on a full-circle elliptical arc

# Global control point of the previous curve (S/s/T/t reflection).
_last_control: tuple[float, float] = (0.0, 0.0)


# ---------------------------------------------------------------------------
# SVG path parser
# ---------------------------------------------------------------------------

TOKEN = re.compile(r"([MmLlHhVvCcSsQqTtAaZz])|(-?\d*\.?\d+(?:[eE][-+]?\d+)?)")


def parse_path(d: str) -> list[list[tuple[float, float]]]:
    """Flatten an SVG path `d` into subpaths of (x, y) points (y-down)."""
    tokens = [m.group(0) for m in TOKEN.finditer(d)]
    chunks: list[tuple[str, list[float]]] = []
    i = 0
    while i < len(tokens):
        tok = tokens[i]
        cmd = tok if tok in "MmLlHhVvCcSsQqTtAaZz" else None
        if cmd is None:
            raise ValueError(f"unexpected token {tok!r} in {d!r}")
        args: list[float] = []
        i += 1
        while i < len(tokens) and tokens[i] not in "MmLlHhVvCcSsQqTtAaZz":
            args.append(float(tokens[i]))
            i += 1
        chunks.append((cmd, args))

    global _last_control
    _last_control = (0.0, 0.0)
    subpaths: list[list[tuple[float, float]]] = []
    cur: list[tuple[float, float]] = []
    x = y = 0.0
    sx = sy = 0.0
    prev_cmd = ""

    def emit(px: float, py: float) -> None:
        p = (round(px, 3), round(py, 3))
        if not cur or cur[-1] != p:
            cur.append(p)

    def cubic(ctrl1, ctrl2, end):
        global _last_control
        _last_control = ctrl2
        p0 = (x, y)
        for i in range(1, SEGMENTS_PER_CURVE + 1):
            t = i / SEGMENTS_PER_CURVE
            u = 1 - t
            emit(
                u * u * u * p0[0] + 3 * u * u * t * ctrl1[0] + 3 * u * t * t * ctrl2[0] + t * t * t * end[0],
                u * u * u * p0[1] + 3 * u * u * t * ctrl1[1] + 3 * u * t * t * ctrl2[1] + t * t * t * end[1],
            )

    def quad(ctrl1, end):
        global _last_control
        _last_control = ctrl1
        p0 = (x, y)
        for i in range(1, SEGMENTS_PER_CURVE + 1):
            t = i / SEGMENTS_PER_CURVE
            u = 1 - t
            emit(
                u * u * p0[0] + 2 * u * t * ctrl1[0] + t * t * end[0],
                u * u * p0[1] + 2 * u * t * ctrl1[1] + t * t * end[1],
            )

    for cmd, args in chunks:
        rel = cmd.islower()
        if cmd in "Mm":
            if cur:
                subpaths.append(cur)
                cur = []
            if len(args) >= 2:
                x, y = (x + args[0], y + args[1]) if rel else (args[0], args[1])
                sx, sy = x, y
                emit(x, y)
                for j in range(2, len(args) - 1, 2):
                    x, y = (x + args[j], y + args[j + 1]) if rel else (args[j], args[j + 1])
                    emit(x, y)
        elif cmd in "Ll":
            for j in range(0, len(args) - 1, 2):
                x, y = (x + args[j], y + args[j + 1]) if rel else (args[j], args[j + 1])
                emit(x, y)
        elif cmd in "Hh":
            for a in args:
                x = x + a if rel else a
                emit(x, y)
        elif cmd in "Vv":
            for a in args:
                y = y + a if rel else a
                emit(x, y)
        elif cmd in "Cc":
            for j in range(0, len(args) - 5, 6):
                c1 = (x + args[j], y + args[j + 1]) if rel else (args[j], args[j + 1])
                c2 = (x + args[j + 2], y + args[j + 3]) if rel else (args[j + 2], args[j + 3])
                e = (x + args[j + 4], y + args[j + 5]) if rel else (args[j + 4], args[j + 5])
                cubic(c1, c2, e)
                x, y = e
        elif cmd in "Ss":
            for j in range(0, len(args) - 3, 4):
                c2 = (x + args[j], y + args[j + 1]) if rel else (args[j], args[j + 1])
                e = (x + args[j + 2], y + args[j + 3]) if rel else (args[j + 2], args[j + 3])
                if prev_cmd in "CcSs":
                    c1 = (2 * x - _last_control[0], 2 * y - _last_control[1])
                else:
                    c1 = (x, y)
                cubic(c1, c2, e)
                x, y = e
        elif cmd in "Qq":
            for j in range(0, len(args) - 3, 4):
                c1 = (x + args[j], y + args[j + 1]) if rel else (args[j], args[j + 1])
                e = (x + args[j + 2], y + args[j + 3]) if rel else (args[j + 2], args[j + 3])
                quad(c1, e)
                x, y = e
        elif cmd in "Tt":
            for j in range(0, len(args) - 1, 2):
                e = (x + args[j], y + args[j + 1]) if rel else (args[j], args[j + 1])
                if prev_cmd in "QqTt":
                    c1 = (2 * x - _last_control[0], 2 * y - _last_control[1])
                else:
                    c1 = (x, y)
                quad(c1, e)
                x, y = e
        elif cmd in "Aa":
            for j in range(0, len(args) - 6, 7):
                rx, ry, rot, large, sweep = args[j : j + 5]
                e = (x + args[j + 5], y + args[j + 6]) if rel else (args[j + 5], args[j + 6])
                for p in _arc((x, y), rx, ry, rot, bool(large), bool(sweep), e):
                    emit(*p)
                x, y = e
        elif cmd in "Zz":
            if cur:
                emit(sx, sy)
                if len(cur) > 1:
                    subpaths.append(cur)
                cur = []
            x, y = sx, sy
        prev_cmd = cmd
    if cur:
        subpaths.append(cur)
    return subpaths


def _arc(
    p0: tuple[float, float],
    rx: float,
    ry: float,
    xrot_deg: float,
    large: bool,
    sweep: bool,
    p1: tuple[float, float],
) -> list[tuple[float, float]]:
    """Endpoint -> center parameterization (SVG spec F.6.5), then flatten."""
    rx, ry = abs(rx), abs(ry)
    if rx == 0 or ry == 0:
        return [p1]
    phi = math.radians(xrot_deg)
    x1, y1 = p0
    x2, y2 = p1
    dx2, dy2 = (x1 - x2) / 2.0, (y1 - y2) / 2.0
    cph, sph = math.cos(phi), math.sin(phi)
    x1p = cph * dx2 + sph * dy2
    y1p = -sph * dx2 + cph * dy2
    lam = x1p**2 / rx**2 + y1p**2 / ry**2
    if lam > 1:
        s = math.sqrt(lam)
        rx, ry = rx * s, ry * s
    num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
    den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
    # Spec F.6.5: flip the center when the flags agree.
    co = math.sqrt(max(0.0, num / den)) * (-1 if large == sweep else 1)
    cxp, cyp = co * rx * y1p / ry, -co * ry * x1p / rx
    cx = cph * cxp - sph * cyp + (x1 + x2) / 2.0
    cy = sph * cxp + cph * cyp + (y1 + y2) / 2.0

    def angle(ux, uy, vx, vy):
        a = math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)
        return a % (2 * math.pi)

    theta1 = angle(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
    dtheta = angle((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
    if not sweep and dtheta > 0:
        dtheta -= 2 * math.pi
    elif sweep and dtheta < 0:
        dtheta += 2 * math.pi
    n = max(2, int(SEGMENTS_PER_ARC * abs(dtheta) / (2 * math.pi)))
    return [
        (cx + rx * math.cos(theta1 + dtheta * i / n), cy + ry * math.sin(theta1 + dtheta * i / n))
        for i in range(1, n + 1)
    ]


# ---------------------------------------------------------------------------
# Other SVG shapes
# ---------------------------------------------------------------------------


def circle_points(cx: float, cy: float, r: float) -> list[tuple[float, float]]:
    n = SEGMENTS_PER_CIRCLE
    return [
        (cx + r * math.cos(2 * math.pi * i / n), cy + r * math.sin(2 * math.pi * i / n))
        for i in range(n + 1)
    ]


def rounded_rect(x: float, y: float, w: float, h: float, rx: float) -> list[tuple[float, float]]:
    rx = min(rx, w / 2, h / 2)
    n = max(2, SEGMENTS_PER_CIRCLE // 4)  # points per 90deg corner

    def corner(cx: float, cy: float, a0: float) -> list[tuple[float, float]]:
        return [
            (
                cx + rx * math.cos(a0 - math.pi / 2 * i / n),
                cy + rx * math.sin(a0 - math.pi / 2 * i / n),
            )
            for i in range(n, -1, -1)
        ]

    pts: list[tuple[float, float]] = []
    pts += corner(x + w - rx, y + rx, 0.0)
    pts += corner(x + w - rx, y + h - rx, math.pi / 2)
    pts += corner(x + rx, y + h - rx, math.pi)
    pts += corner(x + rx, y + rx, 3 * math.pi / 2)
    pts.append(pts[0])  # close the loop
    return pts


def flatten_svg(root: ET.Element) -> list[list[tuple[float, float]]]:
    out: list[list[tuple[float, float]]] = []
    for el in root.iter():
        tag = el.tag.split("}")[-1]
        if tag == "path":
            out.extend(parse_path(el.get("d", "")))
        elif tag == "circle":
            out.append(
                circle_points(
                    float(el.get("cx", 0)), float(el.get("cy", 0)), float(el.get("r", 0))
                )
            )
        elif tag == "line":
            out.append(
                [
                    (float(el.get("x1", 0)), float(el.get("y1", 0))),
                    (float(el.get("x2", 0)), float(el.get("y2", 0))),
                ]
            )
        elif tag == "rect":
            out.append(
                rounded_rect(
                    float(el.get("x", 0)),
                    float(el.get("y", 0)),
                    float(el.get("width", 0)),
                    float(el.get("height", 0)),
                    float(el.get("rx", 0)),
                )
            )
        elif tag == "polyline":
            nums = [float(v) for v in re.split(r"[ ,]+", el.get("points", "").strip())]
            out.append([(nums[i], nums[i + 1]) for i in range(0, len(nums) - 1, 2)])
        elif tag == "polygon":
            nums = [float(v) for v in re.split(r"[ ,]+", el.get("points", "").strip())]
            pts = [(nums[i], nums[i + 1]) for i in range(0, len(nums) - 1, 2)]
            if pts:
                pts.append(pts[0])
            out.append(pts)
    return out


# ---------------------------------------------------------------------------
# Rust emission
# ---------------------------------------------------------------------------


def _fmt(v: float) -> str:
    s = f"{v:.3f}".rstrip("0").rstrip(".")
    if s in ("", "-0", "0"):
        s = "0"
    if "." not in s:  # Rust float literals keep a decimal point
        s += ".0"
    return s


def fmt_pt(p: tuple[float, float]) -> str:
    return f"({_fmt(p[0])}, {_fmt(p[1])})"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--version", default="1.92.0")
    ap.add_argument("--out", default="src/ui/lucide.rs")
    args = ap.parse_args()

    lines: list[str] = []
    lines.append("#![allow(clippy::approx_constant)]  // flattened geometry may coincide with constants")
    lines.append("//! Generated by scripts/gen_lucide.py from lucide-static")
    lines.append(f"//! v{args.version} (ISC license). Do not edit by hand;")
    lines.append("//! rerun the generator instead (it downloads each icon's")
    lines.append("//! SVG and flattens it to stroked polylines in Lucide's")
    lines.append("//! 24px viewBox, so every icon in the app is genuine Lucide")
    lines.append("//! geometry).")
    lines.append("//!")
    lines.append("//! Each entry is a list of subpaths; each subpath is a list of")
    lines.append("//! (x, y) points in Lucide's 24px viewBox. `icons.rs` scales them")
    lines.append("//! to the button at draw time.")
    lines.append("")
    lines.append("use super::icons::Icon;")
    lines.append("")
    lines.append("/// Icon geometry, in the 24px Lucide viewBox.")
    lines.append("pub(super) fn paths(icon: Icon) -> &'static [&'static [(f32, f32)]] {")
    lines.append("    match icon {")
    for variant, name in ICONS:
        url = BASE_URL.format(version=args.version, name=name)
        try:
            with urllib.request.urlopen(url, timeout=30) as resp:
                svg = resp.read()
        except OSError as e:
            print(f"could not fetch {name}: {e}", file=sys.stderr)
            return 1
        root = ET.fromstring(svg)
        subpaths = flatten_svg(root)
        if not subpaths:
            print(f"{name}: no geometry found", file=sys.stderr)
            return 1
        lines.append(f"        Icon::{variant} => &[")
        for sub in subpaths:
            if len(sub) < 2:
                continue
            lines.append(f"            &[{', '.join(fmt_pt(p) for p in sub)}],")
        lines.append("        ],")
    lines.append("    }")
    lines.append("}")

    with open(args.out, "w", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")
    print(f"wrote {args.out}: {len(ICONS)} icons from lucide-static v{args.version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
