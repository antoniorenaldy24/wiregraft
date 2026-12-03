#!/usr/bin/env python3
"""Request helper that runs INSIDE the tools container (stdlib + curl).

  client.py req --url URL [--method POST] [--http 1.1|2] [--data STR] [-H "k: v"]
  client.py chunked --host envoy --port 8080 --path /api/v1/items
                    [--chunks 10 --chunk-size 102400 --delay 0.05]

Prints one JSON object: {"status": int, "headers": {...}, "json": {...}|null,
"raw_len": int, "error": str|null}. `chunked` writes exact HTTP/1.1 chunk
framing on a raw socket so the on-the-wire chunk sizes are the requested ones.
"""
import argparse
import json
import socket
import subprocess
import sys
import time


def parse_response(raw: bytes):
    status, headers, body = 0, {}, raw
    while raw.startswith(b"HTTP/"):
        head, sep, rest = raw.partition(b"\r\n\r\n")
        if not sep:
            break
        lines = head.decode("latin-1").split("\r\n")
        try:
            status = int(lines[0].split()[1])
        except (IndexError, ValueError):
            status = 0
        headers = {}
        for ln in lines[1:]:
            k, _, v = ln.partition(":")
            headers[k.strip().lower()] = v.strip()
        raw = rest
        body = rest
        if 100 <= status < 200:
            continue
        break
    return status, headers, body


def emit(status, headers, body, error=None):
    parsed = None
    try:
        parsed = json.loads(body.decode("utf-8", "replace")) if body else None
    except ValueError:
        parsed = None
    out = {"status": status, "headers": headers, "json": parsed, "raw_len": len(body), "error": error}
    if parsed is None and body:
        out["text"] = body[:512].decode("utf-8", "replace")
    print(json.dumps(out))


def cmd_req(a):
    cmd = ["curl", "-sS", "-i", "--max-time", str(a.timeout), "-X", a.method, "-H", "Expect:"]
    cmd.append("--http2-prior-knowledge" if a.http == "2" else "--http1.1")
    for h in a.header:
        cmd += ["-H", h]
    data = a.data.encode() if a.data is not None else None
    if data is not None:
        cmd += ["--data-binary", "@-"]
    cmd.append(a.url)
    p = subprocess.run(cmd, input=data, capture_output=True)
    if p.returncode != 0:
        emit(0, {}, b"", error=f"curl rc={p.returncode}: {p.stderr.decode(errors='replace').strip()}")
        return
    status, headers, body = parse_response(p.stdout)
    emit(status, headers, body)


def cmd_chunked(a):
    s = socket.create_connection((a.host, a.port), timeout=a.timeout)
    head = (f"POST {a.path} HTTP/1.1\r\nHost: {a.host}\r\nContent-Type: application/octet-stream\r\n"
            f"Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n").encode()
    s.sendall(head)
    for i in range(a.chunks):
        payload = bytes([65 + (i % 26)]) * a.chunk_size
        s.sendall(f"{len(payload):x}\r\n".encode() + payload + b"\r\n")
        time.sleep(a.delay)
    s.sendall(b"0\r\n\r\n")
    buf = b""
    try:
        while True:
            part = s.recv(65536)
            if not part:
                break
            buf += part
    except socket.timeout:
        pass
    s.close()
    status, headers, body = parse_response(buf)
    if headers.get("content-length", "").isdigit():
        body = body[: int(headers["content-length"])]
    emit(status, headers, body)


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("req")
    r.add_argument("--url", required=True)
    r.add_argument("--method", default="GET")
    r.add_argument("--http", choices=["1.1", "2"], default="1.1")
    r.add_argument("--data")
    r.add_argument("-H", "--header", action="append", default=[])
    r.add_argument("--timeout", type=int, default=30)
    r.set_defaults(fn=cmd_req)
    c = sub.add_parser("chunked")
    c.add_argument("--host", default="envoy")
    c.add_argument("--port", type=int, default=8080)
    c.add_argument("--path", default="/api/v1/items")
    c.add_argument("--chunks", type=int, default=10)
    c.add_argument("--chunk-size", type=int, default=102400)
    c.add_argument("--delay", type=float, default=0.05)
    c.add_argument("--timeout", type=int, default=30)
    c.set_defaults(fn=cmd_chunked)
    a = ap.parse_args()
    a.fn(a)


if __name__ == "__main__":
    sys.exit(main())
