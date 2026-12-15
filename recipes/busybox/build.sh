#!/usr/bin/env bash
# BusyBox cross-build for Android/Bionic.  The configuration and Android
# compatibility patches are adapted from termux-packages (GPL-2.0).
set -euo pipefail
cd "$SRCDIR"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
python3 - "$SCRIPT_DIR/busybox.config" .config "$AUTARK_PREFIX" "$AUTARK_TRIPLE" <<'PY'
import sys
src, dst, prefix, triple = sys.argv[1:5]
s = open(src).read()
s = s.replace('@TERMUX_PREFIX@', prefix)
s = s.replace('@TERMUX_HOST_PLATFORM@', triple.rsplit('-linux-', 1)[0] + '-linux-android')
s = s.replace('@TERMUX_SYSROOT@', '')
s = s.replace('@TERMUX_CFLAGS@', '-O2 -fPIC -Wno-ignored-optimization-argument -Wno-unused-command-line-argument')
s = s.replace('@TERMUX_LDFLAGS@', '-Wl,-z,max-page-size=16384 -Wl,-z,common-page-size=16384')
s = s.replace('@TERMUX_LDLIBS@', '')
s = s.replace(f'CONFIG_CROSS_COMPILER_PREFIX="{triple.rsplit("-linux-", 1)[0]}-linux-android-"', 'CONFIG_CROSS_COMPILER_PREFIX=""')
s = s.replace('CONFIG_SELINUX=y', '# CONFIG_SELINUX is not set')
open(dst, 'w').write(s)
PY
yes '' | make oldconfig >/dev/null 2>&1 || true
make -j"$JOBS" \
  CC="$CC" AR="$AR" RANLIB="$RANLIB" NM="$NM" STRIP="$STRIP" HOSTCC=gcc
if [ ! -x busybox ]; then
  echo "busybox binary was not produced" >&2
  exit 1
fi
mkdir -p "$STAGE/bin" "$STAGE/share/doc/busybox" "$STAGE/share/man/man1"
install -m 0755 busybox "$STAGE/bin/busybox"
install -m 0644 docs/busybox.1 "$STAGE/share/man/man1/busybox.1"
install -m 0644 LICENSE "$STAGE/share/doc/busybox/LICENSE"
