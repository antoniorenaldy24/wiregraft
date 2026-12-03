"""Reference model of `tier(ir)` (REQ-C-01, design §5.2), written from the spec, not from the Rust.

`tier(raw, schema, trusted)`:
- `raw`: the IR bytes, loaded strictly: at most 16 KiB, UTF-8, RFC 8259, no duplicate keys, nesting
  depth at most 16, no lone surrogate escapes, no NaN/Infinity.
- `schema`: dict (method, path, json_pointer) -> JSON type name ("integer", "string", ...); the
  route schema oracle.
- `trusted`: the set of keyed approver ids. The amendment oracle accepts a signature when the signer
  is trusted and `sig` is canonical padded base64 of exactly 64 bytes. (The cryptographic check
  itself is abstracted: the Rust side of the differential uses the same oracle.)

Returns "NORMALIZE", "BLOCK" or "REFUSE". Anything not matched is REFUSE.
"""
import base64
import binascii
import json

MAX_IR_BYTES = 16384
MAX_IR_DEPTH = 16
D_PTR = 8
MAX_TRANSFORMS = 4
EMPTY_SHA256 = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"

METHODS = {"GET", "POST", "PUT", "PATCH", "DELETE"}
OPS = {"int_from_lexical", "bool_from_lexical"}
KINDS = {"invalid_utf8", "json_syntax_error", "string_contains_nul", "json_depth_exceeds", "body_exceeds", "unsupported_content_encoding"}
A1_KINDS = {"invalid_utf8", "json_syntax_error"}

# Normalize table (§5.3): op -> required schema type. bool_from_lexical is COULD and not shipped.
NORMALIZE_TABLE = {"int_from_lexical": "integer"}
# Block table (§5.4): kind -> (group, needs_pointer, needs_limit).
BLOCK_TABLE = {
    "invalid_utf8": ("A1_SYNTAX", False, False),
    "json_syntax_error": ("A1_SYNTAX", False, False),
    "string_contains_nul": ("A2_CONTRACT", True, False),
    "json_depth_exceeds": ("A2_CONTRACT", False, True),
    "body_exceeds": ("A2_CONTRACT", False, True),
    "unsupported_content_encoding": ("A2_CONTRACT", False, False),
}

REFUSE, NORMALIZE, BLOCK = "REFUSE", "NORMALIZE", "BLOCK"


class Invalid(Exception):
    pass


# ------------------------------------------------------------------ strict load

def _no_dups(pairs):
    out = {}
    for k, v in pairs:
        if k in out:
            raise Invalid("duplicate key")
        out[k] = v
    return out


def _no_constants(name):
    raise Invalid(f"non-JSON constant {name}")


def _check_tree(v, depth):
    if isinstance(v, (dict, list)):
        depth += 1
        if depth > MAX_IR_DEPTH:
            raise Invalid("too deep")
        items = v.items() if isinstance(v, dict) else enumerate(v)
        for k, x in items:
            if isinstance(k, str):
                _check_str(k)
            _check_tree(x, depth)
    elif isinstance(v, str):
        _check_str(v)


def _check_str(s):
    if any(0xD800 <= ord(c) <= 0xDFFF for c in s):
        raise Invalid("lone surrogate")


def load_strict(raw):
    if len(raw) > MAX_IR_BYTES:
        raise Invalid("too large")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        raise Invalid("not UTF-8")
    try:
        v = json.loads(text, object_pairs_hook=_no_dups, parse_constant=_no_constants)
    except (ValueError, RecursionError) as e:
        raise Invalid(str(e))
    _check_tree(v, 0)
    return v


# ------------------------------------------------------------------ schema (graft-ir.v2.json) and typed load

def _is_int(v):
    return isinstance(v, int) and not isinstance(v, bool)


def _obj(v, required, allowed):
    if not isinstance(v, dict):
        raise Invalid("not an object")
    if any(k not in v for k in required) or any(k not in allowed for k in v):
        raise Invalid("properties")
    return v


def _str(v):
    if not isinstance(v, str):
        raise Invalid("not a string")
    return v


def _int(v, lo, hi):
    # The typed IR takes integer lexemes only (2.0 is refused).
    if not _is_int(v) or not lo <= v <= hi:
        raise Invalid("integer")
    return v


