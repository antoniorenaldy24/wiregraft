#!/usr/bin/env python3
"""CI `check-kiro-dir` (REQ-K-07, design §10.4, §10.5, §10.9).

Checks that:
- `/.kiro` has `steering/` and `specs/`, and `ops/.kiro/steering/incident.md` exists;
- the nine spec folders of §10.5 each hold requirements.md, design.md and tasks.md;
- the steering files of §10.4 exist;
- none of these files is git-ignored, and all of them (plus KIRO-MAP.md) are tracked by git;
- KIRO-MAP.md has a non-empty Evidence cell in every feature row.

Run from the wiregraft repo root. Exit 1 on any failure.
"""
import pathlib
import re
import subprocess
import sys

SPEC_FOLDERS = [
    "graft-ir", "tokenizer", "wg-normalize", "wg-block", "envoy-data-plane",
    "verifier", "controller", "ui-console", "kiro-integration",
]
SPEC_FILES = ["requirements.md", "design.md", "tasks.md"]
STEERING = [
    ".kiro/steering/product.md", ".kiro/steering/tech.md", ".kiro/steering/security.md",
    ".kiro/steering/ui-ux.md", ".kiro/steering/release.md", "ops/.kiro/steering/incident.md",
]


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, text=True)


def main():
    errors = []
    for d in [".kiro", ".kiro/steering", ".kiro/specs", "ops/.kiro", "ops/.kiro/steering"]:
        if not pathlib.Path(d).is_dir():
            errors.append(f"missing directory {d}")
    required = list(STEERING)
    for folder in SPEC_FOLDERS:
        for f in SPEC_FILES:
            required.append(f".kiro/specs/{folder}/{f}")
    extra = sorted({p.name for p in pathlib.Path(".kiro/specs").iterdir() if p.is_dir()} - set(SPEC_FOLDERS)) if pathlib.Path(".kiro/specs").is_dir() else []
    if extra:
        print(f"note: spec folders not in §10.5: {', '.join(extra)}")
    for p in required:
        if not pathlib.Path(p).is_file():
            errors.append(f"missing {p}")
    files = [p for p in required + ["KIRO-MAP.md"] if pathlib.Path(p).is_file()]
    if git("rev-parse", "--is-inside-work-tree").returncode != 0:
        errors.append("not a git work tree")
    else:
        ignored = git("check-ignore", "--no-index", *files).stdout.split()
        for p in ignored:
            errors.append(f"{p} is git-ignored (/.kiro must be committed)")
        tracked = set(git("ls-files", "--", *files).stdout.split())
        for p in files:
            if p not in tracked:
                errors.append(f"{p} is not tracked by git")
    kiro_map = pathlib.Path("KIRO-MAP.md")
    if not kiro_map.is_file():
        errors.append("missing KIRO-MAP.md")
    else:
        rows = [l for l in kiro_map.read_text(encoding="utf-8").splitlines() if l.startswith("| ") and not l.startswith("| ---")]
        header = [c.strip() for c in rows[0].strip("|").split("|")] if rows else []
        if "Evidence" not in header:
            errors.append("KIRO-MAP.md has no Evidence column")
        else:
            col = header.index("Evidence")
            for r in rows[1:]:
                cells = [c.strip() for c in r.strip().strip("|").split("|")]
                if len(cells) <= col or not re.sub(r"[`\s]", "", cells[col]) or cells[col] in ("PBT-CE-",):
                    errors.append(f"KIRO-MAP.md row without evidence: {cells[0] if cells else r}")
    for e in errors:
        print(f"check-kiro-dir: {e}")
    if not errors:
        print(f"check-kiro-dir: ok ({len(SPEC_FOLDERS)} spec folders, {len(STEERING)} steering files, KIRO-MAP evidence present)")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
