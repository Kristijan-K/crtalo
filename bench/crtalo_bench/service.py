"""Isolated headless service + MCP client + call-sequence runner.

Every run gets its own scratch root: its own token file, data dir, XDG
folders, HOME and project folders, on a free port. The user's installed
service, token and drawings are never touched. A fake ``opencode`` shim is
put first on PATH: if anything tries to call a model it touches a marker
file and exits 1, and the runner reports that (model spend must be opt-in
and visible; see quality.py).
"""
import base64
import json
import os
import pathlib
import re
import socket
import subprocess
import time
import urllib.error
import urllib.request

from . import images

VIDEO_FORMATS = {"mp4", "gif"}
# A script that makes a video or GIF export (the bench skips those with --skip-video).
VIDEO_EXPORT = re.compile(r"format\s*:\s*['\"](mp4|gif)['\"]")
EDIT_TOOLS = {"draw", "fill", "letter", "shapes", "diagram", "revise", "place",
              "edit_content", "picture", "layout_align", "tidy", "pins", "callouts",
              "chart_edit", "timeline_edit"}
PLACEHOLDERS = ("$drawing", "$revision", "$job", "$folder", "$image")


def free_port():
    while True:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        if port != 7332:
            return port


def default_binary(explicit=None):
    if explicit:
        return explicit
    import shutil
    found = shutil.which("crtalo")
    if found:
        return found
    return "./target/debug/crtalo"


_TOKEN = re.compile(r"\$[A-Za-z_][A-Za-z0-9_]*")


def substitute(value, ctx):
    """Replace $placeholders in strings (in arguments and in script programs); a string that is only
    $revision becomes the live integer. Each token is looked up whole, so $workspace_1 is never
    read as $workspace followed by _1. A token the context does not know is left as written."""
    if isinstance(value, str):
        if value == "$revision":
            return ctx.get("revision", 0)

        def known(match):
            name = match.group(0)[1:]
            found = ctx.get(name)
            return match.group(0) if found is None else str(found)

        return _TOKEN.sub(known, value)
    if isinstance(value, list):
        return [substitute(v, ctx) for v in value]
    if isinstance(value, dict):
        return {k: substitute(v, ctx) for k, v in value.items()}
    return value


def _collect_warnings(value, out):
    if isinstance(value, dict):
        for key, item in value.items():
            if key == "warnings" and isinstance(item, list):
                for w in item:
                    out.append(w if isinstance(w, str) else json.dumps(w, sort_keys=True))
            else:
                _collect_warnings(item, out)
    elif isinstance(value, list):
        for item in value:
            _collect_warnings(item, out)


# Every drawing change is a `script` program, the one tool the server lists: a drawing tool is
# canvas.<tool>(args) in a drawing run (its id and revision on the call), and a service action is
# crtalo.<fn>(args) in a service-level run. Tool.tool() sends a direct-style call that way and answers in
# the shape a direct call had, so the fixtures, perf and quality runs read the same results.
SCRIPT_FUNCTIONS = {
    "canvas_open": "open", "import_copy": "import_copy", "list": "list", "export": "export",
    "wait": "wait", "stamps": "stamps", "stamp_add": "stamp_add", "open_in_editor": "open_in_editor",
    "create_drawing": "create_drawing", "get_drawing": "job", "apply_preview": "preview.apply",
}
# A read names the revision its drawing last answered with; an edit names its own, so a call that
# leaves it out is still refused (the way a direct call was).
READ_ONLY = {"get_state", "look", "inspect", "finish"}


def script_params(name, arguments, revisions):
    """The `script` arguments for one direct-style call."""
    arguments = dict(arguments)
    if name in SCRIPT_FUNCTIONS:
        return {"code": f"return crtalo.{SCRIPT_FUNCTIONS[name]}({json.dumps(arguments)})"}
    params = {}
    for key in ("id", "revision"):
        if key in arguments:
            params[key] = arguments.pop(key)
    if "id" in params and "revision" not in params and name in READ_ONLY:
        params["revision"] = revisions.get(params["id"], 0)
    params["code"] = f"return canvas.{name}({json.dumps(arguments)})"
    return params


