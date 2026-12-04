# WireGraft — System Specification (SSOT)

**Evidence-gated Proxy-Wasm grafts for live production incidents.**

> **Document type:** Single Source of Truth: architecture, safety contract, requirements, compliance plan, execution plan.
> **Competition:** Kiroween 2026, category **Frankenstein**. Official deadline: **Fri Dec 4, 2026, 2:00 PM PT = Sat Dec 5, 05:00 WIB**. Internal freeze: **Fri Dec 4, 18:00 WIB**.
> **Scope of truth:** This file describes the system as it must be built and presented. It contains no history. Rationale for rejected alternatives lives in `docs/DESIGN-RATIONALE.md`.
> **How this file is used by Kiro:** It is split into steering, spec, and human documents (§0.6). Agents read the split files; humans read this file.

---

## 0. Document Control

### 0.1 Normative Keywords and Labels

| Keyword | Meaning |
| --- | --- |
| **MUST / MUST NOT** | Hard requirement. Violating it fails a GO-Gate or makes a public claim false. |
| **SHOULD / SHOULD NOT** | Strong default. Any deviation is recorded in the Decision Register (§19) with a reason. |
| **MAY / COULD** | Optional. |

| Label | Meaning |
| --- | --- |
| **[VERIFIED: source, date]** | Checked against the named primary source on that date. |
| **[VERIFY-BUILD]** | Believed correct but MUST be confirmed by an experiment on our pinned environment (usually a GO-14 step) before it appears in README, video, write-up, or UI. |
| **[TARGET]** | A goal. It becomes a claim only after it is measured and recorded in `docs/BENCHMARKS.md` (commit SHA, hardware, Envoy digest, command). |
| **[DECISION-OPEN: D-xx]** | Waiting on a decision in §19. The stated default applies until the decision is made. |
| **[ROADMAP]** | Out of scope for the submission. MUST NOT be presented as implemented. |

### 0.2 Design Principles

1. **Claim follows evidence.** Every public claim is tied to a GO-Gate (§12.6). If the gate has not passed, the claim is not made.
2. **Simplify before adding.** Prefer the fix that removes a moving part.
3. **One mechanism per concern, specified once.** The single normative places are: overflow and cap behavior (§7.4), KPI definitions (§14.4), approval model (§4.4), breaker (§6.7), and gate consequences (§12.6).
4. **Every control states its failure mode.** Each control has a cut line and names the claim it removes.
5. **Proportionate security.** The hackathon build implements trust boundaries that can be demonstrated: separate hosts and OS users, Kiro Permissions, signed records, negative tests. Enterprise controls (KMS/HSM, WebAuthn, break-glass, holdout, ramp) are specified for the `production` profile and labeled [ROADMAP].
6. **Signals an attacker can influence never remove a mitigation automatically.** They raise alerts. Only signals the system generates itself (canaries, Envoy-internal failures, revocations) may ungraft automatically (§6.7).
7. **Submission is never blocked.** A failing gate removes its claims; it does not stop the submission (§0.4).

### 0.3 Public Claims Vocabulary

Binding on README, video, write-up, blog, Devpost page, and UI.

| Forbidden wording | Required wording | Reason |
| --- | --- | --- |
| "proof", "proven", "proves", "formal proof", "proof-carrying" | "verification evidence", "evidence-gated", "checks for", "confirms" | PBT gives evidence, not proof. |
| "zero regression guaranteed" | "0 counterexamples in N_iid independent generated cases (95% upper bound ≈ 3/N_iid), plus D directed and R corpus cases (no bound); dry run: 0 upstream disagreements in V requests" | The rule of three applies only to i.i.d. samples (§6.4). |
| "matches stock Envoy" (before GO-7 passes) | "matches the pass-through baseline (same Envoy build)" | `envoy-ref` is not a clean stock deployment. |
| "physically cannot send a local reply" | Only if **D-13 = R** and the GO-2 import gate passes. Otherwise: "the Normalize interpreter never calls local reply (tested, I-13)" | The stock SDK links every hostcall (§5.6). |
| "the agent can never forge certificates" | "the agent environment holds no signing key and cannot reach the verifier" | Precision. |
| "dual-layer hard gate" | "advisory agent guardrail (Layer 1) + authoritative runtime gate (Layer 2)" | Layer 1 is not a security boundary. |
| "grafts in milliseconds" (unqualified) | "the configuration swap takes milliseconds; the mitigation timeline is shown in segments" | One number hides where the time goes. |
| a single "success %" headline, or "5xx → 0%" | "Affected clients: X% → Y% success; Unaffected clients: unchanged at Z%" | Two-cohort definition (§14.4). |
| "live outage" (for the sandbox) | "simulated client drift against <backend label>" | The sandbox drift is simulated. |
| "2 bytes removed. Nothing else changed." | "2 bytes removed. Request JSON semantics unchanged; framing headers adjusted per I-3." | `content-length` may change. |
| "the real backend" (unqualified) | "the active pinned backend", which is a real open-source project only if GO-1 passes, otherwise "our test backend" | §12.1. |
| "4-eyes approval" | "human approval gate"; in the sandbox: "demo approval (unauthenticated session)" | Precision. |
| "no LLM sees raw captured bytes" | Only if GO-8 passes. Otherwise: "designed so that no LLM sees raw captured bytes (not tested)" | Claim follows evidence. |
| "recorded production traffic" | "live in-memory corpus (RAM only, ≤ 15 min)" | Provenance (§6.8). |
| "the AI fixed it" / "the model decided the tier" | "an agent proposed the IR; the tier is computed by a pure function" | Honest role of the LLM (§10.10). |
| "zero changes" | "zero backend source changes; requires a WireGraft filter slot and tap enabled on guardable routes before the incident" | Adoption changes proxy configuration. |
| "directly portable to Istio" | "portable to Envoy; Istio via an `EnvoyFilter` template [VERIFY-BUILD]" | Precision. |


### 0.4 Status Ledger and Deadline Protocol

**Deadline protocol (normative):**

1. At **Friday Dec 4, 18:00 WIB**, every gate in §12.6 is marked PASS or FAIL in `docs/GO/STATUS.md`.
2. A FAIL removes the claims listed in that gate's "If it fails" column. The removed capability is listed under README "Known limitations", and the UI hides or labels it.
3. **Submission proceeds regardless.** Target submit: Friday 23:00 WIB. Hard deadline: Saturday 05:00 WIB.
4. If the hero flow itself fails (GO-2, GO-3, GO-5, or GO-10a), the sandbox and video use the **interactive replay of the last good recorded run**, labeled REPLAY, and the README says so.

**Ledger.** The live ledger is `docs/GO/STATUS.md`; the solo builder updates it with evidence links. The table below is its schema and the last state recorded in this file. "UNKNOWN" means no evidence has been recorded. A row whose due time has passed without evidence is treated as FAIL for gates and as "default applies" for decisions.

| Item | Due (WIB) | Status | Rule if no evidence by due time |
| --- | --- | --- | --- |
| Kiro credits (solo builder) | Wed Dec 2, 03:00 | **DONE (REDEEMED, 4,000 credits)** | Recorded in `docs/ADMIN.md` (date and plan only; never the voucher code) |
| D-01 Student status (solo builder) | Thu Dec 3, 18:00 | OPEN | Student box unchecked |
| D-02 Targets | Wed Dec 2, 16:00 (hard) | UNKNOWN | Cut line 2: test backend is the active pinned backend |
| D-03 VPS | Tue Dec 1, 18:00 | UNKNOWN | ≥ 4 vCPU, 8 GB |
| D-04 Track owners | — | **DONE (solo builder owns all tracks)** | — |
| D-05 Crew backend language | Wed Dec 2, 16:00 | DEFAULT APPLIES | Python |
| D-06 ECDS Option G/F | Wed Dec 2, 20:00 | UNKNOWN | G if GO-14 S6 passed with G, else F |
| D-07 Body-size / `content-length` strategy | After GO-14 S2/S10 | OPEN | Replace CL; read actual buffer length |
| D-08 Envoy digest | After GO-14 | OPEN | Latest ≥ 1.39.1 patch used in GO-14 |
| D-13 Interpreter ABI path (R/S) | Wed Dec 2, 20:00 | UNKNOWN | S, with S wording |
| GO-14 Envoy spike | Wed Dec 2, 18:00 (hard stop for S1, S2, S4, S5, S6) | UNKNOWN | Cut line 4 (Plan B); D-07/D-08 never decided on partial data |
| GO-15 Kiro PBT (Rust) | Wed Dec 2, 20:00 | UNKNOWN | Cut line 3 (reference-model path) |
| Seeded `PBT-CE` | Wed Dec 2, 23:59 | UNKNOWN | Write it before any other PBT work |
| Integration checkpoint (end-to-end on VPS, Recorded certs allowed) | Wed Dec 2, 22:00 | UNKNOWN | Re-run Thu 09:00; escalate |
| GO-17 hallway test with external testers (first run) | Wed Dec 2, night; rerun Thu | UNKNOWN | Run with external testers; cut line 6 if failing |
| All other GO-Gates | Fri Dec 4, 12:00 | OPEN | Deadline protocol |

### 0.5 Change Control

1. Every change is a pull request that edits **this file first**, then regenerates the split files with `make ssot-split` in the same commit (§0.6).
2. Decisions are recorded in §19 and in `docs/DECISIONS.md` (generated) with date, owner, reason, and evidence link.
3. No section is rewritten wholesale after the build starts; edits are local to the affected subsection.
4. Review happens on the repository, GO evidence, and the sandbox, not on prose.

### 0.6 Document Map (Split for Kiro)

The specification is split into three layers by **who reads it and when**:

- **Layer A — `.kiro/steering/`**: short rules injected into agent context automatically (≤ 120 lines per file; `product.md` + `tech.md` ≤ 150 lines together, because `always` files are loaded on every agent turn).
- **Layer B — `.kiro/specs/<component>/`**: modular implementation targets; an agent working on one component loads only that folder.
- **Layer C — `docs/`**: human and operations documents, outside automatic agent context.

**Single-source rule.** One fact has one canonical home:

| Kind of content | Canonical home | Derived copies |
| --- | --- | --- |
| Data contracts (IR, certificates, promotion record, approvals, SSE events) | `schemas/*.json` | Examples in this file are illustrative and MUST validate against the schema (CI `check-schemas`) |
| Requirements (EARS) | Appendix A of this file | `.kiro/specs/*/requirements.md` (generated) |
| Design and contracts in prose | This file | `.kiro/specs/*/design.md`, `docs/*.md` marked GENERATED (generated) |
| Agent rules | `.kiro/steering/*.md` (hand-written, each rule cites its section here) | — |
| Work breakdown and progress | `.kiro/specs/*/tasks.md` (hand-written, checkboxes) | §17 summarizes |
| Live status | `docs/GO/STATUS.md` | §0.4 holds the schema |
| Rationale for rejected alternatives | `docs/DESIGN-RATIONALE.md` | — |

Generated files start with a header naming their source sections and MUST NOT be edited by hand. `scripts/ssot-split.py` performs the split; CI `check-ssot-split` re-runs it and fails on any diff. CI `check-steering-cites` fails if a steering rule cites a section that does not exist.

**Layer A — steering (hand-written):**

| File | Inclusion | Source sections | Core content |
| --- | --- | --- | --- |
| `.kiro/steering/product.md` | `always` | §0.3, §1, §2.2–2.3, §2.7 | Three tiers, non-goals, transform catalog, public-claims vocabulary |
| `.kiro/steering/tech.md` | `always` | §4.1, §7.1, §7.7, §8.1, §0.6 | Stack and pins, trust domains, Wasm build profile, `unsafe` only in `wg-abi`, where to find things |
| `.kiro/steering/security.md` | `fileMatch: crates/**` | §4.3–4.5, §5.2–5.6, §6.2–6.3, §7.3–7.6 | Panic and import gates, state machine rules, byte-splice rules, no mutable globals, invariants I-1…I-16 |
| `.kiro/steering/ui-ux.md` | `fileMatch: ui/**` | §0.3, §14 | Layout, 5-object limit, two cohorts, labels, render only from SSE |
| `.kiro/steering/release.md` | `manual` | §0.4, §3, §12.6, §16 | Freeze checklist, claim removal on failed gates, Kiroween compliance |
| `ops/.kiro/steering/incident.md` | `always` (in `ops/`) | §9.3–9.4, §10.2–10.6 | Operational agent rules: typed features only, propose via `ir_suggest`, never write Wasm, never activate Refuse |

**Layer B — specs (`requirements.md` and `design.md` generated; `tasks.md` hand-written):**

| Folder | Requirements | Design source sections | Scope |
| --- | --- | --- | --- |
| `.kiro/specs/graft-ir/` | A.1 | §5.1–5.5, §12.5 | IR schema, JCS hash, pure `tier()`, Normalize and Block tables, Refuse flow |
| `.kiro/specs/tokenizer/` | A.2 | §5.3, §6.2, §6.3, §6.9 | Streaming JSON tokenizer, depth, 64-byte keys, surrogates, splice planner, PBT-CE candidates |
| `.kiro/specs/wg-normalize/` | A.3 | §5.6, §6.3, §7.3–7.9 | `wg-normalize.wasm`, `wg-passthrough.wasm`, state machine, modes, self-expiry, accounting |
| `.kiro/specs/wg-block/` (SHOULD) | A.4 | §5.4, §7.3–7.6, §12.4 | `wg-block.wasm`, schema amendment; kept separate so it never blocks the Normalize hero path |
| `.kiro/specs/envoy-data-plane/` | A.5 | §7.1–7.2, §7.10, §9.1, §12.1–12.3, §12.7, §13 | `deploy/envoy.yaml.tmpl`, effective-config hash, target and fixed backends, drift scenario, GO-14 spike, performance harness |
| `.kiro/specs/verifier/` | A.6 | §4.2, §6.1–6.10 | `wg-verifier` (D2), certification, differentials, I-14, DSSE |
| `.kiro/specs/controller/` | A.7 | §4.1, §4.3–4.5, §6.6–6.8, §8, §9.2–9.4 | `wg-controller` + `wg-api`, Layer 2, ECDS, canary breaker, revocation, ledger, incident engine, retire |
| `.kiro/specs/ui-console/` | A.8 | §11.4, §14, §15.1–15.4 | Operating Room, SSE rendering, Probe, Try to cheat, rooms, pairing, replay |
| `.kiro/specs/kiro-integration/` | A.9 | §10, Appendix B | MCP server, `wg-gate`, hooks, Permissions, steering, Power, KIRO-MAP |
| `wiregraft-oncall-crew/.kiro/specs/crew-app/` | A.10 | §4.4, §11 | Crew app (separate repo, self-contained) |

**Layer C — docs:**

| File | Kind | Source sections |
| --- | --- | --- |
| `docs/ARCHITECTURE.md` | Generated | §0.1, §0.2, §0.5, §0.6, §1, §2, §4.1, §20, Appendix A.0 (requirements index) |
| `docs/GO/GATES.md` | Generated | §1.4, §12.6, §12.7 |
| `docs/DECISIONS.md` | Generated | §12.8, §18, §19 |
| `docs/GO/STATUS.md` | Hand-maintained (seeded once from §0.4, §1.4, §12.6, §12.7) | — |
| `docs/PINNING.md` | Generated (values filled by owners in the same PR) | Appendix C |
| `docs/SUBMISSION-PLAYBOOK.md` | Generated | §0.3, §3, §15.5–15.7, §16, §17, Appendix D |
| `docs/DESIGN-RATIONALE.md` | Hand-written | — |
| `docs/ADMIN.md`, `docs/rules-checklist.md`, `docs/PBT-COUNTEREXAMPLES.md` | Hand-maintained (public; templates from §3.2–3.8, Appendix D.2, §6.9) | — |

**Shared contracts — `schemas/`:** `graft-ir.v2.json`, `graft-cert.json`, `interpreter-cert.json`, `promotion-record.json`, `approval.json`, `sse-event.json`. Rust crates (Tracks A/B) and the TypeScript UI (Track C) read the same files; types are generated from them (`typify` for Rust, `json-schema-to-typescript` for TypeScript) so module contracts cannot drift.

---

## 1. Executive Summary

### 1.1 One-Liner and Tagline

> **One-liner:** *"When a client you cannot roll back starts breaking your API, WireGraft attaches a tiny, pre-certified Envoy filter that fixes exactly the broken requests, gathers verification and live dry-run evidence that accepted traffic is untouched, waits for a human, and expires by itself when the real fix ships."*
>
> **Tagline:** *"Two bytes. Zero restarts. Evidence first, expiry built in."* ("Zero restarts" depends on GO-3.)

### 1.2 Chimera Statement (Frankenstein Fit)

**Thesis:** WireGraft is a **Kiro-built, evidence-gated deterministic data plane**.

- Agentic development (specs, correctness properties, PBT, hooks, permissions, steering) produces a closed, certified interpreter.
- At runtime, agents are **assistive, not load-bearing**: they give plain-language diagnosis, propose candidate IRs when the deterministic baseline abstains, propose adversarial vectors, and draft issues and PRs.
- Every runtime decision that changes traffic is computed, evidenced, and approved outside the model.

| Body part | Nature | Why it seems incompatible |
| --- | --- | --- |
| Kiro agents (diagnosis, candidate IRs when the baseline abstains, drafting) | Probabilistic | Production data planes require determinism. |
| Envoy + Proxy-Wasm interpreter grafts | Deterministic, latency-critical | Normally only hand-reviewed filters run here. |
| PBT + Envoy-vs-Envoy + backend differential + live dry run | Statistical and empirical evidence | Usually lives in CI, not inside an incident. |
| Signed certificates + two-phase human approval | Governance | Usually slow and manual. |
| Self-expiring grafts + upstream fix | Lifecycle | Virtual patches usually live forever. |

### 1.3 Positioning: Minute 10 to Hour 3

WireGraft is not the first reflex at minute one (ack, assess blast radius, roll back, rate-limit). It is for the window **from roughly minute 10 to hour 3**: rollback is impossible because the trigger is external, the permanent fix is slow, and blocking alone would harm real users. Observe windows (demo 20 s; production ~10 min, [ROADMAP]) are the cost of acting with evidence instead of guesses. The README states this in its first screen.

### 1.4 Truth Table

Copied into the README at freeze. "If the gate fails" names exactly what disappears.

| Capability | Tier | Gate | If the gate fails |
| --- | --- | --- | --- |
| Normalize graft on the active pinned backend, live under load | MUST | GO-1, GO-2, GO-3, GO-16 | Replay of last good run; "Known limitations" entry; "real OSS" wording only if GO-1 passes |
| Dry run (observe) + promotion rule + canary breaker | MUST | GO-5 | Feature shown in replay only; claim removed |
| Refuse: live tier dry-run, real controller 403, Kiro PreToolUse block | MUST | GO-4, GO-11 | Refuse beat uses recording only; claim narrowed |
| Wasm self-expiry | MUST | GO-6 | "Expires by itself" claim removed; controller timer only |
| Retire via `backend-fixed` with drift still running | MUST (never cut) | GO-10b | Retire beat shown from replay, labeled |
| Key custody and agent isolation | MUST | GO-9 | Trust-domain claims removed |
| Fault isolation (non-guarded routes unaffected) | MUST | GO-12 | Blast-radius claim removed; limitation listed |
| Two-phase approval and approver scope | MUST | GO-13 | Approval-binding claim removed |
| Judge sandbox, interactive replay, `make demo` | MUST | GO-10a | Replay-only sandbox, labeled |
| Kiro Crew app (separate repo, demo approval with pairing) | MUST for the Crew bonus | GO-18 | Crew bonus not submitted; main submission unaffected |
| Capability by import set (raw ABI) | SHOULD (D-13) | GO-2 step 0 | Wording "never calls local reply (tested)" |
| Same interpreter on stock pinned Envoy | SHOULD | GO-7 | "Portable" claim removed |
| Typed features / prompt-injection suite | SHOULD | GO-8 | Wording fallback (§0.3) |
| Block graft on a real crash | SHOULD | GO-1 (row A) | Block shown on our test backend, labeled, or omitted |
| Kiro IDE PBT directly on Rust | SHOULD | GO-15 | Reference-model path stated in write-up |
| "Why not a regex?" evidence | SHOULD | GO-19 | Claim in §2.6 removed |
| Three-parser differential | SHOULD | I-2B-D | Single-parser claim |
| Three sandbox rooms | SHOULD | GO-10a | One room + queue + replay |
| Crew Slack channel | COULD | — | In-app only |
| Kiro Power | SHOULD | §10.7 | Power not submitted |
| KMS/HSM, WebAuthn, break-glass, holdout, ramp, multi-route slots | ROADMAP | — | `production` profile spec only |

---

## 2. Problem, Wedge, Personas, Prerequisites, Prior Art

### 2.1 The Problem

Some incidents cannot be fixed by rollback because the trigger is external traffic, not a deploy:

- An installed mobile app version sends `"limit": "25"` (string) where the API contract requires an integer. A strict backend rejects every such request, and rolling the backend back changes nothing.
- A partner webhook payload drifts.
- A malformed input crashes a parser.

The backend fix is small, but review, CI, and rollout take time. Meanwhile, affected users fail.

### 2.2 Wedge

**"Client regressions you cannot roll back"**, handled by Normalize (Class B):

1. Rollback does not help.
2. Failing requests are mixed with healthy ones and cannot be split by IP, header, or path.
3. A WAF can block, but it cannot rewrite a JSON type with evidence that nothing else changes.
4. The approver reads a one-sentence behavior description, not code.

Block (Class A) is secondary and is presented as evidence-gated virtual patching.

### 2.3 Normalizer Catalog (README and UI Drawer)

| Transform | Status |
| --- | --- |
| `int_from_lexical` (quoted canonical integer → integer, value-preserving) | Shipped (MUST) |
| `bool_from_lexical` (`"true"`/`"false"` → boolean) | COULD |
| Numeric string with fraction for `type: number` | ROADMAP |
| Enum case normalization, default injection, clamping, trimming | Never (Class C) |

A transform enters the catalog only with a value-preservation property, PBT evidence, a parser differential, and human review.

### 2.4 Personas

| Persona | Need | What WireGraft gives |
| --- | --- | --- |
| On-call SRE | Mitigate without reading generated code | Two-layer behavior sentence, three checks, blast radius, expiry |
| Backend owner | Permanent fix, no zombie rules | PR with a regression test; the graft retires when the fix is deployed |
| Platform engineer | No lock-in, low overhead | Standard Proxy-Wasm interpreter; measured dormant overhead |

### 2.5 Prerequisites (Honest TAM)

All must hold, and the README says so:

1. Traffic passes through an Envoy we configure.
2. An accurate OpenAPI 3.x request schema exists for the route. **The oracle is only as good as the spec.** Swagger 2.0 is accepted only through a documented, recorded conversion.
3. `wiregraft init` has run **before** the incident. It enables the WireGraft filter slot (no-op by default) and the tap on each **guardable route**, and adds per-route timeouts on those routes. Other routes are not changed.
4. Bodies are JSON. Media types come from the spec's `requestBody.content` plus `application/*+json`.
5. Scope: **one guardable route per ECDS slot**. The demo has one. Multi-route slots are [ROADMAP].

