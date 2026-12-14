#!/usr/bin/env bash
# Create multi-call applet symlinks for the uutils coreutils binary.
set -euo pipefail
cd "$STAGE/bin"
applets="arch b2sum base32 base64 basename basenc cat chgrp chmod chown cksum comm cp csplit cut date dd df dir dircolors dirname du echo env expand expr factor false fmt fold groups head hostid hostname id install join kill link ln logname ls md5sum mkdir mkfifo mktemp more mv nice nl nohup nproc numfmt od paste pathchk pr printenv printf ptx pwd readlink realpath rm rmdir seq sha1sum sha224sum sha256sum sha384sum sha512sum shred shuf sleep sort split stat stdbuf stty sum sync tac tail tee test timeout touch tr true truncate tsort tty uname unexpand uniq unlink uptime vdir wc who whoami yes"
for applet in $applets; do
  ln -sf coreutils "$applet"
done
ln -sf coreutils "["
