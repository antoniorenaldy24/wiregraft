/**
 * Presentation selectors over a `RoomView`: which state (§14.2) to show, the mode chip, the mini timeline
 * with segment timings (§14.7), and whether the event stream says the promotion rule holds.
 */
import type { EventLabel } from "../contracts";
import type { At, Milestone, RoomView } from "./view";

export type Screen = "S0" | "S1" | "S2" | "S3" | "S4" | "S6" | "E1" | "E2" | "E3";

/** The state to render. `dismissedErrorSeq` is the error the user acknowledged with "Back". */
export function screenOf(v: RoomView, dismissedErrorSeq: number | null): Screen {
  if (v.error && v.error.at.seq !== dismissedErrorSeq) {
    return v.error.kind === "counterexample" ? "E1" : v.error.kind === "veto" ? "E2" : "E3";
  }
  switch (v.phase) {
    case "start":
      return "S0";
    case "incident":
      return "S1";
    case "evidence":
      return "S2";
    case "dry_run":
      return "S3";
    case "grafted":
      return "S4";
    case "retired":
      return "S6";
  }
}

/**
 * The promotion rule holds when the controller said so (`promotion_ready` for this graft) and nothing the
 * stream reported since contradicts it: no veto, no breaker trip, still in the dry run, no A2 yet.
 * The UI never evaluates the rule's thresholds itself.
 */
export function promotionRuleHolds(v: RoomView): boolean {
  return (
    v.promotion !== null &&
    v.promotion.sha256 !== null &&
    v.veto === null &&
    v.breaker?.state !== "tripped" &&
    v.phase === "dry_run" &&
    v.mode === "OBSERVE" &&
    v.ended === null &&
    !v.approvals.some((a) => a.phase === "PROMOTE_ENFORCE")
  );
}

export type ModeChip = "OFF" | "Dry run" | "Enforcing" | "Retired";

export function modeChip(v: RoomView): ModeChip {
  if (v.ended?.kind === "retired") return "Retired";
  if (v.mode === "OBSERVE") return "Dry run";
  if (v.mode === "ENFORCE") return "Enforcing";
  return "OFF";
}

export type StepKey = "break" | "detect" | "plan" | "verify" | "dry_run" | "approve" | "graft" | "retire";
export type StepStatus = "done" | "current" | "pending" | "not_seen";

export interface TimelineStep {
  readonly key: StepKey;
  readonly status: StepStatus;
  /** Whole seconds between the step's start and end events (event `ts` has 1 s resolution). */
  readonly durationS: number | null;
  readonly budget: { readonly kind: "max" | "target"; readonly s: number } | null;
  readonly overBudget: boolean;
  /** The step used a Recorded result (a cached certificate) instead of a live run. */
  readonly recorded: boolean;
}

interface StepDef {
  readonly key: StepKey;
  readonly end: Milestone;
  readonly start: readonly Milestone[];
  readonly budget: TimelineStep["budget"];
  /** Where the budgeted part ends, if not at `end` (falls back to `end` when the stream never reached it). */
  readonly budgetEnd?: Milestone;
}

// §14.7: detect ≤ 3 s, plan ≤ 5 s, verify ≤ 25 s (or Recorded), dry run 20 s, activate ≤ 2 s, retire ≤ 10 s.
// Human approval time is excluded from the budget. Retire: the budget covers the probes up to the weighted
// flip; the healthy canary that §8.8 runs after the flip lasts 10 s by itself (k = 3 probes + 10 s ≈ 13 s in a
// normal run), so it is excluded like approval time. The step still shows the whole duration.
const STEPS: readonly StepDef[] = [
  { key: "break", end: "break", start: [], budget: null },
  { key: "detect", end: "detect", start: ["break"], budget: { kind: "max", s: 3 } },
  { key: "plan", end: "plan", start: ["detect"], budget: { kind: "max", s: 5 } },
  { key: "verify", end: "verify", start: ["verify_requested", "plan"], budget: { kind: "max", s: 25 } },
  { key: "dry_run", end: "dry_run_end", start: ["dry_run_start"], budget: { kind: "target", s: 20 } },
  { key: "approve", end: "approve", start: ["dry_run_end"], budget: null },
  { key: "graft", end: "graft", start: ["approve"], budget: { kind: "max", s: 2 } },
  { key: "retire", end: "retire", start: ["retire_start"], budget: { kind: "max", s: 10 }, budgetEnd: "retire_flip" },
];

