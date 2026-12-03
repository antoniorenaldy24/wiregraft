#!/usr/bin/env python3
"""Write ops/openapi/sandbox-items.json: the sandbox OpenAPI document in the exact bytes
`wg_verifier::fixtures::openapi_bytes()` produces (serde_json compact form, keys sorted).

wg-gate and wg-mcp find the route schema by the SHA-256 of these bytes (the IR's
`openapi_spec_sha256`). The Rust test `crates/wg-gate/tests/gate.rs` checks the hash.

Usage: python scripts/gen-sandbox-openapi.py [--check]
"""
import hashlib
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "ops" / "openapi" / "sandbox-items.json"

MEDIA = "application/json"
DOC = {
    "openapi": "3.0.3",
    "info": {"title": "wiregraft sandbox", "version": "1"},
    "paths": {
        "/api/v1/items": {
            "post": {
                "requestBody": {"content": {MEDIA: {"schema": {
                    "type": "object",
                    "required": ["name", "limit"],
                    "additionalProperties": False,
                    "properties": {
                        "name": {"type": "string", "minLength": 1, "maxLength": 20},
                        "limit": {"type": "integer", "format": "int32", "minimum": 1, "maximum": 100},
                        "count": {"type": "integer", "format": "int64", "minimum": 0},
                        "nested": {"type": "object", "additionalProperties": False, "properties": {
                            "qty": {"type": "integer", "format": "int32", "minimum": 0, "maximum": 1000},
                        }},
                        "tags": {"type": "array", "maxItems": 3, "items": {"type": "string", "maxLength": 8}},
                        "id": {"type": "string", "readOnly": True},
                        "created_at": {"type": "string", "format": "date-time", "readOnly": True},
                    },
                }}}},
                "responses": {"201": {"content": {MEDIA: {"schema": {
                    "type": "object",
                    "additionalProperties": True,
                    "required": ["id"],
                    "properties": {"id": {"type": "string"}, "created_at": {"type": "string", "format": "date-time"}},
                }}}}},
            }
        }
    },
}


def render() -> bytes:
    return json.dumps(DOC, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def main() -> int:
    data = render()
    if "--check" in sys.argv[1:]:
        if not OUT.is_file() or OUT.read_bytes() != data:
            print(f"{OUT.relative_to(ROOT)} is stale; run scripts/gen-sandbox-openapi.py", file=sys.stderr)
            return 1
        print(f"ok {OUT.relative_to(ROOT)} sha256 {hashlib.sha256(data).hexdigest()}")
        return 0
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_bytes(data)
    print(f"wrote {OUT.relative_to(ROOT)} sha256 {hashlib.sha256(data).hexdigest()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
