# WireGraft Power (`powers/wiregraft/`)

Packaging for REQ-K-09 (design §10.7). Status: [VERIFY-BUILD]. The format follows the agent-plugin layout (`plugin.json`, `mcp.json`, `skills/<name>/SKILL.md`). The legacy `POWER.md` is not used. Nothing here has been installed in the Kiro IDE yet.

| File | Content |
| --- | --- |
| `plugin.json` | Name, version, description, author, keywords |
| `mcp.json` | The `wiregraft` stdio server: `wg-mcp --api-url ... --token-file ... --ops-root ...` |
| `skills/graft-incident/SKILL.md` | The incident workflow over the five tools |

Before publishing this folder as the `wiregraft-power` repo:

1. Replace the placeholder `--api-url`, `--token-file` and `--ops-root` values in `mcp.json`.
2. Install it in the Kiro IDE and record the MCP server name Kiro assigns. If it is not `wiregraft`, the agent permission rule `wiregraft/*` (in `ops/.kiro/agents/incident.json`) and hook `01-gate-activate` must use that name. Hook `02-gate-activate-id` already matches `mcp_power_wiregraft_wiregraft_graft_activate_observe` and `mcp_power-wiregraft-wiregraft_graft_activate_observe` [VERIFY-BUILD].
3. Record the result in `KIRO-MAP.md` (screenshot) and remove the [VERIFY-BUILD] label only then.

`scripts/check-kiro-config.py` checks these files for shape and for the five tool names.
