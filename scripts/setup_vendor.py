#!/usr/bin/env python3
"""Download the prebuilt pdfium shared library from bblanchon/pdfium-binaries
into .vendor/, so `cargo run` and `cargo test` work with zero configuration.

The app loads the library at *runtime* (see src/core/library.rs); nothing is
linked at build time, and no admin rights are ever needed.

Usage:
  python3 scripts/setup_vendor.py              # platform of the current host
  python3 scripts/setup_vendor.py win          # force win-x64
  python3 scripts/setup_vendor.py linux        # force linux-x64
  python3 scripts/setup_vendor.py --force      # re-download even if present
"""

from __future__ import annotations

import argparse
import io
import platform
import shutil
import sys
import tarfile
import urllib.request

BASE = "https://github.com/bblanchon/pdfium-binaries/releases/latest/download"
ROOT = "https://github.com/bblanchon/pdfium-binaries/releases"  # docs only

PLATFORMS = {
    # name -> (asset, dest-dir)
    "win": ("pdfium-win-x64.tgz", ".vendor/pdfium-win-x64"),
    "linux": ("pdfium-linux-x64.tgz", ".vendor/pdfium-linux-x64"),
    # Android arm64 (phones/tablets/IWB panels). Loaded from the APK's
    # nativeLibraryDir at runtime (src/core/library.rs), never linked.
    "android-arm64": ("pdfium-android-arm64.tgz", ".vendor/pdfium-android-arm64"),
    # Android x86_64 — emulator/CI smoke only.
    "android-x64": ("pdfium-android-x64.tgz", ".vendor/pdfium-android-x64"),
}

IS_LATEST = "The tag above always points at the newest continuous build."


def host_key() -> str:
    if platform.system() == "Windows":
        return "win"
    return "linux"


def download(asset: str) -> bytes:
    url = f"{BASE}/{asset}"
    print(f"downloading {url}")
    req = urllib.request.Request(url, headers={"User-Agent": "pdfium-viewer-setup"})
    with urllib.request.urlopen(req, timeout=120) as resp:
        return resp.read()


def install(key: str, force: bool = False) -> bool:
    import os

    asset, dest = PLATFORMS[key]
    marker = os.path.join(dest, "VERSION")
    if os.path.isfile(marker) and not force:
        print(f"{dest} already present (VERSION exists) — skipping; use --force to refresh")
        return True

    data = download(asset)
    os.makedirs(dest, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        tar.extractall(dest)  # trusted source; Python >=3.12 filters by default

    print(f"installed {asset} -> {dest}")
    # Where the runtime loader looks (src/core/library.rs):
    #   win           : .vendor/pdfium-win-x64/bin/pdfium.dll
    #   linux         : .vendor/pdfium-linux-x64/lib/libpdfium.so
    #   android-arm64 : .vendor/pdfium-android-arm64/lib/libpdfium.so
    # (device builds load from the APK's nativeLibraryDir instead)
    return True


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("platform", nargs="?", choices=sorted(PLATFORMS),
                    help="which build to fetch (default: this host)")
    ap.add_argument("--force", action="store_true", help="re-download even if present")
    ap.add_argument("--all", action="store_true", help="fetch every known platform")
    args = ap.parse_args()

    if args.all:
        keys = sorted(PLATFORMS)
    else:
        keys = [args.platform or host_key()]

    ok = True
    for k in keys:
        try:
            ok = install(k, force=args.force) and ok
        except Exception as exc:  # noqa: BLE001
            print(f"error fetching {k}: {exc}", file=sys.stderr)
            ok = False
    if not ok:
        print("See also: manual downloads from " + ROOT, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
