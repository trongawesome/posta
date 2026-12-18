#!/bin/sh
# Cargo's runner on macOS (.cargo/config.toml). Signs Posta's own programs
# with the developer's signing certificate before running them, so the
# keychain recognises every rebuild as the same app and asks only once.
#
# The certificate comes from POSTA_DEV_SIGNING_IDENTITY or the untracked file
# .dev-signing-identity (one line: a name or SHA-1 from
# `security find-identity -v -p codesigning`). Without one, programs run
# unsigned, as before. Test programs are never signed.
bin="$1"
root="$(cd "$(dirname "$0")/.." && pwd)"
id="${POSTA_DEV_SIGNING_IDENTITY:-}"
if [ -z "$id" ] && [ -f "$root/.dev-signing-identity" ]; then
  id="$(head -n 1 "$root/.dev-signing-identity")"
fi
case "$bin" in */deps/*) id="" ;; esac
if [ -n "$id" ]; then
  name="$(basename "$bin")"
  codesign --force --sign "$id" --identifier "app.posta.dev.$name" "$bin" >/dev/null 2>&1 \
    || echo "dev-run: could not sign $name with $id; running it unsigned" >&2
fi
exec "$@"
