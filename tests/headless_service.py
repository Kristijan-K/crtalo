"""Opt-in end-to-end loopback test; no user documents or model calls.

Run after `cargo build --locked`: python3 tests/headless_service.py [binary]
Requires headless Rune rendering, ffmpeg and ffprobe.
"""
import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request


def main():
    with tempfile.TemporaryDirectory(prefix="opendraw-test-") as temp:
        root = pathlib.Path(temp)
        token = "c" * 64  # Disposable test credential, never the user's token.
        token_file = root / "token"
        token_file.write_text(token)
        token_file.chmod(0o600)
        fake = root / "opencode"
        fake.write_text("#!/bin/sh\ntouch '" + str(root / "unexpected-model-call") + "'\nexit 1\n")
        fake.chmod(0o700)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        base = f"http://127.0.0.1:{port}"
        env = os.environ.copy()
        env.pop("DISPLAY", None)
        env.pop("WAYLAND_DISPLAY", None)
        env["PATH"] = str(root) + os.pathsep + env.get("PATH", "")
        binary = sys.argv[1] if len(sys.argv) > 1 else "./target/debug/opendraw"
        process = subprocess.Popen(
            [binary, "--serve", "--port", str(port), "--token-file", str(token_file),
             "--data-dir", str(root / "jobs")],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
        )

        def request(path, data=None, authenticated=True, origin=None):
            headers = {"Authorization": "Bearer " + token} if authenticated else {}
            if origin:
                headers["Origin"] = origin
            if data is not None:
                headers["Content-Type"] = "application/json"
            req = urllib.request.Request(
                base + path, data=None if data is None else json.dumps(data).encode(),
                headers=headers,
            )
            with urllib.request.urlopen(req, timeout=10) as response:
                return response.status, response.read()

        def rpc(method, params=None):
            body = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}
            return json.loads(request("/mcp", body)[1])["result"]

        def wait_for_job(job_id):
            for _ in range(240):
                status = json.loads(request("/v1/jobs/" + job_id)[1])
                if status["status"] in ("succeeded", "failed"):
                    return status
                time.sleep(0.5)
            raise AssertionError("job timed out")

        try:
            for _ in range(40):
                try:
                    info = rpc("initialize", {"protocolVersion": "2025-03-26"})
                    assert info["serverInfo"]["name"] == "opendraw-headless"
                    break
                except (OSError, urllib.error.URLError):
                    time.sleep(0.1)
            for authenticated, origin in [(False, None), (True, "https://evil.example")]:
                try:
                    request("/v1/jobs/123", authenticated=authenticated, origin=origin)
                    raise AssertionError("untrusted request succeeded")
                except urllib.error.HTTPError as error:
                    assert error.code == 401
            tools = rpc("tools/list")["tools"]
            assert {tool["name"] for tool in tools} == {"create_drawing", "get_drawing"}
            plan = {
                "title": "Headless integration",
                "elements": [
                    {"id": "box", "kind": "rect", "x": 100, "y": 100,
                     "w": 220, "h": 90, "label": "Start"},
                    {"id": "ink", "kind": "freehand", "x": 400, "y": 160,
                     "w": 400, "h": 200,
                     "points": [[0, 0], [80, 50], [150, 10], [250, 140], [400, 200]],
                     "style": {"stroke": "#ff0000", "stroke_width": 6, "fill": "transparent"}},
                ],
            }
            reply = rpc("tools/call", {"name": "create_drawing", "arguments": {
                "plan": plan, "video": {"duration_seconds": 3, "show_tip": True},
            }})
            assert not reply.get("isError"), reply
            job_id = json.loads(reply["content"][0]["text"])["id"]
            status = wait_for_job(job_id)
            assert status["status"] == "succeeded", status
            saved = json.loads(pathlib.Path(status["document_path"]).read_text())
            assert [element["id"] for element in saved["elements"]] == ["box", "ink"]
            assert saved["elements"][1]["points"] == plan["elements"][1]["points"]
            png = request(status["png"])[1]
            assert png[:8] == b"\x89PNG\r\n\x1a\n"
            subprocess.check_call(["ffmpeg", "-v", "error", "-i", status["png_path"],
                                   "-frames:v", "1", "-f", "null", "-"])
            preview = rpc("tools/call", {"name": "get_drawing", "arguments": {
                "job_id": job_id, "include_preview": True,
            }})
            assert any(item["type"] == "image" for item in preview["content"])
            mp4 = pathlib.Path(status["mp4_path"])
            probe = json.loads(subprocess.check_output([
                "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
                "stream=codec_name,nb_frames,width,height", "-of", "json", str(mp4),
            ]))["streams"][0]
            assert probe["codec_name"] == "h264" and probe["nb_frames"] == "36", probe

            def red_pixels(seconds):
                pixels = subprocess.check_output([
                    "ffmpeg", "-v", "error", "-ss", str(seconds), "-i", str(mp4),
                    "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-",
                ])
                return sum(1 for i in range(0, len(pixels), 3)
                           if pixels[i] > 180 and pixels[i + 1] < 110 and pixels[i + 2] < 110)

            counts = [red_pixels(t) for t in (0.2, 2.0, 2.7)]
            assert counts[0] < counts[1] < counts[2], counts
            http_job = json.loads(request("/v1/jobs", {"plan": plan})[1])
            http_status = wait_for_job(http_job["id"])
            assert http_status["status"] == "succeeded", http_status
            assert not (root / "unexpected-model-call").exists()
            print("PASS MCP + HTTP, authentication, editable scene, PNG, H.264 and progressive strokes", counts)
        finally:
            process.terminate()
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
