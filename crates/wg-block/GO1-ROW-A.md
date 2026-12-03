# GO-1 row A and D-11 for wg-block (task 6)

**Status: NOT RUN against the real backend.** The result for D-11 is therefore *undetermined*. Whether Block is shown
labeled "our test backend", labeled "real backend", or omitted from the video is the builder's decision (tasks.md).
Nothing in this repository claims a GO-1 row A pass.

## What was checked, and what that does and does not show
`tests/oracle_and_hygiene.rs` is a model-level check of I-14(c): `json_syntax_error` and `invalid_utf8` fire only on
bodies that a standard parser (`serde_json`) also rejects, and well-formed documents never fire. That shows the trigger
has no false positives against a standard JSON parser. It does not show that the pinned backend *crashes or rejects*
the poison input, which is what row A needs, and it says nothing about D-02 (which backend is pinned).

## Procedure for the real run (needs Docker, the pinned backend image and the Envoy spike stack)
1. Pick the poison input: a syntactically invalid body that the pinned backend crashes on (row A, not just a 400).
2. Baseline, graft off: send it straight to the backend. Record the crash or rejection and the backend log line (I-14(c)).
3. Render `wg-block` config with `config_json`-style plugin configuration: `mode: ENFORCE`, an A1 `json_syntax_error` IR for
   the route, and put `wg-block.wasm` in the ECDS slot (`target\wasm-artifacts\wg-block.wasm`, built by
   `scripts\build-wasm.ps1`).
4. Send the same input through Envoy. Expect `400` with `content-type: application/problem+json`, `x-wiregraft-action: block`
   and `x-wiregraft-local: 1` (added by the HCM local reply config), and **0 bytes** at the backend socket (I-2A).
5. Send healthy traffic and compare with `envoy-ref` (I-1). Run OBSERVE first: `wg.would_act` rises, no reply is sent.
6. Write the outcome to `docs/GO/STATUS.md` (row A pass or fail) and decide the D-11 labeling.

The `wg-block` module itself has not been run in Envoy either; the raw-ABI dispatcher and `proxy_send_local_response`
signature come from the SDK source and are unverified there (`[VERIFY-BUILD]`, GO-14).
