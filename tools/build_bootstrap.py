#!/usr/bin/env python3
"""Assemble the first-run bootstrap archive from built base packages.

The archive is placed in android/app/src/main/assets/bootstrap-<arch>.tar.zst
and embedded in the APK.  It contains the base userland, JetBrainsMono Nerd
Font and the Autark exec shim, so the terminal works immediately after install.

Usage:
    python3 tools/build_bootstrap.py --arch x86_64
    python3 tools/build_bootstrap.py --arch aarch64
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BASE_PACKAGES = [
    "ncurses", "bash", "coreutils", "busybox", "tar", "gzip", "less", "nano",
    "htop", "jq", "autark", "ripgrep", "fd-find", "bat", "eza", "zoxide", "starship",
]
FONTS = [
    "JetBrainsMonoNerdFont-Regular.ttf",
    "JetBrainsMonoNerdFont-Bold.ttf",
    "JetBrainsMonoNerdFont-Italic.ttf",
    "JetBrainsMonoNerdFont-BoldItalic.ttf",
]


def log(msg: str) -> None:
    print(f"==> {msg}", flush=True)


def find_archive(name: str, arch: str) -> Path:
    matches = sorted((ROOT / "dist/packages").glob(f"{name}-*-{arch}.tar.zst"))
    if not matches:
        raise SystemExit(
            f"missing package archive for {name} ({arch}); "
            f"run tools/package_build.py --arch {arch} --packages {','.join(BASE_PACKAGES)}"
        )
    return matches[-1]


def extract(archive: Path, dest: Path) -> list[str]:
    zstd = subprocess.Popen(["zstd", "-q", "-dc", str(archive)], stdout=subprocess.PIPE)
    tar = subprocess.Popen(["tar", "-C", str(dest), "-xf", "-"], stdin=zstd.stdout)
    zstd.stdout.close()  # type: ignore[union-attr]
    tar.wait()
    zstd.wait()
    if tar.returncode != 0 or zstd.returncode != 0:
        raise SystemExit(f"cannot extract {archive}")
    listing = subprocess.run(
        ["tar", "--zstd", "-tf", str(archive)],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    files = sorted({line.rstrip("/") for line in listing.splitlines() if line and not line.endswith("/")})
    return files


def fragment_for(name: str, arch: str) -> Path:
    path = ROOT / "index/fragments" / f"{name}-{arch}.json"
    if not path.is_file():
        raise SystemExit(f"missing index fragment {path}; build the package first")
    return path


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--arch", choices=["x86_64", "aarch64"], required=True)
    ap.add_argument("--out", default="")
    ap.add_argument("--shim", default="", help="path to libautark-exec.so for this arch")
    args = ap.parse_args()
    arch = args.arch
    out = Path(args.out) if args.out else ROOT / f"android/app/src/main/assets/bootstrap-{arch}.tar.zst"
    out.parent.mkdir(parents=True, exist_ok=True)

    build_root = Path(os.environ.get("AUTARK_BOOTSTRAP_BUILD_DIR") or Path.home() / ".cache/agent-work/build/autark/bootstrap")
    build_root.mkdir(parents=True, exist_ok=True)
    root = build_root / f"root-{arch}"
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True)

    installed_packages = {}
    for name in BASE_PACKAGES:
        archive = find_archive(name, arch)
        log(f"add {archive.name}")
        files = extract(archive, root)
        fragment = json.loads(fragment_for(name, arch).read_text())
        installed_packages[name] = {
            "name": fragment["name"],
            "version": fragment["version"],
            "revision": fragment.get("revision", 1),
            "arch": fragment.get("arch", arch),
            "description": fragment.get("description", ""),
            "license": fragment.get("license", ""),
            "deps": fragment.get("deps", []),
            "conflicts": fragment.get("conflicts", []),
            "files": files,
            "installed_at": 0,
        }
    db_dir = root / "var/lib/autark"
    db_dir.mkdir(parents=True, exist_ok=True)
    (db_dir / "installed.json").write_text(
        json.dumps({"schema": 1, "packages": installed_packages}, indent=2, ensure_ascii=False) + "\n"
    )

    fonts_dir = root / "share/fonts"
    fonts_dir.mkdir(parents=True, exist_ok=True)
    for font in FONTS:
        src = ROOT / "assets/fonts" / font
        if not src.is_file():
            raise SystemExit(f"missing font {src}")
        shutil.copy2(src, fonts_dir / font)
    license_src = ROOT / "assets/fonts/OFL.txt"
    if license_src.is_file():
        (root / "share/doc/fonts").mkdir(parents=True, exist_ok=True)
        shutil.copy2(license_src, root / "share/doc/fonts/JetBrainsMono-OFL.txt")

    abi = {"aarch64": "arm64-v8a", "x86_64": "x86_64"}.get(arch, arch)
    shim = Path(args.shim) if args.shim else build_root / "shim" / f"libautark-exec-{arch}.so"
    if not shim.is_file():
        candidates = [
            build_root / "shim" / f"libautark-exec-{abi}.so",
            ROOT / f"android/app/src/main/jniLibs/{abi}/libautark-exec.so",
            ROOT / f"android/app/src/main/jniLibs/{abi}/libautark_exec.so",
        ]
        found = next((c for c in candidates if c.is_file()), None)
        if found is None:
            raise SystemExit(
                f"missing exec shim {shim}; build the Android native libraries first "
                "(tools/build_android.py --abis ...)"
            )
        shim = found
    (root / "lib").mkdir(parents=True, exist_ok=True)
    shutil.copy2(shim, root / "lib/libautark-exec.so")
    os.chmod(root / "lib/libautark-exec.so", 0o755)

    # Ensure basic directory layout exists in the prefix.
    for d in ["bin", "lib", "etc", "tmp", "var/lib/autark", "share"]:
        (root / d).mkdir(parents=True, exist_ok=True)

    entries = sorted(p.name for p in root.iterdir())
    tar = subprocess.Popen(
        ["tar", "--sort=name", "--mtime=@0", "--owner=0", "--group=0", "--numeric-owner",
         "--format=gnu", "-C", str(root), "-cf", "-", *entries],
        stdout=subprocess.PIPE,
    )
    zstd = subprocess.Popen(["zstd", "-q", "-19", "-f", "-o", str(out), "-"], stdin=tar.stdout)
    tar.stdout.close()  # type: ignore[union-attr]
    zstd.wait()
    tar.wait()
    if tar.returncode != 0 or zstd.returncode != 0:
        raise SystemExit("failed to create bootstrap archive")
    size = out.stat().st_size
    log(f"bootstrap {arch}: {out} ({size / 1024 / 1024:.1f} MiB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
