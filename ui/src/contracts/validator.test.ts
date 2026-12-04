/// <reference types="node" />
import fs from "node:fs";
import path from "node:path";

import Ajv2020 from "ajv/dist/2020.js";
import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { certEnvelope, graftEvidence, promotionRecord, ROOT, sampleEvents } from "../test/fixtures";
import { parseApproval, parseGraftEvidence, parsePromotionRecord, parseSseEvent, registry, type Approval } from ".";
import { isDateTime, SchemaRegistry } from "./validator";

const SCHEMAS = path.resolve(ROOT, "..", "schemas");
const load = (n: string): unknown => JSON.parse(fs.readFileSync(path.join(SCHEMAS, n), "utf8"));
const ID = "https://wiregraft.dev/schemas/";

/** The reference validator for the differential tests (Ajv, draft 2020-12, same date-time rule). */
function ajv() {
  const a = new Ajv2020({ strictSchema: true, strictTypes: false, strictRequired: false, allErrors: false });
  a.addFormat("date-time", { type: "string", validate: isDateTime });
  for (const n of ["graft-ir.v2.json", "sse-event.json", "approval.json", "graft-cert.json", "promotion-record.json"]) a.addSchema(load(n) as object);
  const get = (ref: string) => {
    const f = a.getSchema(ref);
    if (!f) throw new Error(ref);
    return (x: unknown): boolean => f(x) === true;
  };
  return {
    sseEvent: get(`${ID}sse-event.json`),
    approval: get(`${ID}approval.json`),
    graftEvidence: get(`${ID}graft-cert.json#/$defs/GraftEvidence`),
    promotionRecord: get(`${ID}promotion-record.json#/$defs/PromotionRecord`),
  };
}

const ref = ajv();

const demoApproval: Approval = {
  phase: "PROMOTE_ENFORCE",
  cert_sha256: "a".repeat(64),
  plugin_config_sha256: "b".repeat(64),
  promotion_record_sha256: "c".repeat(64),
  approver_class: "sandbox_demo",
  approver_id: "demo-0123456789abcdef",
  audience: "sandbox-room-1",
  catalog_only: true,
  room_session: "room-1:7f3a9c21",
  pairing_code: "K7M2QX",
  ts: "2026-12-03T10:15:30.123Z",
  nonce: "0123456789abcdef0123456789abcdef",
};

describe("schema registry", () => {
  it("accepts every canonical schema (all keywords supported)", () => {
    expect(() => registry.validator(`${ID}graft-cert.json#/$defs/GraftEvidence`)).not.toThrow();
  });

  it("is fail-closed on keywords, formats and $refs it does not know", () => {
    const base = { $id: "https://wiregraft.dev/schemas/t.json", type: "object" };
    expect(() => new SchemaRegistry([{ ...base, patternProperties: {} }])).toThrow(/unsupported keyword/);
    expect(() => new SchemaRegistry([{ ...base, properties: { a: { format: "email" } } }])).toThrow(/unsupported format/);
    expect(() => new SchemaRegistry([{ ...base, properties: { a: { $ref: "other.json#/x" } } }])).toThrow(/unresolvable/);
    expect(() => new SchemaRegistry([{ ...base, properties: { a: { $id: "x" } } }])).toThrow(/nested \$id/);
    expect(() => new SchemaRegistry([{ type: "object" }])).toThrow(/\$id/);
  });
});

