# GO-15 reference models (REQ-K-08 fallback)

REQ-K-08 asks first for Kiro IDE PBT on REQ-B-01 or REQ-C-01. **That has not been run yet**: it needs the Kiro IDE, and GO-15 stays open until a run is recorded in `KIRO-MAP.md`. If the IDE cannot run Rust, the requirement allows a Python reference model plus a Rust `proptest` differential. This folder is that fallback:

| File | What |
| --- | --- |
| `tier_ref.py` | `tier(ir)` written from §5.2 and `schemas/graft-ir.v2.json`: strict load, schema with `if/then`, the Normalize and Block tables, `pointer_matchable`, the oracles |
| `splice_ref.py` | The quote-splice planner written from REQ-B-01/B-04/B-05/TK-03 as a recursive-descent parser over bytes |
| `properties.py` | REQ-B-01 and REQ-C-01 stated as properties over the models. Uses Hypothesis when installed, else a seeded stdlib loop |
| `serve.py` | JSON-lines front end for the Rust differentials |

Rust differentials (CI, `WG_REQUIRE_PYTHON=1`):

- `crates/graft-ir/tests/reference_model.rs`: 4000 generated IRs (templates × field mutations × text damage). `tier_bytes` must equal `tier_ref.tier`.
- `crates/tokenizer/tests/reference_model.rs`: 4000 generated bodies and target sets. `plan()` must equal `splice_ref.plan`, both in outcome class and in the exact spans.

Both tests skip when no Python 3 is found, unless `WG_REQUIRE_PYTHON` is set. Set `WG_PYTHON` to choose the interpreter.

Shared oracles, so the comparison is about the logic:

- Route schema: a static `(method, path, pointer) -> type` table.
- Amendment signatures: the signer is in the trusted set and `sig` is canonical padded base64 of 64 bytes. The Ed25519 check itself is not modelled; `crates/graft-ir` tests it directly.

Outcome classes compared for the planner: `splice` (with spans), `nomatch`, `dup`, `spanlimit`, `depth` (the first error is nesting > 64), and `syntax` (any other first error). Syntax sub-classes are not compared.

Sanity check of the harness: during development, each model was deliberately broken once. The differential then failed: the planner model accepted `-0`/`007`, and the tier model accepted `*` in a pointer. Both models were restored afterwards.

Run:

```
python scripts/pbt-reference/properties.py --cases 400
cargo test -p graft-ir --test reference_model
cargo test -p tokenizer --test reference_model
```

Counterexamples go to `docs/PBT-COUNTEREXAMPLES.md` (`PBT-CE-<nnn>`).
