/**
 * The in-app A2 (`PROMOTE_ENFORCE`) demo approval, per `schemas/approval.json` and Layer 2 check 6/11
 * (`crates/wg-controller/src/gate.rs`):
 *
 * - `approver_class: sandbox_demo`, no signature, `catalog_only: true`, the room's `room_session` and
 *   `pairing_code`, `audience` = the room's `sandbox-room-<n>`;
 * - `approver_id` equals the `x-wg-demo-session` header (the identity wg-api authenticates);
 * - `cert_sha256`, the certificate's `plugin_config_sha256.ENFORCE` and the controller's
 *   `promotion_record_sha256` bind the approval to the exact evidence shown on the card;
 * - `ts` is UTC with a `Z` suffix; `nonce` is 128 random bits as 32 lowercase hex characters.
 *
 * The object is validated against the schema before it is sent.
 */
import { describeIssue, parseApproval, type Approval } from "../contracts";
import type { RoomInfo } from "./client";

export function randomHex(bytes: number): string {
  const b = new Uint8Array(bytes);
  crypto.getRandomValues(b);
  return Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
}

/** A per-page-load identifier for the unauthenticated demo session (not a secret). */
export function newDemoSessionId(): string {
  return `demo-${randomHex(8)}`;
}

export interface DemoApprovalInput {
  readonly room: RoomInfo;
  readonly certSha256: string;
  readonly pluginConfigEnforceSha256: string;
  readonly promotionRecordSha256: string;
  readonly demoSession: string;
  readonly now?: Date;
  readonly nonce?: string;
}

export type BuiltApproval = { readonly ok: true; readonly approval: Approval } | { readonly ok: false; readonly reason: string };

export function buildDemoApproval(input: DemoApprovalInput): BuiltApproval {
  const approval: Approval = {
    phase: "PROMOTE_ENFORCE",
    cert_sha256: input.certSha256,
    plugin_config_sha256: input.pluginConfigEnforceSha256,
    promotion_record_sha256: input.promotionRecordSha256,
    approver_class: "sandbox_demo",
    approver_id: input.demoSession,
    audience: input.room.audience,
    catalog_only: true,
    room_session: input.room.roomSession,
    pairing_code: input.room.pairingCode,
    ts: (input.now ?? new Date()).toISOString(),
    nonce: input.nonce ?? randomHex(16),
  };
  const p = parseApproval(approval);
  return p.ok ? { ok: true, approval } : { ok: false, reason: `the approval does not match approval.json (${describeIssue(p.issue)})` };
}
