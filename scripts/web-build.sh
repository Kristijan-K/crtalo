#!/usr/bin/env bash
# Build the browser viewer (milestone A, docs/next/web-share.md) into target/web.
#
# Uses Rune's pinned scripts/web-build.sh from the Cargo git checkout that matches
# the 'rune' revision in Cargo.toml, then installs this repo's page (web/index.html,
# which wires the file picker) over the generated one.
#
#   scripts/web-build.sh [extra web-build.sh flags, e.g. --dev]
#
# The wasm32 target and wasm-bindgen-cli at the version in Cargo.lock are required.
# When they are missing this script installs them for you (rustup target add, then
# cargo install --locked) -- that is what makes bin/install and the release
# workflow zero-setup. Set CRTALO_WEB_BUILD_NO_SETUP=1 to refuse instead and print
# the commands to run yourself. ~/.cargo/bin is put on PATH first, since a fresh
# cargo install lands there before any shell profile adds it.
#
# Serve the result on loopback and open it:
#
#   python3 -m http.server 8000 -d target/web   # http://localhost:8000
#
# Set RUNE_DIR to a Rune checkout to override the one Cargo resolved.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

# Rune's script calls python3 by name. Git Bash on Windows often has only
# python, so point a shim at whichever exists (removed with the temp folder).
python_bin=""
for candidate in python3 python; do
    if [[ -n $(command -v "$candidate" 2>/dev/null) ]]; then
        python_bin=$candidate
        break
    fi
done
if [[ -z $python_bin ]]; then
    echo "error: python3 (or python) is required to build the browser viewer" >&2
    exit 2
fi
if [[ $python_bin == python ]] && ! command -v python3 >/dev/null 2>&1; then
    shim_dir=$(mktemp -d)
    trap 'rm -rf "$shim_dir"' EXIT
    if ! ln -s "$(command -v python)" "$shim_dir/python3" 2>/dev/null; then
        cp "$(command -v python)" "$shim_dir/python3"
    fi
    chmod +x "$shim_dir/python3" 2>/dev/null || true
    export PATH="$shim_dir:$PATH"
fi

# A wasm-bindgen installed by the step below lands in $CARGO_HOME/bin (default ~/.cargo/bin).
cargo_home=${CARGO_HOME:-$HOME/.cargo}
if [[ -d "$cargo_home/bin" ]]; then
    export PATH="$cargo_home/bin:$PATH"
fi

setup=$(printenv CRTALO_WEB_BUILD_NO_SETUP || true)

# The wasm32 target for the pinned toolchain.
if ! rustup target list --installed 2>/dev/null | grep -qx wasm32-unknown-unknown; then
    if [[ -n $setup ]]; then
        echo "error: the wasm32-unknown-unknown target is not installed. Run:" >&2
        echo "  rustup target add wasm32-unknown-unknown" >&2
        exit 2
    fi
    if ! command -v rustup >/dev/null 2>&1; then
        echo "error: rustup is required to add the wasm32-unknown-unknown target" >&2
        exit 2
    fi
    echo "Adding the wasm32-unknown-unknown target..."
    rustup target add wasm32-unknown-unknown
fi

# wasm-bindgen-cli must match the wasm-bindgen crate in Cargo.lock exactly:
# the generated glue and the wasm must be built by the same release.
expected_bindgen=$(python3 - <<'PY'
lines = open('Cargo.lock').read().splitlines()
for i, line in enumerate(lines):
    if line.strip() == 'name = "wasm-bindgen"':
        print(lines[i + 1].split('"')[1])
        break
PY
)
if [[ -z $expected_bindgen ]]; then
    echo "error: no wasm-bindgen version found in Cargo.lock" >&2
    exit 2
fi
actual_bindgen=""
if command -v wasm-bindgen >/dev/null 2>&1; then
    actual_bindgen=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')
