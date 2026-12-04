# WireGraft

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![ssot](https://github.com/antoniorenaldy24/wiregraft/actions/workflows/ssot.yml/badge.svg)](.github/workflows/ssot.yml)

> **Status: in development for Kiroween 2026 (Frankenstein).** Nothing below is a claim until its GO-Gate is marked PASS in [`docs/GO/STATUS.md`](docs/GO/STATUS.md). Wording follows the public-claims vocabulary in `SSOT-Kiroween.md` §0.3.

**Goal:** when a client you cannot roll back starts breaking your API, WireGraft attaches a small, pre-certified Envoy filter to one route that fixes only the broken requests, gathers verification and live dry-run evidence that accepted traffic is untouched, waits for a human, and expires by itself when the real fix ships.

<!-- The tagline from SSOT §1.1 is added only after GO-3 passes. -->

## Quickstart

| Path | Link | Kiro credits needed |
| --- | --- | --- |
| Hosted sandbox | Not hosted (run locally via Local stack below) | No |
| Interactive replay (labeled REPLAY) | Local static bundle (`cd ui && npm run build`, serve `ui/dist/`) | No |
| Local stack | `git clone https://github.com/antoniorenaldy24/wiregraft.git && cd wiregraft` then `make demo` or `.\scripts\demo-up.ps1` (Docker; demo stand-in certificates, see `deploy/demo/README.md`; gate GO-10a not run on a clean machine yet) | No |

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

Companion repositories:
- [`antoniorenaldy24/wiregraft-oncall-crew`](https://github.com/antoniorenaldy24/wiregraft-oncall-crew)
- [`antoniorenaldy24/wiregraft-power`](https://github.com/antoniorenaldy24/wiregraft-power)

## Evidence

GO-Gate status: [`docs/GO/STATUS.md`](docs/GO/STATUS.md) · criteria: [`docs/GO/GATES.md`](docs/GO/GATES.md) · benchmarks: `docs/BENCHMARKS.md` (created when measured) · counterexamples: [`docs/PBT-COUNTEREXAMPLES.md`](docs/PBT-COUNTEREXAMPLES.md).

## Known limitations

Recorded on 2026-12-04 from [`docs/GO/STATUS.md`](docs/GO/STATUS.md) (template: `SSOT-Kiroween.md` Appendix D.4). Only GO-14 passed in part (spike steps S1–S6 and S10). Every other gate failed or was not run by its due time, so its claims are removed.

- **Hero flow.** GO-2, GO-3, GO-5 and GO-10a did not pass, so the sandbox and video show the interactive replay, labeled REPLAY. The bundled replay log (`ui/public/replay/`) is a labeled fixture until a recorded run is published. The local stack (`make demo`) runs `wg-normalize.wasm` in Envoy with `wg-controller` and `wg-api`, with the limits below.
- **Not claimed:** "Zero restarts" (GO-3), "expires by itself" (GO-6), "portable" (GO-7), trust-domain and key-custody claims (GO-9), blast-radius isolation (GO-12), approval binding (GO-13), the Kiro hook gate (GO-11), the regex comparison (GO-19), performance numbers (GO-16). The retire and Refuse beats are shown from the replay (GO-10b, GO-4).
- **Backend:** our test backend (`deploy/demo/backend/`), simulated client drift against it. No real OSS backend was pinned (GO-1, D-02 default).
- **Capability wording:** `wg-normalize` never calls local reply (tested, I-13). D-13 = R, and the module's import section has no `proxy_send_local_response` (build import gate), but GO-2 did not pass.
- **Demo certificates are stand-ins.** The graft certificate was checked against the verifier's native model of Envoy and the backend, not against Envoy. The interpreter certificate is written by `wg-demo-init` and records `fuzz_cpu_hours = 0.0`. The `demo` profile accepts that through `demo_min_fuzz_cpu_hours`, and the `production` profile refuses it (`deploy/demo/README.md`).
- **Panic gate not met.** Library code is lint-clean, but the `.wasm` modules still link panic-related functions from std, alloc and dependencies: 29 in `wg-normalize`, 31 in `wg-block`, 23 in `wg-passthrough` (`scripts/build-wasm.ps1`).
- **Module hashes depend on the build host.** `wg-normalize` and `wg-block` embed absolute source paths, so a rebuild elsewhere gives other hashes; `wg-passthrough` does not ([`docs/PINNING.md`](docs/PINNING.md)).
- **No tap feed.** Envoy 1.39.1 aborts on a static `streaming_grpc` tap sink, so the incident engine sees no live traffic; the sandbox `break` emits its own incident event.
- **ECDS option F only** (file source with atomic rename); there is no gRPC ECDS server (D-06).
- **KPI success is upstream 2xx only**; the "Accepted" half of the definition is not applied by the stats source.
- **One room for every browser** in the local stack (one room per IP behind the UI proxy).
- Single guarded route per slot; JSON bodies only; OpenAPI accuracy assumed.

## License and third-party notices

Apache-2.0, see [`LICENSE`](LICENSE). Third-party components: [`THIRD_PARTY.md`](THIRD_PARTY.md).