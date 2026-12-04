/**
 * Small shared pieces. Every status carries an icon and text (color is never the only signal, §14.8).
 */
import type { ReactNode } from "react";

import type { EventLabel } from "../contracts";
import { resultLabel } from "../state/selectors";
import { LABEL_HELP, T } from "../strings";

const LABEL_ICON: Readonly<Record<EventLabel, string>> = { Live: "●", Recorded: "◆", Replay: "↻" };

/** The Live / Recorded / Replay badge on every shown result (REQ-U-05.1). */
export function ResultBadge({ label, replaying, note }: { readonly label: EventLabel | null; readonly replaying: boolean; readonly note?: string | null }) {
  const { badge, original } = resultLabel(label, replaying);
  return (
    <span className={`badge badge--${badge.toLowerCase()}`} data-label={badge} title={LABEL_HELP[badge]}>
      <span aria-hidden="true">{LABEL_ICON[badge]}</span> {badge}
      {original ? <span className="badge-note"> (recorded as {original})</span> : null}
      {note ? <span className="badge-note"> · {note}</span> : null}
    </span>
  );
}

/** A canary or probe verdict: pass, fail or no result. */
export function Verdict({ value }: { readonly value: boolean | null }) {
  if (value === null) {
    return (
      <span className="verdict verdict--none">
        <span aria-hidden="true">–</span> {T.verdictNone}
      </span>
    );
  }
  return (
    <span className={value ? "verdict verdict--pass" : "verdict verdict--fail"}>
      <span aria-hidden="true">{value ? "✓" : "✗"}</span> {value ? T.verdictPass : T.verdictFail}
    </span>
  );
}

export function TierOverlay({ tier }: { readonly tier: string | null }) {
  if (!tier) return null;
  return <p className="tier-overlay">{T.tierOverlay(tier)}</p>;
}

export function Facts({ rows }: { readonly rows: readonly (readonly [string, ReactNode])[] }) {
  return (
    <dl className="facts">
      {rows.map(([k, v]) => (
        <div key={k} className="fact">
          <dt>{k}</dt>
          <dd>{v}</dd>
        </div>
      ))}
    </dl>
  );
}

export function Notice({ kind, children }: { readonly kind: "info" | "warn" | "error"; readonly children: ReactNode }) {
  const icon = kind === "error" ? "✗" : kind === "warn" ? "⚠" : "ℹ";
  return (
    <p className={`notice notice--${kind}`} role={kind === "error" ? "alert" : undefined}>
      <span aria-hidden="true">{icon}</span> {children}
    </p>
  );
}

/** A primary action that runs outside this page: shown disabled with the reason next to it. */
export function AutoAction({ id, label, reason }: { readonly id: string; readonly label: string; readonly reason: string }) {
  return (
    <div className="primary-row">
      <button type="button" className="primary" disabled aria-describedby={id} data-primary-object="primary-action">
        {label}
      </button>
      <p id={id} className="hint">
        {reason}
      </p>
    </div>
  );
}

export function shortHash(sha: string | null): string {
  return sha ? `${sha.slice(0, 12)}…` : "–";
}

export function percent(success: number): string {
  return `${String(Math.round(success * 100))}%`;
}

export function clip(s: string, max = 20_000): string {
  return s.length > max ? `${s.slice(0, max)}\n…` : s;
}
