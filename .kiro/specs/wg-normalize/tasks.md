# wg-normalize and wg-passthrough Interpreters — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [ ] 1. D-13 step 0: `crates/wg-abi` raw-ABI attempt (time-box 4 h of work), import allowlist check; record the R or S result for D-13 in `docs/GO/STATUS.md`
  - _Requirements: REQ-N-06, REQ-N-11_
  - _Gate: GO-2_
- [ ] 2. `wg-passthrough`: Continue everywhere, `wg.on_configure`, minimal imports
  - _Requirements: REQ-N-10_
- [ ] 3. State machine Idle/Buffering/Bypass/Done with modes OFF/OBSERVE/ENFORCE and shared eligibility
  - _Requirements: REQ-N-01, REQ-N-02, REQ-N-03_
  - _Gate: GO-14_
- [ ] 4. ENFORCE path: actual buffer length, `set_http_request_body(0, orig_len, new)`, `content-length` replace, `x-wiregraft-action`
  - _Requirements: REQ-N-04, REQ-B-03, REQ-N-05_
  - _Gate: GO-14_
- [ ] 5. Buffer accounting gauge with decrement on every termination incl. `on_done` (I-16)
  - _Requirements: REQ-S-01_
  - _Gate: GO-14_
- [ ] 6. Overflow, global and per-source caps → Bypass
  - _Requirements: REQ-S-02_
- [ ] 7. OBSERVE: streaming decision, correlation `decided/undetermined/aborted`, veto counter
  - _Requirements: REQ-O-01, REQ-N-07_
  - _Gate: GO-5, GO-14_
- [ ] 8. Self-expiry via `proxy_get_current_time_nanoseconds` (I-8, GO-6 5 s TTL clip)
  - _Requirements: REQ-S-03_
  - _Gate: GO-6_
- [ ] 9. Signed-request, encoding, idempotency passthrough
  - _Requirements: REQ-N-02, REQ-N-08_
- [ ] 10. Metrics with flat names + `stats_tags`
  - _Requirements: REQ-N-09_
- [ ] 11. Build pipeline: profile, `wasm-tools strip` provenance, feature validation, panic gate, no mutable globals lint; interpreter certificate request
  - _Requirements: REQ-N-11_
  - _Gate: GO-2_
- [ ] 12. Host-model state-machine PBT with random chunking and termination
  - _Requirements: REQ-S-01, REQ-N-03_
  - _Gate: GO-14_
