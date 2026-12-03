#!/usr/bin/env python3
"""GO-14 S10: body_size semantics on a 10 x 100 KiB chunked request.

Two observations with the probe:
  s10  headers paused, body paused until eos (buffering): body_size per call vs buffer length
  s10c streaming (always Continue): body_size per call vs buffer length
The echo upstream decodes the chunked body (and reports raw CL/TE headers)."""
import json
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import go14  # noqa: E402

CHUNKS, SIZE = 10, 102400
TOTAL = CHUNKS * SIZE
LINE = re.compile(r"go14-(s10c?) call=(\d+) body_size=(\d+) buffer_len=(\d+) eos=(true|false)")


def classify(calls):
    if not calls:
        return "no-calls-observed"
    sizes = [c["body_size"] for c in calls]
    bufs = [c["buffer_len"] for c in calls]
    if all(s == bufs[i] for i, s in enumerate(sizes)) and len(set(sizes)) > 1:
        return "cumulative (body_size equals buffer length and grows per call)"
    if len(set(sizes)) == 1 and bufs[-1] >= sizes[0]:
        return "per-chunk (body_size constant per call; buffer length is the running total)" if bufs[-1] > sizes[0] \
            else "per-chunk (single call)"
    if all(sizes[i] <= sizes[i + 1] for i in range(len(sizes) - 1)) and sizes[-1] == bufs[-1]:
        return "cumulative (non-decreasing, last equals total buffer)"
    return "mixed/unclear (inspect calls)"


def observe(st, mode):
    sw = go14.set_slot("go14-probe", mode, "v1")
    if not sw["in_config_dump"]:
        return {"mode": mode, "swap": sw, "ok": False, "classification": "config not applied"}
    go14.wait_for(lambda: "x-go14-version" in go14.header_map(go14.req().get("json")), 15)
    since = time.time()
    r = go14.client("chunked", "--path", go14.GUARDED_H1, "--chunks", str(CHUNKS),
                    "--chunk-size", str(SIZE), "--delay", "0.05", timeout=90)
    time.sleep(1.0)
    logs = go14.envoy_logs(since)
    calls = [{"call": int(m.group(2)), "body_size": int(m.group(3)), "buffer_len": int(m.group(4)),
              "eos": m.group(5) == "true"}
             for m in LINE.finditer(logs) if m.group(1) == mode]
    # keep the last request only (earlier probes use GET/POST without body and log nothing for s10 bodies)
    j = r.get("json") or {}
    hm = go14.header_map(j)
    gauges = {k: v for k, v in go14.stats("go14").items() if "last_" in k or "calls" in k}
    cls = classify(calls)
    res = {
        "mode": mode, "swap": sw, "status": r.get("status"), "error": r.get("error"),
        "upstream_body_len": j.get("body_len"), "expected_len": TOTAL,
        "upstream_chunked": j.get("chunked"), "upstream_chunk_count": j.get("chunk_count"),
        "upstream_content_length": hm.get("content-length"), "upstream_transfer_encoding": hm.get("transfer-encoding"),
        "calls": calls, "gauges": gauges, "classification": cls,
        "ok": r.get("status") == 200 and j.get("body_len") == TOTAL and bool(calls) and "unclear" not in cls,
    }
    return res


def body(st: go14.Step):
    if not go14.wait_ready(30):
        return False, "Envoy not ready"
    results = [observe(st, "s10"), observe(st, "s10c")]
    for r in results:
        st.log(json.dumps({k: v for k, v in r.items() if k != "calls"}))
        st.log(f"{r['mode']} calls: {json.dumps(r.get('calls'))}")
    st.data["results"] = results
    st.data["body"] = f"{CHUNKS} x {SIZE} bytes ({TOTAL} bytes) chunked; listener buffer limit 1048576"
    buffered = results[0]
    st.data["d07_recommendation"] = {
        "buffered_mode": buffered["classification"],
        "streaming_mode": results[1]["classification"],
        "helper": ("Do not rely on body_size for totals. Use len(get_http_request_body(0, usize::MAX)) as the buffer "
                   "length (REQ-N-04) and track eos separately; adopt the semantics recorded above for per-call sizes."),
    }
    ok = all(r["ok"] for r in results)
    return ok, f"buffered: {results[0]['classification']}; streaming: {results[1]['classification']}"


if __name__ == "__main__":
    sys.exit(go14.run_step("S10", "body_size semantics on 10 x 100 KiB chunked (D-07)", body))
