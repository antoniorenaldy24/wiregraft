# WireGraft

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![ssot](https://github.com/OWNER/wiregraft/actions/workflows/ssot.yml/badge.svg)](.github/workflows/ssot.yml)

> **Status: in development for Kiroween 2026 (Frankenstein).** Nothing below is a claim until its GO-Gate is marked PASS in [`docs/GO/STATUS.md`](docs/GO/STATUS.md). Wording follows the public-claims vocabulary in `SSOT-Kiroween.md` §0.3.

**Goal:** when a client you cannot roll back starts breaking your API, WireGraft attaches a small, pre-certified Envoy filter to one route that fixes only the broken requests, gathers verification and live dry-run evidence that accepted traffic is untouched, waits for a human, and expires by itself when the real fix ships.

<!-- The tagline from SSOT §1.1 is added only after GO-3 passes. -->

## Quickstart (fill in at freeze)

| Path | Link | Kiro credits needed |
| --- | --- | --- |
| Hosted sandbox | `<sandbox URL>` | No |
| Interactive replay (labeled REPLAY) | `<replay URL>` | No |
| Local stack | `git clone … && make demo` or `scripts\demo-up.ps1` (Docker; demo stand-in certificates, see `deploy/demo/README.md`; gate GO-10a not run on a clean machine yet) | No |

## What it does

| Tier | Meaning | Activatable |
| --- | --- | --- |
| Normalize | Value-preserving lexical fix, e.g. `"limit":"25"` → `"limit":25`; never a local reply | After a dry run on live traffic and human approval |
| Block | Rejects syntactically invalid JSON (or contract-tightening inputs with a signed amendment) | Same path |
| Refuse | Anything that would change business meaning | Never; WireGraft drafts an upstream issue instead |

The tier is computed by a pure function; an agent only proposes the IR.

## What it never does

- Change business meaning on the wire.
- Replace rollback, or repair databases or state.
- Enforce without a human approval bound to dry-run evidence.
- Replay non-idempotent requests against production, handle non-JSON bodies, or run free-form generated graft code.

## Prerequisites

1. Traffic passes through an Envoy you configure.
2. An accurate OpenAPI 3.x request schema exists for the route (the oracle is only as good as the spec).
3. `wiregraft init` ran **before** the incident to add the filter slot and tap on guardable routes.
4. JSON bodies; one guardable route per filter slot.

## How Kiro built it

See [`KIRO-MAP.md`](KIRO-MAP.md), the steering in [`.kiro/steering/`](.kiro/steering/), and the specs in [`.kiro/specs/`](.kiro/specs/). The full specification is [`SSOT-Kiroween.md`](SSOT-Kiroween.md).

## Evidence

GO-Gate status: [`docs/GO/STATUS.md`](docs/GO/STATUS.md) · criteria: [`docs/GO/GATES.md`](docs/GO/GATES.md) · benchmarks: `docs/BENCHMARKS.md` (created when measured) · counterexamples: [`docs/PBT-COUNTEREXAMPLES.md`](docs/PBT-COUNTEREXAMPLES.md).

## Known limitations

_Filled at freeze from failed gates (template: `SSOT-Kiroween.md` Appendix D.4)._

## License and third-party notices

Apache-2.0, see [`LICENSE`](LICENSE). Third-party components: [`THIRD_PARTY.md`](THIRD_PARTY.md).
