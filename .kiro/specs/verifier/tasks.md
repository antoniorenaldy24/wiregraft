# Verifier (D2) — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [ ] 1. `wg-verifier` container (user `wgverify`, CPU-pinned), key as tmpfs secret
  - _Requirements: REQ-V-12_
  - _Gate: GO-9_
- [x] 2. Request intake: IR validation, tier recompute, interpreter cert check
  - _Requirements: REQ-V-03_
  - Done: `src/intake.rs::admit`; tests in `tests/intake_and_interp.rs` (`9314d4a`). Library only: `serve` answers `ping`.
- [x] 3. Generators: Gen_iid from schema (refuse unsupported keywords), Gen_directed incl. int32/int64 edges, corpus
  - _Requirements: REQ-V-01, REQ-V-04_
  - Done: `src/gen.rs`, `src/schema.rs`; tests in `tests/generators.rs` (`9314d4a`).
- [ ] 4. Envoy-vs-Envoy differential with `policy/normalization.toml`, both modes; I-3, I-6, I-7 matrix
  - _Requirements: REQ-V-06, REQ-B-02_
  - _Gate: GO-2_
- [ ] 5. I-14 with two reset backend instances, `policy/response-normalization.toml`
  - _Requirements: REQ-V-02_
  - _Gate: GO-1_
- [x] 6. DSSE signing per `schemas/graft-cert.json` and `schemas/interpreter-cert.json`; structured counterexample output
  - _Requirements: REQ-V-05, REQ-V-08, REQ-V-07_
  - _Gate: GO-2_
  - Done: `src/dsse.rs`, `src/cert.rs::certify_graft`, `src/interp.rs::certify_interpreter`; tests in `tests/certificates.rs` (`9314d4a`). No GO-2 certificate exists.
- [x] 7. Certificate cache labeled Recorded
  - _Requirements: REQ-V-09_
  - Done: `src/cache.rs` `CertCache` (label Recorded, original run time); tests in `tests/certificates.rs` (`9314d4a`).
- [ ] 8. Canary-string disk scan in GO-2
  - _Requirements: REQ-V-10_
  - _Gate: GO-2_
- [x] 9. oracle mutation testing; log survivors as PBT-CE
  - _Requirements: REQ-V-11_
  - _Priority: SHOULD_
  - Done: `src/mutants.rs` (native-model mutants), `log_survivors`; tests in `tests/security_and_mutation.rs` (`9314d4a`). The mutants run through the native differential, not Envoy [VERIFY-BUILD].
