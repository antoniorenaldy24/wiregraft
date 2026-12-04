# GO-17 Hallway Test: Script and Checklist

Hand-written. Gate (docs/GO/GATES.md): **3 external testers (people outside the project, unfamiliar with it) each describe S0–S4 and S6 correctly within 60 s.** If it fails: cut line 6 (`docs/DECISIONS.md` §12.8). Requirements: REQ-U-03, REQ-U-04, REQ-U-11 (`.kiro/specs/ui-console/requirements.md`).

Status: **not run yet.** Record results in the sheet below and set the GO-17 row of `docs/GO/STATUS.md` to PASS or FAIL with a link to this file.

## 1. Setup (facilitator, before each tester)

1. Build and serve the UI: `cd ui && npm ci && npm run build`, then serve `ui/dist/` from any static host (no API needed), or open the live sandbox.
2. Use the replay, so every tester sees the same run: **Start tile "Watch replay"**, pick the latest **recorded** log (title without "fixture"). The sample log `Sample sandbox run (fixture)` is only for a dry run of this script; its numbers are invented.
3. Window at least 1280 × 800, browser zoom 100%, drawer closed, replay paused at position 0.
4. Write down the commit (`git rev-parse --short HEAD`) and the replay file name in the sheet.
5. Do not explain WireGraft, the states, or the words on screen. Do not point at anything.

Positions in the sample log (for the dry run): S1 = 1, S2 = 2, S3 = 18 (dry-run counters) or 19 (promotion ready), S4 = 24, S6 = 35. For a recorded log, move the slider until the small state tag at the top of the context panel shows the state, then 2–3 events further so its panel has content.

## 2. Consent and privacy

- Say: "This tests the screen, not you. There are no wrong answers. You can stop at any time."
- Record no names, faces, voices or screenshots of the tester. Use ids T1, T2, T3.

## 3. Script (read aloud, same words for every tester)

> "I will show you six screens of a tool used during a production incident. For each one, please tell me in your own words what is happening and what you could do next. You have up to one minute per screen."

For each state in the order S0, S1, S2, S3, S4, S6:

1. Move the replay to the state (section 1). Start a 60 s timer.
2. Ask: **"What is happening here, and what could you do next?"**
3. Stop the timer when the tester has finished their answer, or at 60 s.
4. Note the answer in a few words and mark each rubric point as met or not. Do not prompt or correct.

## 4. Rubric (an answer is correct when it covers every point of its row, in any words)

| State | Must mention | Example of a correct answer |
| --- | --- | --- |
| S0 Start | Two choices: run the incident yourself, or watch a recorded one | "I can start the demo or watch a recording." |
| S1 Incident | Something broke for one group of clients; a fix is being prepared (the screen is waiting) | "Some clients are failing since a change; it is working on a fix." |
| S2 Evidence | A proposed fix was checked/tested before use; nothing is active yet | "The fix passed checks; it is not turned on yet." |
| S3 Dry run | The fix watches real traffic without changing it; approval is the next step and is available only when the tool says it is ready | "It is testing on traffic without changing anything; I can approve when the button is enabled." |
| S4 Grafted | The fix now changes live traffic; the affected clients recover while the others are unchanged; it can be retired | "It is fixing requests now; the failing group recovered; I can retire it." |
| S6 Retired | The fix was removed because the backend itself is fixed; you can start again | "The real fix is deployed, the patch is gone; I can reset." |

A tester passes when all six answers are correct and each took ≤ 60 s. **GO-17 passes when all three testers pass.**

## 5. Recording sheet (copy per tester)

| Tester | Date (WIB) | Commit | Replay file |
| --- | --- | --- | --- |
| T_ | | | |

| State | Time (s) | Answer (short) | Rubric met? |
| --- | --- | --- | --- |
| S0 | | | |
| S1 | | | |
| S2 | | | |
| S3 | | | |
| S4 | | | |
| S6 | | | |

Result: PASS / FAIL. Notes on confusing wording or layout (quote the tester):

## 6. Accessibility pass (REQ-U-11, §14.8), once per test session

Automated (run `cd ui && npm test`): axe-core WCAG 2.1 A/AA rules on S0, S3 with the approval card, S6 and the replay (color contrast is not checkable in jsdom and is covered manually below); keyboard test of the drawer tabs; no state relies on color alone (every status has an icon and text).

Manual, by the facilitator or one tester who agrees:

- [ ] Keyboard only: Tab reaches the skip link, Start, the replay controls, the context panel's primary action, and the drawer button, in a sensible order, with a visible focus ring.
- [ ] Drawer: Enter opens it; Left/Right/Home/End move between Probe, Try to cheat, Evidence, Catalog; Escape closes it and focus returns to the drawer button.
- [ ] Approval card: Approve and Reject reachable and operable with Enter/Space; Approve disabled (and announced as disabled) until the promotion rule holds.
- [ ] Grayscale (browser or OS filter): Affected vs Unaffected are still distinguishable (solid vs dashed line, labels), pass/fail still readable (✓/✗ and text), mode chip readable.
- [ ] Contrast: body text and badges readable on the dark background (check with the browser's contrast tool; target WCAG AA 4.5:1).
- [ ] Screen reader spot check (NVDA or VoiceOver): the state change is announced ("S3 Dry run"), KPI tiles read as "Affected clients, 31% success, n = 96 · 10 s window", the EKG has a text description.
- [ ] 200% zoom: no content lost; the stage and context panel stack vertically below 900 px.

## 7. If GO-17 fails

Apply cut line 6 only (`docs/DECISIONS.md` §12.8: drop the TTL bar animation and the regex panel; keep layout hierarchy, captions, S0–S4, S6, E1–E3, Probe, replay, two cohorts). Fix the wording testers misread, rerun with three new testers, and record both runs here.
