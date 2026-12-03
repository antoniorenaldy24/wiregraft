# `ops/grafts/ir/`

Candidate graft IRs (`wiregraft.ir.v2`) proposed during an incident, one file per graft: `<graft_id>.json`.

- The incident agent may write only here and under `ops/.kiro/specs/grafts/**` (Permissions + hook `03-protect-write`, §10.2).
- `ir_suggest` returns `suggested_ir_path` (`grafts/ir/<graft_id>.json`). Write the returned `ir` there unchanged.
- `graft_activate_observe` takes `ir_path`. The hook gate `wg-gate --mode activate` and the MCP server both run `tier()` on that file. They use the OpenAPI document in `ops/openapi/` whose SHA-256 the IR names. A REFUSE tier is never sent to `wg-api`.
