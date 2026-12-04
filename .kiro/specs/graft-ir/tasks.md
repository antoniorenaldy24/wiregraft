# Graft IR and Tier Function — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [x] 1. Create `crates/graft-ir` with `#![forbid(unsafe_code)]`, types generated from `schemas/graft-ir.v2.json` (`typify`)
  - _Requirements: REQ-IR-01_
  - Done: `crates/graft-ir/build.rs` runs typify on `schemas/graft-ir.v2.json`; tests `tests/schema_diff.rs`, `tests/loader.rs::loader_agrees_with_the_canonical_schema` (`b524fc2`).
- [x] 2. Strict loader: duplicate-key rejection, 16 KiB / depth-16 limits, `deny_unknown_fields`, `ir_version` check
  - _Requirements: REQ-IR-01_
  - Done: `src/json.rs`, `src/validate.rs`; tests in `tests/loader.rs` (`b524fc2`).
- [x] 3. JCS (RFC 8785) serializer + `semantic_ir_sha256`; reject empty-input hash in every consumer
  - _Requirements: REQ-IR-02_
  - Done: `src/jcs.rs`, `src/hash.rs`; tests in `tests/canonical.rs`, incl. `empty_input_hash_is_rejected_everywhere` (`b524fc2`).
- [x] 4. Implement `tier(ir)` exactly per §5.2 with Normalize/Block tables as data; unknown → REFUSE
  - _Requirements: REQ-C-01, REQ-C-03, REQ-IR-04, REQ-IR-05_
  - _Gate: GO-4, GO-15_
  - Done: `src/tier.rs`, `src/tables.rs`; tests in `tests/tier.rs` (`b524fc2`). GO-4 and GO-15 did not pass (`docs/GO/STATUS.md`).
- [ ] 5. Property tests: totality (arbitrary JSON → never panics), soundness vs table, REFUSE on any mutation outside table; run in Kiro PBT (GO-15)
  - _Requirements: REQ-C-01_
  - _Gate: GO-4, GO-15_
- [x] 6. `behavior_sentence(ir)` + injectivity property (I-13b)
  - _Requirements: REQ-IR-06_
  - Done: `src/sentence.rs`; tests in `tests/sentence.rs` (`b524fc2`).
- [x] 7. Schema-amendment verification (keyed signature) for A2 triggers
  - _Requirements: REQ-A-02_
  - _Priority: SHOULD_
  - Done: `src/amendment.rs`; tests in `tests/amendment.rs` (`b524fc2`). The message layout is still [VERIFY-BUILD].
- [x] 8. Export the crate to `wg-gate`, `wg-api`, verifier, controller; CI asserts one version in `Cargo.lock`
  - _Requirements: REQ-C-01, REQ-C-02_
  - _Gate: GO-4, GO-11, GO-15_
  - Done: One workspace dependency for wg-gate, wg-controller (wg-api) and wg-verifier; `tests/workspace.rs::exactly_one_graft_ir_version_in_cargo_lock`, run by `.github/workflows/kiro-rust.yml` (no CI run recorded yet).
- [ ] 9. Golden IR fixtures: demo Normalize IR, Block A1 IR, Refuse clamp IR; commit under `ops/.kiro/specs/grafts/`
  - _Requirements: REQ-IR-03, REQ-C-02_
  - _Gate: GO-4, GO-11_
