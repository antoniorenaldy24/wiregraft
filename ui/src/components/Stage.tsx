/**
 * Stage (60%): the EKG of Affected vs Unaffected success from the events' `kpi` samples, with event
 * markers (§14.1). The two cohorts differ by line style and direct labels, not only by color, and a text
 * list of markers follows the chart. During a replay the transport sits below the chart.
 */
import type { ChangeEvent } from "react";

import type { OperatingRoom } from "../app/useOperatingRoom";
import type { Speed } from "../events/replayPlayer";
import type { KpiPoint, Marker } from "../state/view";
import { T } from "../strings";
import { percent, ResultBadge } from "./common";

const W = 640;
const H = 240;
const PAD = { left: 44, right: 112, top: 18, bottom: 30 };
const MAX_SPAN_MS = 180_000;
const MIN_SPAN_MS = 10_000;

function clock(tsMs: number): string {
  return new Date(tsMs).toISOString().slice(11, 19);
}

function Ekg({ history, markers }: { readonly history: readonly KpiPoint[]; readonly markers: readonly Marker[] }) {
  const times = [...history.map((p) => p.tsMs), ...markers.map((m) => m.tsMs)];
  if (times.length === 0) return <p className="stage-empty">{T.stageEmpty}</p>;
  const tMax = Math.max(...times);
  const tMin = Math.max(Math.min(...times), tMax - MAX_SPAN_MS);
  const span = Math.max(MIN_SPAN_MS, tMax - tMin);
  const x = (t: number) => PAD.left + ((t - tMin) / span) * (W - PAD.left - PAD.right);
  const y = (s: number) => PAD.top + (1 - s) * (H - PAD.top - PAD.bottom);
  const visible = history.filter((p) => p.tsMs >= tMin);
  const line = (pick: (p: KpiPoint) => number) => visible.map((p) => `${x(p.tsMs).toFixed(1)},${y(pick(p)).toFixed(1)}`).join(" ");
  const last = visible[visible.length - 1];
  const shownMarkers = markers.filter((m) => m.tsMs >= tMin);
  return (
    <>
      <svg className="ekg" viewBox={`0 0 ${String(W)} ${String(H)}`} role="img" aria-labelledby="ekg-title ekg-desc" preserveAspectRatio="xMidYMid meet">
        <title id="ekg-title">{T.stageTitle}</title>
        <desc id="ekg-desc">
          {last
            ? `${T.affected} ${percent(last.kpi.affected.success)} (n = ${String(last.kpi.affected.n)}), ${T.unaffected} ${percent(last.kpi.unaffected.success)} (n = ${String(last.kpi.unaffected.n)}), ${T.kpiWindow}.`
            : T.stageEmpty}
        </desc>
        {[0, 0.5, 1].map((g) => (
          <g key={g} className="ekg-grid">
            <line x1={PAD.left} x2={W - PAD.right} y1={y(g)} y2={y(g)} />
            <text x={PAD.left - 6} y={y(g) + 4} textAnchor="end">
              {percent(g)}
            </text>
          </g>
        ))}
        <text className="ekg-axis" x={PAD.left} y={H - 8}>
          {clock(tMin)}
        </text>
        <text className="ekg-axis" x={W - PAD.right} y={H - 8} textAnchor="end">
          {clock(tMin + span)}
        </text>
        {shownMarkers.map((m, i) => (
          <g key={m.at.seq} className={`ekg-marker ekg-marker--${m.kind}`}>
            <line x1={x(m.tsMs)} x2={x(m.tsMs)} y1={PAD.top} y2={H - PAD.bottom} />
            <text x={x(m.tsMs)} y={PAD.top - 5} textAnchor="middle">
              {String(i + 1)}
            </text>
          </g>
        ))}
        {visible.length > 0 ? (
          <>
            <polyline className="ekg-line ekg-line--unaffected" points={line((p) => p.kpi.unaffected.success)} />
            <polyline className="ekg-line ekg-line--affected" points={line((p) => p.kpi.affected.success)} />
          </>
        ) : null}
        {last ? (
          <>
            <text className="ekg-label ekg-label--affected" x={W - PAD.right + 6} y={y(last.kpi.affected.success) + 4}>
              {`Affected ${percent(last.kpi.affected.success)}`}
            </text>
            <text className="ekg-label ekg-label--unaffected" x={W - PAD.right + 6} y={y(last.kpi.unaffected.success) + (Math.abs(last.kpi.affected.success - last.kpi.unaffected.success) < 0.08 ? 18 : 4)}>
              {`Unaffected ${percent(last.kpi.unaffected.success)}`}
            </text>
          </>
        ) : null}
      </svg>
      <p className="legend">
        <span className="legend-item">
          <span className="swatch swatch--affected" aria-hidden="true" /> {T.legendAffected}
        </span>
        <span className="legend-item">
          <span className="swatch swatch--unaffected" aria-hidden="true" /> {T.legendUnaffected}
        </span>
      </p>
      {visible.length === 0 ? <p className="stage-empty">{T.stageEmpty}</p> : null}
      {shownMarkers.length > 0 ? (
        <ol className="markers" aria-label={T.stageMarkers}>
          {shownMarkers.map((m) => (
            <li key={m.at.seq}>
              <span className="marker-time">{clock(m.tsMs)}</span> {m.text}
            </li>
          ))}
        </ol>
      ) : null}
    </>
  );
}

