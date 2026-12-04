import { describe, expect, it } from "vitest";

import { parseApproval } from "../contracts";
import { FakeWgApi, reject } from "../test/fakeWgApi";
import { AUDIENCE, certEnvelope, PAIRING, promotionEnvelope, promotionRecord, ROOM_SESSION, ROOM_TOKEN } from "../test/fixtures";
import { buildDemoApproval, newDemoSessionId, randomHex } from "./approval";
import { toApiError, WgApiClient } from "./client";
import { base64ToBytes, decodeGraftCert, decodePromotionRecord } from "./dsse";

function setup() {
  const fake = new FakeWgApi();
  return { fake, api: new WgApiClient({ fetchImpl: fake.fetch }) };
}

describe("WgApiClient rooms", () => {
  it("claims a room with an anonymous POST and keeps the token private", async () => {
    const { fake, api } = setup();
    const r = await api.claimRoom();
    expect(r).toMatchObject({ ok: true, value: { roomSession: ROOM_SESSION, roomId: "room-1", pairingCode: PAIRING, audience: AUDIENCE } });
    const req = fake.last("POST", "/api/v1/sandbox/rooms");
    expect(req?.headers.authorization).toBeUndefined();
    expect(req?.body).toBeNull();
    // The token is not reachable through the public surface of the client.
    expect(JSON.stringify(api)).not.toContain(ROOM_TOKEN);
    expect(JSON.stringify(api.room)).not.toContain(ROOM_TOKEN);
    expect(Object.values(api)).not.toContain(ROOM_TOKEN);
    expect(api.authHeaders()).toEqual({ authorization: `Bearer ${ROOM_TOKEN}` });
    api.forgetRoom();
    expect(api.authHeaders()).toEqual({});
    expect(api.room).toBeNull();
  });

  it("refuses a malformed claim response and maps rejections", async () => {
    const { fake, api } = setup();
    fake.routes.set("POST /api/v1/sandbox/rooms", () => ({ status: 200, body: { room_session: "room-1:7f3a", pairing_code: "lower!", audience: AUDIENCE, room_token: ROOM_TOKEN } }));
    expect(await api.claimRoom()).toMatchObject({ ok: false, error: { code: "BAD_ROOM_RESPONSE" } });
    expect(api.authHeaders()).toEqual({});
    fake.routes.set("POST /api/v1/sandbox/rooms", () => reject(409, "ROOM_BUSY", 0, "room-1:aaaa is active"));
    expect(await api.claimRoom()).toEqual({ ok: false, error: { status: 409, code: "ROOM_BUSY", check: 0, detail: "room-1:aaaa is active" } });
  });

  it("calls room actions on /sandbox/{room}/ with the Bearer token", async () => {
    const { fake, api } = setup();
    expect(await api.breakRoom()).toMatchObject({ ok: false, error: { code: "NO_ROOM" } });
    await api.claimRoom();
    expect(await api.breakRoom()).toMatchObject({ ok: true, status: 202, value: { state: "pushing", mode: "OBSERVE" } });
    expect(await api.retire()).toMatchObject({ ok: true, status: 202, value: { state: "probing", k: 0, of: 3 } });
    expect(await api.probe()).toEqual({ ok: true, status: 200, value: { graftId: "graft-20261203-001", mode: "ENFORCE", healthy: true, drift: true, nearMiss: true } });
    for (const a of ["break", "retire", "probe"]) {
      const req = fake.last("POST", `/api/v1/sandbox/room-1/${a}`);
      expect(req?.headers.authorization).toBe(`Bearer ${ROOM_TOKEN}`);
      expect(req?.body).toBeNull();
    }
  });

  it("returns the controller's real cheat rejection with its check number", async () => {
    const { api } = setup();
    await api.claimRoom();
    const r = await api.cheat();
    expect(r).toEqual({ ok: false, error: { status: 403, code: "TIER_MISMATCH", check: 2, detail: "tier() re-derived REFUSE, the certificate says NORMALIZE" } });
  });

  it("sends a schema-valid sandbox_demo approval with the demo session header", async () => {
    const { fake, api } = setup();
    const claim = await api.claimRoom();
    if (!claim.ok) throw new Error("claim");
    const session = newDemoSessionId();
    const built = buildDemoApproval({ room: claim.value, certSha256: "a".repeat(64), pluginConfigEnforceSha256: "b".repeat(64), promotionRecordSha256: "c".repeat(64), demoSession: session });
    if (!built.ok) throw new Error(built.reason);
    expect(await api.submitDemoApproval(built.approval, session)).toMatchObject({ ok: true, status: 202, value: { state: "pushing", mode: "ENFORCE" } });
    const req = fake.last("POST", "/api/v1/approvals");
    expect(req?.headers).toMatchObject({ authorization: `Bearer ${ROOM_TOKEN}`, "content-type": "application/json", "x-wg-demo-session": session });
    const body = JSON.parse(req?.body ?? "null") as unknown;
    expect(parseApproval(body).ok).toBe(true);
    expect(body).toMatchObject({ phase: "PROMOTE_ENFORCE", approver_class: "sandbox_demo", approver_id: session, catalog_only: true, room_session: ROOM_SESSION, pairing_code: PAIRING, audience: AUDIENCE });
    // approver_id must equal the authenticated demo session (Layer 2 check 6).
    expect(await api.submitDemoApproval(built.approval, "demo-other")).toMatchObject({ ok: false, error: { code: "BAD_APPROVAL" } });
  });

  it("validates path parameters before building URLs", async () => {
    const { fake, api } = setup();
    expect(await api.getEnvelope("../../etc")).toMatchObject({ ok: false, error: { code: "BAD_HASH" } });
    expect(await api.getGraft("a/b")).toMatchObject({ ok: false, error: { code: "BAD_GRAFT_ID" } });
    expect(fake.requests).toHaveLength(0);
  });

  it("reads non-JSON failures and network errors without throwing", async () => {
    expect(toApiError(502, null)).toEqual({ status: 502, code: "HTTP_502", check: 0, detail: "the response is not a wg-api error object" });
    const api = new WgApiClient({ fetchImpl: () => Promise.reject(new TypeError("offline")) });
    expect(await api.claimRoom()).toMatchObject({ ok: false, error: { status: 0, code: "NETWORK" } });
    expect(await api.health()).toBe(false);
  });
});

