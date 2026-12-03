---
inclusion: fileMatch
fileMatchPattern: "crates/**"
---

# Security and Correctness Rules for Crates

Canonical: `SSOT-Kiroween.md`. Full detail: `.kiro/specs/{tokenizer,wg-normalize,wg-block,graft-ir}/design.md`.

## Code gates (§5.6, §6.2, §4.5)
- `#![forbid(unsafe_code)]` everywhere except `crates/wg-abi` (≤ 400 lines, audited, D-13 = R only).
- Panic gate: zero reachable panic sites in logic crates (`wg-core`, tokenizer, tables). No `unwrap`, `expect`, indexing that can panic, `panic!`, unchecked arithmetic. Use `checked_*`, `get()`, early return to Bypass. If D-13 = S, SDK/alloc sites are inventoried in `docs/panic-sites.md`.
- No mutable global state: no `static mut`, no `thread_local!`, no global interior mutability (CI lint). Per-worker counters live in the root context.
- Import gate (D-13 = R): module imports equal the allowlist exactly (`wasm-objdump -x -j Import`). D-13 = S: record the import list and keep the call-site lint (no `send_http_response` in `wg-normalize`).
- Header writes: Normalize touches only request `content-length` and response `x-wiregraft-action`. Enforced by code + tests, not by imports.

## Tier function (§5.2)
- `tier(ir)` is pure and total: no I/O, clock, randomness, globals. Unknown → REFUSE. One crate used by `wg-gate`, `wg-api`, verifier, controller.

## Byte rules for Normalize (§5.3)
1. Only `int_from_lexical` (and COULD `bool_from_lexical`). Raw token bytes: no backslash; regex `^(0|-?[1-9][0-9]*)$`; within schema min/max/format; |v| ≤ 2^53 − 1 unless `upstream_numeric: int64_exact`. Action: delete the two quote bytes. Nothing else.
2. Keys compared after escape decoding into a fixed 64-byte buffer; > 64 bytes or lone surrogate → no match.
3. Duplicate key on a declared pointer → no transform + `wg.dup_key`. Escaped token content → no transform. More than `max_spans` matches → no transform.
4. Depth: `u16` with `checked_add`; > `D_max` (64) or overflow → Bypass + `wg.depth_bypass`. Per-depth frame bitset for pointer matching.
5. One-pass, two-pointer in-place compaction. Never parse-and-reserialize.
6. Passthrough on: signed-request headers (iterate header map for `*-Signature`), any `content-encoding`, over-size, idempotency key without post-parse fingerprint.

## Filter state machine (§7.3)
- States Idle → Buffering → Done, or Idle → Bypass. Modes OFF / OBSERVE / ENFORCE.
- Same eligibility in OBSERVE and ENFORCE: path without query + method, media type + charset, no encoding, no signature headers, CL ≤ `MAX_BODY`; absent content-type → Bypass.
- Headers with `eos`: Normalize → Done; Block evaluates the empty body after media/encoding checks.
- ENFORCE: StopIteration in headers, StopIterationAndBuffer mid-body, **return Continue exactly once at body/trailers end** (this resumes headers). Do not call `proxy_continue_stream` unless GO-14 S4/S13 require it.
- Read the actual buffer (`get_http_request_body(0, u32::MAX)`); write with `set_http_request_body(0, orig_len, new)`; replace `content-length` if present; never touch `transfer-encoding`.
- OBSERVE never pauses, buffers or modifies; decision closes at `eos`; correlation `decided | undetermined | aborted` in `on_log`/`on_done`.
- Decrement the buffered-stream gauge exactly once on every termination path, including `on_done`.

## Caps and failure (§7.4, §7.6)
- Over `MAX_BODY`, global or per-source buffered-stream caps → Bypass + counter. Never 503 by default (`REJECT_503` only via signed per-route config, Block only).
- `failure_policy: FAIL_OPEN` for all demo modes; `fail_open` (deprecated) and `FAIL_RELOAD` are not used.
- Self-expiry at `expires_at` behaves exactly like mode OFF.

## Trust (§4.3–4.5)
- Layer 1 (Kiro) is advisory; Layer 2 (controller checks 1–11) is authoritative; Layer 3 is self-expiry.
- Approver ≠ requester checked on server-set identities only. `sandbox_demo` approvals valid only for `sandbox-room-*` + catalog grafts; `auto_demo` only for A1 under the `demo` profile.
- `vm_id = wg-<module_sha256[:12]>-<slot_id>`, reused across mode transitions; only a VM-trap recovery re-push appends `-r<gen>` (§6.7). Revocation ungrafts dependents within 5 s.

## Invariants every change must keep green (§6.3)
I-1 healthy identity vs `envoy-ref` · I-2A Block containment (0 upstream bytes) · I-2B value preservation + minimal edit · I-2B-obs observe byte identity · I-2B-D parser differential · I-3 framing (never CL + TE; CL = body length) · I-4 bounded work · I-5 tier soundness · I-6 route isolation · I-7 encoding/framing matrix · I-8 self-expiry · I-9 dry-run veto · I-12 injection robustness · I-13 tier-behavior binding (Normalize never replies; behavior sentence injective) · I-14 real-backend differential · I-15 observe/enforce decision equivalence across chunkings · I-16 buffer accounting on every termination.

## When you write tests
- Property tests use the host model with random chunking and random termination (reset, timeout, abort, local reply, trap).
- Log every counterexample in `docs/PBT-COUNTEREXAMPLES.md` with the `PBT-CE-<nnn>` format (§6.9).
