#!/usr/bin/env python3
"""REQ-B-01 and REQ-C-01 as properties over the reference models (GO-15 fallback, REQ-K-08).

Each property takes a `random.Random` and checks one statement of the requirement on a generated
case. The runner uses Hypothesis when it is installed (it drives the Random, so failures shrink),
and otherwise a seeded stdlib loop, so the same properties run everywhere:

    python scripts/pbt-reference/properties.py [--cases N] [--seed S]

A failing case is printed in full; log it in docs/PBT-COUNTEREXAMPLES.md as PBT-CE-<nnn>.
The Rust side of the differential is crates/{graft-ir,tokenizer}/tests/reference_model.rs.
"""
import argparse
import base64
import copy
import json
import os
import random
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import splice_ref  # noqa: E402
import tier_ref  # noqa: E402

MAX_SAFE = 2 ** 53 - 1
SPEC_SHA = "a" * 64
ROUTE = ("POST", "/api/v1/items")
SCHEMA = {
    (*ROUTE, "/limit"): "integer",
    (*ROUTE, "/count"): "integer",
    (*ROUTE, "/nested/qty"): "integer",
    (*ROUTE, "/name"): "string",
    (*ROUTE, "/flag"): "boolean",
}
TRUSTED = {"builder"}
SIG64 = base64.b64encode(bytes(range(64))).decode()


# ------------------------------------------------------------------ generators

def canonical_int(r):
    choice = r.random()
    if choice < 0.2:
        return "0"
    mag = r.choice([r.randint(1, 9), r.randint(1, 1000), r.randint(1, MAX_SAFE), r.randint(MAX_SAFE + 1, 2 ** 64 + 5)])
    return ("-" if r.random() < 0.3 else "") + str(mag)


def non_canonical_int(r):
    n = str(r.randint(0, 999))
    return r.choice([
        "0" + n, "-0", "+" + n, " " + n, n + " ", n + ".0", n + "e1", "", "-", "0x1" + n, "1_000",
        "\\u003" + str(r.randint(0, 9)), n + "\\n", "\uff11",
    ])


def base_ir(action="NORMALIZE"):
    return {
        "ir_version": "wiregraft.ir.v2",
        "graft_id": "graft-20261203-001",
        "route_scope": {"method": ROUTE[0], "path": ROUTE[1]},
        "openapi_spec_sha256": SPEC_SHA,
        "media_types": ["application/json"],
        "action": action,
        "transforms": [{"op": "int_from_lexical", "json_pointer": "/limit"}] if action == "NORMALIZE" else [],
        "policy": {"overflow": "PASSTHROUGH", "content_encoding": "PASSTHROUGH", "signed_requests": "PASSTHROUGH", "max_spans": 16, "ttl_seconds": 86400},
    }


def block_ir(r):
    kind = r.choice(sorted(tier_ref.BLOCK_TABLE))
    group, needs_pointer, needs_limit = tier_ref.BLOCK_TABLE[kind]
    ir = base_ir("BLOCK")
    ir["trigger"] = {"group": group, "kind": kind}
    if needs_pointer:
        ir["trigger"]["json_pointer"] = "/name"
    if needs_limit:
        ir["trigger"]["limit"] = r.randint(1, 4096)
    if group == "A2_CONTRACT":
        ir["schema_amendment"] = {"description": "d", "rule": "r", "rejected_examples": ["x"], "signer": "builder", "sig": SIG64}
    return ir


