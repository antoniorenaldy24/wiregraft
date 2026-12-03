# KIRO-MAP: How Kiro Built WireGraft

> Filled during the build. Every row needs evidence (commit SHA, screenshot path, or `PBT-CE` ID). Canonical description of each feature: `SSOT-Kiroween.md` §10. Agents: see `.kiro/steering/tech.md` for the document map.

| Kiro feature | Where | What it did | Evidence |
| --- | --- | --- | --- |
| Steering | `.kiro/steering/`, `ops/.kiro/steering/` | Product, tech, security, UI and incident rules in context | |
| Specs (EARS) | `.kiro/specs/*/`, `wiregraft-oncall-crew/.kiro/specs/crew-app/` | Requirements → design → tasks per component | |
| Property-based testing | `.kiro/specs/tokenizer/`, `.kiro/specs/graft-ir/` | REQ-B-01 / REQ-C-01 properties (GO-15) | PBT-CE- |
| Hooks | `ops/.kiro/hooks/wiregraft.json` | Layer 1 gate on `graft_activate_observe`, protect write/shell | |
| Permissions | `ops/permissions.example.yaml` | Agent boundary in `ops/` | |
| MCP | `wiregraft` server | 5 tools; no enforce/approve/sign/revoke | |
| Power | `wiregraft-power` repo | Packaged incident workflow | |
| Crew app | `wiregraft-oncall-crew` repo | Approval surface | |