fi
if [[ $actual_bindgen != "$expected_bindgen" ]]; then
    found=$actual_bindgen
    if [[ -z $found ]]; then
        found=none
    fi
    if [[ -n $setup ]]; then
        echo "error: wasm-bindgen-cli $expected_bindgen is required (found: $found). Run:" >&2
        echo "  cargo install wasm-bindgen-cli --version $expected_bindgen --locked" >&2
        exit 2
    fi
    echo "Installing wasm-bindgen-cli $expected_bindgen (takes a few minutes, once)..."
    cargo install wasm-bindgen-cli --version "$expected_bindgen" --locked
    if ! command -v wasm-bindgen >/dev/null 2>&1; then
        echo "error: wasm-bindgen was installed but is still not on PATH (looked in $cargo_home/bin)" >&2
        exit 2
    fi
fi

rev=$(python3 - <<'PY'
import re
text = open('Cargo.toml').read()
match = re.search('anomalyco/rune.{0,16}rev = .([0-9a-f]+).', text)
print(match.group(1))
PY
)
rev7=$(printf '%s' "$rev" | cut -c1-7)
rune_dir=$(printenv RUNE_DIR || true)
if [[ -z $rune_dir ]]; then
    for candidate in "$cargo_home"/git/checkouts/rune-*/*/; do
        if [[ $(basename "$candidate") == "$rev7"* ]]; then
            rune_dir=$(printf '%s' "$candidate" | sed 's:/$::')
            break
        fi
    done
fi
if [[ -z $rune_dir || ! -x $rune_dir/scripts/web-build.sh ]]; then
    echo "error: no Rune checkout at rev $rev under $cargo_home/git/checkouts (set RUNE_DIR)" >&2
    exit 2
fi

is_dev=false
has_size_flag=false
has_opt_flag=false
for arg in "$@"; do
    case "$arg" in
        --dev) is_dev=true ;;
        --size|--split) has_size_flag=true ;;
        --opt|--opt-level|--opt-level=*|--opt-by|--opt-by=*) has_opt_flag=true ;;
    esac
done

extra_flags=()
if ! $is_dev && ! $has_size_flag && ! $has_opt_flag; then
    if command -v wasm-opt >/dev/null 2>&1; then
        extra_flags+=(--opt)
    else
        echo "info: wasm-opt not found on PATH; skipping -Oz optimization (install binaryen for smaller output)" >&2
    fi
fi

# The generated page is replaced below; --no-html keeps Rune's script from writing one.
# Scope size profile settings strictly to this wasm32 build so native release builds are untouched.
if ! $is_dev && ! $has_size_flag; then
    CARGO_PROFILE_RELEASE_OPT_LEVEL="${CARGO_PROFILE_RELEASE_OPT_LEVEL:-z}" \
    CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-thin}" \
        "$rune_dir/scripts/web-build.sh" crtalo --out target/web --no-html ${extra_flags[@]+"${extra_flags[@]}"} "$@"
else
    "$rune_dir/scripts/web-build.sh" crtalo --out target/web --no-html ${extra_flags[@]+"${extra_flags[@]}"} "$@"
fi
cp web/index.html web/boot.js target/web/
echo "Copied web/index.html -> target/web/index.html"

# Mark the build as Crtalo's own viewer folder. Every archive ships this folder as-is
# (Linux tarball, macOS bundle Resources, Windows zip and Setup), and the installer
# replaces or removes an installed viewer only when it carries this marker (keep the
# name and text in sync with VIEWER_MARKER in src/install/mod.rs).
printf 'Installed by Crtalo for the browser viewer. Safe for Crtalo to replace or remove.\n' > target/web/.crtalo-viewer

# A folder counts as a browser build for the service only with the page and a
# .wasm beside it; fail here rather than ship or install half a viewer.
if [[ ! -f target/web/index.html ]] || ! compgen -G "target/web/*.wasm" >/dev/null; then
    echo "error: the browser build in target/web is incomplete (no index.html + .wasm)" >&2
    exit 1
fi
