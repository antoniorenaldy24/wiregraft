/**
 * Envoy WASM cartridge (V3, top of the stage): the guarded route's filter slot between the two client
 * cohorts and the upstream. Its highlight follows `data-status` (handoff rules 1–4), set from the shown
 * state. Every number and name comes from the event stream (KPIs, dry-run counters, activation, canaries,
 * retire progress, Layer 2 answers) or the certificate it names; the request bodies shown are the catalog
 * demo vector and are labeled so. Views: wire lens, hex diff of the demo vector, slot map from the
 * certificate.
 */
import { useState, type ReactNode } from "react";

import type { ApiError } from "../api/client";
import type { Evidence } from "../app/useEvidence";
import type { OperatingRoom } from "../app/useOperatingRoom";
import type { GraftEvidence, Tier } from "../contracts";
import { modeChip, timeline, type EnvoyStatus, type Screen } from "../state/selectors";
import type { RoomView } from "../state/view";
import { DEMO_BODY_BEFORE, MODE_NAME, T, TIER_NAME } from "../strings";
import { DEMO_REMOVED_BYTES, HexDiff, InlineDiff } from "./ByteDiff";
import { Facts, MonoPill, percent, perMille, ResultBadge, shortHash } from "./common";

type View = "wire" | "hex" | "slot";
const VIEWS: readonly (readonly [View, string])[] = [
  ["wire", T.viewWire],
  ["hex", T.viewHex],
  ["slot", T.viewSlot],
];

const MODULE: Readonly<Record<Tier, string>> = { NORMALIZE: "wg-normalize.wasm", BLOCK: "wg-block.wasm", REFUSE: "–" };
const STATUS_ICON: Readonly<Record<EnvoyStatus, string>> = { idle: "○", blocked: "⊘", observe: "⚠", passed: "✓", retired: "✓" };

function slotModule(v: RoomView): string {
  if (v.mode === "OFF") return "wg-passthrough";
  const m = v.tier ? MODULE[v.tier] : T.graftModule;
  return v.mode === "OBSERVE" ? T.moduleDryRun(m) : m;
}

function canaryLine(v: RoomView): string | null {
  const c = v.canary;
  if (!c) return null;
  const all = [c.healthy, c.drift, c.nearMiss];
  if (all.some((x) => x === false)) return T.canaryTrioFail;
  return all.every((x) => x === true) ? T.canaryTrioPass : T.canaryTrioPartial;
}

interface WireModel {
  readonly banner: string;
  readonly spliceLabel: string;
  readonly spliceMeta: string | null;
  readonly spliceBody: ReactNode;
  readonly bypass: string;
  readonly showVector: boolean;
}

