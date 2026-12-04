/// <reference types="node" />
/**
 * An in-memory stand-in for wg-api with the same HTTP contract as `crates/wg-controller/src/api.rs`:
 * Bearer room tokens, `{error, status, check, detail}` rejections, `text/event-stream` framing
 * (`id`/`event`/`data`) with `Last-Event-ID` resume. It also serves `public/replay/*` like a static host.
 */
import fs from "node:fs";
import path from "node:path";

import type { SseEvent } from "../contracts";
import { AUDIENCE, PAIRING, ROOM_SESSION, ROOM_TOKEN, ROOT } from "./fixtures";

export interface RecordedRequest {
  readonly method: string;
  readonly path: string;
  readonly headers: Readonly<Record<string, string>>;
  readonly body: string | null;
}

type Reply = { status: number; body?: unknown; text?: string; contentType?: string };
type Handler = (req: RecordedRequest) => Reply | Promise<Reply>;

interface OpenStream {
  readonly controller: ReadableStreamDefaultController<Uint8Array>;
  readonly room: string | null;
  closed: boolean;
}

const enc = new TextEncoder();

export function frame(e: SseEvent): string {
  return `id: ${String(e.seq)}\nevent: ${e.type}\ndata: ${JSON.stringify(e)}\n\n`;
}

function headersOf(init: RequestInit | undefined): Record<string, string> {
  const out: Record<string, string> = {};
  const h = init?.headers;
  if (!h) return out;
  if (h instanceof Headers) {
    h.forEach((v, k) => {
      out[k.toLowerCase()] = v;
    });
  } else if (Array.isArray(h)) {
    for (const [k, v] of h) out[k.toLowerCase()] = v;
  } else {
    for (const [k, v] of Object.entries(h)) out[k.toLowerCase()] = v;
  }
  return out;
}

export function reject(status: number, code: string, check: number, detail: string): Reply {
  return { status, body: { error: code, status, check, detail } };
}

export class FakeWgApi {
  readonly requests: RecordedRequest[] = [];
  readonly log: SseEvent[] = [];
  healthy = true;
  /** Override any `METHOD /path` with a handler. */
  readonly routes = new Map<string, Handler>();
  private streams: OpenStream[] = [];
  private claimed = false;

  constructor() {
    this.routes.set("POST /api/v1/sandbox/rooms", () => {
      if (this.claimed) return reject(429, "RATE_LIMITED", 0, "one active room per IP");
      this.claimed = true;
      return { status: 200, body: { room_session: ROOM_SESSION, pairing_code: PAIRING, audience: AUDIENCE, room_token: ROOM_TOKEN } };
    });
    for (const a of ["break", "retire"]) {
      this.routes.set(`POST /api/v1/sandbox/room-1/${a}`, (r) => (this.authorized(r) ? { status: 202, body: a === "break" ? { state: "pushing", version_info: "v1", mode: "OBSERVE" } : { state: "probing", k: 0, of: 3 } } : reject(401, "UNAUTHORIZED", 0, "a room token is required")));
    }
    this.routes.set("POST /api/v1/sandbox/room-1/probe", (r) =>
      this.authorized(r) ? { status: 200, body: { graft_id: "graft-20261203-001", mode: "ENFORCE", healthy: true, drift: true, near_miss: true } } : reject(401, "UNAUTHORIZED", 0, "a room token is required"),
    );
    this.routes.set("POST /api/v1/sandbox/room-1/cheat", (r) =>
      this.authorized(r) ? reject(403, "TIER_MISMATCH", 2, "tier() re-derived REFUSE, the certificate says NORMALIZE") : reject(401, "UNAUTHORIZED", 0, "a room token is required"),
    );
    this.routes.set("POST /api/v1/approvals", () => ({ status: 202, body: { state: "pushing", version_info: "v2", mode: "ENFORCE" } }));
  }

  authorized(r: RecordedRequest): boolean {
    return r.headers.authorization === `Bearer ${ROOM_TOKEN}`;
  }

  last(method: string, p: string): RecordedRequest | undefined {
    return [...this.requests].reverse().find((r) => r.method === method && r.path === p);
  }

  /** Append events to the server log and push them to every open stream that may see them. */
  emit(events: readonly SseEvent[]): void {
    for (const e of events) {
      this.log.push(e);
      for (const s of this.streams) {
        if (!s.closed && (e.room_session === null || e.room_session === s.room)) s.controller.enqueue(enc.encode(frame(e)));
      }
    }
  }

  /** End every open stream, as wg-api does after 10 minutes. */
  endStreams(): void {
    for (const s of this.streams) {
      if (!s.closed) {
        s.closed = true;
        s.controller.close();
      }
    }
    this.streams = [];
  }

  get openStreams(): number {
    return this.streams.filter((s) => !s.closed).length;
  }

  readonly fetch = async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const url = new URL(input instanceof Request ? input.url : String(input), "http://ui.test/");
    const req: RecordedRequest = {
      method: (init?.method ?? "GET").toUpperCase(),
      path: url.pathname,
      headers: headersOf(init),
      body: typeof init?.body === "string" ? init.body : null,
    };
    this.requests.push(req);
    if (req.path === "/healthz") {
      return this.healthy ? new Response("ok", { status: 200, headers: { "content-type": "text/plain" } }) : new Response("", { status: 503 });
    }
    if (req.method === "GET" && req.path === "/api/v1/events") return this.stream(req, init?.signal ?? null);
    if (req.method === "GET" && req.path.startsWith("/replay/")) return this.staticFile(req.path);
    const handler = this.routes.get(`${req.method} ${req.path}`);
    if (!handler) return json(404, { error: "NOT_FOUND", status: 404, check: 0, detail: "no such endpoint" });
    const r = await handler(req);
    if (r.text !== undefined) return new Response(r.text, { status: r.status, headers: { "content-type": r.contentType ?? "text/plain" } });
    return json(r.status, r.body ?? null);
  };

  private stream(req: RecordedRequest, signal: AbortSignal | null): Response {
    const room = this.authorized(req) ? ROOM_SESSION : null;
    const after = req.headers["last-event-id"] !== undefined ? Number(req.headers["last-event-id"]) : null;
    let entry: OpenStream | null = null;
    const body = new ReadableStream<Uint8Array>({
      start: (controller) => {
        entry = { controller, room, closed: false };
        this.streams.push(entry);
        for (const e of this.log) {
          if ((after === null || e.seq > after) && (e.room_session === null || e.room_session === room)) controller.enqueue(enc.encode(frame(e)));
        }
      },
      cancel: () => {
        if (entry) entry.closed = true;
      },
    });
    signal?.addEventListener("abort", () => {
      if (entry && !entry.closed) {
        entry.closed = true;
        entry.controller.error(new DOMException("aborted", "AbortError"));
      }
    });
    return new Response(body, { status: 200, headers: { "content-type": "text/event-stream" } });
  }

  private staticFile(p: string): Response {
    const rel = p.replace(/^\/+/, "");
    if (!/^replay\/[A-Za-z0-9._/-]+$/.test(rel) || rel.includes("..")) return new Response("", { status: 404 });
    const file = path.join(ROOT, "public", rel);
    if (!fs.existsSync(file)) return new Response("not found", { status: 404 });
    return new Response(fs.readFileSync(file, "utf8"), { status: 200, headers: { "content-type": rel.endsWith(".json") ? "application/json" : "application/x-ndjson" } });
  }
}

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}
