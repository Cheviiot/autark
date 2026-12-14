#!/usr/bin/env python3
"""Aggregate index/fragments/*.json into index/stable.json and sign it.

Usage:
    python3 tools/update_index.py --key-file ~/path/autark-index.key --key-id autark-2026

Without --key-file, only index/payload.json is written (useful for inspection).
The signing key file is an Ed25519 seed in base64 or 64 hex characters and is
never committed to the repository (CI receives it from GitHub secrets).
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--key-file", default="")
    ap.add_argument("--key-id", default="autark-2026")
    ap.add_argument("--channel", default="stable")
    ap.add_argument("--repository", default="autark")
    ap.add_argument("--fragments", default=str(ROOT / "index/fragments"))
    ap.add_argument("--out", default=str(ROOT / "index/stable.json"))
    ap.add_argument("--payload-out", default=str(ROOT / "index/payload.json"))
    ap.add_argument(
        "--package-base",
        default="",
        help="release base URL for package archives (e.g. GitHub Releases download URL)",
    )
    args = ap.parse_args()

    frag_dir = Path(args.fragments)
    packages = []
    seen = set()
    if frag_dir.is_dir():
        for path in sorted(frag_dir.glob("*.json")):
            meta = json.loads(path.read_text())
            key = (meta["name"], meta.get("version"), meta.get("revision", 1), meta["arch"])
            if key in seen:
                continue
            seen.add(key)
            if args.package_base:
                filename = os.path.basename(meta.get("url", "").split("?")[0])
                if not filename:
                    filename = f"{meta['name']}-{meta.get('version')}-{meta.get('revision', 1)}-{meta['arch']}.tar.zst"
                meta["url"] = f"{args.package_base.rstrip('/')}/{filename}"
            packages.append(meta)
    packages.sort(key=lambda m: (m["name"], m["arch"], m.get("version", ""), m.get("revision", 1)))
    architectures = sorted({m["arch"] for m in packages if m["arch"] != "any"})
    payload = {
        "repository": args.repository,
        "channel": args.channel,
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "architectures": architectures,
        "packages": packages,
    }
    payload_path = Path(args.payload_out)
    payload_path.parent.mkdir(parents=True, exist_ok=True)
    payload_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n")
    print(f"wrote {payload_path} with {len(packages)} packages ({', '.join(architectures)})")
    if not args.key_file:
        print("no --key-file given; skipped signing")
        return 0
    # Use the repository's own signer binary (built for the host).
    signer = ROOT / "target/release/autark-pkg"
    if not signer.exists():
        print("building autark-pkg signer…", file=sys.stderr)
        subprocess.run(["cargo", "build", "--release", "-p", "autark-pkg", "--bin", "autark-pkg"], cwd=ROOT, check=True)
    subprocess.run([
        str(signer), "sign-index",
        "--input", str(payload_path),
        "--output", args.out,
        "--key-id", args.key_id,
        "--key-file", args.key_file,
    ], check=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
