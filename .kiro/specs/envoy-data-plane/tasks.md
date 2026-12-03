# Envoy Data Plane, GO-14 Spike, Performance Harness — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [ ] 1. `deploy/envoy.yaml.tmpl` per §7.2 with filter order tap → graft → router; render live/ref/graft
  - _Requirements: REQ-E-02, REQ-E-05_
  - _Gate: GO-14_
- [ ] 2. GO-14 S1–S6 scripts in `spike/go14/`; record PASS/FAIL per step with evidence in `docs/GO/STATUS.md` (cut-line decisions belong to the builder)
  - _Requirements: REQ-E-09, REQ-E-01, REQ-E-04, REQ-E-07_
  - _Gate: GO-3, GO-14_
- [ ] 3. GO-14 S7–S16 scripts; record evidence for D-07 and D-08
  - _Requirements: REQ-E-09_
  - _Gate: GO-14_
- [ ] 4. Exact route + method, per-route timeout, listener buffer limit, path normalization settings
  - _Requirements: REQ-E-03_
- [ ] 5. `local_reply_config` tagging `x-wiregraft-local`
  - _Requirements: REQ-E-06_
  - _Gate: GO-14_
- [ ] 6. Admin UDS + admin runtime layer + weighted clusters for retire
  - _Requirements: REQ-E-08_
  - _Gate: GO-14_
- [ ] 7. Effective-config hash tool + `policy/effective-config-diff.toml`
  - _Requirements: REQ-E-02_
  - _Gate: GO-14_
- [ ] 8. Load harness for §13 metrics; write `docs/BENCHMARKS.md`
  - _Requirements: REQ-E-10_
  - _Gate: GO-16_
- [ ] 9. GO-7: same module on unmodified upstream Envoy image
  - _Requirements: REQ-E-01_
  - _Gate: GO-7, GO-14_
  - _Priority: SHOULD_
