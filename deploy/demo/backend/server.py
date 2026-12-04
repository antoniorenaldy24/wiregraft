#!/usr/bin/env python3
"""Demo backend for ``POST /api/v1/items`` (stdlib only). Our test backend, not a real OSS project.

    python server.py --mode buggy --spec /etc/wiregraft/openapi/sandbox-items.json --port 8080
    python server.py --mode fixed ...

``buggy`` rejects ``"limit": "25"`` with 422 and accepts ``"limit": 25`` with 201 (the contract's success
status). ``fixed`` accepts both (the retire target). ``GET /healthz`` answers ``ok``. Validation lives in
``items.py``. No request body is logged.
"""
from __future__ import annotations

import argparse
import json
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import items  # noqa: E402

ITEMS_PATH = "/api/v1/items"


def read_chunked(rfile, limit: int) -> bytes:
    out = bytearray()
    while True:
        line = rfile.readline(1024)
        if not line:
            raise ValueError("truncated chunked body")
        size = int(line.split(b";", 1)[0].strip() or b"0", 16)
        if size == 0:
            while rfile.readline(1024) not in (b"\r\n", b"\n", b""):
                pass  # trailers
            return bytes(out)
        if len(out) + size > limit:
            raise OverflowError("body too large")
        out += rfile.read(size)
        rfile.readline(1024)


def make_handler(backend: items.Backend, lock: threading.Lock):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"  # keep-alive with Envoy's upstream pool
        server_version = f"wg-demo-backend/{backend.mode}"
        sys_version = ""

        def log_message(self, fmt, *args):  # one line per request, never the body
            sys.stderr.write(f"{self.command} {self.path.split('?', 1)[0]} -> {args[1] if len(args) > 1 else '-'}\n")

        def _send(self, status: int, payload, content_type: str = "application/json"):
            body = payload if isinstance(payload, bytes) else json.dumps(payload, separators=(",", ":")).encode()
            self.send_response(status)
            self.send_header("content-type", content_type)
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _body(self) -> bytes:
            if "chunked" in (self.headers.get("transfer-encoding") or "").lower():
                return read_chunked(self.rfile, items.MAX_BODY)
            n = int(self.headers.get("content-length") or 0)
            if n > items.MAX_BODY:
                raise OverflowError("body too large")
            return self.rfile.read(n) if n > 0 else b""

        def do_GET(self):
            path = self.path.split("?", 1)[0]
            if path == "/healthz":
                return self._send(200, b"ok", "text/plain")
            if path == ITEMS_PATH:
                return self._send(405, {"error": "method not allowed"})
            return self._send(404, {"error": "not found"})

        def do_POST(self):
            if self.path.split("?", 1)[0] != ITEMS_PATH:
                return self._send(404, {"error": "not found"})
            try:
                body = self._body()
            except OverflowError:
                self.close_connection = True
                return self._send(413, {"error": "body too large"})
            except ValueError:
                self.close_connection = True
                return self._send(400, {"error": "bad request framing"})
            with lock:
                status, payload = backend.handle(self.headers.get("content-type"), self.headers.get("content-encoding"), body)
            return self._send(status, payload)

    return Handler


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--mode", choices=items.MODES, required=True)
    ap.add_argument("--spec", required=True, help="OpenAPI contract (JSON)")
    ap.add_argument("--host", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=8080)
    a = ap.parse_args(argv)
    backend = items.Backend(items.load_spec(a.spec), a.mode)
    srv = ThreadingHTTPServer((a.host, a.port), make_handler(backend, threading.Lock()))
    srv.daemon_threads = True
    print(f"wg-demo-backend mode={a.mode} listening on {a.host}:{a.port}", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
