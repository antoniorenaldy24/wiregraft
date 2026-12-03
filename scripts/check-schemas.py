#!/usr/bin/env python3
"""CI `check-schemas`: schemas are valid Draft 2020-12, and the concrete SSOT examples validate.

Placeholders such as "<sha256>" in illustrative examples are replaced with a fixed non-empty hash first.
Run from the wiregraft repo root. Works on Windows and Linux.
"""
import glob
import json
import os
import re
import sys

from jsonschema import Draft202012Validator, FormatChecker
from referencing import Registry, Resource


def read_text(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def main():
    schemas = {}
    for path in sorted(glob.glob(os.path.join("schemas", "*.json"))):
        schema = json.loads(read_text(path))
        Draft202012Validator.check_schema(schema)
        schemas[os.path.basename(path)] = schema
    if not schemas:
        print("no schemas found under schemas/")
        return 1

    registry = Registry().with_resources(
        [(s["$id"], Resource.from_contents(s)) for s in schemas.values()]
        + [(name, Resource.from_contents(s)) for name, s in schemas.items()])

    ssot = read_text("SSOT-Kiroween.md")
    fill = "1" * 64

    def block_after(marker):
        i = ssot.index(marker)
        j = ssot.index("```json", i)
        k = ssot.index("```", j + 7)
        raw = re.sub(r'"<sha256[^"]*>"', f'"{fill}"', ssot[j + 7:k])
        return json.loads(raw)

    checks = [("### 5.1 IR", "graft-ir.v2.json"), ("### 14.6 SSE Event Contract", "sse-event.json")]
    bad = 0
    for marker, name in checks:
        validator = Draft202012Validator(schemas[name], registry=registry, format_checker=FormatChecker())
        for err in validator.iter_errors(block_after(marker)):
            print(f"{name}: {list(err.path)}: {err.message}")
            bad += 1
    print(f"{len(schemas)} schemas ok" if not bad else f"{bad} schema errors")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
