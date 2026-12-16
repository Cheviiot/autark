#!/usr/bin/env python3
"""Run the native Linux Autark UI preview without the Android emulator.

On a desktop session (Wayland or X11) this opens a normal preview window using
an isolated profile.  With ``--headless --screenshot FILE`` it starts a private
Xvfb display, captures the rendered window, and cleans everything up.

Examples:
    python3 tools/run_ui.py                     # native window on this desktop
    python3 tools/run_ui.py --fresh --demo      # recreate demo profile
    python3 tools/run_ui.py --headless --screenshot out.png
    python3 tools/run_ui.py --headless --size 915x412 --screenshot land.png

The preview binary must be built first unless ``--build`` is passed:
    cargo build -p autark --bin autark-preview
"""

from __future__ import annotations

import argparse
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_BINARY = ROOT / "target" / "debug" / "autark-preview"


def default_profile() -> Path:
    cache = Path.home() / ".cache" / "agent-work" / "scratch" / "autark" / "ui-profile"
    return Path(os.environ.get("AUTARK_PREVIEW_PROFILE") or cache)


def parse_size(value: str) -> tuple[int, int]:
    try:
        w, h = value.lower().replace("×", "x").split("x", 1)
        width, height = int(w), int(h)
    except ValueError as exc:
        raise argparse.ArgumentTypeError(f"expected WxH, got {value!r}") from exc
    if not (200 <= width <= 1600 and 240 <= height <= 1600):
        raise argparse.ArgumentTypeError("size must be between 200x240 and 1600x1600")
    return width, height


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Run Autark's native Linux UI preview in an isolated profile.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=__doc__,
    )
    parser.add_argument("--binary", type=Path, default=DEFAULT_BINARY, help="path to autark-preview")
    parser.add_argument("--build", action="store_true", help="build the preview binary with cargo first")
    parser.add_argument("--profile", type=Path, default=default_profile(), help="preview profile directory")
    parser.add_argument("--fresh", action="store_true", help="recreate the preview profile before launch")
    parser.add_argument("--demo", action="store_true", help="seed sample files into <profile>/home")
    parser.add_argument("--size", type=parse_size, default=None, metavar="WxH", help="window size (default 412x915)")
    parser.add_argument("--landscape", action="store_true", help="use 915x412 when --size is omitted")
    parser.add_argument("--headless", action="store_true", help="run under a private Xvfb display")
    parser.add_argument("--screenshot", type=Path, help="headless mode: save a PNG screenshot and exit")
    parser.add_argument("--delay", type=float, default=1.0, help="seconds to wait before screenshot (default 1.0)")
    parser.add_argument("--title", default="Autark", help="window title prefix")
    return parser.parse_args()


def guard_profile(profile: Path) -> None:
    resolved = profile.expanduser().resolve()
    forbidden = {Path("/"), Path.home().resolve()}
    if resolved in forbidden or resolved == ROOT.resolve():
        raise SystemExit(f"refusing to use {resolved} as a disposable preview profile")
    if len(resolved.parts) < 4:
        raise SystemExit(f"refusing to use shallow profile path {resolved}")


def prepare_profile(profile: Path, fresh: bool, demo: bool) -> None:
    guard_profile(profile)
    if fresh and profile.exists():
        shutil.rmtree(profile)
    (profile / "prefix").mkdir(parents=True, exist_ok=True)
    (profile / "home").mkdir(parents=True, exist_ok=True)
    run_dir = profile / "run"
    run_dir.mkdir(mode=0o700, exist_ok=True)
    try:
        run_dir.chmod(0o700)
    except OSError:
        pass
    if demo:
        seed_demo(profile / "home")


def seed_demo(home: Path) -> None:
    docs = home / "Документы" / "отчёты"
    docs.mkdir(parents=True, exist_ok=True)
    (docs.parent / "readme.txt").write_text("Autark preview\n", encoding="utf-8")
    project = home / "проекты" / "demo"
    (project / "src").mkdir(parents=True, exist_ok=True)
    (project / "Cargo.toml").write_text(
        '[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2021"\n',
        encoding="utf-8",
    )
    (project / "src" / "main.rs").write_text(
        'fn main() {\n    println!("hello from Autark");\n}\n',
        encoding="utf-8",
    )
    notes = home / "заметки.md"
    if not notes.exists():
        notes.write_text(
            "# Заметки\n\n- проверить сборку\n- обновить тему\n",
            encoding="utf-8",
        )


def build_binary(binary: Path) -> None:
    print("building native preview binary…", flush=True)
    result = subprocess.run(
        ["cargo", "build", "-p", "autark", "--bin", "autark-preview"],
        cwd=ROOT,
    )
    if result.returncode != 0:
        raise SystemExit(result.returncode)


def base_env(profile: Path, width: int, height: int, title: str) -> dict[str, str]:
    env = dict(os.environ)
    home = profile / "home"
    env.update(
        {
            "AUTARK_PREVIEW_PROFILE": str(profile),
            "AUTARK_UI_WIDTH": str(width),
            "AUTARK_UI_HEIGHT": str(height),
            "AUTARK_UI_TITLE": title,
            "HOME": str(home),
            "XDG_RUNTIME_DIR": str(profile / "run"),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_DATA_HOME": str(home / ".local/share"),
            "XDG_STATE_HOME": str(home / ".local/state"),
            "XDG_CACHE_HOME": str(home / ".cache"),
        }
    )
    return env


