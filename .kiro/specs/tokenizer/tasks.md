# Streaming JSON Tokenizer and Splice Planner — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [ ] 1. Byte-level streaming tokenizer with bounded carried state; UTF-8 validation; RFC 8259 syntax classes
  - _Requirements: REQ-TK-01, REQ-TK-02_
  - _Gate: GO-14_
- [ ] 2. Depth tracking `u16` + `checked_add`, `D_max = 64`, per-depth frame bitset
  - _Requirements: REQ-B-04_
- [ ] 3. Key decoding into 64-byte buffer; lone surrogate and >64 byte → no match; duplicate-key detection
  - _Requirements: REQ-B-05_
- [ ] 4. Splice planner for `int_from_lexical` (regex, range, 2^53−1, no backslash), `max_spans`
  - _Requirements: REQ-B-01, REQ-TK-04_
  - _Gate: GO-15_
- [ ] 5. In-place two-pointer compaction; no reserialization
  - _Requirements: REQ-TK-05_
- [ ] 6. Seeded PBT-CE committed to `docs/PBT-COUNTEREXAMPLES.md` (label `seeded`)
  - _Requirements: REQ-K-08_
  - _Gate: GO-15_
- [ ] 7. PBT: chunking equivalence (I-15) at every split offset; splice value preservation (I-2B); candidates #1–#11 as directed cases
  - _Requirements: REQ-TK-01, REQ-O-02, REQ-B-01, REQ-B-04, REQ-B-05_
  - _Gate: GO-14, GO-15_
- [ ] 8. Parser differential (serde_json + backend parser MUST; Python, Go SHOULD) (I-2B-D)
  - _Requirements: REQ-B-01_
  - _Gate: GO-15_
- [ ] 9. `cargo-fuzz` targets (tokenizer, planner) ≥ 2 CPU-hours each; panic gate clean
  - _Requirements: REQ-TK-06_
- [ ] 10. `bool_from_lexical`
  - _Requirements: REQ-TK-03_
  - _Priority: COULD_