function model(v: RoomView, screen: Screen, status: EnvoyStatus, layer2: ApiError | null, cert: GraftEvidence | null): WireModel {
  const route = cert ? `${cert.route_scope.method} ${cert.route_scope.path}` : null;
  const d = v.dryRun;
  const bypass = d?.acceptedNotActed != null && status === "observe" ? T.bypassNotActed(d.acceptedNotActed) : T.bypassLane;
  if (layer2) {
    return {
      banner: T.bannerLayer2(layer2.status, layer2.code, layer2.check),
      spliceLabel: T.spliceLayer2,
      spliceMeta: `HTTP ${String(layer2.status)}`,
      spliceBody: (
        <>
          <span className="splice-line splice-line--danger">{layer2.detail || (layer2.check > 0 ? T.cheatCheck(layer2.check) : T.cheatOutsideGate)}</span>
          <span className="splice-line">{T.spliceLayer2Mode(MODE_NAME[modeChip(v)])}</span>
        </>
      ),
      bypass,
      showVector: true,
    };
  }
  const err = v.error;
  if (screen === "E1" && err?.kind === "counterexample") {
    // The shrunk input itself is shown once, in the context panel.
    return {
      banner: T.bannerCounterexample,
      spliceLabel: T.spliceCounterexample,
      spliceMeta: err.mode,
      spliceBody: <span className="splice-line splice-line--danger">{`${T.ceProperty}: ${err.invariant ?? "–"}`}</span>,
      bypass,
      showVector: false,
    };
  }
  if (screen === "E3" && err?.kind === "breaker") {
    return { banner: T.bannerBreaker, spliceLabel: T.spliceBreaker, spliceMeta: null, spliceBody: <span className="splice-line">{T.breakerTripped(err.reason ?? T.breakerNoReason)}</span>, bypass, showVector: true };
  }
  if (screen === "E2" && err?.kind === "veto") {
    return { banner: T.upstreamDisagreed(err.vetoes), spliceLabel: T.spliceObserve, spliceMeta: T.spliceObserveMeta(d?.wouldAct ?? null), spliceBody: <span className="splice-line">{T.spliceObserveBody(d?.wouldAct ?? null, err.vetoes, d?.windowS ?? null)}</span>, bypass, showVector: true };
  }
  switch (status) {
    case "idle":
      return { banner: T.bannerIdle, spliceLabel: T.spliceIdle, spliceMeta: null, spliceBody: <span className="splice-line">{T.spliceIdleBody}</span>, bypass, showVector: false };
    case "blocked": {
      const f = v.incident?.features ?? null;
      const rate = f?.rateNowPerMille != null ? perMille(f.rateNowPerMille) : null;
      return {
        banner: T.bannerIncident(rate),
        spliceLabel: T.spliceIncident,
        spliceMeta: rate ? T.spliceIncidentMeta(rate) : null,
        spliceBody: <span className="splice-line splice-line--danger">{T.spliceIncidentBody(f?.quotedIntAt ?? null)}</span>,
        bypass,
        showVector: true,
      };
    }
    case "observe":
      return {
        banner: T.bannerObserve(d?.vetoes ?? null),
        spliceLabel: T.spliceObserve,
        spliceMeta: d ? T.spliceObserveMeta(d.wouldAct) : null,
        spliceBody: d ? (
          <span className="splice-line splice-line--warn">{T.spliceObserveBody(d.wouldAct, d.vetoes, d.windowS)}</span>
        ) : (
          <span className="splice-line">{T.spliceObserveWaiting}</span>
        ),
        bypass,
        showVector: true,
      };
    case "passed": {
      const a = v.activation;
      const r = v.retire;
      const enforcing = v.mode === "ENFORCE";
      const banner = r
        ? T.bannerRetiring(r.k, r.of)
        : a?.mode === "ENFORCE" && a.state === "active"
          ? T.bannerPassed(T.activationState.active)
          : a?.mode === "ENFORCE"
            ? T.bannerActivating(a.state ? T.activationState[a.state] : "–")
            : T.bannerApproved;
      return {
        banner,
        spliceLabel: enforcing ? T.splicePassed(route) : T.splicePending(route),
        spliceMeta: T.splicePassedMeta(DEMO_REMOVED_BYTES),
        spliceBody: <InlineDiff />,
        bypass,
        showVector: true,
      };
    }
    case "retired": {
      const e = v.ended;
      const r = v.retire;
      const retireS = timeline(v).find((s) => s.key === "retire")?.durationS ?? null;
      return {
        banner: e?.kind === "expired" ? T.bannerExpired : e?.kind === "revoked" ? T.bannerRevoked : T.bannerRetired,
        spliceLabel: T.spliceRetired,
        spliceMeta: retireS !== null ? T.spliceRetiredMeta(retireS) : null,
        spliceBody: (
          <>
            {r?.flippedKey && r.flippedWeight !== null ? <MonoPill tone="ok">{`${r.flippedKey} = ${String(r.flippedWeight)}`}</MonoPill> : null}
            {r?.k != null && r.of !== null ? <span className="splice-line">{T.spliceRetiredProbe(r.k, r.of)}</span> : null}
            {!r ? <span className="splice-line">{e?.reason ?? "–"}</span> : null}
          </>
        ),
        bypass,
        showVector: false,
      };
    }
  }
}

