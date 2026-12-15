# Package format, repository and signing

## Archives

Each package is a deterministic `.tar.zst` archive built by
`tools/package_build.py` from a recipe in `recipes/<name>/`. Paths are
relative to the device prefix `/data/user/0/io.github.cheviiot.autark/files/usr`.
Metadata is written to `index/fragments/<name>-<arch>.json`:

```json
{
  "name": "bash",
  "version": "5.2.37",
  "revision": 1,
  "description": "GNU Bourne-Again SHell",
  "license": "GPL-3.0-or-later",
  "arch": "aarch64",
  "deps": ["ncurses>=6.5"],
  "size": 1344700,
  "download_size": 518637,
  "sha256": "…",
  "url": "https://github.com/Cheviiot/autark/releases/download/packages-v1/bash-5.2.37-1-aarch64.tar.zst"
}
```

Recipes are TOML files describing sources (URL + SHA-256), dependencies,
architectures, build type (`script`, `cargo`, `workspace-cargo`), patches and
optional post-install script. `package_build.py` downloads and verifies
sources into the agent-work cache, cross-compiles with the Android NDK clang,
stages files under a fresh tree, copies `license_files` to
`share/doc/<name>/`, and creates the archive. The shared sysroot
`sysroot-<arch>` is refreshed from already built fragments.

The index URL is `https://raw.githubusercontent.com/Cheviiot/autark/main/index/stable.json`.

## Index signing

`index/stable.json` is an Ed25519-signed envelope:

```json
{
  "schema": 1,
  "key_id": "autark-2026",
  "payload": { "repository": "autark", "channel": "stable", "packages": [ … ] },
  "signature": "base64…"
}
```

Public key (compiled into `autark-pkg`):

```
key_id    autark-2026
public    FE6/kvi5/P0uYPuRV4QwdEcB90vZBSqp30Xo3S153X4=
```

Generation:

```sh
python3 tools/update_index.py \
  --key-file /secure/path/index.key.b64 \
  --key-id autark-2026 \
  --out index/stable.json
```

`autark-pkg verify-index --input index/stable.json` verifies with the built-in
key. The signing key is a 32-byte Ed25519 seed formatted as base64 or 64 hex
characters. It is provided to CI via the `AUTARK_INDEX_KEY` secret and is never
committed.

## Client behaviour

`PkgManager` (`crates/autark-pkg`):

1. Fetches the index (https/http/file), verifies signature and key id, caches
   it locally for offline fallback.
2. Resolves requests (`name`, `name@version`, version constraints) with
   `resolvo`, including conflicts, provides and reverse dependency checks on
   removal.
3. Downloads archives with progress, verifies SHA-256, safely extracts, runs
   post-install scripts inside the prefix if present, and atomically switches
   files using a write-ahead journal plus backups under `var/lib/autark/txn`.
4. Updates `var/lib/autark/installed.json`. If interrupted, the next
   `pkg repair` / GUI "repair" restores backups or completes roll-forward from
   the journal.

## Building packages

```sh
# one architecture
python3 tools/package_build.py --arch aarch64 \
  --packages ncurses,bash,coreutils,tar,gzip,less,nano,htop,jq,ripgrep,fd-find,bat,eza,zoxide,starship,autark

# package URLs for a release
AUTARK_PACKAGE_BASE_URL=https://github.com/Cheviiot/autark/releases/download/packages-v1 \
  python3 tools/package_build.py --arch aarch64 --packages …
```

Bootstrap archives are assembled from the base set (ncurses, bash, coreutils, tar, gzip, less, nano, htop, jq, autark, ripgrep, fd-find, bat, eza, zoxide, starship):

```sh
python3 tools/build_bootstrap.py --arch aarch64
```

This creates `android/app/src/main/assets/bootstrap-aarch64.tar.zst` containing
the base userland, fonts and `lib/libautark-exec.so` for that architecture.
