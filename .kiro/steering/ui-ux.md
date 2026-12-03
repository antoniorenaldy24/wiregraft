---
inclusion: fileMatch
fileMatchPattern: "ui/**"
---

# UI and UX Rules (Operating Room)

Canonical: `SSOT-Kiroween.md` §14, §15.1–15.4, §11.4. Full detail: `.kiro/specs/ui-console/design.md`.

## Data (§14.6)
- Render **only** from the SSE event stream. Types are generated from `schemas/sse-event.json`. Live and replay use the same code path.
- No business logic in the UI: tiers, promotion readiness and KPIs come from events.

## Layout (§14.1)
- Header strip: mode chip (OFF / Dry run / Enforcing / Retired), mini timeline (Break → Detect → Plan → Verify → Dry run → Approve → Graft → Retire), two KPIs with n.
- Stage 60%: EKG of Affected vs Unaffected success with event markers.
- Context panel 40%: one panel at a time, chosen by state.
- Drawer: Probe, Try to cheat, Evidence, Catalog.
- At most 5 primary objects visible per state.

## States (§14.2)
- S0 Start (two tiles: "Run the incident", "Watch replay") · S1 Incident · S2 Evidence · S3 Dry run · S4 Grafted · S6 Retired (retire summary, `backend-fixed` active; action "Reset room") · E1 Counterexample · E2 Veto · E3 Breaker.
- Approve is enabled only when the event stream says the promotion rule holds.

## Wording (§0.3, §14.3)
- "Dry run on live traffic (nothing changed)", "Fix live traffic", "Upstream disagreed: v", "tier = Normalize (computed)".
- Byte diff caption: "2 bytes removed. Request JSON semantics unchanged; framing headers adjusted per I-3."
- Approval card title: "Approve graft: Normalize `POST /api/v1/items` (expires 24h)". Include "Dry run shows no harm, not efficacy."
- Demo approvals: "Demo approval (unauthenticated session)". TTL is static text.
- Never "proof", never a blended success %, never "5xx → 0%", never "live outage".

## KPIs (§14.4)
- Two cohorts: Affected (drift generator's client label) and Unaffected. Success = 2xx and Accepted. Show n over a 10 s window.

## Labels and accessibility (§14.3, §14.8)
- Every result carries a Live, Recorded (with original run time) or Replay badge.
- Color is never the only signal; drawer and approval buttons are keyboard operable.

## Rooms (§15.1–15.3)
- Claim room → room token cookie + 6-character pairing code shown. Idle timer resets on any `room_session` event; hard cap 30 min.
- Never display or log room tokens; pairing code is shown only in its own room.

## Time budget (§14.7)
- Detect ≤ 3 s, plan ≤ 5 s, verify ≤ 25 s (or Recorded), dry run 20 s, activate ≤ 2 s, retire ≤ 10 s. Show segment timings in the timeline.
