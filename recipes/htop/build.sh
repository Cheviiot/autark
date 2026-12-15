#!/usr/bin/env bash
set -euo pipefail
cd "$SRCDIR"
./configure \
  --host="$AUTARK_TRIPLE" \
  --build=x86_64-pc-linux-gnu \
  --prefix="$AUTARK_PREFIX" \
  --disable-nls \
  --disable-libnl \
  --disable-sensors \
  --disable-delayacct \
  --disable-hwloc \
  --disable-capabilities \
  --disable-static
make -j"$JOBS"
make install DESTDIR="$STAGE"