def pointer_tokens(p):
    """RFC 6901, depth 1..8: ^(/([^/~]|~[01])+){1,8}$ (tokens stay escaped)."""
    if not isinstance(p, str) or not p.startswith("/"):
        return None
    tokens = p[1:].split("/")
    if not 1 <= len(tokens) <= D_PTR:
        return None
    for t in tokens:
        if not t:
            return None
        i = 0
        while i < len(t):
            if t[i] == "~":
                if i + 1 >= len(t) or t[i + 1] not in "01":
                    return None
                i += 2
            else:
                i += 1
    return tokens


def _graft_id_ok(s):
    parts = s.split("-")
    return len(parts) == 3 and parts[0] == "graft" and len(parts[1]) == 8 and len(parts[2]) == 3 and (parts[1] + parts[2]).isascii() and (parts[1] + parts[2]).isdigit()


def _media_ok(s):
    allowed = set("abcdefghijklmnopqrstuvwxyz0123456789.+-")
    if s.count("/") != 1:
        return False
    a, b = s.split("/")
    return bool(a) and bool(b) and set(a) <= allowed and set(b) <= allowed


def validate(v):
    root = _obj(v, ["ir_version", "graft_id", "route_scope", "openapi_spec_sha256", "media_types", "action", "transforms", "policy"],
                {"ir_version", "graft_id", "route_scope", "openapi_spec_sha256", "media_types", "action", "transforms", "policy", "trigger", "schema_amendment"})
    if root["ir_version"] != "wiregraft.ir.v2":
        raise Invalid("version")
    if not _graft_id_ok(_str(root["graft_id"])):
        raise Invalid("graft_id")
    rs = _obj(root["route_scope"], ["method", "path"], {"method", "path"})
    if _str(rs["method"]) not in METHODS:
        raise Invalid("method")
    path = _str(rs["path"])
    if not path.startswith("/") or any(c in path for c in "?#*") or len(path) > 256:
        raise Invalid("path")
    sha = _str(root["openapi_spec_sha256"])
    if len(sha) != 64 or any(c not in "0123456789abcdef" for c in sha) or sha == EMPTY_SHA256:
        raise Invalid("sha")
    media = root["media_types"]
    if not isinstance(media, list) or not 1 <= len(media) <= 4:
        raise Invalid("media_types")
    seen = []
    for m in media:
        if not _media_ok(_str(m)) or m in seen:
            raise Invalid("media type")
        seen.append(m)
    action = root["action"]
    if action not in ("NORMALIZE", "BLOCK"):
        raise Invalid("action")
    ts = root["transforms"]
    if not isinstance(ts, list) or len(ts) > MAX_TRANSFORMS:
        raise Invalid("transforms")
    for t in ts:
        _obj(t, ["op", "json_pointer"], {"op", "json_pointer"})
        if not isinstance(t["op"], str) or t["op"] not in OPS or pointer_tokens(t["json_pointer"]) is None:
            raise Invalid("transform")
    group = None
    if "trigger" in root:
        tr = _obj(root["trigger"], ["group", "kind"], {"group", "kind", "json_pointer", "limit"})
        group, kind = tr["group"], tr["kind"]
        if not isinstance(group, str) or not isinstance(kind, str) or group not in ("A1_SYNTAX", "A2_CONTRACT") or kind not in KINDS:
            raise Invalid("trigger")
        if "json_pointer" in tr and pointer_tokens(tr["json_pointer"]) is None:
            raise Invalid("trigger pointer")
        if "limit" in tr:
            _int(tr["limit"], 1, 16_777_216)
        if (kind in A1_KINDS) != (group == "A1_SYNTAX"):
            raise Invalid("group/kind")
        if kind == "string_contains_nul" and "json_pointer" not in tr:
            raise Invalid("needs pointer")
        if kind in ("json_depth_exceeds", "body_exceeds") and "limit" not in tr:
            raise Invalid("needs limit")
    if "schema_amendment" in root:
        keys = ["description", "rule", "rejected_examples", "signer", "sig"]
        a = _obj(root["schema_amendment"], keys, set(keys))
        if not 1 <= len(_str(a["description"])) <= 500 or not 1 <= len(_str(a["rule"])) <= 500:
            raise Invalid("amendment text")
        ex = a["rejected_examples"]
        if not isinstance(ex, list) or not 1 <= len(ex) <= 16 or any(len(_str(e)) > 2048 for e in ex):
            raise Invalid("examples")
        if len(_str(a["signer"])) < 1:
            raise Invalid("signer")
        _str(a["sig"])
    keys = ["overflow", "content_encoding", "signed_requests", "max_spans", "ttl_seconds"]
    p = _obj(root["policy"], keys, set(keys))
    if not isinstance(p["overflow"], str) or p["overflow"] not in ("PASSTHROUGH", "REJECT_503") or p["content_encoding"] != "PASSTHROUGH" or p["signed_requests"] != "PASSTHROUGH":
        raise Invalid("policy enums")
    _int(p["max_spans"], 1, 64)
    _int(p["ttl_seconds"], 60, 86_400)
    if action == "NORMALIZE":
        if not ts or p["overflow"] != "PASSTHROUGH" or "trigger" in root or "schema_amendment" in root:
            raise Invalid("NORMALIZE constraints")
    else:
        if group is None or ts or (group == "A2_CONTRACT" and "schema_amendment" not in root):
            raise Invalid("BLOCK constraints")
    return root