function ClientNode({ cohort, v, vector }: { readonly cohort: "affected" | "unaffected"; readonly v: RoomView; readonly vector: boolean }) {
  const k = v.kpi?.kpi[cohort] ?? null;
  return (
    <div className={`node node--${cohort}`}>
      <p className="node-head">
        <span className={`dot dot--${cohort}`} aria-hidden="true" />
        <span className="node-name">{cohort === "affected" ? T.affectedShort : T.unaffectedShort}</span>
        <span className="node-value">{k && k.n > 0 ? percent(k.success) : "–"}</span>
      </p>
      <p className="node-sub">n = {k ? String(k.n) : "0"}</p>
      {vector ? (
        <p className="wire-chip" title={T.demoVector}>
          <code>{DEMO_BODY_BEFORE}</code> <span aria-hidden="true">→</span>
          <span className="sr-only"> ({T.demoVector})</span>
        </p>
      ) : null}
    </div>
  );
}

function WireLink({ side }: { readonly side: "in" | "out" }) {
  return (
    <svg className={`wire-link wire-link--${side}`} viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true" focusable="false">
      {side === "in" ? (
        <>
          <path className="wire-path wire-path--affected" d="M0 27 C 55 27, 45 47, 100 47" vectorEffect="non-scaling-stroke" />
          <path className="wire-path wire-path--unaffected" d="M0 73 C 55 73, 45 83, 100 83" vectorEffect="non-scaling-stroke" />
        </>
      ) : (
        <>
          <path className="wire-path wire-path--affected" d="M0 47 L 100 47" vectorEffect="non-scaling-stroke" />
          <path className="wire-path wire-path--unaffected" d="M0 83 C 55 83, 45 60, 100 60" vectorEffect="non-scaling-stroke" />
        </>
      )}
    </svg>
  );
}

function UpstreamNode({ v, cert }: { readonly v: RoomView; readonly cert: GraftEvidence | null }) {
  const r = v.retire;
  const fixed = r?.flippedKey != null;
  const a = v.activation;
  const canary = canaryLine(v);
  const workers = a?.k != null && a.n !== null ? T.workers(a.k, a.n) : null;
  return (
    <div className="node node--upstream">
      <p className="node-head">
        <span className="dot dot--status" aria-hidden="true" />
        <span className="node-name">{T.upstreamNode}</span>
      </p>
      <p className="node-sub">{fixed ? T.upstreamFixed : (cert?.backend.label ?? "–")}</p>
      {canary || workers ? (
        <div className="upstream-status">
          {canary ? <p className="upstream-line">{canary}</p> : null}
          {workers ? <p className="upstream-line upstream-line--sub">{workers}</p> : null}
        </div>
      ) : null}
    </div>
  );
}

function WireLens({ v, m, cert, icon }: { readonly v: RoomView; readonly m: WireModel; readonly cert: GraftEvidence | null; readonly icon: string }) {
  return (
    <div className="wire">
      <div className="wire-clients">
        <ClientNode cohort="affected" v={v} vector={m.showVector} />
        <ClientNode cohort="unaffected" v={v} vector={false} />
      </div>
      <WireLink side="in" />
      <div className="envoy">
        <p className="envoy-banner" data-testid="envoy-banner">
          <span aria-hidden="true">{icon}</span> {m.banner}
        </p>
        <div className="envoy-head">
          <h3 className="envoy-title">{T.envoyNode}</h3>
          <MonoPill>{slotModule(v)}</MonoPill>
        </div>
        <div className="splice">
          <p className="splice-head">
            <span>{m.spliceLabel}</span>
            {m.spliceMeta ? <span className="splice-meta">{m.spliceMeta}</span> : null}
          </p>
          <div className="splice-body">{m.spliceBody}</div>
        </div>
        <p className="bypass">
          <span>{m.bypass}</span>
        </p>
      </div>
      <WireLink side="out" />
      <UpstreamNode v={v} cert={cert} />
    </div>
  );
}

