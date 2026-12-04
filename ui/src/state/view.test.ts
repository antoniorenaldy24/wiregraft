import fc from "fast-check";
import { describe, expect, it } from "vitest";

import type { SseEvent } from "../contracts";
import { ev, GRAFT_ID, ROOM_SESSION, sampleEvents } from "../test/fixtures";
import { modeChip, promotionRuleHolds, screenOf, timeline, type Screen } from "./selectors";
import { applyEvents, initialView, replayScope, type RoomView } from "./view";

const events = sampleEvents();
const fold = (es: readonly SseEvent[], scope: string | null = ROOM_SESSION): RoomView => applyEvents(initialView(scope), es);

function screensOf(es: readonly SseEvent[]): Screen[] {
  const out: Screen[] = [];
  let v = initialView(ROOM_SESSION);
  out.push(screenOf(v, null));
  for (const e of es) {
    v = applyEvents(v, [e]);
    const s = screenOf(v, null);
    if (out[out.length - 1] !== s) out.push(s);
  }
  return out;
}

describe("view fold over the sample run", () => {
  it("walks S0 → S1 → S2 → S3 → S4 → S6 from events alone", () => {
    expect(screensOf(events)).toEqual(["S0", "S1", "S2", "S3", "S4", "S6"]);
  });

  it("ends retired with the retire summary copied from events", () => {
    const v = fold(events);
    expect(v.phase).toBe("retired");
    expect(modeChip(v)).toBe("Retired");
    expect(v.ended).toMatchObject({ kind: "retired", reason: "upstream_fixed" });
    expect(v.retire).toMatchObject({ k: 3, of: 3, flippedKey: "wg.retire.items_post.backend_fixed", flippedWeight: 100 });
    expect(v.graftId).toBe(GRAFT_ID);
    expect(v.tier).toBe("NORMALIZE");
    expect(v.cert?.at.label).toBe("Recorded");
    expect(v.cheats).toEqual([expect.objectContaining({ status: 403, code: "TIER_MISMATCH", check: 2 })]);
    expect(v.incident?.features).toMatchObject({ quotedIntAt: "/limit", routeId: "items_post" });
  });

  it("keeps the two KPI cohorts separate and never blends them", () => {
    const v = fold(events);
    expect(v.kpi?.kpi).toEqual({ affected: { success: 0.99, n: 96 }, unaffected: { success: 0.99, n: 215 } });
    for (const p of v.kpiHistory) expect(Object.keys(p.kpi).sort()).toEqual(["affected", "unaffected"]);
  });

  it("gives the same view however live events are batched (live and replay share one fold)", () => {
    const whole = fold(events);
    fc.assert(
      fc.property(fc.array(fc.integer({ min: 1, max: events.length - 1 }), { maxLength: 8 }), (cuts) => {
        const sorted = [...new Set(cuts)].sort((a, b) => a - b);
        let v = initialView(ROOM_SESSION);
        let prev = 0;
        for (const c of [...sorted, events.length]) {
          v = applyEvents(v, events.slice(prev, c));
          prev = c;
        }
        expect(v).toEqual(whole);
      }),
      { numRuns: 200, seed: 3 },
    );
  });

  it("is idempotent: re-delivered events change nothing", () => {
    const v = fold(events);
    expect(applyEvents(v, events.slice(0, 10))).toEqual(v);
  });
});

describe("promotion gating", () => {
  const upTo = (type: SseEvent["type"]) => events.slice(0, events.findIndex((e) => e.type === type) + 1);

  it("holds only after promotion_ready, and not after the A2 approval", () => {
    expect(promotionRuleHolds(fold(upTo("observe_tick")))).toBe(false);
    const ready = fold(upTo("promotion_ready"));
    expect(promotionRuleHolds(ready)).toBe(true);
    expect(promotionRuleHolds(fold(events.slice(0, events.findIndex((e) => e.type === "approved" && e.mode === "ENFORCE") + 1)))).toBe(false);
  });

  it("does not hold after a veto or a breaker trip, even with promotion_ready", () => {
    const ready = upTo("promotion_ready");
    const last = ready[ready.length - 1]?.seq ?? 0;
    const vetoed = fold([...ready, ev("veto", { seq: last + 1, graft_id: GRAFT_ID, vetoes: 2, detail: { wording: "Upstream disagreed", vetoes: 2 } })]);
    expect(promotionRuleHolds(vetoed)).toBe(false);
    expect(screenOf(vetoed, null)).toBe("E2");
    const tripped = fold([...ready, ev("breaker_trip", { seq: last + 1, graft_id: GRAFT_ID, breaker: { state: "tripped", last_canary: "fail", reason: "healthy canary failed" } })]);
    expect(promotionRuleHolds(tripped)).toBe(false);
    expect(screenOf(tripped, null)).toBe("E3");
  });

  it("ignores a promotion_ready without a valid record hash", () => {
    const ready = upTo("promotion_ready").map((e) => (e.type === "promotion_ready" ? { ...e, detail: { promotion_record_sha256: "nope" } } : e));
    expect(promotionRuleHolds(fold(ready))).toBe(false);
  });
});

