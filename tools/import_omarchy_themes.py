#!/usr/bin/env python3
"""Import Omarchy color palettes into Autark theme files.

Usage: python3 tools/import_omarchy_themes.py <omarchy-checkout>

Omarchy themes are MIT licensed (see themes/OMARCHY-LICENSE).  The generated
TOML files keep the original palette and add surfaces and an ANSI terminal
palette derived from it.
"""
from __future__ import annotations

import glob
import os
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
THEMES = ROOT / "themes"
BUILTIN_RS = ROOT / "crates" / "autark-core" / "src" / "builtin_themes.rs"


def parse_hex(s: str) -> tuple[int, int, int]:
    s = s.strip().lstrip("#")
    if len(s) != 6:
        raise ValueError(f"bad color {s!r}")
    return int(s[0:2], 16), int(s[2:4], 16), int(s[4:6], 16)


def hexc(rgb: tuple[float, float, float]) -> str:
    return "#" + "".join(f"{max(0, min(255, round(v))):02x}" for v in rgb)


def mix(a: str, b: str, t: float) -> str:
    ar, ag, ab = parse_hex(a)
    br, bg, bb = parse_hex(b)
    return hexc((ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t))


def transform(path: Path) -> tuple[str, str]:
    slug = path.parent.name
    d = tomllib.loads(path.read_text())
    dark = d.get("mode", "dark") != "light"
    bg = d["background"]
    fg = d.get("bright_foreground", d["foreground"])
    accent = d["accent"]
    muted = d["muted"]
    selection = d["selection"]
    surface = d["lighter_background"] if dark else d["dark_background"]
    overlay = mix(surface, bg, 0.35)
    border = mix(foreground=fg, background=bg, t=0.18) if False else mix(fg, bg, 0.82)
    orange = d.get("orange") or mix(d["red"], d["yellow"], 0.5)

    # A readable, well-balanced semantic UI palette.
    ui_red = d["red"]
    ui_green = d["green"]
    ui_yellow = d["yellow"]
    ui_blue = d["blue"]
    ui_magenta = d["magenta"]
    ui_cyan = d["cyan"]

    bright = {
        "bright_red": d.get("bright_red", d["red"]),
        "bright_yellow": d.get("bright_yellow", d["yellow"]),
        "bright_green": d.get("bright_green", d["green"]),
        "bright_blue": d.get("bright_blue", d["blue"]),
        "bright_magenta": d.get("bright_magenta", d["magenta"]),
        "bright_cyan": d.get("bright_cyan", d["cyan"]),
    }

    if dark:
        term_black = d.get("dark_background", bg)
        term_white = d.get("foreground", fg)
        bright_black = muted
        bright_white = fg
    else:
        term_black = d["foreground"]
        term_white = muted
        bright_black = d.get("dark_foreground", muted)
        bright_white = bg

    name = " ".join(w.capitalize() for w in slug.replace("-", " ").split())
    lines = [
        f"# Imported from Omarchy theme `{slug}` (MIT, Copyright David Heinemeier Hansson).",
        f'name = "{name}"',
        f'slug = "{slug}"',
        f'mode = "{"dark" if dark else "light"}"',
        "",
        "[ui]",
        f'background = "{bg}"',
        f'surface = "{surface}"',
        f'overlay = "{overlay}"',
        f'border = "{border}"',
        f'foreground = "{fg}"',
        f'muted = "{muted}"',
        f'accent = "{accent}"',
        f'selection = "{selection}"',
        f'red = "{ui_red}"',
        f'orange = "{orange}"',
        f'yellow = "{ui_yellow}"',
        f'green = "{ui_green}"',
        f'cyan = "{ui_cyan}"',
        f'blue = "{ui_blue}"',
        f'magenta = "{ui_magenta}"',
        "",
        "[terminal]",
        f'background = "{bg}"',
        f'foreground = "{fg}"',
        f'cursor = "{accent}"',
        f'selection_background = "{selection}"',
        f'selection_foreground = "{fg}"',
        f'black = "{term_black}"',
        f'red = "{d["red"]}"',
        f'green = "{d["green"]}"',
        f'yellow = "{d["yellow"]}"',
        f'blue = "{d["blue"]}"',
        f'magenta = "{d["magenta"]}"',
        f'cyan = "{d["cyan"]}"',
        f'white = "{term_white}"',
        f'bright_black = "{bright_black}"',
        f'bright_red = "{bright["bright_red"]}"',
        f'bright_green = "{bright["bright_green"]}"',
        f'bright_yellow = "{bright["bright_yellow"]}"',
        f'bright_blue = "{bright["bright_blue"]}"',
        f'bright_magenta = "{bright["bright_magenta"]}"',
        f'bright_cyan = "{bright["bright_cyan"]}"',
        f'bright_white = "{bright_white}"',
        "",
    ]
    return slug, "\n".join(lines)


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    om = Path(sys.argv[1])
    paths = sorted(Path(p) for p in glob.glob(str(om / "themes" / "*" / "colors.toml")))
    if not paths:
        print("no themes found", file=sys.stderr)
        return 1
    THEMES.mkdir(parents=True, exist_ok=True)
    entries = []
    for path in paths:
        slug, text = transform(path)
        out = THEMES / f"{slug}.toml"
        out.write_text(text)
        entries.append((slug, out))
        print("wrote", out.relative_to(ROOT))
    # Autark's native palette is not derived from Omarchy; keep it alongside.
    native = THEMES / "autark-oled.toml"
    if native.exists():
        entries.insert(0, ("autark-oled", native))
    # Attributes and license.
    lic = om / "LICENSE"
    if lic.exists():
        (THEMES / "OMARCHY-LICENSE").write_text(lic.read_text())
    (THEMES / "ATTRIBUTION.md").write_text(
        "# Theme attribution\n\n"
        "The palettes in this directory are derived from the themes shipped with\n"
        "[Omarchy](https://github.com/basecamp/omarchy) by David Heinemeier Hansson,\n"
        "licensed under the MIT License (see `OMARCHY-LICENSE`).  Each file adds\n"
        "derived UI surfaces and an ANSI terminal palette in the Autark theme format.\n"
        "\n"
        "`autark-oled.toml` is an original Autark theme (Apache-2.0), tuned for\n"
        "true-black AMOLED panels.\n"
    )
    # Rust embedded registry source.
    lines = [
        "// @generated by tools/import_omarchy_themes.py — do not edit by hand.",
        "pub(crate) const BUILTIN_THEMES: &[(&str, &str)] = &[",
    ]
    for slug, out in entries:
        rel = os.path.relpath(out, ROOT / "crates" / "autark-core" / "src")
        lines.append(f'    ("{slug}", include_str!("{rel}")),')
    lines.append("];")
    lines.append("")
    BUILTIN_RS.write_text("\n".join(lines))
    print(f"embedded {len(entries)} themes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
