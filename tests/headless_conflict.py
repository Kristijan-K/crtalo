"""Isolated MCP regression: an editor save is never replaced by a headless call.

Run with: python3 tests/headless_conflict.py /path/to/crtalo
No model, display, or user documents are used.
"""
import hashlib
import json
import re
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor


# Every drawing change is a `script` program: a drawing tool is canvas.<tool>(args) in a drawing run
# (its id and revision on the call), and a service action is crtalo.<fn>(args) in a service-level run.
# scripted() sends one call that way and answers in the shape a direct call had (the content text is
# JSON, isError says a refusal), so the checks read the same.
SERVICE_FUNCTIONS = {
    "canvas_open": "open", "import_copy": "import_copy", "list": "list", "export": "export",
    "wait": "wait", "stamps": "stamps", "stamp_add": "stamp_add", "open_in_editor": "open_in_editor",
    "create_drawing": "create_drawing", "get_drawing": "job", "apply_preview": "preview.apply",
}


# The last revision each drawing answered with, so a read (a drawing run that changes nothing) can
# name it: a drawing run always takes the revision.
_REVISIONS = {}
READ_ONLY = {"get_state", "look", "inspect", "finish"}


def _structured(message):
    """The JSON object a failed tool carried inside its message (a conflict's digest, for one), or None."""
    start, end = message.find("{"), message.rfind("}")
    if start == -1 or end <= start:
        return None
    try:
        value = json.loads(message[start:end + 1])
    except ValueError:
        return None
    return value if isinstance(value, dict) else None


def scripted(rpc, name, arguments):
    arguments = dict(arguments)
    params = {}
    if name in SERVICE_FUNCTIONS:
        code = f"return crtalo.{SERVICE_FUNCTIONS[name]}({json.dumps(arguments)})"
    else:
        for key in ("id", "revision"):
            if key in arguments:
                params[key] = arguments.pop(key)
        # A read (a drawing run that changes nothing) names the revision the drawing last answered with;
        # an edit must name its own, so a call that leaves it out is still refused.
        if "id" in params and "revision" not in params and name in READ_ONLY:
            params["revision"] = _REVISIONS.get(params["id"], 0)
        code = f"return canvas.{name}({json.dumps(arguments)})"
    params["code"] = code
    answer = rpc("tools/call", {"name": "script", "arguments": params})
    reply = json.loads(answer["content"][0]["text"])
    # A picture a program produced comes back as image content after the answer's text.
    pictures = [item for item in answer["content"][1:] if item.get("type") == "image"]
    if reply.get("ok") is True:
        value = reply["value"]
        # A job's picture: the value names the PNG file, and the direct call carried it as image content.
        png_path = value.get("png_path") if isinstance(value, dict) else None
        if not pictures and png_path and os.path.exists(png_path):
            pictures.append({"type": "image", "mimeType": "image/png", "data": base64.b64encode(
                pathlib.Path(png_path).read_bytes()).decode()})
        if isinstance(value, dict) and "id" in value and "revision" in value:
            _REVISIONS[value["id"]] = value["revision"]
        if "id" in params and "revision" in reply:
            _REVISIONS[params["id"]] = reply["revision"]
        return {"content": [{"type": "text", "text": json.dumps(value)}] + pictures}
    # The service refused the call before its program ran (a drawing's conflict, say): its own answer
    # is the structured error a direct call gave, and it passes through unchanged.
    if "ok" not in reply:
        return {"isError": True, "content": [{"type": "text", "text": json.dumps(reply)}]}
    # A refusal answers as a direct call did: the tool's own structured error when its message carries
    # one (a conflict's digest), else the message. The first caught error is the message of a program.
    message = reply.get("error")
    if isinstance(message, dict):
        message = message.get("message")
    if not message:
        message = next((item.get("error") for item in reply.get("caught_errors", []) if item.get("error")), None)
    body = (_structured(message) if message else None) or ({"error": message} if message else reply)
    # A conflict's answer names the digest the owner reviews: the script message carries it as 64 hex digits.
    digest = re.search(r"\b[0-9a-f]{64}\b", message or "")
    if digest and "conflict" in (message or "").lower():
        body = {"error": message, "external_digest": digest.group(0)}
    return {"isError": True, "content": [{"type": "text", "text": json.dumps(body)}]}