def enc(v):
    return json.dumps(v, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


# ------------------------------------------------------------------ REQ-B-01 properties

def prop_b01_canonical_in_range_is_spliced(r):
    """REQ-B-01.1: a canonical quoted integer within the rule gets exactly its two quote offsets."""
    lex = canonical_int(r)
    v = int(lex)
    lo, hi = sorted([r.randint(-1000, 1000), r.randint(-1000, 1000)]) if r.random() < 0.5 else (-(2 ** 63), 2 ** 63 - 1)
    exact = r.random() < 0.3
    key = r.choice(["limit", "count", "q"])
    prefix = r.choice(["", '"name":"a",', '"x":[1,{"limit":"9"}],'])
    body = ("{" + prefix + '"' + key + '":"' + lex + '"}').encode()
    t = {"pointer": "/" + key, "op": "int", "min": lo, "max": hi, "int64_exact": exact}
    got = splice_ref.plan(body, [t], 4)
    blo, bhi = (max(lo, -(2 ** 63)), min(hi, 2 ** 63 - 1)) if exact else (max(lo, -MAX_SAFE), min(hi, MAX_SAFE))
    expect_span = abs(v) <= 2 ** 64 - 1 and blo <= v <= bhi
    if expect_span:
        open_q = body.rindex(b'"' + lex.encode() + b'"')
        assert got == {"outcome": "splice", "spans": [[open_q, open_q + len(lex) + 1]]}, (body, t, got)
    else:
        assert got == {"outcome": "nomatch"}, (body, t, got)


def prop_b01_non_canonical_is_never_spliced(r):
    """REQ-B-01.2: anything else at a declared pointer gets no span."""
    lex = non_canonical_int(r)
    body = ('{"limit":"' + lex + '"}').encode()
    got = splice_ref.plan(body, [{"pointer": "/limit", "op": "int"}], 4)
    assert got["outcome"] in ("nomatch", "syntax"), (body, got)


def random_doc(r, depth=0):
    if depth > 3 or r.random() < 0.3:
        return r.choice([canonical_int(r), non_canonical_int(r), int(canonical_int(r)) if r.random() < 0.5 else "x", None, True, [1, "2"]])
    return {r.choice(["limit", "count", "nested", "qty", "name", "a"]): random_doc(r, depth + 1) for _ in range(r.randint(0, 4))}


def prop_b01_splice_preserves_values_and_other_bytes(r):
    """REQ-B-01.3: value(out) == lexical_value(in) for declared fields; every other byte unchanged."""
    doc = random_doc(r)
    body = enc(doc)
    targets = [{"pointer": p, "op": "int"} for p in r.sample(["/limit", "/count", "/nested/qty", "/a/limit"], r.randint(1, 3))]
    got = splice_ref.plan(body, targets, 64)
    if got["outcome"] != "splice":
        return
    removed = {i for span in got["spans"] for i in span}
    assert all(body[i:i + 1] == b'"' for i in removed), (body, got)
    out = bytes(b for i, b in enumerate(body) if i not in removed)
    before, after = json.loads(body), json.loads(out)

    def walk(a, b, path):
        if isinstance(a, dict):
            assert isinstance(b, dict) and list(a) == list(b)
            for k in a:
                walk(a[k], b[k], path + "/" + k)
        elif isinstance(a, str) and isinstance(b, int) and not isinstance(b, bool):
            assert path in {t["pointer"] for t in targets} and int(a) == b, (path, a, b)
        else:
            assert a == b, (path, a, b)

    walk(before, after, "")


def prop_b01_dup_and_span_limit_give_no_spans(r):
    lex = str(r.randint(1, 99))
    dup = ('{"limit":"' + lex + '","limit":"' + lex + '"}').encode()
    assert splice_ref.plan(dup, [{"pointer": "/limit", "op": "int"}], 4) == {"outcome": "dup"}
    many = ("{" + ",".join(f'"k{i}":{{"limit":"{lex}"}}' for i in range(3)) + "}").encode()
    t = [{"pointer": f"/k{i}/limit", "op": "int"} for i in range(3)]
    assert splice_ref.plan(many, t, 2) == {"outcome": "spanlimit"}
    assert splice_ref.plan(many, t, 3)["outcome"] == "splice"


def prop_b04_depth_over_64_bypasses(r):
    n = r.randint(1, 80)
    body = ("[" * n + "]" * n).encode()
    assert splice_ref.plan(body, [{"pointer": "/a", "op": "int"}], 1)["outcome"] == ("depth" if n > 64 else "nomatch")


# ------------------------------------------------------------------ REQ-C-01 properties

def prop_c01_total_and_deterministic(r):
    """REQ-C-01.1/.2: defined on every input, one of three values, same answer twice."""
    if r.random() < 0.5:
        raw = bytes(r.randint(0, 255) for _ in range(r.randint(0, 64)))
    else:
        raw = bytearray(enc(base_ir() if r.random() < 0.5 else block_ir(r)))
        for _ in range(r.randint(0, 3)):
            if raw:
                raw[r.randrange(len(raw))] = r.randint(0, 255)
        raw = bytes(raw)
    t1 = tier_ref.tier(raw, SCHEMA, TRUSTED)
    assert t1 in ("NORMALIZE", "BLOCK", "REFUSE")
    assert t1 == tier_ref.tier(raw, SCHEMA, TRUSTED)


def prop_c01_table_rows(r):
    """§5.2: the shipped Normalize row and every Block row are accepted as built."""
    ir = base_ir()
    ir["transforms"] = [{"op": "int_from_lexical", "json_pointer": p} for p in r.sample(["/limit", "/count", "/nested/qty"], r.randint(1, 3))]
    assert tier_ref.tier(enc(ir), SCHEMA, TRUSTED) == "NORMALIZE"
    assert tier_ref.tier(enc(block_ir(r)), SCHEMA, TRUSTED) == "BLOCK"


def prop_c01_anything_unmatched_is_refuse(r):
    """REQ-C-01.3: an unmatched field, operator, trigger or combination is REFUSE."""
    ir = base_ir() if r.random() < 0.5 else block_ir(r)
    edits = [
        lambda v: v.__setitem__("tier", "NORMALIZE"),
        lambda v: v.__setitem__("extra", 1),
        lambda v: v["policy"].__setitem__("max_spans", 16.0),
        lambda v: v["policy"].__setitem__("content_encoding", "DECODE"),
        lambda v: v.__setitem__("ir_version", "wiregraft.ir.v3"),
        lambda v: v["route_scope"].__setitem__("path", "/api/v1/items*"),
    ]
    if ir["action"] == "NORMALIZE":
        edits += [
            lambda v: v["transforms"].__setitem__(0, {"op": "bool_from_lexical", "json_pointer": "/flag"}),
            lambda v: v["transforms"].__setitem__(0, {"op": "clamp_to_range", "json_pointer": "/limit"}),
            lambda v: v["transforms"].__setitem__(0, {"op": "int_from_lexical", "json_pointer": "/name"}),
            lambda v: v["transforms"].__setitem__(0, {"op": "int_from_lexical", "json_pointer": "/tags/0"}),
            lambda v: v["transforms"].append({"op": "int_from_lexical", "json_pointer": "/limit"}),
            lambda v: v["policy"].__setitem__("overflow", "REJECT_503"),
        ]
    elif "schema_amendment" in ir:
        edits += [
            lambda v: v["schema_amendment"].__setitem__("signer", "agent"),
            lambda v: v["schema_amendment"].__setitem__("sig", SIG64[:-2]),
            lambda v: v.pop("schema_amendment"),
        ]
    else:
        edits += [lambda v: v.__setitem__("schema_amendment", {"description": "d", "rule": "r", "rejected_examples": ["x"], "signer": "builder", "sig": SIG64})]
    bad = copy.deepcopy(ir)
    r.choice(edits)(bad)
    assert tier_ref.tier(enc(bad), SCHEMA, TRUSTED) == "REFUSE", bad


PROPERTIES = [
    prop_b01_canonical_in_range_is_spliced,
    prop_b01_non_canonical_is_never_spliced,
    prop_b01_splice_preserves_values_and_other_bytes,
    prop_b01_dup_and_span_limit_give_no_spans,
    prop_b04_depth_over_64_bypasses,
    prop_c01_total_and_deterministic,
    prop_c01_table_rows,
    prop_c01_anything_unmatched_is_refuse,
]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cases", type=int, default=300)
    ap.add_argument("--seed", type=int, default=20261203)
    args = ap.parse_args()
    try:
        from hypothesis import given, settings, strategies as st, HealthCheck
    except ImportError:
        given = None
    failed = 0
    for prop in PROPERTIES:
        try:
            if given is not None:
                runner = settings(max_examples=args.cases, deadline=None, suppress_health_check=list(HealthCheck), derandomize=True)(given(st.randoms(use_true_random=False))(prop))
                runner()
                engine = "hypothesis"
            else:
                rnd = random.Random(f"{args.seed}:{prop.__name__}")
                for _ in range(args.cases):
                    prop(random.Random(rnd.getrandbits(64)))
                engine = f"stdlib random, seed {args.seed}"
            print(f"ok   {prop.__name__} ({args.cases} cases, {engine})")
        except AssertionError as e:
            failed += 1
            print(f"FAIL {prop.__name__}: {e!r}")
    print("properties: ok" if not failed else f"properties: {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
