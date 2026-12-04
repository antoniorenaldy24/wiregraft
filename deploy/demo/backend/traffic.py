#!/usr/bin/env python3
"""Drift generator for the local demo stack (stdlib only): simulated client drift against our test backend.

Sends ``POST /api/v1/items`` through ``envoy-live`` at a steady rate. A share of the requests (default 30%)
comes from the affected client label ``user-agent: app/4.2`` and sends the limit as a quoted integer
(``"limit":"25"``); the rest comes from ``app/4.1`` and sends ``"limit":25``. Envoy's KPI virtual clusters
(``deploy/envoy.yaml.tmpl``) split the two cohorts by that header.

Every 10 s it prints status counts per cohort. Request bodies are synthetic and never logged.
"""
from __future__ import annotations

import argparse
import http.client
import json
import random
import sys
import time
from collections import Counter
from urllib.parse import urlsplit

AFFECTED_UA = "app/4.2 (wiregraft demo drift generator)"
UNAFFECTED_UA = "app/4.1 (wiregraft demo drift generator)"
NAMES = ["widget", "gadget", "sprocket", "gizmo", "doohickey"]


def body(rng: random.Random, affected: bool) -> bytes:
    limit = rng.randint(1, 100)
    doc = {"name": f"{rng.choice(NAMES)}-{rng.randint(1, 999)}", "limit": str(limit) if affected else limit}
    if rng.random() < 0.2:
        doc["tags"] = [rng.choice(["red", "blue", "green"])]
    return json.dumps(doc, separators=(",", ":")).encode()


class Client:
    def __init__(self, url: str, timeout: float):
        u = urlsplit(url)
        self.host, self.port, self.path = u.hostname or "localhost", u.port or 80, u.path or "/"
        self.timeout = timeout
        self.conn: http.client.HTTPConnection | None = None

    def post(self, data: bytes, ua: str) -> int:
        for attempt in (0, 1):
            try:
                if self.conn is None:
                    self.conn = http.client.HTTPConnection(self.host, self.port, timeout=self.timeout)
                self.conn.request("POST", self.path, body=data, headers={"content-type": "application/json", "user-agent": ua})
                r = self.conn.getresponse()
                r.read()
                if r.getheader("connection", "").lower() == "close":
                    self.conn.close()
                    self.conn = None
                return r.status
            except (OSError, http.client.HTTPException):
                if self.conn is not None:
                    self.conn.close()
                self.conn = None
                if attempt:
                    return 0
        return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--url", default="http://envoy-live:8080/api/v1/items")
    ap.add_argument("--rps", type=float, default=10.0)
    ap.add_argument("--affected-share", type=float, default=0.3)
    ap.add_argument("--seed", type=int, default=None)
    ap.add_argument("--timeout", type=float, default=5.0)
    ap.add_argument("--duration", type=float, default=0.0, help="seconds; 0 runs until stopped")
    a = ap.parse_args(argv)
    if not (0.0 <= a.affected_share <= 1.0) or a.rps <= 0:
        ap.error("--affected-share must be in [0, 1] and --rps > 0")
    rng = random.Random(a.seed)
    client = Client(a.url, a.timeout)
    interval = 1.0 / a.rps
    start = next_report = time.monotonic()
    counts: dict[str, Counter] = {"affected": Counter(), "unaffected": Counter()}
    print(f"drift generator: {a.rps} rps to {a.url}, affected share {a.affected_share:.0%} (user-agent app/4.2)", flush=True)
    due = time.monotonic()
    while not a.duration or time.monotonic() - start < a.duration:
        affected = rng.random() < a.affected_share
        status = client.post(body(rng, affected), AFFECTED_UA if affected else UNAFFECTED_UA)
        counts["affected" if affected else "unaffected"][status] += 1
        now = time.monotonic()
        if now >= next_report + 10:
            line = "; ".join(f"{k}: " + ", ".join(f"{s or 'error'}={n}" for s, n in sorted(c.items())) for k, c in counts.items())
            print(f"last 10 s  {line}", flush=True)
            counts = {"affected": Counter(), "unaffected": Counter()}
            next_report = now
        due += interval
        time.sleep(max(0.0, due - time.monotonic()))
    return 0


if __name__ == "__main__":
    sys.exit(main())