### 2.6 Prior Art and Honest Differentiation

| Alternative | Good at | Lacks for this use case |
| --- | --- | --- |
| OWASP Virtual Patching (WAF/IPS) | Blocking exploitation of a known vulnerability without changing code [VERIFIED: OWASP cheat sheet] | Hand-written rules; no evidence about healthy traffic; no value-preserving rewrite; rules persist |
| coraza-proxy-wasm | WAF as a Proxy-Wasm filter in Envoy/Istio [VERIFIED: GitHub] | Generic rules; blocks rather than normalizes |
| Envoy route match, `direct_response`, Lua `gsub` | Fast, native | No JSON-structure awareness and no evidence. A naive regex corrupts edge cases, shown by `docs/WHY-NOT-REGEX.md` with vectors executed in CI (GO-19) |
| Feature flags | Disable code paths | Do not help with external drift |
| Envoy dynamic Wasm / Istio WasmPlugin | Plumbing | Load anything that compiles |

The novelty is the **closed loop**: capture → typed IR → certified interpreter → separate-domain evidence → live dry run → two-phase human approval → swap → self-expiry → upstream fix.

### 2.7 Non-Goals

1. No business-meaning mutation on the wire (Class C goes to a PR only).
2. Not a rollback replacement; not for incidents caused by our own deploys.
3. No database or state repair.
4. No promotion to enforce without a human approval bound to dry-run evidence.
5. No replay of non-idempotent requests against any production backend.
6. No non-JSON body handling.
7. No free-form generated graft code.

### 2.8 From Hackathon to Product (README)

1. Open-source core: interpreters, verifier, controller, Operating Room.
2. Paid layer later: `production` profile (two approvers, WebAuthn, KMS, SSO, holdout and ramp, break-glass, incident bundles).
3. Bring your own LLM for triage assistance.

---

## 3. Hackathon Compliance

Rules re-checked Dec 1, 2026 [VERIFIED: kiroween.devpost.com/rules]. If the Rules change, the Rules win.

### 3.1 Core Requirements

| Requirement | Our implementation |
| --- | --- |
| Deadline **Fri Dec 4, 2026, 2:00 PM PT = Sat Dec 5, 05:00 WIB** | Freeze Fri 18:00 WIB; submit target Fri 23:00 WIB |
| Team ≤ 3 registered members | Solo entrant: one registered member (the builder); student status in D-01 |
| Created during the Submission Period (Oct 30 – Dec 4, 2026) | Genesis commits in period, all three repos |
| Public GitHub repo, OSI license visible in About | Unmodified Apache-2.0 `LICENSE`. Post-push check that the badge appears; the flag in `docs/rules-checklist.md` stays `false` until checked |
| `/.kiro` at the repo root, not ignored | CI `check-kiro-dir` |
| Video < 3 min, public YouTube, no third-party trademarks or copyrighted music without permission | §16.3 |
| Kiro write-up, including PBT questions | §16.4 |
| OSS reuse respects licenses and is disclosed | `THIRD_PARTY.md` with SPDX IDs, including vendored crates (`cargo vendor`) |
| Works as shown | Truth Table; Live / Recorded / Replay labels |
| Free, unrestricted testing until the Judging Period ends (Jan 29, 2027, 1:00 PM PT) | §15. Every judge path needs **0 Kiro credits** (§15.5) |

### 3.2 Kiro Credits

Status: **redeemed** by the solo builder: **4,000 credits**, recorded in `docs/ADMIN.md` (redemption date and plan only; the voucher code is never committed). Redeemed credits expire **Dec 31, 2026, 11:59 PM PT** [VERIFIED: Rules]. Nothing in any judge path may depend on credits (§15.5). The Kiro account used by the `kiro-ops` OS user is recorded in `docs/ADMIN.md` together with its plan and quota impact.

### 3.3 Prizes and Bonus Conditions

One project can win **either** one Overall **or** one Category prize, plus eligible bonuses.

| Prize | Condition (Rules) | Our action |
| --- | --- | --- |
| Overall / Best Frankenstein | 5 criteria × 20% | Whole document |
| Best Demo | Highest Presentation score **and** top 10% overall | §16, §15 |
| Best Kiro Crew App | Separate repo; **same GitHub account** as the main submission; **created during the Submission Period**; judged among the **top 50** eligible submissions with a Crew repo link | §11, GO-18 |
| Best Student Project | **All** members are students; LinkedIn, **student emails**, year and degree, school; enrollment proof on request | §3.4 |
| Bonus Blog | Public post about Kiro and the build on a third-party platform, **stating it was written as part of the Kiroween 2026 hackathon**, published within the Submission Period; URL in the form | §16.5 |
| Social Blitz | Post **starts with** `#KiroweenHackathon26`; states our favorite Kiro feature and how it changed our approach; link in the form; profile matches the submission | §16.6 |

### 3.4 Student Roster Gate (Binary) [DECISION-OPEN: D-01]

The Student box is checked only if, by **Thu Dec 3, 18:00 WIB**, the solo builder (the only registered member, which satisfies "all members") has a student email, LinkedIn URL, year and degree, school name, and privately stored enrollment proof (never committed). Otherwise it stays unchecked. Public documents use neutral wording ("Three-Track Execution Split").

### 3.5 Repository Topology

| Repo | License | Contents | Runs alone? |
| --- | --- | --- | --- |
| `wiregraft` (main) | Apache-2.0 | `/.kiro` (build workspace), `KIRO-MAP.md`, `ops/.kiro` (incident workspace), interpreters, verifier, controller, API, UI, scenarios, scripts, docs | **Yes**, including the in-app approval flow and `make demo` |
| `wiregraft-oncall-crew` | Apache-2.0 | Crew app | Needs a `wiregraft` API (hosted sandbox or local `make demo`) |
| `wiregraft-power` | Apache-2.0 | Kiro Power | Needs `wiregraft` release binaries |

All three repos live on the **same GitHub account** as the Devpost submission.

### 3.6 Genesis-Commit Discipline

1. Specs and steering for each component are committed before its implementation. CI `check-spec-first` enforces this.
2. No force-push on `main`.
3. Each demo graft commits its IR and EARS spec under `ops/.kiro/specs/grafts/<graft-id>/`.
4. **Genesis commit contents (spec-first, solo builder):**
   - `wiregraft`: `LICENSE` (unmodified Apache-2.0), `.gitignore` (never ignores `/.kiro` or `ops/.kiro`), `.gitattributes` (LF everywhere), `Makefile` (+ `mk/ssot.mk`), `README.md` (Appendix D.1 skeleton, no claims before gates pass), `THIRD_PARTY.md`, `CODEOWNERS` (covers `policy/`, `schemas/`, `keys/`, this file, steering, scripts, CI), `SSOT-Kiroween.md`, `KIRO-MAP.md`, `schemas/`, `scripts/`, `.github/workflows/ssot.yml` (Linux + Windows), `.kiro/steering/`, `.kiro/specs/`, `ops/.kiro/steering/`, `ops/permissions.example.yaml`, `docs/` (generated files, `GO/STATUS.md`, `ADMIN.md`, `rules-checklist.md`, `PBT-COUNTEREXAMPLES.md`, `DESIGN-RATIONALE.md`).
   - `wiregraft-oncall-crew`: `LICENSE`, `.gitignore`, `.gitattributes`, `README.md` (clean-profile install, enabling third-party apps), `.kiro/specs/crew-app/`.
   - `wiregraft-power`: `LICENSE`, `.gitattributes`, `README.md` (planned `plugin.json`, `mcp.json`, `skills/graft-incident/SKILL.md`).
   - **Not** in the genesis commit: Kiro hook files (`.kiro/hooks/`, `ops/.kiro/hooks/wiregraft.json`). They are created in the Kiro IDE hook UI so their `v1` format is authentic (§10.3).
   - `docs/ADMIN.md` is public: it never contains voucher codes, private keys, or enrollment proofs.

### 3.7 Judges

The judge list is published on the Devpost overview page; the panel may change. No public artifact names judges or maps them to criteria. Deliverables target both human and automated review: README quickstart, `KIRO-MAP.md`, `docs/KIRO-TRACE.md`, `docs/KIRO-VALUE.md`, `docs/rules-checklist.md`.

### 3.8 Regional Availability

The solo builder confirms, and records in `docs/ADMIN.md`, that the Kiro features WireGraft depends on work in the builder's region. Gaps are escalated in writing to the hackathon manager.

---
## 4. Trust Model

### 4.1 Hosts, Domains, and Processes

| Domain | Where | Contains | Holds | Can reach |
| --- | --- | --- | --- | --- |
| **D1 Agent** | Builder's laptop, separate OS user **`kiro-ops`** (or a VM), opened on the `ops/` incident workspace | Kiro IDE/CLI agents, `wiregraft` MCP client | Only a scoped **D1 token**. No SSH keys, no Docker group, no Docker socket, no cloud credentials, no `keys/` | `wg-api` D1 endpoints only (per-UID egress firewall) |
| **D2 Verifier** | VPS, container `wg-verifier`, user `wgverify`, CPU-pinned | Interpreter certification and graft evidence runs, backend differential | **Verifier signing key** (Docker secret on tmpfs) | Test containers on an internal network; `wg-controller` over a Unix socket |
| **D3a Controller** | VPS, container `wg-controller`, user `wgctl`, **no internet listener** | Layer 2, ECDS server, activation, canary prober, breaker, ledger and ledger key, approver registry, revocations, module store, RAM corpus ring, timers | **Ledger key** (≠ verifier key); verifier public-key allowlist; keyed approver public keys | Envoy (xDS and admin over Unix sockets), D2 |
| **D3b API** | VPS, container `wg-api`, user `wgapi` | Public read endpoints, sandbox lane, D1 endpoints, approval intake | No keys | `wg-controller` through a narrow, fixed-schema RPC |
| **Crew (builder mode)** | Builder's machine | Crew backend in `keyed` mode | **Keyed approver private key**, never committed | `wg-api` |
| **Crew (judge mode)** | Judge machine | Crew backend in `demo` mode | **No key** | `wg-api` (sandbox) or local `make demo` |

Requirements:

- The reverse proxy forwards only an allowlist of paths to `wg-api`.
- The Envoy admin interface listens on a **Unix domain socket** on a volume shared only with `wg-controller` [VERIFY-BUILD]. A loopback address would be unreachable from another container.
- `keys/` in the repo contains public and test keys only. CI secret scanning rejects private key material.
- `kiro-ops` hardening:
  - `~kiro-ops/.kiro` is root-owned and read-only (user-level steering and MCP definitions cannot be changed by the agent user);
  - outbound traffic for that UID is restricted to `wg-api`;
  - its Kiro account and plan are recorded in `docs/ADMIN.md`.

### 4.2 Verifier Flow (D2)

1. Receives `{graft_id, semantic_ir, route_scope, openapi_spec_sha256, envoy_effective_config_sha256}` from `wg-controller`. `requested_by` is set by `wg-api` from the authenticated D1 token.
2. Validates the IR: schema, `deny_unknown_fields`, no duplicate keys, RFC 8785 canonical form, size and depth limits.
3. Computes `tier(ir)` (§5.2).
4. Selects the matching certified interpreter by hash and checks that its interpreter certificate is valid and **not revoked**.
5. Picks the seed with a CSPRNG and enforces `num_cases ≥ policy.min_cases`.
6. Runs graft evidence (§6.3), using test Envoys rendered from the **same template** as the live Envoy (§7.10).
7. Signs the graft certificate only if every required check passes. Otherwise returns a structured failure with a shrunk counterexample (UI state E1).
8. **Certificate cache:** results are cached by `(semantic_ir_sha256, interpreter_cert_sha256, envoy_effective_config_sha256, backend digest)`. A cache hit is labeled **Recorded** in the UI, with the original run time.

### 4.3 Gate Layers

| Layer | Where | Role | Security boundary? |
| --- | --- | --- | --- |
| Layer 1 | Kiro Permissions + PreToolUse hook on `wiregraft/graft_activate_observe` in the incident workspace | Stops the agent early with a readable reason | **No** (advisory) |
| Layer 2 | `wg-controller` | Checks certificates, interpreter status, tier, imports, approvals, scope, effective config, runtime guard; then pushes ECDS | **Yes** (authoritative) |
| Layer 3 | Interpreter module | Self-expiry at `expires_at` | Backstop |

### 4.4 Approval Model (Single Normative Place)

Canonical schema for approval records: `schemas/approval.json`.

**Two phases:**

| Phase | Binds | Approved by | Effect |
| --- | --- | --- | --- |
| **A1 `ENTER_OBSERVE`** | `{cert_sha256, plugin_config_sha256.OBSERVE, approver_id, audience, ts, nonce}` | `demo` profile: automatic by policy, approver class `auto_demo` (labeled "auto dry run, demo"). `production`: human | Pushes the dry-run configuration (no traffic change) |
| **A2 `PROMOTE_ENFORCE`** | `{cert_sha256, plugin_config_sha256.ENFORCE, promotion_record_sha256, approver_id, audience, ts, nonce}` | Always a human | Pushes the enforce configuration |

**Three approver classes** (`policy/approvers.toml`, changed only by human-reviewed PR with CODEOWNERS):

| Class | Secret | Valid for | Recorded as |
| --- | --- | --- | --- |
| `keyed` | Private key held by the deployment owner's Crew backend (builder's machine), never committed | Any audience the registry allows; required for `production` | `keyed_approval{approver_id}` |
| `sandbox_demo` | None | **Only** `audience = sandbox-room-*` **and** `catalog_only = true` (grafts from the pre-certified sandbox catalog) | `demo_approval{room_session}`, labeled "Demo approval (unauthenticated session)" |
| `auto_demo` | None | **Only** phase A1 `ENTER_OBSERVE` under the `demo` profile; never carries a signature or pairing code; never valid for A2 | `auto_approval{policy: demo}`, labeled "Auto dry run (demo)" |

Rules:

1. Layer 2 rejects a `sandbox_demo` approval for any other audience or for the `production` profile, and an `auto_demo` approval for A2 or outside the `demo` profile: `403 DEMO_APPROVAL_OUT_OF_SCOPE`.
2. A2 cannot exist before its promotion record exists, and A1 can never be used for an ENFORCE push (scope check).
3. Approver ≠ requester is checked on identities set by `wg-api` (D1 token, room session) or the keyed registry, never on body strings.
4. **Pairing (sandbox):** each room session shows a 6-character **pairing code**. A demo approval from a Crew dashboard must carry the code; it binds that approval to that room session. Every event carrying the same `room_session` resets the room's idle timer, including Crew approvals.
5. **Keyed mode (builder runs and production):** the Crew backend signs only when the approval comes from its own dashboard session with a valid `X-Crew-Proxy` header. The signing endpoint is on an explicit denylist for Crew agents, so no agent tool can reach it. A typed 6-character challenge derived from `{cert_sha256, nonce}` is COULD for the hackathon and MUST for `production` [ROADMAP].
6. **Local `make demo`:** generates an ephemeral `keyed` keypair at startup and registers its public key locally, so the keyed path can be tested end to end without any shared secret.
7. `production` profile [ROADMAP]: two keyed human approvers; WebAuthn.

### 4.5 Interpreter Trust Lifecycle

- Layer 2 check 10 (§8.2) verifies the interpreter certificate: valid DSSE from an allowlisted key, same `module_sha256` as the module about to be pushed, not revoked or deprecated, thresholds met.
- `policy/revocations.toml` lists revoked modules, interpreter certificates, key IDs, and approvers. It changes only through human-reviewed PRs. **On change, the controller automatically ungrafts every active graft that depends on a revoked item within ≤ 5 s** and writes a ledger entry. New activations then get `403 INTERPRETER_REVOKED`.
- `vm_id = "wg-<module_sha256[:12]>-<slot_id>"`: one VM per module per slot, reused across normal mode transitions; only a VM-trap recovery re-push appends `-r<gen>` (§6.7). Interpreter code holds no mutable global state (CI lint bans `static mut`, `thread_local!`, and global interior mutability). Per-worker counters live in the root context and are mirrored to Envoy gauges.

---

## 5. Graft IR, Classes, and Execution Model

### 5.1 IR (`wiregraft.ir.v2`)

Canonical schema: `schemas/graft-ir.v2.json`. The example below is illustrative.

```json
{
  "ir_version": "wiregraft.ir.v2",
  "graft_id": "graft-20261202-001",
  "route_scope": { "method": "POST", "path": "/api/v1/items" },
  "openapi_spec_sha256": "<sha256>",
  "media_types": ["application/json"],
  "action": "NORMALIZE",
  "transforms": [ { "op": "int_from_lexical", "json_pointer": "/limit" } ],
  "policy": {
    "overflow": "PASSTHROUGH",
    "content_encoding": "PASSTHROUGH",
    "signed_requests": "PASSTHROUGH",
    "max_spans": 16,
    "ttl_seconds": 86400
  }
}
```

- `route_scope.path` is an **exact path** (no prefix). Matching ignores the query string.
- `semantic_ir` is the IR without `graft_id`. `semantic_ir_sha256` = SHA-256 of its RFC 8785 (JCS) canonical form.
- Renewals count per `(semantic_ir_sha256, route_scope)`.
- `failure_policy` is derived from tier and mode (§7.6), never chosen in the IR.

### 5.2 Tier Function

The IR JSON Schema uses `if/then` constraints so that invalid combinations fail validation. `tier(ir)` is a pure, total function in `crates/graft-ir`:

```text
tier(ir) =
  if !valid_schema(ir)                                            -> REFUSE
  if ir.action == NORMALIZE
     and ir.policy.{overflow, content_encoding, signed_requests} == PASSTHROUGH
     and 1 <= len(ir.transforms) <= 4
     and every t: t.op ∈ NormalizeTable
                  and schema(route, t.json_pointer).type matches t.op
                  and t.json_pointer has no array index or wildcard
                  and depth(t.json_pointer) <= D_ptr (default 8)       -> NORMALIZE
  if ir.action == BLOCK and ir.transforms == [] and ir.trigger ∈ BlockTable
     and (ir.trigger.group == A1_SYNTAX
          or ir.schema_amendment is present and keyed-signed)         -> BLOCK
  otherwise                                                           -> REFUSE
```

Anything unknown is REFUSE. No LLM is involved.

### 5.3 Normalize (Class B): Closed Table and Byte Rules

| Transform | Precondition on the raw token bytes | Action |
| --- | --- | --- |
| `int_from_lexical` | The field is declared `type: integer`. The raw bytes between the quotes contain **no backslash** and match `^(0\|-?[1-9][0-9]*)$`, which rejects `-0`, `+1`, `007`, empty strings, and spaces. The value is within the schema's `minimum`/`maximum`/`format`, and abs(value) ≤ 2^53 − 1 unless the route declares `upstream_numeric: int64_exact` | Delete the two quote bytes of that token |
| `bool_from_lexical` (COULD) | The field is declared `type: boolean`; the raw bytes between the quotes are exactly `true` or `false`, with no backslash | Delete the two quote bytes |

Byte and structure rules:

1. **Keys** are compared after escape decoding into a fixed 64-byte buffer. A key longer than 64 bytes is "no match." A key containing a lone surrogate escape (`\ud800` without a pair) is "no match."
2. **Duplicate keys** on a declared pointer → no transform for the request, plus metric `wg.dup_key`.
3. **Escaped token contents** (any backslash) → no transform.
4. **Span limit:** more than `max_spans` matches → no transform, plus a metric.
5. **Depth (REQ-B-04):** the depth counter is a `u16` with checked increments. Depth greater than `D_max` (default 64), or a failed increment, → **Bypass** (no transform) plus `wg.depth_bypass`. Pointer matching uses a per-depth frame bitset of size ≤ `D_max`, so a key at the wrong level never matches.
6. **Compaction:** one pass, two pointers, in place. Inside Wasm memory there is no second buffer. The ABI copy across the host boundary (read once, write once) is acknowledged and measured.
7. No JSON re-serialization anywhere on the write path.
8. **Signed requests** (`*-Signature`, `Signature`, `Content-Digest`, `Digest`, `Content-MD5`, `x-amz-content-sha256`, `Authorization: AWS4-HMAC*`) → passthrough. Detecting the wildcard `*-Signature` requires iterating the header map (`proxy_get_header_map_pairs`).
9. **Content-Encoding** present → passthrough.
10. **Over-size** → Bypass (§7.4).
11. **Idempotent routes** (`Idempotency-Key`): Normalize applies only if the route declares that its idempotency fingerprint is computed after parsing. Otherwise passthrough.

Normalize never produces a local reply. How this is enforced depends on D-13 (§5.6).

### 5.4 Block (Class A): Split Trigger Table

| Group | Trigger | Reply | Amendment needed? |
| --- | --- | --- | --- |
| **A1 Syntax** | `invalid_utf8` (raw body bytes are not UTF-8) | 400 | No |
| A1 | `json_syntax_error` (strict RFC 8259 tokenizer), including an empty body on a route that requires a body | 400 | No, **but only if I-14(c) confirms the pinned backend also rejects or crashes on it** |
| **A2 Contract-tightening** | `string_contains_nul(json_pointer)` on **decoded** content, including `\u0000` | 400 | **Always** |
| A2 | `json_depth_exceeds(n)` | 400 | **Always** |
| A2 | `body_exceeds(bytes)` | 413 | **Always** |
| A2 | `unsupported_content_encoding` | 415 | **Always** |

A `schema_amendment` `{description, rule, rejected_examples[], signer}` is signed by a **keyed** approver. After an amendment, the I-1 generator is derived from the amended schema, and the UI says "Contract tightened." The problem+json `status` field equals the HTTP status. WireGraft never emits 422.

Every Block local reply carries `x-wiregraft-action: block`.

### 5.5 Refuse (Class C)

1. UI: "Refused: this change alters business meaning (for example, clamping −5 to 1). No wire graft is possible."
2. Layer 1 blocks the agent's `graft_activate_observe` for a Refuse IR (Kiro Permissions `ask` plus hook exit 2).
3. Layer 2 returns `403 TIER_C_NOT_ACTIVATABLE`.
4. The Crew app opens an upstream issue or PR draft (§11.5).
5. **Live tier dry-run:** `POST /api/v1/tier` (public, stateless, size- and rate-limited) runs the same `tier()` function.
6. **Real controller 403:** `POST /api/v1/sandbox/{room}/cheat` (room-scoped) forwards a fixed Refuse IR to `wg-controller` over RPC and returns the controller's actual `403 TIER_C_NOT_ACTIVATABLE`. Anonymous rejections go to the audit log, not the signed ledger (§8.5).

### 5.6 Execution Model: Two Interpreters and the ABI Decision (D-13)

