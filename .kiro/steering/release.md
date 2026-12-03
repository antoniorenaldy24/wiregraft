---
inclusion: manual
---

# Release Checklist (invoke with `#release`)

Canonical: `SSOT-Kiroween.md` §0.4, §3, §12.6, §16. Full detail: `docs/SUBMISSION-PLAYBOOK.md`, `docs/GO/STATUS.md`.

## Times (WIB)
- GO reruns Fri 09:00–12:00 · recording Fri 12:00–15:00 on local `make demo` · **freeze Fri 18:00** · submit target Fri 23:00 · **hard deadline Sat Dec 5, 05:00** (= Fri Dec 4, 2:00 PM PT).

## At freeze (§0.4)
1. Mark every GO-Gate PASS or FAIL in `docs/GO/STATUS.md` with evidence links.
2. For each FAIL: remove the claims in its "If it fails" column (§12.6) from README, UI, video, write-up, Devpost; add a README "Known limitations" entry (Appendix D.4 template).
3. If GO-2, GO-3, GO-5 or GO-10a failed: sandbox and video use the labeled REPLAY of the last good run.
4. Submission proceeds regardless.

## Kiroween compliance (§3.1, §3.3)
- [ ] Public repo, Apache-2.0 `LICENSE` unmodified, license badge visible in About.
- [ ] `/.kiro` at repo root and not ignored (`check-kiro-dir` green).
- [ ] All three repos on the same GitHub account; genesis commits in Oct 30 – Dec 4, 2026.
- [ ] Video < 3 min, public on YouTube, no third-party trademarks or unlicensed music; captions burned in.
- [ ] Write-up covers Kiro usage incl. PBT questions, with a real `PBT-CE` entry (organic preferred; seeded labeled).
- [ ] `THIRD_PARTY.md` lists all reused OSS with SPDX IDs, incl. vendored crates.
- [ ] Every judge path needs 0 Kiro credits and works until Jan 29, 2027, 1:00 PM PT (§15.5, §15.7).
- [ ] Crew repo link (if GO-18 passed); Crew created in period.
- [ ] Student box only if D-01 passed for the solo builder (student email, LinkedIn, year and degree, school; enrollment proof stored privately, never committed).
- [ ] Blog states it was written for Kiroween 2026; social post starts with `#KiroweenHackathon26`.
- [ ] `docs/rules-checklist.md`: each flag `true` only with an evidence link.

## Claims sweep (§0.3)
- [ ] grep README, write-up, Devpost, UI strings for forbidden wording (proof/proven, stock Envoy, physically cannot, live outage, success %).
- [ ] "Zero restarts" only if GO-3 passed; "real OSS backend" only if GO-1 passed; "portable" only if GO-7 passed.
- [ ] Every number shown has n, hardware and commit (§13).

## Devpost page (§16.7)
- Cover = byte-diff frame; video first; gallery order S4, approval card, Refuse 403, `.kiro` tree, PBT-CE card; testing instructions ≤ 8 lines (Appendix D.3).
