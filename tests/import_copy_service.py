"""Opt-in loopback test for import_copy: a COPY of a drawing file from the --import-root folder.

Run after `cargo build --locked --bin opendraw`: python3 -I tests/import_copy_service.py [binary]
Every path is inside a fresh temporary folder. A refused request must leave the original drawing's
bytes, mtime and folder listing unchanged, and must create no job folder.
"""
import base64
import hashlib
import json
import os
import pathlib
import re
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

HEX32 = re.compile(r"^[0-9a-f]{32}$")
PNG = b"pretend-png-bytes-for-the-import-test"
PNG_NAME = "sha256-" + hashlib.sha256(PNG).hexdigest() + ".png"
DRAWING = {
    "version": 2,
    "meta": {"title": "Plan"},
    "elements": [
        {"id": "a", "kind": "rect", "x": 0, "y": 0, "w": 40, "h": 20},
        {"id": "b", "kind": "rect", "x": 200, "y": 0, "w": 40, "h": 20},
        {"id": "ab", "kind": "arrow", "x": 0, "y": 0, "w": 10, "h": 10,
         "points": [[0, 0], [10, 10]], "bindings": {"start_id": "a", "end_id": "b"}},
        {"id": "pic", "kind": "image", "x": 0, "y": 40, "w": 20, "h": 20,
         "image": {"asset": PNG_NAME, "natural": [2, 2]}},
    ],
}


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def fingerprint(path):
    stat = path.stat()
    return (path.read_bytes(), stat.st_mtime_ns, stat.st_size)


def listing(folder):
    return sorted(str(p.relative_to(folder)) for p in folder.rglob("*"))


def job_folders(data):
    if not data.exists():
        return []
    return sorted(p.name for p in data.iterdir() if HEX32.match(p.name))


