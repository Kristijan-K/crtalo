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
# (SVG export), PNG export, and the headless MCP surface in three scripting
# modes: explicitly off (CRTALO_SCRIPT=0), explicitly on (CRTALO_SCRIPT=1,
# CRTALO_SCRIPT_ENGINE=rust) and default (both unset). In every mode tools/list
# offers only the `script` tool, a direct tool name is refused as script-only,
# and the script input schema is identical. Off, a script call is refused with
# the scripting-off reason; on and default, a crtalo.open run and a small script
# evaluation return ['rect', 1].
#
# Exit code 1 when any check failed. SKIP is reported, not hidden, when a
# helper (python3) or the fixture drawing is unavailable.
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

if command -v python3 >/dev/null 2>&1; then
    mkdir -p "$SCRATCH/service"
    chmod 700 "$SCRATCH/service"
    python3 - "$SCRATCH/service/token" <<'PY'
import pathlib, secrets, sys
path = pathlib.Path(sys.argv[1])
path.write_text(secrets.token_hex(32))
path.chmod(0o600)
PY
    RUN_N=0
    # Starts the isolated service in one scripting mode and asks it the questions
    # the checks need. Everything it answers is saved as JSON to $1. Modes:
    #   off      CRTALO_SCRIPT=0 (explicit, so an ambient value cannot turn it on)
    #   on       CRTALO_SCRIPT=1 and CRTALO_SCRIPT_ENGINE=rust (explicit)
    #   default  both unset: the shipped default, scripting on
    # Ambient CRTALO_SCRIPT and CRTALO_SCRIPT_ENGINE are always removed first.
    # The questions: tools/list; a direct tool call (get_state), which must be
    # refused; a service-level script run that calls crtalo.open, which answers
    # the scripting-off reason when off; and, once that opened a drawing, one
    # script evaluation against it. The helper and curl are bounded, so a hung
    # service cannot hang the kit.
    fetch_and_eval() {
        OUT=$1; MODE=$2
        RUN_N=$((RUN_N+1))
        PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
        case "$MODE" in
            off) MODE_ENV="CRTALO_SCRIPT=0" ;;
            on) MODE_ENV="CRTALO_SCRIPT=1 CRTALO_SCRIPT_ENGINE=rust" ;;
            *) MODE_ENV="" ;;
        esac
        # MODE_ENV is a list of NAME=value words, so it is left unquoted on purpose.
        # shellcheck disable=SC2086
        env -u CRTALO_SCRIPT -u CRTALO_SCRIPT_ENGINE $MODE_ENV "$BIN" --serve --token-file "$SCRATCH/service/token" \
            --port "$PORT" --data-dir "$SCRATCH/service-data" >"$SCRATCH/logs/service-$RUN_N.log" 2>&1 &
        SERVICE_PID=$!
        TOKEN=$(cat "$SCRATCH/service/token")
        READY=0
        python3 - "$PORT" "$TOKEN" "$SCRATCH/service-proj" "$OUT" "$MODE" <<'PY' && READY=1 || true
