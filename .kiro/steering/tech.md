---
inclusion: always
---

# Tech Rules (WireGraft)

Canonical: `SSOT-Kiroween.md`. If this file and the SSOT disagree, the SSOT wins.

## Stack and pins (§7.1, §7.7)
- Data plane: Envoy, one pinned digest ≥ 1.39.1 for live, `envoy-ref`, `envoy-graft`; V8 Wasm runtime; Proxy-Wasm ABI 0.2.1.
- Runtime guard `envoy.reloadable_features.filter_manager_forward_added_data_on_continue` MUST NOT be false.
- Interpreters in Rust (`wg-normalize.wasm`, `wg-block.wasm`, `wg-passthrough.wasm`), target `wasm32-unknown-unknown`.
- Release profile: `opt-level="z"`, `lto=true`, `codegen-units=1`, `panic="abort"`, `strip="none"`; strip afterwards with `wasm-tools strip` and record both hashes. No `-C target-cpu=mvp`; validate features against the pinned V8.
- `unsafe` only in `crates/wg-abi` (D-13 = R). All other crates: `#![forbid(unsafe_code)]`.
- Controller, API, verifier, `wg-gate`: Rust, because they link the same `crates/graft-ir` (REQ-C-01). UI: TypeScript (§16.7). Crew backend: Python (D-05 default).

## Trust domains (§4.1) — never merge them
| Domain | Process | Holds | Notes |
| --- | --- | --- | --- |
| D1 | Kiro agent as OS user `kiro-ops` (`ops/` workspace) | D1 token only | No SSH/Docker/cloud creds; egress only to `wg-api` |
| D2 | `wg-verifier` | Verifier signing key (tmpfs secret) | Reaches test containers + controller socket only |
| D3a | `wg-controller` | Ledger key (≠ verifier key), approver registry, RAM corpus ring | No internet listener; Envoy admin + xDS over Unix sockets |
| D3b | `wg-api` | No keys | Narrow fixed-schema RPC to controller |

## Processes (§8.1)
- `wg-controller`: Layer 2 checks, ECDS, activation, canaries, breaker, timers, revocation, ledger, tap receiver, stats scraper.
- `wg-api`: HTTP API, SSE, rooms, D1 auth, rate limits, audit log.
- `wg-verifier`: certification and graft evidence.

## Shared contracts (§0.6)
- `schemas/graft-ir.v2.json`, `graft-cert.json`, `interpreter-cert.json`, `promotion-record.json`, `approval.json`, `sse-event.json` are canonical.
- Generate types from them (Rust `typify`, TypeScript `json-schema-to-typescript`). Never hand-copy a schema into code or docs.

## Agent reading rules (§0.6)
- When implementing a component, read only `.kiro/specs/<component>/` and `schemas/*.json`. Do NOT open `SSOT-Kiroween.md` while coding; use a design file's Section Locator instead.
- Draft 2020-12 `contentSchema` is annotation-only: Rust consumers MUST decode each DSSE `payload` and validate it explicitly against the schema's `#/$defs/*` before use.

## Where things live (§0.6)
- Requirements: `.kiro/specs/<component>/requirements.md` (generated from SSOT Appendix A).
- Design: `.kiro/specs/<component>/design.md` (generated). Tasks: `tasks.md` (hand-written).
- Generated files are read-only: change `SSOT-Kiroween.md`, then run `make ssot-split`.
- Kiro feature evidence: `KIRO-MAP.md`. Status: `docs/GO/STATUS.md`. Decisions: `docs/DECISIONS.md`.

## Repo conventions (§3.5, §3.6)
- `/.kiro` is committed and never ignored. Specs and steering before implementation (CI `check-spec-first`).
- No force-push on `main`. No private keys in the repo (CI secret scan); `keys/` holds public/test keys only.
- Mark anything unconfirmed `[VERIFY-BUILD]` until a GO-14 step confirms it.
