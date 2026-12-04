# Streaming JSON Tokenizer and Splice Planner — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [x] 1. Byte-level streaming tokenizer with bounded carried state; UTF-8 validation; RFC 8259 syntax classes
  - _Requirements: REQ-TK-01, REQ-TK-02_
  - _Gate: GO-14_
  - Done: `src/scan.rs`, `src/utf8.rs`, `src/decision.rs`; tests in `tests/directed.rs`, `tests/hygiene.rs`, `tests/pbt.rs` (`e54523e`).
- [x] 2. Depth tracking `u16` + `checked_add`, `D_max = 64`, per-depth frame bitset
  - _Requirements: REQ-B-04_
  - Done: `scan.rs` (`u16` depth with `checked_add`), `config.rs` `D_MAX = 64`; `directed.rs::depth_64_is_allowed_and_65_bypasses`, `pbt.rs::depth_limit_is_exact` (`e54523e`).
- [x] 3. Key decoding into 64-byte buffer; lone surrogate and >64 byte → no match; duplicate-key detection
  - _Requirements: REQ-B-05_
  - Done: `config.rs` `KEY_MAX = 64`; key and duplicate tests in `directed.rs`, `pbt.rs::duplicates_always_disable` (`e54523e`).
- [x] 4. Splice planner for `int_from_lexical` (regex, range, 2^53−1, no backslash), `max_spans`
  - _Requirements: REQ-B-01, REQ-TK-04_
  - _Gate: GO-15_
  - Done: Planner in `scan.rs`, `config.rs` `IntRule`; `directed.rs::candidate_4_integer_edges`, `pbt.rs::integer_eligibility_matches_reference` (`e54523e`). GO-15 did not pass.
- [x] 5. In-place two-pointer compaction; no reserialization
  - _Requirements: REQ-TK-05_
  - Done: `src/compact.rs::compact_in_place`; `pbt.rs::compaction_matches_reference` (`e54523e`).
- [x] 6. Seeded PBT-CE committed to `docs/PBT-COUNTEREXAMPLES.md` (label `seeded`)
  - _Requirements: REQ-K-08_
  - _Gate: GO-15_
  - Done: PBT-CE-001 (`origin: seeded-fault`), pinned by `tests/mutants.rs` (`e54523e`).
- [x] 7. PBT: chunking equivalence (I-15) at every split offset; splice value preservation (I-2B); candidates #1–#11 as directed cases
  - _Requirements: REQ-TK-01, REQ-O-02, REQ-B-01, REQ-B-04, REQ-B-05_
  - _Gate: GO-14, GO-15_
  - Done: `tests/pbt.rs` (every split offset, `observe_equals_enforce`, `splice_preserves_values`) and directed candidates in `tests/directed.rs`; #9 and #10 in the wg-normalize host model (`e54523e`). Envoy-level runs (GO-14 S12, S15) not done.
- [ ] 8. Parser differential (serde_json + backend parser MUST; Python, Go SHOULD) (I-2B-D)
  - _Requirements: REQ-B-01_
  - _Gate: GO-15_
- [ ] 9. `cargo-fuzz` targets (tokenizer, planner) ≥ 2 CPU-hours each; panic gate clean
  - _Requirements: REQ-TK-06_
- [x] 10. `bool_from_lexical`
  - _Requirements: REQ-TK-03_
  - _Priority: COULD_
  - Done: `Op::Bool`; `directed.rs::bool_from_lexical_splices_exact_true_and_false` (`e54523e`). The tier table admits it only with the graft-ir feature `bool-from-lexical` (off by default).
