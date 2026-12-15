#!/usr/bin/env python3
"""Probe crates.io for binary CLI crates, generate Autark recipes and build them.

The farm scans crates.io categories for popular crates that expose binary
targets, skips names whose binaries would conflict with packages that are
already in the repository, writes deterministic cargo recipes and can drive the
batch builder (`tools/farm_batch.py`) to cross-compile the packages.

Typical use:
  python3 tools/crate_farm.py --prepare-only --pool 150 --min-downloads 100
  python3 tools/crate_farm.py --build-only --jobs 8 --timeout 180
"""
from __future__ import annotations

import argparse
import concurrent.futures
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import time
import tomllib
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = Path.home() / ".cache/agent-work/build/autark/sources"
CACHE = Path.home() / ".cache/agent-work/scratch/autark"
STATE_PATH = CACHE / "farm-state.json"
PAGES_DIR = CACHE / "farm-pages"
UA = {"User-Agent": "autark-pkg/0.3 (https://github.com/Cheviiot/autark)"}
VALID_NAME = re.compile(r"^[a-z0-9][a-z0-9_\-+]*$")

CATEGORIES = [
    "command-line-utilities",
    "development-tools::cargo-plugins",
    "development-tools::build-utils",
    "development-tools::testing",
    "development-tools::profiling",
    "development-tools::debugging",
    "development-tools",
    "text-processing",
    "network-programming",
    "web-programming::http-client",
    "encoding",
    "filesystem",
    "compression",
    "parsing",
    "value-formatting",
    "config",
    "cryptography",
    "science",
    "mathematics",
    "algorithms",
    "os::unix-apis",
    "wasm",
    "multimedia",
    "database",
    "email",
    "template-engine",
    "hardware-support",
    "embedded",
    "data-structures",
    "internationalization",
]

# Crates that either need huge compile times, a GUI toolkit, or system
# libraries that are not practical to cross-compile in the farm.
HEAVY_DEPS = {
    "openssl", "openssl-sys", "native-tls", "git2", "libgit2-sys", "wgpu", "egui",
    "eframe", "gtk", "gtk4", "webkit2gtk", "tauri", "ort", "candle-core", "burn",
    "duckdb", "arrow", "parquet", "sled", "rocksdb", "ffmpeg-next", "resvg", "typst",
    "tree-sitter", "image", "polars", "sqlx", "rusqlite", "libsqlite3-sys", "zmij",
    "pcap", "alsa-sys", "x11", "x11rb", "wayland-client", "winit", "sdl2",
    "cmake", "pyo3", "napi", "napi-build", "napi-derive", "bindgen", "ccache", "protoc-bin-vendored",
}


def fetch(url: str, timeout: int = 30) -> bytes:
    last = None
    for attempt in range(4):
        try:
            req = urllib.request.Request(url, headers=UA)
            with urllib.request.urlopen(req, timeout=timeout) as r:
                return r.read()
        except Exception as e:  # noqa: BLE001
            last = e
            time.sleep(2 * (attempt + 1))
    raise RuntimeError(f"cannot fetch {url}: {last}")


def crates_page(category: str, page: int) -> list[dict]:
    PAGES_DIR.mkdir(parents=True, exist_ok=True)
    safe = category.replace("::", "__")
    cache = PAGES_DIR / f"{safe}-page-{page}.json"
    # Reuse the early farm cache from the command-line-utilities scan.
    old = PAGES_DIR / f"page-{page}.json"
    if category == "command-line-utilities" and not cache.exists() and old.exists():
        cache = old
    if cache.exists():
        try:
            return json.loads(cache.read_text()).get("crates", [])
        except Exception:  # noqa: BLE001
            pass
    url = (
        f"https://crates.io/api/v1/crates?category={category}"
        f"&sort=downloads&per_page=100&page={page}"
    )
    data = json.loads(fetch(url).decode())
    cache.write_text(json.dumps(data))
    return data.get("crates", [])


