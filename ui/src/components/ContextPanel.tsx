/**
 * Context panel (40%): one panel at a time, chosen by the state the event stream implies (§14.2), each with
 * its one primary action.
 */
import { useState, type ChangeEvent } from "react";

import type { Evidence } from "../app/useEvidence";
import type { OperatingRoom } from "../app/useOperatingRoom";
import { promotionRuleHolds, type Screen } from "../state/selectors";
import type { RoomView } from "../state/view";
import { SCREEN_NAME, T, TIER_NAME } from "../strings";
import { ApprovalCard, niidLine } from "./ApprovalCard";
import { ByteDiff } from "./ByteDiff";
import { AutoAction, Facts, Notice, ResultBadge, shortHash, TierOverlay, Verdict } from "./common";

type PanelProps = { readonly or: OperatingRoom; readonly evidence: Evidence };

function tierName(v: RoomView): string | null {
  return v.tier ? TIER_NAME[v.tier] : null;
}

function perMille(n: number | null): string {
  return n === null ? "–" : `${(n / 10).toFixed(1)}%`;
}

function num(n: number | null, unit = ""): string {
  return n === null ? "–" : `${String(n)}${unit}`;
}

// ---------------------------------------------------------------------------- S0

function StartPanel({ or }: PanelProps) {
  if (or.replaying) {
    return (
      <>
        <h2 id="panel-title">{SCREEN_NAME.S0}</h2>
        <p>{T.replayOf(or.page.replay?.title ?? "")}</p>
        <div className="primary-row">
          <button type="button" className="primary" onClick={or.actions.replay.play} data-primary-object="primary-action">
            <span aria-hidden="true">▶</span> {T.replayPlay}
          </button>
        </div>
      </>
    );
  }
  const busy = or.start.status === "pending";
  const unavailable = or.sandbox !== "available";
  const m = or.manifest;
  const onFile = (e: ChangeEvent<HTMLInputElement>) => {
    const f = e.target.files?.[0];
    if (f) or.actions.openLocalReplay(f);
    e.target.value = "";
  };
  return (
    <>
      <h2 id="panel-title" className="sr-only">
        {SCREEN_NAME.S0}
      </h2>
      <div className="tiles">
        <section className="tile" aria-labelledby="tile-run">
          <h3 id="tile-run">{T.startRunTile}</h3>
          <p>{T.startRunBody}</p>
          {or.sandbox === "checking" ? <Notice kind="info">{T.sandboxChecking}</Notice> : null}
          {or.sandbox === "unavailable" ? <Notice kind="warn">{T.sandboxUnavailable}</Notice> : null}
          {or.roomEnded && or.roomEnded !== "left" ? <Notice kind="warn">{T.roomEnded[or.roomEnded]}</Notice> : null}
          {or.start.status === "error" ? <Notice kind="error">{"message" in or.start ? or.start.message : T.apiError(or.start.error.status, or.start.error.code, or.start.error.detail)}</Notice> : null}
          <button type="button" className="primary" onClick={or.actions.startIncident} disabled={busy || unavailable} aria-describedby="tile-run" data-primary-object="primary-action">
            {T.startAction}
          </button>
        </section>
        <section className="tile" aria-labelledby="tile-replay">
          <h3 id="tile-replay">{T.startReplayTile}</h3>
          <p>{T.startReplayBody}</p>
          {m.state === "ok" && m.value.logs.length > 0 ? (
            <ul className="replay-list" aria-label={T.replayChoose}>
              {m.value.logs.map((e) => (
                <li key={e.file}>
                  <button type="button" onClick={() => or.actions.openReplay(e)}>
                    <span aria-hidden="true">↻</span> {T.startReplayTile}: {e.title}
                  </button>
                  <span className="hint"> {e.source === "fixture" ? T.replayFixture : T.replayRecorded(e.recordedAt, e.commit)}</span>
                </li>
              ))}
            </ul>
          ) : null}
          {m.state === "ok" && m.value.logs.length === 0 ? <Notice kind="info">{T.replayNone}</Notice> : null}
          {m.state === "error" ? <Notice kind="info">{T.replayNone}</Notice> : null}
          {or.replayLoad.state === "loading" ? <Notice kind="info">{T.replayLoading}</Notice> : null}
          {or.replayLoad.state === "error" ? <Notice kind="error">{or.replayLoad.reason}</Notice> : null}
          <label className="file-input">
            {T.replayLocal}
            <input type="file" accept=".jsonl,application/x-ndjson,application/jsonl,text/plain" onChange={onFile} />
          </label>
        </section>
      </div>
    </>
  );
}

