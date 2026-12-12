#!/usr/bin/env bash
# platform-smoke.sh -- isolated smoke test of an *installed* Crtalo on Linux/macOS.
#
# Nothing here touches the real install: every run puts CRTALO_HOME in a fresh
# scratch folder, the background service runs as a plain child process on an
# ephemeral loopback port with a scratch token, and no window is opened.
# The scratch folder is deleted at the end unless --keep is given.
#
#   ./release/platform-smoke.sh                 # find crtalo on PATH, ~/.local/bin, or the .app
#   ./release/platform-smoke.sh --binary /path/to/crtalo --keep
#   CRTALO_EXPECT_VERSION=0.9.0 ./release/platform-smoke.sh
#
# Checks: --version shape, --mcp-tools-digest, doctor --json (no failures in
# a scratch home), service status in scratch, scratch install with
# --skip-integration, opening a drawing from a path with spaces and Unicode
# (SVG export), PNG export, and the headless MCP tool lists with the script
# tool explicitly off (CRTALO_SCRIPT=0, whatever the ambient environment
# says) and on (CRTALO_SCRIPT=1, CRTALO_SCRIPT_ENGINE=rust): the script
# tool appears, every common tool keeps the identical input schema, and a
# small real script evaluation runs against the Rust engine while the
# off service refuses the same call as an unknown tool.
#
# Exit code 1 when any check failed. SKIP is reported, not hidden, when a
# helper (python3, curl) or the fixture drawing is unavailable.
set -u

BIN=""
FIXTURE=""
KEEP=0
EXPECT_VERSION=${CRTALO_EXPECT_VERSION:-}

usage() {
    echo "Usage: platform-smoke.sh [--binary PATH] [--fixture FILE] [--keep] [--expect-version X.Y.Z]"
}

while [ $# -gt 0 ]; do
    case "$1" in
        --binary) [ $# -ge 2 ] || { echo "--binary needs a path" >&2; exit 2; }; BIN=$2; shift 2 ;;
        --binary=*) BIN=${1#--binary=}; shift ;;
        --fixture) [ $# -ge 2 ] || { echo "--fixture needs a path" >&2; exit 2; }; FIXTURE=$2; shift 2 ;;
        --fixture=*) FIXTURE=${1#--fixture=}; shift ;;
        --expect-version) [ $# -ge 2 ] || { echo "--expect-version needs a version" >&2; exit 2; }; EXPECT_VERSION=$2; shift 2 ;;
        --expect-version=*) EXPECT_VERSION=${1#--expect-version=}; shift ;;
        --keep) KEEP=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)

if [ -z "$BIN" ]; then
    if command -v crtalo >/dev/null 2>&1; then
        BIN=$(command -v crtalo)
    elif [ -x "$HOME/.local/bin/crtalo" ]; then
        BIN="$HOME/.local/bin/crtalo"
    elif [ -x "$HOME/Applications/Crtalo.app/Contents/MacOS/crtalo" ]; then
        BIN="$HOME/Applications/Crtalo.app/Contents/MacOS/crtalo"
    elif [ -x "/Applications/Crtalo.app/Contents/MacOS/crtalo" ]; then
        BIN="/Applications/Crtalo.app/Contents/MacOS/crtalo"
    fi
fi

PASS=0; FAIL=0; SKIP=0; SERVICE_PID=""
ok()   { PASS=$((PASS+1)); printf 'PASS %s%s\n' "$1" "${2:+ -- $2}"; }
bad()  { FAIL=$((FAIL+1)); printf 'FAIL %s%s\n' "$1" "${2:+ -- $2}"; }
skip() { SKIP=$((SKIP+1)); printf 'SKIP %s%s\n' "$1" "${2:+ -- $2}"; }

if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
    echo "no executable crtalo found; pass --binary PATH" >&2
    exit 2
fi

SCRATCH=$(mktemp -d "${TMPDIR:-/tmp}/crtalo-platform-smoke.XXXXXX") || exit 2
export CRTALO_HOME="$SCRATCH/crtalo-home"
mkdir -p "$SCRATCH/logs"

cleanup() {
    if [ -n "$SERVICE_PID" ]; then kill "$SERVICE_PID" 2>/dev/null; wait "$SERVICE_PID" 2>/dev/null; fi
    if [ "$KEEP" -eq 1 ]; then
        echo "scratch kept at: $SCRATCH"
    else
        rm -rf "$SCRATCH"
    fi
}
trap cleanup EXIT INT TERM

