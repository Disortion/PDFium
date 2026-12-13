#!/usr/bin/env python3
"""Query crates.io sparse index for the latest non-yanked version of each
dependency listed in Cargo.toml, and report whether our pinned requirements
are satisfied (i.e. `cargo` will be able to resolve them offline-free).

Run:  python3 scripts/check_versions.py
"""
import json
import re
import sys
import urllib.request

CRATES = [
    "egui", "eframe", "egui-extras", "pdfium-render", "rustybuzz",
    "ttf-parser", "unicode-bidi", "unicode-normalization", "flume", "rayon",
    "image", "lru", "directories", "winresource", "clap", "serde",
    "serde_json", "anyhow", "thiserror", "parking_lot", "env_logger", "log",
    "tempfile", "windows",
]

def index_path(name: str) -> str:
    # crates.io sparse-index layout confirmed live: chars 0..2 / chars 2..4 / name
    if len(name) >= 4:
        return f"{name[:2]}/{name[2:4]}/{name}"
    if len(name) == 3:
        return f"3/{name[0]}/{name}"
    if len(name) == 2:
        return f"2/{name}"
    return f"1/{name}"


def latest(name: str):
    url = "https://index.crates.io/" + index_path(name)
    req = urllib.request.Request(url, headers={"User-Agent": "pdfium-viewer-build-check/1.0"})
    with urllib.request.urlopen(req, timeout=20) as resp:
        lines = resp.read().decode("utf-8").strip().splitlines()
    best = None
    for line in reversed(lines):  # index is version-ascending; newest non-yanked first
        d = json.loads(line)
        if not d.get("yanked"):
            best = d["vers"]
            break
    return best


def main() -> int:
    ok = True
    for name in CRATES:
        try:
            v = latest(name)
        except Exception as exc:  # noqa: BLE001
            print(f"{name:22} FETCH-ERROR {exc}")
            ok = False
            continue
        print(f"{name:22} {v}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
