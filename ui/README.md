# WireGraft Operating Room (`ui/`)

The judge- and operator-facing UI of WireGraft. Spec: `.kiro/specs/ui-console/` (requirements REQ-U-01…11, design §11.4, §14, §15). It renders **only** from the wg-api event stream (`schemas/sse-event.json`); a replay is the same events read from a static JSON Lines file, folded by the same code.

## Run

```sh
cd ui
npm ci
npm run dev                                   # replay works without any API
WG_API_PROXY=http://127.0.0.1:8080 npm run dev  # also proxy a local wg-api on the same origin
```

| Script | What it does |
| --- | --- |
| `npm run gen` / `gen:check` | Generate `src/generated/*.ts` types from `../schemas/*.json` (json-schema-to-typescript) / fail if stale |
| `npm test` | Unit, property and component tests (Vitest, jsdom, Testing Library, fast-check, axe-core) |
| `npm run typecheck` | `tsc` on the app, tests and Vite config |
| `npm run lint` | ESLint (type-aware, React, jsx-a11y, security rules) + `scripts/vocab-lint.mjs` (§0.3 wording) |
| `npm run build` | Production bundle in `dist/` (relative asset paths, CSP meta tag, `replay/` copied) |
| `npm run replay:publish -- <log.jsonl> --title "…" [--recorded-at …] [--commit …] [--cert <envelope.json>]…` | Validate a recorded event log and publish it as a static replay |

## Layout and states

