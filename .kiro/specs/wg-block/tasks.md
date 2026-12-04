# wg-block Interpreter (SHOULD) — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

> Priority: the whole wg-block component is SHOULD; it never blocks the Normalize hero path.

- [x] 1. Reuse tokenizer; Block table A1 (`invalid_utf8`, `json_syntax_error`)
  - _Requirements: REQ-A-01_
  - Done: `src/config.rs`, `src/eval.rs`, `src/stream.rs`; tests in `enforce.rs`, `config_and_units.rs`, `pbt.rs` (host model; not loaded in Envoy yet, `6793b43`).
- [x] 2. Local reply problem+json with `x-wiregraft-action: block`; never 422
  - _Requirements: REQ-A-03_
  - Done: `src/reply.rs`, `crates/wg-abi/src/local_reply.rs`; `config_and_units.rs::replies_are_problem_json_with_the_action_header_and_never_422`, `enforce.rs::no_trigger_ever_produces_a_422` (`6793b43`). GO-14 S8 not run.
- [ ] 3. Empty-body evaluation after media/encoding checks (GO-14 S11)
  - _Requirements: REQ-A-04_
  - _Gate: GO-14_
- [x] 4. OBSERVE without replies; caps/expiry per wg-normalize
  - _Requirements: REQ-A-05, REQ-A-06_
  - Done: Tests in `observe_and_lifecycle.rs` and `enforce.rs`: OBSERVE never replies; caps, expiry and slot accounting as in wg-normalize (`6793b43`).
- [x] 5. A2 triggers with signed amendment
  - _Requirements: REQ-A-02_
  - _Priority: COULD_
  - Done: A2 triggers are accepted only when `graft_ir::tier()` verifies a signed amendment; `config_and_units.rs::a2_needs_an_amendment_signed_by_a_configured_approver` (`6793b43`).
- [ ] 6. Run Block against the GO-1 row A backend and record the result for D-11 (labeling or omission is the builder's decision)
  - _Requirements: REQ-A-01_
  - _Gate: GO-1_