def script_answer(raw, params, revisions):
    """A direct-style answer from a script answer: the value, or the refusal a direct call would give."""
    reply = json.loads(((raw.get("content") or [{}])[0].get("text")) or "{}")
    pictures = [block for block in (raw.get("content") or [])[1:] if block.get("type") == "image"]
    if "ok" not in reply:
        # The service refused the call before its program ran: its own answer passes through.
        return reply, raw
    if reply.get("ok") is True:
        value = reply.get("value")
        png_path = value.get("png_path") if isinstance(value, dict) else None
        if not pictures and png_path and os.path.exists(png_path):
            with open(png_path, "rb") as handle:
                pictures.append({"type": "image", "mimeType": "image/png",
                                 "data": base64.b64encode(handle.read()).decode()})
        if isinstance(value, dict) and "id" in value and "revision" in value:
            revisions[value["id"]] = value["revision"]
        if "id" in params and "revision" in reply:
            revisions[params["id"]] = reply["revision"]
        return value, {"content": [{"type": "text", "text": json.dumps(value)}] + pictures}
    message = reply.get("error")
    if isinstance(message, dict):
        message = message.get("message")
    if not message:
        message = next((item.get("error") for item in reply.get("caught_errors", []) if item.get("error")), None)
    return ({"error": message} if message else reply), {
        "isError": True, "content": [{"type": "text", "text": json.dumps({"error": message} if message else reply)}]}