# ------------------------------------------------------------------ tier

def pointer_matchable(p):
    tokens = pointer_tokens(p)
    return tokens is not None and len(tokens) <= D_PTR and all(t and "*" not in t and t != "-" and not (t.isascii() and t.isdigit()) for t in tokens)


def canonical_b64_len(sig):
    try:
        raw = base64.b64decode(sig.encode("ascii"), validate=True)
    except (UnicodeEncodeError, binascii.Error, ValueError):
        return None
    return len(raw) if base64.b64encode(raw).decode("ascii") == sig else None


def normalize_ok(ir, schema, table):
    p = ir["policy"]
    if (p["overflow"], p["content_encoding"], p["signed_requests"]) != ("PASSTHROUGH",) * 3:
        return False
    if "trigger" in ir or "schema_amendment" in ir:
        return False
    if not 1 <= len(ir["transforms"]) <= MAX_TRANSFORMS:
        return False
    rs = ir["route_scope"]
    seen = set()
    for t in ir["transforms"]:
        need = table.get(t["op"])
        ptr = t["json_pointer"]
        if need is None or not pointer_matchable(ptr) or ptr in seen:
            return False
        seen.add(ptr)
        if schema.get((rs["method"], rs["path"], ptr)) != need:
            return False
    return True


def block_ok(ir, trusted):
    if ir["transforms"] or "trigger" not in ir:
        return False
    tr = ir["trigger"]
    entry = BLOCK_TABLE.get(tr["kind"])
    if entry is None:
        return False
    group, needs_pointer, needs_limit = entry
    if group != tr["group"] or needs_pointer != ("json_pointer" in tr) or needs_limit != ("limit" in tr):
        return False
    if "json_pointer" in tr and not pointer_matchable(tr["json_pointer"]):
        return False
    if group == "A1_SYNTAX":
        return "schema_amendment" not in ir
    a = ir.get("schema_amendment")
    return a is not None and a["signer"] in trusted and canonical_b64_len(a["sig"]) == 64


def tier(raw, schema, trusted, bool_from_lexical=False):
    """`bool_from_lexical`: the COULD row is shipped (graft-ir feature `bool-from-lexical`)."""
    table = dict(NORMALIZE_TABLE, bool_from_lexical="boolean") if bool_from_lexical else NORMALIZE_TABLE
    try:
        ir = validate(load_strict(raw))
    except (Invalid, TypeError, KeyError, AttributeError, ValueError):
        # Total: anything the schema walk cannot accept is REFUSE (the differential catches a
        # model bug hiding here, because Rust would then disagree).
        return REFUSE
    if ir["action"] == "NORMALIZE":
        return NORMALIZE if normalize_ok(ir, schema, table) else REFUSE
    return BLOCK if block_ok(ir, trusted) else REFUSE
