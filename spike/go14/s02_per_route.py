#!/usr/bin/env python3
"""GO-14 S2: ECDS Wasm filter disabled by default, enabled per route (disabled: false)."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import go14  # noqa: E402

N = 3


def body(st: go14.Step):
    if not go14.wait_ready(30):
        return False, "Envoy not ready (run S1 / compose up first)"
    sw = go14.set_slot("go14-probe", "s2", "v1")
    st.data["swap"] = sw
    st.log(f"slot -> probe s2: {sw}")
    if not sw["in_config_dump"]:
        return False, "ECDS update never appeared in /config_dump (see S6 for swap diagnostics)"

    # wait until the probe is live on the guarded route
    probe = go14.wait_for(lambda: "x-go14-ran" in go14.header_map(go14.req().get("json")), 15)
    st.log(f"probe active on guarded route: {probe}")

    before = go14.stat_sum("go14", r"go14\.s2_runs")
    guarded, unguarded = [], []
    for _ in range(N):
        guarded.append(go14.header_map(go14.req().get("json")))
    cases = [
        ("POST /other (default route)", dict(path="/other")),
        ("GET /api/v1/items (method mismatch)", dict(method="GET", data=None)),
        ("POST /api/v1/items/ (trailing slash, not exact)", dict(path="/api/v1/items/")),
    ]
    for label, kw in cases:
        r = go14.req(**kw)
        hm = go14.header_map(r.get("json"))
        unguarded.append({"case": label, "status": r.get("status"), "x-go14-ran": hm.get("x-go14-ran")})
    after = go14.stat_sum("go14", r"go14\.s2_runs")

    g_ok = all(h.get("x-go14-ran") == ["1"] for h in guarded)
    u_ok = all(u["x-go14-ran"] is None for u in unguarded)
    delta = after - before
    st.data.update({"guarded_requests": N, "guarded_ran_headers": [h.get("x-go14-ran") for h in guarded],
                    "unguarded": unguarded, "s2_runs_before": before, "s2_runs_after": after,
                    "s2_runs_delta": delta})
    st.log(f"guarded ok={g_ok} unguarded ok={u_ok} counter delta={delta} (expected {N})")
    ok = g_ok and u_ok and delta == N
    return ok, f"graft ran on guarded route only: guarded={g_ok}, unguarded_clean={u_ok}, counter_delta={delta}/{N}"


if __name__ == "__main__":
    sys.exit(go14.run_step("S2", "Per-route enable of the ECDS Wasm slot (I-6 counters)", body))
