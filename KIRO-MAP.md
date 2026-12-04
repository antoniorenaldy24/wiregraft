# KIRO-MAP: How Kiro Built WireGraft

> Filled during the build. Every row needs evidence (commit SHA, screenshot path, or `PBT-CE` ID). Canonical description of each feature: `SSOT-Kiroween.md` §10. Agents: see `.kiro/steering/tech.md` for the document map.
>
> "Uncommitted" means the files exist in the working tree but have not been committed yet; replace it with the commit SHA when they are. "Pending" names the GO-Gate or step that will produce the evidence. A pending row is not a claim.

| Kiro feature | Where | What it did | Evidence |
| --- | --- | --- | --- |
| Steering | `.kiro/steering/`, `ops/.kiro/steering/` | Product, tech, security, UI and incident rules in context | Commit `687d1f0` (genesis: all six steering files). CI `check-steering-cites`, `check-kiro-config` (frontmatter per §10.4). `incident.md` tool arguments: commit `0d9a0da` |
| Specs (EARS) | `.kiro/specs/*/`, `wiregraft-oncall-crew/.kiro/specs/crew-app/` | Requirements → design → tasks per component | Commit `687d1f0` (9 spec folders) precedes each implementation: graft-ir `b524fc2`, tokenizer `e54523e`, wg-normalize `36bd5f5`, wg-block `6793b43`, envoy-data-plane `bd35b46`, verifier `9314d4a`, controller `f3b8c73`, kiro-integration `0d9a0da`, ui-console `d2d19ee` (CI `check-spec-first`). Crew spec: not checked here (separate repo) |
| Property-based testing | `.kiro/specs/tokenizer/`, `.kiro/specs/graft-ir/`, `scripts/pbt-reference/` | REQ-B-01 / REQ-C-01 properties (GO-15) | PBT-CE-001, PBT-CE-002, PBT-CE-003, PBT-CE-004, PBT-CE-005 (`docs/PBT-COUNTEREXAMPLES.md`, Rust proptest). Kiro IDE PBT run: not run (GO-15 FAIL, `docs/GO/STATUS.md`). Fallback reference models + Rust differentials (`crates/graft-ir/tests/reference_model.rs`, `crates/tokenizer/tests/reference_model.rs`, 4000 cases each): commit `0d9a0da`; no run log committed |
| Hooks | `ops/.kiro/hooks/wiregraft.json` (intended content: `ops/hooks/wiregraft.intended.json`) | Layer 1 gate on `graft_activate_observe`, protect write/shell | `wg-gate` binary and tests (`crates/wg-gate`): commit `0d9a0da`, updated in `64d4b3c`. Matcher simulation in `check-kiro-config`. UI-created hook file + screenshot: pending (task 2, GO-11) |
| Permissions | `ops/permissions.example.yaml`, `ops/.kiro/agents/incident.json` | Agent boundary in `ops/` | T-PM1–T-PM3 rule model in `check-kiro-config` (24 cases × 2 files): commit `0d9a0da`. Prompt/deny shown in the IDE: pending (GO-11 screenshot) |
| Custom agent | `ops/.kiro/agents/incident.json` | Incident agent: tools `read`, `write`, `@wiregraft`; agent-scope permissions | Shape check in `check-kiro-config`: commit `0d9a0da`. Loaded in the IDE: pending |
| MCP | `wiregraft` server (`crates/wg-mcp`, `ops/hardening/mcp.json.in`) | 5 tools; no enforce/approve/sign/revoke | `crates/wg-mcp/tests/` (in-process wg-api, loopback HTTP, stdio binary): commit `0d9a0da`, updated in `64d4b3c`. Connected in the IDE: pending |
| Power | `powers/wiregraft/` (to publish as the `wiregraft-power` repo) | Packaged incident workflow | Files and shape check: commit `0d9a0da`. The `wiregraft-power` repo holds its genesis commit only. Installed in the IDE: pending [VERIFY-BUILD] |
| Crew app | `wiregraft-oncall-crew` repo | Approval surface | Not checked in this change (separate repo) |
