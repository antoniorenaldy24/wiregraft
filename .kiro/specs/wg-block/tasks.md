# wg-block Interpreter (SHOULD) — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

> Priority: the whole wg-block component is SHOULD; it never blocks the Normalize hero path.

- [ ] 1. Reuse tokenizer; Block table A1 (`invalid_utf8`, `json_syntax_error`)
  - _Requirements: REQ-A-01_
- [ ] 2. Local reply problem+json with `x-wiregraft-action: block`; never 422
  - _Requirements: REQ-A-03_
- [ ] 3. Empty-body evaluation after media/encoding checks (GO-14 S11)
  - _Requirements: REQ-A-04_
  - _Gate: GO-14_
- [ ] 4. OBSERVE without replies; caps/expiry per wg-normalize
  - _Requirements: REQ-A-05, REQ-A-06_
- [ ] 5. A2 triggers with signed amendment
  - _Requirements: REQ-A-02_
  - _Priority: COULD_
- [ ] 6. Run Block against the GO-1 row A backend and record the result for D-11 (labeling or omission is the builder's decision)
  - _Requirements: REQ-A-01_
  - _Gate: GO-1_
