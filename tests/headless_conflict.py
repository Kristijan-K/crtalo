"""Isolated MCP regression: an editor save is never replaced by a headless call.

Run with: python3 tests/headless_conflict.py /path/to/opendraw
No model, display, or user documents are used.
"""
import hashlib
import json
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


def main():
    binary = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug/opendraw").resolve()
    with tempfile.TemporaryDirectory(prefix="opendraw-conflict-") as temporary:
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
            answer = rpc("tools/call", {"name": name, "arguments": args})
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
                return rpc("tools/call", {"name": "shapes", "arguments": {
                    "id": concurrent["id"], "revision": 0, "shapes": [
                        {"id": name, "kind": "rect", "at": [0, 0], "box": [40, 40]}]
                }}, target_port)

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
