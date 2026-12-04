#!/usr/bin/env python3
"""Render deploy/envoy.yaml.tmpl for the live, ref and graft Envoys (REQ-E-02).

Stdlib only. Directives are whole lines: ``#@if NAME``, ``#@if !NAME``,
``#@else``, ``#@endif``. Placeholders are double-brace KEY tokens.

Defaults: ECDS Option G (ads_config) and the admin-driven tap (``admin_config``;
Envoy 1.39.1 aborts at start-up on a static streaming_grpc sink).
``--spike`` switches to ECDS Option F (path_config_source + watched_directory),
the file_per_tap sink, the h2c cluster and the second guarded route.
``--ecds f`` selects Option F without the rest of the spike changes.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_TEMPLATE = HERE / "envoy.yaml.tmpl"

# Only cluster addresses and the slot module may differ between roles
# (policy/effective-config-diff.toml lists them; that file is a later task).
ROLE_DEFAULTS = {
    "live": {"BUGGY_HOST": "backend-buggy", "BUGGY_PORT": "8080",
             "FIXED_HOST": "backend-fixed", "FIXED_PORT": "8080",
             "SLOT_MODULE": "wg-passthrough"},
    "ref": {"BUGGY_HOST": "ref-backend-buggy", "BUGGY_PORT": "8080",
            "FIXED_HOST": "ref-backend-fixed", "FIXED_PORT": "8080",
            "SLOT_MODULE": "wg-passthrough"},
    "graft": {"BUGGY_HOST": "graft-backend-buggy", "BUGGY_PORT": "8080",
              "FIXED_HOST": "graft-backend-fixed", "FIXED_PORT": "8080",
              "SLOT_MODULE": "wg-passthrough"},
}
COMMON = {
    "LISTEN_PORT": "8080",
    "MODULE_DIR": "/etc/wg/modules",
    # ECDS Option F. The file holds JSON and Envoy picks its parser by extension, so it is `.json`, the
    # name wg-controller's FileEcds writes (crates/wg-controller/src/ecds.rs, `ecds_file_name`).
    "ECDS_DIR": "/run/wg/ecds",
    "ECDS_PATH": "/run/wg/ecds/wg.graft.slot1.json",
    "H2_HOST": "echo",
    "H2_PORT": "8082",
}
SPIKE_VALUES = {
    "BUGGY_HOST": "echo", "BUGGY_PORT": "8081",
    "FIXED_HOST": "echo", "FIXED_PORT": "8081",
}
KNOWN_FLAGS = {"spike", "ecds_f", "ecds_g"}

_DIRECTIVE = re.compile(r"^\s*#@(if|else|endif)\b\s*(.*?)\s*$")
_PLACEHOLDER = re.compile(r"\{\{([A-Z0-9_]+)\}\}")


def make_flags(spike: bool, ecds: str | None) -> dict[str, bool]:
    if ecds is None:
        ecds = "f" if spike else "g"
    if ecds not in ("f", "g"):
        raise ValueError("ecds must be 'f' or 'g'")
    return {"spike": spike, "ecds_f": ecds == "f", "ecds_g": ecds == "g"}


def make_values(role: str, spike: bool, overrides: dict[str, str] | None = None) -> dict[str, str]:
    if role not in ROLE_DEFAULTS:
        raise ValueError(f"unknown role {role!r}")
    values = dict(COMMON)
    values.update(ROLE_DEFAULTS[role])
    if spike:
        values.update(SPIKE_VALUES)
    values.update(overrides or {})
    values.setdefault("SLOT_VM_ID", values["SLOT_MODULE"])
    return values


def render(template: str, flags: dict[str, bool], values: dict[str, str]) -> str:
    out: list[str] = []
    # stack entries: [unused, cond_value, in_else]
    stack: list[list[bool]] = []

    def active() -> bool:
        return all((not cond) if in_else else cond for _, cond, in_else in stack)

    for lineno, line in enumerate(template.splitlines(), 1):
        m = _DIRECTIVE.match(line)
        if m:
            kind, arg = m.group(1), m.group(2)
            if kind == "if":
                neg = arg.startswith("!")
                name = arg.lstrip("!").strip()
                if name not in KNOWN_FLAGS:
                    raise ValueError(f"line {lineno}: unknown flag {name!r}")
                stack.append([True, flags[name] != neg, False])
            elif kind == "else":
                if not stack or stack[-1][2]:
                    raise ValueError(f"line {lineno}: unexpected #@else")
                stack[-1][2] = True
            else:
                if not stack:
                    raise ValueError(f"line {lineno}: unexpected #@endif")
                stack.pop()
            continue
        if not active():
            continue

        def sub(mo: re.Match) -> str:
            key = mo.group(1)
            if key not in values:
                raise ValueError(f"line {lineno}: no value for placeholder {key}")
            return str(values[key])

        out.append(_PLACEHOLDER.sub(sub, line))
    if stack:
        raise ValueError("unterminated #@if block")
    return "\n".join(out) + "\n"


def render_role(role: str, spike: bool = False, ecds: str | None = None,
                overrides: dict[str, str] | None = None,
                template_path: Path = DEFAULT_TEMPLATE) -> str:
    text = Path(template_path).read_text(encoding="utf-8")
    return render(text, make_flags(spike, ecds), make_values(role, spike, overrides))


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--role", choices=sorted(ROLE_DEFAULTS), default="live")
    ap.add_argument("--spike", action="store_true", help="spike profile: ECDS F, file_per_tap, echo backends, h2c route")
    ap.add_argument("--ecds", choices=["f", "g"], help="ECDS option (default g; f with --spike)")
    ap.add_argument("--template", default=str(DEFAULT_TEMPLATE))
    ap.add_argument("--out", help="output file (default: stdout)")
    ap.add_argument("--set", dest="sets", action="append", default=[], metavar="KEY=VALUE")
    args = ap.parse_args(argv)

    overrides: dict[str, str] = {}
    for item in args.sets:
        if "=" not in item:
            ap.error(f"--set expects KEY=VALUE, got {item!r}")
        k, v = item.split("=", 1)
        overrides[k.strip()] = v
    try:
        text = render_role(args.role, args.spike, args.ecds, overrides, Path(args.template))
    except ValueError as exc:
        print(f"render error: {exc}", file=sys.stderr)
        return 2
    if args.out:
        out = Path(args.out)
        out.parent.mkdir(parents=True, exist_ok=True)
        with open(out, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(text)
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
