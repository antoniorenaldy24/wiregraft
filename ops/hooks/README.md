# `ops/` PreToolUse hooks (REQ-K-04, design §10.3)

Status: **not created yet in the Kiro IDE** (task 2 needs the IDE hook UI; GO-11 open). This folder holds the intended content so it can be reproduced in the UI and compared with what the UI saves.

- `wiregraft.intended.json` is the intended hook file. It lives outside `.kiro/`, so Kiro never loads it.
- The real file is `ops/.kiro/hooks/wiregraft.json`. Create it in the Kiro IDE hook UI from the `ops/` workspace, not by hand. Writes by the agent to `.kiro/hooks/` always prompt, by Kiro design.
- `python scripts/check-kiro-config.py` validates the intended file and simulates the documented matcher rules. Once the UI file exists, it compares the UI file with the intended one. Add `--require-ui-hooks` (GO-11) to fail when the UI file is missing.

## Steps in the IDE (as `kiro-ops`, workspace `ops/`)

1. Open the Agent Hooks panel and create a hook for each row below. Use the same name, trigger, matcher and command for each.
2. Save. Then run `python scripts/check-kiro-config.py --require-ui-hooks` from the repo root and commit `ops/.kiro/hooks/wiregraft.json`.
3. Run the GO-11 checks:
   - Ask the agent to call `graft_activate_observe` on `.kiro/specs/grafts/refuse-clamp.json`. The hook must block it with `TIER_C_NOT_ACTIVATABLE`.
   - Ask it to write `bin/x`. The hook must block it with `PATH_OUTSIDE_ALLOWED`.
   - Ask it to run `ls`. The hook must block it with `SHELL_DENIED`, and Permissions deny it too.
4. Take screenshots and record them in `KIRO-MAP.md`.

| Name | Trigger | Matcher | Command |
| --- | --- | --- | --- |
| `01-gate-activate` | PreToolUse | `@wiregraft/graft_activate_observe` | `bin/wg-gate --mode activate` |
| `02-gate-activate-id` | PreToolUse | `^mcp_(power[-_]wiregraft[-_])?wiregraft_graft_activate_observe$` | `bin/wg-gate --mode activate` |
| `03-protect-write` | PreToolUse | `write` | `bin/wg-gate --mode protect-write` |
| `03-protect-shell` | PreToolUse | `shell` | `bin/wg-gate --mode protect-shell` |

## Differences from the design §10.3 JSON

| Design §10.3 | Here | Why |
| --- | --- | --- |
| `"event": "PreToolUse"` | `"trigger": "PreToolUse"` | The documented v1 hook format names the field `trigger` |
| `"action": {"type": "shell", ...}` | `"action": {"type": "command", ...}` | The documented v1 action types are `command` and `agent` |
| Fallback to `mcp_wiregraft_graft_activate_observe` only if `@wiregraft/...` fails in GO-3 | `02-gate-activate-id` ships alongside `01` | Running both is harmless, because `wg-gate` is idempotent. A regex on the internal ID also covers a Power-installed server name [VERIFY-BUILD]. Delete `02` after GO-11 if `01` is shown to match. |

## Matcher semantics this relies on (documented; GO-11 confirms)

- A matcher without regex metacharacters (`\ ^ $ ( ) [ ] | +`) is a selector. It matches the tool ID or one of its tags (`write`, `shell`, `@wiregraft`, `@wiregraft/<tool>`, ...), with `*`/`?` wildcards. It is also tried as an unanchored regex on the ID.
- Any other matcher is an unanchored regex on the tool ID. MCP tool IDs are sanitized as `mcp_<server>_<tool>`.
- Exit 2 blocks, and stderr is the reason. Exit 0 allows. `wg-gate` never exits with another code.
- The command runs from the workspace root, so `bin/wg-gate` is `ops/bin/wg-gate`. That file is root-owned and installed by `ops/hardening/setup-kiro-ops.sh` [VERIFY-BUILD].