describe("sse-event.json", () => {
  it("accepts every event of the sample log", () => {
    for (const e of sampleEvents()) expect(parseSseEvent(e).ok, JSON.stringify(e)).toBe(true);
  });

  it.each([
    ["missing seq", { ts: "2026-12-03T10:15:00Z", room_session: null, type: "incident", label: "Live" }],
    ["unknown field", { seq: 1, ts: "2026-12-03T10:15:00Z", room_session: null, type: "incident", label: "Live", raw_body: "x" }],
    ["unknown type", { seq: 1, ts: "2026-12-03T10:15:00Z", room_session: null, type: "hack", label: "Live" }],
    ["bad label", { seq: 1, ts: "2026-12-03T10:15:00Z", room_session: null, type: "incident", label: "Simulated" }],
    ["bad date", { seq: 1, ts: "2026-13-03T10:15:00Z", room_session: null, type: "incident", label: "Live" }],
    ["negative seq", { seq: -1, ts: "2026-12-03T10:15:00Z", room_session: null, type: "incident", label: "Live" }],
    ["fractional seq", { seq: 1.5, ts: "2026-12-03T10:15:00Z", room_session: null, type: "incident", label: "Live" }],
    ["success above 1", { seq: 1, ts: "2026-12-03T10:15:00Z", room_session: null, type: "incident", label: "Live", kpi: { affected: { success: 1.2, n: 1 }, unaffected: { success: 1, n: 1 } } }],
    ["blended kpi", { seq: 1, ts: "2026-12-03T10:15:00Z", room_session: null, type: "incident", label: "Live", kpi: { total: { success: 0.5, n: 1 } } }],
    ["detail array", { seq: 1, ts: "2026-12-03T10:15:00Z", room_session: null, type: "incident", label: "Live", detail: [] }],
  ])("refuses an event with %s", (_name, e) => {
    expect(parseSseEvent(e).ok).toBe(false);
    expect(ref.sseEvent(e)).toBe(false);
  });
});