def claimed_bins() -> set[str]:
    bins: set[str] = set()
    for archive in sorted((ROOT / "dist/packages").glob("*.tar.zst")):
        try:
            listing = subprocess.run(
                ["tar", "--zstd", "-tf", str(archive)], capture_output=True, text=True, check=True
            ).stdout
        except Exception:  # noqa: BLE001
            continue
        for line in listing.splitlines():
            p = line.rstrip("/")
            if p.startswith("bin/") and "/" not in p[4:]:
                bins.add(p[4:])
    return bins


def inspect_crate(
    name: str, ver: str, crate_size: int, max_deps: int
) -> tuple[str, Path | None, str, list[str], str]:
    """Return (status, path, sha256, bins, license). Status is 'ok' or a reject reason."""
    if crate_size > 0 and crate_size > 900_000:
        return "large", None, "", [], ""
    dest = SOURCES / f"{name}-{ver}.crate"
    SOURCES.mkdir(parents=True, exist_ok=True)
    if not dest.exists():
        url = f"https://static.crates.io/crates/{name}/{name}-{ver}.crate"
        tmp = dest.with_suffix(f".crate.{os.getpid()}.part")
        tmp.write_bytes(fetch(url, 30))
        tmp.replace(dest)
    data = dest.read_bytes()
    sha = hashlib.sha256(data).hexdigest()
    try:
        with tarfile.open(dest, "r:gz") as tf:
            members = tf.getmembers()
            names = {m.name for m in members}
            root = f"{name}-{ver}"
            cargo_name = f"{root}/Cargo.toml"
            if cargo_name not in names:
                return "no-cargo", None, "", [], ""
            member = next(m for m in members if m.name == cargo_name)
            cargo_text = tf.extractfile(member).read().decode("utf-8", "replace")
            doc = tomllib.loads(cargo_text)
    except Exception:  # noqa: BLE001
        return "bad-crate", None, "", [], ""
    pkg = doc.get("package", {})
    if not isinstance(pkg, dict):
        return "no-package", None, "", [], ""
    deps: dict = {}
    for section in ("dependencies", "build-dependencies"):
        tbl = doc.get(section, {})
        if isinstance(tbl, dict):
            deps.update(tbl)
    # Target-specific dependencies count too for the rough complexity check.
    target_tbl = doc.get("target", {})
    if isinstance(target_tbl, dict):
        for ttbl in target_tbl.values():
            if isinstance(ttbl, dict):
                for section in ("dependencies", "build-dependencies"):
                    sub = ttbl.get(section, {})
                    if isinstance(sub, dict):
                        for k, v in sub.items():
                            deps.setdefault(k, v)
    if len(deps) > max_deps:
        return "many-deps", None, "", [], ""
    if any(dep.split(":")[0] in HEAVY_DEPS for dep in deps):
        return "heavy-dep", None, "", [], ""
    if any(isinstance(v, dict) and "git" in v for v in deps.values()):
        return "git-dep", None, "", [], ""
    default_features: set[str] = set()
    features_tbl = doc.get("features", {})
    if isinstance(features_tbl, dict):
        df = features_tbl.get("default", [])
        if isinstance(df, list):
            default_features = {str(x) for x in df}
        if "default" in features_tbl:
            # The implicit `default` feature itself is enabled by default and
            # crates occasionally list it in `required-features`.
            default_features.add("default")
    bins: set[str] = set()
    explicit_paths: set[str] = set()
    for b in doc.get("bin", []) or []:
        if not isinstance(b, dict):
            continue
        path = b.get("path")
        if isinstance(path, str):
            explicit_paths.add(path.lstrip("./"))
        if isinstance(b.get("name"), str):
            req = b.get("required-features") or []
            if isinstance(req, list) and req and not set(req).issubset(default_features):
                continue
            bins.add(b["name"])
    autobins = pkg.get("autobins", True) is not False
    if autobins:
        rel_names = {n[len(root) + 1:] for n in names if n.startswith(root + "/")}
        if "src/main.rs" in rel_names and "src/main.rs" not in explicit_paths:
            bins.add(pkg.get("name", name))
        for rel in rel_names:
            if not rel.startswith("src/bin/"):
                continue
            sub = rel[len("src/bin/"):]
            if sub.endswith(".rs") and "/" not in sub:
                bname = sub[:-3]
            elif sub.count("/") == 1 and sub.endswith("/main.rs"):
                bname = sub.split("/")[0]
            else:
                continue
            if rel in explicit_paths:
                continue
            bins.add(bname)
    bins = sorted(b for b in bins if b and not b.startswith(".") and "/" not in b and " " not in b)
    license_id = pkg.get("license")
    if not isinstance(license_id, str) or not license_id.strip():
        license_id = "LicenseRef-upstream" if pkg.get("license-file") else "unspecified"
    return "ok", dest, sha, bins, license_id.strip()


