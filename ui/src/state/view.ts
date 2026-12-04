/**
 * The room view: a pure fold over `schemas/sse-event.json` events (REQ-U-01). Live streaming and replay call
 * the same `applyEvents`, so they share one code path.
 *
 * The fold holds no business logic: tiers, promotion readiness, verdicts and KPIs are copied from events.
 * The only derived values are presentation (which panel to show, segment durations from event timestamps).
 */
import type { EventLabel, EventType, Kpi, Mode, SseEvent, Tier } from "../contracts";
import { bool, detailOf, int, obj, scalarPairs, sha256, strings, text, type Detail } from "./detail";

export type Phase = "start" | "incident" | "evidence" | "dry_run" | "grafted" | "retired";

const PHASE_RANK: Readonly<Record<Phase, number>> = { start: 0, incident: 1, evidence: 2, dry_run: 3, grafted: 4, retired: 5 };

export type Milestone =
  | "break"
  | "detect"
  | "plan"
  | "verify_requested"
  | "verify"
  | "dry_run_start"
  | "dry_run_end"
  | "approve"
  | "graft"
  | "retire_start"
  | "retire_flip"
  | "retire";

export interface At {
  readonly seq: number;
  readonly ts: string;
  readonly label: EventLabel;
}

export interface IncidentFeatures {
  readonly routeId: string | null;
  readonly quotedIntAt: string | null;
  readonly rateBeforePerMille: number | null;
  readonly rateNowPerMille: number | null;
  readonly requests: number | null;
  readonly sharePerMille: number | null;
}

export interface IncidentInfo {
  readonly at: At;
  /** Room break: the controller's scenario sentence. */
  readonly scenario: string | null;
  /** Typed features from the incident engine, when it detected the drift. */
  readonly features: IncidentFeatures | null;
}

export interface CertInfo {
  readonly at: At;
  readonly sha256: string | null;
}

export interface DryRunInfo {
  readonly at: At;
  readonly windowS: number | null;
  readonly requestsSeen: number | null;
  readonly wouldAct: number | null;
  readonly vetoes: number | null;
  readonly acceptedNotActed: number | null;
  readonly undetermined: number | null;
  readonly aborted: number | null;
  readonly vMin: number | null;
  readonly tMin: number | null;
  readonly ttlRemainingS: number | null;
  readonly waitingFor: readonly string[];
  readonly evidenceInvalidPerMille: number | null;
}

export interface PromotionInfo {
  readonly at: At;
  readonly sha256: string | null;
  readonly note: string | null;
}

export interface ApprovalInfo {
  readonly at: At;
  readonly phase: string | null;
  readonly approverClass: string | null;
  readonly mode: Mode | null;
}

export interface ActivationInfo {
  readonly at: At;
  readonly state: NonNullable<SseEvent["activation"]>["state"] | null;
  readonly k: number | null;
  readonly n: number | null;
  readonly mode: Mode | null;
  readonly error: string | null;
  readonly rePush: string | null;
}

export interface CanaryInfo {
  readonly at: At;
  readonly mode: Mode | null;
  readonly healthy: boolean | null;
  readonly drift: boolean | null;
  readonly nearMiss: boolean | null;
}

export type BreakerInfo = NonNullable<SseEvent["breaker"]> & { readonly at: At };

export interface RetireInfo {
  readonly at: At;
  readonly k: number | null;
  readonly of: number | null;
  readonly probe: string | null;
  readonly flippedKey: string | null;
  readonly flippedWeight: number | null;
  readonly aborted: string | null;
}

export interface EndInfo {
  readonly at: At;
  readonly kind: "retired" | "expired" | "revoked";
  readonly reason: string | null;
}

export interface UngraftInfo {
  readonly at: At;
  readonly reason: string | null;
}

export interface CheatInfo {
  readonly at: At;
  readonly status: number | null;
  readonly code: string | null;
  readonly check: number | null;
}

export type ErrorInfo =
  | {
      readonly kind: "counterexample";
      readonly at: At;
      readonly invariant: string | null;
      readonly mode: string | null;
      readonly detail: string | null;
      readonly seed: number | null;
      readonly shrunkInput: string | null;
      readonly length: number | null;
      readonly note: string | null;
    }
  | { readonly kind: "veto"; readonly at: At; readonly vetoes: number; readonly wording: string; readonly extra: readonly [string, string][] }
  | { readonly kind: "breaker"; readonly at: At; readonly reason: string | null };

export interface KpiPoint {
  readonly at: At;
  readonly tsMs: number;
  readonly kpi: Kpi;
}