describe("approval.json", () => {
  it("accepts the in-app sandbox_demo A2 approval", () => {
    expect(parseApproval(demoApproval).ok).toBe(true);
  });

  it.each<[string, Record<string, unknown>]>([
    ["a signature on sandbox_demo", { signature: { keyid: "k", sig: "AAAA" } }],
    ["no pairing code", { pairing_code: undefined }],
    ["a pairing code with I", { pairing_code: "IIIIII" }],
    ["catalog_only false", { catalog_only: false }],
    ["a non-sandbox audience", { audience: "prod-cluster" }],
    ["no promotion record on A2", { promotion_record_sha256: undefined }],
    ["the empty-input SHA-256", { cert_sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855" }],
    ["an uppercase hash", { plugin_config_sha256: "B".repeat(64) }],
    ["a short nonce", { nonce: "abc" }],
    ["a bad room session", { room_session: "room-x:zz" }],
  ])("refuses %s", (_name, patch) => {
    const a: Record<string, unknown> = { ...demoApproval, ...patch };
    for (const [k, v] of Object.entries(patch)) if (v === undefined) Reflect.deleteProperty(a, k);
    expect(parseApproval(a).ok).toBe(false);
    expect(ref.approval(a)).toBe(false);
  });

  it("refuses an A1 that carries a promotion record and an auto_demo with a pairing code", () => {
    expect(parseApproval({ ...demoApproval, phase: "ENTER_OBSERVE" }).ok).toBe(false);
    const auto = { ...demoApproval, phase: "ENTER_OBSERVE", approver_class: "auto_demo", catalog_only: undefined, room_session: undefined, promotion_record_sha256: undefined };
    for (const k of ["catalog_only", "room_session", "promotion_record_sha256"]) Reflect.deleteProperty(auto, k);
    expect(parseApproval(auto).ok).toBe(false);
    Reflect.deleteProperty(auto, "pairing_code");
    expect(parseApproval(auto).ok).toBe(true);
  });
});

describe("DSSE payload $defs", () => {
  it("accepts the fixture certificate and promotion record", () => {
    expect(parseGraftEvidence(graftEvidence()).ok).toBe(true);
    expect(parsePromotionRecord(promotionRecord(certEnvelope().sha256)).ok).toBe(true);
  });

  it("refuses a certificate with a counterexample and a signed record with vetoes", () => {
    const ev = graftEvidence();
    expect(parseGraftEvidence({ ...ev, verification: { ...ev.verification, counterexamples: 1 } }).ok).toBe(false);
    expect(parseGraftEvidence({ ...ev, tier: "REFUSE" }).ok).toBe(false);
    expect(parsePromotionRecord({ ...promotionRecord("a".repeat(64)), vetoes: 2 }).ok).toBe(false);
  });
});

// ------------------------------------------------------------------------------------------------
// Differential: the interpreter agrees with Ajv on arbitrary mutations of valid documents.

type Doc = Record<string, unknown>;

const mutation = fc.oneof(
  fc.record({ kind: fc.constant("delete" as const), pick: fc.nat() }),
  fc.record({ kind: fc.constant("set" as const), pick: fc.nat(), value: fc.jsonValue({ maxDepth: 2 }) }),
  fc.record({ kind: fc.constant("add" as const), key: fc.string({ maxLength: 8 }), value: fc.jsonValue({ maxDepth: 1 }) }),
  fc.record({ kind: fc.constant("deep" as const), pick: fc.nat(), inner: fc.nat(), value: fc.jsonValue({ maxDepth: 1 }) }),
);

type Mutation = typeof mutation extends fc.Arbitrary<infer M> ? M : never;

function mutate(doc: Doc, muts: readonly Mutation[]): unknown {
  const d: Doc = structuredClone(doc);
  for (const m of muts) {
    const keys = Object.keys(d);
    if (m.kind === "add") {
      // An own property even for "__proto__", as JSON.parse would create it.
      Object.defineProperty(d, m.key, { value: m.value, enumerable: true, writable: true, configurable: true });
      continue;
    }
    if (keys.length === 0) continue;
    const k = keys[m.pick % keys.length] ?? "";
    if (m.kind === "delete") Reflect.deleteProperty(d, k);
    else if (m.kind === "set") d[k] = m.value;
    else {
      const inner = d[k];
      if (inner && typeof inner === "object" && !Array.isArray(inner)) {
        const ik = Object.keys(inner);
        const target = ik[m.inner % Math.max(1, ik.length)];
        if (target !== undefined) (inner as Doc)[target] = m.value;
      }
    }
  }
  return d;
}

describe("differential against Ajv", () => {
  const events = sampleEvents() as unknown as Doc[];
  const cases: [string, readonly Doc[], (x: unknown) => boolean, (x: unknown) => boolean][] = [
    ["sse-event", events, (x) => parseSseEvent(x).ok, ref.sseEvent],
    ["approval", [demoApproval], (x) => parseApproval(x).ok, ref.approval],
    ["GraftEvidence", [graftEvidence() as unknown as Doc], (x) => parseGraftEvidence(x).ok, ref.graftEvidence],
    ["PromotionRecord", [promotionRecord("d".repeat(64)) as unknown as Doc], (x) => parsePromotionRecord(x).ok, ref.promotionRecord],
  ];
  it.each(cases)("%s: same verdict on mutated documents", (_name, bases, mine, theirs) => {
    fc.assert(
      fc.property(fc.nat({ max: bases.length - 1 }), fc.array(mutation, { maxLength: 4 }), (i, muts) => {
        const doc = mutate(bases[i] ?? {}, muts);
        expect(mine(doc)).toBe(theirs(doc));
      }),
      { numRuns: 600, seed: 20261203 },
    );
  });

  it("same verdict on arbitrary JSON", () => {
    fc.assert(
      fc.property(fc.jsonValue({ maxDepth: 3 }), (x) => {
        expect(parseSseEvent(x).ok).toBe(ref.sseEvent(x));
        expect(parseApproval(x).ok).toBe(ref.approval(x));
      }),
      { numRuns: 400, seed: 7 },
    );
  });
});

describe("date-time", () => {
  it("follows RFC 3339 with calendar checks", () => {
    for (const ok of ["2026-12-03T10:15:00Z", "2026-12-03T10:15:00.120Z", "2024-02-29T23:59:60Z", "2026-12-03T10:15:00+07:00"]) expect(isDateTime(ok), ok).toBe(true);
    for (const bad of ["2026-02-29T00:00:00Z", "2026-12-03 10:15:00Z", "2026-12-03T24:00:00Z", "2026-12-03T10:15:00", "2026-12-03T10:15:00+24:00"]) expect(isDateTime(bad), bad).toBe(false);
  });
});
