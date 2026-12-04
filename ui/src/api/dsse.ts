/**
 * DSSE envelopes from `GET /api/v1/certs/{sha256}`: graft certificates (`schemas/graft-cert.json`) and
 * promotion records (`schemas/promotion-record.json`).
 *
 * `contentSchema` is annotation-only, so the payload is decoded and validated explicitly against
 * `#/$defs/GraftEvidence` / `#/$defs/PromotionRecord`. The UI also checks that the SHA-256 of the decoded
 * payload bytes equals the hash it asked for (the controller names both by that hash). Signatures are not
 * checked here: the browser holds no verifier keys; Layer 2 in the controller checks them.
 */
import {
  describeIssue,
  parseGraftCertEnvelope,
  parseGraftEvidence,
  parsePromotionEnvelope,
  parsePromotionRecord,
  type GraftEvidence,
  type Parsed,
  type PromotionRecord,
} from "../contracts";

export type EnvelopeKind = "graft-cert" | "promotion-record";

export interface DecodedEnvelope<T> {
  readonly kind: EnvelopeKind;
  readonly payloadType: string;
  readonly sha256: string;
  readonly keyids: readonly string[];
  readonly payload: T;
  /** The payload exactly as decoded, for display. */
  readonly payloadText: string;
}

export type DecodeResult<T> = { readonly ok: true; readonly value: DecodedEnvelope<T> } | { readonly ok: false; readonly reason: string };

export function base64ToBytes(b64: string): Uint8Array<ArrayBuffer> | null {
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(b64) || b64.length % 4 !== 0) return null;
  try {
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i);
    return out;
  } catch {
    return null;
  }
}

export async function sha256Hex(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), (x) => x.toString(16).padStart(2, "0")).join("");
}

async function decode<T>(
  kind: EnvelopeKind,
  envelope: unknown,
  expectedSha256: string,
  parseEnvelope: (x: unknown) => Parsed<{ payloadType: string; payload: string; signatures: readonly { keyid: string }[] }>,
  parsePayload: (x: unknown) => Parsed<T>,
): Promise<DecodeResult<T>> {
  const env = parseEnvelope(envelope);
  if (!env.ok) return { ok: false, reason: `the envelope does not match ${kind}.json (${describeIssue(env.issue)})` };
  const bytes = base64ToBytes(env.value.payload);
  if (!bytes) return { ok: false, reason: "the payload is not base64" };
  const sha = await sha256Hex(bytes);
  if (sha !== expectedSha256) return { ok: false, reason: "the payload hash does not match the requested hash" };
  let payloadText: string;
  let json: unknown;
  try {
    payloadText = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    json = JSON.parse(payloadText);
  } catch {
    return { ok: false, reason: "the payload is not UTF-8 JSON" };
  }
  const p = parsePayload(json);
  if (!p.ok) return { ok: false, reason: `the payload does not match ${kind}.json#/$defs (${describeIssue(p.issue)})` };
  return {
    ok: true,
    value: { kind, payloadType: env.value.payloadType, sha256: sha, keyids: env.value.signatures.map((x) => x.keyid), payload: p.value, payloadText },
  };
}

export function decodeGraftCert(envelope: unknown, expectedSha256: string): Promise<DecodeResult<GraftEvidence>> {
  return decode("graft-cert", envelope, expectedSha256, parseGraftCertEnvelope, parseGraftEvidence);
}

export function decodePromotionRecord(envelope: unknown, expectedSha256: string): Promise<DecodeResult<PromotionRecord>> {
  return decode("promotion-record", envelope, expectedSha256, parsePromotionEnvelope, parsePromotionRecord);
}
