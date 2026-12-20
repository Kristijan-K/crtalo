#!/usr/bin/env bash
# Build the browser viewer (milestone A, docs/next/web-share.md) into target/web.
#
# Uses Rune's pinned `scripts/web-build.sh` from the Cargo git checkout that matches
# the `rune` revision in Cargo.toml, then installs this repo's page (`web/index.html`,
# which wires the file picker) over the generated one. Requires the wasm32 target and
# `wasm-bindgen-cli` at the version in Cargo.lock:
#
#   rustup target add wasm32-unknown-unknown
#   cargo install wasm-bindgen-cli --version 0.2.130 --locked   # match Cargo.lock
#   scripts/web-build.sh [extra web-build.sh flags, e.g. --dev]
#
# Serve the result on loopback and open it:
#
#   python3 -m http.server 8000 -d target/web   # http://localhost:8000
#
# Set RUNE_DIR to a Rune checkout to override the one Cargo resolved.
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"

rev=$(python3 -c '
import re
text = open("Cargo.toml").read()
print(re.search(r"anomalyco/rune\", rev = \"([0-9a-f]+)\"", text).group(1))
')
rune_dir=${RUNE_DIR:-}
if [[ -z $rune_dir ]]; then
    for candidate in "$HOME"/.cargo/git/checkouts/rune-*/*/; do
        if [[ $(basename "$candidate") == "${rev:0:7}"* ]]; then
            rune_dir=${candidate%/}
            break
        fi
    done
fi
if [[ -z $rune_dir || ! -x $rune_dir/scripts/web-build.sh ]]; then
    echo "error: no Rune checkout at rev $rev under ~/.cargo/git/checkouts (set RUNE_DIR)" >&2
    exit 2
fi

# The generated page is replaced below; --no-html keeps Rune's script from writing one.
"$rune_dir/scripts/web-build.sh" crtalo --out target/web --no-html "$@"
cp web/index.html web/boot.js target/web/
echo "Copied web/index.html -> target/web/index.html"
