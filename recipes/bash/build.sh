#!/usr/bin/env bash
# Adapted from the termux-packages bash recipe (GPL-3.0-or-later, upstream GNU
# bash).  Cross-compiles bash with its bundled readline against Autark's wide
# ncurses.
set -euo pipefail
cd "$SRCDIR"

# Bash's configure uses a set of cached answers when cross-compiling.
cat > "$WORKDIR/bash-cache" <<'EOF'
bash_cv_job_control_misc=gnu
bash_cv_func_sigsetjmp=present
bash_cv_dup2_broken=no
bash_cv_getcwd_malloc=yes
bash_cv_sys_named_pipes=present
bash_cv_unusable_rtsigs=no
bash_cv_wcwidth_broken=no
bash_cv_must_reinstall_sighandlers=no
bash_cv_func_ctype_nonascii=no
bash_cv_pgrp_pipe=no
bash_cv_dev_fd=standard
bash_cv_dev_stdin=present
bash_cv_ulimit_maxfds=yes
bash_cv_func_tgetent=yes
bash_cv_termcap_lib=libncursesw
bash_cv_no_manual_install=yes
EOF

export bash_cv_termcap_lib=libncursesw
export LIBS="-L$AUTARK_SYSROOT/lib -lncursesw -ltinfow"
export CPPFLAGS="-I$AUTARK_SYSROOT/include -I$AUTARK_SYSROOT/include/ncursesw"

./configure \
  --host="$AUTARK_TRIPLE" \
  --build=x86_64-pc-linux-gnu \
  --cache-file="$WORKDIR/bash-cache" \
  --prefix="$AUTARK_PREFIX" \
  --bindir="$AUTARK_PREFIX/bin" \
  --libdir="$AUTARK_PREFIX/lib" \
  --includedir="$AUTARK_PREFIX/include" \
  --without-bash-malloc \
  --with-curses \
  --without-installed-readline \
  --disable-nls \
  --enable-multibyte \
  --enable-job-control \
  --enable-history \
  --enable-brace-expansion \
  --enable-net-redirections \
  --enable-array-variables \
  --enable-progcomp \


# support/man2html is a host build helper; its makefile copies target LIBS
# into LIBS_FOR_BUILD, which breaks cross builds against an ARM sysroot.
sed -i 's|^LIBS_FOR_BUILD = .*|LIBS_FOR_BUILD = -ldl|' support/Makefile
# Host helper programs (mkbuiltins, mksignames, man2html) use old K&R-style
# function declarations that newer host GCCs reject in C23 mode.
for mf in Makefile builtins/Makefile support/Makefile; do
  if [ -f "$mf" ]; then
    sed -i 's|^CFLAGS_FOR_BUILD = |CFLAGS_FOR_BUILD = -std=gnu17 |' "$mf"
  fi
done

make -j"$JOBS" SHOBJ_LDFLAGS="-shared -Wl,-soname,libbash.so.0"

mkdir -p "$STAGE/bin" "$STAGE/lib" "$STAGE/share" "$STAGE/etc"
install -m 0755 bash "$STAGE/bin/bash"
ln -sf bash "$STAGE/bin/sh"
ln -sf bash "$STAGE/bin/rbash"
ln -sf bash "$STAGE/bin/bashbug"
# Placeholder for bashbug if the configure target was not built.
rm -f "$STAGE/bin/bashbug"

# Bash calls itself a "login shell" through argv[0] or --login; keep a sane
# /etc/profile and bash.bashrc using the Autark prefix.
cat > "$STAGE/etc/profile" <<EOF
# Autark system profile
export PREFIX="$AUTARK_PREFIX"
export PATH="\$PREFIX/bin"
[ -n "\$BASH_VERSION" ] && [ -f "\$HOME/.bashrc" ] && . "\$HOME/.bashrc"
EOF
cat > "$STAGE/etc/bash.bashrc" <<'EOF'
# System-wide bashrc for Autark interactive shells.
[ -f "$HOME/.bashrc" ] && . "$HOME/.bashrc"
EOF