export type MarkerKind =
  | "break"
  | "detect"
  | "plan"
  | "certified"
  | "counterexample"
  | "approved"
  | "active"
  | "rolled_back"
  | "veto"
  | "promotion"
  | "breaker"
  | "ungraft"
  | "flip"
  | "retired"
  | "expired"
  | "revoked"
  | "cheat";

export interface Marker {
  readonly at: At;
  readonly tsMs: number;
  readonly kind: MarkerKind;
  readonly text: string;
}

export interface TailEntry {
  readonly seq: number;
  readonly ts: string;
  readonly type: EventType;
  readonly label: EventLabel;
}

export interface RoomView {
  /** Room this view follows; `null` follows every event (e.g. a replay of a builder run). */
  readonly scopeRoom: string | null;
  readonly lastSeq: number | null;
  readonly eventCount: number;
  readonly phase: Phase;
  readonly graftId: string | null;
  readonly tier: Tier | null;
  readonly mode: Mode;
  readonly lastLabel: EventLabel | null;
  readonly milestones: Readonly<Partial<Record<Milestone, At>>>;
  readonly incident: IncidentInfo | null;
  readonly cert: CertInfo | null;
  readonly dryRun: DryRunInfo | null;
  readonly promotion: PromotionInfo | null;
  readonly veto: { readonly at: At; readonly vetoes: number } | null;
  readonly approvals: readonly ApprovalInfo[];
  readonly activation: ActivationInfo | null;
  readonly canary: CanaryInfo | null;
  readonly breaker: BreakerInfo | null;
  readonly retire: RetireInfo | null;
  readonly ungraft: UngraftInfo | null;
  readonly ended: EndInfo | null;
  readonly error: ErrorInfo | null;
  readonly kpi: KpiPoint | null;
  readonly kpiHistory: readonly KpiPoint[];
  readonly markers: readonly Marker[];
  readonly cheats: readonly CheatInfo[];
  readonly tail: readonly TailEntry[];
}

export const CAPS = { kpiHistory: 600, markers: 60, cheats: 20, tail: 50, approvals: 10 } as const;

export function initialView(scopeRoom: string | null): RoomView {
  return {
    scopeRoom,
    lastSeq: null,
    eventCount: 0,
    phase: "start",
    graftId: null,
    tier: null,
    mode: "OFF",
    lastLabel: null,
    milestones: {},
    incident: null,
    cert: null,
    dryRun: null,
    promotion: null,
    veto: null,
    approvals: [],
    activation: null,
    canary: null,
    breaker: null,
    retire: null,
    ungraft: null,
    ended: null,
    error: null,
    kpi: null,
    kpiHistory: [],
    markers: [],
    cheats: [],
    tail: [],
  };
}

type Mutable<T> = { -readonly [K in keyof T]: T[K] };
interface Draft extends Mutable<Omit<RoomView, "milestones" | "approvals" | "kpiHistory" | "markers" | "cheats" | "tail">> {
  milestones: Partial<Record<Milestone, At>>;
  approvals: ApprovalInfo[];
  kpiHistory: KpiPoint[];
  markers: Marker[];
  cheats: CheatInfo[];
  tail: TailEntry[];
}

function push<T>(arr: T[], x: T, cap: number): void {
  arr.push(x);
  if (arr.length > cap) arr.splice(0, arr.length - cap);
}

function raise(d: Draft, p: Phase): void {
  if (PHASE_RANK[p] > PHASE_RANK[d.phase]) d.phase = p;
}

function milestone(d: Draft, m: Milestone, at: At): void {
  d.milestones[m] ??= at;
}

function features(det: Detail | null): IncidentFeatures | null {
  if (!det) return null;
  const f = obj(det, "feature");
  const out: IncidentFeatures = {
    routeId: text(det, "route_id", 200),
    quotedIntAt: f ? text(f, "quoted_int_at", 200) : null,
    rateBeforePerMille: int(det, "rate_before_per_mille"),
    rateNowPerMille: int(det, "rate_now_per_mille"),
    requests: int(det, "requests"),
    sharePerMille: int(det, "share_per_mille"),
  };
  return Object.values(out).some((v) => v !== null) ? out : null;
}

/** Whether `e` belongs to the run this view follows. */
function inScope(d: Draft, e: SseEvent): boolean {
  if (d.scopeRoom !== null && e.room_session !== d.scopeRoom) {
    // Outside the room's own events, only the incident engine's public detections after this room's break.
    if (!(e.room_session === null && e.type === "incident" && d.milestones.break !== undefined)) return false;
  }
  const gid = e.graft_id ?? null;
  if (gid === null) return true;
  if (d.graftId === null) return e.type === "ir_suggested" || e.type === "certified";
  return gid === d.graftId;
}

