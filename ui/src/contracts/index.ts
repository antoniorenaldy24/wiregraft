/**
 * The UI's view of the shared contracts (`schemas/*.json`, canonical). Types are generated from the schemas
 * (`npm run gen`); validators interpret the same schema files. Every value that crosses a trust boundary
 * (SSE events, replay files, certificates, promotion records, outgoing approvals) passes through here.
 */
import approvalSchema from "../../../schemas/approval.json";
import graftCertSchema from "../../../schemas/graft-cert.json";
import graftIrSchema from "../../../schemas/graft-ir.v2.json";
import promotionRecordSchema from "../../../schemas/promotion-record.json";
import sseEventSchema from "../../../schemas/sse-event.json";
import type { WireGraftApprovalA1ENTER_OBSERVEA2PROMOTE_ENFORCE } from "../generated/approval";
import type { GraftEvidence as GeneratedGraftEvidence, WireGraftGraftCertificateDSSEEnvelope } from "../generated/graft-cert";
import type { PromotionRecord as GeneratedPromotionRecord, WireGraftPromotionRecordDSSEEnvelope } from "../generated/promotion-record";
import type { WireGraftSSEEventLogEvent } from "../generated/sse-event";
import { SchemaRegistry, type Validation, type ValidationIssue } from "./validator";

export type SseEvent = WireGraftSSEEventLogEvent;
export type EventType = SseEvent["type"];
export type EventLabel = SseEvent["label"];
export type Mode = NonNullable<SseEvent["mode"]>;
export type Tier = NonNullable<SseEvent["tier"]>;
export type Kpi = NonNullable<SseEvent["kpi"]>;
export type Approval = WireGraftApprovalA1ENTER_OBSERVEA2PROMOTE_ENFORCE;
export type GraftCertEnvelope = WireGraftGraftCertificateDSSEEnvelope;
export type GraftEvidence = GeneratedGraftEvidence;
export type PromotionRecordEnvelope = WireGraftPromotionRecordDSSEEnvelope;
export type PromotionRecord = GeneratedPromotionRecord;
export type { Validation, ValidationIssue };

const ID = "https://wiregraft.dev/schemas/";

export const registry = new SchemaRegistry([graftIrSchema, sseEventSchema, approvalSchema, graftCertSchema, promotionRecordSchema]);

const v = {
  sseEvent: registry.validator(`${ID}sse-event.json`),
  approval: registry.validator(`${ID}approval.json`),
  graftCertEnvelope: registry.validator(`${ID}graft-cert.json`),
  graftEvidence: registry.validator(`${ID}graft-cert.json#/$defs/GraftEvidence`),
  promotionEnvelope: registry.validator(`${ID}promotion-record.json`),
  promotionRecord: registry.validator(`${ID}promotion-record.json#/$defs/PromotionRecord`),
};

export type Parsed<T> = { readonly ok: true; readonly value: T } | { readonly ok: false; readonly issue: ValidationIssue };

function parser<T>(check: (x: unknown) => Validation) {
  return (x: unknown): Parsed<T> => {
    const r = check(x);
    return r.ok ? { ok: true, value: x as T } : { ok: false, issue: r.issue };
  };
}

export const parseSseEvent = parser<SseEvent>(v.sseEvent);
export const parseApproval = parser<Approval>(v.approval);
export const parseGraftCertEnvelope = parser<GraftCertEnvelope>(v.graftCertEnvelope);
export const parseGraftEvidence = parser<GraftEvidence>(v.graftEvidence);
export const parsePromotionEnvelope = parser<PromotionRecordEnvelope>(v.promotionEnvelope);
export const parsePromotionRecord = parser<PromotionRecord>(v.promotionRecord);

export function describeIssue(i: ValidationIssue): string {
  return `${i.path}: ${i.message}`;
}

/** Event types in the canonical order of `schemas/sse-event.json`. */
export const EVENT_TYPES: readonly EventType[] = (sseEventSchema.properties.type.enum as EventType[]).slice();
