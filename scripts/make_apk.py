#!/usr/bin/env python3
"""Assemble the release APK with plain SDK tools (no Gradle).

Pipeline (each step uses a stock SDK command; no AndroidX, no Java sources):
  1. aapt2 compile/link — resources + manifest, with the versionCode/
     versionName from --version, falling back to Cargo.toml. The release
     workflow passes the tag's version, so releases version themselves
     from the tag; Cargo.toml only versions local builds.
  2. cargo build --release --target aarch64-linux-android --no-default-features
     --features glass (produces target/aarch64-linux-android/release/
     libbutterpdf.so — MuPDF, the classic interface and the Liquid Glass
     one compiled in; it is the only native library).
  3. zip: unaligned APK -> zipalign -f 4096 (16 KB pages, Android 15+)
  4. apksigner sign (release keystore from ANDROID_KEYSTORE or a generated
     debug one).

Usage:
  python3 scripts/make_apk.py                # release arm64
  python3 scripts/make_apk.py --debug        # debug build + debug keystore
  python3 scripts/make_apk.py --target x86_64  # for the emulator
  python3 scripts/make_apk.py --version 7.5.0  # tag-driven release build
"""
from __future__ import annotations

import argparse
import base64
import glob as _glob
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
MANIFEST = os.path.join(ROOT, "android", "app", "src", "main", "AndroidManifest.xml")
RES = os.path.join(ROOT, "android", "app", "src", "main", "res")

MIN_SDK = 23
# targetSdk is pinned: "newest platform installed on the machine" silently
# drifts with runner images / local SDK state. CI installs exactly this one.
TARGET_SDK = 35

# Rust triple -> Android ABI directory name inside the APK (lib/<abi>/).
# Only these directory names are recognized by the package manager; a Rust
# target name like "aarch64" would be silently ignored (no libs extracted,
# NativeActivity cannot dlopen them).
ABI = {"aarch64": "arm64-v8a", "x86_64": "x86_64"}

# The one native library the APK ships: our cdylib with MuPDF linked in.
CDYLIB = "libbutterpdf.so"



def cargo_version() -> tuple[int, int, int, str]:
    txt = open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8").read()
    for line in txt.splitlines():
        line = line.strip()
        if line.startswith("version"):
            v = line.split("=", 1)[1].strip().strip('"')
            return parse_version(v)
    raise RuntimeError("version not found in Cargo.toml")


def parse_version(s: str) -> tuple[int, int, int, str]:
    """A strict `X.Y.Z` — the release tags carry exactly this (minus the
    leading `v`), and aapt2 rejects anything fancier anyway."""
    major, minor, patch = (int(x) for x in s.split("."))
    return major, minor, patch, s


def version_code(major: int, minor: int, patch: int) -> int:
    # Same scheme as the desktop installers: enough headroom for hotfixes.
    return major * 10_000 + minor * 100 + patch


def sdk_tool(name: str) -> str:
    sdk = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT")
    if not sdk:
        raise RuntimeError("ANDROID_HOME not set; install the SDK (see docs/ANDROID.md)")
    for sub in ("build-tools", "cmdline-tools"):
        base = os.path.join(sdk, sub)
        if not os.path.isdir(base):
            continue
        for entry in sorted(os.listdir(base), reverse=True):
            # aapt2/zipalign ship as native .exe on Windows; only the jar
            # wrappers (apksigner & co) have .bat launchers — appending
            # .bat unconditionally broke every native tool on Windows.
            names = (name + ".exe", name + ".bat", name) if os.name == "nt" else (name,)
            for n in names:
                candidate = os.path.join(base, entry, n)
                if os.path.exists(candidate):
                    return candidate
    raise RuntimeError(f"{name} not found under {sdk}; run sdkmanager to install build-tools")


