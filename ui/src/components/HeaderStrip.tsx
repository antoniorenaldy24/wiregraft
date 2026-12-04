/**
 * Header strip (§14.1): mode chip, mini timeline with segment timings (§14.7), the two KPIs with n (§14.4),
 * the result label, and the room (pairing code, idle timer, 30-minute cap, stream state).
 */
import type { OperatingRoom } from "../app/useOperatingRoom";
import type { Kpi } from "../contracts";
import { deadlines, formatRemaining } from "../room/session";
import { modeChip, timeline, type ModeChip, type TimelineStep } from "../state/selectors";
import type { KpiPoint } from "../state/view";
import { MODE_NAME, STEP_NAME, T } from "../strings";
import { percent, ResultBadge } from "./common";

const MODE_ICON: Readonly<Record<ModeChip, string>> = { OFF: "○", "Dry run": "◐", Enforcing: "●", Retired: "✓" };
const STEP_ICON: Readonly<Record<TimelineStep["status"], string>> = { done: "✓", current: "▶", pending: "○", not_seen: "–" };

function stepText(s: TimelineStep): string {
  if (s.status === "not_seen") return T.stepNotSeen;
  if (s.status === "pending") return T.stepPending;
  if (s.recorded) return T.stepRecorded;
  if (s.status === "current") return T.stepCurrent;
  return s.durationS !== null ? T.seconds(s.durationS) : T.stepDone;
}

function budgetText(s: TimelineStep): string {
  if (s.key === "approve") return T.stepHuman;
  if (!s.budget) return "";
  if (s.key === "retire" && s.budget.kind === "max") return T.budgetRetire(s.budget.s);
  return s.budget.kind === "max" ? T.budgetMax(s.budget.s) : T.budgetTarget(s.budget.s);
}

function MiniTimeline({ steps }: { readonly steps: readonly TimelineStep[] }) {
  return (
    <ol className="timeline" aria-label={T.timelineLabel}>
      {steps.map((s) => {
        const budget = budgetText(s);
        return (
          <li key={s.key} className={`step step--${s.status}${s.overBudget ? " step--over" : ""}`} aria-current={s.status === "current" ? "step" : undefined}>
            <span className="step-name">
              <span aria-hidden="true">{STEP_ICON[s.status]}</span> {STEP_NAME[s.key]}
            </span>
            <span className="step-time">{stepText(s)}</span>
            {s.overBudget ? (
              <span className="step-over">
                <span aria-hidden="true">⚠</span> {T.overBudget}
              </span>
            ) : null}
            {budget ? <span className="sr-only">, {budget}</span> : null}
          </li>
        );
      })}
    </ol>
  );
}

function trend(history: readonly KpiPoint[], pick: (k: Kpi) => number): "rising" | "falling" | "steady" | null {
  if (history.length < 2) return null;
  const a = history[history.length - 2];
  const b = history[history.length - 1];
  if (!a || !b) return null;
  const d = (pick(b.kpi) - pick(a.kpi)) * 100;
  return d > 0.5 ? "rising" : d < -0.5 ? "falling" : "steady";
}

const TREND_ICON = { rising: "▲", falling: "▼", steady: "■" } as const;

function KpiTile({ cohort, point, history, replaying }: { readonly cohort: "affected" | "unaffected"; readonly point: KpiPoint | null; readonly history: readonly KpiPoint[]; readonly replaying: boolean }) {
  const name = cohort === "affected" ? T.affected : T.unaffected;
  const k = point?.kpi[cohort] ?? null;
  const t = trend(history, (x) => x[cohort].success);
  const id = `kpi-${cohort}`;
  return (
    <section className={`kpi kpi--${cohort}`} aria-labelledby={id} data-testid={id}>
      <h2 id={id} className="kpi-name">
        <span className={`swatch swatch--${cohort}`} aria-hidden="true" /> {name}
      </h2>
      <p className="kpi-value">{k && k.n > 0 ? `${percent(k.success)} success` : T.kpiNoData}</p>
      <p className="kpi-n">
        n = {k ? String(k.n) : "0"} · {T.kpiWindow}
        {t ? (
          <span className="kpi-trend">
            {" "}
            · <span aria-hidden="true">{TREND_ICON[t]}</span> {t}
          </span>
        ) : null}
      </p>
      {point ? <ResultBadge label={point.at.label} replaying={replaying} /> : null}
    </section>
  );
}

function RoomBox({ or }: { readonly or: OperatingRoom }) {
  const r = or.room;
  if (or.replaying || !r) return null;
  const d = deadlines(r, or.now);
  const s = or.stream;
  return (
    <section className="room" aria-label={T.room}>
      <p className="room-line">
        {T.room} <strong>{r.info.roomId}</strong>
      </p>
      <p className="room-line">
        {T.pairingCode}{" "}
        <strong className="pairing" aria-describedby="pairing-help">
          {r.info.pairingCode}
        </strong>
      </p>
      <p id="pairing-help" className="sr-only">
        {T.pairingHelp}
      </p>
      <p className="room-line">
        {T.idleTimeout} {formatRemaining(d.idleRemainingMs)} · {T.sessionCap} {formatRemaining(d.capRemainingMs)}
      </p>
      {s ? (
        <p className={`room-line stream stream--${s.state}`}>
          <span aria-hidden="true">{s.state === "open" ? "●" : s.state === "stopped" ? "✗" : "↻"}</span> {T.streamState[s.state]}
          {s.state === "reconnecting" && s.attempt > 0 ? ` (attempt ${String(s.attempt)})` : ""}
        </p>
      ) : null}
      <button type="button" className="link-button" onClick={or.actions.leave}>
        {T.leaveRoom}
      </button>
    </section>
  );
}

export function HeaderStrip({ or }: { readonly or: OperatingRoom }) {
  const v = or.page.view;
  const chip = modeChip(v);
  return (
    <header className="header" data-primary-object="header-strip">
      <div className="brand">
        <h1>{T.appTitle}</h1>
        {or.replaying ? (
          <p className="replay-banner" data-testid="replay-banner">
            <span aria-hidden="true">↻</span> {T.replayBanner}
          </p>
        ) : null}
      </div>
      <p className={`mode-chip mode-chip--${chip.replace(" ", "-").toLowerCase()}`} data-testid="mode-chip">
        <span className="sr-only">{T.modeLabel}: </span>
        <span aria-hidden="true">{MODE_ICON[chip]}</span> {MODE_NAME[chip]}
      </p>
      <MiniTimeline steps={timeline(v)} />
      {v.lastLabel ? <ResultBadge label={v.lastLabel} replaying={or.replaying} /> : null}
      <div className="kpis" title={T.kpiDefinition}>
        <KpiTile cohort="affected" point={v.kpi} history={v.kpiHistory} replaying={or.replaying} />
        <KpiTile cohort="unaffected" point={v.kpi} history={v.kpiHistory} replaying={or.replaying} />
      </div>
      <RoomBox or={or} />
    </header>
  );
}
