/**
 * Client for the public and room endpoints of wg-api (`crates/wg-controller/src/api.rs`, design §8.4).
 *
 * - wg-api is reached on the UI's own origin (same reverse proxy). It sends no CORS headers.
 * - `POST /api/v1/sandbox/rooms` returns `{room_session, pairing_code, audience, room_token}`. wg-api
 *   authenticates room calls with `Authorization: Bearer <room_token>` (it never sets a cookie). The token is
 *   kept in a private field of this object only: never rendered, logged, persisted or put in a URL.
 * - Errors are `{error, status, check, detail}` (`Reject::to_json`); `check` is the Layer 2 check number.
 */
import type { Approval } from "../contracts";

export const ROOM_SESSION = /^room-[0-9]+:[0-9a-f]{4,}$/;
export const PAIRING_CODE = /^[A-HJ-NP-Z2-9]{6}$/;
export const SANDBOX_AUDIENCE = /^sandbox-room-[0-9]+$/;
const ROOM_TOKEN = /^[A-Za-z0-9_-]{16,256}$/;
const HEX64 = /^[0-9a-f]{64}$/;
/** wg-api path parameters: one segment of `[A-Za-z0-9_-]`. */
const SEGMENT = /^[A-Za-z0-9_-]{1,128}$/;
export const MAX_RESPONSE_BYTES = 1024 * 1024;

export interface ApiError {
  readonly status: number;
  readonly code: string;
  /** Layer 2 check number (1–11), 0 outside Layer 2. */
  readonly check: number;
  readonly detail: string;
}

export type ApiResult<T> = { readonly ok: true; readonly status: number; readonly value: T } | { readonly ok: false; readonly error: ApiError };

export interface RoomInfo {
  readonly roomSession: string;
  /** Path segment of the room endpoints, e.g. `room-1` for `room-1:7f3a`. */
  readonly roomId: string;
  readonly pairingCode: string;
  readonly audience: string;
}

export type RoomAction = "break" | "probe" | "cheat" | "retire";

export interface ProbeResult {
  readonly graftId: string | null;
  readonly mode: string | null;
  readonly healthy: boolean | null;
  readonly drift: boolean | null;
  readonly nearMiss: boolean | null;
}

export interface ActionAccepted {
  /** e.g. `pushing`, `probing`, `awaiting_approver`. */
  readonly state: string | null;
  readonly mode: string | null;
  readonly k: number | null;
  readonly of: number | null;
}

export interface GraftView {
  readonly graftId: string;
  readonly state: string | null;
  readonly mode: string | null;
  readonly tier: string | null;
  readonly certSha256: string | null;
  readonly expiresAt: string | null;
  readonly behaviorSentence: string | null;
  readonly label: string | null;
}

type Json = Readonly<Record<string, unknown>>;

