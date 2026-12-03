#!/usr/bin/env python3
"""GO-14 echo upstream.

:8081  raw-socket HTTP/1.1. Parses the request line and headers verbatim,
       reads the body by Content-Length or by decoding Transfer-Encoding: chunked
       (chunk-size lines, extensions, trailers, terminating 0 chunk).
:8082  h2c (prior knowledge) via the h2 package, same JSON shape.

Every response is JSON with: request_line, method, path, headers (ordered
[name, value] pairs exactly as received), content_length_headers,
transfer_encoding_headers, chunked, chunk_count, body_len, body_sha256,
body_b64 (only when body_len <= 65536), body_text (first 4096 chars),
protocol, hit. GET /__hits returns {"hits": N}; GET /__reset zeroes it.
Requests to /__* are not counted.
"""
import asyncio
import base64
import hashlib
import json

import h2.config
import h2.connection
import h2.events

MAX_BODY = 8 * 1024 * 1024
HITS = {"h1": 0, "h2": 0}


def build_payload(protocol, request_line, method, path, headers, body, chunk_sizes, trailers, key):
    cl = [v for k, v in headers if k.lower() == "content-length"]
    te = [v for k, v in headers if k.lower() == "transfer-encoding"]
    chunked = any("chunked" in v.lower() for v in te)
    payload = {
        "protocol": protocol,
        "request_line": request_line,
        "method": method,
        "path": path,
        "headers": [[k, v] for k, v in headers],
        "content_length_headers": cl,
        "transfer_encoding_headers": te,
        "chunked": chunked,
        "chunk_count": len(chunk_sizes),
        "chunk_sizes_head": chunk_sizes[:20],
        "trailers": trailers,
        "body_len": len(body),
        "body_sha256": hashlib.sha256(body).hexdigest(),
        "body_b64": base64.b64encode(body).decode() if len(body) <= 65536 else None,
        "body_text": body[:4096].decode("utf-8", "replace"),
        "hit": HITS[key],
    }
    return payload


def control(path, key):
    if path == "/__hits":
        return {"hits": HITS[key]}
    if path == "/__reset":
        HITS[key] = 0
        return {"hits": 0}
    return None


# ---------------------------------------------------------------- HTTP/1.1
async def read_chunked(reader):
    body = bytearray()
    sizes = []
    while True:
        line = await reader.readline()
        if not line:
            raise ValueError("eof in chunk size")
        size_txt = line.split(b";", 1)[0].strip()
        size = int(size_txt, 16)
        if size == 0:
            break
        if len(body) + size > MAX_BODY:
            raise ValueError("body too large")
        body += await reader.readexactly(size)
        crlf = await reader.readexactly(2)
        if crlf != b"\r\n":
            raise ValueError("missing chunk CRLF")
        sizes.append(size)
    trailers = []
    while True:
        line = await reader.readline()
        if line in (b"\r\n", b"\n", b""):
            break
        trailers.append(line.decode("latin-1").rstrip("\r\n"))
    return bytes(body), sizes, trailers


async def handle_h1(reader, writer):
    try:
        request_line = (await reader.readline()).decode("latin-1").rstrip("\r\n")
        if not request_line:
            return
        headers = []
        while True:
            line = await reader.readline()
            if line in (b"\r\n", b"\n", b""):
                break
            name, _, value = line.decode("latin-1").rstrip("\r\n").partition(":")
            headers.append((name, value.strip()))
        parts = request_line.split(" ")
        method = parts[0]
        path = parts[1] if len(parts) > 1 else ""
        te = [v.lower() for k, v in headers if k.lower() == "transfer-encoding"]
        cl = [v for k, v in headers if k.lower() == "content-length"]
        body, sizes, trailers = b"", [], []
        if any("chunked" in v for v in te):
            body, sizes, trailers = await read_chunked(reader)
        elif cl:
            n = int(cl[0])
            if n > MAX_BODY:
                raise ValueError("body too large")
            body = await reader.readexactly(n)
        ctl = control(path, "h1")
        if ctl is not None:
            out = ctl
        else:
            HITS["h1"] += 1
            out = build_payload("HTTP/1.1", request_line, method, path, headers, body, sizes, trailers, "h1")
        data = json.dumps(out).encode()
        writer.write(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"
                     b"Content-Length: " + str(len(data)).encode() + b"\r\nConnection: close\r\n\r\n" + data)
        await writer.drain()
    except Exception as exc:  # report parse failures to the client, never crash
        msg = json.dumps({"error": repr(exc)}).encode()
        try:
            writer.write(b"HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\n"
                         b"Content-Length: " + str(len(msg)).encode() + b"\r\nConnection: close\r\n\r\n" + msg)
            await writer.drain()
        except Exception:
            pass
    finally:
        try:
            writer.close()
        except Exception:
            pass