import json, os, sys, time, urllib.request
port, token, folder, out, mode = sys.argv[1:6]
os.makedirs(folder, exist_ok=True)
url = f"http://127.0.0.1:{port}/mcp"
def rpc(method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    request = urllib.request.Request(
        url, data=body,
        headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)["result"]
def answer(name, arguments):
    result = rpc("tools/call", {"name": name, "arguments": arguments})
    return {"isError": result.get("isError") is True, "text": result["content"][0]["text"]}
report = {"mode": mode}
try:
    tools = None
    for _ in range(50):
        try:
            tools = rpc("tools/list", {})["tools"]
            break
        except Exception:
            time.sleep(0.2)
    if tools is None:
        raise RuntimeError("the service did not answer tools/list")
    report["tools"] = {tool["name"]: tool.get("inputSchema") for tool in tools}
    report["direct"] = answer("get_state", {"id": "smoke"})
    report["open"] = answer("script", {
        "code": "return crtalo.open({title: 'Smoke', brief: 'platform smoke', folder: " + json.dumps(folder) + "})"})
    if not report["open"]["isError"]:
        opened = json.loads(report["open"]["text"])["value"]
        code = ("canvas.shapes({ shapes: [{ id: 'smoke-box', kind: 'rect', at: [10, 10], "
                "box: [120, 80], label: 'Smoke' }] }); "
                "return [canvas.element('smoke-box').kind, canvas.ids().length]")
        report["eval"] = answer("script", {"id": opened["id"], "revision": opened["revision"],
                                           "code": code, "on_error": "rollback"})
except Exception as error:
    report["helper_error"] = str(error)
open(out, "w", encoding="utf-8").write(json.dumps(report))
PY
        kill "$SERVICE_PID" 2>/dev/null
        wait "$SERVICE_PID" 2>/dev/null
        SERVICE_PID=""
        [ "$READY" -eq 1 ]
    }
    # Every mode runs even when one fails: the checker names what each one answered.
    fetch_and_eval "$SCRATCH/run-off.json" off || true
    fetch_and_eval "$SCRATCH/run-on.json" on || true
    fetch_and_eval "$SCRATCH/run-default.json" default || true
    CHECK=$(python3 - "$SCRATCH/run-off.json" "$SCRATCH/run-on.json" "$SCRATCH/run-default.json" <<'PY' 2>/dev/null || echo "parse-error"
import json, sys
modes = ["off", "on", "default"]
problems = []
schemas = {}
engines = {}
for mode, path in zip(modes, sys.argv[1:4]):
    report = json.load(open(path, encoding="utf-8"))
    if "helper_error" in report:
        problems.append(f"{mode}: helper-error: {report['helper_error']}")
        continue
    listed = sorted(report["tools"])
    if listed != ["script"]:
        problems.append(f"{mode}: tools/list answered {listed}, expected only 'script'")
    schemas[mode] = json.dumps(report["tools"].get("script"), sort_keys=True)
    direct = report["direct"]
    if not (direct["isError"] and direct["text"].startswith("Crtalo is script-only") and "get_state" in direct["text"]):
        problems.append(f"{mode}: a direct get_state call answered {direct['text'][:90]!r}, expected the script-only refusal")
    opened = report["open"]
    if mode == "off":
        if not (opened["isError"] and "turned off" in opened["text"] and "CRTALO_SCRIPT" in opened["text"]):
            problems.append(f"off: script call answered {opened['text'][:90]!r}, expected the scripting-off reason")
        continue
    if opened["isError"]:
        problems.append(f"{mode}: crtalo.open run failed: {opened['text'][:90]!r}")
        continue
    try:
        answer = json.loads(report["eval"]["text"])
    except (KeyError, ValueError):
        problems.append(f"{mode}: script evaluation did not answer JSON")
        continue
    engine = answer.get("engine")
    engines[mode] = engine
    if answer.get("ok") is not True:
        problems.append(f"{mode}: script run not ok: {str(answer.get('error'))[:90]!r}")
    if mode == "on" and engine != "rust":
        problems.append(f"on: script engine is {engine!r}, expected 'rust'")
    if mode == "default" and engine not in ("ts", "rust"):
        problems.append(f"default: script engine is {engine!r}, expected 'ts' or 'rust'")
    if answer.get("value") != ["rect", 1]:
        problems.append(f"{mode}: script value is {answer.get('value')!r}, expected ['rect', 1]")
if len(set(schemas.values())) > 1:
    problems.append("the script input schema differs between modes")
if problems:
    print("PROBLEMS: " + "; ".join(problems))
else:
    print(f"off: refused with the scripting-off reason; on ({engines['on']}) and default ({engines['default']}): "
          "crtalo.open and script returned ['rect', 1]; only 'script' listed and direct names refused in all three")
PY
)
    case "$CHECK" in
        "PROBLEMS: "*) bad "service script surface (off, on, default)" "$CHECK" ;;
        parse-error) bad "service script surface (off, on, default)" "could not read the saved answers in $SCRATCH" ;;
        *) ok "service script surface (off, on, default)" "$CHECK" ;;
    esac
else
    skip "service script surface (off, on, default)" "needs python3; not run"
fi

echo "== $PASS passed, $FAIL failed, $SKIP skipped"
[ "$FAIL" -eq 0 ]