function isJsonObject(v: unknown): v is Json {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function s(o: Json, k: string, max = 4_000): string | null {
  const v = o[k];
  return typeof v === "string" ? (v.length > max ? `${v.slice(0, max)}…` : v) : null;
}

function n(o: Json, k: string): number | null {
  const v = o[k];
  return typeof v === "number" && Number.isInteger(v) ? v : null;
}

function b(o: Json, k: string): boolean | null {
  const v = o[k];
  return typeof v === "boolean" ? v : null;
}

const NETWORK: ApiError = { status: 0, code: "NETWORK", check: 0, detail: "wg-api is not reachable" };

export function toApiError(status: number, body: unknown): ApiError {
  if (isJsonObject(body) && typeof body.error === "string") {
    return { status, code: body.error.slice(0, 80), check: n(body, "check") ?? 0, detail: s(body, "detail", 1_000) ?? "" };
  }
  return { status, code: `HTTP_${String(status)}`, check: 0, detail: "the response is not a wg-api error object" };
}

export interface ApiClientOptions {
  /** Origin-relative prefix of wg-api, `""` when it is served at the UI's origin root. */
  readonly base?: string;
  readonly fetchImpl?: typeof fetch;
}

export class WgApiClient {
  readonly base: string;
  private readonly doFetch: typeof fetch;
  #token: string | null = null;
  #room: RoomInfo | null = null;

  constructor(opts: ApiClientOptions = {}) {
    this.base = (opts.base ?? "").replace(/\/+$/, "");
    this.doFetch = opts.fetchImpl ?? globalThis.fetch.bind(globalThis);
  }

  get room(): RoomInfo | null {
    return this.#room;
  }

  /** Headers for room-scoped calls (also used by the event stream). Empty without a room. */
  authHeaders(): Record<string, string> {
    return this.#token ? { authorization: `Bearer ${this.#token}` } : {};
  }

  /** Drop the room token and pairing code from memory. */
  forgetRoom(): void {
    this.#token = null;
    this.#room = null;
  }

  url(path: string): string {
    return `${this.base}${path}`;
  }

  private async call(method: "GET" | "POST", path: string, init: { headers?: Record<string, string>; body?: string } = {}): Promise<ApiResult<unknown>> {
    let res: Response;
    try {
      res = await this.doFetch(this.url(path), {
        method,
        headers: { accept: "application/json", ...init.headers },
        ...(init.body !== undefined ? { body: init.body } : {}),
        cache: "no-store",
        credentials: "omit",
        redirect: "error",
      });
    } catch {
      return { ok: false, error: NETWORK };
    }
    let text: string;
    try {
      text = await res.text();
    } catch {
      return { ok: false, error: { ...NETWORK, status: res.status, detail: "the response body could not be read" } };
    }
    if (text.length > MAX_RESPONSE_BYTES) return { ok: false, error: { status: res.status, code: "RESPONSE_TOO_LARGE", check: 0, detail: "" } };
    let body: unknown = null;
    if ((res.headers.get("content-type") ?? "").includes("application/json")) {
      try {
        body = JSON.parse(text);
      } catch {
        body = null;
      }
    }
    if (res.status >= 400 || !res.ok) return { ok: false, error: toApiError(res.status, body) };
    return { ok: true, status: res.status, value: body };
  }

  /** `GET /healthz` answers `ok` (text/plain). */
  async health(): Promise<boolean> {
    try {
      const res = await this.doFetch(this.url("/healthz"), { cache: "no-store", credentials: "omit", redirect: "error" });
      return res.ok && (await res.text()).trim() === "ok";
    } catch {
      return false;
    }
  }

  /** `POST /api/v1/sandbox/rooms`: claim a room. The token stays inside this object. */
  async claimRoom(): Promise<ApiResult<RoomInfo>> {
    const r = await this.call("POST", "/api/v1/sandbox/rooms");
    if (!r.ok) return r;
    const o = isJsonObject(r.value) ? r.value : {};
    const roomSession = s(o, "room_session", 80);
    const pairingCode = s(o, "pairing_code", 6);
    const audience = s(o, "audience", 80);
    const token = s(o, "room_token", 256);
    const roomId = roomSession?.split(":")[0] ?? "";
    if (!roomSession || !ROOM_SESSION.test(roomSession) || !pairingCode || !PAIRING_CODE.test(pairingCode) || !audience || !SANDBOX_AUDIENCE.test(audience) || !token || !ROOM_TOKEN.test(token) || !SEGMENT.test(roomId)) {
      return { ok: false, error: { status: r.status, code: "BAD_ROOM_RESPONSE", check: 0, detail: "the room claim response does not have the expected shape" } };
    }
    this.#token = token;
    this.#room = { roomSession, roomId, pairingCode, audience };
    return { ok: true, status: r.status, value: this.#room };
  }

  private async roomCall(action: RoomAction): Promise<ApiResult<unknown>> {
    const room = this.#room;
    if (!room || !this.#token) return { ok: false, error: { status: 0, code: "NO_ROOM", check: 0, detail: "claim a room first" } };
    return this.call("POST", `/api/v1/sandbox/${encodeURIComponent(room.roomId)}/${action}`, { headers: this.authHeaders() });
  }

  /** `POST /sandbox/{room}/break` (202): the catalog graft enters the dry run with the demo's automatic A1. */
  async breakRoom(): Promise<ApiResult<ActionAccepted>> {
    return this.accepted(await this.roomCall("break"));
  }

  /** `POST /sandbox/{room}/retire` (202): start the retire probe. */
  async retire(): Promise<ApiResult<ActionAccepted>> {
    return this.accepted(await this.roomCall("retire"));
  }

  /** `POST /sandbox/{room}/probe` (200): one manual canary trio through the room's Envoy. Takes no body. */
  async probe(): Promise<ApiResult<ProbeResult>> {
    const r = await this.roomCall("probe");
    if (!r.ok) return r;
    const o = isJsonObject(r.value) ? r.value : {};
    return { ok: true, status: r.status, value: { graftId: s(o, "graft_id", 128), mode: s(o, "mode", 20), healthy: b(o, "healthy"), drift: b(o, "drift"), nearMiss: b(o, "near_miss") } };
  }

  /**
   * `POST /sandbox/{room}/cheat`: the controller runs the real Layer 2 on a fixed REFUSE IR and answers with
   * its rejection. The returned error is the real one; nothing is canned in the UI.
   */
  async cheat(): Promise<ApiResult<unknown>> {
    return this.roomCall("cheat");
  }

  /**
   * `POST /api/v1/approvals` with a `sandbox_demo` approval. wg-api takes the demo session identity from the
   * `x-wg-demo-session` header, and Layer 2 requires `approver_id` to equal it.
   */
  async submitDemoApproval(approval: Approval, demoSession: string): Promise<ApiResult<ActionAccepted>> {
    if (!this.#token) return { ok: false, error: { status: 0, code: "NO_ROOM", check: 0, detail: "claim a room first" } };
    if (approval.approver_id !== demoSession) return { ok: false, error: { status: 0, code: "BAD_APPROVAL", check: 0, detail: "approver_id must equal the demo session" } };
    const r = await this.call("POST", "/api/v1/approvals", {
      headers: { ...this.authHeaders(), "content-type": "application/json", "x-wg-demo-session": demoSession },
      body: JSON.stringify(approval),
    });
    return this.accepted(r);
  }

  /** `GET /api/v1/certs/{sha256}`: a graft certificate or promotion record envelope, by payload hash. */
  async getEnvelope(sha256: string): Promise<ApiResult<unknown>> {
    if (!HEX64.test(sha256)) return { ok: false, error: { status: 0, code: "BAD_HASH", check: 0, detail: "not a SHA-256" } };
    return this.call("GET", `/api/v1/certs/${sha256}`);
  }

  /** `GET /api/v1/grafts/{graft_id}`: the public graft view (behavior sentence, expiry). */
  async getGraft(graftId: string): Promise<ApiResult<GraftView>> {
    if (!SEGMENT.test(graftId)) return { ok: false, error: { status: 0, code: "BAD_GRAFT_ID", check: 0, detail: "not a graft id" } };
    const r = await this.call("GET", `/api/v1/grafts/${graftId}`);
    if (!r.ok) return r;
    const o = isJsonObject(r.value) ? r.value : {};
    return {
      ok: true,
      status: r.status,
      value: {
        graftId: s(o, "graft_id", 128) ?? graftId,
        state: s(o, "state", 40),
        mode: s(o, "mode", 20),
        tier: s(o, "tier", 20),
        certSha256: s(o, "cert_sha256", 64),
        expiresAt: s(o, "expires_at", 40),
        behaviorSentence: s(o, "behavior_sentence", 4_000),
        label: s(o, "label", 20),
      },
    };
  }

  private accepted(r: ApiResult<unknown>): ApiResult<ActionAccepted> {
    if (!r.ok) return r;
    const o = isJsonObject(r.value) ? r.value : {};
    return { ok: true, status: r.status, value: { state: s(o, "state", 40), mode: s(o, "mode", 20), k: n(o, "k"), of: n(o, "of") } };
  }
}