describe("error states", () => {
  it("E1 counterexample carries the shrunk input; Back returns to the underlying state", () => {
    const v = fold([
      ev("incident", { seq: 1, detail: { scenario: "simulated client drift against our test backend" } }),
      ev("counterexample", {
        seq: 2,
        detail: { error: "EVIDENCE_FAILED", invariant: "I-2B", mode: "ENFORCE", detail: "value changed", seed: 9, counterexample: { shrunk_input: '{\\"limit\\":\\"01\\"}', len: 14, note: "leading zero" } },
      }),
    ]);
    expect(screenOf(v, null)).toBe("E1");
    expect(v.error).toMatchObject({ kind: "counterexample", invariant: "I-2B", shrunkInput: '{\\"limit\\":\\"01\\"}', seed: 9 });
    expect(screenOf(v, 2)).toBe("S1");
  });
});

describe("scope", () => {
  it("ignores other rooms, public incidents before this room's break, and other grafts", () => {
    const v = fold([
      ev("incident", { seq: 1, room_session: null, detail: { route_id: "early" } }),
      ev("incident", { seq: 2, room_session: "room-2:abcd", detail: { scenario: "other room" } }),
      ev("incident", { seq: 3, detail: { scenario: "mine" } }),
      ev("certified", { seq: 4, graft_id: "g-mine", tier: "NORMALIZE", detail: { cert_sha256: "a".repeat(64) } }),
      ev("certified", { seq: 5, graft_id: "g-other", tier: "BLOCK", detail: { cert_sha256: "b".repeat(64) } }),
      ev("incident", { seq: 6, room_session: null, detail: { route_id: "items_post", feature: { quoted_int_at: "/limit" } } }),
    ]);
    expect(v.incident?.scenario).toBe("mine");
    expect(v.incident?.features?.routeId).toBe("items_post");
    expect(v.graftId).toBe("g-mine");
    expect(v.tier).toBe("NORMALIZE");
    expect(v.cert?.sha256).toBe("a".repeat(64));
  });

  it("a replay follows the first room it mentions, or every event for a builder run", () => {
    expect(replayScope(events)).toBe(ROOM_SESSION);
    expect(replayScope([ev("incident", { room_session: null })])).toBeNull();
    const builder = fold(
      [ev("incident", { seq: 1, room_session: null, detail: { route_id: "items_post" } }), ev("ir_suggested", { seq: 2, room_session: null, graft_id: "g1", tier: "NORMALIZE" })],
      null,
    );
    expect(builder.milestones.detect).toBeDefined();
    expect(builder.milestones.plan).toBeDefined();
    expect(builder.graftId).toBe("g1");
  });

  it("never renders detail strings beyond the cap", () => {
    const v = fold([ev("incident", { seq: 1, detail: { scenario: "x".repeat(10_000) } })]);
    expect(v.incident?.scenario?.length).toBeLessThan(400);
  });
});

describe("timeline", () => {
  it("shows segment timings with budgets and marks steps the sandbox skips", () => {
    const steps = timeline(fold(events));
    const by = Object.fromEntries(steps.map((s) => [s.key, s]));
    expect(by.break?.status).toBe("done");
    expect(by.detect?.status).toBe("done");
    expect(by.plan?.status).toBe("not_seen");
    expect(by.verify).toMatchObject({ status: "done", recorded: true, overBudget: false });
    expect(by.dry_run).toMatchObject({ status: "done", durationS: 21, budget: { kind: "target", s: 20 } });
    expect(by.graft).toMatchObject({ status: "done", durationS: 1, overBudget: false });
    // k = 3 probes, flip after 3 s, then the fixed 10 s healthy canary: 13 s in all, within the retire budget.
    expect(by.retire).toMatchObject({ status: "done", durationS: 13, budget: { kind: "max", s: 10 }, overBudget: false });
  });

  it("charges the retire budget up to the weighted flip, not the healthy canary after it", () => {
    const start = events.findIndex((e) => e.type === "retire_progress");
    const flip = events.findIndex((e) => e.type === "retire_progress" && e.detail != null && "flipped" in e.detail);
    expect(start).toBeGreaterThan(-1);
    expect(flip).toBeGreaterThan(start);
    const retireOf = (es: readonly SseEvent[]) => timeline(fold(es)).find((s) => s.key === "retire");
    // The same run with the flip (and everything after it) 11 s after the retire started: over budget.
    const t0 = Date.parse(events[start]?.ts ?? "");
    const late = events.map((e, i) => (i >= flip ? { ...e, ts: new Date(Math.max(Date.parse(e.ts), t0 + 11_000) + (i - flip) * 1000).toISOString().replace(".000Z", "Z") } : e));
    expect(retireOf(late)).toMatchObject({ status: "done", overBudget: true });
    // Without a flip event the whole step is charged.
    const noFlip = events.filter((_, i) => i !== flip);
    expect(retireOf(noFlip)).toMatchObject({ status: "done", durationS: 13, overBudget: true });
  });

  it("marks the next step as current while a run is in progress", () => {
    const partial = fold(events.slice(0, 4));
    const cur = timeline(partial).find((s) => s.status === "current");
    expect(cur?.key).toBe("dry_run");
    expect(timeline(initialView(null)).every((s) => s.status === "pending")).toBe(true);
  });
});
