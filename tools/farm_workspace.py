#!/usr/bin/env python3
"""Build many farmed crates.io recipes in one Cargo workspace per chunk.

`cargo install a b c` processes packages one after another; a Cargo workspace
compiles all members in parallel, shares a single dependency graph and reuses
the persistent per-architecture target directory. Failed workspaces are split
in half so one broken crate does not block the others.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tarfile
import time
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = Path.home() / ".cache/agent-work/build/autark/sources"
FARM_ROOT = Path.home() / ".cache/agent-work/build/autark/farm-batch"
sys.path.insert(0, str(ROOT / "tools"))
import farm_batch as fb  # noqa: E402
import package_build as pb  # noqa: E402


def extract_crate(crate: Path, dest: Path) -> None:
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    with tarfile.open(crate, "r:gz") as tf:
        for m in tf.getmembers():
            parts = Path(m.name).parts
            if len(parts) < 2:
                continue
            rel = Path(*parts[1:])
            if not rel.parts or ".." in rel.parts or rel.is_absolute():
                continue
            target = dest / rel
            if m.isdir():
                target.mkdir(parents=True, exist_ok=True)
            elif m.isfile():
                target.parent.mkdir(parents=True, exist_ok=True)
                f = tf.extractfile(m)
                assert f is not None
                target.write_bytes(f.read())
                os.chmod(target, 0o755 if m.mode & 0o111 else 0o644)
            elif m.issym():
                target.parent.mkdir(parents=True, exist_ok=True)
                if target.exists() or target.is_symlink():
                    target.unlink()
                os.symlink(m.linkname, target)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--names-file", required=True)
    ap.add_argument("--arches", default="aarch64,x86_64")
    ap.add_argument("--chunk", type=int, default=24)
    ap.add_argument("--jobs", type=int, default=5)
    ap.add_argument("--timeout", type=int, default=240)
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    FARM_ROOT.mkdir(parents=True, exist_ok=True)
    logs = FARM_ROOT / "logs"
    logs.mkdir(parents=True, exist_ok=True)
    ndk = pb.locate_ndk()
    names_all = [l.strip() for l in Path(args.names_file).read_text().splitlines() if l.strip()]
    recipes: dict[str, dict] = {}
    for name in names_all:
        p = ROOT / "recipes" / name / "recipe.toml"
        if p.is_file():
            with open(p, "rb") as f:
                recipes[name] = tomllib.load(f)
    # Prefer small crates first so easy packages accumulate quickly.
    def crate_size(name: str) -> int:
        ver = recipes[name]["version"]
        p = SOURCES / f"{name}-{ver}.crate"
        return p.stat().st_size if p.exists() else 10_000_000
    recipes = dict(sorted(recipes.items(), key=lambda kv: crate_size(kv[0])))
    out = open(args.out, "a", buffering=1)
    run_id = str(int(time.time()))

    def emit(name: str, arch: str, ok: bool, err: str = "") -> None:
        out.write(json.dumps({"name": name, "arch": arch, "ok": ok, "error": err}) + "\n")
        print(f"[{arch}] {name}: {'ok' if ok else 'FAIL ' + err[:140]}", flush=True)

    for arch in args.arches.split(","):
        triple = pb.ARCHES[arch]["triple"]
        base = FARM_ROOT / f"work-{arch}"
        (base / "pkg").mkdir(parents=True, exist_ok=True)
        env = pb.recipe_base_env(arch, ndk, base / "stage", base / "src", base / "pkg", args.jobs)
        (FARM_ROOT / f"sysroot-{arch}" / "lib").mkdir(parents=True, exist_ok=True)
        (FARM_ROOT / f"sysroot-{arch}" / "include").mkdir(parents=True, exist_ok=True)
        target_dir = FARM_ROOT / f"cargo-target-{arch}"
        env["CARGO_TARGET_DIR"] = str(target_dir)
        env["CARGO_BUILD_JOBS"] = str(args.jobs)
        env["CARGO_PROFILE_RELEASE_STRIP"] = "symbols"
        env["CARGO_NET_RETRY"] = "10"
        env["CARGO_HTTP_TIMEOUT"] = "60"
        env["AUTARK_PACKAGE_BASE_URL"] = os.environ.get(
            "AUTARK_PACKAGE_BASE_URL", "https://github.com/Cheviiot/autark/releases/download/packages-v1"
        )
        pending = [n for n in recipes if not fb.has_fragment(n, arch, recipes[n])]
        release_dir = target_dir / triple / "release"
        print(f"[{arch}] {len(pending)} recipes need building (workspace mode)", flush=True)

        def bins_for(name: str) -> list[str]:
            p = ROOT / "recipes" / name / "bins.json"
            return json.loads(p.read_text()) if p.exists() else [name]

        def have_all_bins(name: str) -> bool:
            return all((release_dir / b).is_file() and (release_dir / b).stat().st_size > 0 for b in bins_for(name))

        def build_ws(chunk: list[str]) -> None:
            if not chunk:
                return
            # Everything already built (for example by a cancelled run)?
            for n in list(chunk):
                if have_all_bins(n):
                    good, reason = fb.package_crate(n, arch, recipes[n], release_dir)
                    emit(n, arch, good, reason)
                    chunk.remove(n)
            if not chunk:
                return
            ws = FARM_ROOT / f"ws-{arch}-{run_id}-{int(time.time() * 1000)}-{len(chunk)}"
            crates_dir = ws / "crates"
            crates_dir.mkdir(parents=True, exist_ok=True)
            member_paths = []
            try:
                for n in chunk:
                    ver = recipes[n]["version"]
                    crate = SOURCES / f"{n}-{ver}.crate"
                    extract_crate(crate, crates_dir / n)
                    member_paths.append(f"crates/{n}")
                (ws / "Cargo.toml").write_text(
                    "[workspace]\nresolver = \"2\"\nmembers = [\n"
                    + "".join(f"  {json.dumps(p)},\n" for p in member_paths)
                    + "]\n"
                )
                cmd = [
                    "cargo", "build", "--release", "--target", triple,
                    "--workspace", "--bins", "--keep-going", "--jobs", str(args.jobs),
                ]
                print(f"[{arch}] workspace build {len(chunk)} crates…", flush=True)
                ok = False
                err = ""
                for attempt in range(4):
                    logfile = logs / f"ws-{arch}-{run_id}-{int(time.time() * 1000)}-{len(chunk)}.log"
                    ok, err = fb.run_cargo(cmd, env, ws, args.timeout, logfile)
                    network_error = any(
                        marker in err for marker in (
                            "unable to update registry", "download of config.json failed",
                            "SSL connect error", "SSL connection", "spurious network error",
                            "failed to download", "failed to get `", "network failure",
                        )
                    )
                    if ok or not network_error:
                        break
                    print(f"[{arch}] network error, retrying workspace ({attempt + 1}/4)…", flush=True)
                    time.sleep(4 * (attempt + 1))
                good_names: list[str] = []
                bad_names: list[str] = []
                for n in chunk:
                    if have_all_bins(n):
                        good_names.append(n)
                    else:
                        bad_names.append(n)
                for n in good_names:
                    good, reason = fb.package_crate(n, arch, recipes[n], release_dir)
                    emit(n, arch, good, reason)
                    if not good:
                        bad_names.append(n)
                if not bad_names:
                    return
                if ok:
                    for n in bad_names:
                        emit(n, arch, False, "cargo succeeded but expected binaries were not produced")
                    return
                # With --keep-going independent crates still build; a failure
                # that leaves no binaries at all is usually a workspace/manifest
                # resolution problem, so split those chunks in half.
                workspace_error = any(
                    marker in err for marker in (
                        "failed to load manifest", "failed to select a version",
                        "multiple packages link to the same native library",
                        "cyclic package dependency", "wrong workspace",
                        "failed to get `", "error inheriting",
                    )
                )
                if len(chunk) > 1 and (workspace_error or (not good_names and len(chunk) <= 4)):
                    mid = len(chunk) // 2
                    build_ws(chunk[:mid])
                    build_ws(chunk[mid:])
                    return
                for n in bad_names:
                    emit(n, arch, False, err or "compile failed")
            except Exception as exc:  # noqa: BLE001
                for n in chunk:
                    emit(n, arch, False, repr(exc)[:300])
            finally:
                shutil.rmtree(ws, ignore_errors=True)

        chunks = [pending[i:i + args.chunk] for i in range(0, len(pending), args.chunk)]
        for ch in chunks:
            build_ws(ch)
    out.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
