<!-- Seeded by scripts/ssot-split.py --seed-status from SSOT-Kiroween.md; hand-maintained afterwards. -->

# GO-Gate and Decision Status (hand-maintained)

> **Source:** `SSOT-Kiroween.md` §0.4, §1.4, §12.6, §12.7.

---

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
| D-01 Student status (solo builder) | Thu Dec 3, 18:00 | **DEFAULT APPLIES** (no evidence recorded by the due time) | Student box unchecked |
| D-02 Targets | Wed Dec 2, 16:00 (hard) | **DEFAULT APPLIES**: cut line 2. The active pinned backend is our test backend (`deploy/demo/backend/`); no real OSS backend was pinned | Cut line 2: test backend is the active pinned backend |
| D-03 VPS | Tue Dec 1, 18:00 | **DEFAULT APPLIES** (no VPS recorded; no hosted sandbox URL yet) | ≥ 4 vCPU, 8 GB |
| D-04 Track owners | — | **DONE (solo builder owns all tracks)** | — |
| D-05 Crew backend language | Wed Dec 2, 16:00 | DEFAULT APPLIES | Python |
| D-06 ECDS Option G/F | Wed Dec 2, 20:00 | **F**. GO-14 S6 passed with option F only ([`GO-14/S6.json`](GO-14/S6.json)); G was never run, and `wg-controller` has no gRPC ECDS server. The demo stack renders `--ecds f` | G if GO-14 S6 passed with G, else F |
| D-07 Body-size / `content-length` strategy | After GO-14 S2/S10 | **DECIDED (default)**: replace CL; read the actual buffer (`get_http_request_body(0, u32::MAX)`). S10: `body_size` equals the buffer length in both modes. It grows per call while buffering and is per chunk when the filter continues (s10c calls in [`GO-14/S10.json`](GO-14/S10.json); the summary's "cumulative" label for s10c is wrong). S5: CL replace gives correct framing H1/H2 ([`GO-14/S5.json`](GO-14/S5.json)) | Replace CL; read actual buffer length |
| D-08 Envoy digest | After GO-14 | **DECIDED**: `envoyproxy/envoy:v1.39.1@sha256:57e14a549d7bd43c8d3f6d03e8cfa653e037d4b38e133acd9b54f38c524401b4`, the image used in GO-14 ([`GO-14/summary.md`](GO-14/summary.md)) and in `deploy/docker-compose.demo.yml` | Latest ≥ 1.39.1 patch used in GO-14 |
| D-13 Interpreter ABI path (R/S) | Wed Dec 2, 20:00 | **R** (raw ABI, `crates/wg-abi`, commit `36bd5f5`). Build-verified only: the import gate of `scripts/build-wasm.ps1` passed on a clean build of `05b9f92` (wg-normalize imports equal the 10-entry allowlist, no `proxy_send_local_response`). These modules have not been loaded in Envoy yet (GO-14 used the spike's probe modules), and GO-2 did not pass, so the public wording stays "never calls local reply (tested, I-13)" | S, with S wording |
| GO-14 Envoy spike | Wed Dec 2, 18:00 (hard stop for S1, S2, S4, S5, S6) | **PARTIAL**: S1–S6 and S10 PASS (Live, 2026-12-03, [`GO-14/summary.md`](GO-14/summary.md)). S7–S9 and S11–S16 have no script and were not run. Cut line 4 does not apply, because every hard-stop step passed | Cut line 4 (Plan B); D-07/D-08 never decided on partial data |
| GO-15 Kiro PBT (Rust) | Wed Dec 2, 20:00 | **FAIL**: no Kiro IDE PBT run is evidenced. Cut line 3 applies: Python reference models (`scripts/pbt-reference/`) plus Rust differentials (`crates/graft-ir/tests/reference_model.rs`, `crates/tokenizer/tests/reference_model.rs`), commit `0d9a0da` | Cut line 3 (reference-model path) |
| Seeded `PBT-CE` | Wed Dec 2, 23:59 | **DONE**: PBT-CE-001 (`origin: seeded-fault`, [`../PBT-COUNTEREXAMPLES.md`](../PBT-COUNTEREXAMPLES.md)), commit `e54523e` | Write it before any other PBT work |
| Integration checkpoint (end-to-end on VPS, Recorded certs allowed) | Wed Dec 2, 22:00 | **FAIL**: no VPS run recorded. A local Docker stack exists (`deploy/docker-compose.demo.yml`, commit `05b9f92`); no run of it is recorded here | Re-run Thu 09:00; escalate |
| GO-17 hallway test with external testers (first run) | Wed Dec 2, night; rerun Thu | **FAIL**: not run; script ready in [`GO-17/hallway-test.md`](GO-17/hallway-test.md) | Run with external testers using `docs/GO/GO-17/hallway-test.md`; cut line 6 if failing |
| All other GO-Gates | Fri Dec 4, 12:00 | See "GO-Gate results" below | Deadline protocol |

### GO-Gate results (marked 2026-12-04 17:20 WIB, before the 18:00 freeze)

Marked from the evidence committed in this repository. Every due time in §12.6 has passed, so a gate without committed evidence is FAIL. A row turns PASS only when its evidence is committed and linked here. Host-side tests (Rust, Python, Vitest) show that the logic exists. They are not gate evidence, because each gate needs a run on Envoy, the stack or the Kiro IDE.

| Gate | Result | What exists / what is missing | Consequence (§12.6) |
| --- | --- | --- | --- |
| GO-1 | **FAIL** | No real OSS backend was pinned (D-02 default); row A (real crash) not run (`crates/wg-block/GO1-ROW-A.md`) | "Our test backend" wording; Block on the test backend or omitted |
| GO-2 | **FAIL** | Step 0 import gate passed on a clean build of `05b9f92` (see D-13). Missing: an interpreter certificate (0 fuzzing CPU-hours; panic gate not met, with 29 / 31 / 23 std/alloc panic-related functions linked in wg-normalize / wg-block / wg-passthrough; the feature check is generic `wasm2`, not the pinned V8). The only graft certificate is checked against the verifier's native model (`HarnessKind::NativeModel`), not Envoy. The canary-string disk scan was not run. Module hashes: [`../PINNING.md`](../PINNING.md) | Hero uses replay; certificate claims removed |
| GO-3 | **FAIL** | S6 swapped ECDS (option F) without a restart, using the spike's probe modules. WORKERS_READY ≤ 2 s on the live stack and the Kiro agent driving the swap over MCP are not evidenced | "Zero restarts" removed; option F |
| GO-4 | **FAIL** | `/tier` and `/sandbox/{room}/cheat` (real Layer 2, 403 `TIER_MISMATCH`) are implemented with host tests; no recorded run; the Kiro block was not shown | Refuse beat recorded only |
| GO-5 | **FAIL** | Promotion rule, veto latch and breaker exist with host tests against `sim::SimEnvoy`; no recorded run on Envoy stats | Dry-run claims removed; replay |
| GO-6 | **FAIL** | Self-expiry exists with host tests; no clip with the controller stopped | "Expires by itself" removed |
| GO-7 | **FAIL** | Not run | "Portable" removed |
| GO-8 | **FAIL** | Typed features and the injection suite exist as host tests; nothing feeds the tap receiver from Envoy (`deploy/demo/README.md`, limitation 1) | Wording fallback |
| GO-9 | **FAIL** | T-G1–T-G10 exist as controller host tests; T-P1–T-P5 and T-PM1–T-PM3 were not run on a host or in the IDE | Trust-domain claims removed |
| GO-10a | **FAIL** | `make demo` was not run on a clean machine; one room per IP behind the proxy | One room + replay |
| GO-10b | **FAIL** | Retire flow exists with host tests and the demo smoke script (`deploy/demo/smoke.py`); no recorded run | Retire from replay, labeled |
| GO-11 | **FAIL** | `wg-gate` exists with tests; the IDE hooks file `ops/.kiro/hooks/wiregraft.json` was not created; no Permissions prompt observed | Layer 1 claim narrowed to Permissions or removed |
| GO-12 | **FAIL** | Not run; the VM-failure and local-5xx breaker inputs have no stats source in the live stack (`unsourced.*` names in `crates/wg-controller/src/envoy.rs`) | Blast-radius claim removed |
| GO-13 | **FAIL** | Approval bindings and demo scope exist with host tests; the keyed path with a `make demo` ephemeral key is not built | Approval-binding claims removed |
| GO-14 | **PARTIAL** | See the ledger row above | Cut line 4 not applied |
| GO-15 | **FAIL** | See the ledger row above | Reference-model path (§6.9) |
| GO-16 | **FAIL** | No load harness; no `docs/BENCHMARKS.md` | No numbers or target claims |
| GO-17 | **FAIL** | Not run | UX cuts (§12.8) |
| GO-18 | **FAIL** | `wiregraft-oncall-crew` has its spec-first genesis commit only | Crew bonus not submitted |
| GO-19 | **FAIL** | `docs/WHY-NOT-REGEX.md` does not exist | §2.6 regex claim removed |

The hero flow gates GO-2, GO-3, GO-5 and GO-10a failed, so §0.4 rule 4 applies: the sandbox and video use the interactive replay, labeled REPLAY. The replay bundled in `ui/public/replay/` is a labeled fixture, not a recorded run, until a recorded run is published (`npm run replay:publish`).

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

---

## Section Locator

References to sections not included above.

| Section | Generated copy | Canonical |
| --- | --- | --- |
| §0.3 | `docs/SUBMISSION-PLAYBOOK.md` | `SSOT-Kiroween.md` §0.3 |
| §2.6 | `docs/ARCHITECTURE.md` | `SSOT-Kiroween.md` §2.6 |
| §6.9 | `.kiro/specs/tokenizer/design.md` | `SSOT-Kiroween.md` §6.9 |
| §9.4 | `.kiro/specs/controller/design.md` | `SSOT-Kiroween.md` §9.4 |
| §10.7 | `.kiro/specs/kiro-integration/design.md` | `SSOT-Kiroween.md` §10.7 |
| §12.8 | `docs/DECISIONS.md` | `SSOT-Kiroween.md` §12.8 |
