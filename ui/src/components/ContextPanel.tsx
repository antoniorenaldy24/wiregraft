/**
 * Context panel (§14.2, V3 action deck): one panel at a time, chosen by the state the event stream implies,
 * each with its one primary action at the bottom and optional secondary keys that open the drawer. While
 * the page shows a Layer 2 answer the user just asked for, the deck shows that answer with a way back.
 */
import { useState, type ChangeEvent, type ReactNode } from "react";

import type { ApiError } from "../api/client";
import type { Evidence } from "../app/useEvidence";
import type { OperatingRoom } from "../app/useOperatingRoom";
import { modeChip, promotionRuleHolds, timeline, type EnvoyStatus, type Screen } from "../state/selectors";
import { MODE_NAME, SCREEN_NAME, T } from "../strings";
import { ApprovalCard, niidLine, ttlText } from "./ApprovalCard";
import { ByteDiff } from "./ByteDiff";
import type { DrawerTab } from "./Drawer";
import { ActionRow, AutoAction, Facts, liveRoom, MonoPill, Notice, perMille, ResultBadge, shortHash, Verdict } from "./common";

type PanelProps = { readonly or: OperatingRoom; readonly evidence: Evidence; readonly onDrawer: (tab: DrawerTab) => void };

function num(n: number | null, unit = ""): string {
  return n === null ? "–" : `${String(n)}${unit}`;
}

function DrawerKey({ tab, label, onDrawer }: { readonly tab: DrawerTab; readonly label: string; readonly onDrawer: (tab: DrawerTab) => void }) {
  return (
    <button
      type="button"
      className="keycap keycap--secondary"
      onClick={() => {
        onDrawer(tab);
      }}
    >
      {label}
    </button>
  );
}

// ---------------------------------------------------------------------------- S0