echo "== Crtalo platform smoke (isolated)"
echo "   binary:      $BIN"
echo "   CRTALO_HOME: $CRTALO_HOME"
echo "   scratch:     $SCRATCH"

VERSION_OUT=$("$BIN" --version 2>"$SCRATCH/logs/version.err")
if printf '%s' "$VERSION_OUT" | grep -Eq '^crtalo [0-9]+\.[0-9]+\.[0-9]+ \([^)]+, [a-z0-9_]+-[a-z0-9_]+\)$'; then
    ok "version" "$VERSION_OUT"
    if [ -n "$EXPECT_VERSION" ]; then
        case "$VERSION_OUT" in
            "crtalo $EXPECT_VERSION "*) ok "expected version" "$EXPECT_VERSION" ;;
            *) bad "expected version" "got '$VERSION_OUT', wanted $EXPECT_VERSION" ;;
        esac
    fi
else
    bad "version" "unexpected output: $VERSION_OUT ($(cat "$SCRATCH/logs/version.err"))"
fi

DIGEST=$("$BIN" --mcp-tools-digest 2>/dev/null || true)
if printf '%s' "$DIGEST" | grep -Eq '^[0-9a-f]{64}$'; then
    ok "mcp tools digest" "$DIGEST"
else
    bad "mcp tools digest" "got: $DIGEST"
fi

if "$BIN" doctor --json >"$SCRATCH/logs/doctor.json" 2>"$SCRATCH/logs/doctor.err"; then
    if command -v python3 >/dev/null 2>&1; then
        DOCTOR_SUMMARY=$(python3 - "$SCRATCH/logs/doctor.json" <<'PY' 2>/dev/null || echo "parse-error"
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
checks = data.get("checks", [])
failed = [c["id"] for c in checks if c.get("status") == "fail"]
warned = [c["id"] for c in checks if c.get("status") == "warn"]
print(f"fail={','.join(failed) if failed else '-'} warn={len(warned)} total={len(checks)}")
PY
)
        case "$DOCTOR_SUMMARY" in
            fail=-*) ok "doctor --json" "$DOCTOR_SUMMARY (warnings expected before a real install)" ;;
            *) bad "doctor --json" "$DOCTOR_SUMMARY" ;;
        esac
    else
        skip "doctor --json parse" "python3 not available; doctor exited 0"
    fi
else
    bad "doctor --json" "exit non-zero: $(cat "$SCRATCH/logs/doctor.err")"
fi

SERVICE_STATUS=$("$BIN" service status 2>&1 || true)
case "$SERVICE_STATUS" in
    *"not installed"*"scratch home"*) ok "service status (scratch)" "not installed, scratch home reported" ;;
    *"not installed"*) ok "service status (scratch)" "not installed (no scratch note printed)" ;;
    *) bad "service status (scratch)" "unexpected: $SERVICE_STATUS" ;;
esac

if "$BIN" install --skip-integration >"$SCRATCH/logs/install.log" 2>&1 && [ -x "$CRTALO_HOME/bin/crtalo" ]; then
    SCRATCH_VERSION=$("$CRTALO_HOME/bin/crtalo" --version 2>/dev/null || true)
    case "$SCRATCH_VERSION" in
        "crtalo "*) ok "scratch install --skip-integration" "launcher runs: $SCRATCH_VERSION" ;;
        *) bad "scratch install --skip-integration" "installed launcher printed: $SCRATCH_VERSION" ;;
    esac
else
    bad "scratch install --skip-integration" "$(tail -n 3 "$SCRATCH/logs/install.log")"
fi

if [ -z "$FIXTURE" ]; then
    for candidate in \
        "$SCRIPT_DIR/../demo/region/checkout-messy.rune-canvas.json" \
        "$SCRIPT_DIR/../tests/fixtures/showcase.json"; do
        if [ -f "$candidate" ]; then FIXTURE=$candidate; break; fi
    done
