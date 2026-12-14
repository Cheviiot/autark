#!/usr/bin/env bash
# Post-install fixups run after the stage tree is folded to the prefix root.
set -euo pipefail
cd "$STAGE/lib"
for base in ncursesw tinfo tinfow; do
  so6="$(ls lib${base}.so.6 2>/dev/null || true)"
  if [ -n "$so6" ] && [ ! -e "lib${base}.so" ]; then
    ln -sf "lib${base}.so.6" "lib${base}.so"
  fi
done
# Drop unused build tools and manuals to keep packages compact.
rm -rf "$STAGE/bin" "$STAGE/share/man"
# Compatibility names for packages that link against non-wide ncurses/tinfo.
ln -sf libncursesw.so.6 libncurses.so
ln -sf libtinfow.so.6 libtinfo.so