function seconds(a: At | undefined, b: At | undefined): number | null {
  if (!a || !b) return null;
  const d = Date.parse(b.ts) - Date.parse(a.ts);
  return Number.isFinite(d) && d >= 0 ? Math.round(d / 1000) : null;
}

export function timeline(v: RoomView): TimelineStep[] {
  const m = v.milestones;
  const done = STEPS.map((s) => m[s.end] !== undefined);
  const lastDone = done.lastIndexOf(true);
  const running = v.phase !== "start" && v.ended === null;
  return STEPS.map((s, i) => {
    const start = s.start.map((k) => m[k]).find((x) => x !== undefined);
    const end = m[s.end];
    const durationS = seconds(start, end);
    const budgetedS = seconds(start, (s.budgetEnd ? m[s.budgetEnd] : undefined) ?? end);
    const recorded = s.key === "verify" && v.cert?.at.label === "Recorded";
    let status: StepStatus;
    if (done[i]) status = "done";
    else if (i < lastDone) status = "not_seen";
    else if (i === lastDone + 1 && running) status = "current";
    else status = "pending";
    const overBudget = !recorded && s.budget?.kind === "max" && budgetedS !== null && budgetedS > s.budget.s;
    return { key: s.key, status, durationS, budget: s.budget, overBudget, recorded };
  });
}

/**
 * The Envoy cartridge highlight of the V3 layout (handoff rules 1–4), chosen from the shown state only:
 * S1–S2 and E1/E3 blocked (red), S3 and E2 observe (amber, dashed), S4 passed (green), S6 retired (teal),
 * and blocked while the page shows a Layer 2 rejection the user just asked for. S0 has no graft (neutral).
 */
export type EnvoyStatus = "idle" | "blocked" | "observe" | "passed" | "retired";

export function envoyStatus(screen: Screen, showingLayer2Rejection: boolean): EnvoyStatus {
  if (showingLayer2Rejection) return "blocked";
  switch (screen) {
    case "S0":
      return "idle";
    case "S1":
    case "S2":
    case "E1":
    case "E3":
      return "blocked";
    case "S3":
    case "E2":
      return "observe";
    case "S4":
      return "passed";
    case "S6":
      return "retired";
  }
}

export type BandKind = "incident" | "dry_run" | "enforce" | "retired";

export interface PhaseBand {
  readonly kind: BandKind;
  readonly startMs: number;
  /** `null`: the phase is still open at the latest event. */
  readonly endMs: number | null;
}

function ms(at: At | null | undefined): number | null {
  if (!at) return null;
  const t = Date.parse(at.ts);
  return Number.isFinite(t) ? t : null;
}

function firstOf(...xs: (number | null)[]): number | null {
  return xs.find((x) => x !== null) ?? null;
}

/** Phases of the run on the waveform's time axis, from the milestones the event stream reported. */
export function phaseBands(v: RoomView): PhaseBand[] {
  const m = v.milestones;
  const endedMs = ms(v.ended?.at);
  const ungraftMs = ms(v.ungraft?.at);
  const dryMs = ms(m.dry_run_start);
  const graftMs = ms(m.graft);
  const out: PhaseBand[] = [];
  const incidentMs = firstOf(ms(m.break), ms(m.detect));
  if (incidentMs !== null) out.push({ kind: "incident", startMs: incidentMs, endMs: firstOf(dryMs, graftMs, endedMs) });
  if (dryMs !== null) out.push({ kind: "dry_run", startMs: dryMs, endMs: firstOf(graftMs, ungraftMs, endedMs) });
  if (graftMs !== null) out.push({ kind: "enforce", startMs: graftMs, endMs: firstOf(ungraftMs, endedMs) });
  const retiredMs = firstOf(ungraftMs, endedMs);
  if (v.ended && retiredMs !== null) out.push({ kind: "retired", startMs: retiredMs, endMs: null });
  return out.filter((b) => b.endMs === null || b.endMs >= b.startMs);
}

/** The badge for a shown result: replay shows everything as Replay and keeps the original label. */
export function resultLabel(label: EventLabel | null, replay: boolean): { readonly badge: EventLabel; readonly original: EventLabel | null } {
  if (replay) return { badge: "Replay", original: label === "Replay" ? null : label };
  return { badge: label ?? "Live", original: null };
}