class Service:
    def __init__(self, binary, token_file, env, root, tag, extra):
        self.token = token_file.read_text()
        self.port = free_port()
        self.base = "http://127.0.0.1:%d" % self.port
        self.data = root / ("jobs-" + tag)
        self.process = subprocess.Popen(
            [binary, "--serve", "--port", str(self.port), "--token-file", str(token_file),
             "--data-dir", str(self.data)] + extra,
            stdout=subprocess.DEVNULL, stderr=open(root / ("service-%s.log" % tag), "wb"), env=env)
        for _ in range(150):
            try:
                self.rpc("initialize", {"protocolVersion": "2025-03-26"})
                return
            except (OSError, urllib.error.URLError):
                time.sleep(0.1)
        self.stop()
        raise AssertionError("service did not start: " + tag)

    def stop(self):
        self.process.kill()
        self.process.wait()

    def rpc(self, method, params=None):
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}).encode()
        req = urllib.request.Request(self.base + "/mcp", data=body, headers={
            "Authorization": "Bearer " + self.token, "Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=20) as response:
            return json.loads(response.read())["result"]

    def import_copy(self, path):
        answer = self.rpc("tools/call", {"name": "import_copy", "arguments": {"path": path}})
        text = answer["content"][0]["text"]
        try:
            parsed = json.loads(text)
        except ValueError:
            parsed = {"error": text}
        return bool(answer.get("isError")), parsed


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else "./target/debug/opendraw"
    with tempfile.TemporaryDirectory(prefix="opendraw-import-", dir=os.environ.get("TMPDIR")) as temp:
        root = pathlib.Path(temp)
        imports = root / "imports"
        outside = root / "outside"
        imports.mkdir()
        outside.mkdir()
        token_file = root / "token"
        token_file.write_text("d" * 64)  # Disposable test credential.
        token_file.chmod(0o600)
        env = os.environ.copy()
        env.pop("DISPLAY", None)
        env.pop("WAYLAND_DISPLAY", None)
        for name in ("XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"):
            env[name] = str(root / name.lower())

        # Fixtures inside the import folder.
        linked = imports / "plan.rune-canvas.json"
        linked.write_text(json.dumps(DRAWING))
        (imports / "plan.assets").mkdir()
        (imports / "plan.assets" / PNG_NAME).write_bytes(PNG)
        embedded = imports / "embedded.rune-canvas.json"
        embedded.write_text(json.dumps(dict(DRAWING, embed_assets=True, embedded_assets={
            PNG_NAME: base64.b64encode(PNG).decode()})))
        (imports / "notes.json").write_text(json.dumps(DRAWING))
        bad = imports / "bad.rune-canvas.json"
        bad.write_text(json.dumps(DRAWING))
        (imports / "bad.assets").mkdir()
        (imports / "bad.assets" / PNG_NAME).write_bytes(b"tampered")
        (imports / "missing.rune-canvas.json").write_text(json.dumps(DRAWING))
        big = imports / "big.rune-canvas.json"
        with open(big, "wb") as handle:
            handle.truncate(64 * 1024 * 1024 + 1)  # Sparse: one byte over the limit.
        # Links and outside material that an attacker could point at.
        secret = outside / "secret.rune-canvas.json"
        secret.write_text(json.dumps(DRAWING))
        (outside / "pics").mkdir()
        (outside / "pics" / PNG_NAME).write_bytes(PNG)
        # Complete outside material, so only the root check can refuse a swapped folder.
        (outside / "secret.assets").mkdir()
        (outside / "secret.assets" / PNG_NAME).write_bytes(PNG)
        (imports / "link.rune-canvas.json").symlink_to(secret)
        (imports / "linkedfolder").symlink_to(outside)
        (imports / "linkedimg.rune-canvas.json").write_text(json.dumps(DRAWING))
        (imports / "linkedimg.assets").symlink_to(outside / "pics")
        # Files that name a drawing but are not one, or are not a file at all.
        (imports / "folder.rune-canvas.json").mkdir()
        (imports / "notdrawing.rune-canvas.json").write_text('{"hello": 1}')
        duplicate = dict(DRAWING)
        duplicate["elements"] = DRAWING["elements"][:2] + [dict(DRAWING["elements"][0])]
        (imports / "duplicate.rune-canvas.json").write_text(json.dumps(duplicate))
        plain = imports / "plain.rune-canvas.json"
        plain.write_text(json.dumps({"version": 2, "meta": {"title": "Plain"},
                                     "elements": DRAWING["elements"][:3]}))

        protected = [linked, embedded, bad, imports / "bad.assets" / PNG_NAME,
                     imports / "plan.assets" / PNG_NAME, secret, outside / "pics" / PNG_NAME,
                     outside / "secret.assets" / PNG_NAME]
        before = {p: fingerprint(p) for p in protected}
        imports_before = listing(imports)
        outside_before = listing(outside)

        def assert_untouched(label):
            for path, state in before.items():
                assert fingerprint(path) == state, "%s changed the original %s" % (label, path)
            assert listing(imports) == imports_before, label + " changed the import folder"
            assert listing(outside) == outside_before, label + " changed the outside folder"

        # 1. Off by default: without --import-root nothing is read.
        off = Service(binary, token_file, env, root, "off", [])
        try:
            failed, answer = off.import_copy(str(linked))
            assert failed and "--import-root" in answer["error"], answer
            print("ok: import is off without --import-root")
        finally:
            off.stop()

        svc = Service(binary, token_file, env, root, "on", ["--import-root", str(imports)])
        try:
            served = {tool["name"]: tool for tool in svc.rpc("tools/list")["tools"]}
            listed = served.get("import_copy")
            assert listed, sorted(served)
            assert listed["inputSchema"]["required"] == ["path"], listed["inputSchema"]
            assert listed["annotations"]["openWorldHint"] is False, listed["annotations"]
            print("ok: tools/list offers import_copy with one path argument")

            # 2. Safe refusals: each leaves the originals exactly as they were and creates no job.
            refusals = {
                "a path outside the folder": str(secret),
                "a relative path": "plan.rune-canvas.json",
                "a parent-part path": str(imports) + "/../outside/secret.rune-canvas.json",
                "a file that is not .rune-canvas.json": str(imports / "notes.json"),
                "a folder that ends in .rune-canvas.json": str(imports / "folder.rune-canvas.json"),
                "a file that is not a drawing": str(imports / "notdrawing.rune-canvas.json"),
                "a drawing with a duplicate element id": str(imports / "duplicate.rune-canvas.json"),
                "a symlinked drawing": str(imports / "link.rune-canvas.json"),
                "a path through a symlinked folder": str(imports / "linkedfolder" / "secret.rune-canvas.json"),
                "an oversize drawing": str(big),
                "an image whose bytes do not match": str(bad),
                "an image with no folder": str(imports / "missing.rune-canvas.json"),
                "an image folder that is a symlink": str(imports / "linkedimg.rune-canvas.json"),
                "a NUL byte in the path": str(linked) + "\u0000",
                "an empty path": "",
            }
            jobs_before = job_folders(svc.data)
            for label, path in refusals.items():
                failed, answer = svc.import_copy(path)
                assert failed, "accepted " + label + ": " + json.dumps(answer)
                assert job_folders(svc.data) == jobs_before, "a job was made for " + label
                assert_untouched(label)
                print("ok: refused", label, "->", answer.get("error", "")[:90])

            # 3. A valid linked copy: new job, same elements, bindings and image bytes.
            failed, copy = svc.import_copy(str(linked))
            assert not failed, copy
            assert HEX32.match(copy["id"]), copy
            assert copy["revision"] == 0 and copy["source"] == "copy", copy
            assert copy["elements"] == 4 and copy["images"] == 1, copy
            job = svc.data / copy["id"]
            written = json.loads((job / "drawing.rune-canvas.json").read_text())
            assert [e["id"] for e in written["elements"]] == ["a", "b", "ab", "pic"], written
            arrow = next(e for e in written["elements"] if e["id"] == "ab")
            assert arrow["bindings"] == {"start_id": "a", "end_id": "b"}, arrow
            assert (job / "drawing.assets" / PNG_NAME).read_bytes() == PNG
            assert_untouched("valid linked copy")
            print("ok: linked copy keeps elements, bindings and image bytes; original untouched")

            # 4. The copy is independent: opening and editing it never writes the original.
            opened = svc.rpc("tools/call", {"name": "canvas_open", "arguments": {"id": copy["id"]}})
            assert not opened.get("isError"), opened
            edited = svc.rpc("tools/call", {"name": "draw", "arguments": {
                "id": copy["id"], "revision": 0, "stage": "contour",
                "strokes": [{"points": [[1, 1], [20, 20]]}]}})
            assert not edited.get("isError"), edited
            assert_untouched("opening and editing the copy")
            after = json.loads((job / "drawing.rune-canvas.json").read_text())
            assert len(after["elements"]) == 5, after["elements"]
            print("ok: opening and editing the copy leaves the original untouched")

            # 5. An embedded drawing copies its image into the copy's own folder.
            failed, embedded_copy = svc.import_copy(str(embedded))
            assert not failed, embedded_copy
            ejob = svc.data / embedded_copy["id"]
            assert (ejob / "drawing.assets" / PNG_NAME).read_bytes() == PNG
            ewritten = json.loads((ejob / "drawing.rune-canvas.json").read_text())
            assert ewritten.get("embed_assets") is True and PNG_NAME in ewritten["embedded_assets"], ewritten.keys()
            assert_untouched("embedded copy")
            print("ok: embedded copy keeps its image and embedding")

            # 6. A drawing with no images copies without an image folder.
            failed, plain_copy = svc.import_copy(str(plain))
            assert not failed, plain_copy
            assert plain_copy["elements"] == 3 and plain_copy["images"] == 0, plain_copy
            assert not (svc.data / plain_copy["id"] / "drawing.assets").exists()
            assert_untouched("plain copy")
            print("ok: a drawing with no images copies with no image folder")

            # 7. Copies are ordinary jobs: list and get_drawing see them, and the import
            # folder still holds only the originals.
            listed_call = svc.rpc("tools/call", {"name": "list", "arguments": {}})
            assert not listed_call.get("isError"), listed_call
            drawings = json.loads(listed_call["content"][0]["text"])["drawings"]
            ids = {drawing["id"] for drawing in drawings}
            assert {copy["id"], embedded_copy["id"], plain_copy["id"]} <= ids, drawings
            got = svc.rpc("tools/call", {"name": "get_drawing", "arguments": {"job_id": copy["id"]}})
            assert not got.get("isError"), got
            assert json.loads(got["content"][0]["text"])["status"] == "succeeded"
            assert_untouched("listing the copies")
            print("ok: imported copies are ordinary jobs in list and get_drawing")

            # 8. Each successful copy is a new job; the originals are still unchanged.
            assert len(job_folders(svc.data)) == len(jobs_before) + 3

            # 9. The import folder itself cannot be swapped for a link while the service runs;
            # the outside material is complete, so only the re-check can refuse it.
            moved = root / "imports-real"
            jobs_at_swap = job_folders(svc.data)
            imports.rename(moved)
            imports.symlink_to(outside)
            try:
                failed, answer = svc.import_copy(str(imports / "secret.rune-canvas.json"))
                assert failed, answer
                assert job_folders(svc.data) == jobs_at_swap, "a job was made for a swapped folder"
                print("ok: refused a swapped import folder ->", answer.get("error", "")[:90])
            finally:
                imports.unlink()
                moved.rename(imports)
        finally:
            svc.stop()
        print("all import_copy checks passed")


if __name__ == "__main__":
    main()