class Service:
    """One isolated `crtalo --serve` process and its MCP client."""

    def __init__(self, binary, root, script_engine=None, script=True):
        self.binary = binary
        self.root = pathlib.Path(root)
        self._revisions = {}
        self.root.mkdir(parents=True, exist_ok=True)
        self.port = free_port()
        self.url = f"http://127.0.0.1:{self.port}/mcp"
        self.token = "b" * 64  # disposable per-root credential, never the user's
        self.token_file = self.root / "token"
        self.token_file.write_text(self.token)
        self.token_file.chmod(0o600)
        self.data_dir = self.root / "jobs"
        self.model_marker = self.root / "unexpected-model-call"
        self._next_id = 1
        self.script_engine = script_engine
        self.script = script
        self.proc = None
        self.server_info = {}
        self._setup_env()
        self._setup_fake_opencode()

    def _setup_env(self):
        env = os.environ.copy()
        for name in ("DISPLAY", "WAYLAND_DISPLAY"):
            env.pop(name, None)
        home = self.root / "home"
        home.mkdir(parents=True, exist_ok=True)
        env["HOME"] = str(home)
        for name in ("XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"):
            env[name] = str(self.root / name.lower())
        fakebin = self.root / "fakebin"
        fakebin.mkdir(parents=True, exist_ok=True)
        env["PATH"] = str(fakebin) + os.pathsep + env.get("PATH", "")
        # Scripting is on by default now, so the runs that mean "scripting off" say so explicitly.
        env["CRTALO_SCRIPT"] = "1" if self.script else "0"
        # The server lists only `script`; the retired CRTALO_MCP_PROFILE choice is not passed on.
        env.pop("CRTALO_MCP_PROFILE", None)
        if self.script_engine:
            env["CRTALO_SCRIPT_ENGINE"] = self.script_engine
        self.env = env

    def _setup_fake_opencode(self):
        fakebin = self.root / "fakebin"
        shim = fakebin / "opencode"
        shim.write_text("#!/bin/sh\ntouch '" + str(self.model_marker) + "'\necho 'benchmark: model calls are opt-in' >&2\nexit 1\n")
        shim.chmod(0o700)

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *exc):
        self.stop()

    def start(self):
        self.proc = subprocess.Popen(
            [self.binary, "--serve", "--port", str(self.port),
             "--token-file", str(self.token_file), "--data-dir", str(self.data_dir)],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=self.env)
        deadline = time.time() + 30
        last = None
        while time.time() < deadline:
            if self.proc.poll() is not None:
                err = self.proc.stderr.read().decode("utf-8", "replace")[-2000:] if self.proc.stderr else ""
                raise RuntimeError(f"service exited early ({self.proc.returncode}): {err}")
            try:
                self.server_info = self.rpc("initialize", {
                    "protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "crtalo-bench", "version": "1"}})
                return self
            except Exception as exc:  # not up yet
                last = exc
                time.sleep(0.1)
        raise RuntimeError(f"service did not answer at {self.url}: {last}")

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        self.proc = None

    def request(self, path, data=None):
        headers = {"Authorization": "Bearer " + self.token}
        body = None
        if data is not None:
            headers["Content-Type"] = "application/json"
            body = json.dumps(data).encode()
        req = urllib.request.Request("http://127.0.0.1:%d%s" % (self.port, path), data=body, headers=headers)
        with urllib.request.urlopen(req, timeout=120) as resp:
            return resp.status, resp.read()

    def rpc(self, method, params=None):
        body = {"jsonrpc": "2.0", "id": self._next_id, "method": method, "params": params or {}}
        self._next_id += 1
        _status, raw = self.request("/mcp", body)
        value = json.loads(raw)
        if "error" in value:
            raise RuntimeError(f"{method}: {value['error']}")
        return value.get("result") or {}

    def tool(self, name, arguments):
        """One direct-style call, sent as a script program. Returns (parsed, raw_result, is_error, seconds,
        has_image, image_bytes), the shape a direct call had. A call to `script` itself is sent as it is."""
        started = time.time()
        if name == "script":
            result = self.rpc("tools/call", {"name": name, "arguments": arguments})
        else:
            params = script_params(name, arguments, self._revisions)
            raw = self.rpc("tools/call", {"name": "script", "arguments": params})
            _value, result = script_answer(raw, params, self._revisions)
        seconds = time.time() - started
        is_error = bool(result.get("isError"))
        text = ""
        for block in result.get("content") or []:
            if block.get("type") == "text":
                text = block.get("text") or ""
                break
        parsed = None
        try:
            parsed = json.loads(text) if text else None
        except json.JSONDecodeError:
            parsed = {"text": text}
        has_image = any(b.get("type") == "image" for b in (result.get("content") or []))
        image_bytes = sum(len(b.get("data") or "") for b in (result.get("content") or []) if b.get("type") == "image")
        return parsed, result, is_error, seconds, has_image, image_bytes

    def tool_names(self):
        return {t["name"] for t in self.rpc("tools/list").get("tools") or []}


def make_context(folder, image_path=None):
    folder = pathlib.Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    ctx = {"folder": str(folder), "revision": 0, "drawing": None, "job": None,
           "image": str(image_path) if image_path else None, "document_path": None}
    return ctx


def _update_ctx(ctx, tool, parsed):
    if not isinstance(parsed, dict):
        return
    if tool in ("canvas_open", "create_drawing") and parsed.get("id"):
        ctx["drawing"] = parsed["id"]
        if tool == "create_drawing":
            ctx["job"] = parsed["id"]
    if isinstance(parsed.get("revision"), int):
        ctx["revision"] = parsed["revision"]
    if parsed.get("document_path"):
        ctx["document_path"] = parsed["document_path"]
    export = parsed.get("export")
    if isinstance(export, dict) and export.get("path"):
        ctx["document_path"] = ctx.get("document_path")


def script_code(arguments):
    """The program of a script call as one string. Shipped examples write `code` as a list of
    lines (joined with newlines here, as an agent sends a string); a string is sent as it is."""
    code = arguments.get("code")
    if isinstance(code, list):
        return "\n".join(str(line) for line in code)
    return code


def _record_export(exports, fmt, export, status):
    """One export entry from an export answer's `export` object (path, format, status)."""
    path = export.get("path")
    entry = {"format": fmt or export.get("format"), "path": path,
             "status": status, "exists": False, "size": 0}
    if path and pathlib.Path(path).exists():
        entry["exists"] = True
        entry["size"] = pathlib.Path(path).stat().st_size
        if entry["format"] == "png":
            entry["is_png"] = images.is_png(pathlib.Path(path))
    exports.append(entry)
    return entry


def _script_value_update(ctx, code, value):
    """What a service-level script answer hands on to later calls: the id and revision of a drawing it
    opened or created, the revision a finished background job left (`value.result.revision`), the
    revision a workspace commit left, and the id of a workspace it began (`$workspace`, and
    `$workspace_N` for the Nth one begun in the example)."""
    if not isinstance(value, dict):
        return
    if ("crtalo.open(" in code or "crtalo.create_drawing(" in code) and isinstance(value.get("id"), str):
        ctx["drawing"] = value["id"]
        if "crtalo.create_drawing(" in code:
            ctx["job"] = value["id"]
    if isinstance(value.get("revision"), int) and isinstance(value.get("id"), str):
        ctx["revision"] = value["revision"]
    result = value.get("result")
    if value.get("status") == "succeeded" and isinstance(result, dict) and isinstance(result.get("revision"), int):
        ctx["revision"] = result["revision"]
    if "crtalo.workspace.begin(" in code and isinstance(value.get("workspace"), str):
        ctx["workspace"] = value["workspace"]
        ctx["workspaces_begun"] = ctx.get("workspaces_begun", 0) + 1
        ctx["workspace_%d" % ctx["workspaces_begun"]] = value["workspace"]
    if isinstance(value.get("document_path"), str):
        ctx["document_path"] = value["document_path"]


def run_sequence(service, calls, ctx, skip_video=False, wait_timeout=180.0, keep_images=False, expected_failures=None):
    """Replay example/fixture calls, substituting placeholders from ctx.

    Returns a record: {calls:[{index,tool,note,ok,seconds,result,error,skipped,
    has_image}], meta:{...}, document, document_path, exports:[...]}.
    Image content from `look` is summarised, not stored (unless keep_images).
    A running job (a video export, `wait` on a job, create_drawing) is polled until it settles or times
    out: a direct `wait` tool call, or a service-level `crtalo.wait` for a script answer.
    """
    records = []
    warnings = []
    exports = []
    expected = set(expected_failures or [])
    started_all = time.time()
    for index, call in enumerate(calls or []):
        tool = call.get("tool")
        note = call.get("note")
        raw_args = call.get("arguments") or {}
        code = (script_code(raw_args) or "") if tool == "script" else None
        # A resume or cancel call has no program: its arguments go as they are, without a code field.
        if tool == "script" and "code" in raw_args:
            raw_args = dict(raw_args, code=code)
        rec = {"index": index, "tool": tool, "note": note, "ok": True,
               "seconds": 0.0, "result": None, "error": None, "skipped": False,
               "has_image": False, "images": 0}
        fmt = raw_args.get("format") if tool == "export" else None
        video = tool == "script" and bool(VIDEO_EXPORT.search(code or ""))
        after_video = tool == "script" and bool(ctx.get("video_skipped")) and "crtalo.wait(" in (code or "")
        if skip_video and (fmt in VIDEO_FORMATS or video or after_video):
            if video:
                ctx["video_skipped"] = True
            rec["skipped"] = True
            rec["result"] = {"skipped": "video export skipped by --skip-video"}
            records.append(rec)
            continue
        args = substitute(raw_args, ctx)
        try:
            parsed, raw, is_error, seconds, has_image, image_bytes = service.tool(tool, args)
            rec["seconds"] = round(seconds, 4)
            rec["has_image"] = has_image
            rec["images"] = sum(1 for b in (raw.get("content") or []) if b.get("type") == "image")
            if keep_images:
                rec["image_bytes"] = image_bytes
            if is_error:
                rec["ok"] = False
                rec["error"] = parsed
                if index in expected:
                    # A declared failure (for example a script checkpoint that
                    # keeps the elements it drew) still advances the drawing revision:
                    # take it from the error answer so the next call in the
                    # sequence uses the current revision, not a stale one.
                    rec["expected_failure"] = True
                    _update_ctx(ctx, tool, parsed)
            else:
                rec["result"] = parsed
                _update_ctx(ctx, tool, parsed)
                _collect_warnings(parsed, warnings)
                if tool == "export" and isinstance(parsed, dict):
                    rec["export"] = _record_export(exports, fmt, parsed.get("export") or {},
                                                   parsed.get("status"))
                if tool == "script" and isinstance(parsed, dict):
                    # A paused run answers waiting, with the run id that a later resume call sends back ($run).
                    if parsed.get("status") == "waiting" and isinstance(parsed.get("run"), str):
                        ctx["run"] = parsed["run"]
                    value = parsed.get("value")
                    _script_value_update(ctx, code, value)
                    if isinstance(value, dict) and isinstance(value.get("export"), dict):
                        rec["export"] = _record_export(exports, value["export"].get("format"),
                                                       value["export"], value.get("status"))
                    if "crtalo.wait(" in code and isinstance(value, dict) and value.get("status") == "running":
                        # A program that waits for a job is sent again, as its own call, until the job settles.
                        deadline = time.time() + wait_timeout
                        polls = 0
                        while time.time() < deadline and isinstance(value, dict) and value.get("status") == "running":
                            parsed, raw, is_error, seconds, _h, _b = service.tool("script", args)
                            rec["seconds"] += round(seconds, 4)
                            polls += 1
                            if is_error:
                                rec["ok"] = False
                                rec["error"] = parsed
                                break
                            if not isinstance(parsed, dict):
                                break
                            value = parsed.get("value")
                        rec["wait_polls"] = polls
                        rec["result"] = parsed
                        if isinstance(value, dict) and value.get("status") == "failed":
                            rec["ok"] = False
                            rec["error"] = value.get("error") or value
                        if isinstance(value, dict) and isinstance(value.get("result"), dict) and isinstance(value["result"].get("export"), dict):
                            final = value["result"]["export"]
                            pending = [e for e in exports if e.get("path") is None]
                            if pending:
                                entry = pending[-1]
                                entry["path"] = final.get("path")
                                entry["status"] = value.get("status")
                                entry["exists"] = bool(final.get("path") and pathlib.Path(final["path"]).exists())
                                if entry["exists"]:
                                    entry["size"] = pathlib.Path(final["path"]).stat().st_size
                                    if entry["format"] == "png":
                                        entry["is_png"] = images.is_png(pathlib.Path(final["path"]))
                # Poll a running job (video export, create_drawing) to settling.
                if tool in ("wait", "export") and isinstance(parsed, dict) and parsed.get("status") == "running":
                    job_id = args.get("id") or ctx.get("drawing") or ctx.get("job")
                    deadline = time.time() + wait_timeout
                    polls = 0
                    last = parsed
                    while time.time() < deadline and last.get("status") == "running":
                        p2, _r, e2, s2, _h, _b = service.tool("wait", {"id": job_id, "seconds": 20})
                        rec["seconds"] += round(s2, 4)
                        polls += 1
                        if e2 or not isinstance(p2, dict):
                            break
                        last = p2
                        _collect_warnings(p2, warnings)
                    rec["result"] = last
                    rec["wait_polls"] = polls
                    if last.get("status") == "failed":
                        rec["ok"] = False
                        rec["error"] = last.get("error") or last
                    if tool == "export" and isinstance(last.get("export"), dict):
                        path = last["export"].get("path")
                        for entry in exports:
                            if entry["path"] in (None, path):
                                entry["path"] = path
                                entry["status"] = last.get("status")
                                if path and pathlib.Path(path).exists():
                                    entry["exists"] = True
                                    entry["size"] = pathlib.Path(path).stat().st_size
                                    if entry["format"] == "png":
                                        entry["is_png"] = images.is_png(pathlib.Path(path))
                if tool == "wait" and isinstance(parsed, dict) and parsed.get("status") == "failed":
                    rec["ok"] = False
                    rec["error"] = parsed.get("error") or parsed
        except Exception as exc:
            rec["ok"] = False
            rec["error"] = str(exc)
        records.append(rec)
    document = None
    if ctx.get("document_path") and pathlib.Path(ctx["document_path"]).exists():
        try:
            document = json.loads(pathlib.Path(ctx["document_path"]).read_text())
        except Exception:
            document = None
    tool_counts = {}
    for r in records:
        if not r.get("skipped"):
            tool_counts[r["tool"]] = tool_counts.get(r["tool"], 0) + 1
    scripts = [r for r in records if r["tool"] == "script" and not r.get("skipped")]
    # Looks inside a script: each canvas.look answers one picture in the call's content.
    script_looks = sum(r.get("images", 0) for r in scripts)
    script_calls = 0
    for r in scripts:
        res = r.get("result") or {}
        if isinstance(res, dict) and isinstance(res.get("calls"), int):
            script_calls += res["calls"]
    document_bytes = 0
    if ctx.get("document_path") and pathlib.Path(ctx["document_path"]).exists():
        document_bytes = pathlib.Path(ctx["document_path"]).stat().st_size
    script_engines = []
    for r in records:
        if r["tool"] == "script":
            src = r.get("result") or r.get("error")
            if isinstance(src, dict) and isinstance(src.get("engine"), str):
                script_engines.append(src["engine"])
    meta = {
        "document_bytes": document_bytes,
        "script_engines": script_engines,
        "tool_counts": tool_counts,
        "tools": sum(tool_counts.values()),
        "looks": tool_counts.get("look", 0),
        "script_looks": script_looks,
        "scripts": len(scripts),
        "script_calls": script_calls,
        "warnings": warnings,
        "warning_count": len(warnings),
        "failed_calls": sum(1 for r in records if not r["ok"]),
        "seconds": round(time.time() - started_all, 4),
        "model_called": service.model_marker.exists(),
        "elements": len(document.get("elements") or []) if document else 0,
    }
    return {"calls": records, "meta": meta, "document": document,
            "document_path": ctx.get("document_path"), "exports": exports, "ctx": ctx}


def corrections(tool_sequence):
    """Edits after the first look = corrections (documented heuristic).

    `tool_sequence` is a list of tool names (strings) or transcript dicts.
    Script calls count as one edit each (their inner calls are not visible
    here unless the transcript expands them).
    """
    names = [t if isinstance(t, str) else t.get("tool") for t in tool_sequence]
    seen_look = False
    count = 0
    for name in names:
        if name == "look":
            seen_look = True
        elif seen_look and name in EDIT_TOOLS | {"script"}:
            count += 1
    return count
