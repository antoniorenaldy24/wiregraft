#!/usr/bin/env python3
"""GO-14 S5: set_http_request_body(0, orig_len, new) + content-length replace gives
correct upstream framing. Matrix: downstream {H1, h2c} x upstream {H1, h2c} (I-3)."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import go14  # noqa: E402

ORIG = '{"name":"widget","limit":"25"}'
EXPECT = '{"name":"widget","limit":25}'


def case(st, down: str, up: str):
    path = go14.GUARDED_H1 if up == "h1" else go14.GUARDED_H2
    http = "1.1" if down == "h1" else "2"
    h0 = go14.echo_hits(up)
    r = go14.req(path=path, data=ORIG, http=http, headers=["Content-Type: application/json"])
    h1 = go14.echo_hits(up)
    j = r.get("json") or {}
    hm = go14.header_map(j)
    cl = hm.get("content-length", [])
    te = hm.get("transfer-encoding", [])
    res = {
        "downstream": down, "upstream": up, "status": r.get("status"),
        "request_line": j.get("request_line"), "hit_delta": h1 - h0,
        "upstream_body": j.get("body_text"), "upstream_body_len": j.get("body_len"),
        "content_length_headers": cl, "transfer_encoding_headers": te,
        "x_go14_s5_orig_len": hm.get("x-go14-s5-orig-len"), "x_go14_s5_new_len": hm.get("x-go14-s5-new-len"),
        "x_go14_s5_body_size_arg": hm.get("x-go14-s5-body-size-arg"),
    }
    body_ok = j.get("body_text") == EXPECT
    # I-3: exactly one content-length, equal to the real body length, and no TE next to it
    cl_ok = len(cl) == 1 and cl[0].isdigit() and int(cl[0]) == j.get("body_len") == len(EXPECT)
    te_ok = not te
    orig_ok = hm.get("x-go14-s5-orig-len") == [str(len(ORIG))]
    res.update({"body_ok": body_ok, "content_length_ok": cl_ok, "no_transfer_encoding": te_ok,
                "orig_len_from_buffer_ok": orig_ok})
    res["ok"] = (r.get("status") == 200 and res["hit_delta"] == 1 and body_ok and cl_ok and te_ok and orig_ok)
    return res


def body(st: go14.Step):
    if not go14.wait_ready(30):
        return False, "Envoy not ready"
    sw = go14.set_slot("go14-probe", "s5", "v1")
    st.data["swap"] = sw
    if not sw["in_config_dump"]:
        return False, "ECDS update never appeared in /config_dump"
    go14.wait_for(lambda: "x-go14-s5-orig-len" in go14.header_map(go14.req(data=ORIG).get("json")), 15)
    rows = []
    for down in ("h1", "h2"):
        for up in ("h1", "h2"):
            res = case(st, down, up)
            st.log(json.dumps(res))
            rows.append(res)
    st.data["original"] = ORIG
    st.data["expected_upstream"] = EXPECT
    st.data["matrix"] = rows
    table = " | ".join(f"down={r['downstream']}/up={r['upstream']}:{'ok' if r['ok'] else 'FAIL'}" for r in rows)
    st.log(table)
    return all(r["ok"] for r in rows), table


if __name__ == "__main__":
    sys.exit(go14.run_step("S5", "set_http_request_body + content-length replace: upstream framing H1 and H2 (I-3)", body))
