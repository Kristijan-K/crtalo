"""Opt-in end-to-end loopback test; no user documents or model calls.

Run after `cargo build --locked`: python3 tests/headless_service.py [binary]
Requires headless Rune rendering, ffmpeg and ffprobe.
"""
import base64
import json
import os
import pathlib
import socket
import struct
import zlib
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request


def tiny_png():
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 2, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress((b"\x00" + b"\xff\x80\x00\xff" * 2) * 2)) + chunk(b"IEND", b""))


def stat_mode(path):
    return path.stat().st_mode


def main():
    temp_parent = "/tmp/opencode" if pathlib.Path("/tmp/opencode").is_dir() else None
    with tempfile.TemporaryDirectory(prefix="opendraw-test-", dir=temp_parent) as temp:
        root = pathlib.Path(temp)
        token = "c" * 64  # Disposable test credential, never the user's token.
        token_file = root / "token"
        token_file.write_text(token)
        token_file.chmod(0o600)
        fake = root / "opencode"
        fake.write_text("#!/bin/sh\ntouch '" + str(root / "unexpected-model-call") + "'\nexit 1\n")
        fake.chmod(0o700)
        while True:
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                port = sock.getsockname()[1]
            if port != 7332:
                break
        base = f"http://127.0.0.1:{port}"
        env = os.environ.copy()
        env.pop("DISPLAY", None)
        env.pop("WAYLAND_DISPLAY", None)
        env["PATH"] = str(root) + os.pathsep + env.get("PATH", "")
        for name in ("XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"):
            env[name] = str(root / name.lower())
        binary = sys.argv[1] if len(sys.argv) > 1 else "./target/debug/opendraw"
        def start_service():
            return subprocess.Popen(
                [binary, "--serve", "--port", str(port), "--token-file", str(token_file),
                 "--data-dir", str(root / "jobs")],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
            )
        process = start_service()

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
            assert {"canvas_open", "draw", "fill", "letter", "look", "revise", "place", "shapes", "finish", "wait", "export", "list", "open_in_editor", "create_drawing", "get_drawing"} <= {tool["name"] for tool in tools}
            assert all("annotations" in tool for tool in tools)
            assert len(rpc("prompts/list")["prompts"]) == 3
            assert "far" in rpc("resources/read", {"uri":"opendraw://guide/drawing"})["contents"][0]["text"]
            def tool(name, args, error=False):
                answer = rpc("tools/call", {"name": name, "arguments": args})
                assert bool(answer.get("isError")) == error, answer
                return json.loads(answer["content"][0]["text"]), answer

            opened, _ = tool("canvas_open", {"title":"Synthetic fox", "brief":"an orange fox", "theme":"light", "size":[1200,800]})
            drawing = opened["id"]
            assert opened["revision"] == 0 and drawing != "7332"
            drawn, _ = tool("draw", {"id":drawing, "revision":0, "stage":"contour", "group":"fox", "color":"#d87020", "strokes":[{"id":"tail", "points":[[100,200],[400,400],[700,200]]}]})
            assert drawn["revision"] == 1, drawn
            saved = json.loads(pathlib.Path(opened["document_path"]).read_text())
            assert saved["elements"][0]["id"] == "tail"
            assert saved["elements"][0]["x"] == 100 and saved["elements"][0]["w"] == 600
            seen, raw = tool("look", {"id":drawing,"grid":True})
            assert "world" in seen["shows"] and any(item["type"] == "image" for item in raw["content"])
            missing, _ = tool("draw", {"id":drawing,"strokes":[{"points":[[1,1],[2,2]]}]}, True)
            assert "revision is required" in str(missing)
            null_revision, _ = tool("draw", {"id":drawing,"revision":None,"strokes":[{"points":[[1,1],[2,2]]}]}, True)
            assert "revision is required" in str(null_revision)
            stale, _ = tool("draw", {"id":drawing,"revision":0,"strokes":[{"points":[[1,1],[2,2]]}]}, True)
            assert "revision" in str(stale)
            fractional, _ = tool("draw", {"id":drawing,"revision":1.9,"strokes":[{"points":[[1,1],[2,2]]}]}, True)
            assert "revision" in str(fractional)
            bad, _ = tool("draw", {"id":drawing,"revision":1,"strokez":[],"colro":"red"}, True)
            assert len(bad["problems"]) >= 2, bad
            assert tool("canvas_open", {"id":drawing})[0]["revision"] == 1
            assert any(row["id"] == drawing for row in tool("list", {"query":"fox"})[0]["drawings"])
            revised, _ = tool("revise", {"id":drawing,"revision":1,"move":[{"ids":["tail"],"by":[10,20]}]})
            assert revised["revision"] == 2
            placed, _ = tool("place", {"id":drawing,"revision":2,"image":base64.b64encode(tiny_png()).decode(),"at":[5,5]})
            assert placed["revision"] == 3
            image_file = root / "synthetic.png"
            image_file.write_bytes(tiny_png())
            placed_file, _ = tool("place", {"id":drawing,"revision":3,"image":{"path":str(image_file)},"at":[20,20],"element_id":"reference"})
            assert placed_file["revision"] == 4
            assert any(item["id"] == "reference" for item in json.loads(pathlib.Path(opened["document_path"]).read_text())["elements"])
            filled, _ = tool("fill", {"id":drawing,"revision":4,"region":"M200 220 L360 220 L300 350 Z","color":"#f08c00"})
            assert filled["revision"] == 5
            lettered, _ = tool("letter", {"id":drawing,"revision":5,"element_id":"caption","text":"A","at":[50,100],"size":24})
            assert lettered["revision"] == 6
            lettered_element = json.loads(pathlib.Path(opened["document_path"]).read_text())["elements"][-1]
            assert lettered_element["kind"] == "freehand" and lettered_element["source"]["text"] == "A"
            shaped, _ = tool("shapes", {"id":drawing,"revision":6,"shapes":[{"id":"box_a","kind":"rect","at":[700,100],"box":[120,80]}]})
            assert shaped["revision"] == 7
            tool("open_in_editor", {"id":"../../outside"}, True)
            svg, _ = tool("export", {"id":drawing,"format":"svg"})
            assert svg["export"]["format"] == "svg", svg
            assert b"<svg" in pathlib.Path(svg["export"]["path"]).read_bytes()[:1000]
            live, _ = tool("canvas_open", {"live":True}, True)
            assert "window" in str(live).lower()
            tool("finish", {"id":drawing})
            preview, _ = tool("export", {"id":drawing,"format":"png","theme":"light"})
            assert pathlib.Path(preview["export"]["path"]).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
            info, raw = tool("wait", {"id":drawing,"seconds":1})
            assert info["status"] == "succeeded" and any(item["type"] == "image" for item in raw["content"])
            started, _ = tool("export", {"id":drawing,"format":"mp4","seconds":2})
            assert started["status"] == "running"
            for _ in range(120):
                exported, _ = tool("wait", {"id":drawing,"seconds":1})
                if exported["status"] != "running":
                    break
            assert exported["status"] == "succeeded" and pathlib.Path(exported["mp4_path"]).is_file(), exported
            video = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,nb_frames", "-of", "json", exported["mp4_path"]]))["streams"][0]
            assert video["codec_name"] == "h264" and video["nb_frames"] == "60", video
            assert stat_mode(pathlib.Path(opened["document_path"])) & 0o077 == 0
            process.terminate()
            process.wait(timeout=10)
            process = start_service()
            for _ in range(40):
                try:
                    assert rpc("initialize")["serverInfo"]["name"] == "opendraw-headless"
                    break
                except (OSError, urllib.error.URLError):
                    time.sleep(0.1)
            reopened, _ = tool("canvas_open", {"id":drawing})
            assert reopened["revision"] == 7 and reopened["title"] == "Synthetic fox", reopened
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
            bad_plan = json.loads(json.dumps(plan))
            bad_plan["elements"][1]["style"]["stroke_colr"] = "red"
            problems, _ = tool("create_drawing", {"plan":bad_plan}, True)
            assert "stroke_colr" in str(problems) and "did you mean" in str(problems)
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
            assert probe["codec_name"] == "h264" and probe["nb_frames"] == "90", probe

            def red_pixels(seconds, video):
                pixels = subprocess.check_output([
                    "ffmpeg", "-v", "error", "-ss", str(seconds), "-i", video,
                    "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-",
                ])
                return sum(1 for i in range(0, len(pixels), 3)
                           if pixels[i] > 180 and pixels[i + 1] < 110 and pixels[i + 2] < 110)

            # The pen's graphite point is drawn in the ink's own colour, so this video has no pen:
            # red pixels then count only the red ink, which must grow as the stroke is written.
            quiet = rpc("tools/call", {"name": "create_drawing", "arguments": {
                "plan": plan, "video": {"duration_seconds": 3, "show_tip": False},
            }})
            assert not quiet.get("isError"), quiet
            quiet_status = wait_for_job(json.loads(quiet["content"][0]["text"])["id"])
            assert quiet_status["status"] == "succeeded", quiet_status
            counts = [red_pixels(t, quiet_status["mp4_path"]) for t in (0.2, 2.0, 2.7)]
            assert counts[0] < counts[1] < counts[2], counts
            http_job = json.loads(request("/v1/jobs", {"plan": plan})[1])
            http_status = wait_for_job(http_job["id"])
            assert http_status["status"] == "succeeded", http_status
            assert not (root / "unexpected-model-call").exists()
            print("PASS staged MCP + legacy MCP/HTTP, persistence, revision, validation, security, PNG, H.264 and progressive strokes", counts)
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