function SlotMap({ v, evidence }: { readonly v: RoomView; readonly evidence: Evidence }) {
  const c = evidence.cert.state === "ok" ? evidence.cert.value.payload : null;
  if (!c) return <p className="hint">{evidence.cert.state === "loading" ? T.certLoading : T.slotNoCert}</p>;
  const modes = ["OFF", "OBSERVE", "ENFORCE"] as const;
  return (
    <div className="slotmap">
      <table className="slot-table">
        <caption>{T.slotMapCaption}</caption>
        <thead>
          <tr>
            <th scope="col">{T.slotMode}</th>
            <th scope="col">{T.slotConfig}</th>
            <th scope="col">{T.slotNow}</th>
          </tr>
        </thead>
        <tbody>
          {modes.map((mode) => {
            const current = mode !== "OFF" && v.mode === mode;
            return (
              <tr key={mode} className={current ? "is-current" : undefined}>
                <th scope="row">{mode}</th>
                <td>
                  <code>{shortHash(c.plugin_config_sha256[mode])}</code>
                </td>
                <td>
                  {current ? (
                    <>
                      <span aria-hidden="true">◀</span> {T.slotCurrent}
                    </>
                  ) : (
                    "–"
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      <Facts
        rows={[
          [T.slotModule, <code key="m">{`${MODULE[c.tier]} · ${shortHash(c.interpreter.module_sha256)}`}</code>],
          [T.abiPath, T.abiPathValue(c.interpreter.abi_path)],
          [T.slotEnvoy, `${c.runtime.envoy_build_version} · V8 ${c.runtime.v8_version}`],
        ]}
      />
    </div>
  );
}

export function Cartridge({
  or,
  evidence,
  screen,
  status,
  layer2,
}: {
  readonly or: OperatingRoom;
  readonly evidence: Evidence;
  readonly screen: Screen;
  readonly status: EnvoyStatus;
  readonly layer2: ApiError | null;
}) {
  const [view, setView] = useState<View>("wire");
  const v = or.page.view;
  const cert = evidence.cert.state === "ok" ? evidence.cert.value.payload : null;
  const m = model(v, screen, status, layer2, cert);
  return (
    <section className="card cartridge" aria-labelledby="cartridge-title" data-status={status}>
      <div className="card-head">
        <div className="card-title-row">
          <h2 id="cartridge-title" className="card-title">
            {T.cartridgeTitle}
          </h2>
          {v.tier ? <p className="tier-overlay">{T.tierOverlay(TIER_NAME[v.tier])}</p> : null}
          {v.lastLabel ? <ResultBadge label={v.lastLabel} replaying={or.replaying} /> : null}
        </div>
        <div className="segmented" role="group" aria-label={T.cartridgeViews}>
          {VIEWS.map(([key, label]) => (
            <button
              key={key}
              type="button"
              aria-pressed={view === key}
              onClick={() => {
                setView(key);
              }}
            >
              {label}
            </button>
          ))}
        </div>
      </div>
      <div className="scope-well">
        {view === "wire" ? (
          <WireLens v={v} m={m} cert={cert} icon={STATUS_ICON[status]} />
        ) : (
          <>
            <p className="envoy-banner envoy-banner--inline" data-testid="envoy-banner">
              <span aria-hidden="true">{STATUS_ICON[status]}</span> {m.banner}
            </p>
            {view === "hex" ? <HexDiff /> : <SlotMap v={v} evidence={evidence} />}
          </>
        )}
        <ul className="status-legend" aria-label={T.legendLabel}>
          <li className="legend-ok">
            <span className="dot" aria-hidden="true" /> {T.legendPassed}
          </li>
          <li className="legend-warn">
            <span className="dot" aria-hidden="true" /> {T.legendObserve}
          </li>
          <li className="legend-danger">
            <span className="dot" aria-hidden="true" /> {T.legendBlocked}
          </li>
          <li className="legend-retired">
            <span className="dot" aria-hidden="true" /> {T.legendRetired}
          </li>
        </ul>
      </div>
    </section>
  );
}