def resolve_keystore(tmp: str) -> str:
    """ANDROID_KEYSTORE: a file path, or base64-encoded keystore bytes (the
    CI-secret form — GitHub secrets can't hold binaries). Unset/empty falls
    back to a generated local debug keystore: fine for local installs, but
    every CI run would then sign with a fresh key and break app updates."""
    env = (os.environ.get("ANDROID_KEYSTORE") or "").strip()
    if env and os.path.isfile(env):
        return env
    if env:
        try:
            blob = base64.b64decode(env)
        except Exception as e:
            raise SystemExit(f"ANDROID_KEYSTORE is neither a file path nor valid base64: {e}")
        path = os.path.join(tmp, "release.keystore")
        with open(path, "wb") as f:
            f.write(blob)
        return path
    path = os.path.join(ROOT, "android", "debug.keystore")
    if not os.path.isfile(path):
        gen_debug_keystore(path)
        print(f"generated debug keystore at {path}")
    return path


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--debug", action="store_true", help="debug build (default release)")
    ap.add_argument("--target", default="aarch64",
                    choices=["aarch64", "x86_64"], help="Android ABI to build")
    ap.add_argument("--out", default=None, help="output APK path")
    ap.add_argument(
        "--version",
        default=None,
        metavar="X.Y.Z",
        help="APK version override. The release workflow passes the tag's "
             "version so releases version themselves from the tag; unset, "
             "the APK carries the Cargo.toml version (local builds).",
    )
    args = ap.parse_args()

    profile = "debug" if args.debug else "release"
    rust_target = f"{args.target}-linux-android"

    major, minor, patch, vstr = (
        parse_version(args.version) if args.version else cargo_version()
    )
    vcode = version_code(major, minor, patch)
    label = "debug" if args.debug else "release"
    out = args.out or os.path.join(ROOT, "dist", f"ButterPDF-{vstr}-android-{args.target}-{label}.apk")
    os.makedirs(os.path.dirname(out), exist_ok=True)

    print(f"building ButterPDF {vstr} (versionCode {vcode}) for {rust_target} [{profile}]")

    # 1. cargo build --------------------------------------------------
    # --features glass compiles the Liquid Glass interface (wgpu/Vulkan)
    # into the same .so; android_main starts whichever interface the saved
    # choice names, so the APK carries both.
    cmd = [
        "cargo",
        "build",
        f"--target={rust_target}",
        "--no-default-features",
        "--features",
        "glass",
    ]
    if not args.debug:
        cmd.append("--release")
    print("+", " ".join(cmd))
    if subprocess.call(cmd, cwd=ROOT) != 0:
        return 1
    so = os.path.join(ROOT, "target", rust_target, profile, CDYLIB)
    if not os.path.isfile(so):
        print(f"missing {so}", file=sys.stderr)
        return 1

    # 2. resources + manifest ----------------------------------------
    sdk = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or "."
    # Only numeric platform dirs (android-34, android-35). SDK-extension
    # dirs like android-ext12 have no usable android.jar and would crash
    # the int() sort key (they exist on GitHub's runners).
    platforms = sorted(
        (
            d for d in _glob.glob(os.path.join(sdk, "platforms", "android-*"))
            if os.path.isdir(d) and d.rsplit("-", 1)[1].isdigit()
        ),
        key=lambda d: int(d.rsplit("-", 1)[1]),
    )
    if not platforms:
        raise RuntimeError("no Android platform under the SDK; run sdkmanager (see docs/ANDROID.md)")
    pinned = os.path.join(sdk, "platforms", f"android-{TARGET_SDK}")
    platform = pinned if os.path.isdir(pinned) else platforms[-1]
    if platform != pinned:
        print(f"warning: platforms;android-{TARGET_SDK} not installed — falling back to "
              f"{os.path.basename(platform)}; targetSdk is not pinned", file=sys.stderr)
    android_jar = os.path.join(platform, "android.jar")
    print(f"platform jar: {android_jar}")
    target_api = platform.rsplit("-", 1)[1]

    with tempfile.TemporaryDirectory() as tmp:
        compiled = os.path.join(tmp, "res.zip")
        link_out = os.path.join(tmp, "linked")
        os.makedirs(link_out, exist_ok=True)
        print("+ aapt2 compile")
        subprocess.run([sdk_tool("aapt2"), "compile", "--dir", RES, "-o", compiled], check=True)
        print("+ aapt2 link")
        subprocess.run([
            sdk_tool("aapt2"), "link",
            "-I", android_jar,
            "--manifest", MANIFEST,
            # aapt2 flags are kebab-case; --versionCode (aapt1 style)
            # exits with "unknown option".
            "--version-code", str(vcode),
            "--version-name", vstr,
            "--min-sdk-version", str(MIN_SDK),
            "--target-sdk-version", target_api,
            "-o", os.path.join(link_out, "base.apk"),
            compiled,
        ], check=True)

        # 3. add the native library ------------------------------------
        # libbutterpdf.so carries the whole app *and* the MuPDF engine —
        # nothing else is packed or dlopened.
        jni_dir = os.path.join(link_out, "lib", ABI[args.target])
        os.makedirs(jni_dir, exist_ok=True)
        shutil.copy2(so, os.path.join(jni_dir, CDYLIB))

        # aapt2's base.apk already holds the root AndroidManifest.xml and
        # resources. Add the native libs INTO that zip — wrapping base.apk
        # in a new archive would bury the manifest and the APK would not
        # install.
        apk_unaligned = os.path.join(tmp, "unaligned.apk")
        shutil.copy2(os.path.join(link_out, "base.apk"), apk_unaligned)
        subprocess.run(
            [
                "zip", "-q", apk_unaligned,
                os.path.join("lib", ABI[args.target], CDYLIB),
            ],
            cwd=link_out, check=True,
        )

        # 4. zipalign ---------------------------------------------------
        print("+ zipalign")
        aligned = os.path.join(tmp, "aligned.apk")
        subprocess.run([sdk_tool("zipalign"), "-f", "4096", apk_unaligned, aligned], check=True)

        # 5. sign ------------------------------------------------------
        print("+ apksigner")
        keystore = resolve_keystore(tmp)
        # `or` (not a get-default): CI passes unset secrets through as EMPTY
        # strings, which must fall back to the debug-keystore password too.
        ks_pass = os.environ.get("ANDROID_KEYSTORE_PASS") or "android"
        subprocess.run([
            sdk_tool("apksigner"), "sign",
            "--ks", keystore,
            # apksigner only accepts coded passwords: pass:<pw> / env:<name>
            # / file:<path> — a bare value is rejected at startup.
            "--ks-pass", "pass:" + ks_pass,
            "--out", out,
            aligned,
        ], check=True)
        subprocess.run([sdk_tool("apksigner"), "verify", "--print-certs", out], check=True)

    size = os.path.getsize(out)
    print(f"OK {out} ({size / 1e6:.1f} MB)")
    print(f"sha256: {hashlib.sha256(open(out, 'rb').read()).hexdigest()[:16]}…")
    return 0


def gen_debug_keystore(path: str) -> None:
    subprocess.run([
        "keytool", "-genkeypair",
        "-keystore", path,
        "-storepass", "android",
        "-keypass", "android",
        "-alias", "androiddebugkey",
        "-dname", "CN=Android Debug,O=Android,C=US",
        "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000",
    ], check=True)


if __name__ == "__main__":
    raise SystemExit(main())
