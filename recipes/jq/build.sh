#!/usr/bin/env bash
set -euo pipefail
cd "$SRCDIR"
./configure \
  --host="$AUTARK_TRIPLE" \
  --build=x86_64-pc-linux-gnu \
  --prefix="$AUTARK_PREFIX" \
  --disable-maintainer-mode \
  --with-oniguruma=builtin
make -j"$JOBS"
# jq links the bundled oniguruma statically; its libtool install hook fails
# on cross builds, so install the binary and manual directly.
mkdir -p "$STAGE/bin" "$STAGE/share/doc/jq"
install -m 0755 jq "$STAGE/bin/jq"
if [ -f jq.1 ]; then
  mkdir -p "$STAGE/share/man/man1"
  install -m 0644 jq.1 "$STAGE/share/man/man1/jq.1"
fi
if [ -f modules/oniguruma/COPYING ]; then
  install -m 0644 modules/oniguruma/COPYING "$STAGE/share/doc/jq/COPYING.oniguruma"
fi
