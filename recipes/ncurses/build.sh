#!/usr/bin/env bash
# Adapted from the termux-packages ncurses recipe (X11 license for ncurses,
# recipe structure inspired by Termux's build.sh).  Cross-compiles wide
# ncurses with shared libraries and an on-device terminfo database.
set -euo pipefail
cd "$SRCDIR"

export PKG_CONFIG_LIBDIR="$STAGE/lib/pkgconfig:$STAGE/share/pkgconfig"

# Build a host `tic`/`infocmp` first so the cross build can compile the
# terminfo database for the device without host ncurses tools.
rm -rf "$WORKDIR/ncurses-host-src"
cp -a "$SRCDIR" "$WORKDIR/ncurses-host-src"
(
  cd "$WORKDIR/ncurses-host-src"
  CC=gcc CXX=g++ AR=ar RANLIB=ranlib CFLAGS="-O2" CXXFLAGS="" CPPFLAGS="" LDFLAGS="" PKG_CONFIG_LIBDIR=/nonexistent \
    ./configure --without-shared --without-debug --without-manpages \
      --without-cxx-binding --without-ada --without-tests --disable-widec \
      --without-gpm --without-pkg-config >/dev/null
  make -j"$JOBS" -C include
  make -j"$JOBS" -C progs tic infocmp
)
HOST_TIC="$WORKDIR/ncurses-host-src/progs/tic"

./configure \
  --host="$AUTARK_TRIPLE" \
  --build=x86_64-pc-linux-gnu \
  --prefix="$AUTARK_PREFIX" \
  --libdir="$AUTARK_PREFIX/lib" \
  --includedir="$AUTARK_PREFIX/include" \
  --mandir="$AUTARK_PREFIX/share/man" \
  --datadir="$AUTARK_PREFIX/share" \
  --enable-widec \
  --without-debug \
  --without-manpages \
  --without-tests \
  --without-ada \
  --without-cxx-binding \
  --without-progs \
  --with-shared \
  --with-normal \
  --without-static \
  --disable-stripping \
  --with-termlib \
  --enable-pc-files \
  --with-pkg-config-libdir="$AUTARK_PREFIX/lib/pkgconfig" \
  --with-build-cc=gcc \
  --with-tic-path="$HOST_TIC" \
  --disable-home-terminfo \
  --with-default-terminfo-dir="$AUTARK_PREFIX/share/terminfo" \
  --with-fallbacks=xterm-256color,vt100,ansi,linux,dumb

make -j"$JOBS"
make install DESTDIR="$STAGE"

