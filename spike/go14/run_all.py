#!/usr/bin/env python3
"""Run GO-14 S1-S6 and S10 in order and write docs/GO/GO-14/summary.{md,json}.

Never touches docs/GO/STATUS.md: update it yourself after reviewing the evidence."""
import json
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import go14  # noqa: E402

STEPS = [("S1", "s01_boot.py"), ("S2", "s02_per_route.py"), ("S3", "s03_stop_iteration.py"),
         ("S4", "s04_eos_continue.py"), ("S5", "s05_framing.py"), ("S6", "s06_ecds_swap.py"),
         ("S10", "s10_body_size.py")]


def main() -> int:
    go14.EVIDENCE_DIR.mkdir(parents=True, exist_ok=True)
    here = Path(__file__).resolve().parent
    rows = []
    for sid, script in STEPS:
        print(f"=== {sid} ({script}) ===", flush=True)
        rc = subprocess.run([sys.executable, str(here / script)]).returncode
        f = go14.EVIDENCE_DIR / f"{sid}.json"
        doc = json.loads(f.read_text(encoding="utf-8")) if f.exists() else {}
        rows.append({"step": sid, "result": doc.get("result", "FAIL" if rc else "NO-EVIDENCE"),
                     "title": doc.get("title", ""), "note": doc.get("note", ""), "exit_code": rc,
                     "evidence": [f"{sid}.json", f"{sid}.log"]})
    env = go14.read_env()
    summary = {"generated_utc": go14.utc_now(), "label": "Live", "envoy_image": env.get("ENVOY_IMAGE", ""),
               "envoy_tag": env.get("ENVOY_TAG", ""), "steps": rows,
               "all_pass": all(r["result"] == "PASS" for r in rows)}
    (go14.EVIDENCE_DIR / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    md = ["# GO-14 spike summary", "",
          f"Generated {summary['generated_utc']} (label: Live). Envoy image: `{summary['envoy_image'] or 'not pinned'}`.",
          "", "| Step | Result | Note | Evidence |", "| --- | --- | --- | --- |"]
    for r in rows:
        note = r["note"].replace("|", "\\|")
        md.append(f"| {r['step']} | {r['result']} | {note} | {', '.join(f'`{e}`' for e in r['evidence'])} |")
    md += ["", "Results are verification evidence from this run only. `docs/GO/STATUS.md` is updated by hand.", ""]
    (go14.EVIDENCE_DIR / "summary.md").write_text("\n".join(md), encoding="utf-8")
    print("\n".join(f"{r['step']:>4} {r['result']}" for r in rows))
    print(f"summary: {go14.EVIDENCE_DIR / 'summary.md'}")
    return 0 if summary["all_pass"] else 1


if __name__ == "__main__":
    sys.exit(main())
