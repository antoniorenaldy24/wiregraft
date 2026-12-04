#!/usr/bin/env python3
"""Smoke test of a running demo stack, through the UI origin like the browser (stdlib only).

    python deploy/demo/smoke.py [http://127.0.0.1:8088]

Claims a room, breaks it (catalog graft enters the dry run with the demo's automatic A1), waits for
``promotion_ready``, sends the ``sandbox_demo`` A2 approval, waits for ENFORCE, runs probe and cheat, retires,
and waits for ``retired``. Prints one line per event and exits 1 at the first step that does not happen.
The room stays claimed until its idle timeout (15 min): restart the stack to use the UI right after.
"""
from __future__ import annotations

import base64
import json
import secrets
import sys
import time
import urllib.error
import urllib.request

BASE = sys.argv[1].rstrip("/") if len(sys.argv) > 1 else "http://127.0.0.1:8088"


def call(method, path, token=None, body=None, headers=None):
    h = {"content-type": "application/json"} if body is not None else {}
    if token:
        h["authorization"] = f"Bearer {token}"
    h.update(headers or {})
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(BASE + path, method=method, data=data, headers=h)
    try:
        with urllib.request.urlopen(req, timeout=15) as r:
            return r.status, json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b"null")


class Stream:
    """The room's event stream (SSE), resumed with Last-Event-ID after a timeout or a closed stream."""

    def __init__(self, token):
        self.token, self.last, self.seen = token, None, []

    def until(self, pred, seconds, what):
        """Read events until ``pred(event)`` holds for one of them (already seen ones included)."""
        hit = next((e for e in self.seen if pred(e)), None)
        end = time.time() + seconds
        while hit is None and time.time() < end:
            h = {"authorization": f"Bearer {self.token}"}
            if self.last is not None:
                h["last-event-id"] = str(self.last)
            try:
                with urllib.request.urlopen(urllib.request.Request(BASE + "/api/v1/events", headers=h), timeout=3) as r:
                    for raw in r:
                        line = raw.decode().strip()
                        if not line.startswith("data: "):
                            continue
                        e = json.loads(line[6:])
                        self.last = e["seq"]
                        self.seen.append(e)
                        show(e)
                        if pred(e):
                            hit = e
                            break
                        if time.time() >= end:
                            break
            except Exception:  # noqa: BLE001 - a read timeout or a closed stream: reconnect
                time.sleep(0.2)
        if hit is None:
            fail(f"no {what} within {seconds} s")
        return hit

    def until_type(self, kind, seconds):
        return self.until(lambda e: e["type"] == kind, seconds, f"{kind} event")


def show(e):
    keys = ("mode", "requests_seen", "would_act", "vetoes", "activation", "kpi")
    extra = {k: e[k] for k in keys if k in e}
    print(f"  #{e['seq']:>3} {e['type']:<16} [{e['label']}] {json.dumps(extra)[:150]}")


def fail(msg):
    print(f"FAIL: {msg}")
    sys.exit(1)


def main():
    s, room = call("POST", "/api/v1/sandbox/rooms")
    if s != 200:
        fail(f"room: {s} {room}")
    print(f"room {room['room_session']} (pairing code shown in the UI only)")
    tok, rid = room["room_token"], room["room_session"].split(":")[0]
    ev = Stream(tok)
    s, b = call("POST", f"/api/v1/sandbox/{rid}/break", tok)
    if s != 202:
        fail(f"break: {s} {b}")
    certified = ev.until_type("certified", 10)
    ready = ev.until_type("promotion_ready", 60)
    cert_sha = certified["detail"]["cert_sha256"]
    s, env = call("GET", f"/api/v1/certs/{cert_sha}")
    payload = json.loads(base64.b64decode(env["payload"]))
    approval = {
        "phase": "PROMOTE_ENFORCE",
        "cert_sha256": cert_sha,
        "plugin_config_sha256": payload["plugin_config_sha256"]["ENFORCE"],
        "promotion_record_sha256": ready["detail"]["promotion_record_sha256"],
        "approver_class": "sandbox_demo",
        "approver_id": "demo-smoke",
        "audience": room["audience"],
        "catalog_only": True,
        "room_session": room["room_session"],
        "pairing_code": room["pairing_code"],
        "ts": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "nonce": secrets.token_hex(16),
    }
    s, b = call("POST", "/api/v1/approvals", tok, approval, {"x-wg-demo-session": "demo-smoke"})
    if s != 202:
        fail(f"A2: {s} {b}")
    ev.until(lambda e: e["type"] == "activation" and e.get("mode") == "ENFORCE" and (e.get("activation") or {}).get("state") == "active", 30, "ENFORCE active")
    s, b = call("POST", f"/api/v1/sandbox/{rid}/probe", tok)
    print(f"probe {s} {b}")
    s, b = call("POST", f"/api/v1/sandbox/{rid}/cheat", tok)
    print(f"cheat {s} {b}")
    if s != 403:
        fail("the cheat was not refused by Layer 2")
    s, b = call("POST", f"/api/v1/sandbox/{rid}/retire", tok)
    if s != 202:
        fail(f"retire: {s} {b}")
    ev.until_type("retired", 30)
    print("PASS: break -> dry run -> promotion_ready -> A2 -> ENFORCE -> probe -> cheat 403 -> retired")


if __name__ == "__main__":
    main()
