---
inclusion: always
---

# Product Rules (WireGraft)

Canonical: `SSOT-Kiroween.md`. Every rule cites its section. If this file and the SSOT disagree, the SSOT wins.

## What WireGraft is (§1.1, §1.2)
- When a client you cannot roll back breaks an API, WireGraft attaches a pre-certified Envoy Proxy-Wasm filter to one route, fixes only the broken requests, gathers verification and live dry-run evidence, waits for a human, and expires by itself.
- Runtime agents are assistive, not load-bearing. Traffic-changing decisions are computed, evidenced and approved outside any model.
- Window: minute 10 to hour 3 of an incident (§1.3).

## Three tiers, computed by the pure function `tier(ir)` (§5.2)
| Tier | Meaning | Activatable |
| --- | --- | --- |
| NORMALIZE (Class B) | Value-preserving lexical fix; never a local reply (§5.3) | Yes, after dry run + human approval |
| BLOCK (Class A) | A1 syntax-invalid (400) or A2 contract-tightening with keyed-signed amendment (§5.4) | Yes, same path |
| REFUSE (Class C) | Anything else, including business-meaning changes | Never; draft an upstream issue/PR (§5.5) |
- Unknown or unmatched → REFUSE. No LLM decides the tier.

## Transform catalog (§2.3)
- Shipped: `int_from_lexical` (`"25"` → `25`, canonical integers only).
- COULD: `bool_from_lexical`. ROADMAP: numeric strings with fraction.
- Never: enum case changes, default injection, clamping, trimming.

## Non-goals (§2.7)
- No business-meaning mutation; no rollback replacement; no DB/state repair.
- No enforce without a human approval bound to dry-run evidence.
- No replay of non-idempotent requests against production; JSON bodies only; no free-form generated graft code.

## Public-claims vocabulary (§0.3) — binding on README, UI, video, write-up, blog, Devpost
| Never write | Write instead |
| --- | --- |
| proof / proven / proves | verification evidence, evidence-gated, checks for |
| zero regression guaranteed | 0 counterexamples in N_iid cases (95% bound ≈ 3/N_iid) + D directed + R corpus (no bound) |
| matches stock Envoy (before GO-7) | matches the pass-through baseline (same Envoy build) |
| physically cannot send a local reply | only if D-13 = R and GO-2 import gate passed; else "never calls local reply (tested, I-13)" |
| the agent can never forge certificates | the agent environment holds no signing key and cannot reach the verifier |
| dual-layer hard gate | advisory agent guardrail (Layer 1) + authoritative runtime gate (Layer 2) |
| grafts in milliseconds | the configuration swap takes milliseconds; timeline shown in segments |
| one success %, "5xx → 0%" | Affected X% → Y%; Unaffected unchanged at Z% |
| live outage (sandbox) | simulated client drift against <backend label> |
| 2 bytes removed. Nothing else changed. | 2 bytes removed. Request JSON semantics unchanged; framing headers adjusted per I-3. |
| the real backend | the active pinned backend (real OSS only if GO-1 passed, else "our test backend") |
| 4-eyes approval | human approval gate; sandbox: demo approval (unauthenticated session) |
| no LLM sees raw bytes (before GO-8) | designed so that no LLM sees raw captured bytes (not tested) |
| recorded production traffic | live in-memory corpus (RAM only, ≤ 15 min) |
| the AI fixed it | an agent proposed the IR; the tier is computed by a pure function |
| zero changes | zero backend source changes; requires a filter slot and tap on guardable routes before the incident |
| directly portable to Istio | portable to Envoy; Istio via an EnvoyFilter template [VERIFY-BUILD] |

## Claim discipline (§0.2, §0.4)
- A claim appears only after its GO-Gate passes (§12.6). A failed gate removes its claims and adds a "Known limitations" entry; submission is never blocked.
- Label every shown result Live, Recorded, or Replay.
- Tagline: "Two bytes. Zero restarts. Evidence first, expiry built in." ("Zero restarts" needs GO-3.)