fi
if [ -n "$FIXTURE" ] && [ -f "$FIXTURE" ]; then
    UNICODE_DIR="$SCRATCH/draw ings ünïcode ☃"
    mkdir -p "$UNICODE_DIR"
    DOC="$UNICODE_DIR/smoke drawing — ünïcode.json"
    cp "$FIXTURE" "$DOC"
    SVG_OUT="$UNICODE_DIR/out test ünïcode.svg"
    if "$BIN" --headless-document "$DOC" --export "$SVG_OUT" >"$SCRATCH/logs/svg.log" 2>&1 \
        && [ -s "$SVG_OUT" ] && grep -q '<svg' "$SVG_OUT"; then
        ok "open drawing from spaces/Unicode path (SVG export)" "$SVG_OUT"
    else
        bad "open drawing from spaces/Unicode path (SVG export)" "$(cat "$SCRATCH/logs/svg.log")"
    fi
    PNG_OUT="$UNICODE_DIR/out test ünïcode.png"
    if "$BIN" --headless-document "$DOC" --export "$PNG_OUT" >"$SCRATCH/logs/png.log" 2>&1 && [ -s "$PNG_OUT" ]; then
        if command -v python3 >/dev/null 2>&1; then
            PNG_INFO=$(python3 - "$PNG_OUT" <<'PY' 2>/dev/null || echo "bad-png"
import struct, sys
data = open(sys.argv[1], "rb").read(24)
if data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
    print("bad-png"); raise SystemExit
w, h = struct.unpack(">II", data[16:24])
print(f"PNG {w}x{h}")
PY
)
        else
            PNG_INFO="PNG (signature not checked: no python3)"
        fi
        case "$PNG_INFO" in
            "PNG "*"x"*) ok "PNG export" "$PNG_INFO" ;;
            "PNG ("*) ok "PNG export" "$PNG_INFO" ;;
            *) bad "PNG export" "output is not a PNG: $PNG_INFO ($(cat "$SCRATCH/logs/png.log"))" ;;
        esac
    else
        bad "PNG export" "$(cat "$SCRATCH/logs/png.log")"
    fi
else
    skip "open drawing / SVG export" "no fixture drawing found; pass --fixture FILE"
    skip "PNG export" "no fixture drawing found; pass --fixture FILE"
fi

if command -v python3 >/dev/null 2>&1 && command -v curl >/dev/null 2>&1; then
    mkdir -p "$SCRATCH/service"
    chmod 700 "$SCRATCH/service"
    python3 - "$SCRATCH/service/token" <<'PY'
import pathlib, secrets, sys
path = pathlib.Path(sys.argv[1])
path.write_text(secrets.token_hex(32))
path.chmod(0o600)
PY
    RUN_N=0
    # Start the isolated service with the given env assignments, save its
    # tools/list to $1, then (while it is still up) run one real script
    # evaluation and save the script call's text result to $2. curl is
    # bounded so a hung service cannot hang the kit.
    fetch_and_eval() {
        OUT=$1; EVAL_OUT=$2; shift 2
        RUN_N=$((RUN_N+1))
        PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
        env "$@" "$BIN" --serve --token-file "$SCRATCH/service/token" --port "$PORT" \
            --data-dir "$SCRATCH/service-data" >"$SCRATCH/logs/service-$RUN_N.log" 2>&1 &
        SERVICE_PID=$!
        TOKEN=$(cat "$SCRATCH/service/token")
        READY=0; TRIES=0
        while [ "$TRIES" -lt 50 ]; do
            if curl -s --max-time 10 --connect-timeout 5 -o "$OUT" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
                -d '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' \
                "http://127.0.0.1:$PORT/mcp" 2>/dev/null && grep -q '"tools"' "$OUT"; then
                READY=1; break
            fi
            sleep 0.2; TRIES=$((TRIES+1))
        done
        if [ "$READY" -eq 1 ]; then
            python3 - "$PORT" "$TOKEN" "$SCRATCH/service-proj" "$EVAL_OUT" <<'PY' || true
import json, os, sys, urllib.request
port, token, folder, out = sys.argv[1:5]
os.makedirs(folder, exist_ok=True)
def call(name, arguments):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                       "params": {"name": name, "arguments": arguments}}).encode()
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}/mcp", data=body,
        headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=10) as response:
        return json.load(response)
try:
    opened = call("canvas_open", {"title": "Smoke", "brief": "platform smoke", "folder": folder})
    info = json.loads(opened["result"]["content"][0]["text"])
    code = ("canvas.shapes({ shapes: [{ id: 'smoke-box', kind: 'rect', at: [10, 10], "
            "box: [120, 80], label: 'Smoke' }] }); "
            "return [canvas.element('smoke-box').kind, canvas.ids().length]")
    result = call("script", {"id": info["id"], "revision": info["revision"],
                             "code": code, "on_error": "rollback"})
    text = result["result"]["content"][0]["text"]