# ---------------------------------------------------------------- h2c
class H2Protocol(asyncio.Protocol):
    def __init__(self):
        self.conn = h2.connection.H2Connection(
            config=h2.config.H2Configuration(client_side=False, header_encoding="utf-8"))
        self.streams = {}
        self.transport = None

    def connection_made(self, transport):
        self.transport = transport
        self.conn.initiate_connection()
        self.conn.update_settings({h2.settings.SettingCodes.INITIAL_WINDOW_SIZE: 16 * 1024 * 1024,
                                   h2.settings.SettingCodes.MAX_FRAME_SIZE: 16384})
        self.conn.increment_flow_control_window(16 * 1024 * 1024)
        self.flush()

    def flush(self):
        data = self.conn.data_to_send()
        if data and self.transport:
            self.transport.write(data)

    def data_received(self, data):
        try:
            events = self.conn.receive_data(data)
        except h2.exceptions.ProtocolError:
            self.flush()
            self.transport.close()
            return
        for ev in events:
            if isinstance(ev, h2.events.RequestReceived):
                self.streams[ev.stream_id] = {"headers": list(ev.headers), "body": bytearray(), "sizes": []}
            elif isinstance(ev, h2.events.DataReceived):
                st = self.streams.get(ev.stream_id)
                if st is not None:
                    st["body"] += ev.data
                    st["sizes"].append(len(ev.data))
                self.conn.acknowledge_received_data(ev.flow_controlled_length, ev.stream_id)
            elif isinstance(ev, h2.events.StreamEnded):
                self.respond(ev.stream_id)
            elif isinstance(ev, h2.events.StreamReset):
                self.streams.pop(ev.stream_id, None)
        self.flush()

    def respond(self, stream_id):
        st = self.streams.pop(stream_id, None)
        if st is None:
            return
        hdrs = st["headers"]
        d = dict(hdrs)
        method, path = d.get(":method", ""), d.get(":path", "")
        ctl = control(path, "h2")
        if ctl is not None:
            out = ctl
        else:
            HITS["h2"] += 1
            out = build_payload("HTTP/2", f"{method} {path} HTTP/2", method, path, hdrs,
                                bytes(st["body"]), st["sizes"], [], "h2")
        data = json.dumps(out).encode()
        self.conn.send_headers(stream_id, [(":status", "200"), ("content-type", "application/json"),
                                           ("content-length", str(len(data)))])
        frame = self.conn.max_outbound_frame_size
        for i in range(0, len(data), frame):
            last = i + frame >= len(data)
            self.conn.send_data(stream_id, data[i:i + frame], end_stream=last)
        self.flush()

    def connection_lost(self, exc):
        self.streams.clear()


async def main():
    loop = asyncio.get_running_loop()
    s1 = await asyncio.start_server(handle_h1, "0.0.0.0", 8081, limit=2 ** 20)
    s2 = await loop.create_server(H2Protocol, "0.0.0.0", 8082)
    print("echo: h1 :8081, h2c :8082", flush=True)
    async with s1, s2:
        await asyncio.gather(s1.serve_forever(), s2.serve_forever())


if __name__ == "__main__":
    asyncio.run(main())
