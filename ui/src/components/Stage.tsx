/**
 * Stage (§14.1, V3 left column): the Envoy cartridge and the waveform, the EKG of Affected vs Unaffected
 * success from the events' `kpi` samples with phase bands and event markers. The two cohorts differ by line
 * style and labels, not only by color; the markers also appear as an event tape and a text list. During a
 * replay the transport (scrubbing) sits below the chart.
 */
import { useId, type ChangeEvent } from "react";

import type { ApiError } from "../api/client";
import type { Evidence } from "../app/useEvidence";
import type { OperatingRoom } from "../app/useOperatingRoom";
import type { Speed } from "../events/replayPlayer";
import { phaseBands, promotionRuleHolds, timeline, type BandKind, type EnvoyStatus, type Screen } from "../state/selectors";
import type { KpiPoint, Marker, MarkerKind, RoomView } from "../state/view";
import { T, WAVE_TITLE } from "../strings";
import { Cartridge } from "./Cartridge";
import { clock, percent, ResultBadge } from "./common";

const W = 808;
const H = 244;
const PAD = { left: 46, right: 18, top: 30, bottom: 26 };
const MAX_SPAN_MS = 180_000;
const MIN_SPAN_MS = 10_000;

type Tone = "ok" | "warn" | "danger" | "info";
const MARKER_TONE: Readonly<Record<MarkerKind, Tone>> = {
  break: "danger",
  detect: "danger",
  plan: "info",
  certified: "info",
  counterexample: "danger",
  approved: "info",
  active: "ok",
  rolled_back: "danger",
  veto: "warn",
  promotion: "warn",
  breaker: "danger",
  ungraft: "info",
  flip: "ok",
  retired: "ok",
  expired: "info",
  revoked: "danger",
  cheat: "danger",
};
const TONE_ICON: Readonly<Record<Tone, string>> = { ok: "✓", warn: "⚠", danger: "⊘", info: "●" };
const BAND_LABEL: Readonly<Record<BandKind, string>> = { incident: T.bandIncident, dry_run: T.bandDryRun, enforce: T.bandEnforce, retired: T.bandRetired };

