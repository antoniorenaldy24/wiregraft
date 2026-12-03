#!/usr/bin/env python3
"""Write the ECDS resource file for ECDS Option F (stdlib only).

The file is a DiscoveryResponse holding one TypedExtensionConfig named
``wg.graft.slot1`` that wraps the Wasm HTTP filter config [VERIFY-BUILD].
The temp file is created in the SAME directory as the target and moved with
``os.replace`` (atomic rename), so Envoy's ``watched_directory`` fires.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

SLOT_NAME = "wg.graft.slot1"


def build(version: str, module: str, probe_mode: str | None = None, tag: str = "",
          allow_stop: str = "true", module_dir: str = "/etc/wg/modules") -> dict:
    if module == "wg-passthrough":
        configuration = json.dumps({"mode": "OFF"}, separators=(",", ":"))
        vm_id = "wg-passthrough"
    else:
        configuration = json.dumps({"mode": probe_mode or "s2", "tag": tag}, separators=(",", ":"))
        vm_id = f"{module}-{probe_mode or 's2'}-{tag or 'x'}"
    config: dict = {
        "name": module,
        "vm_config": {
            "vm_id": vm_id,
            "runtime": "envoy.wasm.runtime.v8",
            "code": {"local": {"filename": f"{module_dir}/{module}.wasm"}},
        },
        "configuration": {
            "@type": "type.googleapis.com/google.protobuf.StringValue",
            "value": configuration,
        },
        "failure_policy": "FAIL_OPEN",
    }
    if allow_stop in ("true", "false"):
        # field name confirmed in GO-14 S3 [VERIFY-BUILD]
        config["allow_on_headers_stop_iteration"] = allow_stop == "true"
    return {
        "version_info": version,
        "resources": [{
            "@type": "type.googleapis.com/envoy.config.core.v3.TypedExtensionConfig",
            "name": SLOT_NAME,
            "typed_config": {
                "@type": "type.googleapis.com/envoy.extensions.filters.http.wasm.v3.Wasm",
                "config": config,
            },
        }],
    }


def write_atomic(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.parent / f".{path.name}.tmp"       # same directory as the target
    with open(tmp, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(text)
        fh.flush()
        os.fsync(fh.fileno())
    os.chmod(tmp, 0o644)
    os.replace(tmp, path)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", required=True)
    ap.add_argument("--version", required=True)
    ap.add_argument("--module", default="wg-passthrough", choices=["wg-passthrough", "go14-probe"])
    ap.add_argument("--probe-mode", default=None)
    ap.add_argument("--tag", default="")
    ap.add_argument("--allow-stop", default="true", choices=["true", "false", "omit"])
    ap.add_argument("--module-dir", default="/etc/wg/modules")
    a = ap.parse_args(argv)
    doc = build(a.version, a.module, a.probe_mode, a.tag, a.allow_stop, a.module_dir)
    write_atomic(Path(a.out), json.dumps(doc, indent=2) + "\n")
    print(f"wrote {a.out} version_info={a.version} module={a.module}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
