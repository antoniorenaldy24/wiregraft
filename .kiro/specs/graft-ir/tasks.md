# Graft IR and Tier Function — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [ ] 1. Create `crates/graft-ir` with `#![forbid(unsafe_code)]`, types generated from `schemas/graft-ir.v2.json` (`typify`)
  - _Requirements: REQ-IR-01_
- [ ] 2. Strict loader: duplicate-key rejection, 16 KiB / depth-16 limits, `deny_unknown_fields`, `ir_version` check
  - _Requirements: REQ-IR-01_
- [ ] 3. JCS (RFC 8785) serializer + `semantic_ir_sha256`; reject empty-input hash in every consumer
  - _Requirements: REQ-IR-02_
- [ ] 4. Implement `tier(ir)` exactly per §5.2 with Normalize/Block tables as data; unknown → REFUSE
  - _Requirements: REQ-C-01, REQ-C-03, REQ-IR-04, REQ-IR-05_
  - _Gate: GO-4, GO-15_
- [ ] 5. Property tests: totality (arbitrary JSON → never panics), soundness vs table, REFUSE on any mutation outside table; run in Kiro PBT (GO-15)
  - _Requirements: REQ-C-01_
  - _Gate: GO-4, GO-15_
- [ ] 6. `behavior_sentence(ir)` + injectivity property (I-13b)
  - _Requirements: REQ-IR-06_
- [ ] 7. Schema-amendment verification (keyed signature) for A2 triggers
  - _Requirements: REQ-A-02_
  - _Priority: SHOULD_
- [ ] 8. Export the crate to `wg-gate`, `wg-api`, verifier, controller; CI asserts one version in `Cargo.lock`
  - _Requirements: REQ-C-01, REQ-C-02_
  - _Gate: GO-4, GO-11, GO-15_
- [ ] 9. Golden IR fixtures: demo Normalize IR, Block A1 IR, Refuse clamp IR; commit under `ops/.kiro/specs/grafts/`
  - _Requirements: REQ-IR-03, REQ-C-02_
  - _Gate: GO-4, GO-11_
