# Kiro Integration — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [ ] 1. `wg-gate` binary per Appendix B.1 (exit 0/2 only)
  - _Requirements: REQ-K-03_
  - _Gate: GO-11_
- [ ] 2. Create the PreToolUse hooks in the Kiro IDE hook UI (saved as `ops/.kiro/hooks/wiregraft.json`, v1 format), compare with design §10.3, and test the matcher fallback
  - _Requirements: REQ-K-04_
  - _Gate: GO-11_
- [ ] 3. Permissions config from `ops/permissions.example.yaml`; T-PM1–T-PM3
  - _Requirements: REQ-K-05_
- [ ] 4. `kiro-ops` OS user hardening; T-P1–T-P5
  - _Requirements: REQ-K-06_
  - _Gate: GO-9_
- [ ] 5. `wiregraft` MCP server (5 tools, no enforce/approve/sign/revoke)
  - _Requirements: REQ-K-02_
- [ ] 6. Steering files, CI `check-kiro-dir`, `check-spec-first`, `check-ssot-split`, `check-schemas`, `check-steering-cites`
  - _Requirements: REQ-K-07_
- [ ] 7. GO-15 Kiro PBT on REQ-B-01/REQ-C-01, else reference model
  - _Requirements: REQ-K-08_
  - _Gate: GO-15_
- [ ] 8. `KIRO-MAP.md` with evidence per feature
  - _Requirements: REQ-K-07_
- [ ] 9. Power repo (`plugin.json`, `mcp.json`, `skills/`)
  - _Requirements: REQ-K-09_
  - _Priority: SHOULD_
