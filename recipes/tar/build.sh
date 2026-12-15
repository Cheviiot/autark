#!/usr/bin/env bash
set -euo pipefail
cd "$SRCDIR"
./configure \
  --host="$AUTARK_TRIPLE" \
  --build=x86_64-pc-linux-gnu \
  --prefix="$AUTARK_PREFIX" \
  --disable-nls \
  --without-selinux \
  --without-posix-acls \
  --without-xattrs
make -j"$JOBS"
make install DESTDIR="$STAGE"