def free_display() -> str:
    for n in range(90, 140):
        if not Path(f"/tmp/.X{n}-lock").exists() and not Path(f"/tmp/.X11-unix/X{n}").exists():
            return f":{n}"
    raise SystemExit("no free X display number found")


def wait_for(predicate, timeout: float, step: float = 0.05) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(step)
    return predicate()


def stop_process(proc: subprocess.Popen | None, timeout: float = 3.0) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        os.killpg(proc.pid, signal.SIGTERM)
    except OSError:
        try:
            proc.terminate()
        except OSError:
            pass
    try:
        proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except OSError:
            try:
                proc.kill()
            except OSError:
                pass
        try:
            proc.wait(timeout=1.0)
        except subprocess.TimeoutExpired:
            pass


def launch_xvfb(width: int, height: int, profile: Path) -> tuple[str, subprocess.Popen]:
    display = free_display()
    log_path = profile / "xvfb.log"
    log = open(log_path, "wb")
    proc = subprocess.Popen(
        ["Xvfb", display, "-screen", "0", f"{width}x{height}x24", "-nolisten", "tcp", "-ac"],
        stdout=subprocess.DEVNULL,
        stderr=log,
        start_new_session=True,
    )
    log.close()
    socket_path = Path(f"/tmp/.X11-unix/X{display[1:]}")
    if not wait_for(lambda: proc.poll() is not None or socket_path.exists(), timeout=5.0):
        stop_process(proc)
        raise SystemExit(f"Xvfb did not start on {display}")
    if proc.poll() is not None:
        raise SystemExit(f"Xvfb failed to start (see {log_path})")
    return display, proc


def launch_app(binary: Path, env: dict[str, str], profile: Path) -> tuple[subprocess.Popen, Path]:
    log_path = profile / "preview.log"
    log = open(log_path, "wb")
    proc = subprocess.Popen(
        [str(binary)],
        cwd=ROOT,
        env=env,
        stdout=log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    return proc, log_path


def wait_window_ready(proc: subprocess.Popen, log_path: Path, timeout: float = 12.0) -> bool:
    def ready() -> bool:
        if proc.poll() is not None:
            return True
        try:
            return "window opened" in log_path.read_text(errors="replace")
        except OSError:
            return False

    wait_for(ready, timeout=timeout, step=0.1)
    return proc.poll() is None


def capture_screenshot(display: str, path: Path, env: dict[str, str]) -> None:
    tool = shutil.which("import") or shutil.which("magick")
    if not tool:
        raise SystemExit("screenshot requires ImageMagick's `import` (or `magick`) in PATH")
    path.parent.mkdir(parents=True, exist_ok=True)
    env = dict(env)
    env["DISPLAY"] = display
    cmd = [tool, "-window", "root", str(path)] if Path(tool).name == "import" else [tool, "import", "-window", "root", str(path)]
    result = subprocess.run(cmd, env=env)
    if result.returncode != 0 or not path.exists():
        raise SystemExit(f"failed to capture screenshot to {path}")


def main() -> int:
    args = parse_args()
    profile = args.profile.expanduser().resolve()
    if args.build:
        build_binary(args.binary)
    binary = args.binary.expanduser().resolve()
    if not binary.is_file():
        print(
            f"error: {binary} is missing; build it with:\n"
            "  cargo build -p autark --bin autark-preview\n"
            "or pass --build",
            file=sys.stderr,
        )
        return 2
    if args.headless and args.screenshot is None:
        print("error: --headless currently requires --screenshot (for scripted captures)", file=sys.stderr)
        return 2

    prepare_profile(profile, args.fresh, args.demo)
    if args.size is not None:
        width, height = args.size
    elif args.landscape:
        width, height = 915, 412
    else:
        width, height = 412, 915
    env = base_env(profile, width, height, args.title)

    if not args.headless:
        if not (env.get("DISPLAY") or env.get("WAYLAND_DISPLAY")):
            print(
                "error: no desktop display found; use --headless --screenshot FILE on a headless machine",
                file=sys.stderr,
            )
            return 2
        print(f"autark-preview · profile {profile} · {width}x{height}", flush=True)
        os.execve(str(binary), [str(binary)], env)

    xvfb = None
    app = None
    display_env = dict(env)
    try:
        display, xvfb = launch_xvfb(width, height, profile)
        display_env["DISPLAY"] = display
        for key in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET"):
            display_env.pop(key, None)
        display_env["LIBGL_ALWAYS_SOFTWARE"] = "1"
        app, log_path = launch_app(binary, display_env, profile)
        if not wait_window_ready(app, log_path):
            output = log_path.read_text(errors="replace") if log_path.exists() else ""
            print(f"error: preview failed to open a window\n{output}", file=sys.stderr)
            return 1
        time.sleep(max(0.0, args.delay))
        screenshot = args.screenshot.expanduser().resolve()
        capture_screenshot(display, screenshot, display_env)
        print(f"{screenshot} · {width}x{height} · profile {profile}")
        return 0
    finally:
        stop_process(app)
        stop_process(xvfb)


if __name__ == "__main__":
    raise SystemExit(main())
