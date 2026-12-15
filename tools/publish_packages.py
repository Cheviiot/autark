#!/usr/bin/env python3
"""Upload all package archives referenced by index/stable.json to GitHub Releases.

Compares local SHA-256 with GitHub release asset digests and uploads only
missing or differing archives, in batches, with retries. Uses the `gh` CLI
(authenticated with the repository write access).

Usage:
  python3 tools/publish_packages.py [--release packages-v1] [--batch 20]
"""
from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def gh_json(args: list[str]) -> object:
    last = None
    for attempt in range(5):
        try:
            out = subprocess.run(["gh", *args], capture_output=True, text=True, timeout=60)
            if out.returncode == 0:
                return json.loads(out.stdout)
            last = out.stderr.strip()
        except Exception as err:  # noqa: BLE001
            last = str(err)
        time.sleep(3 * (attempt + 1))
    raise SystemExit(f"gh {' '.join(args)} failed: {last}")


def release_assets(release: str) -> dict[str, dict]:
    repo = "Cheviiot/autark"
    data = gh_json(["api", "--paginate", f"repos/{repo}/releases/tags/{release}"])
    assets = data.get("assets", []) if isinstance(data, dict) else []
    return {a["name"]: a for a in assets}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--release", default="packages-v1")
    ap.add_argument("--batch", type=int, default=20)
    ap.add_argument("--index", default=str(ROOT / "index/stable.json"))
    args = ap.parse_args()
    idx = json.loads(Path(args.index).read_text())["payload"]
    files: dict[str, Path] = {}
    for pkg in idx["packages"]:
        url = pkg["url"]
        name = url.rsplit("/", 1)[-1]
        path = ROOT / "dist/packages" / name
        if not path.is_file():
            raise SystemExit(f"missing local archive {path} for {pkg['name']}")
        files[name] = path
    # always publish the signed index next to the package archives
    files["stable.json"] = Path(args.index)
    total = 0
    while True:
        total += 1
        assets = release_assets(args.release)
        missing: list[Path] = []
        for name, path in sorted(files.items()):
            local_sha = sha256_file(path)
            asset = assets.get(name)
            digest = (asset or {}).get("digest") or ""
            remote_sha = digest.split("sha256:", 1)[1] if digest.startswith("sha256:") else ""
            if asset is None or (remote_sha and remote_sha != local_sha):
                missing.append(path)
        print(f"pass {total}: {len(files) - len(missing)}/{len(files)} assets up to date, {len(missing)} to upload", flush=True)
        if not missing:
            return 0
        done_any = False
        i = 0
        while i < len(missing):
            chunk = [str(p) for p in missing[i : i + args.batch]]
            ok = False
            for attempt in range(4):
                try:
                    res = subprocess.run(
                        ["gh", "release", "upload", args.release, *chunk, "--clobber", "-R", "Cheviiot/autark"],
                        capture_output=True, text=True, timeout=600,
                    )
                except subprocess.TimeoutExpired:
                    res = None
                if res is not None and res.returncode == 0:
                    ok = True
                    done_any = True
                    print(f"uploaded {i}..{i + len(chunk) - 1}", flush=True)
                    break
                time.sleep(4)
            if not ok:
                print(f"batch {i}..{i + len(chunk) - 1} failed after retries", flush=True)
            i += len(chunk)
        if not done_any:
            print("no uploads succeeded; aborting", file=sys.stderr)
            return 1


if __name__ == "__main__":
    raise SystemExit(main())