def main():
    binary = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug/crtalo").resolve()
    with tempfile.TemporaryDirectory(prefix="crtalo-conflict-") as temporary:
        root = pathlib.Path(temporary)
        token = "t" * 64
        token_file = root / "token"
        token_file.write_text(token)
        token_file.chmod(0o600)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = os.environ.copy()
        env.pop("DISPLAY", None)
        env.pop("WAYLAND_DISPLAY", None)
        for name in ("XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"):
            env[name] = str(root / name.lower())
        process = subprocess.Popen(
            [str(binary), "--serve", "--port", str(port), "--token-file", str(token_file),
             "--data-dir", str(root / "jobs")],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=env,
        )
        processes = [process]

        def rpc(method, params, target_port=port):
            body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
            request = urllib.request.Request(
                f"http://127.0.0.1:{target_port}/mcp", data=body,
                headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"},
            )
            with urllib.request.urlopen(request, timeout=5) as response:
                return json.load(response)["result"]

        def call(name, args, error=False):
            answer = scripted(rpc, name, args)
            assert bool(answer.get("isError")) == error, answer
            return json.loads(answer["content"][0]["text"])

        try:
            for attempt in range(100):
                try:
                    rpc("initialize", {"protocolVersion": "2025-03-26"})
                    break
                except (OSError, urllib.error.URLError):
                    if process.poll() is not None or attempt == 99:
                        raise
                    time.sleep(0.05)
            opened = call("canvas_open", {"title": "MCP conflict"})
            drawing = opened["id"]
            path = pathlib.Path(opened["document_path"])
            record = path.parent / "canvas.json"
            call("shapes", {"id": drawing, "revision": 0, "shapes": [
                {"id": "headless", "kind": "rect", "at": [0, 0], "box": [60, 40]}
            ]})
            old_file, old_record = path.read_bytes(), record.read_bytes()
            call("get_state", {"id": drawing})
            call("canvas_open", {"id": drawing})
            assert path.read_bytes() == old_file and record.read_bytes() == old_record
            file_doc = json.loads(old_file)
            editor_shape = dict(file_doc["elements"][0])
            editor_shape["id"] = "editor-change"
            file_doc["elements"].append(editor_shape)
            temp = path.with_suffix(".editor-tmp")
            temp.write_text(json.dumps(file_doc))
            os.replace(temp, path)  # Simulates the editor's atomic save, outside a headless call.
            edited = path.read_bytes()
            conflict = call("get_state", {"id": drawing}, error=True)
            assert "conflict" in str(conflict).lower()
            reviewed_digest = conflict["external_digest"]
            assert reviewed_digest == hashlib.sha256(edited).hexdigest()
            for name, args in [
                ("get_state", {"id": drawing}),
                ("canvas_open", {"id": drawing}),
                ("shapes", {"id": drawing, "revision": 1, "shapes": [
                    {"id": "not-written", "kind": "rect", "at": [0, 0], "box": [40, 40]}]}),
            ]:
                error = call(name, args, error=True)
                assert "conflict" in str(error).lower()
                assert error["external_digest"] == reviewed_digest
                assert path.read_bytes() == edited and record.read_bytes() == old_record
            # Approval is bound to the reviewed bytes: an A -> B change is refused with B's digest.
            changed = json.loads(edited)
            changed["meta"]["title"] = "Changed after review"
            temp.write_text(json.dumps(changed))
            os.replace(temp, path)
            changed_bytes = path.read_bytes()
            refused = call("canvas_open", {
                "id": drawing, "accept_external": True,
                "revision": 1, "external_digest": reviewed_digest,
            }, error=True)
            assert "fresh owner approval" in str(refused)
            assert refused["external_digest"] == hashlib.sha256(changed_bytes).hexdigest()
            assert path.read_bytes() == changed_bytes and record.read_bytes() == old_record
            accepted = call("canvas_open", {
                "id": drawing, "accept_external": True,
                "revision": 1, "external_digest": refused["external_digest"],
            })
            assert accepted["revision"] == 2 and path.read_bytes() == changed_bytes
            assert pathlib.Path(accepted["previous_record_backup"]).read_bytes() == old_record
            previous = json.loads(pathlib.Path(accepted["previous_document_backup"]).read_bytes())
            assert [element["id"] for element in previous["elements"]] == ["headless"]
            call("shapes", {"id": drawing, "revision": 1, "shapes": [
                {"id": "stale", "kind": "rect", "at": [0, 0], "box": [40, 40]}]}, error=True)
            call("shapes", {"id": drawing, "revision": 2, "shapes": [
                {"id": "after", "kind": "rect", "at": [0, 0], "box": [40, 40]}]})
            assert {e["id"] for e in json.loads(path.read_bytes())["elements"]} == {
                "headless", "editor-change", "after"
            }
            # Two independent service processes must not both commit revision zero.
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                other_port = sock.getsockname()[1]
            second = subprocess.Popen(
                [str(binary), "--serve", "--port", str(other_port), "--token-file", str(token_file),
                 "--data-dir", str(root / "jobs")],
                stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=env,
            )
            processes.append(second)
            for attempt in range(100):
                try:
                    rpc("initialize", {"protocolVersion": "2025-03-26"}, other_port)
                    break
                except (OSError, urllib.error.URLError):
                    if second.poll() is not None or attempt == 99:
                        raise
                    time.sleep(0.05)
            concurrent = call("canvas_open", {"title": "Cross-process race"})
            barrier = threading.Barrier(2)

            def edit(target_port, name):
                barrier.wait(timeout=5)
                return scripted(lambda method, params: rpc(method, params, target_port), "shapes", {
                    "id": concurrent["id"], "revision": 0, "shapes": [
                        {"id": name, "kind": "rect", "at": [0, 0], "box": [40, 40]}]
                })

            with ThreadPoolExecutor(max_workers=2) as pool:
                first = pool.submit(edit, port, "first")
                second_call = pool.submit(edit, other_port, "second")
                answers = [first.result(), second_call.result()]
            assert sum(not bool(answer.get("isError")) for answer in answers) == 1, answers
            doc = json.loads(pathlib.Path(concurrent["document_path"]).read_bytes())
            assert len(doc["elements"]) == 1
            assert call("get_state", {"id": concurrent["id"]})["revision"] == 1
            print("PASS MCP conflict, recovery, stale revision and cross-process race")
        finally:
            for process in processes:
                process.terminate()
            for process in processes:
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                stderr = process.stderr.read().decode()
                if stderr:
                    print("service stderr:", stderr[-2000:])


if __name__ == "__main__":
    main()
