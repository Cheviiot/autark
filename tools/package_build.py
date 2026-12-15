#!/usr/bin/env python3
"""Build Autark packages from recipes and write index fragments.

A recipe lives in `recipes/<name>/recipe.toml` with an optional `build.sh`
(adapted from termux-packages or written for Autark).  The builder downloads
and verifies sources, cross-compiles with the Android NDK, stages files under
an isolated prefix, creates a deterministic `.tar.zst` archive in
`dist/packages/`, and records metadata in `index/fragments/<name>-<arch>.json`.

Usage:
    python3 tools/package_build.py --arch x86_64 --packages bash,ncurses
    python3 tools/package_build.py --arch aarch64 --all
    python3 tools/package_build.py --arch x86_64 --packages autark --skip-existing

Environment:
    ANDROID_HOME / ANDROID_NDK_HOME   SDK / NDK locations
    AUTARK_INDEX_URL                  override package download base URL (for
                                      local index development)
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import time
import tomllib
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEVICE_PREFIX = "/data/user/0/io.github.cheviiot.autark/files/usr"
DEFAULT_BUILD = Path.home() / ".cache/agent-work/build/autark/packages"
DEFAULT_SOURCES = Path.home() / ".cache/agent-work/build/autark/sources"
DEFAULT_SDK = Path.home() / ".local/share/toolchains/android-sdk"
DEFAULT_NDK = "29.0.14206865"
DEFAULT_NDK_RELEASE = "https://github.com/Cheviiot/autark/releases/download/packages-v1"

ARCHES = {
    "x86_64": {"triple": "x86_64-linux-android", "clang": "x86_64-linux-android35", "abi": "x86_64"},
    "aarch64": {"triple": "aarch64-linux-android", "clang": "aarch64-linux-android35", "abi": "aarch64"},
    "any": {"triple": "any", "clang": "", "abi": "any"},
}
DEVICE_ARCH = {"x86_64": "x86_64", "aarch64": "aarch64"}


def log(msg: str) -> None:
    print(f"==> {msg}", flush=True)


def run(cmd: list[str], env: dict[str, str], cwd: Path | None = None) -> None:
    timeout = float(os.environ.get("AUTARK_BUILD_TIMEOUT", "0") or 0)
    if timeout <= 0:
        proc = subprocess.run([str(c) for c in cmd], env=env, cwd=cwd)
        if proc.returncode != 0:
            raise SystemExit(f"command failed ({proc.returncode}): {' '.join(map(str, cmd))}")
        return
    proc = subprocess.Popen([str(c) for c in cmd], env=env, cwd=cwd, start_new_session=True)
    try:
        rc = proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, 9)
        except OSError:
            pass
        proc.wait()
        raise SystemExit(f"command timed out after {timeout:.0f}s: {' '.join(map(str, cmd))}")
    if rc != 0:
        raise SystemExit(f"command failed ({rc}): {' '.join(map(str, cmd))}")


def locate_ndk() -> Path:
    env_ndk = os.environ.get("ANDROID_NDK_HOME") or os.environ.get("ANDROID_NDK_ROOT")
    if env_ndk and Path(env_ndk).is_dir():
        return Path(env_ndk)
    sdk = Path(os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or DEFAULT_SDK)
    pref = sdk / "ndk" / DEFAULT_NDK
    if pref.is_dir():
        return pref
    ndks = sorted((sdk / "ndk").glob("*")) if (sdk / "ndk").is_dir() else []
    if not ndks:
        raise SystemExit(f"Android NDK not found (looked in {sdk}/ndk)")
    return ndks[-1]


def llvm_bin(ndk: Path) -> Path:
    return ndk / "toolchains/llvm/prebuilt/linux-x86_64/bin"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def download_source(url: str, expected_sha: str, cache: Path) -> Path:
    cache.mkdir(parents=True, exist_ok=True)
    name = url.rstrip("/").split("/")[-1]
    if not name or "?" in name:
        name = hashlib.sha256(url.encode()).hexdigest()[:16]
    dest = cache / name
    if dest.exists() and (not expected_sha or sha256_file(dest) == expected_sha):
        return dest
    # Check alternative cached names (crates.io download URL vs static.crates.io).
    last_err = None
    for attempt in range(4):
        try:
            log(f"fetch {url}")
            tmp = dest.with_suffix(dest.suffix + ".part")
            with urllib.request.urlopen(url, timeout=120) as resp, open(tmp, "wb") as out:
                shutil.copyfileobj(resp, out, 1 << 20)
            actual = sha256_file(tmp)
            if expected_sha and actual != expected_sha:
                tmp.unlink(missing_ok=True)
                raise SystemExit(f"sha256 mismatch for {url}: expected {expected_sha}, got {actual}")
            tmp.replace(dest)
            return dest
        except SystemExit:
            raise
        except Exception as err:  # noqa: BLE001
            last_err = err
            time.sleep(2 * (attempt + 1))
    raise SystemExit(f"cannot download {url}: {last_err}")


def extract_source(archive: Path, dest: Path) -> None:
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    with open(archive, "rb") as fh:
        magic = fh.read(8)
    if magic == b"!<arch>\n":
        # Debian .deb packages are ar archives containing data.tar.*.
        tmp = dest.parent / (dest.name + "-ar")
        shutil.rmtree(tmp, ignore_errors=True)
        tmp.mkdir(parents=True)
        run(["ar", "x", str(archive)], os.environ.copy(), cwd=tmp)
        data_members = sorted(tmp.glob("data.tar*"))
        if not data_members:
            raise SystemExit(f"deb archive without data.tar.*: {archive}")
        with tarfile.open(data_members[0], "r:*") as tf:
            for m in tf.getmembers():
                name = m.name
                while name.startswith("./"):
                    name = name[2:]
                if name in ("", "."):
                    continue
                m.name = name
                if ".." in Path(m.name).parts or Path(m.name).is_absolute():
                    continue
                tf.extract(m, dest, filter="tar")
        shutil.rmtree(tmp, ignore_errors=True)
        return
    with tarfile.open(archive, "r:*") as tf:
        members = tf.getmembers()
        # Strip the single top-level directory if all members share it.
        top = None
        roots = set()
        for m in members:
            parts = Path(m.name).parts
            if len(parts) >= 1 and parts[0] not in (".", ""):
                roots.add(parts[0])
        if len(roots) == 1 and all(len(Path(m.name).parts) > 1 or m.isdir() for m in members):
            top = next(iter(roots))
        for m in members:
            parts = Path(m.name).parts
            if top is not None:
                if parts and parts[0] == top:
                    parts = parts[1:]
                else:
                    continue
            if not parts:
                continue
            m.name = str(Path(*parts))
            # Prevent path traversal in third-party archives.
            if ".." in Path(m.name).parts or Path(m.name).is_absolute():
                continue
            tf.extract(m, dest, filter="tar")


def recipe_base_env(arch: str, ndk: Path, stage: Path, srcdir: Path, build_root: Path, jobs: int) -> dict[str, str]:
    info = ARCHES[arch]
    lb = llvm_bin(ndk)
    clang = lb / f"{info['clang']}-clang"
    target = info["triple"]
    env_suffix = target.replace("-", "_")
    sysroot = build_root.parent / f"sysroot-{arch}"
    env = os.environ.copy()
    env.update({
        "AUTARK_ARCH": arch,
        "AUTARK_SYSROOT": str(sysroot),
        "AUTARK_TRIPLE": target,
        "AUTARK_PREFIX": DEVICE_PREFIX,
        "PREFIX": DEVICE_PREFIX,
        "STAGE": str(stage),
        "SRCDIR": str(srcdir),
        "WORKDIR": str(build_root),
        "JOBS": str(jobs),
        "MAKEFLAGS": f"-j{jobs}",
        "CC": str(clang),
        "CXX": str(lb / f"{info['clang']}-clang++"),
        "AR": str(lb / "llvm-ar"),
        "RANLIB": str(lb / "llvm-ranlib"),
        "STRIP": str(lb / "llvm-strip"),
        "NM": str(lb / "llvm-nm"),
        "LD": str(clang),
        "CFLAGS": f"-O2 -fPIC -I{sysroot}/include",
        "CXXFLAGS": f"-O2 -fPIC -I{sysroot}/include",
        "CPPFLAGS": f"-I{sysroot}/include",
        "LDFLAGS": f"-L{sysroot}/lib -Wl,-rpath,{DEVICE_PREFIX}/lib -Wl,-z,max-page-size=16384",
        "PKG_CONFIG_PATH": f"{sysroot}/lib/pkgconfig:{sysroot}/share/pkgconfig",
        "PKG_CONFIG_LIBDIR": f"{sysroot}/lib/pkgconfig:{sysroot}/share/pkgconfig",
        "CONFIG_SITE": str(build_root / "config.site"),
        "HOST_CC": "gcc",
        "BUILD_CC": "gcc",
        f"CC_{env_suffix}": str(clang),
        f"CXX_{env_suffix}": str(lb / f"{info['clang']}-clang++"),
        f"AR_{env_suffix}": str(lb / "llvm-ar"),
        f"RANLIB_{env_suffix}": str(lb / "llvm-ranlib"),
        f"CFLAGS_{env_suffix}": "-O2 -fPIC",
        f"CXXFLAGS_{env_suffix}": "-O2 -fPIC",
        f"CARGO_TARGET_{target.upper().replace('-', '_')}_LINKER": str(clang),
        "ANDROID_NDK_HOME": str(ndk),
        "ANDROID_NDK_ROOT": str(ndk),
        "RUSTFLAGS": "-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384",
        "CARGO_TARGET_DIR": str(build_root.parent / f"cargo-target-{arch}"),
        "CARGO_BUILD_JOBS": str(jobs),
        "CARGO_PROFILE_RELEASE_STRIP": "symbols",
        "TMPDIR": str(build_root / "tmp"),
    })
    (build_root / "tmp").mkdir(parents=True, exist_ok=True)
    return env


def create_archive(stage: Path, out_path: Path) -> tuple[str, int, int]:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    entries = sorted(p.name for p in stage.iterdir())
    if not entries:
        raise SystemExit(f"stage {stage} is empty")
    # Deterministic tar stream piped through zstd.
    tar_cmd = [
        "tar", "--sort=name", "--mtime=@0", "--owner=0", "--group=0",
        "--numeric-owner", "--format=gnu", "-C", str(stage), "-cf", "-", *entries,
    ]
    zstd_cmd = ["zstd", "-q", "-19", "-f", "-o", str(out_path), "-"]
    tar = subprocess.Popen(tar_cmd, stdout=subprocess.PIPE)
    zstd = subprocess.Popen(zstd_cmd, stdin=tar.stdout)
    tar.stdout.close()  # type: ignore[union-attr]
    zstd.wait()
    tar.wait()
    if tar.returncode != 0 or zstd.returncode != 0:
        raise SystemExit(f"archive creation failed for {out_path}")
    installed_size = 0
    for p in stage.rglob("*"):
        if p.is_file() and not p.is_symlink():
            installed_size += p.stat().st_size
    return sha256_file(out_path), installed_size, out_path.stat().st_size


def load_recipe(name: str) -> dict:
    path = ROOT / "recipes" / name / "recipe.toml"
    if not path.is_file():
        raise SystemExit(f"recipe not found: {path}")
    with open(path, "rb") as f:
        return tomllib.load(f)


def extract_archive_to(archive: Path, dest: Path) -> None:
    dest.mkdir(parents=True, exist_ok=True)
    zstd = subprocess.Popen(["zstd", "-q", "-dc", str(archive)], stdout=subprocess.PIPE)
    tar = subprocess.Popen(["tar", "-C", str(dest), "-xf", "-"], stdin=zstd.stdout)
    zstd.stdout.close()  # type: ignore[union-attr]
    tar.wait()
    zstd.wait()
    if tar.returncode != 0 or zstd.returncode != 0:
        raise SystemExit(f"cannot extract {archive} into {dest}")


def refresh_sysroot(build_root: Path, dist_dir: Path, arch: str) -> Path:
    sysroot = build_root / f"sysroot-{arch}"
    frag_dir = ROOT / "index" / "fragments"
    if frag_dir.is_dir():
        for frag in sorted(frag_dir.glob(f"*-{arch}.json")):
            try:
                meta = json.loads(frag.read_text())
            except Exception:  # noqa: BLE001
                continue
            archive = dist_dir / f"{meta['name']}-{meta['version']}-{meta.get('revision', 1)}-{arch}.tar.zst"
            if archive.exists():
                extract_archive_to(archive, sysroot)
    return sysroot


def build_one(name: str, arch: str, ndk: Path, build_root: Path, dist_dir: Path, jobs: int, skip_existing: bool) -> dict:
    recipe = load_recipe(name)
    arches = recipe.get("arch", ["aarch64", "x86_64"])
    if arch not in arches:
        raise SystemExit(f"recipe {name} does not support arch {arch}")
    version = str(recipe["version"])
    revision = int(recipe.get("revision", 1))
    pkg_build_root = build_root / f"{name}-{arch}"
    stage = pkg_build_root / "stage"
    srcdir = pkg_build_root / "src"
    if pkg_build_root.exists():
        shutil.rmtree(pkg_build_root)
    stage.mkdir(parents=True)
    srcdir.mkdir(parents=True)

    archive_path = dist_dir / f"{name}-{version}-{revision}-{arch}.tar.zst"
    fragment_path = ROOT / "index" / "fragments" / f"{name}-{arch}.json"
    if skip_existing and archive_path.exists() and fragment_path.exists():
        log(f"{name} {version} ({arch}): up to date, skipping")
        return json.loads(fragment_path.read_text())

    # Which repository/release will host this archive?  Local builds use
    # file:// URLs so the package manager can install them immediately; CI
    # passes --release-base https://github.com/.../releases/download/....
    release_base = os.environ.get("AUTARK_PACKAGE_BASE_URL", "")
    url = (
        f"{release_base.rstrip('/')}/{archive_path.name}"
        if release_base
        else f"file://{archive_path.resolve()}"
    )
    if release_base and not release_base.startswith(("https://", "http://", "file://")):
        raise SystemExit("AUTARK_PACKAGE_BASE_URL must start with https:// or file://")

    if arch == "any":
        env = os.environ.copy()
        env.update({
            "AUTARK_ARCH": "any",
            "AUTARK_PREFIX": DEVICE_PREFIX,
            "PREFIX": DEVICE_PREFIX,
            "STAGE": str(stage),
            "SRCDIR": str(srcdir),
            "WORKDIR": str(pkg_build_root),
            "JOBS": str(jobs),
        })
    else:
        env = recipe_base_env(arch, ndk, stage, srcdir, pkg_build_root, jobs)
    # Generic configure cache for autoconf cross builds.
    (pkg_build_root / "config.site").write_text(
        "ac_cv_func_malloc_0_nonnull=yes\n"
        "ac_cv_func_realloc_0_nonnull=yes\n"
        "ac_cv_func_posix_spawn=no\n"
    )

    build = recipe.get("build", {})
    btype = build.get("type", "script")
    sources = recipe.get("sources", [])
    if sources:
        src_cache = Path(os.environ.get("AUTARK_SOURCE_CACHE") or DEFAULT_SOURCES)
        first_archive = None
        for i, src in enumerate(sources):
            archive = download_source(src["url"], src.get("sha256", ""), src_cache)
            if first_archive is None:
                first_archive = archive
        extract_source(first_archive, srcdir)

    for patch in recipe.get("patches", []):
        patch_path = ROOT / "recipes" / name / patch
        if not patch_path.is_file():
            raise SystemExit(f"patch not found: {patch_path}")
        run(["patch", "-p1", "--batch", "-i", str(patch_path)], env, cwd=srcdir)

    log(f"building {name} {version}-{revision} for {arch} ({btype})")
    if btype == "cargo":
        cargo_args = [
            "cargo", "install",
            "--path", str(srcdir),
            "--root", str(stage),
            "--target", ARCHES[arch]["triple"],
        ]
        if (srcdir / "Cargo.lock").exists() and build.get("locked", True):
            cargo_args.append("--locked")
        if build.get("no_default_features", False):
            cargo_args.append("--no-default-features")
        features = build.get("features", [])
        if features:
            cargo_args += ["--features", ",".join(features)]
        cargo_args.append("--force")
        run(cargo_args, env)
    elif btype == "workspace-cargo":
        crate = build["crate"]
        bin_name = build.get("bin", crate)
        args = ["cargo", "build", "-p", crate, "--bin", bin_name, "--release", "--target", ARCHES[arch]["triple"]]
        run(args, env, cwd=ROOT)
        target_root = Path(env.get("CARGO_TARGET_DIR") or (ROOT / "target"))
        built = target_root / ARCHES[arch]["triple"] / "release" / bin_name
        if not built.exists():
            raise SystemExit(f"built binary not found: {built}")
        (stage / "bin").mkdir(parents=True, exist_ok=True)
        shutil.copy2(built, stage / "bin" / build.get("install_name", bin_name))
    elif btype == "busybox-applet":
        applet = build["applet"]
        target = build.get("busybox", "busybox")
        if "/" in applet or applet in ("", ".", ".."):
            raise SystemExit(f"invalid applet name {applet!r}")
        (stage / "bin").mkdir(parents=True, exist_ok=True)
        os.symlink(target, stage / "bin" / applet)
    elif btype == "script":
        script = ROOT / "recipes" / name / build.get("script", "build.sh")
        if not script.is_file():
            raise SystemExit(f"build script not found: {script}")
        run(["bash", str(script)], env, cwd=pkg_build_root)
    else:
        raise SystemExit(f"unknown build type {btype!r} in {name}")

    # Autotools installs with DESTDIR=$STAGE and --prefix=$AUTARK_PREFIX land
    # under $STAGE$AUTARK_PREFIX; fold that tree back to the stage root.
    nested = stage / DEVICE_PREFIX.lstrip("/")
    if nested.is_dir():
        for child in sorted(nested.iterdir()):
            target = stage / child.name
            if target.exists():
                if target.is_dir() and child.is_dir():
                    shutil.copytree(child, target, symlinks=True, dirs_exist_ok=True)
                    shutil.rmtree(child)
                    continue
                if target.is_dir():
                    shutil.rmtree(target)
                else:
                    target.unlink()
            shutil.move(str(child), str(target))
        # Remove the now-empty nested data directory chain.
        cur = nested
        while cur != stage and cur.exists():
            try:
                cur.rmdir()
            except OSError:
                break
            cur = cur.parent

    # `cargo install` leaves registry metadata at the install root; it is not
    # part of the package files and would conflict with other Rust packages.
    for junk in (".crates.toml", ".crates2.json"):
        (stage / junk).unlink(missing_ok=True)

    # License files.
    doc_dir = stage / "share/doc" / name
    copied_license = False
    for lf in recipe.get("license_files", []):
        src = srcdir / lf
        if not src.is_file():
            alt = ROOT / "recipes" / name / lf
            if alt.is_file():
                src = alt
        if src.is_file():
            doc_dir.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, doc_dir / Path(lf).name)
            copied_license = True
    if not copied_license:
        # Cargo crates usually ship LICENSE*/COPYING* files at their root; keep
        # the upstream license texts in the package.
        for pattern in ("LICENSE*", "LICENCE*", "COPYING*", "UNLICENSE*"):
            for lic in sorted(srcdir.glob(pattern)):
                if lic.is_file():
                    doc_dir.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(lic, doc_dir / lic.name)
                    copied_license = True
    if not copied_license:
        doc_dir.mkdir(parents=True, exist_ok=True)
        (doc_dir / "LICENSE").write_text(
            f"{name} {version}\nLicense: {recipe.get('license', 'unknown')}\nUpstream: {recipe.get('homepage', '')}\n"
        )

    # Optional post-install script (runs with STAGE/AUTARK_PREFIX set).
    if build.get("post_script"):
        post = ROOT / "recipes" / name / build["post_script"]
        run(["bash", str(post)], env, cwd=pkg_build_root)

    # Strip host-specific pkgconfig prefixes? Keep device prefix; adjust staged
    # .pc files so the prefix points at the device runtime prefix already.

    sha, size, download_size = create_archive(stage, archive_path)
    deps = recipe.get("deps", [])
    conflicts = recipe.get("conflicts", [])
    meta = {
        "name": name,
        "version": version,
        "revision": revision,
        "description": recipe.get("description", name),
        "license": recipe.get("license", "unknown"),
        "homepage": recipe.get("homepage"),
        "recipe": f"recipes/{name}/recipe.toml",
        "arch": arch,
        "deps": deps,
        "conflicts": conflicts,
        "provides": recipe.get("provides", []),
        "size": size,
        "download_size": download_size,
        "sha256": sha,
        "url": url,
    }
    meta = {k: v for k, v in meta.items() if v is not None}
    fragment_path.parent.mkdir(parents=True, exist_ok=True)
    fragment_path.write_text(json.dumps(meta, indent=2, ensure_ascii=False) + "\n")
    log(f"{name} {version}-{revision} {arch}: {size} bytes installed, {download_size} bytes archive, sha256 {sha[:12]}…")
    return meta


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arch", action="append", choices=sorted(ARCHES), help="target arch (repeatable, default x86_64)")
    parser.add_argument("--packages", help="comma-separated recipe names")
    parser.add_argument("--all", action="store_true", help="build every recipe (dependencies first)")
    parser.add_argument("--skip-existing", action="store_true")
    parser.add_argument("--jobs", type=int, default=int(os.environ.get("CARGO_BUILD_JOBS", "8")))
    args = parser.parse_args()
    arches = args.arch or ["x86_64"]
    if args.all:
        names = sorted(p.parent.name for p in (ROOT / "recipes").glob("*/recipe.toml"))
        # Preferred dependency order for the base set.
        order = ["ncurses", "bash", "coreutils", "busybox", "tar", "gzip", "less", "nano", "htop", "jq", "autark", "ripgrep", "fd-find", "bat", "eza", "zoxide", "starship"]
        names = [n for n in order if n in names] + [n for n in names if n not in order]
    elif args.packages:
        names = [n.strip() for n in args.packages.split(",") if n.strip()]
    else:
        parser.error("pass --packages or --all")
    ndk = locate_ndk()
    build_root = Path(os.environ.get("AUTARK_PKG_BUILD_DIR") or DEFAULT_BUILD)
    dist_dir = ROOT / "dist/packages"
    build_root.mkdir(parents=True, exist_ok=True)
    for arch in arches:
        sysroot = build_root / f"sysroot-{arch}"
        if arch != "any":
            if sysroot.exists():
                shutil.rmtree(sysroot)
            refresh_sysroot(build_root, dist_dir, arch)
        for name in names:
            meta = build_one(name, arch, ndk, build_root, dist_dir, args.jobs, args.skip_existing)
            archive = dist_dir / f"{meta['name']}-{meta['version']}-{meta.get('revision', 1)}-{arch}.tar.zst"
            if arch != "any" and archive.exists():
                extract_archive_to(archive, sysroot)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