def prepare(args, state: dict) -> list[str]:
    existing = {p.parent.name for p in (ROOT / "recipes").glob("*/recipe.toml")}
    accepted = set(state.get("accepted", []))
    failed = set(state.get("failed", []))
    claimed = set(state.get("claimed_bins", [])) | claimed_bins()
    pending = list(state.get("pending", []))
    # Pending recipes that were deleted/rejected should not block the pool.
    pending = [n for n in pending if (ROOT / "recipes" / n / "recipe.toml").is_file()]
    need = args.pool - len(pending)
    if need <= 0:
        return pending
    progress: dict[str, int] = dict(state.get("category_pages", {}))
    if not progress:
        progress = {"command-line-utilities": int(state.get("next_page", 1))}
    seen = set(state.get("seen", []))
    candidates: list[dict] = []
    categories_arg = args.categories.split(",") if args.categories else CATEGORIES
    target_candidates = need * 4

    for category in categories_arg:
        page = int(progress.get(category, 1))
        pages_here = 0
        while len(candidates) < target_candidates and pages_here < args.max_pages_per_category:
            try:
                crates = crates_page(category, page)
            except Exception as e:  # noqa: BLE001
                print(f"category {category} page {page}: {e}", flush=True)
                break
            if not crates:
                progress[category] = page + 1
                break
            page += 1
            pages_here += 1
            progress[category] = page
            for c in crates:
                name = c.get("name", "")
                ver = c.get("max_stable_version") or ""
                if not name or not ver or name in existing or name in accepted or name in failed or name in seen:
                    continue
                if not VALID_NAME.match(name):
                    continue
                if (c.get("downloads") or 0) < args.min_downloads:
                    continue
                if (c.get("crate_size") or 0) > args.max_crate_bytes:
                    continue
                seen.add(name)
                candidates.append(c)
            if len(candidates) >= target_candidates:
                break
            # Stop scanning a category once downloads fall below the threshold.
            if crates and (crates[-1].get("downloads") or 0) < args.min_downloads:
                break
    state["category_pages"] = progress
    state["seen"] = sorted(seen)
    print(f"probing {len(candidates)} crates from crates.io…", flush=True)

    results: list[dict] = []
    stats: dict[str, int] = {}

    def work(c: dict):
        try:
            return c, inspect_crate(
                c["name"], c["max_stable_version"], int(c.get("crate_size") or 0), args.max_deps
            )
        except Exception:  # noqa: BLE001
            return c, ("error", None, "", [], "")

    with concurrent.futures.ThreadPoolExecutor(max_workers=16) as ex:
        for c, info in ex.map(work, candidates):
            status, dest, sha, bins, license_id = info
            if status != "ok":
                stats[status] = stats.get(status, 0) + 1
                state["failed"].add(c["name"])
                continue
            if not bins:
                stats["no-bin"] = stats.get("no-bin", 0) + 1
                state["failed"].add(c["name"])
                continue
            if any(b in claimed for b in bins):
                stats["bin-conflict"] = stats.get("bin-conflict", 0) + 1
                state["failed"].add(c["name"])
                continue
            results.append({"crate": c, "sha": sha, "bins": bins, "license": license_id})
            for b in bins:
                claimed.add(b)
            if len(results) >= need:
                break
    created = []
    for item in results:
        c = item["crate"]
        name = c["name"]
        ver = c["max_stable_version"]
        desc = (c.get("description") or "").strip().replace("\n", " ").replace("\r", " ")
        if len(desc) > 150:
            desc = desc[:149] + "…"
        description = f"CLI-утилита: {desc}" if desc else f"Консольная утилита {name} (crates.io)"
        license_id = item.get("license") or "unspecified"
        homepage = c.get("homepage") or c.get("repository") or f"https://crates.io/crates/{name}"
        recipe_dir = ROOT / "recipes" / name
        recipe_dir.mkdir(parents=True, exist_ok=True)
        recipe = f'''name = {json.dumps(name)}
version = {json.dumps(ver)}
revision = 1
description = {json.dumps(description, ensure_ascii=False)}
license = {json.dumps(license_id)}
homepage = {json.dumps(homepage)}
arch = ["aarch64", "x86_64"]

[[sources]]
url = {json.dumps(f"https://static.crates.io/crates/{name}/{name}-{ver}.crate")}
sha256 = {json.dumps(item["sha"])}

[build]
type = "cargo"
locked = false
'''
        (recipe_dir / "recipe.toml").write_text(recipe)
        (recipe_dir / "bins.json").write_text(json.dumps(item["bins"]))
        pending.append(name)
        created.append(name)
    state["claimed_bins"] = sorted(claimed)
    state["pending"] = pending
    state["accepted"] = sorted(accepted | set(created))
    details = ", ".join(f"{k}={v}" for k, v in sorted(stats.items()))
    print(f"created {len(created)} recipes (pending {len(pending)}); rejects: {details}", flush=True)
    return pending


