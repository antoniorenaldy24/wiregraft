#!/usr/bin/env python3
"""JSON-lines front end of the reference models, for the Rust proptest differentials.

One request per line on stdin, one answer per line on stdout:
  {"model": "tier", "b64": "<IR bytes>", "schema": [[method, path, pointer, type], ...], "trusted": [signer, ...]}
      -> {"tier": "NORMALIZE" | "BLOCK" | "REFUSE"}
  {"model": "splice", "b64": "<body bytes>", "targets": [...], "max_spans": n}
      -> {"outcome": ..., "spans": [[open, close], ...]?}
A request the models cannot handle gets {"error": "..."} (the Rust side fails the test on it).
"""
import base64
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import splice_ref  # noqa: E402
import tier_ref  # noqa: E402


def answer(req):
    raw = base64.b64decode(req["b64"])
    if req["model"] == "tier":
        schema = {(m, p, ptr): ty for m, p, ptr, ty in req.get("schema", [])}
        return {"tier": tier_ref.tier(raw, schema, set(req.get("trusted", [])), bool(req.get("bool_from_lexical", False)))}
    if req["model"] == "splice":
        return splice_ref.plan(raw, req["targets"], req["max_spans"])
    return {"error": f"unknown model {req['model']!r}"}


def main():
    out = sys.stdout
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            resp = answer(json.loads(line))
        except Exception as e:  # report, never crash: the Rust side shows the failing case
            resp = {"error": f"{type(e).__name__}: {e}"}
        out.write(json.dumps(resp) + "\n")
    out.flush()
    return 0


if __name__ == "__main__":
    sys.exit(main())
