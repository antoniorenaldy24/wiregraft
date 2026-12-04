/// <reference types="node" />
/**
 * Test fixtures: the sample replay log, and schema-valid certificate and promotion record envelopes whose
 * hashes are computed the way wg-controller names them (SHA-256 of the decoded payload bytes).
 */
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

import type { GraftEvidence, PromotionRecord, SseEvent } from "../contracts";

/** The ui/ directory (vitest runs from it; under jsdom `import.meta.url` is not a file URL). */
export const ROOT = [process.cwd(), path.join(process.cwd(), "ui")].find((d) => fs.existsSync(path.join(d, "public", "replay", "index.json"))) ?? process.cwd();
export const SAMPLE_LOG_PATH = path.join(ROOT, "public", "replay", "sample-sandbox-run.jsonl");
export const SAMPLE_CERT_PLACEHOLDER = "1".repeat(64);
export const SAMPLE_PROMO_PLACEHOLDER = "2".repeat(64);
export const ROOM_SESSION = "room-1:7f3a9c21";
export const GRAFT_ID = "graft-20261203-001";
export const PAIRING = "K7M2QX";
export const AUDIENCE = "sandbox-room-1";
export const ROOM_TOKEN = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";

const h = (s: string) => createHash("sha256").update(s).digest("hex");

export function sampleLogText(): string {
  return fs.readFileSync(SAMPLE_LOG_PATH, "utf8");
}

export function sampleEvents(replace: { cert?: string; promo?: string } = {}): SseEvent[] {
  let text = sampleLogText();
  if (replace.cert) text = text.split(SAMPLE_CERT_PLACEHOLDER).join(replace.cert);
  if (replace.promo) text = text.split(SAMPLE_PROMO_PLACEHOLDER).join(replace.promo);
  return text
    .split("\n")
    .filter((l) => l.trim() !== "")
    .map((l) => JSON.parse(l) as SseEvent);
}

export function graftEvidence(overrides: Partial<GraftEvidence> = {}): GraftEvidence {
  return {
    graft_id: GRAFT_ID,
    semantic_ir_sha256: h("semantic-ir"),
    tier: "NORMALIZE",
    interpreter: { module_sha256: h("module"), interpreter_cert_sha256: h("interp-cert"), abi_path: "R" },
    plugin_config_sha256: { OFF: h("cfg-off"), OBSERVE: h("cfg-observe"), ENFORCE: h("cfg-enforce") },
    envoy_effective_config_sha256: h("envoy-config"),
    runtime: {
      envoy_image_digest: `sha256:${h("envoy-image")}`,
      envoy_build_version: "1.39.1",
      v8_version: "13.0",
      runtime_guard_forward_added_data_on_continue: true,
      normalization_policy_sha256: h("norm-policy"),
      response_normalization_sha256: h("resp-norm"),
    },
    openapi_spec_sha256: h("openapi"),
    media_types: ["application/json"],
    route_scope: { method: "POST", path: "/api/v1/items" },
    audience: { envoy_cluster: AUDIENCE, listener: "ingress_http" },
    backend: { image_digest: `sha256:${h("backend")}`, commit: "abc1234", label: "our-test-backend" },
    verification: {
      seed_source: "verifier_csprng",
      seed: 20261203,
      n_iid: 10000,
      n_directed: 412,
      n_corpus: 57,
      counterexamples: 0,
      iid_upper_bound_95: "3/10000",
      envoy_diff_mismatches: 0,
      backend_diff_failures: 0,
      framing_violations: 0,
      matrix_cells: { passed: 48, envoy_rejects: 6 },
      modes_tested: ["OBSERVE", "ENFORCE"],
      parsers_checked: ["serde_json", "python-json"],
      unsupported_schema_keywords: [],
    },
    corpus: { provenance: "synthetic_sandbox", corpus_sha256: h("corpus"), count: 57 },
    schema_amendment: null,
    lifecycle: { not_before: "2026-12-03T09:00:00Z", expires_at: "2026-12-04T09:00:00Z", max_renewals: 2, renewal_key: "graft-20261203-001" },
    nonce: "0123456789abcdef0123456789abcdef",
    ...overrides,
  };
}

export function promotionRecord(certSha: string, overrides: Partial<PromotionRecord> = {}): PromotionRecord {
  return {
    cert_sha256: certSha,
    profile: "demo",
    window_s: 20,
    requests_seen: 320,
    would_act_decided: 96,
    vetoes: 0,
    accepted_not_acted: 223,
    undetermined: 1,
    aborted: 0,
    healthy_per_scope: [{ method: "POST", media_type: "application/json", count: 223 }],
    distinct_client_sources: 3,
    traffic_label: "synthetic",
    ts: "2026-12-03T10:15:22Z",
    ...overrides,
  };
}

export interface BuiltEnvelope {
  readonly sha256: string;
  readonly envelope: { payloadType: string; payload: string; signatures: { keyid: string; sig: string }[] };
}

export function envelope(payloadType: string, payload: unknown, keyid = "test-key"): BuiltEnvelope {
  const bytes = Buffer.from(JSON.stringify(payload), "utf8");
  return {
    sha256: createHash("sha256").update(bytes).digest("hex"),
    envelope: { payloadType, payload: bytes.toString("base64"), signatures: [{ keyid, sig: Buffer.from("not-a-real-signature").toString("base64") }] },
  };
}

export function certEnvelope(ev: GraftEvidence = graftEvidence()): BuiltEnvelope {
  return envelope("application/vnd.wiregraft.graft-evidence.v4+json", ev, "wg-verifier-test");
}

export function promotionEnvelope(rec: PromotionRecord): BuiltEnvelope {
  return envelope("application/vnd.wiregraft.promotion-record.v1+json", rec, "wg-ledger-test");
}

let seq = 1000;
/** A minimal valid event for unit tests. */
export function ev(type: SseEvent["type"], fields: Partial<SseEvent> = {}): SseEvent {
  seq += 1;
  return { seq, ts: "2026-12-03T10:15:00Z", room_session: ROOM_SESSION, type, label: "Live", ...fields };
}