function marker(d: Draft, at: At, kind: MarkerKind, label: string): void {
  const tsMs = Date.parse(at.ts);
  if (Number.isFinite(tsMs)) push(d.markers, { at, tsMs, kind, text: label }, CAPS.markers);
}

function apply(d: Draft, e: SseEvent): void {
  if (d.lastSeq !== null && e.seq <= d.lastSeq) return;
  d.lastSeq = e.seq;
  if (!inScope(d, e)) return;
  const at: At = { seq: e.seq, ts: e.ts, label: e.label };
  const det = detailOf(e);
  d.eventCount += 1;
  d.lastLabel = e.label;
  push(d.tail, { seq: e.seq, ts: e.ts, type: e.type, label: e.label }, CAPS.tail);
  if (e.kpi) {
    const tsMs = Date.parse(e.ts);
    const point: KpiPoint = { at, tsMs, kpi: e.kpi };
    d.kpi = point;
    if (Number.isFinite(tsMs)) push(d.kpiHistory, point, CAPS.kpiHistory);
  }
  if ((e.type === "ir_suggested" || e.type === "certified") && d.graftId === null && e.graft_id) d.graftId = e.graft_id;

  switch (e.type) {
    case "incident": {
      if (e.room_session !== null) {
        milestone(d, "break", at);
        d.incident = { at, scenario: text(det, "scenario", 300), features: d.incident?.features ?? null };
        marker(d, at, "break", "Break");
      } else {
        milestone(d, "detect", at);
        d.incident = { at, scenario: d.incident?.scenario ?? null, features: features(det) ?? d.incident?.features ?? null };
        marker(d, at, "detect", "Detect");
      }
      raise(d, "incident");
      break;
    }
    case "ir_suggested": {
      if (e.tier) d.tier = e.tier;
      milestone(d, "plan", at);
      const f = features(obj(det, "incident"));
      if (f && !d.incident?.features) d.incident = { at: d.incident?.at ?? at, scenario: d.incident?.scenario ?? null, features: f };
      marker(d, at, "plan", "Plan");
      raise(d, "incident");
      break;
    }
    case "verify_progress":
      milestone(d, "verify_requested", at);
      raise(d, "incident");
      break;
    case "certified":
      if (e.tier) d.tier = e.tier;
      d.cert = { at, sha256: sha256(det, "cert_sha256") };
      milestone(d, "verify", at);
      marker(d, at, "certified", e.label === "Recorded" ? "Certified (Recorded)" : "Certified");
      raise(d, "evidence");
      break;
    case "counterexample": {
      const ce = obj(det, "counterexample");
      d.error = {
        kind: "counterexample",
        at,
        invariant: text(det, "invariant", 40),
        mode: text(det, "mode", 20),
        detail: text(det, "detail"),
        seed: int(det, "seed"),
        shrunkInput: ce ? text(ce, "shrunk_input") : null,
        length: ce ? int(ce, "len") : null,
        note: ce ? text(ce, "note") : null,
      };
      marker(d, at, "counterexample", "Counterexample");
      raise(d, "incident");
      break;
    }
    case "approved": {
      const phase = text(det, "phase", 40);
      push(d.approvals, { at, phase, approverClass: text(det, "class", 40), mode: e.mode ?? null }, CAPS.approvals);
      if (phase === "PROMOTE_ENFORCE") {
        milestone(d, "approve", at);
        raise(d, "grafted");
        marker(d, at, "approved", "Approved (A2)");
      } else {
        raise(d, "dry_run");
        marker(d, at, "approved", "Approved (A1)");
      }
      break;
    }
    case "activation": {
      if (!e.graft_id) break; // a re-push of the pass-through slot
      const a = e.activation ?? null;
      d.activation = { at, state: a?.state ?? null, k: a?.k ?? null, n: a?.n ?? null, mode: e.mode ?? null, error: text(det, "error", 80), rePush: text(det, "re_push", 80) };
      if (a?.state === "active" && e.mode === "OBSERVE") {
        d.mode = "OBSERVE";
        milestone(d, "dry_run_start", at);
        raise(d, "dry_run");
        marker(d, at, "active", "Dry run active");
      } else if (a?.state === "active" && e.mode === "ENFORCE") {
        d.mode = "ENFORCE";
        milestone(d, "graft", at);
        raise(d, "grafted");
        marker(d, at, "active", "Enforcing");
      } else if (a?.state === "rolled_back") {
        marker(d, at, "rolled_back", "Rolled back");
      }
      break;
    }
    case "observe_tick":
      d.dryRun = {
        at,
        windowS: e.window_s ?? null,
        requestsSeen: e.requests_seen ?? null,
        wouldAct: e.would_act ?? null,
        vetoes: e.vetoes ?? null,
        acceptedNotActed: e.accepted_not_acted ?? null,
        undetermined: e.undetermined ?? null,
        aborted: e.aborted ?? null,
        vMin: e.v_min ?? null,
        tMin: e.t_min ?? null,
        ttlRemainingS: e.ttl_remaining_s ?? null,
        waitingFor: strings(det, "waiting_for"),
        evidenceInvalidPerMille: int(det, "undetermined_aborted_per_mille"),
      };
      if (d.ended === null) d.mode = "OBSERVE";
      raise(d, "dry_run");
      break;
    case "veto": {
      const vetoes = e.vetoes ?? int(det, "vetoes") ?? 0;
      d.veto = { at, vetoes };
      d.error = { kind: "veto", at, vetoes, wording: text(det, "wording", 80) ?? "Upstream disagreed", extra: scalarPairs(det, ["wording", "vetoes"]) };
      marker(d, at, "veto", `Veto (${String(vetoes)})`);
      break;
    }
    case "promotion_ready":
      d.promotion = { at, sha256: sha256(det, "promotion_record_sha256"), note: text(det, "note", 300) };
      milestone(d, "dry_run_end", at);
      marker(d, at, "promotion", "Promotion rule holds");
      break;
    case "canary":
      d.canary = { at, mode: e.mode ?? null, healthy: bool(det, "healthy"), drift: bool(det, "drift"), nearMiss: bool(det, "near_miss") };
      if (e.breaker) d.breaker = { ...e.breaker, at };
      break;
    case "breaker_trip":
      d.breaker = { ...(e.breaker ?? { state: "tripped", last_canary: "fail" }), at };
      d.error = { kind: "breaker", at, reason: e.breaker?.reason ?? null };
      marker(d, at, "breaker", "Breaker tripped");
      break;
    case "ungraft":
      d.mode = "OFF";
      d.ungraft = { at, reason: text(det, "reason", 300) };
      marker(d, at, "ungraft", "Ungraft");
      break;
    case "retire_progress": {
      const prev = d.retire;
      const flipped = text(det, "flipped", 200);
      d.retire = {
        at,
        k: int(det, "k") ?? prev?.k ?? null,
        of: int(det, "of") ?? prev?.of ?? null,
        probe: text(det, "probe", 40) ?? prev?.probe ?? null,
        flippedKey: flipped ?? prev?.flippedKey ?? null,
        flippedWeight: int(det, "weight") ?? prev?.flippedWeight ?? null,
        aborted: text(det, "aborted", 300),
      };
      milestone(d, "retire_start", at);
      if (flipped) {
        milestone(d, "retire_flip", at);
        marker(d, at, "flip", "backend-fixed weight 100");
      }
      break;
    }
    case "retired":
    case "expired":
    case "revoked":
      d.ended = { at, kind: e.type, reason: text(det, "reason", 300) };
      d.mode = "OFF";
      if (e.type === "retired") milestone(d, "retire", at);
      raise(d, "retired");
      marker(d, at, e.type, e.type === "retired" ? "Retired" : e.type === "expired" ? "Expired" : "Revoked");
      break;
    case "cheat_rejected": {
      const check = int(det, "check");
      push(d.cheats, { at, status: int(det, "status"), code: text(det, "code", 80), check }, CAPS.cheats);
      marker(d, at, "cheat", check !== null ? `Cheat rejected (check ${String(check)})` : "Cheat rejected");
      break;
    }
  }
}

/** Fold `events` (in `seq` order) into `view`. Events at or below `view.lastSeq` are ignored. */
export function applyEvents(view: RoomView, events: readonly SseEvent[]): RoomView {
  if (events.length === 0) return view;
  const d: Draft = {
    ...view,
    milestones: { ...view.milestones },
    approvals: [...view.approvals],
    kpiHistory: [...view.kpiHistory],
    markers: [...view.markers],
    cheats: [...view.cheats],
    tail: [...view.tail],
  };
  for (const e of events) apply(d, e);
  return d;
}

/** The room a replay log follows: the first room session it mentions, or `null` for a builder run. */
export function replayScope(events: readonly SseEvent[]): string | null {
  return events.find((e) => e.room_session !== null)?.room_session ?? null;
}