// ---------------------------------------------------------------------------- S1

function IncidentPanel({ or }: PanelProps) {
  const v = or.page.view;
  const inc = v.incident;
  const f = inc?.features ?? null;
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title">{T.incidentTitle}</h2>
        {inc ? <ResultBadge label={inc.at.label} replaying={or.replaying} /> : null}
      </div>
      {inc?.scenario ? <Facts rows={[[T.incidentScenario, inc.scenario]]} /> : null}
      <h3 className="sub">{T.incidentFeatures}</h3>
      {f ? (
        <Facts
          rows={[
            [T.incidentRoute, f.routeId ?? "–"],
            [T.incidentPointer, f.quotedIntAt ?? "–"],
            [T.incidentRateBefore, perMille(f.rateBeforePerMille)],
            [T.incidentRateNow, perMille(f.rateNowPerMille)],
            [T.incidentRequests, num(f.requests)],
            [T.incidentShare, perMille(f.sharePerMille)],
          ]}
        />
      ) : (
        <p className="hint">{T.incidentNoFeatures}</p>
      )}
      <TierOverlay tier={tierName(v)} />
      <AutoAction id="plan-auto" label={T.planAction} reason={T.planAuto} />
    </>
  );
}

// ---------------------------------------------------------------------------- S2

export function CertificateSummary({ or, evidence }: PanelProps) {
  const v = or.page.view;
  const c = evidence.cert;
  const note = c.state === "ok" && v.cert?.at.label === "Recorded" ? `${T.certNotBefore} ${c.value.payload.lifecycle.not_before}` : null;
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title">{T.evidenceTitle}</h2>
        {v.cert ? <ResultBadge label={v.cert.at.label} replaying={or.replaying} note={note} /> : null}
      </div>
      <TierOverlay tier={tierName(v)} />
      {c.state === "loading" ? <Notice kind="info">{T.certLoading}</Notice> : null}
      {c.state === "error" ? <Notice kind="warn">{`${T.certUnavailable}: ${c.reason}`}</Notice> : null}
      {c.state === "ok" ? (
        <>
          <p className="niid">{niidLine(c.value.payload)}</p>
          <Facts
            rows={[
              [T.matrix, T.matrixCells(c.value.payload.verification.matrix_cells.passed, c.value.payload.verification.matrix_cells.envoy_rejects)],
              [T.parsers, c.value.payload.verification.parsers_checked.join(", ")],
              [T.abiPath, T.abiPathValue(c.value.payload.interpreter.abi_path)],
              [T.backend, c.value.payload.backend.label],
              [T.certHash, <code key="h">{shortHash(c.value.sha256)}</code>],
            ]}
          />
          <p className="hint">{T.hashChecked}</p>
        </>
      ) : null}
    </>
  );
}

function EvidencePanel(p: PanelProps) {
  return (
    <>
      <CertificateSummary {...p} />
      <AutoAction id="dry-run-auto" label={T.startDryRunAction} reason={T.startDryRunAuto} />
    </>
  );
}

// ---------------------------------------------------------------------------- S3

function DryRunPanel({ or, onApprove }: PanelProps & { readonly onApprove: () => void }) {
  const v = or.page.view;
  const d = v.dryRun;
  const a = v.activation;
  const holds = promotionRuleHolds(v);
  const enabled = holds && !or.replaying && or.room !== null;
  const hint = or.replaying ? T.approveReplay : !holds ? T.approveWaiting : or.room === null ? T.approveNoRoom : T.approveReady;
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title">{T.dryRunTitle}</h2>
        {d ? <ResultBadge label={d.at.label} replaying={or.replaying} /> : null}
      </div>
      <TierOverlay tier={tierName(v)} />
      {a?.mode === "OBSERVE" && a.state !== "active" ? <p className="hint">{`${T.activationTitle}: ${a.state ? T.activationState[a.state] : "–"}`}</p> : null}
      <Facts
        rows={[
          [T.dryWindow, num(d?.windowS ?? null, " s")],
          [T.dryRequests, num(d?.requestsSeen ?? null)],
          [T.dryWouldAct, num(d?.wouldAct ?? null)],
          [T.dryVetoes, num(d?.vetoes ?? null)],
          [T.dryHealthy, num(d?.acceptedNotActed ?? null)],
          [T.dryUndetermined, d?.undetermined != null && d.aborted !== null ? String(d.undetermined + d.aborted) : "–"],
          [T.dryVMin, num(d?.vMin ?? null)],
          [T.dryTMin, num(d?.tMin ?? null, " s")],
        ]}
      />
      {d && d.waitingFor.length > 0 ? <p className="hint">{`${T.dryWaiting}: ${d.waitingFor.join(", ")}`}</p> : null}
      {d?.evidenceInvalidPerMille != null ? <Notice kind="warn">{T.dryEvidenceInvalid(d.evidenceInvalidPerMille)}</Notice> : null}
      {holds ? <Notice kind="info">{v.promotion?.note ?? T.approveReady}</Notice> : null}
      <div className="primary-row">
        <button type="button" className="primary" onClick={onApprove} disabled={!enabled} aria-describedby="approve-hint" data-primary-object="primary-action">
          {T.approveAction}
        </button>
        <p id="approve-hint" className="hint">
          {hint}
        </p>
      </div>
    </>
  );
}