describe("approval builder", () => {
  it("uses a 128-bit hex nonce and a UTC timestamp the controller parses", () => {
    expect(randomHex(16)).toMatch(/^[0-9a-f]{32}$/);
    const built = buildDemoApproval({
      room: { roomSession: ROOM_SESSION, roomId: "room-1", pairingCode: PAIRING, audience: AUDIENCE },
      certSha256: "a".repeat(64),
      pluginConfigEnforceSha256: "b".repeat(64),
      promotionRecordSha256: "c".repeat(64),
      demoSession: "demo-1",
      now: new Date("2026-12-03T10:15:30.123Z"),
    });
    expect(built.ok && built.approval.ts).toBe("2026-12-03T10:15:30.123Z");
    expect(built.ok && built.approval.nonce).toMatch(/^[0-9a-f]{32}$/);
  });

  it("refuses to build an approval that would not match the schema", () => {
    const built = buildDemoApproval({
      room: { roomSession: ROOM_SESSION, roomId: "room-1", pairingCode: PAIRING, audience: AUDIENCE },
      certSha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      pluginConfigEnforceSha256: "b".repeat(64),
      promotionRecordSha256: "c".repeat(64),
      demoSession: "demo-1",
    });
    expect(built.ok).toBe(false);
  });
});

describe("DSSE decoding", () => {
  it("decodes a certificate whose payload hash matches and validates the payload", async () => {
    const c = certEnvelope();
    const r = await decodeGraftCert(c.envelope, c.sha256);
    expect(r.ok && r.value.payload.plugin_config_sha256.ENFORCE).toMatch(/^[0-9a-f]{64}$/);
    expect(r.ok && r.value.keyids).toEqual(["wg-verifier-test"]);
  });

  it("refuses a wrong hash, a wrong payload type, bad base64 and an invalid payload", async () => {
    const c = certEnvelope();
    expect(await decodeGraftCert(c.envelope, "f".repeat(64))).toMatchObject({ ok: false, reason: expect.stringContaining("hash") as unknown });
    expect((await decodeGraftCert({ ...c.envelope, payloadType: "text/plain" }, c.sha256)).ok).toBe(false);
    expect((await decodeGraftCert({ ...c.envelope, payload: "@@@" }, c.sha256)).ok).toBe(false);
    const p = promotionEnvelope({ ...promotionRecord(c.sha256), vetoes: 3 } as never);
    expect((await decodePromotionRecord(p.envelope, p.sha256)).ok).toBe(false);
    const good = promotionEnvelope(promotionRecord(c.sha256));
    expect((await decodePromotionRecord(good.envelope, good.sha256)).ok).toBe(true);
    expect(base64ToBytes("abc")).toBeNull();
  });
});
