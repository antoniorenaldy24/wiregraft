/**
 * Cohort health gauges (V3): the two KPIs of the header strip (§14.4), Affected and Unaffected success,
 * each with n over the 10 s window, as radial arcs. Values come only from the events' `kpi` samples; there
 * is no blended figure. The arc is an SVG path drawn with `pathLength` and `strokeDasharray` attributes.
 */
import type { OperatingRoom } from "../app/useOperatingRoom";
import type { Kpi } from "../contracts";
import type { KpiPoint } from "../state/view";
import { T } from "../strings";
import { percent, ResultBadge } from "./common";

/** A 240° arc from lower left over the top to lower right (centre 60,60, radius 48). */
const ARC = "M 18.43 84 A 48 48 0 1 1 101.57 84";

type Trend = "rising" | "falling" | "steady";
const TREND_ICON: Readonly<Record<Trend, string>> = { rising: "▲", falling: "▼", steady: "■" };

function trend(history: readonly KpiPoint[], pick: (k: Kpi) => number): Trend | null {
  if (history.length < 2) return null;
  const a = history[history.length - 2];
  const b = history[history.length - 1];
  if (!a || !b) return null;
  const d = (pick(b.kpi) - pick(a.kpi)) * 100;
  return d > 0.5 ? "rising" : d < -0.5 ? "falling" : "steady";
}

function Gauge({ cohort, point, history }: { readonly cohort: "affected" | "unaffected"; readonly point: KpiPoint | null; readonly history: readonly KpiPoint[] }) {
  const name = cohort === "affected" ? T.affected : T.unaffected;
  const k = point?.kpi[cohort] ?? null;
  const has = k !== null && k.n > 0;
  const t = has ? trend(history, (x) => x[cohort].success) : null;
  const pct = k ? Math.max(0, Math.min(100, Math.round(k.success * 100))) : 0;
  const id = `kpi-${cohort}`;
  return (
    <section className={`gauge gauge--${cohort}`} aria-labelledby={id} data-testid={id}>
      <h3 id={id} className="gauge-name">
        <span className={`swatch swatch--${cohort}`} aria-hidden="true" /> {name}
      </h3>
      <div className="gauge-dial">
        <svg className="gauge-svg" viewBox="0 0 120 96" aria-hidden="true" focusable="false">
          <path className="gauge-track" d={ARC} pathLength={100} />
          {has ? <path className="gauge-arc" d={ARC} pathLength={100} strokeDasharray={`${String(pct)} 100`} /> : null}
        </svg>
        <p className="gauge-value">
          {k && has ? (
            <>
              {percent(k.success)}
              <span className="gauge-unit"> success</span>
            </>
          ) : (
            <span className="gauge-empty">{T.kpiNoData}</span>
          )}
        </p>
      </div>
      <p className="gauge-trend">
        {t ? (
          <>
            <span aria-hidden="true">{TREND_ICON[t]}</span> {t}
          </>
        ) : (
          <span aria-hidden="true">·</span>
        )}
      </p>
      <p className="gauge-n">
        n = {k ? String(k.n) : "0"} · {T.kpiWindow}
      </p>
    </section>
  );
}

export function Gauges({ or }: { readonly or: OperatingRoom }) {
  const v = or.page.view;
  return (
    <section className="card gauges" aria-labelledby="gauges-title" aria-describedby="gauges-definition" data-part-of="header-strip">
      <div className="card-head">
        <h2 id="gauges-title" className="card-title">
          {T.gaugesTitle}
        </h2>
        <div className="card-head-end">
          <span className="pill">{T.kpiWindowPill}</span>
          {v.kpi ? <ResultBadge label={v.kpi.at.label} replaying={or.replaying} /> : null}
        </div>
      </div>
      <div className="gauge-row">
        <Gauge cohort="affected" point={v.kpi} history={v.kpiHistory} />
        <Gauge cohort="unaffected" point={v.kpi} history={v.kpiHistory} />
      </div>
      <p id="gauges-definition" className="gauge-definition">
        {T.kpiDefinition}
      </p>
    </section>
  );
}
