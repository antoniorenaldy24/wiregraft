/**
 * In-app approval card (§11.4, REQ-U-10): title, behavior sentence, byte diff, N_iid line, the controller's
 * signed dry-run record, "Dry run shows no harm, not efficacy.", TTL as static text, Approve / Reject.
 *
 * Approve sends a `sandbox_demo` A2 approval bound to the certificate, its ENFORCE plugin configuration and
 * the promotion record shown here. It is enabled only while the event stream says the promotion rule holds.
 */
import { useState } from "react";

import { buildDemoApproval } from "../api/approval";
import type { Evidence } from "../app/useEvidence";
import type { OperatingRoom } from "../app/useOperatingRoom";
import type { GraftEvidence } from "../contracts";
import { promotionRuleHolds } from "../state/selectors";
import { T, TIER_NAME } from "../strings";
import { ByteDiff } from "./ByteDiff";
import { ActionRow, Facts, MonoPill, Notice, ResultBadge } from "./common";

export function ttlText(cert: GraftEvidence | null): string {
  if (!cert) return "…";
  const ms = Date.parse(cert.lifecycle.expires_at) - Date.parse(cert.lifecycle.not_before);
  if (!Number.isFinite(ms) || ms <= 0) return "…";
  const minutes = Math.round(ms / 60_000);
  return minutes % 60 === 0 ? `${String(minutes / 60)}h` : `${String(minutes)} min`;
}

export function niidLine(cert: GraftEvidence): string {
  const v = cert.verification;
  return T.niidLine(v.n_iid, v.iid_upper_bound_95, v.n_directed, v.n_corpus);
}

export function ApprovalCard({ or, evidence, onReject }: { readonly or: OperatingRoom; readonly evidence: Evidence; readonly onReject: () => void }) {
  const v = or.page.view;
  const [blocked, setBlocked] = useState<string | null>(null);
  const cert = evidence.cert.state === "ok" ? evidence.cert.value : null;
  const promo = evidence.promotion.state === "ok" ? evidence.promotion.value : null;
  const graft = evidence.graft.state === "ok" ? evidence.graft.value : null;
  const tier = v.tier ? TIER_NAME[v.tier] : "…";
  const ttl = ttlText(cert?.payload ?? null);
  const title = T.approvalTitle(tier, cert?.payload.route_scope.method ?? "…", cert?.payload.route_scope.path ?? "…", ttl);

  const bindingProblem =
    cert && v.graftId !== null && cert.payload.graft_id !== v.graftId
      ? "the certificate names another graft"
      : promo && v.cert?.sha256 && promo.payload.cert_sha256 !== v.cert.sha256
        ? "the promotion record names another certificate"
        : null;
  const pending = or.approval.status === "pending";
  const accepted = or.approval.status === "ok";
  const room = or.room;
  const canApprove = !or.replaying && room !== null && promotionRuleHolds(v) && cert !== null && promo !== null && bindingProblem === null && !pending && !accepted;

  const approve = () => {
    if (!room || !cert || !promo || !v.cert?.sha256 || !v.promotion?.sha256) return;
    const built = buildDemoApproval({
      room: room.info,
      certSha256: v.cert.sha256,
      pluginConfigEnforceSha256: cert.payload.plugin_config_sha256.ENFORCE,
      promotionRecordSha256: v.promotion.sha256,
      demoSession: or.demoSession,
    });
    if (!built.ok) {
      setBlocked(built.reason);
      return;
    }
    setBlocked(null);
    or.actions.approve(built.approval);
  };

  const record = promo?.payload ?? null;
  return (
    <article className="approval" aria-labelledby="approval-title" data-testid="approval-card">
      <div className="panel-head">
        <h2 id="approval-title" className="deck-title">
          {title.before}
          <code>{title.code}</code>
          {title.after}
        </h2>
        <ResultBadge label={v.promotion?.at.label ?? null} replaying={or.replaying} />
      </div>
      <p className="demo-approval">
        <span aria-hidden="true">⚑</span> {T.demoApproval}
      </p>
      {cert ? <MonoPill>{`${cert.payload.route_scope.method} ${cert.payload.route_scope.path} · ${ttl}`}</MonoPill> : null}
      {evidence.cert.state === "loading" || evidence.promotion.state === "loading" ? <Notice kind="info">{T.approvalLoading}</Notice> : null}
      {evidence.cert.state === "error" ? <Notice kind="error">{`${T.certUnavailable}: ${evidence.cert.reason}`}</Notice> : null}
      {evidence.promotion.state === "error" ? <Notice kind="error">{evidence.promotion.reason}</Notice> : null}
      {bindingProblem ? <Notice kind="error">{`${T.approvalBlocked} (${bindingProblem})`}</Notice> : null}
      <Facts
        rows={[
          [T.approvalBehavior, graft?.behaviorSentence ?? (evidence.graft.state === "error" ? evidence.graft.reason : "…")],
          [T.approvalNiid, cert ? niidLine(cert.payload) : "…"],
        ]}
      />
      <section className="well" aria-labelledby="approval-bytediff">
        <h3 id="approval-bytediff" className="eyebrow">
          {T.approvalByteDiff}
        </h3>
        <ByteDiff />
      </section>
      <section aria-labelledby="approval-record">
        <h3 id="approval-record" className="eyebrow">
          {T.approvalDryRun}
        </h3>
        {record ? (
          <ul className="stat-list">
            <li>{T.approvalWindow(record.window_s)}</li>
            <li>{T.approvalWouldAct(record.would_act_decided)}</li>
            <li>{T.approvalVetoes(record.vetoes)}</li>
            {record.healthy_per_scope.map((h) => (
              <li key={`${h.method} ${h.media_type}`}>{T.approvalHealthy(h.method, h.media_type, h.count)}</li>
            ))}
            <li>{T.approvalTraffic(record.traffic_label)}</li>
          </ul>
        ) : (
          <p className="hint">…</p>
        )}
      </section>
      <Facts rows={[[T.ttl, cert ? T.ttlValue(cert.payload.lifecycle.expires_at) : "…"]]} />
      <p className="no-harm">
        <span aria-hidden="true">ⓘ</span> <strong>{T.noHarm}</strong>
      </p>
      {room ? <p className="hint">{T.pairingIncluded(room.info.pairingCode)}</p> : null}
      {cert && promo ? <p className="hint">{T.hashChecked}</p> : null}
      {or.replaying ? <Notice kind="info">{T.approveReplay}</Notice> : null}
      {blocked ? <Notice kind="error">{blocked}</Notice> : null}
      {or.approval.status === "pending" ? <Notice kind="info">{T.approvalSending}</Notice> : null}
      {or.approval.status === "ok" ? <Notice kind="info">{T.approvalAccepted(or.approval.httpStatus, or.approval.value.state)}</Notice> : null}
      {or.approval.status === "error" ? (
        <Notice kind="error">{`${T.apiError(or.approval.error.status, or.approval.error.code, or.approval.error.detail)}${or.approval.error.check > 0 ? ` (${T.cheatCheck(or.approval.error.check)})` : ""}`}</Notice>
      ) : null}
      <ActionRow>
        <button type="button" className="keycap keycap--primary" onClick={approve} disabled={!canApprove} data-primary-object="primary-action">
          {T.approveButton}
        </button>
        <button type="button" className="keycap keycap--secondary" onClick={onReject} disabled={pending}>
          {T.rejectButton}
        </button>
      </ActionRow>
    </article>
  );
}
