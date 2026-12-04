"""Shared helpers for the GO-14 spike scripts (host side, stdlib only).

Everything that touches a Unix socket or the wg-run volume runs inside the
`tools` container via `docker compose exec`. Evidence goes ONLY to
docs/GO/GO-14/ (this module never touches docs/GO/STATUS.md).
"""
from __future__ import annotations

import json
import re
import subprocess
import sys
import time
import traceback
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPIKE = HERE.parent
REPO = SPIKE.parents[1]
COMPOSE_FILE = SPIKE / "docker-compose.yml"
EVIDENCE_DIR = REPO / "docs" / "GO" / "GO-14"
ECDS_FILE = "/run/wg/ecds/wg.graft.slot1.json"
ADMIN_SOCK = "/run/wg/envoy-admin.sock"
ENVOY_URL = "http://envoy:8080"
ECHO_H1 = "http://echo:8081"
ECHO_H2 = "http://echo:8082"
GUARDED_H1 = "/api/v1/items"       # guarded route -> echo h1
GUARDED_H2 = "/h2/api/v1/items"    # guarded route -> echo h2c (spike only)
MIN_ENVOY = (1, 39, 1)


class CmdError(RuntimeError):
    pass


def utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def run(cmd: list[str], input_text: str | None = None, timeout: int = 180, check: bool = True):
    p = subprocess.run(cmd, input=input_text, capture_output=True, text=True,
                       encoding="utf-8", errors="replace", timeout=timeout)
    if check and p.returncode != 0:
        raise CmdError(f"{' '.join(cmd)} -> rc={p.returncode}\n{p.stdout}\n{p.stderr}")
    return p


def compose(*args: str, **kw):
    return run(["docker", "compose", "-f", str(COMPOSE_FILE), *args], **kw)


def tools(*args: str, **kw):
    return compose("exec", "-T", "tools", *args, **kw)


def admin(path: str, timeout: int = 20) -> str:
    return tools("curl", "-sS", "--max-time", str(timeout), "--unix-socket", ADMIN_SOCK,
                 f"http://localhost{path}", timeout=timeout + 10).stdout


def admin_json(path: str):
    return json.loads(admin(path))


def client(*args: str, timeout: int = 60) -> dict:
    p = tools("python", "/spike/lib/client.py", *args, timeout=timeout)
    return json.loads(p.stdout.strip().splitlines()[-1])


def req(path: str = GUARDED_H1, method: str = "POST", data: str | None = '{"limit":"25"}',
        http: str = "1.1", headers: list[str] | None = None, base: str = ENVOY_URL) -> dict:
    a = ["req", "--url", base + path, "--method", method, "--http", http]
    if data is not None:
        a += ["--data", data]
    for h in headers or []:
        a += ["-H", h]
    return client(*a)


def echo_hits(which: str = "h1") -> int:
    base = ECHO_H1 if which == "h1" else ECHO_H2
    r = client("req", "--url", base + "/__hits", "--http", "1.1" if which == "h1" else "2")
    return int((r.get("json") or {}).get("hits", -1))


def header_map(echo_json: dict) -> dict:
    out: dict = {}
    for k, v in (echo_json or {}).get("headers", []):
        out.setdefault(k.lower(), []).append(v)
    return out


def wait_ready(timeout: int = 90) -> bool:
    end = time.time() + timeout
    while time.time() < end:
        try:
            if "LIVE" in admin("/ready", timeout=5):
                return True
        except Exception:
            pass
        time.sleep(1)
    return False


def stats(filter_substr: str) -> dict[str, int]:
    out: dict[str, int] = {}
    for line in admin(f"/stats?filter={filter_substr}").splitlines():
        name, _, val = line.partition(": ")
        if val.strip().isdigit():
            out[name.strip()] = int(val)
    return out


def stat_sum(filter_substr: str, name_regex: str) -> int:
    rx = re.compile(name_regex)
    return sum(v for k, v in stats(filter_substr).items() if rx.search(k))


def parse_envoy_version(server_info: dict) -> tuple[int, int, int] | None:
    m = re.search(r"/(\d+)\.(\d+)\.(\d+)(?:-\S+)?/", server_info.get("version", ""))
    return tuple(int(x) for x in m.groups()) if m else None


