#!/usr/bin/env python3
"""Local test double for the read-only browser live room.

Serves the built viewer from target/web and speaks the contract's /v1/live
WebSocket (RFC 6455, stdlib only) on the same port:

  Join -> Welcome {peer_id, access, seq, instance, snapshot}
  OpSubmit -> OpReject (this double never applies edits)
  AssetGet -> Asset from the snapshot's embedded images, when present

This is NOT the Crtalo service: it exists so the browser client can be exercised
end-to-end locally (two tabs can even share a room through it). It never leaves
loopback unless you bind it elsewhere yourself.

Usage:
  python3 web/mock_server.py [--port 8141] [--doc PATH]
Defaults: doc = target/web/fixtures/web-small.crtalo.json if present else the
embedded smoke-scale one-element drawing built below.
"""
import argparse
import base64
import hashlib
import json
import os
import socketserver
import struct
import threading

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "target", "web")


def accept_key(key):
    digest = hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
    return base64.b64encode(digest).decode()


def read_exact(conn, n):
    buf = b""
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            raise ConnectionError("closed")
        buf += chunk
    return buf


class Client:
    def __init__(self, conn, addr):
        self.conn = conn
        self.addr = addr
        self.send_lock = threading.Lock()
        self.peer_id = None
        self.alive = True

    def send_text(self, text):
        payload = text.encode()
        header = bytearray([0x81])
        if len(payload) < 126:
            header.append(len(payload))
        elif len(payload) < 65536:
            header.append(126)
            header += struct.pack(">H", len(payload))
        else:
            header.append(127)
            header += struct.pack(">Q", len(payload))
        with self.send_lock:
            self.conn.sendall(bytes(header) + payload)

    def send_json(self, obj):
        self.send_text(json.dumps(obj))


def read_frame(conn):
    first = read_exact(conn, 2)
    fin = first[0] & 0x80
    opcode = first[0] & 0x0F
    masked = first[1] & 0x80
    length = first[1] & 0x7F
    if length == 126:
        length = struct.unpack(">H", read_exact(conn, 2))[0]
    elif length == 127:
        length = struct.unpack(">Q", read_exact(conn, 8))[0]
    mask = read_exact(conn, 4) if masked else b""
    payload = bytearray(read_exact(conn, length)) if length else bytearray()
    if masked:
        for i in range(len(payload)):
            payload[i] ^= mask[i % 4]
    return fin, opcode, bytes(payload)


class Room:
    """A read-only room: every guest gets the same snapshot; edits are refused."""

    def __init__(self, doc):
        self.doc = doc
        self.clients = []
        self.lock = threading.Lock()
        self.counter = 0

    def join(self, client, msg):
        with self.lock:
            self.counter += 1
            client.peer_id = f"mock-{self.counter}"
            self.clients.append(client)
            snapshot = json.loads(json.dumps(self.doc))
        client.send_json(
            {
                "type": "Welcome",
                "peer_id": client.peer_id,
                "access": "view_only",
                "seq": 0,
                "instance": "mock-instance-1",
                "snapshot": snapshot,
            }
        )

    def submit(self, client, msg):
        client.send_json(
            {"type": "OpReject", "op_id": msg.get("op_id", ""), "reason": "read-only"}
        )


def handle_client(conn, addr, room):
    client = Client(conn, addr)
    try:
        # HTTP request head
        data = b""
        while b"\r\n\r\n" not in data:
            chunk = conn.recv(4096)
            if not chunk:
                return
            data += chunk
        head = data.decode("iso-8859-1")
        lines = head.split("\r\n")
        path = lines[0].split(" ")[1] if lines else "/"
        headers = {}
        for line in lines[1:]:
            if ": " in line:
                k, v = line.split(": ", 1)
                headers[k.lower()] = v.strip()
        if path.split("?")[0] == "/v1/live" and "websocket" in headers.get("upgrade", "").lower():
            key = headers["sec-websocket-key"]
            response = (
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                f"Connection: Upgrade\r\nSec-WebSocket-Accept: {accept_key(key)}\r\n\r\n"
            )
            conn.sendall(response.encode())
            fragments = bytearray()
            while True:
                fin, opcode, payload = read_frame(conn)
                if opcode == 0x8:  # close
                    break
                if opcode == 0x9:  # ping -> pong (unmasked, same payload)
                    header = bytearray([0x8A, len(payload)])
                    with client.send_lock:
                        conn.sendall(bytes(header) + payload)
                    continue
                if opcode in (0x1, 0x0):
                    fragments += payload
                    if fin:
                        text = fragments.decode()
                        fragments = bytearray()
                        handle_message(client, text, room)
            return
        # Static file (GET only, no traversal)
        rel = path.split("?")[0].lstrip("/")
        if rel == "":
            rel = "index.html"
        full = os.path.normpath(os.path.join(ROOT, rel))
        if not full.startswith(os.path.normpath(ROOT)) or not os.path.isfile(full):
            conn.sendall(b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found")
            return
        with open(full, "rb") as f:
            body = f.read()
        ext = os.path.splitext(full)[1]
        ctype = {
            ".html": "text/html; charset=utf-8",
            ".js": "text/javascript; charset=utf-8",
            ".wasm": "application/wasm",
            ".json": "application/json",
            ".ttf": "font/ttf",
        }.get(ext, "application/octet-stream")
        conn.sendall(
            f"HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {len(body)}\r\n\r\n".encode()
            + body
        )
    except (ConnectionError, OSError, KeyError, ValueError):
        return
    finally:
        with room.lock:
            if client in room.clients:
                room.clients.remove(client)
        try:
            conn.close()
        except OSError:
            pass


def handle_message(client, text, room):
    try:
        msg = json.loads(text)
    except ValueError:
        return
    kind = msg.get("type")
    if kind == "Join":
        room.join(client, msg)
    elif kind == "OpSubmit":
        room.submit(client, msg)
    elif kind == "AssetGet":
        name = msg.get("name", "")
        data = (room.doc.get("embedded_assets") or {}).get(name)
        if data:
            client.send_json({"type": "Asset", "name": name, "data": data})


def default_doc():
    return {
        "version": 3,
        "meta": {"title": "Mock room drawing"},
        "viewport": {"pan_x": 0, "pan_y": 0, "zoom": 1},
        "elements": [
            {
                "id": "mock-a",
                "kind": "rect",
                "x": 20,
                "y": 20,
                "w": 140,
                "h": 70,
                "label": "Mock A",
                "style": {"fill": "#e5dbff", "stroke": "#5541bf", "stroke_width": 2},
            }
        ],
        "embed_assets": False,
        "embedded_assets": {},
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=8141)
    parser.add_argument("--doc")
    args = parser.parse_args()

    doc_path = args.doc
    if not doc_path:
        candidate = os.path.join(ROOT, "fixtures", "web-small.crtalo.json")
        doc_path = candidate if os.path.isfile(candidate) else None
    doc = json.load(open(doc_path)) if doc_path else default_doc()
    room = Room(doc)

    class Handler(socketserver.BaseRequestHandler):
        def handle(self):
            handle_client(self.request, self.client_address, room)

    socketserver.ThreadingTCPServer.allow_reuse_address = True
    server = socketserver.ThreadingTCPServer(("127.0.0.1", args.port), Handler)
    server.daemon_threads = True
    print(f"mock read-only live room on http://127.0.0.1:{args.port}/", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