// ---------------------------------------------------------------------------- S4

function GraftedPanel({ or, evidence }: PanelProps) {
  const v = or.page.view;
  const a = v.activation;
  const c = v.canary;
  const r = v.retire;
  const expiresAt = evidence.cert.state === "ok" ? evidence.cert.value.payload.lifecycle.expires_at : evidence.graft.state === "ok" ? evidence.graft.value.expiresAt : null;
  const retireBusy = or.retire.status === "pending" || or.retire.status === "ok" || r !== null;
  const canRetire = !or.replaying && or.room !== null && v.mode === "ENFORCE" && !retireBusy;
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title">{T.graftedTitle}</h2>
        <ResultBadge label={a?.at.label ?? v.lastLabel} replaying={or.replaying} />
      </div>
      <TierOverlay tier={tierName(v)} />
      <ByteDiff />
      <Facts
        rows={[
          [T.ttl, expiresAt ? T.ttlValue(expiresAt) : "…"],
          [
            T.activationTitle,
            a ? `${a.state ? T.activationState[a.state] : "–"}${a.k !== null && a.n !== null ? ` · ${T.workers(a.k, a.n)}` : ""}${a.error ? ` · ${a.error}` : ""}` : "–",
          ],
        ]}
      />
      <h3 className="sub">{T.canaryTitle}</h3>
      {c ? (
        <>
          <ul className="verdicts">
            <li>
              {T.canaryHealthy}: <Verdict value={c.healthy} />
            </li>
            <li>
              {T.canaryDrift}: <Verdict value={c.drift} />
            </li>
            <li>
              {T.canaryNearMiss}: <Verdict value={c.nearMiss} />
            </li>
          </ul>
          <ResultBadge label={c.at.label} replaying={or.replaying} />
        </>
      ) : (
        <p className="hint">{T.canaryNone}</p>
      )}
      {r ? (
        <div className="retire-progress" aria-live="polite">
          {r.k !== null && r.of !== null ? <p>{T.retireProgress(r.k, r.of)}</p> : <p>{T.retireStarted}</p>}
          {r.flippedKey && r.flippedWeight !== null ? <p>{T.retireFlipped(r.flippedKey, r.flippedWeight)}</p> : null}
          {r.aborted ? <Notice kind="warn">{T.retireAborted(r.aborted)}</Notice> : null}
        </div>
      ) : null}
      {or.retire.status === "error" ? <Notice kind="error">{T.apiError(or.retire.error.status, or.retire.error.code, or.retire.error.detail)}</Notice> : null}
      <div className="primary-row">
        <button type="button" className="primary" onClick={or.actions.retire} disabled={!canRetire} data-primary-object="primary-action">
          {T.retireAction}
        </button>
      </div>
    </>
  );
}

// ---------------------------------------------------------------------------- S6

function RetiredPanel({ or }: PanelProps) {
  const v = or.page.view;
  const e = v.ended;
  const r = v.retire;
  const title = e?.kind === "expired" ? T.expiredTitle : e?.kind === "revoked" ? T.revokedTitle : T.retiredTitle;
  const rows: [string, string][] =
    e?.kind === "retired"
      ? [
          [T.retiredBackend, r?.flippedKey && r.flippedWeight !== null ? T.retireFlipped(r.flippedKey, r.flippedWeight) : "–"],
          [T.retiredProbe, r?.k != null && r.of !== null ? T.retiredProbeValue(r.k, r.of) : "–"],
          [T.retiredUnloaded, e.reason ?? "–"],
          [T.retiredLedger, T.retiredLedgerValue],
        ]
      : [[T.endedReason, e?.reason ?? "–"]];
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title">{title}</h2>
        {e ? <ResultBadge label={e.at.label} replaying={or.replaying} /> : null}
      </div>
      <Facts rows={rows} />
      <div className="primary-row">
        <button type="button" className="primary" onClick={or.actions.resetRoom} aria-describedby="reset-help" data-primary-object="primary-action">
          {T.resetAction}
        </button>
        <p id="reset-help" className="hint">
          {T.resetHelp}
        </p>
      </div>
    </>
  );
}