def set_slot(module: str, mode: str | None = None, tag: str = "", allow_stop: str = "true",
             timeout: int = 20) -> dict:
    """Swap the ECDS resource (Option F). The temp file is created in the same
    directory inside wg-run and renamed with os.replace (inside render_ecds.py)."""
    version = f"go14-{int(time.time() * 1000)}"
    # The tools container writes as root and the spike's Envoy runs as uid 101 ("other"), so the spike keeps
    # 0644; the demo stack and wg-controller use 0640 with a shared group.
    args = ["python", "/deploy/render_ecds.py", "--out", ECDS_FILE, "--version", version,
            "--module", module, "--allow-stop", allow_stop, "--mode", "0644"]
    if mode:
        args += ["--probe-mode", mode]
    if tag:
        args += ["--tag", tag]
    t0 = time.time()
    tools(*args)
    t_write = time.time() - t0
    seen = None
    t1 = time.time()
    while time.time() - t1 < timeout:
        if version in admin("/config_dump"):
            seen = time.time() - t1
            break
        time.sleep(0.1)
    return {"version": version, "module": module, "mode": mode, "tag": tag,
            "allow_stop": allow_stop, "write_s": round(t_write, 3),
            "config_dump_s": None if seen is None else round(seen, 3),
            "in_config_dump": seen is not None}


def wait_for(predicate, timeout: float = 15.0, interval: float = 0.25):
    end = time.time() + timeout
    t0 = time.time()
    last = None
    while time.time() < end:
        last = predicate()
        if last:
            return {"ok": True, "after_s": round(time.time() - t0, 3), "value": last}
        time.sleep(interval)
    return {"ok": False, "after_s": round(time.time() - t0, 3), "value": last}


def envoy_logs(since_unix: float) -> str:
    p = compose("logs", "--no-color", "--since", str(int(since_unix) - 1), "envoy", check=False)
    return p.stdout + p.stderr


def read_env() -> dict[str, str]:
    env = {}
    f = SPIKE / ".env"
    if f.exists():
        for line in f.read_text(encoding="utf-8").splitlines():
            if "=" in line and not line.lstrip().startswith("#"):
                k, _, v = line.partition("=")
                env[k.strip()] = v.strip()
    return env


class Step:
    def __init__(self, sid: str, title: str):
        self.sid, self.title = sid, title
        self.lines: list[str] = []
        self.data: dict = {}
        self.started = utc_now()

    def log(self, msg: str) -> None:
        line = f"[{datetime.now().strftime('%H:%M:%S')}] {msg}"
        self.lines.append(line)
        print(line, flush=True)

    def finish(self, passed: bool, note: str) -> int:
        EVIDENCE_DIR.mkdir(parents=True, exist_ok=True)
        env = read_env()
        doc = {
            "step": self.sid, "title": self.title, "result": "PASS" if passed else "FAIL",
            "note": note, "label": "Live", "started_utc": self.started, "finished_utc": utc_now(),
            "envoy_image": env.get("ENVOY_IMAGE", ""), "envoy_tag": env.get("ENVOY_TAG", ""),
            "data": self.data,
        }
        (EVIDENCE_DIR / f"{self.sid}.json").write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")
        (EVIDENCE_DIR / f"{self.sid}.log").write_text("\n".join(self.lines) + "\n", encoding="utf-8")
        print(f"{self.sid} {'PASS' if passed else 'FAIL'} - {self.title}: {note}", flush=True)
        return 0 if passed else 1


def run_step(sid: str, title: str, fn) -> int:
    """fn(step) -> (passed: bool, note: str). Exceptions become FAIL with a traceback in the log."""
    step = Step(sid, title)
    try:
        passed, note = fn(step)
    except Exception as exc:  # noqa: BLE001 - evidence must be written even on harness errors
        step.log(traceback.format_exc())
        passed, note = False, f"harness error: {exc}"
    return step.finish(bool(passed), note)


def main_guard(fn) -> None:
    sys.exit(fn())