function Ekg({ v, gradId }: { readonly v: RoomView; readonly gradId: string }) {
  const history = v.kpiHistory;
  const markers = v.markers;
  const times = [...history.map((p) => p.tsMs), ...markers.map((m) => m.tsMs)];
  if (times.length === 0) return <p className="stage-empty">{T.stageEmpty}</p>;
  const tMax = Math.max(...times);
  const tMin = Math.max(Math.min(...times), tMax - MAX_SPAN_MS);
  const span = Math.max(MIN_SPAN_MS, tMax - tMin);
  const tEnd = tMin + span;
  const plotW = W - PAD.left - PAD.right;
  const x = (t: number) => PAD.left + ((t - tMin) / span) * plotW;
  const y = (s: number) => PAD.top + (1 - s) * (H - PAD.top - PAD.bottom);
  const visible = history.filter((p) => p.tsMs >= tMin);
  const line = (pick: (p: KpiPoint) => number) => visible.map((p, i) => `${i === 0 ? "M" : "L"}${x(p.tsMs).toFixed(1)} ${y(pick(p)).toFixed(1)}`).join(" ");
  const first = visible[0];
  const last = visible[visible.length - 1];
  const area = first && last && visible.length > 1 ? `${line((p) => p.kpi.affected.success)} L${x(last.tsMs).toFixed(1)} ${y(0).toFixed(1)} L${x(first.tsMs).toFixed(1)} ${y(0).toFixed(1)} Z` : null;
  const shownMarkers = markers.filter((m) => m.tsMs >= tMin);
  const bands = phaseBands(v)
    .map((b) => ({ kind: b.kind, x1: x(Math.max(b.startMs, tMin)), x2: x(Math.min(b.endMs ?? tEnd, tEnd)) }))
    .filter((b) => b.x2 > b.x1);
  return (
    <svg className="ekg" viewBox={`0 0 ${String(W)} ${String(H)}`} role="img" aria-labelledby="ekg-title ekg-desc" preserveAspectRatio="xMidYMid meet">
      <title id="ekg-title">{T.stageTitle}</title>
      <desc id="ekg-desc">
        {last
          ? `${T.affected} ${percent(last.kpi.affected.success)} (n = ${String(last.kpi.affected.n)}), ${T.unaffected} ${percent(last.kpi.unaffected.success)} (n = ${String(last.kpi.unaffected.n)}), ${T.kpiWindow}.`
          : T.stageEmpty}
      </desc>
      <defs>
        <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" className="ekg-stop ekg-stop--top" />
          <stop offset="1" className="ekg-stop ekg-stop--bottom" />
        </linearGradient>
      </defs>
      <rect className="ekg-plot" x={PAD.left} y={PAD.top} width={plotW} height={H - PAD.top - PAD.bottom} rx={4} />
      {bands.map((b) => (
        <g key={b.kind} className={`ekg-band ekg-band--${b.kind}`}>
          <rect x={b.x1} y={PAD.top} width={b.x2 - b.x1} height={H - PAD.top - PAD.bottom} />
          {b.x2 - b.x1 > 90 ? (
            <text x={b.x1 + 8} y={PAD.top - 10}>
              {BAND_LABEL[b.kind].toUpperCase()}
            </text>
          ) : null}
        </g>
      ))}
      {[0, 0.5, 1].map((g) => (
        <g key={g} className="ekg-grid">
          <line x1={PAD.left} x2={W - PAD.right} y1={y(g)} y2={y(g)} />
          <text x={PAD.left - 8} y={y(g) + 4} textAnchor="end">
            {percent(g)}
          </text>
        </g>
      ))}
      <text className="ekg-axis" x={PAD.left} y={H - 3}>
        {clock(tMin)}
      </text>
      <text className="ekg-axis" x={W - PAD.right} y={H - 3} textAnchor="end">
        {clock(tEnd)}
      </text>
      {shownMarkers.map((m, i) => (
        <g key={m.at.seq} className={`ekg-marker tone--${MARKER_TONE[m.kind]}`}>
          <line x1={x(m.tsMs)} x2={x(m.tsMs)} y1={PAD.top} y2={H - PAD.bottom} />
          <text x={x(m.tsMs)} y={H - PAD.bottom + 11} textAnchor="middle">
            {String(i + 1)}
          </text>
        </g>
      ))}
      {area ? <path className="ekg-area" d={area} fill={`url(#${gradId})`} /> : null}
      {visible.length > 0 ? (
        <>
          <path className="ekg-line ekg-line--unaffected" d={line((p) => p.kpi.unaffected.success)} />
          <path className="ekg-line ekg-line--affected" d={line((p) => p.kpi.affected.success)} />
        </>
      ) : null}
      {last ? (
        <>
          <circle className="ekg-dot ekg-dot--unaffected" cx={x(last.tsMs)} cy={y(last.kpi.unaffected.success)} r={3.5} />
          <circle className="ekg-dot ekg-dot--affected" cx={x(last.tsMs)} cy={y(last.kpi.affected.success)} r={4.5} />
        </>
      ) : null}
    </svg>
  );
}

/** Latest sample and the change since the first sample on screen ("Affected X% → Y%"). */
function Readout({ v }: { readonly v: RoomView }) {
  const times = v.kpiHistory;
  const last = times[times.length - 1];
  if (!last) return null;
  const tMin = Math.max(times[0]?.tsMs ?? last.tsMs, last.tsMs - MAX_SPAN_MS);
  const first = times.find((p) => p.tsMs >= tMin) ?? last;
  return (
    <div className="readout">
      <p className="readout-time">
        {clock(last.tsMs)} · {T.latestSample}
      </p>
      <p className="readout-row">
        <span className="dot dot--affected" aria-hidden="true" /> {T.affectedShort}{" "}
        <strong>{T.kpiChange(percent(first.kpi.affected.success), percent(last.kpi.affected.success))}</strong>
      </p>
      <p className="readout-row">
        <span className="dot dot--unaffected" aria-hidden="true" /> {T.unaffectedShort}{" "}
        <strong>{T.kpiChange(percent(first.kpi.unaffected.success), percent(last.kpi.unaffected.success))}</strong>
      </p>
      <p className="readout-foot">{T.readoutN(last.kpi.affected.n, last.kpi.unaffected.n)}</p>
    </div>
  );
}

function EventTape({ markers, onInspect }: { readonly markers: readonly Marker[]; readonly onInspect: () => void }) {
  const recent = markers.slice(-4).reverse();
  if (recent.length === 0) return null;
  return (
    <div className="tape">
      <p className="tape-label" id="tape-label">
        {T.tapeLabel}
      </p>
      <ul className="tape-row" aria-labelledby="tape-label">
        {recent.map((m) => {
          const tone = MARKER_TONE[m.kind];
          return (
            <li key={m.at.seq}>
              <button type="button" className={`tape-pill tone--${tone}`} onClick={onInspect} aria-describedby="tape-help">
                <span className="tape-seq">#{String(m.at.seq)}</span> <span className="tape-text">{m.text}</span>
                <span className="sr-only">, {clock(m.tsMs)}</span>
                <span className="tape-icon" aria-hidden="true">
                  {TONE_ICON[tone]}
                </span>
              </button>
            </li>
          );
        })}
      </ul>
      <p id="tape-help" className="sr-only">
        {T.tapeHelp}
      </p>
    </div>
  );
}