function StartPanel({ or }: PanelProps) {
  if (or.replaying) {
    return (
      <>
        <h2 id="panel-title" className="deck-title">
          {SCREEN_NAME.S0}
        </h2>
        <p className="deck-lede">{T.replayOf(or.page.replay?.title ?? "")}</p>
        <ActionRow>
          <button type="button" className="keycap keycap--primary" onClick={or.actions.replay.play} data-primary-object="primary-action">
            <span aria-hidden="true">▶</span> {T.replayPlay}
          </button>
        </ActionRow>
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
          <button type="button" className="keycap keycap--primary" onClick={or.actions.startIncident} disabled={busy || unavailable} aria-describedby="tile-run" data-primary-object="primary-action">
            {T.startAction} <span aria-hidden="true">→</span>
          </button>
        </section>
        <section className="tile" aria-labelledby="tile-replay">
          <h3 id="tile-replay">{T.startReplayTile}</h3>
          <p>{T.startReplayBody}</p>
          {m.state === "ok" && m.value.logs.length > 0 ? (
            <ul className="replay-list" aria-label={T.replayChoose}>
              {m.value.logs.map((e) => (
                <li key={e.file}>
                  <button type="button" className="keycap keycap--secondary" onClick={() => or.actions.openReplay(e)}>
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

function IncidentPanel({ or, onDrawer }: PanelProps) {
  const v = or.page.view;
  const inc = v.incident;
  const f = inc?.features ?? null;
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title" className="deck-title">
          {T.incidentTitle}
        </h2>
        {inc ? <ResultBadge label={inc.at.label} replaying={or.replaying} /> : null}
      </div>
      {inc?.scenario ? <p className="deck-lede">{inc.scenario}</p> : null}
      <section className="well" aria-labelledby="incident-features">
        <h3 id="incident-features" className="eyebrow">
          {T.incidentFeatures}
        </h3>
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
      </section>
      <Notice kind="warn">{T.incidentNext}</Notice>
      <AutoAction id="plan-auto" label={T.planAction} reason={T.planAuto}>
        <DrawerKey tab="catalog" label={T.openCatalog} onDrawer={onDrawer} />
      </AutoAction>
    </>
  );
}

// ---------------------------------------------------------------------------- S2

function CertificateSummary({ or, evidence }: PanelProps) {
  const v = or.page.view;
  const c = evidence.cert;
  const note = c.state === "ok" && v.cert?.at.label === "Recorded" ? `${T.certNotBefore} ${c.value.payload.lifecycle.not_before}` : null;
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title" className="deck-title">
          {T.evidenceTitle}
        </h2>
        {v.cert ? <ResultBadge label={v.cert.at.label} replaying={or.replaying} note={note} /> : null}
      </div>
      {c.state === "loading" ? <Notice kind="info">{T.certLoading}</Notice> : null}
      {c.state === "error" ? <Notice kind="warn">{`${T.certUnavailable}: ${c.reason}`}</Notice> : null}
      {c.state === "ok" ? (
        <section className="well" aria-label={T.evidenceTitle}>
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
        </section>
      ) : null}
    </>
  );
}

function EvidencePanel(p: PanelProps) {
  return (
    <>
      <CertificateSummary {...p} />
      <Notice kind="warn">{T.incidentNext}</Notice>
      <AutoAction id="dry-run-auto" label={T.startDryRunAction} reason={T.startDryRunAuto}>
        <DrawerKey tab="catalog" label={T.openCatalog} onDrawer={p.onDrawer} />
      </AutoAction>
    </>
  );
}

// ---------------------------------------------------------------------------- S3

function DryRunPanel({ or, onApprove, onDrawer }: PanelProps & { readonly onApprove: () => void }) {
  const v = or.page.view;
  const d = v.dryRun;
  const a = v.activation;
  const holds = promotionRuleHolds(v);
  const enabled = holds && !or.replaying && or.room !== null;
  const hint = or.replaying ? T.approveReplay : !holds ? T.approveWaiting : or.room === null ? T.approveNoRoom : T.approveReady;
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title" className="deck-title">
          {T.dryRunTitle}
        </h2>
        {d ? <ResultBadge label={d.at.label} replaying={or.replaying} /> : null}
      </div>
      {a?.mode === "OBSERVE" && a.state !== "active" ? <p className="hint">{`${T.activationTitle}: ${a.state ? T.activationState[a.state] : "–"}`}</p> : null}
      <Facts
        className="stats"
        rows={[
          [T.dryWindow, num(d?.windowS ?? null, " s")],
          [T.dryWouldAct, num(d?.wouldAct ?? null)],
          [T.dryVetoes, num(d?.vetoes ?? null)],
          [T.dryHealthy, num(d?.acceptedNotActed ?? null)],
          [T.dryRequests, num(d?.requestsSeen ?? null)],
          [T.dryUndetermined, d?.undetermined != null && d.aborted !== null ? String(d.undetermined + d.aborted) : "–"],
          [T.dryVMin, num(d?.vMin ?? null)],
          [T.dryTMin, num(d?.tMin ?? null, " s")],
        ]}
      />
      {d && d.waitingFor.length > 0 ? <p className="hint">{`${T.dryWaiting}: ${d.waitingFor.join(", ")}`}</p> : null}
      {d?.evidenceInvalidPerMille != null ? <Notice kind="warn">{T.dryEvidenceInvalid(d.evidenceInvalidPerMille)}</Notice> : null}
      {holds ? <Notice kind="ok">{v.promotion?.note ?? T.approveReady}</Notice> : null}
      <ActionRow hint={hint} hintId="approve-hint">
        <button type="button" className="keycap keycap--primary" onClick={onApprove} disabled={!enabled} aria-describedby="approve-hint" data-primary-object="primary-action">
          {T.approveAction}
        </button>
        <DrawerKey tab="evidence" label={T.openEvidence} onDrawer={onDrawer} />
      </ActionRow>
    </>
  );
}

// ---------------------------------------------------------------------------- S4

function Lamp({ name, value }: { readonly name: string; readonly value: boolean | null }) {
  return (
    <li className={`lamp lamp--${value === null ? "none" : value ? "pass" : "fail"}`}>
      <span className="lamp-dot" aria-hidden="true" /> {name}: <Verdict value={value} />
    </li>
  );
}

function Layer2Card({ or, onChallenge }: { readonly or: OperatingRoom; readonly onChallenge: () => void }) {
  const last = or.page.view.cheats[or.page.view.cheats.length - 1] ?? null;
  return (
    <section className="well well--danger layer2-card" aria-labelledby="layer2-card-title">
      <div className="well-head">
        <h3 id="layer2-card-title" className="eyebrow">
          {T.layer2Card}
        </h3>
        {last ? <MonoPill tone="danger">{T.cheatTag(last.status, last.check)}</MonoPill> : null}
      </div>
      <p className="well-text">{T.cheatIntro}</p>
      <button type="button" className="keycap keycap--danger" onClick={onChallenge} disabled={!liveRoom(or) || or.cheat.status === "pending"}>
        <span aria-hidden="true">⚡</span> {T.layer2Send}
      </button>
    </section>
  );
}

function GraftedPanel({ or, evidence, onDrawer, onChallenge }: PanelProps & { readonly onChallenge: () => void }) {
  const v = or.page.view;
  const a = v.activation;
  const c = v.canary;
  const r = v.retire;
  const cert = evidence.cert.state === "ok" ? evidence.cert.value.payload : null;
  const behavior = evidence.graft.state === "ok" ? evidence.graft.value.behaviorSentence : null;
  const expiresAt = cert ? cert.lifecycle.expires_at : evidence.graft.state === "ok" ? evidence.graft.value.expiresAt : null;
  const retireBusy = or.retire.status === "pending" || or.retire.status === "ok" || r !== null;
  const canRetire = !or.replaying && or.room !== null && v.mode === "ENFORCE" && !retireBusy;
  const facts: [string, ReactNode][] = [
    [T.ttl, expiresAt ? T.ttlValue(expiresAt) : "…"],
    [T.activationTitle, a ? `${a.state ? T.activationState[a.state] : "–"}${a.k !== null && a.n !== null ? ` · ${T.workers(a.k, a.n)}` : ""}${a.error ? ` · ${a.error}` : ""}` : "–"],
  ];
  if (cert) facts.push([T.abiPath, T.abiPathValue(cert.interpreter.abi_path)]);
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title" className="deck-title">
          {T.graftedTitle}
        </h2>
        <ResultBadge label={a?.at.label ?? v.lastLabel} replaying={or.replaying} />
      </div>
      {behavior ? <p className="deck-lede">{behavior}</p> : null}
      <ByteDiff />
      <section className="well canary-panel" aria-labelledby="canary-title">
        <div className="well-head">
          <h3 id="canary-title" className="eyebrow">
            {T.deckCanary} · {T.canaryTitle}
          </h3>
          {c ? <ResultBadge label={c.at.label} replaying={or.replaying} /> : null}
        </div>
        {c ? (
          <ul className="lamps">
            <Lamp name={T.canaryHealthy} value={c.healthy} />
            <Lamp name={T.canaryDrift} value={c.drift} />
            <Lamp name={T.canaryNearMiss} value={c.nearMiss} />
          </ul>
        ) : (
          <p className="hint">{T.canaryNone}</p>
        )}
      </section>
      <Layer2Card or={or} onChallenge={onChallenge} />
      <Facts rows={facts} />
      {cert ? (
        <p className="verify-mini">
          <span>{T.verifyMini(cert.verification.counterexamples, cert.verification.n_iid)}</span>
          <span>
            {T.hashCheckedShort} · {T.ttl} {ttlText(cert)}
          </span>
        </p>
      ) : null}
      {r ? (
        <div className="retire-progress" aria-live="polite">
          {r.k !== null && r.of !== null ? <p>{T.retireProgress(r.k, r.of)}</p> : <p>{T.retireStarted}</p>}
          {r.flippedKey && r.flippedWeight !== null ? <p>{T.retireFlipped(r.flippedKey, r.flippedWeight)}</p> : null}
          {r.aborted ? <Notice kind="warn">{T.retireAborted(r.aborted)}</Notice> : null}
        </div>
      ) : null}
      {or.retire.status === "error" ? <Notice kind="error">{T.apiError(or.retire.error.status, or.retire.error.code, or.retire.error.detail)}</Notice> : null}
      <ActionRow>
        <button type="button" className="keycap keycap--primary" onClick={or.actions.retire} disabled={!canRetire} data-primary-object="primary-action">
          {T.retireAction} <span aria-hidden="true">→</span>
        </button>
        <DrawerKey tab="evidence" label={T.openEvidence} onDrawer={onDrawer} />
      </ActionRow>
    </>
  );
}

// ---------------------------------------------------------------------------- S6

function RetiredPanel({ or, onDrawer }: PanelProps) {
  const v = or.page.view;
  const e = v.ended;
  const r = v.retire;
  const title = e?.kind === "expired" ? T.expiredTitle : e?.kind === "revoked" ? T.revokedTitle : T.retiredTitle;
  const retireS = timeline(v).find((s) => s.key === "retire")?.durationS ?? null;
  const rows: [string, ReactNode][] =
    e?.kind === "retired"
      ? [
          [T.retiredBackend, r?.flippedKey && r.flippedWeight !== null ? <MonoPill tone="ok">{T.retireFlipped(r.flippedKey, r.flippedWeight)}</MonoPill> : "–"],
          [T.retiredProbe, r?.k != null && r.of !== null ? <MonoPill tone="info">{T.retiredProbeValue(r.k, r.of)}</MonoPill> : "–"],
          [T.retiredUnloaded, e.reason ? <MonoPill>{e.reason}</MonoPill> : "–"],
          [T.retiredLedger, T.retiredLedgerValue],
        ]
      : [[T.endedReason, e?.reason ?? "–"]];
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title" className="deck-title">
          {title}
        </h2>
        {e ? <ResultBadge label={e.at.label} replaying={or.replaying} /> : null}
      </div>
      {e?.kind === "retired" ? <Notice kind="ok">{T.retireDone(retireS)}</Notice> : null}
      <section className="well" aria-labelledby="retire-counters">
        <h3 id="retire-counters" className="eyebrow">
          {T.retireRecord}
        </h3>
        <Facts rows={rows} className="facts--stacked" />
      </section>
      <ActionRow hint={T.resetHelp} hintId="reset-help">
        <button type="button" className="keycap keycap--primary" onClick={or.actions.resetRoom} aria-describedby="reset-help" data-primary-object="primary-action">
          {T.resetAction}
        </button>
        <DrawerKey tab="evidence" label={T.openEvidence} onDrawer={onDrawer} />
      </ActionRow>
    </>
  );
}

// ---------------------------------------------------------------------------- E1–E3

function BackButton({ or }: { readonly or: OperatingRoom }) {
  return (
    <ActionRow>
      <button type="button" className="keycap keycap--primary" onClick={or.actions.dismissError} data-primary-object="primary-action">
        {T.backAction}
      </button>
    </ActionRow>
  );
}

function ErrorPanel({ or }: PanelProps) {
  const err = or.page.view.error;
  if (!err) return null;
  if (err.kind === "counterexample") {
    return (
      <>
        <div className="panel-head">
          <h2 id="panel-title" className="deck-title">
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
          <h2 id="panel-title" className="deck-title">
            <span aria-hidden="true">⚠</span> {T.upstreamDisagreed(err.vetoes)}
          </h2>
          <ResultBadge label={err.at.label} replaying={or.replaying} />
        </div>
        <section className="well" aria-labelledby="veto-features">
          <h3 id="veto-features" className="eyebrow">
            {T.vetoFeatures}
          </h3>
          {err.extra.length > 0 ? <Facts rows={err.extra} /> : <p className="hint">{T.vetoNoFeatures}</p>}
        </section>
        <BackButton or={or} />
      </>
    );
  }
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title" className="deck-title">
          <span aria-hidden="true">⚠</span> {T.breakerTripped(err.reason ?? T.breakerNoReason)}
        </h2>
        <ResultBadge label={err.at.label} replaying={or.replaying} />
      </div>
      <BackButton or={or} />
    </>
  );
}

// ---------------------------------------------------------------------------- Layer 2 answer

function Layer2Panel({
  or,
  answer,
  screen,
  onBack,
  onChallenge,
}: {
  readonly or: OperatingRoom;
  readonly answer: ApiError | null;
  readonly screen: Screen;
  readonly onBack: () => void;
  readonly onChallenge: () => void;
}) {
  const v = or.page.view;
  return (
    <>
      <div className="panel-head">
        <h2 id="panel-title" className="deck-title">
          {T.layer2Title}
        </h2>
        {answer ? <ResultBadge label="Live" replaying={false} /> : null}
      </div>
      <p className="deck-lede">{T.cheatIntro}</p>
      {answer ? (
        <section className="well well--danger layer2-answer" aria-labelledby="layer2-answer-title" aria-live="polite">
          <div className="well-head">
            <h3 id="layer2-answer-title" className="layer2-status">
              <span aria-hidden="true">⊘</span> {T.cheatResult(answer.status, answer.code)}
            </h3>
            <MonoPill tone="danger">{answer.check > 0 ? T.cheatCheck(answer.check) : T.cheatOutsideGate}</MonoPill>
          </div>
          {answer.detail ? <p className="layer2-detail">{answer.detail}</p> : null}
          <p className="well-text">{T.spliceLayer2Mode(MODE_NAME[modeChip(v)])}</p>
        </section>
      ) : (
        <Notice kind="info">{T.layer2Pending}</Notice>
      )}
      <ActionRow>
        <button type="button" className="keycap keycap--danger-solid" onClick={onChallenge} disabled={!liveRoom(or) || or.cheat.status === "pending"} data-primary-object="primary-action">
          <span aria-hidden="true">⚡</span> {T.layer2Again}
        </button>
        <button type="button" className="keycap keycap--secondary" onClick={onBack}>
          {T.backTo(screen)}
        </button>
      </ActionRow>
    </>
  );
}

// ---------------------------------------------------------------------------- panel

export function ContextPanel({
  or,
  evidence,
  screen,
  status,
  onDrawer,
  layer2,
  onLayer2Back,
  onChallenge,
}: PanelProps & {
  readonly screen: Screen;
  readonly status: EnvoyStatus;
  /** A Layer 2 challenge to show instead of the state's panel; `answer` is `null` while it is pending. */
  readonly layer2: { readonly answer: ApiError | null } | null;
  readonly onLayer2Back: () => void;
  readonly onChallenge: () => void;
}) {
  const [approvalFor, setApprovalFor] = useState<number | null>(null);
  const [rejectedFor, setRejectedFor] = useState<number | null>(null);
  const v = or.page.view;
  const promoSeq = v.promotion?.at.seq ?? null;
  const showCard = screen === "S3" && promoSeq !== null && approvalFor === promoSeq;
  const p: PanelProps = { or, evidence, onDrawer };
  let body;
  if (layer2) {
    body = <Layer2Panel or={or} answer={layer2.answer} screen={screen} onBack={onLayer2Back} onChallenge={onChallenge} />;
  } else {
    switch (screen) {
      case "S0":
        body = <StartPanel {...p} />;
        break;
      case "S1":
        body = <IncidentPanel {...p} />;
        break;
      case "S2":
        body = <EvidencePanel {...p} />;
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
              {...p}
              onApprove={() => {
                setApprovalFor(promoSeq);
              }}
            />
          </>
        );
        break;
      case "S4":
        body = <GraftedPanel {...p} onChallenge={onChallenge} />;
        break;
      case "S6":
        body = <RetiredPanel {...p} />;
        break;
      default:
        body = <ErrorPanel {...p} />;
    }
  }
  return (
    <aside id="context-panel" className="card deck" data-primary-object="context-panel" aria-labelledby={showCard && !layer2 ? "approval-title" : "panel-title"} tabIndex={-1} data-screen={screen} data-status={status}>
      <div className="deck-eyebrow">
        <p className="state-tag">{layer2 ? T.layer2Eyebrow : `${screen} · ${SCREEN_NAME[screen]}`}</p>
        {v.graftId && screen !== "S0" ? <MonoPill>{v.graftId}</MonoPill> : null}
      </div>
      {body}
    </aside>
  );
}
