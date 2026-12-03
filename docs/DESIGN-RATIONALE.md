# Design Rationale: Choices and Rejected Alternatives

> Hand-written. Human reference only; not loaded into agent context. The normative text is `SSOT-Kiroween.md`. Each row states the current design, the alternative it rejects, and why. Where a primary source settles the question, it is named.

## 1. Data Plane and Proxy-Wasm

| Current design | Rejected alternative | Why |
| --- | --- | --- |
| Return Continue exactly once from the body/trailers callback to resume headers paused with StopIteration (§7.3) | Call `proxy_continue_stream` after buffering, then also return Continue | Envoy `envoy/http/filter.h` documents that returning Continue from `decodeData` sends paused headers first. Doing both risks a double continue. `proxy_continue_stream` is added only if GO-14 S4/S13 show an asynchronous resume is needed |
| Read the actual buffered length with `get_http_request_body(0, u32::MAX)` and splice with `set_http_request_body(0, orig_len, new)` (§7.3) | Trust the `body_size` callback argument as the chunk length | Whether the argument is the chunk or the cumulative buffer is not settled for our pin; GO-14 S10 measures it, and the code is correct either way |
| Graft slot and tap declared `disabled: true` in the HCM and enabled per route via `typed_per_filter_config` (§7.2) | Listener-wide filters | The HCM `HttpFilter.disabled` field documents per-route enabling. It is still built and tested with ECDS + Wasm (GO-14 S2), with cut line 4b as fallback |
| Exact `path` + `:method` match for guarded routes (§7.2) | `prefix` match | Prefix matches widen the blast radius to sibling paths and break route isolation (I-6) |
| Filter order tap → graft → router (§7.2, §9.1) | Graft before tap | The corpus must hold bytes exactly as clients sent them; a tap after the graft would record mutated requests |
| One tap, per route, excluding responses with `x-wiregraft-action` or `x-wiregraft-local`; 2xx sampled by `x-request-id` suffix (§9.1) | Listener-wide tap; tap with no exclusions | Avoids self-tapping of local replies and acted responses and bounds memory. `tap_enabled` exists only as a whole-tap switch, so per-request sampling is done by match |
| Buffer and stream caps bypass (§7.4) | Reply 503 when caps are hit | A 503 on cap is an attacker-controlled outage; bypass returns to the known pre-graft baseline |
| Ungraft pushes the same module with `mode: OFF`; full unload only at retire/expiry/revocation (§5.6, §8.3) | Unload to passthrough on every ungraft | Avoids per-cycle V8 isolate destruction and recompilation (GO-14 S16) |
| `FAIL_OPEN` everywhere in the demo; VM failures trigger a controller re-push (§7.6, §6.7) | `fail_open` (deprecated field); `FAIL_RELOAD`; ungraft on VM failure | Availability first; deprecated field avoided; a VM failure is not evidence the graft is wrong |
| Live and test Envoys rendered from one template; `envoy_effective_config_sha256` checked before push (§7.10) | Separately maintained configs | Evidence about a different configuration is not evidence about the live one |
| Build with `strip = "none"`, strip later with recorded provenance; validate Wasm features against pinned V8 (§7.7) | Strip in Cargo; `-C target-cpu=mvp` | The unstripped artifact must be checkable; feature flags must match the actual runtime, not a guess |

## 2. Capability and Code Gates

| Current design | Rejected alternative | Why |
| --- | --- | --- |
| D-13: try raw ABI (R) with an exact import allowlist; fall back to the stock SDK (S) with downgraded wording (§5.6) | Mandate a raw-ABI crate; or claim "physically cannot" with the SDK | The SDK links every hostcall through trait-object vtables (reported 32 imports including `proxy_send_local_response`), so an import-set claim is false with S. A mandatory raw ABI costs too much for the timeline; the decision is time-boxed |
| Panic gate on logic crates; SDK/alloc panic sites inventoried when D-13 = S (§6.2) | Zero panic sites in the whole module | Not achievable with the SDK; the scoped gate is enforceable and honest |
| No mutable global state; `vm_id` per module per slot (§4.5) | Shared VM across modules | Prevents state bleed between graft versions |

## 3. Verification

| Current design | Rejected alternative | Why |
| --- | --- | --- |
| Envoy-vs-Envoy comparison of de-framed, parsed messages with an exhaustive normalization list (§6.3 I-1) | Raw byte equality of wire messages | Envoy legitimately rewrites framing and adds headers; raw equality is infeasible |
| 95% bound only for `N_iid` (§6.4) | One bound over all cases | The rule of three applies only to i.i.d. samples |
| Dry run observes without pausing; promotion needs vetoes = 0 plus minimum decided, seen, and healthy counts, and ≤ 2% undetermined+aborted (§6.6) | Promote on time alone; count undetermined as decided | Thin or ambiguous evidence would let a harmful graft through |
| Real-backend differential with two instances reset per batch and response normalization (§6.5) | Single stateful backend | State from one run contaminates the next |
| I-2B-obs, I-15, I-16 as explicit invariants (§6.3) | Implicit assumptions | Observe must be byte-identical; observe and enforce must decide the same; buffer counters must not leak |
| GO-15 targets REQ-B-01 / REQ-C-01 (pure Rust functions) (§6.9) | Target REQ-B-02 | REQ-B-02 is an Envoy-level differential, not a pure function PBT can drive |

## 4. Trust and Approval

| Current design | Rejected alternative | Why |
| --- | --- | --- |
| Two approver classes: `keyed` and `sandbox_demo` (pairing code, sandbox + catalog only) (§4.4) | Crew app always signs with a key | Judges cannot hold the team key, so the judge path would always fail with 403 |
| Canary-based breaker; rate signals alert only (§6.7) | Auto-ungraft on error-rate thresholds | Attackers can drive rates and use the breaker as a kill switch |
| Interpreter certificate + revocation with ≤ 5 s auto-ungraft (§4.5) | Trust any module with a valid graft certificate | The interpreter is a single point of trust and needs its own lifecycle |
| Ledger records state transitions only; anonymous rejections go to a quota-limited audit log (§8.5) | Sign every rejected request | Attackers could grow the signed ledger without bound |
| Kiro Permissions as the primary agent boundary, hooks as defense in depth; only exit 2 blocks (§10.2, §10.3) | Hooks alone; any non-zero exit blocks | Kiro IDE v1 and CLI docs state only exit 2 blocks; Permissions apply before tool execution |

## 5. Product and UX

| Current design | Rejected alternative | Why |
| --- | --- | --- |
| Two-cohort KPIs with n (§14.4) | One success percentage | A blended figure hides that unaffected clients are untouched |
| One stage + one panel + drawer, ≤ 5 objects (§14.1) | Dashboards with many panels | Judges and on-call humans must read the state in seconds (GO-17) |
| Vocabulary table (§0.3) | Free wording ("proof", "matches stock Envoy", "live outage") | Overclaiming is the largest credibility risk |
| A failing gate removes claims; submission never blocked (§0.4) | Freeze-blocking gates | A blocked submission scores zero |
| Devpost page specified (§16.7) | Ad hoc page | The page is the first thing judges see |
| Target backend choice by evidence (§12.1): Vikunja fits (`encoding/json`), Gitea weak (Swagger 2.0, `limit` in query), Memos weak (`protojson` accepts quoted int64) | Picking a famous project first | The bug must reproduce on a JSON body field |
| `backend-fixed` accepts both `25` and `"25"` with a custom `UnmarshalJSON` (§12.2) | Go `,string` tag | `,string` accepts only the quoted form and would break the healthy cohort |