function MarkerList({ markers }: { readonly markers: readonly Marker[] }) {
  if (markers.length === 0) return null;
  return (
    <details className="marker-details">
      <summary>{T.markersAll(markers.length)}</summary>
      <ol className="markers" aria-label={T.stageMarkers}>
        {markers.map((m) => (
          <li key={m.at.seq}>
            <span className="marker-time">{clock(m.tsMs)}</span> <span aria-hidden="true">{TONE_ICON[MARKER_TONE[m.kind]]}</span> {m.text}
          </li>
        ))}
      </ol>
    </details>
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
        <button type="button" className="keycap keycap--small" onClick={() => c.step(-1)} disabled={p.position === 0}>
          <span aria-hidden="true">◀</span> {T.replayBack}
        </button>
        <button type="button" className="keycap keycap--small" onClick={c.toggle} aria-pressed={p.playing}>
          <span aria-hidden="true">{p.playing ? "❚❚" : "▶"}</span> {p.playing ? T.replayPause : T.replayPlay}
        </button>
        <button type="button" className="keycap keycap--small" onClick={() => c.step(1)} disabled={p.position >= p.length}>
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

function waveSub(v: RoomView, screen: Screen): string {
  switch (screen) {
    case "S0":
      return T.waveSubStart;
    case "S1":
    case "S2":
      return T.waveSubIncident;
    case "S3": {
      const d = v.dryRun;
      if (promotionRuleHolds(v)) return T.waveSubPromotion(d?.windowS ?? null, d?.vetoes ?? null);
      if (d && d.waitingFor.length > 0) return T.waveSubWaiting(d.waitingFor.join(", "));
      return T.waveSubDryRun;
    }
    case "S4":
      return v.retire?.k != null && v.retire.of !== null ? T.retireProgress(v.retire.k, v.retire.of) : T.waveSubEnforce;
    case "S6":
      return T.waveSubRetired(timeline(v).find((s) => s.key === "retire")?.durationS ?? null);
    default:
      return T.waveSubError;
  }
}

function Waveform({ or, screen, onInspect }: { readonly or: OperatingRoom; readonly screen: Screen; readonly onInspect: () => void }) {
  const v = or.page.view;
  const gradId = `ekg-fill-${useId().replace(/[^A-Za-z0-9_-]/g, "")}`;
  return (
    <section className="card wave" aria-labelledby="stage-title">
      <div className="card-head">
        <div className="card-title-stack">
          <h2 id="stage-title" className="card-title">
            {WAVE_TITLE[screen]}
          </h2>
          <p className="card-sub">{waveSub(v, screen)}</p>
        </div>
        <div className="card-head-end">
          <p className="legend">
            <span className="legend-item">
              <span className="swatch swatch--affected" aria-hidden="true" /> {T.legendAffected}
            </span>
            <span className="legend-item">
              <span className="swatch swatch--unaffected" aria-hidden="true" /> {T.legendUnaffected}
            </span>
          </p>
          {v.kpi ? <ResultBadge label={v.kpi.at.label} replaying={or.replaying} /> : null}
        </div>
      </div>
      {or.invalidEvents > 0 ? <p className="hint hint--error">{T.invalidEvents(or.invalidEvents)}</p> : null}
      <div className="scope">
        <Ekg v={v} gradId={gradId} />
        <Readout v={v} />
      </div>
      {v.kpiHistory.length === 0 && v.markers.length > 0 ? <p className="stage-empty">{T.stageEmpty}</p> : null}
      <EventTape markers={v.markers} onInspect={onInspect} />
      <MarkerList markers={v.markers} />
      <ReplayControls or={or} />
    </section>
  );
}

export function Stage({
  or,
  evidence,
  screen,
  status,
  layer2,
  onInspect,
}: {
  readonly or: OperatingRoom;
  readonly evidence: Evidence;
  readonly screen: Screen;
  readonly status: EnvoyStatus;
  readonly layer2: ApiError | null;
  readonly onInspect: () => void;
}) {
  return (
    <div className="stage" data-primary-object="stage">
      <Cartridge or={or} evidence={evidence} screen={screen} status={status} layer2={layer2} />
      <Waveform or={or} screen={screen} onInspect={onInspect} />
    </div>
  );
}
