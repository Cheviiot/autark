#!/usr/bin/env bash
set -euo pipefail
cd "$SRCDIR"
export NCURSESW_CFLAGS="-I$AUTARK_SYSROOT/include -I$AUTARK_SYSROOT/include/ncursesw"
export NCURSESW_LIBS="-L$AUTARK_SYSROOT/lib -lncursesw -ltinfow"
./configure \
  --host="$AUTARK_TRIPLE" \
  --build=x86_64-pc-linux-gnu \
  --prefix="$AUTARK_PREFIX" \
  --disable-nls \
  --enable-utf8 \
  --disable-libmagic \
  --without-slang
make -j"$JOBS"
make install DESTDIR="$STAGE"
