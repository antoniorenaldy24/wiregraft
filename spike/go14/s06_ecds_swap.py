#!/usr/bin/env python3
"""GO-14 S6: ECDS swap (Option F) without restart; version visible in /config_dump.

Each swap writes a temp file in the SAME directory inside the wg-run volume and
renames it with os.replace (deploy/render_ecds.py), so watched_directory fires.
No-restart evidence: container PID (docker compose top), StartedAt/RestartCount
(docker inspect), hot_restart_version, uptime_current_epoch and restart epoch
(/server_info) before and after the swaps."""
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import go14  # noqa: E402


def snapshot():
    info = go14.admin_json("/server_info")
    up = re.match(r"(\d+)", str(info.get("uptime_current_epoch", "")))
    cid = go14.compose("ps", "-q", "envoy", check=False).stdout.strip()
    insp = {}
    if cid:
        p = go14.run(["docker", "inspect", "-f", "{{.State.StartedAt}}|{{.RestartCount}}|{{.State.Pid}}", cid], check=False)
        parts = p.stdout.strip().split("|")
        if len(parts) == 3:
            insp = {"started_at": parts[0], "restart_count": parts[1], "host_pid": parts[2]}
    top = go14.compose("top", "envoy", check=False).stdout
    pids = []
    for line in top.splitlines()[1:]:
        cols = line.split()
        if len(cols) > 1 and cols[1].isdigit() and "envoy" in line:
            pids.append(int(cols[1]))
    cmd = (info.get("command_line_options") or {})
    return {
        "hot_restart_version": info.get("hot_restart_version"),
        "uptime_current_epoch_s": int(up.group(1)) if up else None,
        "uptime_all_epochs": info.get("uptime_all_epochs"),
        "restart_epoch": cmd.get("restart_epoch"),
        "envoy_pids_in_container": sorted(pids),
        "docker": insp,
        "top_raw": top.strip(),
    }


def has_header(tag):
    hm = go14.header_map(go14.req().get("json"))
    return hm.get("x-go14-version") == [tag] if tag else "x-go14-version" not in hm


def body(st: go14.Step):
    if not go14.wait_ready(30):
        return False, "Envoy not ready"
    before = snapshot()
    st.data["before"] = before
    st.log(f"before: { {k: v for k, v in before.items() if k != 'top_raw'} }")

    steps = []

    def swap(label, module, mode=None, tag="", expect_tag=None):
        sw = go14.set_slot(module, mode, tag)
        eff = go14.wait_for(lambda: has_header(expect_tag), 15)
        onc = go14.stat_sum("on_configure", r"(^|\.)wg\.on_configure")
        row = {"label": label, "swap": sw, "behavior_changed": eff["ok"],
               "behavior_after_s": eff["after_s"], "wg_on_configure_total": onc,
               "go14_on_configure_total": go14.stat_sum("on_configure", r"go14\.on_configure")}
        st.log(json.dumps(row))
        steps.append(row)
        return row

    swap("passthrough (baseline)", "wg-passthrough", expect_tag=None)
    r1 = swap("probe v1", "go14-probe", "s2", "v1", expect_tag="v1")
    r2 = swap("probe v2", "go14-probe", "s2", "v2", expect_tag="v2")
    r3 = swap("back to passthrough", "wg-passthrough", expect_tag=None)
    st.data["swaps"] = steps

    after = snapshot()
    st.data["after"] = after
    st.log(f"after: { {k: v for k, v in after.items() if k != 'top_raw'} }")

    no_restart = (
        before["envoy_pids_in_container"] == after["envoy_pids_in_container"]
        and bool(after["envoy_pids_in_container"])
        and before["hot_restart_version"] == after["hot_restart_version"]
        and before["restart_epoch"] == after["restart_epoch"]
        and before["docker"].get("started_at") == after["docker"].get("started_at")
        and before["docker"].get("restart_count") == after["docker"].get("restart_count")
        and (after["uptime_current_epoch_s"] or 0) >= (before["uptime_current_epoch_s"] or 0)
    )
    st.data["no_restart"] = no_restart
    st.data["swap_latency_s"] = {s["label"]: s["swap"]["config_dump_s"] for s in steps}
    st.data["note_option"] = "ECDS Option F (path_config_source + watched_directory, atomic rename in the same directory)"
    ok = (r1["swap"]["in_config_dump"] and r2["swap"]["in_config_dump"]
          and r1["behavior_changed"] and r2["behavior_changed"] and r3["behavior_changed"] and no_restart)
    lat = ", ".join(f"{k}={v}s" for k, v in st.data["swap_latency_s"].items())
    return ok, f"no_restart={no_restart}; behavior v1={r1['behavior_changed']} v2={r2['behavior_changed']} back={r3['behavior_changed']}; config_dump latency: {lat}"


if __name__ == "__main__":
    sys.exit(go14.run_step("S6", "ECDS swap (Option F) without restart; version visible in /config_dump", body))
