#!/usr/bin/env python3
"""Fetch pinned third-party checkouts needed for local Android builds.

Currently only gpui-mobile's Java adapter sources are needed by the APK packager (Cargo
fetches the same revision automatically for the Rust library).  Everything is
kept under the ignored `external/` directory.
"""
from __future__ import annotations

import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GPUI_REPO = "https://github.com/itsbalamurali/gpui-mobile.git"
GPUI_REV = "391d8b5bf9803020cf6eba09c5d0758d21fd17f5"
DEST = ROOT / "external/gpui-mobile"


def git(args: list[str], cwd: Path | None = None) -> None:
    for attempt in range(4):
        proc = subprocess.run(["git", *args], cwd=cwd)
        if proc.returncode == 0:
            return
        time.sleep(2 * (attempt + 1))
    raise SystemExit(f"git {' '.join(args)} failed after retries")


def main() -> int:
    DEST.parent.mkdir(exist_ok=True)
    if (DEST / ".git").is_dir():
        head = subprocess.run(["git", "-C", str(DEST), "rev-parse", "HEAD"], capture_output=True, text=True)
        if head.stdout.strip() == GPUI_REV:
            print(f"gpui-mobile {GPUI_REV[:12]} ready at {DEST}")
            return 0
        git(["-C", str(DEST), "fetch", "--depth", "1", "origin", GPUI_REV])
        git(["-C", str(DEST), "checkout", "--force", GPUI_REV])
    else:
        DEST.mkdir(parents=True, exist_ok=True)
        git(["init", "-q"], cwd=DEST)
        git(["remote", "add", "origin", GPUI_REPO], cwd=DEST)
        git(["fetch", "--depth", "1", "origin", GPUI_REV], cwd=DEST)
        git(["checkout", "--force", "FETCH_HEAD"], cwd=DEST)
    print(f"gpui-mobile {GPUI_REV[:12]} ready at {DEST}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
