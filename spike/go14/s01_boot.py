#!/usr/bin/env python3
"""GO-14 S1: pinned Envoy boots with the template; /runtime shows the guard not false."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import go14  # noqa: E402


def body(st: go14.Step):
    ready = go14.wait_ready(90)
    st.log(f"ready (LIVE) = {ready}")
    st.data["ready"] = ready
    if not ready:
        st.data["envoy_logs_tail"] = go14.compose("logs", "--no-color", "--tail", "60", "envoy", check=False).stdout[-6000:]
        return False, "Envoy did not reach LIVE; see envoy_logs_tail in the evidence"

    info = go14.admin_json("/server_info")
    ver = go14.parse_envoy_version(info)
    st.data["server_info"] = {k: info.get(k) for k in ("version", "state", "hot_restart_version", "uptime_current_epoch")}
    st.log(f"version string: {info.get('version')} parsed={ver}")
    ver_ok = ver is not None and ver >= go14.MIN_ENVOY

    runtime = go14.admin_json("/runtime")
    key = "envoy.reloadable_features.filter_manager_forward_added_data_on_continue"
    entry = (runtime.get("entries") or {}).get(key)
    final = None if entry is None else str(entry.get("final_value")).lower()
    st.data["runtime_guard"] = {"key": key, "entry": entry, "final_value": final,
                                "layers": runtime.get("layers")}
    st.log(f"runtime guard {key} = {final}")
    guard_ok = final != "false"

    cfg = go14.admin("/config_dump")
    st.data["config_dump_bytes"] = len(cfg)
    st.data["has_ecds_slot"] = "wg.graft.slot1" in cfg
    st.data["has_tap_filter"] = "wg.tap.capture" in cfg
    st.log(f"config_dump has slot={st.data['has_ecds_slot']} tap={st.data['has_tap_filter']}")

    logs = go14.compose("logs", "--no-color", "envoy", check=False).stdout
    st.data["v8_log_lines"] = [l for l in logs.splitlines() if "v8" in l.lower()][:10]
    st.data["warn_error_lines"] = [l for l in logs.splitlines() if " error " in l.lower() or "[error]" in l.lower()][:20]

    mods = go14.tools("sh", "-c", "ls -l /run/wg /run/wg/ecds", check=False).stdout
    st.data["volume_listing"] = mods

    ok = ver_ok and guard_ok and st.data["has_ecds_slot"] and st.data["has_tap_filter"]
    note = f"Envoy {ver}, guard={final}, ecds_slot={st.data['has_ecds_slot']}, tap={st.data['has_tap_filter']}"
    if not ver_ok:
        note += " (version below 1.39.1 or unparsed)"
    return ok, note


if __name__ == "__main__":
    sys.exit(go14.run_step("S1", "Pinned Envoy boots with the template; runtime guard not false", body))
