#!/usr/bin/env python3
"""Fetch/generate the binary assets the build needs, so the repository stays
text-only (small clone) while `cargo build` works with zero manual steps.

  1. Fonts  — Noto Sans Arabic Regular/Bold from the official Noto repo
              (embedded into the exe for UI Arabic via include_bytes!)
  2. Icons  — PNG sizes + Windows .ico rendered from assets/icons/icon.svg
  3. Fixture — tests/fixtures/arabic.pdf used by the integration test
              (pass --fixture to also generate it)

Run:  python3 scripts/fetch_assets.py [--fixture] [--force]

Used by GitHub Actions and (best-effort) automatically by build.rs when the
fonts are missing. Nothing here needs admin rights.
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
FONT_DIR = os.path.join(ROOT, "assets", "fonts")
ICON_DIR = os.path.join(ROOT, "assets", "icons")

# Official Noto fonts repository — stable raw URLs.
FONT_URLS = {
    "NotoSansArabic-Regular.ttf": (
        "https://raw.githubusercontent.com/notofonts/notofonts.github.io/"
        "main/fonts/NotoSansArabic/hinted/ttf/NotoSansArabic-Regular.ttf"
    ),
    "NotoSansArabic-Bold.ttf": (
        "https://raw.githubusercontent.com/notofonts/notofonts.github.io/"
        "main/fonts/NotoSansArabic/hinted/ttf/NotoSansArabic-Bold.ttf"
    ),
}

FONT_LICENSE_URL = (
    "https://raw.githubusercontent.com/notofonts/notofonts.github.io/"
    "main/fonts/NotoSansArabic/OFL.txt"
)


def fetch_fonts(force: bool) -> None:
    os.makedirs(FONT_DIR, exist_ok=True)
    for name, url in FONT_URLS.items():
        dest = os.path.join(FONT_DIR, name)
        if os.path.isfile(dest) and os.path.getsize(dest) > 10_000 and not force:
            print(f"font {name}: present, skipping")
            continue
        print(f"downloading {name}")
        req = urllib.request.Request(url, headers={"User-Agent": "pdfium-viewer-setup"})
        with urllib.request.urlopen(req, timeout=120) as resp:
            data = resp.read()
        if len(data) < 10_000:
            raise SystemExit(f"{name}: suspiciously small download ({len(data)} bytes)")
        with open(dest, "wb") as fh:
            fh.write(data)
    # Ship the font license alongside (OFL requires it for redistribution).
    lic = os.path.join(FONT_DIR, "OFL.txt")
    if not os.path.isfile(lic):
        try:
            req = urllib.request.Request(FONT_LICENSE_URL, headers={"User-Agent": "pdfium-viewer-setup"})
            with urllib.request.urlopen(req, timeout=60) as resp:
                with open(lic, "wb") as fh:
                    fh.write(resp.read())
        except Exception as exc:  # noqa: BLE001
            print(f"note: could not fetch OFL.txt ({exc}); obtain it when redistributing fonts")


def gen_icons(force: bool) -> None:
    """Render icon.svg -> PNGs + .ico + Android mipmaps via scripts/gen_icon.py."""
    want = [os.path.join(ICON_DIR, f"icon-{s}.png") for s in (16, 24, 32, 48, 64, 128, 256)]
    want.append(os.path.join(ICON_DIR, "icon.ico"))
    # Android launcher icons (checked in CI so the APK step never runs dry).
    for dpi in ("mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"):
        want.append(os.path.join(ROOT, "android", "app", "src", "main", "res",
                                 f"mipmap-{dpi}", "ic_launcher.png"))
    missing = [p for p in want if not os.path.isfile(p)]
    if not missing and not force:
        print("icons: present, skipping")
        return
    subprocess.run([sys.executable, os.path.join(HERE, "gen_icon.py")], check=True)


def gen_fixture(force: bool) -> None:
    out = os.path.join(ROOT, "tests", "fixtures", "arabic.pdf")
    if os.path.isfile(out) and not force:
        print("fixture: present, skipping")
        return
    subprocess.run([sys.executable, os.path.join(HERE, "make_fixture.py")], check=True)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--fixture", action="store_true", help="also generate the test fixture PDF")
    ap.add_argument("--force", action="store_true", help="re-download/regenerate everything")
    args = ap.parse_args()

    try:
        fetch_fonts(args.force)
        gen_icons(args.force)
        if args.fixture:
            gen_fixture(args.force)
    except SystemExit:
        raise
    except Exception as exc:  # noqa: BLE001
        print(f"error: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