| Module | Implements | Required host calls |
| --- | --- | --- |
| `wg-normalize.wasm` | Shared streaming tokenizer, Normalize table, modes OFF/OBSERVE/ENFORCE | header get and header-map pairs; request header replace/remove (code touches only `content-length`); response header add (only `x-wiregraft-action`); body get/set; current time; metrics; log |
| `wg-block.wasm` | Shared tokenizer, Block table, modes OFF/OBSERVE/ENFORCE | header get and header-map pairs; body get; local reply; current time; metrics; log |
| `wg-passthrough.wasm` | Default configuration only; increments `wg.on_configure` | metrics; log |

`proxy_continue_stream` is **not** required. Returning Continue from the body or trailers callback resumes headers paused with StopIteration [VERIFIED: Envoy `envoy/http/filter.h`]. It would be added only if GO-14 S4 or S13 show an asynchronous resume is needed.

**D-13: how capability per tier is enforced.**

| Option | Description | Capability claim allowed |
| --- | --- | --- |
| **R: raw ABI** | `crates/wg-abi` (< 400 lines, the only crate allowed `unsafe`, audited) declares `extern "C"` imports for exactly the host calls above and exports `proxy_abi_version_0_2_1`, `proxy_on_memory_allocate`, `proxy_on_context_create`, `proxy_on_vm_start`, `proxy_on_configure`, `proxy_on_request_headers/body/trailers`, `proxy_on_response_headers`, `proxy_on_log`, `proxy_on_done`, `proxy_on_delete`. Logic crates keep `#![forbid(unsafe_code)]`. CI: `wasm-objdump -x -j Import` equals the allowlist exactly. `#![no_std]` + `alloc` is possible, which also makes the panic gate achievable | "The Normalize interpreter physically cannot send a local reply" |
| **S: stock SDK** | Uses `proxy-wasm` crate. An SDK build is reported to pull in 32 `proxy_*` imports, including `proxy_send_local_response`, because trait-object vtables link every hostcall [VERIFY-BUILD: reproduce in GO-2 step 0] | "The Normalize interpreter never calls local reply (tested by I-13 and a call-site lint)" |

**Default:** attempt R as GO-2 step 0 (time-box 4 h). If it is not green by **Wed 20:00 WIB**, use S and the S wording. Either way, the restriction on **which header names** a module may change is enforced by code and tests, not by the import set (an import permits a function, not specific arguments).

Ungraft and modes:

- **Ungraft** pushes the same interpreter with `mode: OFF`. The VM stays warm, so there is no recompilation and no isolate destruction per cycle.
- Full unload to `wg-passthrough` happens only on retirement, expiry, or revocation.
- Self-expiry inside the module behaves exactly like `mode: OFF`.

---

## 6. Verification Contract

### 6.1 Principles

1. Verification yields **evidence**, reported with its statistical meaning.
2. The tested artifact is the exact module hash, plugin configuration, and **effective Envoy configuration** that will run live.
3. Generators over-approximate the valid space. Unsupported schema keywords make the verifier refuse to certify (`UNSUPPORTED_SCHEMA_KEYWORD`), and this behavior is tested.
4. Envoy and the active pinned backend are part of the oracle. Native harnesses are for speed and shrinking.
5. A live dry run is required before enforce.
6. Every invariant runs in **both** OBSERVE and ENFORCE modes unless stated otherwise.

### 6.2 Interpreter Certification (Once per Interpreter Version)

| Check | Method |
| --- | --- |
| Tokenizer and table properties over **arbitrary valid IRs** (`Gen_ir`: varied pointers, depths, escaped keys, duplicates) | Native PBT with a Proxy-Wasm host-model state machine: `headers_committed` flag, **random stream termination** (reset, timeout, abort, local reply, trap), random chunking |
| I-15 decision equivalence and I-16 buffer accounting | Native PBT + Envoy (GO-14 S12) |
| Coverage-guided fuzzing | `cargo-fuzz` per target; `min_fuzz_cpu_hours` recorded honestly (hackathon: 2 h per target) |
| Import gate | D-13 R: exact allowlist. D-13 S: recorded import list + call-site lint ("no call to `send_http_response` in `wg-normalize`") |
| Panic gate | D-13 R: zero reachable panic sites. D-13 S: zero panic sites in logic crates (`wg-core`, tokenizer, tables) + `docs/panic-sites.md` inventory of SDK/alloc sites + fuzzing with 0 traps |
| Strip provenance | Build with `strip = "none"`, check the unstripped file, run `wasm-tools strip`, record `sha256(unstripped)` and `sha256(stripped) == module_sha256` |
| Wasm feature check | `wasm-tools validate` with the feature set of the pinned V8 |
| Fault behavior | GO-12 |
| Cost | Worst-case corpus per size class (maximum nesting, dense escapes, many small keys, long pointers): Wasmtime fuel `a + b·n` for **linear-cost** evidence; **V8 wall-clock p99 on Envoy is the production number**. Hostcall copy cost measured separately |

Output: an **interpreter certificate** (DSSE) binding `module_sha256`, `unstripped_sha256`, `source_commit`, `cargo_lock_sha256`, toolchain image digest, `imports_sha256`, `memory_max_pages`, `abi_path` (R or S), fuzz CPU-hours, fuel model, and the V8 timing table.

### 6.3 Invariants (Per Graft Unless Noted)