def current_counts() -> tuple[int, int]:
    by_arch = {"aarch64": set(), "x86_64": set(), "any": set()}
    for f in (ROOT / "index/fragments").glob("*.json"):
        try:
            meta = json.loads(f.read_text())
        except Exception:  # noqa: BLE001
            continue
        if meta["arch"] in by_arch:
            by_arch[meta["arch"]].add(meta["name"])
    return len(by_arch["aarch64"] | by_arch["any"]), len(by_arch["x86_64"] | by_arch["any"])


def missing_names(arches: tuple[str, ...] = ("aarch64", "x86_64")) -> list[str]:
    names = []
    for d in sorted((ROOT / "recipes").iterdir()):
        if not (d / "bins.json").is_file():
            continue
        name = d.name
        need = False
        for arch in arches:
            if not (ROOT / "index/fragments" / f"{name}-{arch}.json").is_file():
                need = True
        if need:
            names.append(name)
    return names


def sync_state(state: dict) -> None:
    """Remove farm recipes that produced no fragments and record failures."""
    accepted = set(state.get("accepted", []))
    failed = set(state.get("failed", []))
    pending = set(state.get("pending", []))
    for d in sorted((ROOT / "recipes").iterdir()):
        if not (d / "bins.json").is_file():
            continue
        name = d.name
        has = any((ROOT / "index/fragments" / f"{name}-{a}.json").is_file() for a in ("aarch64", "x86_64"))
        if not has:
            shutil.rmtree(d, ignore_errors=True)
            for f in (ROOT / "dist/packages").glob(f"{name}-*.tar.zst"):
                f.unlink(missing_ok=True)
            for f in (ROOT / "index/fragments").glob(f"{name}-*.json"):
                f.unlink(missing_ok=True)
            accepted.discard(name)
            failed.add(name)
            pending.discard(name)
        else:
            pending.discard(name)
            if any(True for _ in (ROOT / "index/fragments").glob(f"{name}-*.json")):
                pass
    state["accepted"] = sorted(accepted)
    state["failed"] = sorted(failed)
    state["pending"] = sorted(pending)


