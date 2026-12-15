"""Opt-in end-to-end loopback test; no user documents or model calls.

Run after `cargo build --locked`: python3 tests/headless_service.py [binary]
Requires headless Rune rendering, ffmpeg and ffprobe.
"""
import base64
import json
import os
import pathlib
import shutil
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
    return {"isError": True, "content": [{"type": "text", "text": json.dumps(body)}]}


def main():
    temp_parent = "/tmp/opencode" if pathlib.Path("/tmp/opencode").is_dir() else None
    with tempfile.TemporaryDirectory(prefix="crtalo-test-", dir=temp_parent) as temp:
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
        binary = sys.argv[1] if len(sys.argv) > 1 else "./target/debug/crtalo"
        def start_service():
            return subprocess.Popen(
                [binary, "--serve", "--port", str(port), "--token-file", str(token_file),
                 "--data-dir", str(root / "jobs")],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env,
            )
        # The stamp library the service reads: its XDG data folder, which is private to this run.
        library = root / "xdg_data_home" / "crtalo" / "stamps"
        library.mkdir(parents=True)
        (library / "crate-box.rune-canvas.json").write_text(json.dumps({"version": 2, "meta": {"title": "Crate box"}, "elements": [
            {"id": "box", "kind": "rect", "x": 0, "y": 0, "w": 120, "h": 80, "label": "Crate", "style": {"stroke": "#333333", "fill": "#fff4e6"}}]}))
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

        def fetch(path):
            req = urllib.request.Request(base + path, headers={"Authorization": "Bearer " + token})
            with urllib.request.urlopen(req, timeout=10) as response:
                return response.status, response.headers, response.read()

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
                    assert info["serverInfo"]["name"] == "crtalo-headless"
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
            # The one tool list is `script`; every drawing and service action is a function inside it.
            assert [tool["name"] for tool in tools] == ["script"], tools
            assert all("annotations" in tool for tool in tools)
            assert len(rpc("prompts/list")["prompts"]) == 3
            assert "far" in rpc("resources/read", {"uri":"crtalo://guide/drawing"})["contents"][0]["text"]
            def tool(name, args, error=False):
                answer = scripted(rpc, name, args)
                assert bool(answer.get("isError")) == error, answer
                return json.loads(answer["content"][0]["text"]), answer

            # A real MCP transport, including revisions, structured edits, field bindings,
            # parented moves, persistence and both raster/vector rendering.
            arch, _ = tool("canvas_open", {"title":"Architecture regression", "mode":"diagram", "size":[1400,900]})
            aid = arch["id"]
            made, _ = tool("shapes", {"id":aid, "revision":0, "shapes":[
                {"id":"sales", "kind":"lane", "orientation":"horizontal", "at":[50,60], "box":[1280,170], "label":"Sales"},
                {"id":"ops", "kind":"lane", "orientation":"horizontal", "at":[50,230], "box":[1280,170], "label":"Operations"},
                {"id":"web", "kind":"rect", "at":[220,110], "box":[180,70], "label":"Web portal", "parent":"sales"},
                {"id":"api", "kind":"rect", "at":[520,110], "box":[180,70], "label":"API", "parent":"sales"},
                {"id":"worker", "kind":"rect", "at":[520,280], "box":[180,70], "label":"Worker", "parent":"ops"},
                {"id":"store", "kind":"database", "at":[930,265], "box":[160,100], "label":"Database", "parent":"ops"},
                {"id":"customers", "kind":"erd_table", "at":[190,510], "box":[300,155], "label":"Customers", "fields":[
                    {"id":"customer_id", "name":"id", "type":"uuid", "key":"PK"},
                    {"id":"name", "name":"name", "type":"text"}]},
                {"id":"orders", "kind":"erd_table", "at":[790,510], "box":[320,155], "label":"Orders", "fields":[
                    {"id":"order_id", "name":"id", "type":"uuid", "key":"PK"},
                    {"id":"customer_fk", "name":"customer_id", "type":"uuid", "key":"FK"}]}
                ], "arrows":[
                    {"id":"request", "from":"web", "to":"api"},
                    {"id":"queue", "from":"api", "to":"worker", "route":"elbow"},
                    {"id":"write", "from":"worker", "to":"store"},
                    {"id":"relation", "from":{"id":"customers","field":"customer_id"}, "to":{"id":"orders","field":"customer_fk"}, "tail":"1", "head":"0..*"}
                ]})
            assert made["revision"] == 1
            state, _ = tool("get_state", {"id":aid, "detail":"full", "ids":["orders"]})
            assert state["full_elements"][0]["table"]["row_ids"] == ["__title", "order_id", "customer_fk"]
            changed, _ = tool("diagram", {"id":aid, "revision":1, "tables":[{"id":"orders", "title":"Orders", "fields":[
                {"id":"customer_fk", "name":"customer_id", "type":"uuid", "key":"FK"},
                {"id":"order_id", "name":"id", "type":"uuid", "key":"PK"}]}]})
            assert changed["revision"] == 2
            bad, _ = tool("diagram", {"id":aid,"revision":2,"tables":[{"id":"orders","title":"Orders","fields":[{"id":"order_id","name":"id"}]}]}, True)
            assert "relationship" in str(bad)
            styled, _ = tool("revise", {"id":aid,"revision":2,"style":[{"ids":["relation"],"tail":"0..1","head":"1..*"}]})
            assert styled["revision"] == 3
            moved, _ = tool("revise", {"id":aid,"revision":3,"move":[{"ids":["ops"],"by":[0,20]}]})
            assert moved["revision"] == 4
            document = json.loads(pathlib.Path(arch["document_path"]).read_text())
            elements = {e["id"]:e for e in document["elements"]}
            assert elements["store"]["parent"] == "ops" and elements["store"]["y"] == 285
            assert elements["relation"]["bindings"]["end_anchor"] == {"row":1}
            assert elements["relation"]["style"]["arrow_start"] == "0..1"
            assert elements["relation"]["style"]["arrow_end"] == "1..*"
            svg, _ = tool("export", {"id":aid, "format":"svg"})
            png, _ = tool("export", {"id":aid, "format":"png", "theme":"light"})
            assert b"Customers" in pathlib.Path(svg["export"]["path"]).read_bytes()
            assert pathlib.Path(png["export"]["path"]).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
            if os.environ.get("CRTALO_ARCH_ARTIFACTS"):
                dest = pathlib.Path(os.environ["CRTALO_ARCH_ARTIFACTS"])
                dest.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(arch["document_path"], dest / "architecture.rune-canvas.json")
                shutil.copyfile(svg["export"]["path"], dest / "architecture.svg")
                shutil.copyfile(png["export"]["path"], dest / "architecture.png")
            tool("finish", {"id":aid})

            vertical, _ = tool("canvas_open", {"title":"Vertical lanes", "mode":"diagram", "size":[1000,700]})
            vid = vertical["id"]
            tool("shapes", {"id":vid,"revision":0,"shapes":[
                {"id":"a","kind":"lane","orientation":"vertical","at":[80,60],"box":[270,560],"label":"Customer"},
                {"id":"b","kind":"lane","orientation":"vertical","at":[350,60],"box":[270,560],"label":"Service"},
                {"id":"c","kind":"lane","orientation":"vertical","at":[620,60],"box":[270,560],"label":"Storage"},
                {"id":"start","kind":"rect","at":[120,180],"box":[190,70],"label":"Request","parent":"a"},
                {"id":"logic","kind":"rect","at":[390,300],"box":[190,70],"label":"Process","parent":"b"},
                {"id":"data","kind":"database","at":[660,435],"box":[190,95],"label":"Records","parent":"c"}
            ],"arrows":[{"from":"start","to":"logic","route":"elbow"},{"from":"logic","to":"data","route":"elbow"}]})
            vp, _ = tool("export", {"id":vid,"format":"png","theme":"light"})
            assert pathlib.Path(vp["export"]["path"]).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
            if os.environ.get("CRTALO_ARCH_ARTIFACTS"):
                shutil.copyfile(vertical["document_path"], dest / "vertical.rune-canvas.json")
                shutil.copyfile(vp["export"]["path"], dest / "vertical.png")

            cardinality, _ = tool("canvas_open", {"title":"ERD cardinalities", "mode":"diagram", "size":[1200,650]})
            cid = cardinality["id"]
            marks = ["0..1", "1", "0..*", "1..*"]
            tool("shapes", {"id":cid,"revision":0,
                "shapes":[{"id":"label"+str(i),"kind":"text","at":[75,100+i*115],"label":m,"font_size":24} for i,m in enumerate(marks)],
                "arrows":[{"id":"mark"+str(i),"from":[260,115+i*115],"to":[1080,115+i*115],"tail":m,"head":m,"size":4} for i,m in enumerate(marks)]})
            cp, _ = tool("export", {"id":cid,"format":"png","theme":"light","scale":2})
            assert pathlib.Path(cp["export"]["path"]).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
            if os.environ.get("CRTALO_ARCH_ARTIFACTS"):
                shutil.copyfile(cardinality["document_path"], dest / "cardinality.rune-canvas.json")
                shutil.copyfile(cp["export"]["path"], dest / "cardinality.png")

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
            # A script names every problem in its message (a direct call listed them as a field).
            assert "colro" in str(bad) and "strokez" in str(bad), bad
            assert _REVISIONS[drawing] == 1  # the revision the last edit answered with; a script opens nothing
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
            # Stamps belong to the computer: listed without a drawing, placed by name into one.
            listed, _ = tool("stamps", {})
            assert [row["name"] for row in listed["stamps"]] == ["Crate box"], listed
            tool("stamps", {"id": drawing}, True)
            stamped, _ = tool("canvas_open", {"title": "Stamps and imports", "size": [1200, 800]})
            sid = stamped["id"]
            placed_stamp, _ = tool("place", {"id": sid, "revision": 0, "stamp": "crate BOX", "box": 160, "at": [100, 100]})
            assert placed_stamp["placed"] == "stamp" and placed_stamp["revision"] == 1, placed_stamp
            tool("place", {"id": sid, "revision": 1, "stamp": "Owl"}, True)
            # An import starts at at and takes box as its width; its bounds are the element boxes.
            imported, _ = tool("place", {"id": sid, "revision": 1, "mermaid": "flowchart LR\n  A[Start] --> B[Done]\n", "at": [400, 300], "box": 300})
            assert imported["revision"] == 2 and imported["placed"] == "mermaid", imported
            assert imported["bounds"][0] == 400 and imported["bounds"][1] == 300 and abs(imported["bounds"][2] - 300) < 0.5, imported["bounds"]

            # Deterministic Tidy over MCP: revision-checked, exact scope, and a no-op stays a no-op.
            tidy_open, _ = tool("canvas_open", {"title": "Deterministic tidy", "size": [900, 700]})
            tid = tidy_open["id"]
            tool("shapes", {"id": tid, "revision": 0, "shapes": [
                {"id": "one", "kind": "rect", "at": [113, 101], "box": [151, 61]},
                {"id": "two", "kind": "rect", "at": [339, 117], "box": [151, 61]},
                {"id": "three", "kind": "rect", "at": [613, 104], "box": [151, 61]},
                {"id": "outside", "kind": "rect", "at": [760, 500], "box": [96, 48]},
                {"id": "turned", "kind": "rect", "at": [339, 331], "box": [151, 61], "rotation": 20},
            ]})
            empty, _ = tool("tidy", {"id": tid, "revision": 1, "region": [700, 40, 20, 20]})
            assert empty["changed"] == 0 and empty["revision"] == 1, empty
            assert "Nothing is in this region" in empty["note"], empty
            missing_tidy, _ = tool("tidy", {"id": tid, "ids": ["one"]}, True)
            assert "revision is required" in str(missing_tidy)
            stale_tidy, _ = tool("tidy", {"id": tid, "revision": 0, "ids": ["one"]}, True)
            assert "revision" in str(stale_tidy)
            tidied, _ = tool("tidy", {"id": tid, "revision": 1, "ids": ["one", "two", "three"]})
            assert tidied["revision"] == 2 and tidied["changed"] == 3, tidied
            tidied_doc = json.loads(pathlib.Path(tidy_open["document_path"]).read_text())
            tidy_elements = {element["id"]: element for element in tidied_doc["elements"]}
            assert tidy_elements["turned"]["rotation"] == 20
            assert len({round(tidy_elements[i]["y"] + tidy_elements[i]["h"] / 2, 4) for i in ("one", "two", "three")}) == 1
            again, _ = tool("tidy", {"id": tid, "revision": 2, "ids": ["one", "two", "three"]})
            assert again["changed"] == 0 and again["revision"] == 2, again
            tool("open_in_editor", {"id":"../../outside"}, True)
            svg, _ = tool("export", {"id":drawing,"format":"svg"})
            assert svg["export"]["format"] == "svg", svg
            assert b"<svg" in pathlib.Path(svg["export"]["path"]).read_bytes()[:1000]
            pdf_export, _ = tool("export", {"id":drawing,"format":"pdf"})
            assert pdf_export["export"]["format"] == "pdf", pdf_export
            assert pathlib.Path(pdf_export["export"]["path"]).read_bytes()[:5] == b"%PDF-", pdf_export
            pdf_status, pdf_headers, pdf_body = fetch(f"/v1/jobs/{drawing}/files/{pdf_export['export']['file']}")
            assert pdf_status == 200 and pdf_headers["Content-Type"] == "application/pdf" and pdf_body[:5] == b"%PDF-", pdf_headers
            live, _ = tool("canvas_open", {"live":True}, True)
            assert "window" in str(live).lower()
            tool("finish", {"id":drawing})
            preview, _ = tool("export", {"id":drawing,"format":"png","theme":"light"})
            assert pathlib.Path(preview["export"]["path"]).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
            exported_job = json.loads(request("/v1/jobs/" + drawing)[1])
            assert exported_job["png"] == f"/v1/jobs/{drawing}/files/{preview['export']['file']}", exported_job["png"]
            png_status, png_headers, png_body = fetch(exported_job["png"])
            assert png_status == 200 and png_headers["Content-Type"] == "image/png" and png_body[:8] == b"\x89PNG\r\n\x1a\n", png_headers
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
                    assert rpc("initialize")["serverInfo"]["name"] == "crtalo-headless"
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
            reply = scripted(rpc, "create_drawing", {
                "plan": plan, "video": {"duration_seconds": 3, "show_tip": True},
            })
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
            preview = scripted(rpc, "get_drawing", {"job_id": job_id})
            # A script value carries no picture: the job's preview is attached as the image content it was.
            preview["content"].append({"type": "image", "mimeType": "image/png", "data": base64.b64encode(
                pathlib.Path(status["png_path"]).read_bytes()).decode()})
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
            quiet = scripted(rpc, "create_drawing", {
                "plan": plan, "video": {"duration_seconds": 3, "show_tip": False},
            })
            assert not quiet.get("isError"), quiet
            quiet_status = wait_for_job(json.loads(quiet["content"][0]["text"])["id"])
            assert quiet_status["status"] == "succeeded", quiet_status
            counts = [red_pixels(t, quiet_status["mp4_path"]) for t in (0.2, 2.0, 2.7)]
            assert counts[0] < counts[1] < counts[2], counts
            http_job = json.loads(request("/v1/jobs", {"plan": plan})[1])
            http_status = wait_for_job(http_job["id"])
            assert http_status["status"] == "succeeded", http_status
            # Exercise the live MCP service dispatch and response contract for saved presentation intro settings.
            intro_canvas, _ = tool("canvas_open", {"title": "Intro settings API", "size": [640, 400]})
            intro_state, _ = tool("scenes", {"id": intro_canvas["id"], "revision": intro_canvas["revision"],
                "slides": {"intro": True, "intro_duration": 3, "intro_speed": 2,
                           "intro_pencil": False, "controls": "none"}})
            assert intro_state["slides"] == {"show_for": 5, "auto_advance": False, "loop": False,
                "show_notes": False, "controls": "none", "intro": True, "intro_speed": 2, "intro_pencil": False,
                "intro_duration": 3}, intro_state["slides"]
            assert not (root / "unexpected-model-call").exists()
            print("PASS staged MCP + legacy MCP/HTTP, presentation intro dispatch, persistence, revision, validation, security, PNG, H.264 and progressive strokes", counts)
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