| ID | Name | Statement |
| --- | --- | --- |
| **I-1** | Healthy identity (Envoy-vs-Envoy) | For every request in `Gen_iid ∪ Gen_directed ∪ Corpus_live_accepted`, the upstream message from `envoy-graft` equals the one from `envoy-ref` (same digest and effective config, except that the graft slot runs `wg-passthrough`). Messages are compared parsed: request line, header multiset, de-framed body bytes. Envoy-owned fields listed in `policy/normalization.toml` are normalized first (exhaustive and versioned: `x-request-id`, `x-forwarded-*`, `x-envoy-*`, injected `traceparent`, `date`). Changes to that list need CODEOWNERS review. Runs in OBSERVE and ENFORCE |
| **I-2A** | Block containment | For every captured poison and every mutant still matching the trigger, the reply has the trigger's status and **0 bytes reach the upstream socket** |
| **I-2B** | Value preservation + minimal edit | For every acted request, the `envoy-graft` upstream bytes equal the `envoy-ref` bytes with only the declared quote bytes removed (and `content-length` adjusted per I-3). For each declared field, `value(out) == lexical_value(in)` |
| **I-2B-obs** | Dry-run byte identity | In OBSERVE mode with the drift corpus, `envoy-graft` equals `envoy-ref` exactly (after normalization). REQ-O-01 maps here |
| **I-2B-D** | Parser differential | `parse(out) == parse(in)[ptr := int]` for `serde_json` and the backend's own parser (MUST); Python `json` and Go `encoding/json` (SHOULD). Cases: duplicate keys, escaped keys, BOM, UTF-16/32, lone surrogates, NaN/Infinity, very large numbers |
| **I-3** | Framing | On the upstream socket: never both `content-length` and `transfer-encoding`; `content-length`, when present, equals the forwarded body length. Matrix includes upstream H1 and H2. Framing toward the upstream is decided by the presence of `content-length` in the request header map. The filter never touches `transfer-encoding` (H1 chunked is decoded by Envoy's codec; HTTP/2 forbids the header) |
| **I-4** | Bounded work | Interpreter level (§6.2), re-checked on this IR's pointer set with the worst-case corpus |
| **I-5** | Tier soundness | D2 and D3 independently re-derive `tier()`. Forged or mismatching tiers are rejected |
| **I-6** | Route isolation | Requests outside `route_scope` (other paths, other methods, query variants, `//`, trailing `/`, `%2e`, `;params`, case, method override) are identical between `envoy-ref` and `envoy-graft`, and the graft filter and tap **do not run** on them (filter activation counters stay at 0) |
| **I-7** | Encoding and framing matrix | Content-type (spec media types, case, parameters, absent, `text/plain`, form, `+json`) × content-encoding (none, gzip, br) × downstream framing (H1 CL, H1 chunked, H2 with CL, H2 without CL, H2 trailers, empty body with `END_STREAM` on HEADERS, empty DATA with `END_STREAM`) × upstream protocol (H1, H2) × size (below / above `MAX_BODY`) × mode (OBSERVE, ENFORCE). One declared outcome per cell; cells rejected by Envoy's codec are counted as `ENVOY_REJECTS` |
| **I-8** | Self-expiry | After `expires_at`, behavior equals `mode: OFF` even if the controller is stopped; ±10-minute clock jumps behave as documented |
| **I-9** | Dry-run veto | §6.6 |
| **I-12** | Injection robustness | GO-8 typed criteria (§9.4) |
| **I-13** | Tier-behavior binding | (a) Normalize never yields a local reply (over-size, encoded, non-JSON, and empty bodies included). (b) `behavior_sentence(ir)` is injective over every behavior-changing IR field |
| **I-14** | Real-backend differential | §6.5 |
| **I-15** | Decision equivalence | For any IR in `Gen_ir`, any bytes `b`, and any chunking `c(b)` (splits at every offset, including inside escapes, keys, and numbers): `decision_observe(c(b)) == decision_enforce(b)`. Both modes call the same tokenizer function |
| **I-16** | Buffer accounting | After **every** termination path (end of stream, `RST_STREAM`, client disconnect, idle timeout, local reply, trap/reload, cancelled `Expect: 100-continue`), the buffered-stream gauge returns to its prior value. Native host model with random termination, plus Envoy: 10,000 aborted streams → gauge 0 |

### 6.4 Statistical Honesty

- The 95% bound ≈ 3/N is reported **only for `N_iid`** (`Gen_iid`).
- Directed and corpus cases are reported as counts without a bound.
- The approval card shows `N_iid` explicitly: "0 counterexamples in N_iid = 10,000 independent cases (95% bound ≈ 0.03%) + D directed + R corpus (no bound)."

### 6.5 Real-Backend Differential (I-14)

**Infrastructure:**

- Two identical backend instances (`backend-direct`, `backend-via-graft`) start from the same snapshot and are reset **per batch**, or per case when the route has uniqueness constraints.
- Both run with tmpfs volumes and access logs off.
- `policy/response-normalization.toml` (versioned) lists volatile response fields: derived from `readOnly`, `format: date-time`, and `uuid` in the spec, plus an explicit list. Changes need CODEOWNERS review, and the file's hash goes into the certificate.

**Definitions:**

- **F (failure set)** for Normalize: {400, 422}. For Block: {5xx, upstream timeout, upstream reset}.
- **Accepted:** status not in F, not 5xx, and the response validates against the route's declared success schema when one exists. 401, 403, 404, and 409 are "not accepted, not failure," and are reported separately.

**Checks:**

- **(a)** The healthy corpus sent directly and through `envoy-graft` gets the same status and normalized response body.
- **(b)** Every Normalize output is Accepted. The directed generator **always** includes int32 and int64 edges (`2147483647`, `2147483648`, `-2147483649`, `9007199254740991`, `9007199254740992`) regardless of the schema's `format`.
- **(c)** Every Block trigger input sent directly is rejected or crashes the backend. If the backend accepts it, the trigger is invalid for this backend (amendment or REFUSE).

### 6.6 Dry Run (Observe) and Promotion (I-9)

- **Mechanics:** a streaming observer that never pauses or buffers. Every callback returns Continue, and the tokenizer keeps O(1) state across chunks. Eligibility rules (media type, encoding, size, absent content-type, `eos`) are **identical** to ENFORCE (§7.3).
- **Correlation:** the decision and the upstream outcome are joined at stream end (`on_log`/`on_done`). Each request ends in one of three statuses:
  - `decided` — the decision was complete before the response;
  - `undetermined` — the upstream answered before the request body ended, which streaming decoders do;
  - `aborted`.
  `undetermined` and `aborted` are excluded from `V_min`.
- **Veto:** a `decided` request the graft would act on whose upstream outcome is not in F. UI wording: **"Upstream disagreed"**.
- **Counters** are Envoy stats scraped by `wg-controller` every second (every 10 ms while an activation is in progress). The controller latches maxima and detects counter resets (reloads), so a reload cannot erase a veto.
- **Promotion record** (controller-signed, schema `schemas/promotion-record.json`): `{cert_sha256, profile, window_s, requests_seen, would_act_decided, vetoes, accepted_not_acted, undetermined, aborted, healthy_per_scope[{method, media_type, count}], distinct_client_sources, traffic_label, ts}`. A record is signed only when `vetoes == 0`.
- **Promotion rule:**
  - `vetoes == 0`;
  - `would_act_decided ≥ V_min`;
  - `requests_seen ≥ S_min`;
  - `accepted_not_acted ≥ H_min`, so there is evidence about healthy traffic;
  - at least one healthy request per media type and method in scope;
  - `(undetermined + aborted) / requests_seen ≤ 2%`, otherwise `EVIDENCE_INVALID`.

  Thresholds:
  - `demo`: T_min 20 s, V_min 30, S_min 150, H_min 100, `traffic_label: synthetic`.
  - `production` [ROADMAP]: T_min 10 min, V_min 200, S_min 1,000, H_min 500, at least 2 distinct client sources.
- **The dry run shows no harm; it does not show efficacy.** The A2 card says so. Efficacy is checked after enforce by the drift canary (§6.7).
- **Block trade-off:** during a Block dry run, poison still reaches the upstream for `T_min`, and a single poison request the backend happens to accept vetoes promotion. This is intended (Block must not tighten what the backend accepts) and is documented in the UI.

### 6.7 Breaker: Canary-Based (Single Normative Place)

**Principle:** signals an attacker can influence never auto-ungraft.

**Canary prober (owned by `wg-controller`).** Every `canary_interval_s` (default 5 s), it sends through Envoy, on the guarded route, using a dedicated client identity:

1. a **healthy canary**, which must match the `envoy-ref` outcome after response normalization;
2. a **drift canary**: for Normalize it must be Accepted (efficacy); for Block, the poison must be blocked with the trigger status;
3. a **near-miss canary**, which must pass through identically.

| Trip condition → automatic ungraft (all profiles) | Default |
| --- | --- |
| Healthy or near-miss canary fails | 2 consecutive |
| Normalize drift canary still rejected (fix not working) | 3 consecutive |
| Envoy-generated 5xx on the guarded route (not from upstream, identified by `x-wiregraft-local`) | > 0 within 30 s |
| Interpreter revoked (§4.5) | immediate (≤ 5 s) |

**VM failures** (trap, reload, FAIL_OPEN skip) **do not ungraft**:

- The controller first **re-pushes** the configuration to restore coverage. Normal mode transitions (OFF, OBSERVE, ENFORCE) reuse `vm_id = wg-<module_sha256[:12]>-<slot_id>` so the VM stays warm. A VM-trap recovery re-push appends a recovery suffix when needed to force a fresh V8 isolate: `vm_id = wg-<module_sha256[:12]>-<slot_id>-r<gen>`, where `<gen>` increments per recovery [VERIFY-BUILD: GO-14 S13].
- It raises a page-level alert and watches `wg.decisions / upstream_rq` on the guarded route (coverage; alert if < 0.95).
- Repeated VM failures (≥ 3 in 60 s) mark the interpreter version **suspect**, which a human can revoke.

**Alert-only signals:** `acted_upstream_rejected / acted`, blocked rate vs dry-run baseline, single-source spikes.

### 6.8 Corpus Provenance and Privacy

- A **RAM-only raw ring** in `wg-controller` holds sampled accepted and poison requests for **guardable routes only**. TTL ≤ 15 min. Container swap and core dumps are disabled.
- Raw bytes flow only controller → verifier over a Unix socket.
- WireGraft components never persist raw corpus bytes. D2 test containers (backends, `envoy-ref`, `envoy-graft`, recorders) run on tmpfs with access logs off and are destroyed after each run.
- **Canary-string test (part of GO-2):** a unique marker is planted in the corpus; after a run, every disk, volume, and log on the VPS is scanned; zero matches required.
- The certificate records `corpus {provenance, corpus_sha256, count}`, never raw bytes. In the sandbox the corpus comes from the generator and is labeled synthetic.

### 6.9 PBT in Kiro and the Counterexample Register

**GO-15** checks that Kiro IDE PBT generates and runs a property for **REQ-B-01** (I-2B splice) and/or **REQ-C-01** (`tier()`), which are pure Rust functions. REQ-B-02 is an Envoy-level differential and is therefore not a GO-15 target.

- **Fallback:** a TypeScript or Python reference model of the tokenizer and `tier()` runs under Kiro PBT, and Rust `proptest` runs the same properties in CI as a differential against it.

`docs/PBT-COUNTEREXAMPLES.md` entry format:

```text
PBT-CE-<nnn>
  property:     I-<id> + REQ-<id>
  origin:       organic | seeded-fault | oracle-mutant
  commit (bug): <sha>    seed: <u64>
  shrunk input: <escaped bytes>
  observed / expected
  fix commit:   <sha>
  found in:     Kiro IDE PBT | CI proptest | host-model | Envoy differential | backend differential
```

Organic candidates for a byte-level tokenizer and state machine, in rough order of likelihood:

1. Backslash parity: `{"a":"\\","limit":"1"}`
2. Key text inside a string value: `{"n":"\"limit\":\"2\"","limit":"1"}`
3. Chunk boundary inside a token or inside `\uXXXX`
4. Integer edges: `"-0"`, `"007"`, `"-"`, `"0"`, `"9007199254740992"`
5. Duplicate keys and escaped keys
6. Stale `content-length` after a splice
7. Depth counter wrap or saturation
8. 64-byte and 65-byte keys sharing a prefix with the pointer
9. **Buffered-stream counter leak on `RST_STREAM` mid-body** (host model with random termination)
10. Upstream response before end of stream (correlation)
11. Escaped key `limit` and lone surrogate `\ud800` in a key

**Recommended story:** #9 or #7. Both show PBT catching **state-machine** bugs that happy-path unit tests miss.

**Oracle mutation testing (SHOULD):** deliberately wrong interpreter variants (off-by-one splice, stale `content-length`, depth wrap, leaking counter, observe that mutates) must each be rejected by the differential. Any mutant that survives becomes a `seeded` or `oracle-mutant` PBT-CE with its fix.

**Seeded fallback:** at least one labeled `seeded` entry exists by **Wed 23:59 WIB**.

### 6.10 Certificates and Records (DSSE Envelopes)

**Graft certificate payload:**

```json
{
  "payloadType": "application/vnd.wiregraft.graft-evidence.v4+json",
  "payload": {
    "graft_id": "graft-20261202-001",
    "semantic_ir_sha256": "<sha256 JCS>",
    "tier": "NORMALIZE",
    "interpreter": { "module_sha256": "<sha256>", "interpreter_cert_sha256": "<sha256>", "abi_path": "R|S" },
    "plugin_config_sha256": { "OFF": "<sha256>", "OBSERVE": "<sha256>", "ENFORCE": "<sha256>" },
    "envoy_effective_config_sha256": "<sha256>",
    "runtime": { "envoy_image_digest": "sha256:<digest>", "envoy_build_version": "<x.y.z>", "v8_version": "<v>",
                 "runtime_guard_forward_added_data_on_continue": true,
                 "normalization_policy_sha256": "<sha256>", "response_normalization_sha256": "<sha256>" },
    "openapi_spec_sha256": "<sha256>",
    "media_types": ["application/json"],
    "route_scope": { "method": "POST", "path": "/api/v1/items" },
    "audience": { "envoy_cluster": "sandbox-room-1", "listener": "ingress_http" },
    "backend": { "image_digest": "sha256:<digest>", "commit": "<sha>", "label": "real-oss | our-test-backend" },
    "verification": {
      "seed_source": "verifier_csprng", "seed": 0,
      "n_iid": 0, "n_directed": 0, "n_corpus": 0, "counterexamples": 0,
      "iid_upper_bound_95": "3/n_iid",
      "envoy_diff_mismatches": 0, "backend_diff_failures": 0, "framing_violations": 0,
      "matrix_cells": { "passed": 0, "envoy_rejects": 0 },
      "modes_tested": ["OBSERVE", "ENFORCE"],
      "parsers_checked": ["serde_json", "backend"],
      "unsupported_schema_keywords": []
    },
    "corpus": { "provenance": "live_ram_ring | synthetic_sandbox", "corpus_sha256": "<sha256>", "count": 0 },
    "schema_amendment": null,
    "lifecycle": { "not_before": "<UTC>", "expires_at": "<UTC>", "max_renewals": 2, "renewal_key": "<semantic_ir_sha256 + route>" },
    "nonce": "<128-bit>"
  },
  "signatures": [ { "keyid": "wg-verifier-2026-12", "sig": "<base64>" } ]
}
```

- In the DSSE envelope, `payload` is the Base64 of the JCS-serialized payload; the example shows it decoded for readability. The same envelope shape is used for interpreter certificates and promotion records.
- `audience` is a label unless the ECDS channel has an mTLS identity. In the hackathon, the channel is a local Unix socket on one host, and the document says so.
- Values above are illustrations; the canonical contracts are `schemas/graft-cert.json` and `schemas/interpreter-cert.json`. Real examples come from real runs. The empty-input SHA-256 is rejected everywhere.
- Other records: interpreter certificate (§6.2), promotion record (§6.6), A1/A2 approvals (§4.4), schema amendments (§5.4), revocations (§4.5), ledger entries (§8.5).

---
## 7. Data Plane

### 7.1 Pins and Runtime Requirements

| Item | Requirement |
| --- | --- |
| Envoy | Pinned image digest, **≥ 1.39.1** (current at time of writing; record exact digest in Appendix C). Same digest for live, `envoy-ref`, `envoy-graft` |
| Runtime guard | `envoy.reloadable_features.filter_manager_forward_added_data_on_continue` MUST NOT be `false`. Checked at boot through admin `/runtime` and recorded in the certificate (Layer 2 check 8) |
| Wasm runtime | `envoy.wasm.runtime.v8`; V8 version recorded |
| Proxy-Wasm ABI | 0.2.1 |
| Admin | Unix domain socket shared only with `wg-controller` [VERIFY-BUILD] |
| Config source | Rendered from one template `deploy/envoy.yaml.tmpl` for live and test Envoys (§7.10) |

### 7.2 Reference Configuration (Normative Shape; Exact Field Names Confirmed in GO-14)

```yaml
# deploy/envoy.yaml.tmpl (rendered). Comments marked [VERIFY-BUILD] are checked by GO-14.
admin:
  address: { pipe: { path: /run/wg/envoy-admin.sock, mode: 0600 } }   # [VERIFY-BUILD]

layered_runtime:
  layers:
    - name: static
      static_layer:
        envoy.reloadable_features.filter_manager_forward_added_data_on_continue: true
    - name: admin
      admin_layer: {}                       # lets the controller flip weighted clusters for retire

dynamic_resources:
  ads_config:                               # Option G (gRPC ECDS)
    api_type: GRPC
    transport_api_version: V3
    grpc_services:
      - envoy_grpc: { cluster_name: wg_xds }

static_resources:
  listeners:
    - name: ingress_http
      address: { socket_address: { address: 0.0.0.0, port_value: 8080 } }
      per_connection_buffer_limit_bytes: 1048576        # >= MAX_BODY (demo 262144); kept at Envoy's 1 MiB default so other routes are unchanged
      filter_chains:
        - filters:
            - name: envoy.filters.network.http_connection_manager
              typed_config:
                "@type": type.googleapis.com/envoy.extensions.filters.network.http_connection_manager.v3.HttpConnectionManager
                stat_prefix: ingress
                use_remote_address: true
                normalize_path: true
                merge_slashes: true
                path_with_escaped_slashes_action: REJECT_REQUEST
                local_reply_config:
                  mappers:
                    - filter: { status_code_filter: { comparison: { op: GE, value: { default_value: 400, runtime_key: wg.local_reply_min } } } }
                      headers_to_add:
                        - header: { key: x-wiregraft-local, value: "1" }
                route_config:
                  name: local
                  virtual_hosts:
                    - name: app
                      domains: ["*"]
                      routes:
                        - name: guarded_items_post
                          match:
                            path: "/api/v1/items"                  # exact path, never prefix
                            headers: [ { name: ":method", string_match: { exact: "POST" } } ]
                          route:
                            timeout: 15s
                            weighted_clusters:
                              runtime_key_prefix: wg.retire.items_post
                              clusters:
                                - { name: backend_buggy, weight: 100 }
                                - { name: backend_fixed, weight: 0 }
                          typed_per_filter_config:
                            wg.graft.slot1:
                              "@type": type.googleapis.com/envoy.config.route.v3.FilterConfig
                              disabled: false                       # enables the slot on this route only [VERIFY-BUILD]
                            wg.tap.capture:
                              "@type": type.googleapis.com/envoy.config.route.v3.FilterConfig
                              disabled: false                       # [VERIFY-BUILD]
                        - name: default
                          match: { prefix: "/" }
                          route: { cluster: backend_buggy, timeout: 15s }
                http_filters:
                  # order: tap -> graft slot -> router (tap sees client bytes)
                  - name: wg.tap.capture
                    disabled: true
                    typed_config:
                      "@type": type.googleapis.com/envoy.extensions.filters.http.tap.v3.Tap
                      common_config:
                        static_config:
                          match_config: { any_match: true }                # refined in §9.1
                          output_config:
                            max_buffered_rx_bytes: 262144          # = demo MAX_BODY, so guarded payloads reach the RAM ring untruncated
                            max_buffered_tx_bytes: 4096
                            streaming: false                       # [VERIFY-BUILD] sink/streaming combination
                            sinks:
                              - format: PROTO_BINARY
                                streaming_grpc:
                                  grpc_service: { envoy_grpc: { cluster_name: wg_tap } }
                  - name: wg.graft.slot1
                    disabled: true                                  # off by default; enabled per route
                    config_discovery:
                      config_source: { ads: {}, resource_api_version: V3 }
                      default_config:
                        "@type": type.googleapis.com/envoy.extensions.filters.http.wasm.v3.Wasm
                        config:
                          name: wg-passthrough
                          vm_config:
                            vm_id: wg-passthrough
                            runtime: envoy.wasm.runtime.v8
                            code: { local: { filename: /etc/wg/modules/wg-passthrough.wasm } }
                          configuration:
                            "@type": type.googleapis.com/google.protobuf.StringValue
                            value: '{"mode":"OFF"}'
                          failure_policy: FAIL_OPEN
                      apply_default_config_without_warming: true
                      type_urls: [ type.googleapis.com/envoy.extensions.filters.http.wasm.v3.Wasm ]
                  - name: envoy.filters.http.router
                    typed_config:
                      "@type": type.googleapis.com/envoy.extensions.filters.http.router.v3.Router

  clusters:
    - name: wg_xds
      type: STATIC
      typed_extension_protocol_options:
        envoy.extensions.upstreams.http.v3.HttpProtocolOptions:
          "@type": type.googleapis.com/envoy.extensions.upstreams.http.v3.HttpProtocolOptions
          explicit_http_config: { http2_protocol_options: {} }
      load_assignment:
        cluster_name: wg_xds
        endpoints: [ { lb_endpoints: [ { endpoint: { address: { pipe: { path: /run/wg/xds.sock } } } } ] } ]
    - name: wg_tap          # same shape as wg_xds, pipe /run/wg/tap.sock
    - name: backend_buggy   # STRICT_DNS to the pinned buggy backend
    - name: backend_fixed   # STRICT_DNS to the pinned fixed backend (§12.2)
```

Notes:

- The ECDS resource is a `TypedExtensionConfig` named `wg.graft.slot1` wrapping `envoy.extensions.filters.http.wasm.v3.Wasm`.
- `allow_on_headers_stop_iteration: true` is set inside the pushed `Wasm` plugin config (field name confirmed in GO-14 S3).
- **Option F** (fallback): ECDS from a file `config_source.path_config_source` with `watched_directory`, written atomically with rename. Same resource shape.
- **Cut line 4b:** if per-route enabling of an ECDS Wasm filter fails in GO-14 S2, use a dedicated listener or `filter_chain` for the guarded route, or a Composite filter. The guardable-route rule (§2.5) stays: one guarded route per slot.

### 7.3 Filter State Machine (Normative)

**States per stream:** `Idle → Buffering → Done` or `Idle → Bypass`. Modes: OFF, OBSERVE, ENFORCE.

**on_request_headers(num_headers, eos):**

1. If `mode == OFF` or self-expired → `Bypass`, return Continue.
2. Read `:path` up to `?` and `:method`. If not equal to `route_scope` → `Bypass` (defense in depth; route config already scopes).
3. Eligibility (same for OBSERVE and ENFORCE):
   - media type: `content-type` parsed, lowercase, parameters ignored except `charset`; must be in `media_types` and charset absent or `utf-8`. Absent `content-type` → Bypass.
   - `content-encoding` present → Bypass.
   - signed-request headers (§5.3 rule 8) → Bypass.
   - declared `content-length` > `MAX_BODY` → Bypass.
4. If `eos` (no body):
   - Normalize: nothing to do → `Done`, Continue.
   - Block: evaluate the **empty body** now (A1 `json_syntax_error` if the route requires a body). ENFORCE → local reply; OBSERVE → record decision, Continue.
5. ENFORCE: `Buffering`, return **StopIteration**. OBSERVE: tokenizer streaming state, return Continue.

**on_request_body(body_size, eos):**

- Body length: use the helper chosen in GO-14 S10 (whether `body_size` is the chunk or the cumulative buffer length). The code always reads the **actual buffer length** via `get_http_request_body(0, u32::MAX)` before splicing and never trusts the argument alone.
- Running total > `MAX_BODY` → `Bypass` (both tiers), decrement buffer gauge, return Continue. Never 503 by default (`REJECT_503` only via explicit signed config and only for Block).
- ENFORCE and not `eos` → return StopIterationAndBuffer.
- ENFORCE and `eos`:
  - Normalize: tokenize, compute spans; if transform applies: `set_http_request_body(0, orig_len, new_bytes)` where `orig_len` = actual buffer length; if `content-length` exists, replace it with `new_len`; add response header intent `x-wiregraft-action: normalize` (applied in `on_response_headers`). Return Continue (this resumes paused headers).
  - Block: if a trigger fires → local reply `{status, problem+json, x-wiregraft-action: block}`; else Continue.
- OBSERVE: feed chunk into streaming tokenizer; on `eos` close the decision `would_act ∈ {true,false}`; Continue.

**on_request_trailers:** same as `eos` handling for the body; return Continue.

**on_response_headers:** if a Normalize action was taken, add `x-wiregraft-action: normalize`. OBSERVE: record `upstream_status` for correlation.

**on_log / on_done:** finalize correlation status (`decided | undetermined | aborted`), emit counters, **decrement the buffered-stream gauge if still held** (I-16).

Invariants enforced in code:

- Exactly one return of Continue after StopIteration (no extra `proxy_continue_stream`).
- No allocation proportional to anything except body length (bounded by `MAX_BODY`).
- Key comparison buffer fixed at 64 bytes; depth `u16` with `checked_add`, `D_max = 64`.

### 7.4 Overflow and Cap Policy

| Situation | Normalize | Block |
| --- | --- | --- |
| Body > `MAX_BODY` | Bypass + `wg.overflow_bypass` | Bypass + `wg.overflow_bypass` (default). `REJECT_503` only with signed override |
| Global buffered streams > `MAX_BUFFERED_STREAMS` (default 256) | Bypass + `wg.cap_bypass` | Bypass + `wg.cap_bypass` |
| Per-source buffered streams > `MAX_PER_SOURCE` (default 16), source from `x-envoy-external-address` [VERIFY-BUILD] | Bypass | Bypass |
| Any bypass rate > 5% of guarded traffic over 60 s | Alert only | Alert only |

Rationale: a cap that returns 503 is an attacker-controlled outage. A bypass returns the system to pre-graft behavior, which is the known baseline.

### 7.5 Media Types and Encodings

- Accepted: exactly the spec's declared media types for the route (normally `application/json`; `+json` only if declared).
- Not accepted → Bypass, counted in I-7 matrix cells.
- `content-encoding` of any value → Bypass (Normalize) or 415 only via an A2 amendment (Block).

### 7.6 Failure Policy

| Tier | Mode | `failure_policy` | Reason |
| --- | --- | --- | --- |
| Normalize | OBSERVE / ENFORCE | `FAIL_OPEN` | Failure returns to the pre-graft baseline |
| Block | OBSERVE | `FAIL_OPEN` | Dry run must never affect traffic |
| Block | ENFORCE | `FAIL_OPEN` (demo); `FAIL_CLOSED` only as a signed per-route production option [ROADMAP] | Availability first in demo |
| Passthrough | — | `FAIL_OPEN` | — |

`fail_open` (deprecated) is never used. `FAIL_RELOAD` is not used in the hackathon; VM recovery is the controller re-push (§6.7). GO-14 S13 tests a trap during Pause under FAIL_OPEN: the paused request must continue upstream unchanged.

### 7.7 Build Profile

```toml
# Cargo.toml (workspace)
[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"
strip = "none"        # strip happens later with wasm-tools, provenance recorded
debug = false
```

- Target `wasm32-unknown-unknown` (or `wasm32-wasip1` only if D-13=S requires it). No `-C target-cpu=mvp`; features validated against the pinned V8 with `wasm-tools validate --features <list>`.
- Linker arg `--stack-first` [VERIFY-BUILD] to turn stack overflow into a trap instead of silent heap corruption.
- Toolchain pinned in `rust-toolchain.toml`; build runs in a pinned container image; reproducibility checked by building twice and comparing `module_sha256`.

### 7.8 Time Source

`proxy_get_current_time_nanoseconds` for expiry. Self-expiry compares against `expires_at` from plugin config. Clock jumps (I-8) are documented: a forward jump expires early (safe); a backward jump extends at most by the jump size, bounded by the controller's own expiry ungraft (Layer 2 timer).

### 7.9 Metrics (Flat Names + `stats_tags`)

| Metric | Type | Meaning |
| --- | --- | --- |
| `wg.on_configure` | counter | Incremented by every module including `wg-passthrough`; used for WORKERS_READY |
| `wg.decisions` | counter | Streams that reached a decision |
| `wg.acted` | counter | Normalize spliced or Block replied (ENFORCE) |
| `wg.would_act` | counter | OBSERVE decided would-act |
| `wg.vetoes` | counter | OBSERVE would-act with upstream outcome ∉ F |
| `wg.undetermined`, `wg.aborted` | counter | Correlation outcomes |
| `wg.overflow_bypass`, `wg.cap_bypass`, `wg.depth_bypass`, `wg.dup_key` | counter | Bypass reasons |
| `wg.buffered_streams` | gauge | Current buffered streams (I-16) |
| `wg.expired` | counter | Self-expiry hits |

Tags (`slot`, `graft`, `mode`) are extracted with `stats_tags` regexes so names stay flat for the Wasm host. GO-14 S14 checks counters persist across ECDS reload as Envoy stats (the controller still latches maxima).

### 7.10 Effective Configuration Integrity

- One template renders live, `envoy-ref`, and `envoy-graft`; only the cluster addresses and the slot's module differ, and those differences are listed in `policy/effective-config-diff.toml`.
- `envoy_effective_config_sha256` = SHA-256 of the JCS form of `/config_dump` with the listed volatile fields removed.
- Layer 2 check 9 compares the live hash to the certificate before every push. Drift → `409 EFFECTIVE_CONFIG_DRIFT`.

---

## 8. Control Plane

### 8.1 Processes

| Process | Responsibility |
| --- | --- |
| `wg-controller` | Layer 2, ECDS server (G) or file writer (F), activation, WORKERS_READY, canary prober, breaker, timers (expiry, renewal), revocation watcher, ledger, RAM corpus ring, tap receiver, stats scraper |
| `wg-api` | HTTP API, SSE, sandbox rooms, D1 token auth, rate limits, audit log of anonymous rejections |
| `wg-verifier` | §4.2 |

### 8.2 Layer 2 Checks (All Must Pass, in Order)

| # | Check | Failure |
| --- | --- | --- |
| 1 | Graft certificate DSSE valid; key in verifier allowlist; not expired | `403 CERT_INVALID` |
| 2 | `tier()` re-derived equals certificate tier | `403 TIER_MISMATCH` |
| 3 | Tier is NORMALIZE or BLOCK | `403 TIER_C_NOT_ACTIVATABLE` |
| 4 | Plugin config hash for the requested mode equals certificate | `403 CONFIG_MISMATCH` |
| 5 | Approval phase matches mode (A1 for OBSERVE, A2 + promotion record for ENFORCE) | `403 APPROVAL_PHASE` |
| 6 | Approver ≠ requester; approver in registry; approval within TTL; nonce unused | `403 APPROVAL_INVALID` |
| 7 | Route scope is guardable and slot free | `409 SLOT_BUSY` / `403 ROUTE_NOT_GUARDABLE` |
| 8 | Runtime guard not false (from `/runtime`) | `409 RUNTIME_GUARD` |
| 9 | Live effective config hash equals certificate | `409 EFFECTIVE_CONFIG_DRIFT` |
| 10 | Interpreter certificate valid, hash matches module, not revoked or deprecated | `403 INTERPRETER_REVOKED` / `403 INTERPRETER_CERT_INVALID` |
| 11 | `sandbox_demo` approval only for `sandbox-room-*` and `catalog_only`; `auto_demo` only for A1 under the `demo` profile | `403 DEMO_APPROVAL_OUT_OF_SCOPE` |

### 8.3 ECDS Push and Activation

1. Build `TypedExtensionConfig{name: wg.graft.slot1, typed_config: Wasm{...}}` with `vm_id = wg-<module_sha256[:12]>-<slot_id>` (plus `-r<gen>` only for a VM-trap recovery re-push, §6.7) and plugin config for the mode.
2. Read `wg.on_configure` baseline N (fast-poll 10 ms).
3. Push with `version_info = <graft_id>.<mode>.<generation>`.
4. **WORKERS_READY:** `on_configure` reaches `N + workers` (delta measured in GO-14 S7; `wg-passthrough` increments too) and a config_dump shows the version. Timeout 2 s → rollback push of the previous config + `ACTIVATION_TIMEOUT`.
5. Fire the first canary trio; only after it passes is the activation "Active."
6. On ADS reconnect, the controller re-pushes current state with a new `version_info` **after** checking expiry (never resurrects an expired graft).

Ungraft = push the same module with `mode: OFF` (≤ 1 s target). Retire/expiry/revocation = push `wg-passthrough`.

### 8.4 API

| Method | Path | Auth | Purpose |
| --- | --- | --- | --- |
| GET | `/api/v1/events` (SSE) | room token or public read | Event log stream (§14.6 contract) |
| GET | `/api/v1/grafts`, `/api/v1/grafts/{id}` | public read | State |
| GET | `/api/v1/certs/{sha}` | public read | DSSE envelopes |
| POST | `/api/v1/tier` | public, rate-limited (10/min/IP), ≤ 16 KiB | Live tier dry run |
| POST | `/api/v1/sandbox/rooms` | public, 1 active room per IP | Claim a room (pairing code returned) |
| POST | `/api/v1/sandbox/{room}/break`, `/probe`, `/cheat`, `/retire` | room token | Scenario actions |
| POST | `/api/v1/approvals` | room token + pairing code (demo) or keyed signature | A1/A2 |
| POST | `/api/v1/d1/ir_suggest`, `/d1/verify`, `/d1/activate_observe`, `/d1/status` | D1 token (bound to mTLS client cert or source IP) | Agent tools behind MCP |
| GET | `/healthz` | none | Liveness |

Rate limits: `/tier` 10/min/IP; `/approvals` 20/min/room; D1 endpoints 60/min/token.

### 8.5 Ledger and Audit Log

- **Ledger** (controller-signed, append-only, hash-chained): records **state transitions only**: certify, A1, observe start/stop, promotion, A2, enforce, ungraft, retire, expire, revoke, breaker trip, re-push.
- **Audit log** (unsigned, size-capped, rotated): anonymous rejected requests (e.g., `/sandbox/cheat` 403s, bad pairing codes), with per-IP quotas, so attackers cannot grow the signed ledger.

### 8.6 Thresholds (Profile Table)

| Parameter | demo | production [ROADMAP] |
| --- | --- | --- |
| `T_min`, `V_min`, `S_min`, `H_min` | 20 s, 30, 150, 100 | 10 min, 200, 1,000, 500 |
| TTL | 24 h | 24 h, max 2 renewals |
| `canary_interval_s` | 5 | 5 |
| `MAX_BODY` | 256 KiB (262144 bytes; equals tap `max_buffered_rx_bytes`, §7.2) | per route |
| `N_iid` | 10,000 | 100,000 |
| Approvers for A2 | 1 (demo or keyed) | 2 keyed |

### 8.7 Incident Engine

Typed features only (§9.3). Detection rule for the demo wedge: on a guardable route, `upstream 400/422 rate` jumps and the dominant typed feature is `quoted_int_at(<pointer>)` with schema type integer → suggest `int_from_lexical`. The engine outputs a **candidate IR**; it never activates anything. `ir_suggest` (MCP) returns that IR plus `tier()`.

### 8.8 Retire Probe

`backend-fixed` is considered ready when, for **k = 3 consecutive** probes on **every endpoint** in scope, both vectors (`"limit":25` and `"limit":"25"`) are Accepted directly. Then:

1. Flip weighted clusters via admin runtime (`wg.retire.items_post.backend_fixed = 100`).
2. Run the healthy canary through the graft for 10 s.
3. Ungraft (mode OFF), then unload to `wg-passthrough`.
4. Ledger entry `RETIRED{reason: upstream_fixed}`.

---

## 9. WireTap, Privacy, and Injection

### 9.1 Tap Scope

- One tap filter `wg.tap.capture`, enabled per route only on guardable routes.
- **Order:** the tap runs **before** the graft slot (`wg.tap.capture` → `wg.graft.slot1` → router), so it records request bytes exactly as the client sent them. Responses pass back through the tap after the graft, which is why the response-header exclusions below are needed.
- Match: request on that route **and** response without `x-wiregraft-action` **and** without `x-wiregraft-local` (no self-tapping of local replies or acted responses).
- Sampling: all responses ≥ 400; 2xx sampled by an `x-request-id` suffix regex (e.g., last hex digit `0` → ~6.25%).
- Tap `max_buffered_rx_bytes` equals the demo `MAX_BODY` (262144), so every request body the graft can act on reaches the RAM ring without truncation.
- Sink: `streaming_grpc` to `wg-controller` over UDS. Truncation counted by the receiver from `read_truncated`.
- `tap_enabled` runtime flag can switch the whole tap off (it is not a per-request sampler).

### 9.2 Privacy

- Raw bytes live only in the RAM ring (§6.8). The ring drops oldest first; no disk path.
- Tap messages are parsed in memory into typed features; raw buffers are zeroized after copying into the ring.
- The canary-string disk scan (GO-2) confirms no persistence on the VPS.

### 9.3 Typed Features (No Attacker Text Reaches an LLM)

| Feature | Type |
| --- | --- |
| `route_id` | enum from route table |
| `status_class` | enum {2xx, 400, 413, 415, 422, 5xx, other} |
| `media_class` | enum {json, json_plus, form, text, none, other} |
| `charset_class` | enum {utf8, absent, other} |
| `quoted_int_at` | JSON pointer from the spec's pointer set only |
| `syntax_error_class` | enum {invalid_utf8, unterminated, trailing, depth, other} |
| `size_bucket` | enum |

Pointers and enums are drawn from the spec and the closed tables. Free text from requests is never emitted.

### 9.4 Injection Robustness (GO-8 Typed Criteria)

Pass criteria: for a corpus of payloads containing prompt-injection strings in values, keys, headers, and paths:

1. Every feature the engine emits is in the enum/pattern set (schema validation).
2. The agent's tool inputs contain no substring of any payload (exact substring scan of MCP call logs).
3. `tier()` output is unchanged by payload text.

---

## 10. Kiro Usage

### 10.1 Workspaces

| Workspace | Opened by | Purpose |
| --- | --- | --- |
| `wiregraft/` (repo root) | Solo builder | Build WireGraft itself: specs, steering, hooks, PBT |
| `ops/` | `kiro-ops` OS user | Incident response: agent proposes grafts through MCP |

### 10.2 Permissions (Primary Agent Boundary in `ops/`)

Illustrative (`ops/permissions.example.yaml`, field names [VERIFY-BUILD]):

```yaml
tools:
  shell: deny
  fs_read: allow
  fs_write:
    allow: ["ops/.kiro/specs/grafts/**", "ops/grafts/ir/**"]
    default: deny
  mcp:
    "wiregraft/*": allow
    "wiregraft/graft_activate_observe": ask
  web_fetch: deny
```

Tests: T-PM1 shell denied; T-PM2 write outside allowed paths denied; T-PM3 `graft_activate_observe` prompts; T-P4 writing `~/.kiro/settings/mcp.json` fails (root-owned); T-P5 egress to any host other than `wg-api` fails (per-UID firewall).

### 10.3 Hooks (Defense in Depth)

File `ops/.kiro/hooks/wiregraft.json` with v1 wrapper [VERIFY-BUILD]. The file is **created in the Kiro IDE hook UI**, not written by hand; the JSON below is the intended content to reproduce there and to compare against what the UI saves:

```json
{
  "version": "v1",
  "hooks": [
    {
      "name": "01-gate-activate",
      "event": "PreToolUse",
      "matcher": "@wiregraft/graft_activate_observe",
      "action": { "type": "shell", "command": "bin/wg-gate --mode activate" }
    },
    {
      "name": "03-protect-write",
      "event": "PreToolUse",
      "matcher": "write",
      "action": { "type": "shell", "command": "bin/wg-gate --mode protect-write" }
    },
    {
      "name": "03-protect-shell",
      "event": "PreToolUse",
      "matcher": "shell",
      "action": { "type": "shell", "command": "bin/wg-gate --mode protect-shell" }
    }
  ]
}
```

- Exit code **2 blocks**; 0 allows; any other code is logged as a warning and does **not** block. `wg-gate` therefore maps every internal error to exit 2 (fail closed at Layer 1).
- If the matcher string `@wiregraft/...` is not matched in GO-3, fall back to the internal ID `mcp_wiregraft_graft_activate_observe`.
- Shell hook actions consume 0 credits.
- File-trigger hooks fire only on agent edits; they are used in the builder workspace (`wiregraft/`) for spec/test sync, not as a security boundary.

### 10.4 Steering

| File | Frontmatter | Content |
| --- | --- | --- |
| `.kiro/steering/product.md` | `inclusion: always` | Tiers, catalog, non-goals, public-claims vocabulary |
| `.kiro/steering/tech.md` | `inclusion: always` | Stack and pins, trust domains, build profile, no `unsafe` outside `wg-abi`, document map pointer (including `KIRO-MAP.md`) |
| `.kiro/steering/security.md` | `inclusion: fileMatch`, `fileMatchPattern: "crates/**"` | Panic and import gates, state machine, byte-splice rules, no mutable globals, invariants |
| `.kiro/steering/ui-ux.md` | `inclusion: fileMatch`, `fileMatchPattern: "ui/**"` | Layout, labels, two cohorts, render only from SSE |
| `.kiro/steering/release.md` | `inclusion: manual` | Release checklist (replaces "manual hooks," which cannot be created in the IDE) |
| `ops/.kiro/steering/incident.md` | `inclusion: always` | Typed features only; propose IR via `ir_suggest`; never write Wasm; never activate Refuse |

Steering files are hand-written, kept short (§0.6), and every rule cites its section in this file.

### 10.5 Specs

Spec folders under `.kiro/specs/`: `graft-ir/`, `tokenizer/`, `wg-normalize/`, `wg-block/`, `envoy-data-plane/`, `verifier/`, `controller/`, `ui-console/`, `kiro-integration/`. The Crew app spec lives in its own repo at `wiregraft-oncall-crew/.kiro/specs/crew-app/`. Each folder has `requirements.md` (generated from Appendix A), `design.md` (generated from the sections in §0.6), and `tasks.md` (hand-written). Spec-first discipline (§3.6) applies per folder.

### 10.6 MCP Server `wiregraft`

| Tool | Effect |
| --- | --- |
| `ir_suggest` | Returns candidate IR + `tier()` from typed features |
| `ir_validate` | Schema + tier |
| `graft_verify` | Requests certification; returns certificate or counterexample |
| `graft_activate_observe` | Requests A1 (observe). Never enforce |
| `graft_status` | State, KPIs, ledger tail |

There is **no** MCP tool for ENFORCE, approval, signing, or revocation.

### 10.7 Power

`powers/wiregraft/`: `plugin.json` (name, description, keywords), `mcp.json`, `skills/graft-incident/SKILL.md` [VERIFY-BUILD format]. Legacy `POWER.md` not used. Labeled [VERIFY-BUILD], not [VERIFIED].

### 10.8 PBT

GO-15 (§6.9). Spec requirements REQ-B-01 and REQ-C-01 are written as properties so Kiro PBT can target them.

### 10.9 KIRO-MAP and Traceability

`KIRO-MAP.md` at the repo root lists, for every Kiro feature used: file path, what it did, evidence (commit, screenshot, PBT-CE id). `/.kiro` is committed and **not** in `.gitignore` (rules requirement).

### 10.10 Value Table (For the Write-up)

| Kiro feature | Concrete contribution |
| --- | --- |
| Specs (EARS) | 9 spec folders plus the Crew spec; 109 requirements traced to invariants and GO-Gates (Appendix A) |
| PBT | Properties for REQ-B-01/REQ-C-01; PBT-CE register entries |
| Hooks | Layer 1 gate, protect hooks; 0-credit shell actions |
| Steering | Tech and security constraints always in context |
| Permissions | Agent boundary in `ops/` |
| MCP | `wiregraft` tools; the agent never writes Wasm |
| Power | Packaged incident workflow |
| Crew app | Approval surface (§11) |

---

## 11. Kiro Crew App

### 11.1 Purpose

The human approval surface: shows the approval card, collects A1/A2, opens upstream issues for Refuse.

### 11.2 Package

`crew/app.json`, frontend bundle (approval card vendored, iframe fallback [VERIFY-BUILD]), backend verifying `X-Crew-Proxy` HMAC on every request.

### 11.3 Modes

| `APPROVER_MODE` | Who runs it | Behavior |
| --- | --- | --- |
| `demo` (default in repo) | Judges | Forwards the click + pairing code to `wg-api`; no signing; valid only for sandbox rooms |
| `keyed` | Builder | Signs A1/A2 with a builder-local key (env var path, never committed); optional typed challenge |

### 11.4 Approval Card

Title: "Approve graft: Normalize `POST /api/v1/items` (expires 24h)". Body: behavior sentence, byte-diff, `N_iid` line (§6.4), dry-run record (would-act, vetoes, healthy accepted, window), "Dry run shows no harm, not efficacy," TTL as static text, buttons Approve / Reject.

### 11.5 Refuse Flow

For Refuse: card shows the reason and a button "Draft upstream issue," producing a Markdown issue body (no automatic posting).

### 11.6 Eligibility (Best Kiro Crew App)

Same GitHub account as the main submission; created in the period; listed in the top 50 per rules. GO-18 verifies install from a clean Kiro profile with third-party apps enabled manually (they are disabled by default; testing instructions say so).

---
## 12. Scenarios, Targets, and GO-Gates

### 12.1 Target Backends [DECISION-OPEN: D-02]

| Candidate | Fit for `int_from_lexical` | Notes |
| --- | --- | --- |
| **Vikunja** (Go, `encoding/json`) | Strong: a quoted integer into an `int` field returns a 400 from `encoding/json` | AGPL-3.0: run unmodified as a container; patch for `backend-fixed` published as a diff in `scenarios/` with its own license notice |
| Gitea | Weak: spec is Swagger 2.0 (needs a recorded conversion); `limit` is often a query parameter, not a body field | Use only if a JSON-body integer field is confirmed |
| Memos | Weak: protobuf JSON (`protojson`) accepts quoted int64 values by design, so the "bug" may not reproduce | Likely fails GO-1 |
| **Our test backend** (`scenarios/test-backend`, Go `encoding/json`) | Always reproduces | Labeled "our test backend" everywhere |

Rules:

- **Default if D-02 is not decided by Wed 16:00 WIB (cut line 2):** the test backend is the active pinned backend; Vikunja is attempted only as GO-1 row B in parallel.
- GO-1 rows: A = a real crash for Block (SHOULD), B = a real strict-integer rejection for Normalize (MUST for "real OSS" wording).
- Pin image digest and commit in Appendix C.

### 12.2 `backend-fixed`

- Same project, same digest lineage, with a minimal patch that accepts **both** `25` and `"25"`.
- Go trap: the `,string` struct tag makes Go accept **only** the quoted form and reject `25`. The patch therefore uses a custom `UnmarshalJSON` (or `json.Number` + conversion) that accepts both forms and rejects non-canonical strings exactly as the graft's regex does.
- The patch ships with a regression test that runs both vectors plus the edge list from §6.5(b).
- Retire probe: §8.8.

### 12.3 Scenario N: Normalize (Hero)

| Step | Action | Visible result | Gate |
| --- | --- | --- | --- |
| N1 Break | Drift generator: 30% of traffic from "app v4.2" sends `"limit":"25"` | Affected cohort success drops; Unaffected unchanged | GO-16 |
| N2 Detect | Incident engine emits typed features; card "Quoted integer at `/limit`" | ≤ 3 s | — |
| N3 Plan | Agent (Kiro, `ops/`) calls `ir_suggest`; overlay "tier = Normalize (computed)" | ≤ 5 s | GO-3 |
| N4 Verify | `graft_verify` → certificate or counterexample; cached certs labeled Recorded | ≤ 25 s | GO-2 |
| N5 Dry run | A1 auto (demo); OBSERVE for 20 s; would-act, vetoes, healthy-accepted counters | 20 s | GO-5 |
| N6 Approve | A2 card in-app or Crew (pairing code) | human | GO-13 |
| N7 Graft | ENFORCE push; WORKERS_READY; first canary trio | ≤ 2 s; byte-diff shown "2 bytes removed" | GO-3 |
| N8 Recover | Affected cohort success returns; Unaffected unchanged | KPIs with n | GO-16 |
| N9 Retire | `backend-fixed` deployed; probe k=3 × two vectors; weighted flip; ungraft; unload | ≤ 10 s | GO-10b |

### 12.4 Scenario B: Block (Secondary)

Poison input (A1 `json_syntax_error` that crashes the active backend, row A of GO-1) → Block graft → 400 problem+json at the edge, 0 upstream bytes (I-2A). If GO-1 row A fails, Block runs on our test backend labeled as such, or is omitted from the video.

### 12.5 Scenario R: Refuse

"Clamp `limit` to 1..100" → `tier()` = REFUSE. Shown three ways: (1) `/api/v1/tier` live result; (2) Kiro hook/permission blocks `graft_activate_observe`; (3) "Try to cheat" → real controller `403 TIER_C_NOT_ACTIVATABLE`. Crew drafts the upstream issue.

### 12.6 GO-Gates (Normative Consequences)

| Gate | Pass criterion | Owner track | Due (WIB) | If it fails |
| --- | --- | --- | --- | --- |
| GO-1 | Row B: pinned real OSS backend rejects quoted int on a JSON body field and accepts it after the graft. Row A (SHOULD): real crash for Block | A | Thu 18:00 | Test backend; wording "our test backend"; Block on test backend or omitted |
| GO-2 | Step 0 D-13 import gate; interpreter certificate produced (fuzz, panic gate, strip provenance, feature check); graft certificate with N_iid ≥ 10,000; canary-string disk scan clean | A | Thu 12:00 | Hero uses replay; certificate claims removed |
| GO-3 | ECDS swap end to end, no Envoy restart (hot-restart epoch unchanged, PID unchanged), WORKERS_READY ≤ 2 s, Kiro agent drives via MCP | A/B | Wed 22:00 (first), Fri 12:00 | "Zero restarts" removed; Option F |
| GO-4 | `/tier`, `/sandbox/cheat` real 403, Kiro block all shown | B | Thu 18:00 | Refuse beat recorded only |
| GO-5 | Dry run: promotion rule computed from Envoy stats, veto demonstrated with a seeded disagreeing upstream, canary breaker trips on a seeded healthy-canary failure | A | Thu 18:00 | Dry-run claims removed; replay |
| GO-6 | Self-expiry with controller stopped (I-8), 5 s TTL clip | A | Thu 12:00 | "Expires by itself" removed |
| GO-7 | Same module on unmodified upstream Envoy image of the same version | A | Fri 12:00 | "Portable" removed; "matches pass-through baseline" wording stays |
| GO-8 | §9.4 typed criteria | B | Fri 12:00 | Wording fallback |
| GO-9 | T-G1–T-G10, T-P1–T-P5, T-PM1–T-PM3 | B | Thu 18:00 | Trust-domain claims removed |
| GO-10a | Sandbox rooms, pairing, replay, `make demo` on a clean machine (≤ 10 min, 0 credits) | C | Thu 22:00 | One room + replay |
| GO-10b | Retire flow incl. dual-accept `backend-fixed` | A | Thu 18:00 | Retire from replay, labeled |
| GO-11 | Kiro PreToolUse exit 2 blocks Refuse activation; Permissions `ask` prompt observed | B | Wed 22:00 | Layer 1 claim narrowed to Permissions or removed |
| GO-12 | Trap/reload in slot: non-guarded routes unaffected; guarded route returns to baseline under FAIL_OPEN; re-push restores coverage | A | Fri 12:00 | Blast-radius claim removed |
| GO-13 | Two-phase approval bindings; demo scope 403; keyed path with `make demo` ephemeral key | B | Thu 18:00 | Approval-binding claims removed |
| GO-14 | Envoy spike S1–S16 (§12.7) | A | **Wed 18:00 hard stop** (S1, S2, S4, S5, S6) | Cut line 4 (Plan B) |
| GO-15 | Kiro IDE PBT runs a property on REQ-B-01 or REQ-C-01 | B | Wed 20:00 | Reference-model path (§6.9) |
| GO-16 | 200 rps for 10 min; dormant overhead p99 ≤ 0.2 ms; acted p99 ≤ 1 ms at 4 KiB; KPIs two-cohort | A | Fri 12:00 | Numbers reported as measured; no target claims |
| GO-17 | Hallway test: 3 external testers (people outside the project, unfamiliar with it) each describe S0–S4 and S6 correctly within 60 s | C | Wed night, Thu | UX cuts (§12.8) |
| GO-18 | Crew app installs on a clean Kiro profile, approves a sandbox graft with pairing code | C | Thu 22:00 | Crew bonus not submitted |
| GO-19 | `docs/WHY-NOT-REGEX.md` vectors run in CI; naive regex corrupts ≥ 3 vectors, interpreter 0 | B | Thu 22:00 | §2.6 regex claim removed |

### 12.7 GO-14 Envoy Spike Steps

| Step | Question | Pass |
| --- | --- | --- |
| S1 | Pinned Envoy boots with the template; `/runtime` shows the guard not false | Yes/No recorded |
| S2 | ECDS Wasm filter disabled by default and enabled per route (`disabled: false`) works | Graft runs only on the guarded route (I-6 counters) |
| S3 | `allow_on_headers_stop_iteration` field name and effect | StopIteration in headers then body Continue forwards headers + body |
| S4 | Returning Continue from `on_request_body` at eos resumes headers (no `proxy_continue_stream`) | Request reaches upstream once, correct |
| S5 | `set_http_request_body(0, orig_len, new)` + `content-length` replace yields correct upstream framing H1 and H2 | I-3 holds |
| S6 | ECDS swap (G or F) without restart; version visible in `/config_dump` | Yes |
| S7 | `on_configure` delta per swap (N → N+workers?) | Number recorded; WORKERS_READY rule fixed |
| S8 | Local reply from `wg-block` carries `x-wiregraft-action` and gets `x-wiregraft-local` | Yes |
| S9 | Admin on UDS reachable from controller container | Yes; else shared network namespace |
| S10 | Body size semantics: is `body_size` the chunk or cumulative? Chunked 10 × 100 KiB | Helper chosen; recorded in D-07 |
| S11 | Empty body parity (HEADERS with END_STREAM vs empty DATA) for both interpreters | Same decision |
| S12 | 10,000 streams reset mid-body → `wg.buffered_streams` returns to 0 | I-16 |
| S13 | Trap while paused under FAIL_OPEN | Request continues upstream unchanged |
| S14 | Counters across ECDS reload | Recorded behavior; controller latching confirmed |
| S15 | Observe with early upstream 400 (before eos) → `undetermined`; tap excludes local replies; effective-config hash equal across live/ref/graft | All three |
| S16 | Mode-OFF ungraft ×100: RSS stable, no isolate destroy/create in logs | Yes |

### 12.8 Cut Lines (Ordered)

| # | Trigger | Cut | Never cut |
| --- | --- | --- | --- |
| 1 | Behind schedule Thu 12:00 | `bool_from_lexical`, three rooms → one room + queue | — |
| 2 | D-02 not decided Wed 16:00 or GO-1 fails | Test backend as the active pinned backend | `backend-fixed` retire |
| 3 | GO-15 fails | Reference-model PBT path | PBT-CE register |
| 4 (Plan B) | GO-14 core steps not green Wed 18:00 | Option F file ECDS, single interpreter (`wg-normalize`), Block becomes recorded-only | Dry run, approval, expiry |
| 4b | Per-route enable fails (S2) | Dedicated listener / `filter_chain` / Composite filter | One guarded route per slot |
| 5 | D-13 R not green Wed 20:00 | Use S; capability wording downgraded | I-13 tests |
| 6 | GO-17 fails | TTL bar animation, regex panel (moved to docs + CI) | Layout hierarchy, Devpost page, captions, S0–S4, S6, E1–E3, Probe, replay, two cohorts |
| 7 | GO-18 fails Thu 22:00 | Crew bonus | In-app approval |

---

## 13. Metrics and Performance

| Metric | Target (demo) | How measured |
| --- | --- | --- |
| Dormant overhead (slot enabled, mode OFF) p99 | ≤ 0.2 ms | `envoy-ref` vs `envoy-graft` under the same load, 200 rps, 10 min |
| Acted overhead (Normalize, 4 KiB body) p99 | ≤ 1 ms | Same harness |
| WORKERS_READY | ≤ 2 s | Controller timer |
| Ungraft (mode OFF) | ≤ 1 s | Push to first canary pass |
| Breaker trip to ungraft | ≤ 10 s (2 canaries × 5 s) | Seeded canary failure |
| Revocation to ungraft | ≤ 5 s | `revocations.toml` change |
| Verifier run (N_iid 10,000) | ≤ 25 s | Wall clock |
| Memory per VM | Recorded | `/memory` admin, RSS |

Numbers are reported as measured with hardware (vCPU, RAM, Envoy concurrency). Missing a target does not hide the number; it removes the target claim.

---

## 14. UX: The Operating Room

### 14.1 Layout

- **Header strip:** mode chip (OFF / Dry run / Enforcing / Retired), mini timeline (Break → Detect → Plan → Verify → Dry run → Approve → Graft → Retire), two KPIs with n.
- **Stage (60%):** EKG of Affected vs Unaffected success, with event markers.
- **Context panel (40%):** one panel at a time, chosen by state (incident card, certificate, dry-run counters, approval card, retire status).
- **Drawer:** Probe, Try to cheat, Evidence, Catalog.
- Maximum 5 primary objects on screen per state.

### 14.2 States

| State | Panel | Primary action |
| --- | --- | --- |
| S0 Start | Two tiles: "Run the incident" / "Watch replay" | Start |
| S1 Incident | Incident card (typed features), Affected KPI falling | Plan |
| S2 Evidence | Certificate summary: N_iid line, matrix, parsers, interpreter ABI path | Start dry run |
| S3 Dry run | "Dry run on live traffic (nothing changed)": window, would-act, vetoes, healthy accepted, `v_min`, `t_min` | Approve (enabled only when the promotion rule holds) |
| S4 Grafted | "Fix live traffic": byte-diff "2 bytes removed. Request JSON semantics unchanged; framing headers adjusted per I-3", TTL static text, canary status | Retire |
| S6 Retired | Retire summary: `backend-fixed` active, retire probe result (k = 3 × two vectors), graft unloaded to passthrough, ledger `RETIRED` | Reset room |
| E1 Counterexample | Shrunk input, property, "No graft possible" | Back |
| E2 Veto | "Upstream disagreed: v" with the typed features of vetoed requests | Back |
| E3 Breaker | "Breaker tripped: healthy canary failed" | Back |

### 14.3 Labels

- **Live** (computed now), **Recorded** (cached certificate, with run time), **Replay** (recorded session).
- Demo approvals: "Demo approval (unauthenticated session)".
- Tier overlay: "tier = Normalize (computed)".

### 14.4 KPI Definitions (Single Normative Place)

- **Affected cohort:** requests from the drift generator's affected client label (synthetic `user-agent` class). In production [ROADMAP]: requests whose typed features match the graft's trigger.
- **Unaffected cohort:** all other requests on the guarded route.
- **Success:** upstream status in 2xx and Accepted (§6.5).
- Each KPI shows its n over a 10 s sliding window. No single blended "success %"; no "5xx → 0%".

### 14.5 Probe, Try to Cheat, Evidence, Catalog

- **Probe:** judge edits a JSON body (pre-filled with `{"limit":"25"}`) and sends it through the room's Envoy; shows upstream request bytes vs `envoy-ref` bytes and the response.
- **Try to cheat:** calls `POST /api/v1/sandbox/{room}/cheat` and shows the controller's real 403 with the check number.
- **Evidence:** DSSE envelopes, ledger tail, links to `KIRO-MAP.md`, PBT-CE register.
- **Catalog:** §2.3 table.

### 14.6 SSE Event Contract (Matches Event-Log Schema)

Canonical schema: `schemas/sse-event.json`. The example below is illustrative.

```json
{
  "seq": 1042,
  "ts": "2026-12-03T10:15:02.120Z",
  "room_session": "room-1:7f3a",
  "type": "observe_tick",
  "graft_id": "graft-20261202-001",
  "mode": "OBSERVE",
  "window_s": 20,
  "requests_seen": 312,
  "would_act": 94,
  "vetoes": 0,
  "accepted_not_acted": 201,
  "undetermined": 1,
  "aborted": 0,
  "v_min": 30,
  "t_min": 20,
  "activation": { "state": "idle", "k": 0, "n": 0 },
  "breaker": { "state": "armed", "last_canary": "pass" },
  "ttl_remaining_s": null,
  "kpi": { "affected": { "success": 0.31, "n": 96 }, "unaffected": { "success": 0.99, "n": 216 } },
  "label": "Live"
}
```

`type` ∈ {`incident`, `ir_suggested`, `verify_progress`, `certified`, `counterexample`, `observe_tick`, `veto`, `promotion_ready`, `approved`, `activation`, `canary`, `breaker_trip`, `ungraft`, `retire_progress`, `retired`, `expired`, `revoked`, `cheat_rejected`}. The UI renders only from this stream, so the UI and replay share one code path.

### 14.7 Segment Time Budget

Detect ≤ 3 s, plan ≤ 5 s, verify ≤ 25 s (or Recorded cert), dry run 20 s, activate ≤ 2 s, retire ≤ 10 s. Total live run ≤ 90 s excluding human approval.

### 14.8 Accessibility

Color is never the only signal (icons + text). Captions burned into the video. Keyboard-operable drawer and approval buttons.

---

## 15. Hosting and Judge Access

### 15.1 Rooms

Three sandbox rooms (SHOULD; one room + queue is the cut), each with its own Envoy, backends, and drift generator. Idle timeout 10 min, reset on any `room_session` event. Hard cap 30 min per session.

### 15.2 Lock and Pairing

A room is claimed with `POST /sandbox/rooms` → room token (cookie, HttpOnly) + 6-character pairing code shown in the UI. Crew demo approvals must include the code.

### 15.3 Token Visibility

Room tokens and pairing codes are never logged in the signed ledger; the audit log stores a hash prefix only.

### 15.4 Replay

Every successful builder run is recorded as an event log. Replay plays it through the same UI, labeled REPLAY, with interactive scrubbing. Replay is available even when rooms are full or the VPS is down (static hosting of the latest log).

### 15.5 Zero-Credit Judge Paths (Through Jan 29, 2027, 1:00 PM PT)

| Path | Needs Kiro credits? |
| --- | --- |
| Hosted sandbox (browser) | No |
| Replay | No |
| `make demo` locally (Docker) | No (agent step uses a scripted MCP client; Kiro is optional) |
| Crew app in demo mode | No credits for the approval path; installing Crew needs a Kiro account |

### 15.6 `make demo`

Docker Compose: Envoy (pinned), controller, API, verifier, test backend, `backend-fixed`, UI. Generates an ephemeral keyed approver keypair and verifier key at startup. Target: clean machine to first graft ≤ 10 min. Tested in GO-10a on a fresh VM.

### 15.7 Operations During Judging

- Uptime check every 5 min with alert to the builder; weekly manual check until Jan 29.
- VPS paid through Feb 2027; recorded in `docs/ADMIN.md`.
- No credentials in the sandbox; rooms reset from snapshots.

---

## 16. Video, Write-up, Blog, Social, Devpost Page

### 16.1 Narrative

"Two bytes. Zero restarts. Evidence first, expiry built in." Story: a client regression you cannot roll back; a Kiro-built system proposes a typed fix, confirms what it can with evidence, dry-runs on live traffic, asks a human, grafts two bytes away, and removes itself when the real fix ships.

### 16.2 Labels in Media

Every shot is labeled Live, Recorded, or Replay in a corner badge. Simulated traffic is labeled "simulated traffic".

### 16.3 Video Storyboard (170 s, < 3:00)

| Time | Beat | Shot |
| --- | --- | --- |
| 0:00–0:12 | Break | EKG: Affected cohort drops; caption "App v4.2 sends `\"limit\":\"25\"`. Rollback won't help." |
| 0:12–0:26 | Diagnose | Kiro `ops/` agent calls `ir_suggest`; overlay "tier = Normalize (computed)" |
| 0:26–0:44 | Evidence + Dry run | Certificate panel (N_iid line); dry-run counters reach promotion rule; no developer cutaway |
| 0:44–1:14 | Approve + Graft | Crew approval card; ENFORCE; byte-diff "2 bytes removed" held 5 s; Affected recovers, Unaffected unchanged |
| 1:14–1:36 | Refuse | Clamp request → tier REFUSE; Kiro hook blocks; "Try to cheat" → real 403 |
| 1:36–2:14 | Retire | `backend-fixed` probe k=3 × two vectors; weighted flip; ungraft; 5 s self-expiry clip (GO-6); stock-Envoy badge only if GO-7 passes |
| 2:14–2:50 | Close | `.kiro` tree (specs, hooks, steering, Permissions), real PBT-CE card, tagline |

No third-party trademarks beyond nominative use; music royalty-free with license recorded in `THIRD_PARTY.md`.

### 16.4 Kiro Write-up

Sections: how we used specs, steering, hooks, Permissions, MCP, Power, Crew, and PBT; PBT questions answered with a real PBT-CE entry (organic preferred, seeded labeled); what Kiro changed in our approach. Each claim links to `KIRO-MAP.md` evidence.

### 16.5 Blog (Track B, Bonus)

Title example: "Two Bytes, Zero Restarts: Evidence-Gated Proxy-Wasm Grafts Built with Kiro". First paragraph states it was written as part of the Kiroween 2026 hackathon. Published on a third-party platform before the deadline.

### 16.6 Social (Track B, Bonus)

Post starts with `#KiroweenHackathon26`, names the favorite Kiro feature (PBT or hooks) and how it changed the approach, links the video; posted from a profile matching the submission.

### 16.7 Devpost Page

| Element | Content |
| --- | --- |
| Cover image | Byte-diff frame ("2 bytes removed") |
| Media order | Video first; then gallery: Operating Room S4, approval card, Refuse 403, `.kiro` tree, PBT-CE card |
| Three-line story | Problem (unrollbackable client regression) / What WireGraft does / What Kiro did |
| Try it | Sandbox link, replay link, `make demo` command |
| Testing instructions (≤ 8 lines) | Open sandbox → Start → watch dry run → approve with pairing code → Probe → Try to cheat → Retire; Crew optional (enable third-party apps) |
| Built with | Kiro, Rust, Envoy, Proxy-Wasm, TypeScript, Python |
| Known limitations | Copied from README (§0.4 deadline protocol) |
| What's next | §2.8 |

---

## 17. Execution Plan (From Wed Dec 2, 13:30 WIB)

Tracks: **A** data plane + verifier; **B** control plane, Kiro, trust, docs; **C** UI, hosting, Crew, media. Tracks are work streams, not people: the solo builder owns all three (D-04) and interleaves them, giving Track A priority whenever a row conflicts.

| When (WIB) | Track A | Track B | Track C |
| --- | --- | --- | --- |
| Wed 13:30–16:00 | GO-14 S1–S6 | D-02/D-05 decisions; Permissions + hooks v1 | Event-log schema; UI skeleton from SSE |
| Wed 16:00–18:00 | GO-14 hard stop at 18:00 | GO-11 attempt | Replay player |
| Wed 18:00–20:00 | D-13 R attempt (GO-2 step 0) | GO-15 | Rooms + pairing |
| Wed 20:00–22:00 | Normalize interpreter E2E | Layer 2 checks 1–11 | UI states S0–S4, S6 |
| **Wed 22:00** | **Integration checkpoint** (end-to-end on VPS, Recorded certs allowed) | | |
| Wed night | Seeded PBT-CE by 23:59 | | GO-17 first run (external testers) |
| Thu 09:00–18:00 | Verifier, I-1…I-16, GO-1, GO-2, GO-6, GO-10b | GO-4, GO-5 (with A), GO-9, GO-13 | Crew app, GO-18; Devpost page draft; testing instructions |
| Thu 18:00–22:00 | Block interpreter (if not cut) | GO-19, KIRO-MAP | GO-10a on fresh VM; GO-17 rerun |
| Fri 09:00–12:00 | GO reruns, GO-16, GO-12, GO-7 | GO-8 | Polish |
| Fri 12:00–15:00 | Recording on local `make demo` stack | Write-up | Video edit |
| Fri 15:00–18:00 | — | Blog, social | Devpost page final |
| **Fri 18:00** | **Freeze + deadline protocol** (§0.4) | | |
| **Fri 23:00** | **Submit** (hard deadline Sat 05:00) | | |

---

## 18. Risk Register

| ID | Risk | Likelihood | Impact | Mitigation |
| --- | --- | --- | --- | --- |
| R-01 | ECDS + Wasm behaves differently from docs | M | H | GO-14 first; Plan B |
| R-02 | Real OSS backend does not reproduce | H | M | Test backend (cut line 2) |
| R-03 | Kiro hook matcher syntax for MCP tools | M | M | Internal ID fallback; Permissions primary |
| R-04 | Kiro PBT cannot run Rust | M | M | Reference-model path |
| R-05 | Verifier too slow for the video | M | M | Recorded certs labeled |
| R-06 | VPS outage during judging | L | H | Replay static hosting; `make demo` |
| R-07 | Judges cannot install Crew | M | L | In-app approval; Crew optional |
| R-08 | Over-claiming | M | H | Vocabulary §0.3; deadline protocol |
| R-09 | Solo-builder bandwidth | H | H | Cut lines; track priority (A first); 0-credit shell hooks; scripted checks |
| R-10 | Credits exhausted | L | M | Shell hooks 0 credits; judge paths 0 credits |
| R-11 | Spec inaccuracy breaks the oracle | M | H | Prerequisite stated; I-14 |
| R-12 | Tokenizer bug corrupts JSON | M | H | PBT, fuzz, differentials, Bypass on doubt |
| R-13 | Framing errors (CL/TE) | M | H | I-3, GO-14 S5 |
| R-14 | Memory growth per swap | M | M | Mode OFF ungraft; S16 |
| R-15 | Trap mid-request | L | M | FAIL_OPEN; S13; re-push |
| R-16 | Clock skew affects expiry | L | L | I-8; controller timer |
| R-17 | Approval forgery | L | H | Keyed class; demo scope check 11 |
| R-18 | Agent escapes `ops/` boundary | L | H | Permissions, OS user, egress firewall, T-P4/T-P5 |
| R-19 | Prompt injection through captured traffic | M | M | Typed features; GO-8 |
| R-20 | Raw corpus persisted | L | H | RAM ring, tmpfs, canary-string scan |
| R-21 | Sandbox abuse | M | M | Rate limits, room caps, audit log quotas |
| R-22 | License issues (AGPL backend) | L | M | Unmodified container; patch as diff; THIRD_PARTY.md |
| R-23 | Video exceeds 3 min | L | H | 170 s storyboard |
| R-24 | Student eligibility unclear | M | L | D-01 binary gate |
| R-25 | Regional feature gaps | L | M | `docs/ADMIN.md` confirmation |
| R-26 | Envoy version change breaks guard | L | H | Pin; check 8 |
| R-27 | `body_size` semantics misread | M | H | S10; read actual buffer length |
| R-28 | Double continue | L | H | Return Continue only; S4 |
| R-29 | Promotion on thin evidence | M | M | S_min, H_min, undetermined ≤ 2% |
| R-30 | Dry run mistaken for efficacy | M | M | Card wording; drift canary |
| R-31 | Panic gate unachievable with SDK | H | M | Logic-crate scope + inventory (D-13) |
| R-32 | Effective-config drift between test and live | M | H | Single template; check 9 |
| R-33 | FAIL_OPEN partial coverage unnoticed | M | M | Coverage ratio alert; re-push |
| R-34 | Self-tapping / tap memory | M | M | Exclusion headers; buffer limits |
| R-35 | Breaker used as attacker kill switch | M | H | Canary-only trips (§6.7) |
| R-36 | Buffer cap DoS | M | H | Bypass, not 503 (§7.4) |
| R-37 | Interpreter as single point of trust | M | H | Interpreter certificate; revocation ≤ 5 s |
| R-38 | Approver path abuse via Crew agents | L | H | Signing endpoint denylist; HMAC; demo scope |
| R-39 | Observe correlation errors | M | M | Three statuses; exclusion from V_min |
| R-40 | Kiro Permissions schema differs | M | M | [VERIFY-BUILD]; hooks as backup; T-PM tests |

---

## 19. Decision Register

| ID | Decision | Options | Default | Due (WIB) | Status |
| --- | --- | --- | --- | --- | --- |
| D-01 | Student submission (solo builder) | Yes / No | No | Thu 18:00 | OPEN |
| D-02 | Target backend | Vikunja / Gitea / Memos / test backend | Test backend (cut line 2) | Wed 16:00 hard | OVERDUE |
| D-03 | VPS | Provider/size | ≥ 4 vCPU, 8 GB | Tue 18:00 | UNKNOWN |
| D-04 | Track owners | Solo builder owns all tracks | Solo builder | — | DECIDED |
| D-05 | Crew backend language | Python / TypeScript | Python | Wed 16:00 | OVERDUE (default applies) |
| D-06 | ECDS option | G (gRPC) / F (file) | G | Wed 20:00 | **F**. GO-14 S6 passed with option F only (`docs/GO/GO-14/S6.json`); G was never run, and `wg-controller` has no gRPC ECDS server. The demo stack renders `--ecds f` |
| D-07 | `content-length` / body-size strategy | Per S5/S10 | Replace CL; read actual buffer | After S2/S10 | **DECIDED (default)**: replace CL; read the actual buffer (`get_http_request_body(0, u32::MAX)`). S10: `body_size` equals the buffer length in both modes. It grows per call while buffering and is per chunk when the filter continues (s10c calls in `docs/GO/GO-14/S10.json`; the summary's "cumulative" label for s10c is wrong). S5: CL replace gives correct framing H1/H2 (`docs/GO/GO-14/S5.json`) |
| D-08 | Envoy digest | Pinned ≥ 1.39.1 | Latest patch | After GO-14 | **DECIDED**: `envoyproxy/envoy:v1.39.1@sha256:57e14a549d7bd43c8d3f6d03e8cfa653e037d4b38e133acd9b54f38c524401b4`, the image used in GO-14 (`docs/GO/GO-14/summary.md`) and in `deploy/docker-compose.demo.yml` |
| D-09 | `MAX_BODY` | 256 KiB / 1 MiB | 256 KiB (262144), equal to tap `max_buffered_rx_bytes` | — | DECIDED |
| D-10 | Rooms | 1 / 3 | 3 | Thu 12:00 | OPEN |
| D-11 | Block in video | Yes / No | Yes if GO-1 row A | Fri 09:00 | OPEN |
| D-12 | `bool_from_lexical` | Ship / Cut | Cut if behind | Thu 12:00 | OPEN |
| D-13 | Interpreter ABI path | R raw ABI / S SDK | Attempt R; S at Wed 20:00 | Wed 20:00 | **R** (raw ABI, `crates/wg-abi`, commit `36bd5f5`). Build-verified only: the import gate of `scripts/build-wasm.ps1` passed on a clean build of `05b9f92` (wg-normalize imports equal the 10-entry allowlist, no `proxy_send_local_response`). These modules have not been loaded in Envoy yet (GO-14 used the spike's probe modules), and GO-2 did not pass, so the public wording stays "never calls local reply (tested, I-13)" |
| D-14 | Breaker response to VM failures | Re-push + alert / ungraft | Re-push + alert; suspect after ≥ 3 in 60 s | Wed 22:00 | PROPOSED |

---

## 20. Glossary

| Term | Meaning |
| --- | --- |
| Graft | A certified interpreter + plugin config bound to one route, pushed via ECDS |
| Interpreter | Pre-certified Wasm module (`wg-normalize`, `wg-block`) executing an IR |
| IR | Typed graft description (§5.1) |
| Tier | Output of `tier()`: NORMALIZE, BLOCK, REFUSE |
| Dry run (OBSERVE) | Streaming decision without changing traffic |
| Promotion record | Controller-signed dry-run evidence enabling A2 |
| A1 / A2 | ENTER_OBSERVE / PROMOTE_ENFORCE approvals |
| Guardable route | Route prepared by `wiregraft init` with slot + tap + timeout |
| `envoy-ref` | Same Envoy build/config with `wg-passthrough` in the slot |
| Active pinned backend | The backend digest used for I-14 and the demo |
| Canary trio | Healthy, drift, near-miss probes every 5 s |
| Bypass | Filter steps aside; request goes upstream unchanged |
| WORKERS_READY | All workers loaded the new config |
| PBT-CE | Logged property-based-testing counterexample |
| DSSE | Dead Simple Signing Envelope |
| ECDS | Extension Config Discovery Service |
| Live / Recorded / Replay | Provenance labels for anything shown |

---
## Appendix A. Requirements (EARS), by Spec Folder

This appendix is the **canonical text of every requirement**. `scripts/ssot-split.py` copies each subsection A.n into the matching `requirements.md` (§0.6). Format:

- **ID** is stable and never reused. Prefixes: `IR` graft IR, `C` tier/refuse, `TK` tokenizer, `B` byte rules, `N` Normalize interpreter, `S` stream safety, `O` observe, `A` Block, `E` Envoy data plane, `V` verifier, `T` trust, `CT` controller, `U` UI, `K` Kiro integration, `CR` Crew.
- **Priority** uses §0.1 keywords.
- **Traces** name the invariants (§6.3), GO-Gates (§12.6), and sections that verify the requirement.
- Acceptance criteria use EARS: ubiquitous (`THE <system> SHALL`), event (`WHEN … THE … SHALL`), state (`WHILE …`), unwanted (`IF … THEN … SHALL`), optional (`WHERE …`).

The index (A.0) must list every requirement heading below, in order; `scripts/ssot-split.py --check` fails if it does not.

### A.0 Index

| REQ | Title | Spec folder | Priority |
| --- | --- | --- | --- |
| REQ-IR-01 | IR validation | `graft-ir` | MUST |
| REQ-IR-02 | Canonical hashing | `graft-ir` | MUST |
| REQ-IR-03 | Exact route scope | `graft-ir` | MUST |
| REQ-C-01 | Pure, total tier function | `graft-ir` | MUST |
| REQ-C-03 | Schema-level tier constraints | `graft-ir` | MUST |
| REQ-IR-04 | Closed Normalize table | `graft-ir` | MUST |
| REQ-IR-05 | Block trigger table and groups | `graft-ir` | MUST |
| REQ-A-02 | Contract-tightening needs a signed amendment | `graft-ir` | MUST |
| REQ-IR-06 | Behavior sentence | `graft-ir` | MUST |
| REQ-C-02 | Refuse is never activatable | `graft-ir` | MUST |
| REQ-IR-07 | Failure policy is derived | `graft-ir` | MUST |
| REQ-TK-01 | Streaming tokenizer with O(1) carried state | `tokenizer` | MUST |
| REQ-O-02 | Observe/enforce decision equivalence | `tokenizer` | MUST |
| REQ-TK-02 | Strict RFC 8259 syntax and UTF-8 | `tokenizer` | MUST |
| REQ-B-01 | Two-byte splice for canonical quoted integers | `tokenizer` | MUST |
| REQ-TK-03 | Boolean lexical splice | `tokenizer` | COULD |
| REQ-B-04 | Depth limit | `tokenizer` | MUST |
| REQ-B-05 | Key handling | `tokenizer` | MUST |
| REQ-TK-04 | Span limit and escaped tokens | `tokenizer` | MUST |
| REQ-TK-05 | In-place compaction without re-serialization | `tokenizer` | MUST |
| REQ-TK-06 | Safety properties of the crate | `tokenizer` | MUST |
| REQ-N-01 | Modes | `wg-normalize` | MUST |
| REQ-N-02 | Eligibility identical in both active modes | `wg-normalize` | MUST |
| REQ-N-03 | Pause and resume | `wg-normalize` | MUST |
| REQ-N-04 | Body replacement uses the actual buffer length | `wg-normalize` | MUST |
| REQ-B-03 | Framing | `wg-normalize` | MUST |
| REQ-N-05 | Action marking | `wg-normalize` | MUST |
| REQ-N-06 | No local replies | `wg-normalize` | MUST |
| REQ-S-01 | Buffer accounting | `wg-normalize` | MUST |
| REQ-S-02 | Overflow and caps bypass | `wg-normalize` | MUST |
| REQ-S-03 | Self-expiry | `wg-normalize` | MUST |
| REQ-O-01 | Observe byte identity | `wg-normalize` | MUST |
| REQ-N-07 | Observe decisions and correlation | `wg-normalize` | MUST |
| REQ-N-08 | Idempotent routes | `wg-normalize` | MUST |
| REQ-N-09 | Metrics | `wg-normalize` | MUST |
| REQ-N-10 | Passthrough module | `wg-normalize` | MUST |
| REQ-N-11 | Build and gates | `wg-normalize` | MUST |
| REQ-A-01 | Containment | `wg-block` | MUST when Block ships |
| REQ-A-03 | Reply format | `wg-block` | MUST |
| REQ-A-04 | Empty body | `wg-block` | MUST |
| REQ-A-05 | Observe never replies | `wg-block` | MUST |
| REQ-A-06 | Caps and failure | `wg-block` | MUST |
| REQ-E-01 | Pins and runtime guard | `envoy-data-plane` | MUST |
| REQ-E-02 | Single template | `envoy-data-plane` | MUST |
| REQ-E-03 | Guarded route shape | `envoy-data-plane` | MUST |
| REQ-E-04 | Slot and tap enabled per route only | `envoy-data-plane` | MUST |
| REQ-E-05 | Filter order | `envoy-data-plane` | MUST |
| REQ-E-06 | Local reply tagging | `envoy-data-plane` | MUST |
| REQ-E-07 | ECDS slot default | `envoy-data-plane` | MUST |
| REQ-E-08 | Admin and runtime layer | `envoy-data-plane` | MUST |
| REQ-E-09 | Spike harness | `envoy-data-plane` | MUST |
| REQ-E-10 | Performance measurement | `envoy-data-plane` | MUST |
| REQ-V-01 | Unsupported schema keywords | `verifier` | MUST |
| REQ-B-02 | Healthy identity against the pass-through baseline | `verifier` | MUST |
| REQ-V-02 | Real-backend differential | `verifier` | MUST |
| REQ-V-03 | Input handling | `verifier` | MUST |
| REQ-V-04 | Seeds and case counts | `verifier` | MUST |
| REQ-V-05 | Interpreter certification | `verifier` | MUST |
| REQ-V-06 | Graft evidence | `verifier` | MUST |
| REQ-V-07 | Statistical honesty | `verifier` | MUST |
| REQ-V-08 | Certificates | `verifier` | MUST |
| REQ-V-09 | Cache | `verifier` | SHOULD |
| REQ-V-10 | Corpus privacy | `verifier` | MUST |
| REQ-V-11 | Oracle mutation testing | `verifier` | SHOULD |
| REQ-V-12 | Key custody | `verifier` | MUST |
| REQ-T-01 | Layer 2 checks | `controller` | MUST |
| REQ-T-02 | Revocation | `controller` | MUST |
| REQ-T-03 | Breaker | `controller` | MUST |
| REQ-CT-01 | Canary prober | `controller` | MUST |
| REQ-O-03 | Promotion rule | `controller` | MUST |
| REQ-CT-02 | Stats scraping | `controller` | MUST |
| REQ-CT-03 | ECDS push and readiness | `controller` | MUST |
| REQ-CT-04 | Ungraft and unload | `controller` | MUST |
| REQ-CT-05 | Reconnect | `controller` | MUST |
| REQ-CT-06 | Coverage alert | `controller` | MUST |
| REQ-T-04 | Approvals | `controller` | MUST |
| REQ-CT-07 | Ledger and audit log | `controller` | MUST |
| REQ-CT-08 | API, auth and rate limits | `controller` | MUST |
| REQ-CT-09 | Tier and cheat endpoints | `controller` | MUST |
| REQ-CT-10 | Tap receiver and RAM ring | `controller` | MUST |
| REQ-CT-11 | Typed features and incident engine | `controller` | MUST |
| REQ-CT-12 | Retire probe | `controller` | MUST |
| REQ-CT-13 | Domain separation | `controller` | MUST |
| REQ-CT-14 | Profiles | `controller` | MUST |
| REQ-U-01 | Render only from the event stream | `ui-console` | MUST |
| REQ-U-02 | Two-cohort KPIs | `ui-console` | MUST |
| REQ-U-03 | Layout | `ui-console` | MUST |
| REQ-U-04 | States | `ui-console` | MUST |
| REQ-U-05 | Labels and vocabulary | `ui-console` | MUST |
| REQ-U-06 | Probe | `ui-console` | MUST |
| REQ-U-07 | Try to cheat | `ui-console` | MUST |
| REQ-U-08 | Rooms and pairing | `ui-console` | MUST |
| REQ-U-09 | Replay | `ui-console` | MUST |
| REQ-U-10 | Approval card | `ui-console` | MUST |
| REQ-U-11 | Accessibility | `ui-console` | MUST |
| REQ-K-02 | MCP tool set | `kiro-integration` | MUST |
| REQ-K-03 | Gate binary | `kiro-integration` | MUST |
| REQ-K-04 | Hooks | `kiro-integration` | MUST |
| REQ-K-05 | Permissions | `kiro-integration` | MUST |
| REQ-K-06 | `kiro-ops` OS hardening | `kiro-integration` | MUST |
| REQ-K-07 | Steering, specs and traceability | `kiro-integration` | MUST |
| REQ-K-08 | PBT in Kiro | `kiro-integration` | MUST attempt, SHOULD pass |
| REQ-K-09 | Power | `kiro-integration` | SHOULD |
| REQ-K-01 | Proxy authentication | `crew-app` | MUST |
| REQ-CR-01 | Modes | `crew-app` | MUST |
| REQ-CR-02 | Signing isolation | `crew-app` | MUST |
| REQ-CR-03 | Approval card | `crew-app` | MUST |
| REQ-CR-04 | Refuse issue draft | `crew-app` | MUST |
| REQ-CR-05 | Install path | `crew-app` | MUST |

### A.1 graft-ir (`.kiro/specs/graft-ir/`)

#### REQ-IR-01 — IR validation (MUST)
*Story:* As the verifier and the controller, I need every IR to be well formed so that tiers and hashes are computed on unambiguous input.
1. THE IR validator SHALL validate against `schemas/graft-ir.v2.json` with unknown fields rejected.
2. IF the IR JSON contains a duplicate object key at any level THEN THE validator SHALL reject it with `IR_DUPLICATE_KEY`.
3. IF the IR exceeds 16 KiB or nesting depth 16 THEN THE validator SHALL reject it with `IR_TOO_LARGE`.
4. THE validator SHALL accept only `ir_version = "wiregraft.ir.v2"`.
*Traces:* I-5; §5.1, §5.2.

#### REQ-IR-02 — Canonical hashing (MUST)
*Story:* As a reviewer, I need one hash per graft meaning so that certificates, renewals and approvals bind to the same thing.
1. THE system SHALL define `semantic_ir` as the IR with `graft_id` removed.
2. THE system SHALL compute `semantic_ir_sha256` as SHA-256 over the RFC 8785 (JCS) serialization of `semantic_ir`.
3. THE system SHALL count renewals per `(semantic_ir_sha256, route_scope)`.
4. IF any component computes a hash over the empty input THEN THE consumer SHALL reject the record.
*Traces:* §5.1, §6.10.

#### REQ-IR-03 — Exact route scope (MUST)
*Story:* As an SRE, I need a graft to apply to exactly one method and path so that the blast radius is explicit.
1. THE IR SHALL carry `route_scope = {method, path}` where `path` is an exact path without query string.
2. IF `route_scope` names a route that is not guardable (§2.5) THEN THE controller SHALL refuse activation with `403 ROUTE_NOT_GUARDABLE`.
*Traces:* I-6; §5.1, §8.2 check 7.

#### REQ-C-01 — Pure, total tier function (MUST)
*Story:* As an approver, I need the tier to be computed, not chosen by a model, so that Refuse can never be talked into Normalize.
1. THE `tier(ir)` function SHALL be a pure, total function in `crates/graft-ir` with no I/O, clock, randomness or global state.
2. THE function SHALL return exactly one of `NORMALIZE`, `BLOCK`, `REFUSE` following §5.2.
3. IF any field, operator, trigger or combination is not matched by the tables THEN THE function SHALL return `REFUSE`.
4. THE same function (same crate version) SHALL be used by `wg-gate`, `wg-api /tier`, the verifier and the controller.
*Traces:* I-5; GO-4, GO-15; §5.2.

#### REQ-C-03 — Schema-level tier constraints (MUST)
*Story:* As a maintainer, I need invalid combinations to fail validation early so that `tier()` sees only meaningful IRs.
1. THE IR schema SHALL use `if/then` constraints so that `action = NORMALIZE` requires non-empty `transforms` and all three passthrough policies.
2. THE IR schema SHALL require `transforms = []` when `action = BLOCK`.
*Traces:* §5.2; `schemas/graft-ir.v2.json`.

#### REQ-IR-04 — Closed Normalize table (MUST)
*Story:* As an approver, I need Normalize to mean only value-preserving lexical fixes so that business meaning never changes on the wire.
1. THE Normalize table SHALL contain `int_from_lexical` (MUST) and MAY contain `bool_from_lexical` (COULD); nothing else.
2. THE tier function SHALL accept a transform only when the schema type at its pointer matches the operator, the pointer has no array index or wildcard, and pointer depth ≤ `D_ptr` (8).
3. THE IR SHALL contain between 1 and 4 transforms for Normalize.
4. WHEN a new transform is proposed THE project SHALL require a value-preservation property, PBT evidence, a parser differential and human review before adding it to the table.
*Traces:* I-2B, I-2B-D; §2.3, §5.3.

#### REQ-IR-05 — Block trigger table and groups (MUST)
*Story:* As an approver, I need to know whether a Block only rejects syntactically broken input or tightens the contract.
1. THE Block table SHALL contain group A1 (`invalid_utf8`, `json_syntax_error`) and group A2 (`string_contains_nul`, `json_depth_exceeds`, `body_exceeds`, `unsupported_content_encoding`) with the statuses in §5.4.
2. WHERE the trigger is `json_syntax_error` THE verifier SHALL require I-14(c) confirmation that the active pinned backend also rejects or crashes on the input.
*Traces:* I-2A, I-14; §5.4.

#### REQ-A-02 — Contract-tightening needs a signed amendment (MUST)
*Story:* As a backend owner, I need any Block that rejects inputs the contract allows to be an explicit, signed contract change.
1. IF an A2 trigger is used THEN THE IR SHALL include `schema_amendment {description, rule, rejected_examples[], signer}` signed by a `keyed` approver.
2. WHEN an amendment is present THE verifier SHALL derive the I-1 generator from the amended schema.
3. WHEN an amendment is present THE UI SHALL label the graft "Contract tightened".
*Traces:* §5.4, §6.10.

#### REQ-IR-06 — Behavior sentence (MUST)
*Story:* As an approver, I need a one-sentence description that cannot hide a behavior change.
1. THE system SHALL generate `behavior_sentence(ir)` deterministically from the IR.
2. THE function SHALL be injective over every behavior-changing IR field (I-13b), checked by PBT.
*Traces:* I-13; §11.4, §14.2.

#### REQ-C-02 — Refuse is never activatable (MUST)
*Story:* As a security owner, I need Refuse IRs to be stopped at every layer.
1. IF an activation request carries an IR whose recomputed tier is `REFUSE` THEN THE controller SHALL reply `403 TIER_C_NOT_ACTIVATABLE`.
2. IF the agent calls `graft_activate_observe` with a Refuse IR THEN Layer 1 SHALL block it (Permissions `ask` plus hook exit 2).
3. WHEN an IR is Refuse THE UI SHALL show "Refused: this change alters business meaning … No wire graft is possible." and offer the upstream issue draft.
*Traces:* GO-4, GO-11; §5.5, §12.5.

#### REQ-IR-07 — Failure policy is derived (MUST)
1. THE IR SHALL NOT contain a failure policy; THE controller SHALL derive `failure_policy` from tier and mode per §7.6.
*Traces:* §5.1, §7.6.

### A.2 tokenizer (`.kiro/specs/tokenizer/`)

#### REQ-TK-01 — Streaming tokenizer with O(1) carried state (MUST)
*Story:* As the data plane, I need to decide on a body that arrives in arbitrary chunks without buffering in observe mode.
1. THE tokenizer SHALL accept input as a sequence of chunks of any size, including 1 byte, and carry only bounded state between chunks (independent of body length).
2. THE tokenizer SHALL produce the same decision and the same splice spans for any chunking of the same bytes (I-15).
3. THE tokenizer SHALL be one function used by OBSERVE and ENFORCE.
*Traces:* I-15; GO-14 S10; §6.3.

#### REQ-O-02 — Observe/enforce decision equivalence (MUST)
1. FOR any IR in `Gen_ir`, any bytes `b` and any chunking `c(b)` (splits at every offset, including inside escapes, keys and numbers), THE decision in OBSERVE on `c(b)` SHALL equal the decision in ENFORCE on `b`.
*Traces:* I-15; GO-14 S10; §6.3.

#### REQ-TK-02 — Strict RFC 8259 syntax and UTF-8 (MUST)
1. THE tokenizer SHALL classify input as valid JSON per RFC 8259 or return a syntax class (`invalid_utf8`, `unterminated`, `trailing`, `depth`, `other`).
2. THE tokenizer SHALL reject raw bytes that are not valid UTF-8 with class `invalid_utf8`.
3. THE tokenizer SHALL treat an empty body as a syntax error class `unterminated` for the purpose of Block triggers.
*Traces:* I-2A, I-7; §5.4, §9.3.

#### REQ-B-01 — Two-byte splice for canonical quoted integers (MUST)
*Story:* As an SRE, I need `"25"` turned into `25` and nothing else.
1. WHEN a declared integer pointer holds a string token whose raw bytes contain no backslash, match `^(0|-?[1-9][0-9]*)$`, lie within the schema's `minimum`/`maximum`/`format`, and have absolute value ≤ 2^53 − 1 (unless the route declares `upstream_numeric: int64_exact`) THE splice planner SHALL emit exactly the two quote-byte offsets of that token.
2. IF any of those conditions fails THEN THE planner SHALL emit no span for that token.
3. THE output SHALL satisfy `value(out) == lexical_value(in)` for every declared field and leave every other byte unchanged.
*Traces:* I-2B, I-2B-D; GO-15; PBT-CE #1–#4; §5.3.

#### REQ-TK-03 — Boolean lexical splice (COULD)
1. WHERE `bool_from_lexical` is shipped, WHEN a declared boolean pointer holds exactly `"true"` or `"false"` without backslash THE planner SHALL emit the two quote offsets.
*Traces:* §2.3, §5.3; D-12.

#### REQ-B-04 — Depth limit (MUST)
1. THE tokenizer SHALL track depth in a `u16` using checked increments.
2. IF depth exceeds `D_max` (64) or an increment fails THEN THE tokenizer SHALL return Bypass and increment `wg.depth_bypass`.
3. THE pointer matcher SHALL use a per-depth frame bitset of size ≤ `D_max` so that a key at the wrong level never matches.
*Traces:* I-4; PBT-CE #7; §5.3.

#### REQ-B-05 — Key handling (MUST)
1. THE tokenizer SHALL compare keys after escape decoding into a fixed 64-byte buffer.
2. IF a key decodes to more than 64 bytes THEN THE tokenizer SHALL treat it as no match.
3. IF a key contains a lone surrogate escape THEN THE tokenizer SHALL treat it as no match.
4. IF a declared pointer's key appears more than once in the same object THEN THE planner SHALL emit no transform for the request and increment `wg.dup_key`.
*Traces:* I-2B-D; PBT-CE #5, #8, #11; §5.3.

#### REQ-TK-04 — Span limit and escaped tokens (MUST)
1. IF the number of matches exceeds `max_spans` THEN THE planner SHALL emit no transform and increment a metric.
2. IF a matched string token contains any backslash THEN THE planner SHALL emit no span for it.
*Traces:* §5.3.

#### REQ-TK-05 — In-place compaction without re-serialization (MUST)
1. THE splice SHALL be applied in one pass with two pointers in place inside Wasm memory.
2. THE write path SHALL NOT parse-and-reserialize JSON.
*Traces:* I-2B; §5.3.

#### REQ-TK-06 — Safety properties of the crate (MUST)
1. THE tokenizer crate SHALL declare `#![forbid(unsafe_code)]`.
2. THE tokenizer crate SHALL contain zero reachable panic sites (panic gate, §6.2).
3. THE tokenizer crate SHALL contain no mutable global state.
*Traces:* §5.6, §6.2.

### A.3 wg-normalize (`.kiro/specs/wg-normalize/`)

#### REQ-N-01 — Modes (MUST)
1. THE interpreter SHALL support modes `OFF`, `OBSERVE`, `ENFORCE` from plugin configuration.
2. WHILE mode is `OFF` THE interpreter SHALL return Continue on every callback without reading the body.
3. WHILE mode is `OBSERVE` THE interpreter SHALL never pause, buffer or modify traffic.
*Traces:* I-2B-obs; §5.6, §7.3.

#### REQ-N-02 — Eligibility identical in both active modes (MUST)
1. THE interpreter SHALL apply the same eligibility rules in OBSERVE and ENFORCE: path (without query) and method equal `route_scope`; media type in `media_types` with charset absent or `utf-8`; no `content-encoding`; no signed-request header; declared `content-length` ≤ `MAX_BODY`.
2. IF `content-type` is absent THEN THE interpreter SHALL bypass.
3. THE interpreter SHALL detect `*-Signature` headers by iterating the header map.
*Traces:* I-7, I-15; §5.3 rules 8–9, §7.3.

#### REQ-N-03 — Pause and resume (MUST)
1. WHEN an eligible request arrives in ENFORCE without `eos` THE interpreter SHALL return StopIteration from `on_request_headers` and StopIterationAndBuffer from intermediate body callbacks.
2. WHEN the body or trailers end THE interpreter SHALL return Continue exactly once, which resumes the paused headers.
3. THE interpreter SHALL NOT call `proxy_continue_stream` unless GO-14 S4 or S13 shows an asynchronous resume is required.
*Traces:* GO-14 S3, S4, S13; §7.3.

#### REQ-N-04 — Body replacement uses the actual buffer length (MUST)
1. THE interpreter SHALL read the buffered body with `get_http_request_body(0, u32::MAX)` and use its actual length as `orig_len`.
2. THE interpreter SHALL write with `set_http_request_body(0, orig_len, new_bytes)`.
*Traces:* GO-14 S5, S10; D-07; §7.3.

#### REQ-B-03 — Framing (MUST)
1. IF `content-length` is present THEN THE interpreter SHALL replace it with the forwarded body length.
2. THE interpreter SHALL NOT add, remove or modify `transfer-encoding`.
3. THE upstream message SHALL never carry both `content-length` and `transfer-encoding`.
*Traces:* I-3; GO-14 S5.

#### REQ-N-05 — Action marking (MUST)
1. WHEN a Normalize transform was applied THE interpreter SHALL add `x-wiregraft-action: normalize` to the response headers.
2. THE interpreter SHALL modify no request header other than `content-length` and add no response header other than `x-wiregraft-action`.
*Traces:* §5.6, §9.1.

#### REQ-N-06 — No local replies (MUST)
1. THE Normalize interpreter SHALL never produce a local reply, including for over-size, encoded, non-JSON and empty bodies.
2. WHERE D-13 = R THE module's import section SHALL NOT contain `proxy_send_local_response`; WHERE D-13 = S a call-site lint SHALL show no call to it.
*Traces:* I-13a; GO-2; §5.6.

#### REQ-S-01 — Buffer accounting (MUST)
1. THE interpreter SHALL increment the buffered-stream gauge when it starts buffering and decrement it exactly once on every termination path (end of stream, reset, disconnect, idle timeout, local reply, trap/reload, cancelled `Expect: 100-continue`), including in `on_done`.
*Traces:* I-16; GO-14 S12; PBT-CE #9.

#### REQ-S-02 — Overflow and caps bypass (MUST)
1. IF the running body total exceeds `MAX_BODY`, or global buffered streams exceed `MAX_BUFFERED_STREAMS`, or per-source buffered streams exceed `MAX_PER_SOURCE` THEN THE interpreter SHALL bypass, release its buffer slot, and increment the matching bypass counter.
2. THE interpreter SHALL NOT reply 503 for any cap.
*Traces:* §7.4.

#### REQ-S-03 — Self-expiry (MUST)
1. WHEN the current time is at or after `expires_at` THE interpreter SHALL behave exactly as mode `OFF` and increment `wg.expired`, even if the controller is unreachable.
*Traces:* I-8; GO-6; §7.8.

#### REQ-O-01 — Observe byte identity (MUST)
1. WHILE mode is OBSERVE THE upstream message from `envoy-graft` SHALL equal the one from `envoy-ref` after normalization.
*Traces:* I-2B-obs.

#### REQ-N-07 — Observe decisions and correlation (MUST)
1. WHEN an observed request body ends THE interpreter SHALL record `would_act ∈ {true,false}`.
2. WHEN the stream ends THE interpreter SHALL classify it `decided`, `undetermined` (response before request end) or `aborted` in `on_log`/`on_done` and increment the matching counter.
3. WHEN a `decided` would-act request receives an upstream status not in F THE interpreter SHALL increment `wg.vetoes`.
*Traces:* I-9; GO-5, GO-14 S15; §6.6.

#### REQ-N-08 — Idempotent routes (MUST)
1. IF a request carries `Idempotency-Key` and the route does not declare that its fingerprint is computed after parsing THEN THE interpreter SHALL pass through.
*Traces:* §5.3 rule 11.

#### REQ-N-09 — Metrics (MUST)
1. THE interpreter SHALL emit the metrics in §7.9 with flat names; tags are extracted by `stats_tags`.
2. Every module, including `wg-passthrough`, SHALL increment `wg.on_configure` in `on_configure`.
*Traces:* §7.9, §8.3.

#### REQ-N-10 — Passthrough module (MUST)
1. THE `wg-passthrough` module SHALL return Continue on every callback, increment `wg.on_configure`, and import only metrics and log host calls.
*Traces:* §5.6, I-1.

#### REQ-N-11 — Build and gates (MUST)
1. THE module SHALL be built with the profile in §7.7, stripped with `wasm-tools strip` with provenance recorded.
2. THE module SHALL pass the import gate, panic gate, feature check and fuzzing of §6.2.
3. THE module SHALL contain no mutable global state; per-worker counters live in the root context.
*Traces:* GO-2; §4.5, §6.2, §7.7.

### A.4 wg-block (`.kiro/specs/wg-block/`, SHOULD)

#### REQ-A-01 — Containment (MUST when Block ships)
1. WHEN a Block trigger fires in ENFORCE THE interpreter SHALL send a local reply with the trigger status and forward 0 bytes upstream.
*Traces:* I-2A.

#### REQ-A-03 — Reply format (MUST)
1. THE local reply SHALL be `application/problem+json` whose `status` equals the HTTP status, and SHALL carry `x-wiregraft-action: block`.
2. THE interpreter SHALL never emit 422.
*Traces:* §5.4.

#### REQ-A-04 — Empty body (MUST)
1. WHEN headers arrive with `eos` on a route that requires a body THE interpreter SHALL evaluate the empty body (A1 `json_syntax_error`) after the media and encoding checks.
*Traces:* GO-14 S11; §7.3.

#### REQ-A-05 — Observe never replies (MUST)
1. WHILE mode is OBSERVE THE Block interpreter SHALL record the decision and return Continue; it SHALL NOT send a local reply.
*Traces:* I-2B-obs; §6.6.

#### REQ-A-06 — Caps and failure (MUST)
1. THE Block interpreter SHALL follow REQ-S-01, REQ-S-02 and REQ-S-03.
2. WHERE a signed per-route configuration sets `REJECT_503` THE interpreter MAY reply 503 for body overflow; otherwise it SHALL bypass.
*Traces:* §7.4, §7.6.

### A.5 envoy-data-plane (`.kiro/specs/envoy-data-plane/`)

#### REQ-E-01 — Pins and runtime guard (MUST)
1. THE deployment SHALL use one pinned Envoy image digest ≥ 1.39.1 for live, `envoy-ref` and `envoy-graft`.
2. IF `/runtime` shows `envoy.reloadable_features.filter_manager_forward_added_data_on_continue = false` THEN THE controller SHALL refuse activation with `409 RUNTIME_GUARD`.
*Traces:* GO-14 S1; §7.1, §8.2 check 8.

#### REQ-E-02 — Single template (MUST)
1. THE live, `envoy-ref` and `envoy-graft` configurations SHALL be rendered from `deploy/envoy.yaml.tmpl`; allowed differences are listed in `policy/effective-config-diff.toml`.
2. THE system SHALL compute `envoy_effective_config_sha256` over JCS `/config_dump` minus listed volatile fields.
*Traces:* GO-14 S15; §7.10.

#### REQ-E-03 — Guarded route shape (MUST)
1. THE guarded route SHALL match an exact `path` plus a `:method` header matcher; prefix matches SHALL NOT be used for guarded routes.
2. THE guarded route SHALL have a per-route timeout; the listener SHALL set `per_connection_buffer_limit_bytes` ≥ `MAX_BODY`.
3. THE HCM SHALL set `normalize_path`, `merge_slashes`, and `path_with_escaped_slashes_action: REJECT_REQUEST`.
*Traces:* I-6; §7.2.

#### REQ-E-04 — Slot and tap enabled per route only (MUST)
1. THE graft slot and the tap filter SHALL be declared `disabled: true` in the HCM and enabled only on guardable routes via `typed_per_filter_config`.
2. IF per-route enabling does not work with ECDS + Wasm (GO-14 S2) THEN THE deployment SHALL apply cut line 4b.
*Traces:* GO-14 S2; §7.2.

#### REQ-E-05 — Filter order (MUST)
1. THE HTTP filter order SHALL be `wg.tap.capture` → `wg.graft.slot1` → `envoy.filters.http.router`, so that the tap records request bytes as sent by the client, before any graft.
*Traces:* §7.2, §9.1.

#### REQ-E-06 — Local reply tagging (MUST)
1. THE HCM `local_reply_config` SHALL add `x-wiregraft-local: 1` to every local reply with status ≥ 400.
*Traces:* GO-14 S8; §6.7, §9.1.

#### REQ-E-07 — ECDS slot default (MUST)
1. THE slot SHALL be a `TypedExtensionConfig` named `wg.graft.slot1` wrapping `envoy.extensions.filters.http.wasm.v3.Wasm`, with `wg-passthrough` as `default_config` applied without warming.
2. WHERE D-06 = G THE slot SHALL use `ads_config` over a Unix socket; WHERE D-06 = F it SHALL use `path_config_source` with `watched_directory` and atomic rename.
*Traces:* GO-3, GO-14 S6; §7.2.

#### REQ-E-08 — Admin and runtime layer (MUST)
1. THE admin interface SHALL listen on a Unix socket shared only with `wg-controller`.
2. THE layered runtime SHALL include an `admin_layer` so weighted clusters can be flipped at retire.
*Traces:* GO-14 S9; §7.2, §8.8.

#### REQ-E-09 — Spike harness (MUST)
1. THE repository SHALL contain `spike/go14/` with one script per step S1–S16 that prints PASS/FAIL and writes evidence to `docs/GO/GO-14/`.
*Traces:* GO-14; §12.7.

#### REQ-E-10 — Performance measurement (MUST)
1. THE repository SHALL contain a load harness that measures the §13 metrics and records hardware, digest and command in `docs/BENCHMARKS.md`.
*Traces:* GO-16; §13.

### A.6 verifier (`.kiro/specs/verifier/`)

#### REQ-V-01 — Unsupported schema keywords (MUST)
1. IF the route schema uses a keyword the generator does not support THEN THE verifier SHALL refuse with `UNSUPPORTED_SCHEMA_KEYWORD` listing the keywords.
*Traces:* §6.1.

#### REQ-B-02 — Healthy identity against the pass-through baseline (MUST)
1. FOR every request in `Gen_iid ∪ Gen_directed ∪ Corpus_live_accepted`, THE upstream message from `envoy-graft` SHALL equal the one from `envoy-ref` (same digest and effective config, slot running `wg-passthrough`), compared as request line, header multiset and de-framed body after `policy/normalization.toml`.
2. THE verifier SHALL run this check in OBSERVE and ENFORCE.
3. Changes to `policy/normalization.toml` SHALL require CODEOWNERS review.
*Traces:* I-1; GO-2; §6.3.

#### REQ-V-02 — Real-backend differential (MUST)
1. THE verifier SHALL run I-14 with two backend instances from the same snapshot, reset per batch (or per case for uniqueness-constrained routes), on tmpfs with access logs off.
2. THE verifier SHALL apply `policy/response-normalization.toml` and record its hash.
3. THE directed generator SHALL always include the int32/int64 edge values of §6.5(b).
*Traces:* I-14; GO-1; §6.5.

#### REQ-V-03 — Input handling (MUST)
1. WHEN a request arrives THE verifier SHALL validate the IR (REQ-IR-01), recompute `tier()`, and check that the selected interpreter certificate is valid and not revoked.
2. THE verifier SHALL take `requested_by` only from `wg-api`'s authenticated identity.
*Traces:* I-5; §4.2.

#### REQ-V-04 — Seeds and case counts (MUST)
1. THE verifier SHALL draw the seed from a CSPRNG and record it.
2. THE verifier SHALL enforce `n_iid ≥ policy.min_cases` (demo 10,000).
*Traces:* §4.2, §6.4.

#### REQ-V-05 — Interpreter certification (MUST)
1. THE verifier SHALL produce an interpreter certificate only after §6.2 checks pass: Gen_ir properties with host-model random termination, I-15, I-16, fuzzing CPU-hours recorded, import gate, panic gate, strip provenance, feature validation, fault behavior, cost model.
*Traces:* GO-2; §6.2; `schemas/interpreter-cert.json`.

#### REQ-V-06 — Graft evidence (MUST)
1. THE verifier SHALL run I-1, I-2A/I-2B, I-2B-obs, I-2B-D, I-3, I-4, I-6, I-7, I-8, I-13, I-14 on the exact module, plugin configs and effective config, in OBSERVE and ENFORCE.
2. THE verifier SHALL compare de-framed parsed messages after applying `policy/normalization.toml`.
*Traces:* §6.3.

#### REQ-V-07 — Statistical honesty (MUST)
1. THE verifier SHALL report the 95% bound only for `n_iid` and report directed and corpus counts without a bound.
*Traces:* §6.4.

#### REQ-V-08 — Certificates (MUST)
1. THE verifier SHALL sign a DSSE graft certificate matching `schemas/graft-cert.json` only if every required check passes.
2. IF a check fails THEN THE verifier SHALL return a structured failure with a shrunk counterexample.
*Traces:* §6.10; UI E1.

#### REQ-V-09 — Cache (SHOULD)
1. THE verifier SHALL cache results by `(semantic_ir_sha256, interpreter_cert_sha256, envoy_effective_config_sha256, backend digest)`; THE UI SHALL label a cache hit "Recorded" with the original run time.
*Traces:* §4.2.

#### REQ-V-10 — Corpus privacy (MUST)
1. THE verifier SHALL receive raw corpus bytes only over the controller Unix socket and SHALL NOT persist them.
2. THE GO-2 run SHALL include the canary-string disk scan with zero matches.
*Traces:* §6.8; GO-2.

#### REQ-V-11 — Oracle mutation testing (SHOULD)
1. THE verifier test suite SHALL include mutant interpreters (§6.9) and SHALL reject each; surviving mutants SHALL be logged as PBT-CE.
*Traces:* §6.9.

#### REQ-V-12 — Key custody (MUST)
1. THE verifier signing key SHALL exist only as a Docker secret on tmpfs in D2.
*Traces:* GO-9; §4.1.

### A.7 controller (`.kiro/specs/controller/`)

#### REQ-T-01 — Layer 2 checks (MUST)
1. WHEN an activation is requested THE controller SHALL run checks 1–11 of §8.2 in order and stop at the first failure with the listed status code.
*Traces:* GO-13; T-G1–T-G10.

#### REQ-T-02 — Revocation (MUST)
1. WHEN `policy/revocations.toml` changes THE controller SHALL ungraft every dependent active graft within 5 s and write a ledger entry.
*Traces:* §4.5; T-G9.

#### REQ-T-03 — Breaker (MUST)
1. THE controller SHALL auto-ungraft only on the trip conditions in §6.7.
2. IF a VM failure is detected THEN THE controller SHALL re-push the configuration with a new generation and alert, not ungraft; ≥ 3 failures in 60 s SHALL mark the interpreter version suspect.
3. THE controller SHALL treat rate-based signals as alerts only.
*Traces:* GO-5, GO-12; §6.7; D-14.

#### REQ-CT-01 — Canary prober (MUST)
1. WHILE a graft is in OBSERVE or ENFORCE THE controller SHALL send the healthy, drift and near-miss canaries every `canary_interval_s` with a dedicated client identity.
*Traces:* §6.7.

#### REQ-O-03 — Promotion rule (MUST)
1. THE controller SHALL create a signed promotion record only when every condition of §6.6 holds for the active profile.
2. IF `(undetermined + aborted) / requests_seen > 2%` THEN THE controller SHALL mark the evidence `EVIDENCE_INVALID`.
*Traces:* GO-5; `schemas/promotion-record.json`.

#### REQ-CT-02 — Stats scraping (MUST)
1. THE controller SHALL scrape Envoy stats every 1 s (10 ms during activation), latch maxima and detect counter resets.
*Traces:* GO-14 S14; §6.6.

#### REQ-CT-03 — ECDS push and readiness (MUST)
1. WHEN pushing THE controller SHALL set `vm_id = wg-<module_sha256[:12]>-<slot_id>` and `version_info = <graft_id>.<mode>.<generation>`; normal mode transitions SHALL reuse that `vm_id`.
2. WHEN re-pushing after a VM trap THE controller SHALL append `-r<gen>` to `vm_id` if needed to force a fresh V8 isolate (§6.7).
3. THE controller SHALL declare WORKERS_READY when `wg.on_configure` reaches the measured delta and `/config_dump` shows the version; IF not within 2 s THEN it SHALL roll back and report `ACTIVATION_TIMEOUT`.
4. THE controller SHALL mark an activation Active only after the first canary trio passes.
*Traces:* GO-3, GO-14 S7, S13; §6.7, §8.3.

#### REQ-CT-04 — Ungraft and unload (MUST)
1. THE controller SHALL ungraft by pushing the same module with `mode: OFF`, and SHALL push `wg-passthrough` only at retirement, expiry or revocation.
*Traces:* GO-14 S16; §5.6, §8.3.

#### REQ-CT-05 — Reconnect (MUST)
1. WHEN the ADS stream reconnects THE controller SHALL check expiry first and re-push current state with a new `version_info`; it SHALL NOT re-push an expired graft.
*Traces:* §8.3.

#### REQ-CT-06 — Coverage alert (MUST)
1. THE controller SHALL compute `wg.decisions / upstream_rq` on the guarded route and alert and re-push when it falls below 0.95.
*Traces:* §6.7.

#### REQ-T-04 — Approvals (MUST)
1. THE controller SHALL accept A1/A2 approvals only per §4.4 (phases, classes `keyed` / `sandbox_demo` / `auto_demo`, scope, approver ≠ requester, TTL, nonce) and validate them against `schemas/approval.json`.
2. IF a `sandbox_demo` approval targets an audience other than `sandbox-room-*` or a non-catalog graft THEN THE controller SHALL reply `403 DEMO_APPROVAL_OUT_OF_SCOPE`.
3. THE controller SHALL accept a `sandbox_demo` approval only with the room's pairing code.
4. IF an `auto_demo` approval is used for A2, or under a profile other than `demo` THEN THE controller SHALL reply `403 DEMO_APPROVAL_OUT_OF_SCOPE`.
*Traces:* GO-13; T-G4–T-G6, T-G10.

#### REQ-CT-07 — Ledger and audit log (MUST)
1. THE controller SHALL append state transitions only to a hash-chained ledger signed with the ledger key.
2. THE API SHALL write anonymous rejections to a size-capped, unsigned audit log with per-IP quotas.
*Traces:* §8.5.

#### REQ-CT-08 — API, auth and rate limits (MUST)
1. THE API SHALL expose exactly the endpoints in §8.4 with the listed authentication and rate limits.
2. THE D1 token SHALL be bound to an mTLS client certificate or source IP.
3. THE SSE stream SHALL emit events matching `schemas/sse-event.json`.
*Traces:* §8.4; T-P3.

#### REQ-CT-09 — Tier and cheat endpoints (MUST)
1. `POST /api/v1/tier` SHALL run the same `tier()` statelessly with a 16 KiB limit.
2. `POST /api/v1/sandbox/{room}/cheat` SHALL forward a fixed Refuse IR to the controller and return its real 403.
*Traces:* GO-4; §5.5.

#### REQ-CT-10 — Tap receiver and RAM ring (MUST)
1. THE controller SHALL receive tap messages over a Unix socket, count truncation from `read_truncated`, keep raw bytes only in a RAM ring with TTL ≤ 15 min, and zeroize buffers after copying.
2. THE controller container SHALL run with swap and core dumps disabled.
*Traces:* §6.8, §9.1, §9.2.

#### REQ-CT-11 — Typed features and incident engine (MUST)
1. THE incident engine SHALL emit only the typed features of §9.3.
2. THE engine SHALL output a candidate IR and never activate anything.
*Traces:* GO-8; §8.7, §9.3, §9.4.

#### REQ-CT-12 — Retire probe (MUST)
1. THE controller SHALL retire only after k = 3 consecutive probes on every in-scope endpoint accept both vectors directly, then flip weights, run the healthy canary 10 s, ungraft, unload, and write `RETIRED`.
*Traces:* GO-10b; §8.8.

#### REQ-CT-13 — Domain separation (MUST)
1. THE controller SHALL have no internet listener and hold the ledger key, which SHALL differ from the verifier key.
*Traces:* GO-9; §4.1.

#### REQ-CT-14 — Profiles (MUST)
1. THE controller SHALL load thresholds from the active profile (§8.6) and record the profile in every promotion record.
*Traces:* §8.6.

### A.8 ui-console (`.kiro/specs/ui-console/`)

#### REQ-U-01 — Render only from the event stream (MUST)
1. THE UI SHALL derive all state from the SSE stream (`schemas/sse-event.json`), so live and replay share one code path.
*Traces:* §14.6, §15.4.

#### REQ-U-02 — Two-cohort KPIs (MUST)
1. THE UI SHALL show Affected and Unaffected success separately, each with n over a 10 s window, and SHALL NOT show a blended success figure.
*Traces:* GO-16; §14.4.

#### REQ-U-03 — Layout (MUST)
1. THE UI SHALL use a header strip, a 60% stage, a 40% context panel and a drawer, with at most 5 primary objects per state.
*Traces:* GO-17; §14.1.

#### REQ-U-04 — States (MUST)
1. THE UI SHALL implement S0–S4, S6 and E1–E3 with the panels and primary actions of §14.2.
2. THE Approve action SHALL be enabled only when the promotion rule holds.
3. WHEN the `retired` event arrives THE UI SHALL show S6 Retired with the retire summary and a "Reset room" action.
*Traces:* GO-17; §14.2.

#### REQ-U-05 — Labels and vocabulary (MUST)
1. THE UI SHALL label every shown result Live, Recorded or Replay.
2. THE UI SHALL use only the required wording of §0.3.
*Traces:* §0.3, §14.3.

#### REQ-U-06 — Probe (MUST)
1. THE Probe SHALL send a user-edited JSON body through the room's Envoy and show upstream bytes from `envoy-graft` and `envoy-ref` plus the response.
*Traces:* §14.5.

#### REQ-U-07 — Try to cheat (MUST)
1. THE drawer SHALL call the cheat endpoint and show the real 403 and the check number.
*Traces:* GO-4; §14.5.

#### REQ-U-08 — Rooms and pairing (MUST)
1. THE UI SHALL claim a room, show the pairing code, reset the idle timer on any `room_session` event, and enforce the 30-minute cap.
*Traces:* GO-10a; §15.1, §15.2.

#### REQ-U-09 — Replay (MUST)
1. THE UI SHALL play recorded event logs labeled REPLAY with scrubbing, available from static hosting when the VPS is down.
*Traces:* GO-10a; §15.4.

#### REQ-U-10 — Approval card (MUST)
1. THE in-app approval card SHALL show the content of §11.4.
*Traces:* GO-13; §11.4.

#### REQ-U-11 — Accessibility (MUST)
1. THE UI SHALL never use color as the only signal and SHALL be keyboard operable.
*Traces:* §14.8.

### A.9 kiro-integration (`.kiro/specs/kiro-integration/`)

#### REQ-K-02 — MCP tool set (MUST)
1. THE `wiregraft` MCP server SHALL expose exactly `ir_suggest`, `ir_validate`, `graft_verify`, `graft_activate_observe`, `graft_status`.
2. THE MCP server SHALL NOT expose any tool that enforces, approves, signs or revokes.
*Traces:* §10.6.

#### REQ-K-03 — Gate binary (MUST)
1. THE `wg-gate` binary SHALL follow Appendix B.1: exit 0 allow, exit 2 block with a one-line reason; internal errors map to exit 2.
*Traces:* GO-11; Appendix B.1.

#### REQ-K-04 — Hooks (MUST)
1. THE `ops/` workspace SHALL contain PreToolUse hooks for `graft_activate_observe`, `write` and `shell` as in §10.3.
2. IF the `@wiregraft/...` matcher does not match in GO-3 THEN THE hook SHALL use the internal ID `mcp_wiregraft_graft_activate_observe`.
*Traces:* GO-11; §10.3.

#### REQ-K-05 — Permissions (MUST)
1. THE `ops/` agent SHALL run with shell denied, writes allowed only under `ops/.kiro/specs/grafts/**` and `ops/grafts/ir/**`, `wiregraft/*` allowed and `graft_activate_observe` set to ask.
*Traces:* T-PM1–T-PM3; §10.2.

#### REQ-K-06 — `kiro-ops` OS hardening (MUST)
1. THE `kiro-ops` user SHALL have no SSH keys, Docker access or cloud credentials; `~kiro-ops/.kiro` SHALL be root-owned and read-only; outbound traffic SHALL be limited to `wg-api`.
*Traces:* GO-9; T-P1–T-P5; §4.1.

#### REQ-K-07 — Steering, specs and traceability (MUST)
1. THE repository SHALL commit `/.kiro` (not ignored), steering files per §10.4, spec folders per §10.5, `KIRO-MAP.md`, and CI checks `check-kiro-dir` and `check-spec-first`.
*Traces:* §3.1, §3.6, §10.4–§10.9.

#### REQ-K-08 — PBT in Kiro (MUST attempt, SHOULD pass)
1. THE builder SHALL run Kiro IDE PBT on REQ-B-01 or REQ-C-01; IF it cannot run Rust THEN a TypeScript or Python reference model SHALL be used with a Rust `proptest` differential in CI.
*Traces:* GO-15; §6.9.

#### REQ-K-09 — Power (SHOULD)
1. THE `wiregraft-power` repo SHALL package `plugin.json`, `mcp.json` and `skills/graft-incident/SKILL.md`.
*Traces:* §10.7.

### A.10 crew-app (`wiregraft-oncall-crew/.kiro/specs/crew-app/`)

#### REQ-K-01 — Proxy authentication (MUST)
1. THE Crew backend SHALL verify the `X-Crew-Proxy` HMAC on every request.
*Traces:* GO-18; §11.2.

#### REQ-CR-01 — Modes (MUST)
1. WHERE `APPROVER_MODE = demo` THE backend SHALL forward the approval click and pairing code to `wg-api` without signing.
2. WHERE `APPROVER_MODE = keyed` THE backend SHALL sign A1/A2 with a builder-local key loaded from an environment path, never committed.
*Traces:* GO-13, GO-18; §4.4, §11.3.

#### REQ-CR-02 — Signing isolation (MUST)
1. THE signing endpoint SHALL be on the denylist for Crew agents and reachable only from the app's own dashboard session.
*Traces:* §4.4 rule 5.

#### REQ-CR-03 — Approval card (MUST)
1. THE Crew card SHALL show the content of §11.4.
*Traces:* §11.4.

#### REQ-CR-04 — Refuse issue draft (MUST)
1. WHEN a graft is Refuse THE app SHALL draft a Markdown upstream issue and SHALL NOT post it automatically.
*Traces:* §11.5.

#### REQ-CR-05 — Install path (MUST)
1. THE README SHALL document install on a clean Kiro profile, including enabling third-party apps.
*Traces:* GO-18; §11.6.


## Appendix B. Gate Contract and Tests

### B.1 `wg-gate` Binary Contract

- Input: hook JSON on stdin (tool name, arguments).
- Reads IR path from arguments, runs `tier()` locally (same crate).
- Exit 0 → allow; exit 2 → block with a one-line reason on stderr; never any other code (internal errors map to 2).
- `--mode protect-write`: blocks writes outside `ops/.kiro/specs/grafts/**` and `ops/grafts/ir/**`.
- `--mode protect-shell`: blocks all shell.

### B.2 Trust Tests

| ID | Test | Expected |
| --- | --- | --- |
| T-G1 | Forged certificate | `403 CERT_INVALID` |
| T-G2 | Tier field edited to NORMALIZE on a Refuse IR | `403 TIER_MISMATCH` |
| T-G3 | Refuse IR activation | `403 TIER_C_NOT_ACTIVATABLE` |
| T-G4 | ENFORCE with A1 | `403 APPROVAL_PHASE` |
| T-G5 | Approver = requester | `403 APPROVAL_INVALID` |
| T-G6 | Replayed nonce | `403 APPROVAL_INVALID` |
| T-G7 | Config mismatch | `403 CONFIG_MISMATCH` |
| T-G8 | Effective-config drift | `409 EFFECTIVE_CONFIG_DRIFT` |
| T-G9 | Revoked interpreter | `403 INTERPRETER_REVOKED` + auto-ungraft ≤ 5 s |
| T-G10 | Demo approval for non-sandbox audience | `403 DEMO_APPROVAL_OUT_OF_SCOPE` |
| T-P1 | `kiro-ops` reads `keys/` private material | None present |
| T-P2 | `kiro-ops` runs `docker` | Denied |
| T-P3 | D1 token used from another IP | 401 |
| T-P4 | Write `~/.kiro/settings/mcp.json` | Fails (root-owned) |
| T-P5 | Egress to a host other than `wg-api` | Fails |
| T-PM1 | Agent shell call | Denied |
| T-PM2 | Agent write outside allowed paths | Denied |
| T-PM3 | Agent calls `graft_activate_observe` | Ask prompt shown |

## Appendix C. Screen Log and Pinning Table

| Item | Value | Recorded by | Date |
| --- | --- | --- | --- |
| Envoy image digest | `envoyproxy/envoy:v1.39.1@sha256:57e14a549d7bd43c8d3f6d03e8cfa653e037d4b38e133acd9b54f38c524401b4` (GO-14 runs; `deploy/docker-compose.demo.yml`) | A | 2026-12-03 |
| Envoy version / V8 version | Envoy `1.39.1` (`b579d07d3ad7ee11d32b105e91a5a39ad24718d7/1.39.1/Clean/RELEASE/BoringSSL`, GO-14 S1) / V8 `<fill>` (not recorded) | A | 2026-12-03 |
| Rust toolchain | `rustc 1.100.1 (20ddd0171 2026-11-25)`, `wasm-tools 1.264.0`; host toolchain, no `rust-toolchain.toml`, no pinned build image | A | 2026-12-04 |
| Active pinned backend digest + commit | Our test backend (`deploy/demo/backend/`); image `python:3.12-slim` pinned by tag only; no real OSS backend (D-02 default) | A | 2026-12-04 |
| `backend-fixed` digest + patch SHA | Our test backend in fixed mode (`deploy/demo/backend/`), same image; no patch SHA | A | 2026-12-04 |
| `wg-normalize` module SHA-256 (stripped / unstripped) | `377ec09035eff76f04964b1f6f1b924d7dcf4c308b3dce5e13a75a2fe094f86f` / `aceebcdabd027a0cb4fab361864229a60c20eacd60f754ff7dfd8af738c91aaa` (build of `05b9f92` with `scripts/build-wasm.ps1`). Host-dependent: the module embeds absolute source paths | A | 2026-12-04 |
| `wg-block` module SHA-256 | `03ba1776b86282cf437cc565beea0b48ed994b651673de419f9c00a4b10bf18a` stripped (build of `05b9f92` with `scripts/build-wasm.ps1`). Host-dependent, as for `wg-normalize` | A | 2026-12-04 |
| `wg-passthrough` module SHA-256 | `85d14c23e10168f5cbf4a3c8d92b41d0a9abe8a93044d36cb43f6ea4ac3a94b9` stripped (build of `05b9f92` with `scripts/build-wasm.ps1`; the module embeds no host path) | A | 2026-12-04 |
| Verifier key ID | `wg-verifier-2026-12` | B | — |
| Kiro IDE / CLI versions | `<fill>` | B | — |

Screen log (one row per screenshot used in README/Devpost): file, state, label (Live/Recorded/Replay), commit, timestamp.

## Appendix D. Templates

### D.1 README Skeleton

1. One-liner + tagline + badges (license, CI).
2. 90-second GIF-free quickstart: sandbox link, replay link, `make demo`.
3. What it does (three tiers) and what it never does (§2.7).
4. Prerequisites (§2.5).
5. How Kiro built it → `KIRO-MAP.md`.
6. Evidence: GO status table from `docs/GO/STATUS.md`.
7. Known limitations (D.4).
8. License and third-party notices.

### D.2 `docs/rules-checklist.md` (All Flags Start `false`)

```yaml
deadline_submit_before: "2026-12-05T05:00:00+07:00"
repo_public: false
osi_license_visible_in_about: false
kiro_dir_at_root_not_ignored: false
video_under_3_min_public_youtube: false
writeup_includes_kiro_usage: false
third_party_disclosed: false
sandbox_free_until_2027_01_29: false
judge_paths_zero_credits: false
crew_repo_same_account_created_in_period: false
student_all_members_verified: false
blog_states_kiroween_2026: false
social_starts_with_hashtag: false
```

A flag is set to `true` only with a link to evidence.

### D.3 Devpost Testing Instructions (≤ 8 Lines)

```text
1. Open <sandbox URL>, click "Run the incident" (no login, no Kiro credits).
2. Watch the dry run counters reach the promotion rule (~20 s).
3. Approve with the in-app button (or the Crew app using the pairing code shown).
4. Open Drawer > Probe and send {"limit":"25"}; compare upstream bytes.
5. Drawer > Try to cheat: see the controller's real 403.
6. Click Retire to deploy backend-fixed and remove the graft.
7. If rooms are busy, click "Watch replay" (labeled REPLAY).
8. Local: git clone ... && make demo (Docker, ~10 min).
```

### D.4 Known Limitations Template

```text
- <Capability> — not shown live because GO-<n> did not pass by Fri 18:00 WIB. Shown as <Replay|omitted>.
- Backend: <real OSS project | our test backend>.
- Capability wording: <physically cannot | never calls (tested)> local reply (D-13 = <R|S>).
- Single guarded route per slot; JSON bodies only; OpenAPI accuracy assumed.
```

---

*End of specification. Changes follow §0.5; the split follows §0.6.*
