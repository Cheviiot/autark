#!/usr/bin/env python3
"""Batch-build farmed crates.io recipes using one shared Cargo target directory.

Cargo compiles several `crate@version` specs in a single command, sharing
dependencies. Failed or timed-out chunks are bisected so one bad crate does not
block the rest. Each architecture has its own target directory and build root.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = Path.home() / ".cache/agent-work/build/autark/sources"
FARM_ROOT = Path.home() / ".cache/agent-work/build/autark/farm-batch"
spec = importlib.util.spec_from_file_location("package_build", ROOT / "tools/package_build.py")
pb = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(pb)


def crate_licenses(name: str, ver: str) -> dict[str, bytes]:
    crate = SOURCES / f"{name}-{ver}.crate"
    out: dict[str, bytes] = {}
    if not crate.is_file():
        return out
    try:
        with tarfile.open(crate, "r:gz") as tf:
            root = f"{name}-{ver}/"
            for m in tf.getmembers():
                rel = m.name[len(root):] if m.name.startswith(root) else ""
                if (
                    rel
                    and "/" not in rel
                    and m.isfile()
                    and rel.upper().startswith(("LICENSE", "LICENCE", "COPYING", "UNLICENSE"))
                ):
                    out[rel] = tf.extractfile(m).read()
    except Exception:  # noqa: BLE001
        pass
    return out


def package_crate(name: str, arch: str, recipe: dict, bin_dir: Path) -> tuple[bool, str]:
    version = str(recipe["version"])
    revision = int(recipe.get("revision", 1))
    bins_path = ROOT / "recipes" / name / "bins.json"
    bins = json.loads(bins_path.read_text()) if bins_path.exists() else [name]
    stage = Path(tempfile.mkdtemp(prefix=f"stage-{name}-{arch}-", dir=str(FARM_ROOT)))
    try:
        bdir = stage / "bin"
        bdir.mkdir(parents=True)
        for b in bins:
            src = bin_dir / b
            if not src.is_file():
                return False, f"binary {b} was not installed"
            dst = bdir / b
            shutil.copy2(src, dst)
            os.chmod(dst, 0o755)
        doc = stage / "share/doc" / name
        doc.mkdir(parents=True, exist_ok=True)
        lic = crate_licenses(name, version)
        if lic:
            for fn, data in lic.items():
                (doc / fn).write_bytes(data)
        else:
            (doc / "LICENSE").write_text(
                f"{name} {version}\nLicense: {recipe.get('license', 'unknown')}\nUpstream: {recipe.get('homepage', '')}\n"
            )
        archive_path = ROOT / "dist/packages" / f"{name}-{version}-{revision}-{arch}.tar.zst"
        sha, size, download_size = pb.create_archive(stage, archive_path)
        base = os.environ.get("AUTARK_PACKAGE_BASE_URL", "https://github.com/Cheviiot/autark/releases/download/packages-v1").rstrip("/")
        meta = {
            "name": name,
            "version": version,
            "revision": revision,
            "description": recipe.get("description", name),
            "license": recipe.get("license", "unknown"),
            "homepage": recipe.get("homepage"),
            "recipe": f"recipes/{name}/recipe.toml",
            "arch": arch,
            "deps": recipe.get("deps", []),
            "conflicts": recipe.get("conflicts", []),
            "provides": recipe.get("provides", []),
            "size": size,
            "download_size": download_size,
            "sha256": sha,
            "url": f"{base}/{archive_path.name}",
        }
        meta = {k: v for k, v in meta.items() if v is not None}
        frag = ROOT / "index/fragments" / f"{name}-{arch}.json"
        frag.parent.mkdir(parents=True, exist_ok=True)
        frag.write_text(json.dumps(meta, indent=2, ensure_ascii=False) + "\n")
        return True, ""
    except Exception as err:  # noqa: BLE001
        return False, repr(err)[:300]
    finally:
        shutil.rmtree(stage, ignore_errors=True)


def has_fragment(name: str, arch: str, recipe: dict) -> bool:
    frag = ROOT / "index/fragments" / f"{name}-{arch}.json"
    if not frag.is_file():
        return False
    try:
        meta = json.loads(frag.read_text())
    except Exception:  # noqa: BLE001
        return False
    return (
        meta.get("version") == str(recipe["version"])
        and int(meta.get("revision", 1)) == int(recipe.get("revision", 1))
        and meta.get("arch") == arch
    )


def tail_lines(path: Path, count: int = 6) -> str:
    try:
        lines = [l for l in path.read_text(errors="replace").splitlines() if l.strip()]
        return " | ".join(lines[-count:])[-500:]
    except Exception:  # noqa: BLE001
        return ""


def run_cargo(cmd: list[str], env: dict, cwd: Path, timeout: int, logfile: Path) -> tuple[bool, str]:
    with open(logfile, "wb") as log:
        proc = subprocess.Popen(
            cmd, env=env, cwd=str(cwd), start_new_session=True,
            stdout=subprocess.DEVNULL, stderr=log,
        )
        try:
            rc = proc.wait(timeout=timeout)
            ok = rc == 0
            err = "" if ok else f"rc={rc}: {tail_lines(logfile)}"
        except subprocess.TimeoutExpired:
            try:
                os.killpg(proc.pid, 9)
            except OSError:
                pass
            proc.wait()
            ok = False
            err = f"timeout after {timeout}s"
    return ok, err


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--names-file", required=True)
    ap.add_argument("--arches", default="aarch64,x86_64")
    ap.add_argument("--chunk", type=int, default=6)
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--timeout", type=int, default=180)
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
    out = open(args.out, "a", buffering=1)
    run_id = str(int(time.time()))

    def emit(name: str, arch: str, ok: bool, err: str = "", bins: list[str] | None = None):
        out.write(json.dumps({"name": name, "arch": arch, "ok": ok, "error": err, "bins": bins or []}) + "\n")
        print(f"[{arch}] {name}: {'ok' if ok else 'FAIL ' + err[:120]}", flush=True)

    for arch in args.arches.split(","):
        triple = pb.ARCHES[arch]["triple"]
        base = FARM_ROOT / f"work-{arch}"
        (base / "pkg").mkdir(parents=True, exist_ok=True)
        env = pb.recipe_base_env(arch, ndk, base / "stage", base / "src", base / "pkg", args.jobs)
        (FARM_ROOT / f"sysroot-{arch}" / "lib").mkdir(parents=True, exist_ok=True)
        (FARM_ROOT / f"sysroot-{arch}" / "include").mkdir(parents=True, exist_ok=True)
        env["CARGO_TARGET_DIR"] = str(FARM_ROOT / f"cargo-target-{arch}")
        env["CARGO_BUILD_JOBS"] = str(args.jobs)
        env["CARGO_PROFILE_RELEASE_STRIP"] = "symbols"
        env["AUTARK_PACKAGE_BASE_URL"] = os.environ.get(
            "AUTARK_PACKAGE_BASE_URL", "https://github.com/Cheviiot/autark/releases/download/packages-v1"
        )
        pending = [n for n in recipes if not has_fragment(n, arch, recipes[n])]
        print(f"[{arch}] {len(pending)} recipes need building", flush=True)

        def build_single(name: str) -> None:
            ver = recipes[name]["version"]
            root = base / f"root-single-{name}-{run_id}"
            shutil.rmtree(root, ignore_errors=True)
            cmd = ["cargo", "install", "--root", str(root), "--target", triple, "--force", f"{name}@{ver}"]
            ok, err = run_cargo(cmd, env, base / "pkg", args.timeout, logs / f"{arch}-single-{name}-{run_id}.log")
            if not ok:
                shutil.rmtree(root, ignore_errors=True)
                emit(name, arch, False, err)
                return
            good, reason = package_crate(name, arch, recipes[name], root / "bin")
            shutil.rmtree(root, ignore_errors=True)
            emit(name, arch, good, reason)

        def build_chunk(chunk: list[str]) -> None:
            if not chunk:
                return
            if len(chunk) == 1:
                build_single(chunk[0])
                return
            root = base / f"root-{run_id}-{int(time.time() * 1000)}-{len(chunk)}"
            specs = [f"{n}@{recipes[n]['version']}" for n in chunk]
            cmd = ["cargo", "install", "--root", str(root), "--target", triple, "--force", *specs]
            print(f"[{arch}] cargo install {len(chunk)} crates: {', '.join(chunk)}", flush=True)
            logfile = logs / f"{arch}-chunk-{run_id}-{int(time.time() * 1000)}.log"
            ok, err = run_cargo(cmd, env, base / "pkg", args.timeout, logfile)
            bin_dir = root / "bin"
            # `cargo install` with several specs keeps binaries of crates that
            # compiled successfully even when another crate in the chunk failed.
            good_crates: list[str] = []
            bad_crates: list[str] = []
            for n in chunk:
                if ok:
                    good_crates.append(n)
                    continue
                bins_path = ROOT / "recipes" / n / "bins.json"
                bins = json.loads(bins_path.read_text()) if bins_path.exists() else [n]
                if all((bin_dir / b).is_file() for b in bins):
                    good_crates.append(n)
                else:
                    bad_crates.append(n)
            for n in good_crates:
                good, reason = package_crate(n, arch, recipes[n], bin_dir)
                emit(n, arch, good, reason)
                if not good:
                    bad_crates.append(n)
            shutil.rmtree(root, ignore_errors=True)
            if not bad_crates:
                return
            if len(bad_crates) == 1:
                if len(chunk) == 1:
                    emit(bad_crates[0], arch, False, err)
                    return
                build_single(bad_crates[0])
                return
            mid = len(bad_crates) // 2
            build_chunk(bad_crates[:mid])
            build_chunk(bad_crates[mid:])

        chunks = [pending[i:i + args.chunk] for i in range(0, len(pending), args.chunk)]
        for ch in chunks:
            build_chunk(ch)
    out.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
