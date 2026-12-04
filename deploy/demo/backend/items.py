"""Request handling of the demo backends for ``POST /api/v1/items`` (stdlib only, no I/O).

The request schema is read from the OpenAPI contract (``ops/openapi/sandbox-items.json``) at start-up, so
the backends follow the same document the verifier and the controller hash. Status codes mirror the
verifier's model backend (``crates/wg-verifier/src/backend.rs``): 415 encoded or non-JSON body, 413 too
large, 400 unparseable JSON / too deep / NUL in a string, 422 schema violation, 201 with the request echoed
plus ``id`` and ``created_at``.

Modes:
- ``buggy``: an integer field must be a JSON integer. ``"limit": "25"`` is a 422.
- ``fixed``: an integer field also accepts a canonical lexical integer string, exactly the strings the
  graft's ``int_from_lexical`` rewrites: ``^(0|-?[1-9][0-9]*)$``, no escapes, inside the field's range.
  ``"025"``, ``"+25"``, ``" 25"``, ``"25.0"`` and ``"1e2"`` stay 422.
"""
from __future__ import annotations

import json
import re
from dataclasses import dataclass, field
from datetime import datetime, timezone

MAX_BODY = 1 << 20
MAX_DEPTH = 100
INT32 = (-(2**31), 2**31 - 1)
INT64 = (-(2**63), 2**63 - 1)
LEXICAL_INT = re.compile(r"0|-?[1-9][0-9]*")  # used with fullmatch: no trailing newline
MODES = ("buggy", "fixed")


@dataclass
class Node:
    """One schema node of the request body (the subset the sandbox contract uses)."""

    ty: str
    nullable: bool = False
    enum: list | None = None
    fmt: str | None = None
    minimum: int | float | None = None
    maximum: int | float | None = None
    min_len: int | None = None
    max_len: int | None = None
    min_items: int | None = None
    max_items: int | None = None
    props: dict = field(default_factory=dict)
    required: list = field(default_factory=list)
    additional: bool = True
    items: "Node | None" = None

    def int_bounds(self) -> tuple[int, int]:
        lo, hi = INT32 if self.fmt == "int32" else INT64
        if self.minimum is not None:
            lo = max(lo, int(self.minimum))
        if self.maximum is not None:
            hi = min(hi, int(self.maximum))
        return lo, hi


def node_from_schema(s: dict) -> Node:
    ty = s.get("type", "object")
    n = Node(
        ty=ty,
        nullable=bool(s.get("nullable", False)),
        enum=s.get("enum"),
        fmt=s.get("format"),
        minimum=s.get("minimum"),
        maximum=s.get("maximum"),
        min_len=s.get("minLength"),
        max_len=s.get("maxLength"),
        min_items=s.get("minItems"),
        max_items=s.get("maxItems"),
        required=list(s.get("required", [])),
        additional=s.get("additionalProperties", True) is not False,
    )
    n.props = {k: node_from_schema(v) for k, v in (s.get("properties") or {}).items()}
    if "items" in s:
        n.items = node_from_schema(s["items"])
    return n


def request_schema(spec: dict, method: str = "post", path: str = "/api/v1/items") -> Node:
    op = spec["paths"][path][method.lower()]
    return node_from_schema(op["requestBody"]["content"]["application/json"]["schema"])


def load_spec(path: str) -> Node:
    with open(path, "rb") as fh:
        return request_schema(json.loads(fh.read().decode("utf-8")))


class Reject(Exception):
    def __init__(self, status: int, error: str):
        super().__init__(error)
        self.status = status
        self.error = error


def _no_constants(name: str):
    raise ValueError(f"{name} is not JSON")


def _depth(v, d: int = 1) -> int:
    if isinstance(v, dict):
        return max([d] + [_depth(x, d + 1) for x in v.values()])
    if isinstance(v, list):
        return max([d] + [_depth(x, d + 1) for x in v])
    return d


def _strings_ok(v) -> bool:
    """No NUL (the model backend refuses it) and no lone surrogate (serde_json refuses those escapes)."""
    if isinstance(v, str):
        return "\x00" not in v and not any(0xD800 <= ord(c) <= 0xDFFF for c in v)
    if isinstance(v, dict):
        return all(_strings_ok(k) and _strings_ok(x) for k, x in v.items())
    if isinstance(v, list):
        return all(_strings_ok(x) for x in v)
    return True


def parse_body(body: bytes):
    try:
        text = body.decode("utf-8")
        value = json.loads(text, parse_constant=_no_constants)
    except (UnicodeDecodeError, ValueError, RecursionError):
        raise Reject(400, "bad json")
    if _depth(value) > MAX_DEPTH or not _strings_ok(value):
        raise Reject(400, "bad json")
    return value


def _is_int(v) -> bool:
    return isinstance(v, int) and not isinstance(v, bool)


def coerce(node: Node, value, mode: str):
    """Validate ``value`` against ``node``; return it (``fixed`` turns lexical integers into ints) or raise 422."""
    bad = Reject(422, "schema")
    if value is None:
        if node.nullable:
            return None
        raise bad
    if node.ty == "integer":
        if mode == "fixed" and isinstance(value, str) and LEXICAL_INT.fullmatch(value):
            value = int(value)
        if not _is_int(value):
            raise bad
        lo, hi = node.int_bounds()
        if not lo <= value <= hi:
            raise bad
    elif node.ty == "number":
        if not (_is_int(value) or isinstance(value, float)):
            raise bad
        if (node.minimum is not None and value < node.minimum) or (node.maximum is not None and value > node.maximum):
            raise bad
    elif node.ty == "string":
        if not isinstance(value, str):
            raise bad
        if (node.min_len is not None and len(value) < node.min_len) or (node.max_len is not None and len(value) > node.max_len):
            raise bad
    elif node.ty == "boolean":
        if not isinstance(value, bool):
            raise bad
    elif node.ty == "array":
        if not isinstance(value, list):
            raise bad
        if (node.min_items is not None and len(value) < node.min_items) or (node.max_items is not None and len(value) > node.max_items):
            raise bad
        if node.items is not None:
            value = [coerce(node.items, x, mode) for x in value]
    elif node.ty == "object":
        if not isinstance(value, dict):
            raise bad
        if any(r not in value for r in node.required):
            raise bad
        out = {}
        for k, x in value.items():
            child = node.props.get(k)
            if child is None:
                if not node.additional:
                    raise bad
                out[k] = x
            else:
                out[k] = coerce(child, x, mode)
        value = out
    else:
        raise bad
    if node.enum is not None and value not in node.enum:
        raise bad
    return value


@dataclass
class Backend:
    schema: Node
    mode: str
    counter: int = 0

    def __post_init__(self):
        if self.mode not in MODES:
            raise ValueError(f"mode must be one of {MODES}")

    def handle(self, content_type: str | None, content_encoding: str | None, body: bytes) -> tuple[int, dict]:
        """One ``POST /api/v1/items``: (status, JSON body)."""
        try:
            if content_encoding and content_encoding.strip().lower() != "identity":
                raise Reject(415, "unsupported content-encoding")
            essence = (content_type or "").split(";", 1)[0].strip().lower()
            if essence != "application/json":
                raise Reject(415, "unsupported media type")
            if len(body) > MAX_BODY:
                raise Reject(413, "body too large")
            value = coerce(self.schema, parse_body(body), self.mode)
        except Reject as r:
            return r.status, {"error": r.error}
        self.counter += 1
        out = dict(value)
        out["id"] = f"{self.mode}-{self.counter}"
        out["created_at"] = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        return 201, out