except Exception as error:
    text = f"helper-error: {error}"
open(out, "w", encoding="utf-8").write(text)
PY
        fi
        kill "$SERVICE_PID" 2>/dev/null
        wait "$SERVICE_PID" 2>/dev/null
        SERVICE_PID=""
        [ "$READY" -eq 1 ]
    }
    # CRTALO_SCRIPT=0 is explicit: an ambient CRTALO_SCRIPT=1 in the
    # launcher environment must not turn the off service on.
    if fetch_and_eval "$SCRATCH/tools-noscript.json" "$SCRATCH/eval-off.txt" CRTALO_SCRIPT=0 \
        && fetch_and_eval "$SCRATCH/tools-script.json" "$SCRATCH/eval-on.txt" CRTALO_SCRIPT=1 CRTALO_SCRIPT_ENGINE=rust; then
        PARITY=$(python3 - "$SCRATCH/tools-noscript.json" "$SCRATCH/tools-script.json" <<'PY' 2>/dev/null || echo "parse-error"
import json, sys
def tools(path):
    data = json.load(open(path, encoding="utf-8"))
    return {t["name"]: t.get("inputSchema") for t in data["result"]["tools"]}
off = tools(sys.argv[1])
on = tools(sys.argv[2])
problems = []
if "script" in off:
    problems.append("script tool present with CRTALO_SCRIPT=0")
if "script" not in on:
    problems.append("script tool missing with CRTALO_SCRIPT=1")
extra = sorted(set(on) - set(off) - {"script"})
missing = sorted(set(off) - set(on))
if extra:
    problems.append(f"unexpected extra tools with script on: {extra}")
if missing:
    problems.append(f"tools lost with script on: {missing}")
changed = sorted(k for k in set(off) & set(on) if off[k] != on[k])
if changed:
    problems.append(f"input schemas changed: {changed}")
print("PROBLEMS: " + "; ".join(problems) if problems else f"off={len(off)} on={len(on)} schemas-identical")
PY
)
        case "$PARITY" in
            "off="*) ok "service tools/list + script fallback parity" "$PARITY" ;;
            *) bad "service tools/list + script fallback parity" "$PARITY" ;;
        esac
        EVAL=$(python3 - "$SCRATCH/eval-off.txt" "$SCRATCH/eval-on.txt" <<'PY' 2>/dev/null || echo "parse-error"
import json, sys
off = open(sys.argv[1], encoding="utf-8").read().strip()
problems = []
if off != "Unknown tool":
    problems.append(f"off script call answered {off[:80]!r}, expected 'Unknown tool'")
try:
    on = json.load(open(sys.argv[2], encoding="utf-8"))
except Exception as error:
    problems.append(f"on script result is not JSON: {error}")
else:
    if on.get("ok") is not True:
        problems.append(f"script run not ok: {on!r}")
    if on.get("engine") != "rust":
        problems.append(f"script engine is {on.get('engine')!r}, expected 'rust'")
    if on.get("value") != ["rect", 1]:
        problems.append(f"script value is {on.get('value')!r}, expected ['rect', 1]")
print("PROBLEMS: " + "; ".join(problems) if problems else "rust-engine evaluation returned ['rect', 1]; off service refused the call")
PY
)
        case "$EVAL" in
            "rust-engine"*) ok "script evaluation (Rust engine) + off fallback" "$EVAL" ;;
            *) bad "script evaluation (Rust engine) + off fallback" "$EVAL" ;;
        esac
    else
        bad "service tools/list + script fallback parity" \
            "isolated service did not answer tools/list (see $SCRATCH/logs/service-*.log)"
        bad "script evaluation (Rust engine) + off fallback" \
            "isolated service did not answer tools/list (see $SCRATCH/logs/service-*.log)"
    fi
else
    skip "service tools/list + script fallback parity" "needs python3 and curl"
    skip "script evaluation (Rust engine) + off fallback" "needs python3 and curl"
fi

echo "== $PASS passed, $FAIL failed, $SKIP skipped"
[ "$FAIL" -eq 0 ]