def save_state(state: dict) -> None:
    CACHE.mkdir(parents=True, exist_ok=True)
    savable = dict(state)
    for k in ("failed", "accepted", "pending"):
        if isinstance(savable.get(k), set):
            savable[k] = sorted(savable[k])
        elif k in savable and isinstance(savable[k], list):
            savable[k] = sorted(set(savable[k]))
    STATE_PATH.write_text(json.dumps(savable, ensure_ascii=False, indent=1))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--target", type=int, default=500)
    ap.add_argument("--max-pages-per-category", type=int, default=12)
    ap.add_argument("--categories", default="", help="comma-separated crates.io categories")
    ap.add_argument("--min-downloads", type=int, default=300)
    ap.add_argument("--max-crate-bytes", type=int, default=800_000)
    ap.add_argument("--max-deps", type=int, default=12)
    ap.add_argument("--pool", type=int, default=120)
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--timeout", type=int, default=180)
    ap.add_argument("--chunk", type=int, default=8)
    ap.add_argument("--prepare-only", action="store_true", help="only probe crates.io and write recipes")
    ap.add_argument("--build-only", action="store_true", help="build recipes already in the repository")
    args = ap.parse_args()
    CACHE.mkdir(parents=True, exist_ok=True)
    if STATE_PATH.exists():
        state = json.loads(STATE_PATH.read_text())
    else:
        state = {
            "accepted": [], "failed": [], "pending": [], "built": {}, "partial": [],
            "claimed_bins": [], "seen": [], "category_pages": {},
        }
    state["failed"] = set(state.get("failed", []))
    state["pending"] = list(state.get("pending", []))

    if not args.build_only:
        while True:
            arm, x86 = current_counts()
            print(f"current packages: aarch64={arm} x86_64={x86} target={args.target}", flush=True)
            if arm >= args.target and x86 >= args.target:
                break
            pending = prepare(args, state)
            save_state(state)
            if args.prepare_only or not pending:
                print(f"prepared {len(pending)} pending recipes", flush=True)
                return 0
            # Full mode: delegate compilation to farm_batch on missing names.
            names = missing_names()
            if not names:
                break
            nf = CACHE / "farm-missing.txt"
            nf.write_text("\n".join(names) + "\n")
            out = CACHE / "farm-batch-out.jsonl"
            cmd = [
                "nice", "-n", "19", "ionice", "-c", "3", sys.executable,
                str(ROOT / "tools/farm_batch.py"), "--names-file", str(nf),
                "--arches", "aarch64,x86_64", "--chunk", str(args.chunk),
                "--jobs", str(args.jobs), "--timeout", str(args.timeout), "--out", str(out),
            ]
            print(f"building {len(names)} recipes with farm_batch…", flush=True)
            subprocess.run(cmd, check=False)
            sync_state(state)
            save_state(state)
            arm, x86 = current_counts()
            print(f"updated packages: aarch64={arm} x86_64={x86}", flush=True)
            if arm >= args.target and x86 >= args.target:
                break
            if len(names) > 0 and len(missing_names()) == 0:
                break
        save_state(state)
        print(f"final: aarch64={current_counts()[0]} x86_64={current_counts()[1]}", flush=True)
        return 0

    # Build-only mode: use farm_batch for all recipes lacking fragments.
    names = missing_names()
    if not names:
        print("all farm recipes already have both architecture fragments", flush=True)
        return 0
    nf = CACHE / "farm-missing.txt"
    nf.write_text("\n".join(names) + "\n")
    out = CACHE / "farm-batch-out.jsonl"
    cmd = [
        "nice", "-n", "19", "ionice", "-c", "3", sys.executable,
        str(ROOT / "tools/farm_batch.py"), "--names-file", str(nf),
        "--arches", "aarch64,x86_64", "--chunk", str(args.chunk),
        "--jobs", str(args.jobs), "--timeout", str(args.timeout), "--out", str(out),
    ]
    print(f"building {len(names)} recipes with farm_batch…", flush=True)
    subprocess.run(cmd, check=False)
    sync_state(state)
    save_state(state)
    arm, x86 = current_counts()
    print(f"updated packages: aarch64={arm} x86_64={x86}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