Header strip (mode chip, mini timeline with segment timings and §14.7 budgets, Affected and Unaffected KPI tiles with n over the 10 s window, room box) · stage 60% (EKG of the two cohorts from the events' `kpi`, event markers, replay transport) · context panel 40% (one panel per state) · drawer (Probe, Try to cheat, Evidence, Catalog). Each state shows those four regions plus one primary action, so at most five primary objects (tested for every replay position).

States come from `src/state/view.ts` (a pure fold) and `src/state/selectors.ts`: S0 Start, S1 Incident, S2 Evidence, S3 Dry run, S4 Grafted, S6 Retired, E1 Counterexample, E2 Veto, E3 Breaker. Approve is enabled only after `promotion_ready` for the followed graft, with no later veto, breaker trip or A2.

## Contract with wg-api (`crates/wg-controller/src/api.rs`)

The UI must be served from the same origin as wg-api (the reverse proxy): wg-api sends no CORS headers and the CSP allows `connect-src 'self'` only.

| Use | Request | Notes |
| --- | --- | --- |
| Sandbox reachable? | `GET /healthz` → `ok` | Otherwise the Run tile is disabled and the replay is offered |
| Claim a room | `POST /api/v1/sandbox/rooms` (no auth, no body) → `{room_session, pairing_code, audience, room_token}` | 409 `ROOM_BUSY`, 429 one room per IP, 403 no sandbox |
| Event stream | `GET /api/v1/events`, `Authorization: Bearer <room_token>`, `Last-Event-ID: <seq>` | Fetch-based SSE reader (EventSource cannot send the header); validated per event; reconnects with backoff; wg-api closes streams after 10 min |
| Start the incident | `POST /api/v1/sandbox/{room-N}/break` → 202 | The catalog graft enters the dry run with the demo's automatic A1 |
| Probe | `POST /api/v1/sandbox/{room-N}/probe` → `{graft_id, mode, healthy, drift, near_miss}` | See known gaps |
| Try to cheat | `POST /api/v1/sandbox/{room-N}/cheat` → the real Layer 2 rejection `{error, status, check, detail}` | Shown as status, code and check number |
| Retire | `POST /api/v1/sandbox/{room-N}/retire` → 202 | |
| Approve (A2) | `POST /api/v1/approvals`, `Authorization: Bearer`, `x-wg-demo-session: <id>` | `sandbox_demo` approval per `schemas/approval.json`, `approver_id` = the header value, bound to `cert_sha256`, the certificate's `plugin_config_sha256.ENFORCE` and `promotion_record_sha256`; validated before sending |
| Evidence | `GET /api/v1/certs/{sha256}`, `GET /api/v1/grafts/{graft_id}` | DSSE payload decoded, SHA-256 checked against the requested hash, payload validated against `#/$defs/*` |

## Security

- No `dangerouslySetInnerHTML`, `innerHTML`, `eval`, `new Function`, `localStorage`, `sessionStorage`, cookies or `console` (ESLint errors). Server strings are rendered as text and length-capped.
- The room token lives in a private class field of `WgApiClient` only: never rendered, logged, persisted or put in a URL; dropped on leave, idle timeout, 30-minute cap or a 401. The pairing code is shown only in the room that claimed it.
- Every event, replay line, envelope and outgoing approval is validated against the canonical schemas by `src/contracts/validator.ts`, an interpreter of the schema files that refuses unknown keywords (fail-closed) and agrees with Ajv on generated inputs (differential test).
- Probe input: a JSON object of at most 16 KiB. Replay files: at most 8 MiB, 50 000 lines, 256 KiB per line; manifest file names are restricted to `[A-Za-z0-9._-]+.jsonl`.
- Production CSP: `default-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'` (meta tag; set the same as an HTTP header on the reverse proxy, plus `frame-ancestors 'none'`).

## Static replay hosting (REQ-U-09, task 10)

`npm run build` produces a self-contained `dist/` with relative asset paths and `dist/replay/` (manifest, logs, optional `certs/<sha256>.json`). Serve it from any static host (GitHub Pages, object storage, `make demo`): the "Watch replay" tile needs no API. When `/healthz` is not reachable, the Run tile is disabled with an explanation and the replay stays available.

`public/replay/sample-sandbox-run.jsonl` is a **hand-written fixture** (`scripts/make-sample-replay.mjs`; placeholder hashes, invented KPI numbers). The manifest marks it `fixture` and the UI says "Sample event log for UI development; not a recorded run." Publish a recorded run with `npm run replay:publish` before using a replay in the video or for judges.

## Known gaps and [VERIFY-BUILD] items

1. **Probe body is not sent.** wg-api's `/probe` takes no body and runs the controller's canary trio; it returns verdicts, not upstream bytes. The editor (pre-filled `{"limit":"25"}`) validates input, and the panel says the body is not forwarded. Showing `envoy-graft` vs `envoy-ref` bytes (REQ-U-06) needs a wg-api change [VERIFY-BUILD].
2. **Room token transport.** §15.2 says HttpOnly cookie; wg-api returns the token in the JSON body and reads it from `Authorization: Bearer`. The UI follows wg-api and keeps it in memory, so a page reload loses the room; with one room per IP and a 15-minute token TTL, a new claim answers 429 until the old token expires.
3. **KPI source.** The controller emits `kpi` on `observe_tick` and `canary` events (`crates/wg-controller/src/kpi.rs`) from Envoy's virtual-cluster stats: success is upstream 2xx over requests, per cohort, over 10 s. The "Accepted" (success-schema) half of the definition is not applied by that source, and a sample is sent only when both cohorts saw requests [VERIFY-BUILD: GO-16]. In ENFORCE the tiles update with each canary trio (every 5 s).
4. **No `counterexample` event emitter yet** in the controller; E1 is shown from logs that contain one.
5. **Timers differ from §15.1 in the backend defaults**: wg-api room tokens live 15 minutes and the controller's room idle default is 15 minutes. The UI enforces 10 minutes idle and the 30-minute cap; the token expiry ends the session earlier.
6. **Ledger tail** is not exposed by the public API (only `d1/status`); the Evidence tab shows the event log tail and says so. The S6 "ledger RETIRED" line reports the controller's `retired` event.
7. **Veto events carry no typed features** of the vetoed requests; E2 shows any extra scalar fields of the event's `detail`, or says there are none.
8. **S1 "Plan" and S2 "Start dry run"** have no sandbox endpoint (planning is D1-only; the sandbox A1 is automatic). They are shown disabled with the reason.
9. Segment timings use event `ts`, which the controller writes with 1-second resolution.
10. Signatures of DSSE envelopes are not checked in the browser (no keys there); Layer 2 checks them.
