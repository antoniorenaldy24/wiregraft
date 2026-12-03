# Administrative Record (Public)

> **WARNING: this file is public.** Never commit voucher or promo codes, private keys, tokens, passwords, enrollment proofs, student ID images, or personal contact details here. Record only dates, plan names, and yes/no confirmations. Private evidence stays outside the repository.

Source: `SSOT-Kiroween.md` §3.2, §3.4, §3.8, §4.1, §15.7.

## Builder

| Item | Value |
| --- | --- |
| Entrant type | Solo builder (one registered member) |
| Track ownership (D-04) | Solo builder owns Tracks A, B and C |

## Kiro credits (§3.2)

| Item | Value |
| --- | --- |
| Status | **Redeemed: 4,000 credits** |
| Redemption date | `2026-12-03` (03:35 WIB) |
| Kiro plan shown in the account | `Kiro Free` |
| Credit expiry (Rules) | Dec 31, 2026, 11:59 PM PT |
| Judge paths depend on credits? | No (§15.5) |

## `kiro-ops` agent account (§4.1)

| Item | Value |
| --- | --- |
| OS user | `kiro-ops` (separate from the builder's OS user) |
| Kiro account used by `kiro-ops` | Same Kiro account as the solo builder (no credentials committed) |
| Plan and quota impact | `Kiro Free` sharing the solo builder's 4,000-credit hackathon pool; shell hooks (`wg-gate`) and all judge paths consume 0 Kiro credits |
| `~kiro-ops/.kiro` root-owned, read-only | `no (pending GO-9 hardening)` |
| Egress restricted to `wg-api` only | `no (pending GO-9 hardening)` |

## Regional availability check (§3.8)

| Kiro feature | Works in builder's region? | Date checked |
| --- | --- | --- |
| Specs | Yes | `2026-12-03` |
| Hooks | Yes | `2026-12-03` |
| Steering | Yes | `2026-12-03` |
| Permissions | Pending check (IDE Settings / `ops/` workspace, GO-9) | — |
| MCP | Yes | `2026-12-03` |
| Powers | Yes | `2026-12-03` |
| Crew apps | Pending check (separate Kiro Crew surface, GO-18) | — |
| Property-based testing | Pending check (via Spec workflow, GO-15) | — |

Gaps are escalated in writing to the hackathon manager; record the date here.

## Student status (D-01, §3.4)

| Item | Value |
| --- | --- |
| Student email, LinkedIn, year and degree, school recorded in the Devpost form | `pending (eligible solo student; finalize in Devpost form before submission)` |
| Enrollment proof stored privately (not in this repo) | `yes` |
| Student box checked | `yes (planned at submission, D-01)` |

## Hosting through the judging period (§15.7)

| Item | Value |
| --- | --- |
| VPS provider and size (D-03) | `TBD (to be provisioned after core build completes; target >= 4 vCPU, 8 GB)` |
| Paid through | `TBD (will be paid past Jan 29, 2027)` |
| Uptime check configured | `no (pending VPS provisioning)` |
