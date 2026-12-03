# Operating Room UI — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [ ] 1. Event-log-first: TS types from `schemas/sse-event.json`; SSE client; JSONL replay loader
  - _Requirements: REQ-U-01, REQ-U-09_
  - _Gate: GO-10a_
- [ ] 2. Layout: header strip, stage, context panel, drawer (≤ 5 objects)
  - _Requirements: REQ-U-03_
  - _Gate: GO-17_
- [ ] 3. States S0–S4, S6, E1–E3; Approve gated by promotion event; S6 "Reset room" action
  - _Requirements: REQ-U-04_
  - _Gate: GO-17_
- [ ] 4. Two-cohort EKG + KPI tiles with n
  - _Requirements: REQ-U-02_
  - _Gate: GO-16_
- [ ] 5. Labels Live/Recorded/Replay; vocabulary lint on UI strings
  - _Requirements: REQ-U-05_
- [ ] 6. Rooms, pairing code display, idle reset, 30-min cap
  - _Requirements: REQ-U-08_
  - _Gate: GO-10a_
- [ ] 7. Drawer: Probe, Try to cheat, Evidence, Catalog
  - _Requirements: REQ-U-06, REQ-U-07_
  - _Gate: GO-4_
- [ ] 8. In-app approval card
  - _Requirements: REQ-U-10_
  - _Gate: GO-13_
- [ ] 9. Accessibility pass; prepare the GO-17 hallway-test script and checklist for external testers
  - _Requirements: REQ-U-11_
  - _Gate: GO-17_
- [ ] 10. Static replay hosting (works when VPS is down)
  - _Requirements: REQ-U-09_
  - _Gate: GO-10a_
