#!/usr/bin/env python3
"""CI `check-spec-first` (REQ-K-07, §3.6 spec-first discipline, design §10.5).

For every component, the first commit that added its spec folder `.kiro/specs/<component>/` must be
an ancestor of (or the same commit as) the first commit that touched its implementation paths.
Implementation that is not committed yet passes (the spec exists first by construction). A spec
folder that was never committed while its implementation was is a failure.

Needs full history: a shallow clone is a failure (use `fetch-depth: 0` in CI).
Run from the wiregraft repo root. Exit 1 on any failure.
"""
import subprocess
import sys

# component -> implementation paths (directories or files)
COMPONENTS = {
    "graft-ir": ["crates/graft-ir"],
    "tokenizer": ["crates/tokenizer"],
    "wg-normalize": ["crates/wg-normalize", "crates/wg-abi", "crates/wg-passthrough", "scripts/build-wasm.ps1"],
    "wg-block": ["crates/wg-block"],
    "envoy-data-plane": ["deploy/envoy.yaml.tmpl", "deploy/render_envoy.py", "deploy/render_ecds.py", "spike/go14"],
    "verifier": ["crates/wg-verifier", "deploy/verifier"],
    "controller": ["crates/wg-controller", "deploy/controller"],
    "ui-console": ["ui"],
    "kiro-integration": [
        "crates/wg-gate", "crates/wg-mcp", "ops/hooks", "ops/hardening", "ops/.kiro/agents",
        "ops/.kiro/hooks", "powers", "scripts/pbt-reference",
    ],
}


def git(*args):
    r = subprocess.run(["git", *args], capture_output=True, text=True)
    return r.returncode, r.stdout.strip()


def first_commit(paths):
    """Oldest commit that touched any of `paths` (None if none did)."""
    code, out = git("log", "--format=%H", "--reverse", "--", *paths)
    if code != 0 or not out:
        return None
    return out.splitlines()[0]


def main():
    code, shallow = git("rev-parse", "--is-shallow-repository")
    if code != 0:
        print("check-spec-first: not a git repository")
        return 1
    if shallow == "true":
        print("check-spec-first: shallow clone; fetch the full history (actions/checkout fetch-depth: 0)")
        return 1
    bad = 0
    for comp, impl in COMPONENTS.items():
        spec = first_commit([f".kiro/specs/{comp}"])
        first_impl = first_commit(impl)
        if first_impl is None:
            state = "spec committed" if spec else "no spec commit yet"
            print(f"ok   {comp}: no committed implementation ({state})")
            continue
        if spec is None:
            print(f"FAIL {comp}: implementation {first_impl[:9]} committed but the spec folder never was")
            bad += 1
            continue
        rc, _ = git("merge-base", "--is-ancestor", spec, first_impl)
        if rc == 0:
            print(f"ok   {comp}: spec {spec[:9]} precedes implementation {first_impl[:9]}")
        else:
            print(f"FAIL {comp}: spec {spec[:9]} is not an ancestor of the first implementation commit {first_impl[:9]}")
            bad += 1
    print("check-spec-first: ok" if not bad else f"check-spec-first: {bad} component(s) violate spec-first")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
