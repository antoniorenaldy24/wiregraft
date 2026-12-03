#!/usr/bin/env python3
"""GO-14 S3: allow_on_headers_stop_iteration field name and effect.

StopIteration in headers, then Continue in the body callback at eos, must
forward headers + body once. Run with the field true, false and omitted.
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import go14  # noqa: E402

BODY = json.dumps({"name": "s3", "pad": "x" * 2000, "limit": "25"})


def try_variant(st, allow: str):
    sw = go14.set_slot("go14-probe", "s3", "v1", allow_stop=allow)
    res = {"allow_on_headers_stop_iteration": allow, "swap": sw}
    if not sw["in_config_dump"]:
        res["outcome"] = "config not applied (field rejected or ECDS error); see envoy logs"
        res["ok"] = False
        return res
    go14.wait_for(lambda: "x-go14-version" in go14.header_map(go14.req(data=BODY).get("json")), 15)
    h0 = go14.echo_hits("h1")
    r = go14.req(data=BODY)
    h1 = go14.echo_hits("h1")
    j = r.get("json") or {}
    hm = go14.header_map(j)
    res.update({
        "status": r.get("status"), "echo_hit_delta": h1 - h0,
        "body_matches": j.get("body_text") == BODY, "body_len": j.get("body_len"),
        "expected_len": len(BODY.encode()),
        "content_length": hm.get("content-length"), "version_header": hm.get("x-go14-version"),
    })
    res["ok"] = (r.get("status") == 200 and res["echo_hit_delta"] == 1 and res["body_matches"]
                 and hm.get("x-go14-version") == ["v1"])
    return res


def body(st: go14.Step):
    if not go14.wait_ready(30):
        return False, "Envoy not ready"
    results = []
    for allow in ("true", "false", "omit"):
        res = try_variant(st, allow)
        st.log(json.dumps(res))
        results.append(res)
    st.data["variants"] = results
    by = {r["allow_on_headers_stop_iteration"]: r for r in results}
    st.data["field_name"] = "allow_on_headers_stop_iteration (set inside the Wasm plugin config) [VERIFY-BUILD]"
    st.data["summary"] = {k: ("applied+forwarded once" if v["ok"] else v.get("outcome", "forwarded incorrectly"))
                          for k, v in by.items()}
    ok = by["true"]["ok"]
    return ok, "; ".join(f"allow={k}: {v}" for k, v in st.data["summary"].items())


if __name__ == "__main__":
    sys.exit(go14.run_step("S3", "allow_on_headers_stop_iteration: StopIteration in headers, Continue in body", body))
