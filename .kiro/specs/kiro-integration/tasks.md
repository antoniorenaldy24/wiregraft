# Kiro Integration — Tasks

> Hand-written. Requirements: `requirements.md`. Design: `design.md`. Execute tasks in dependency order; ignore calendar dates and never apply a cut line unless explicitly instructed.

- [x] 1. `wg-gate` binary per Appendix B.1 (exit 0/2 only)
  - _Requirements: REQ-K-03_
  - _Gate: GO-11_
  - Done: `crates/wg-gate` (exit 0/2 only); tests in `crates/wg-gate/tests/` (`0d9a0da`). GO-11 (the gate firing in the IDE) is not evidenced.
- [ ] 2. Create the PreToolUse hooks in the Kiro IDE hook UI (saved as `ops/.kiro/hooks/wiregraft.json`, v1 format), compare with design §10.3, and test the matcher fallback
  - _Requirements: REQ-K-04_
  - _Gate: GO-11_
- [ ] 3. Permissions config from `ops/permissions.example.yaml`; T-PM1–T-PM3
  - _Requirements: REQ-K-05_
- [ ] 4. `kiro-ops` OS user hardening; T-P1–T-P5
  - _Requirements: REQ-K-06_
  - _Gate: GO-9_
- [x] 5. `wiregraft` MCP server (5 tools, no enforce/approve/sign/revoke)
  - _Requirements: REQ-K-02_
  - Done: `crates/wg-mcp` (exactly 5 tools); tests in `crates/wg-mcp/tests/` (`0d9a0da`). Not connected in the IDE yet.
- [x] 6. Steering files, CI `check-kiro-dir`, `check-spec-first`, `check-ssot-split`, `check-schemas`, `check-steering-cites`
  - _Requirements: REQ-K-07_
  - Done: Six steering files (`687d1f0`); `scripts/ssot-split.py --check`, `check-schemas.py`, `check-steering-cites.py`, `check-kiro-dir.py`, `check-spec-first.py` (`0d9a0da`), wired in `.github/workflows/ssot.yml` (no CI run recorded yet).
- [x] 7. GO-15 Kiro PBT on REQ-B-01/REQ-C-01, else reference model
  - _Requirements: REQ-K-08_
  - _Gate: GO-15_
  - Done: Reference-model path: `scripts/pbt-reference/`, `crates/graft-ir/tests/reference_model.rs`, `crates/tokenizer/tests/reference_model.rs` (`0d9a0da`). The Kiro IDE PBT run is not evidenced (GO-15 FAIL).
- [ ] 8. `KIRO-MAP.md` with evidence per feature
  - _Requirements: REQ-K-07_
- [ ] 9. Power repo (`plugin.json`, `mcp.json`, `skills/`)
  - _Requirements: REQ-K-09_
  - _Priority: SHOULD_