// ---------------------------------------------------------------------------- E1–E3

function BackButton({ or }: { readonly or: OperatingRoom }) {
  return (
    <div className="primary-row">
      <button type="button" className="primary" onClick={or.actions.dismissError} data-primary-object="primary-action">
        {T.backAction}
      </button>
    </div>
  );
}

function ErrorPanel({ or }: PanelProps) {
  const err = or.page.view.error;
  if (!err) return null;
  if (err.kind === "counterexample") {
    return (
      <>
        <div className="panel-head">
          <h2 id="panel-title">
            <span aria-hidden="true">✗</span> {T.noGraftPossible}
          </h2>
          <ResultBadge label={err.at.label} replaying={or.replaying} />
        </div>
        <Facts
          rows={[
            [T.ceProperty, err.invariant ?? "–"],
            [T.ceMode, err.mode ?? "–"],
            [T.ceInput, <pre key="in" className="code-block">{err.shrunkInput ?? "–"}</pre>],
            [T.ceNote, err.note ?? err.detail ?? "–"],
            [T.ceSeed, err.seed !== null ? String(err.seed) : "–"],
          ]}
        />
        <BackButton or={or} />
      </>
    );
  }
  if (err.kind === "veto") {
    return (
      <>
        <div className="panel-head">
          <h2 id="panel-title">
            <span aria-hidden="true">⚠</span> {T.upstreamDisagreed(err.vetoes)}
          </h2>
          <ResultBadge label={err.at.label} replaying={or.replaying} />
        </div>
        <h3 className="sub">{T.vetoFeatures}</h3>
        {err.extra.length > 0 ? <Facts rows={err.extra} /> : <p className="hint">{T.vetoNoFeatures}</p>}
        <BackButton or={or} />
      </>
    );
  }
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title">
          <span aria-hidden="true">⚠</span> {T.breakerTripped(err.reason ?? T.breakerNoReason)}
        </h2>
        <ResultBadge label={err.at.label} replaying={or.replaying} />
      </div>
      <BackButton or={or} />
    </>
  );
}

// ---------------------------------------------------------------------------- panel

export function ContextPanel({ or, evidence, screen }: PanelProps & { readonly screen: Screen }) {
  const [approvalFor, setApprovalFor] = useState<number | null>(null);
  const [rejectedFor, setRejectedFor] = useState<number | null>(null);
  const promoSeq = or.page.view.promotion?.at.seq ?? null;
  const showCard = screen === "S3" && promoSeq !== null && approvalFor === promoSeq;
  let body;
  switch (screen) {
    case "S0":
      body = <StartPanel or={or} evidence={evidence} />;
      break;
    case "S1":
      body = <IncidentPanel or={or} evidence={evidence} />;
      break;
    case "S2":
      body = <EvidencePanel or={or} evidence={evidence} />;
      break;
    case "S3":
      body = showCard ? (
        <ApprovalCard
          or={or}
          evidence={evidence}
          onReject={() => {
            setApprovalFor(null);
            setRejectedFor(promoSeq);
          }}
        />
      ) : (
        <>
          {rejectedFor !== null && rejectedFor === promoSeq ? <Notice kind="info">{T.approvalRejected}</Notice> : null}
          <DryRunPanel
            or={or}
            evidence={evidence}
            onApprove={() => {
              setApprovalFor(promoSeq);
            }}
          />
        </>
      );
      break;
    case "S4":
      body = <GraftedPanel or={or} evidence={evidence} />;
      break;
    case "S6":
      body = <RetiredPanel or={or} evidence={evidence} />;
      break;
    default:
      body = <ErrorPanel or={or} evidence={evidence} />;
  }
  return (
    <aside id="context-panel" className="context" data-primary-object="context-panel" aria-labelledby="panel-title" tabIndex={-1} data-screen={screen}>
      <p className="state-tag">
        {screen} · {SCREEN_NAME[screen]}
      </p>
      {body}
    </aside>
  );
}
