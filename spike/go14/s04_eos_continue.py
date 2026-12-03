#!/usr/bin/env python3
"""GO-14 S4: Continue from on_request_body at eos resumes the paused headers
(the probe never calls resume/continue_stream). Request must reach upstream once."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import go14  # noqa: E402

BODY = json.dumps({"name": "s4", "pad": "y" * 1500, "limit": "7"})


def body(st: go14.Step):
    if not go14.wait_ready(30):
        return False, "Envoy not ready"
    sw = go14.set_slot("go14-probe", "s4", "v1")
    st.data["swap"] = sw
    if not sw["in_config_dump"]:
        return False, "ECDS update never appeared in /config_dump"
    go14.wait_for(lambda: "x-go14-version" in go14.header_map(go14.req(data=BODY).get("json")), 15)

    cases = {}
    # (a) body with Content-Length
    h0 = go14.echo_hits("h1")
    r = go14.req(data=BODY)
    h1 = go14.echo_hits("h1")
    j = r.get("json") or {}
    cases["post_content_length"] = {
        "status": r.get("status"), "hit_delta": h1 - h0, "body_matches": j.get("body_text") == BODY,
        "ok": r.get("status") == 200 and h1 - h0 == 1 and j.get("body_text") == BODY,
    }
    # (b) multi-chunk chunked body: eos arrives in a later callback
    h0 = go14.echo_hits("h1")
    r = go14.client("chunked", "--path", go14.GUARDED_H1, "--chunks", "3", "--chunk-size", "1024", "--delay", "0.1")
    h1 = go14.echo_hits("h1")
    j = r.get("json") or {}
    cases["post_chunked_3x1KiB"] = {
        "status": r.get("status"), "hit_delta": h1 - h0, "body_len": j.get("body_len"),
        "ok": r.get("status") == 200 and h1 - h0 == 1 and j.get("body_len") == 3072,
    }
    # (c) no body: eos on the headers frame
    h0 = go14.echo_hits("h1")
    r = go14.req(data=None)  # POST without body
    h1 = go14.echo_hits("h1")
    cases["post_no_body"] = {"status": r.get("status"), "hit_delta": h1 - h0,
                             "ok": r.get("status") == 200 and h1 - h0 == 1}
    st.data["cases"] = cases
    for k, v in cases.items():
        st.log(f"{k}: {json.dumps(v)}")
    ok = all(c["ok"] for c in cases.values())
    return ok, "; ".join(f"{k}={'ok' if v['ok'] else 'FAIL'}" for k, v in cases.items())


if __name__ == "__main__":
    sys.exit(go14.run_step("S4", "Continue from on_request_body at eos resumes headers (no explicit continue)", body))