function ReplayControls({ or }: { readonly or: OperatingRoom }) {
  const p = or.player;
  const meta = or.page.replay;
  if (!p || !meta) return null;
  const c = or.actions.replay;
  const event = p.position > 0 ? or.page.events[p.position - 1] : undefined;
  const valueText = `${T.replayPosition(p.position, p.length)}${event ? `: ${event.type}` : ""}`;
  return (
    <div className="replay" role="group" aria-label={T.replayOf(meta.title)}>
      <p className="replay-title">
        <span aria-hidden="true">↻</span> {T.replayOf(meta.title)} · {meta.source === "fixture" ? T.replayFixture : meta.source === "recorded" ? T.replayRecorded(meta.recordedAt, meta.commit) : ""}
      </p>
      {meta.issues.length > 0 ? <p className="hint">{T.replayIssues(meta.issues.length)}</p> : null}
      <div className="replay-row">
        <button type="button" onClick={() => c.step(-1)} disabled={p.position === 0}>
          <span aria-hidden="true">◀</span> {T.replayBack}
        </button>
        <button type="button" onClick={c.toggle} aria-pressed={p.playing}>
          <span aria-hidden="true">{p.playing ? "❚❚" : "▶"}</span> {p.playing ? T.replayPause : T.replayPlay}
        </button>
        <button type="button" onClick={() => c.step(1)} disabled={p.position >= p.length}>
          {T.replayForward} <span aria-hidden="true">▶</span>
        </button>
        <label className="replay-speed">
          {T.replaySpeed}{" "}
          <select value={p.speed} onChange={(e: ChangeEvent<HTMLSelectElement>) => c.setSpeed(Number(e.target.value) as Speed)}>
            <option value={1}>1×</option>
            <option value={2}>2×</option>
            <option value={4}>4×</option>
          </select>
        </label>
        <button type="button" className="link-button" onClick={or.actions.exitReplay}>
          {T.replayExit}
        </button>
      </div>
      <label className="replay-scrub">
        <span className="sr-only">{T.replayScrub}</span>
        <input
          type="range"
          min={0}
          max={p.length}
          step={1}
          value={p.position}
          aria-valuetext={valueText}
          onChange={(e: ChangeEvent<HTMLInputElement>) => c.seek(Number(e.target.value))}
        />
      </label>
      <p className="replay-pos" aria-live="polite">
        {valueText}
      </p>
    </div>
  );
}

export function Stage({ or }: { readonly or: OperatingRoom }) {
  const v = or.page.view;
  return (
    <section className="stage" data-primary-object="stage" aria-labelledby="stage-title">
      <div className="panel-head">
        <h2 id="stage-title">{T.stageTitle}</h2>
        {v.kpi ? <ResultBadge label={v.kpi.at.label} replaying={or.replaying} /> : null}
      </div>
      {or.invalidEvents > 0 ? <p className="hint hint--error">{T.invalidEvents(or.invalidEvents)}</p> : null}
      <Ekg history={v.kpiHistory} markers={v.markers} />
      <ReplayControls or={or} />
    </section>
  );
}
