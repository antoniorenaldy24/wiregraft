import { describe, expect, it } from "vitest";

import type { SseEvent } from "../contracts";
import { ev } from "../test/fixtures";
import { frame } from "../test/fakeWgApi";
import { backoffMs, MAX_BACKOFF_MS, openEventStream, RECONNECT_AFTER_CLOSE_MS, type StreamStatus } from "./eventStream";

const enc = new TextEncoder();

/** A controllable response body plus the request that opened it. */
class Conn {
  controller!: ReadableStreamDefaultController<Uint8Array>;
  readonly body: ReadableStream<Uint8Array>;
  aborted = false;
  constructor(
    readonly headers: Record<string, string>,
    signal: AbortSignal | null,
  ) {
    this.body = new ReadableStream<Uint8Array>({
      start: (c) => {
        this.controller = c;
      },
    });
    signal?.addEventListener("abort", () => {
      this.aborted = true;
      try {
        this.controller.error(new DOMException("aborted", "AbortError"));
      } catch {
        /* already closed */
      }
    });
  }
  send(text: string) {
    this.controller.enqueue(enc.encode(text));
  }
  end() {
    this.controller.close();
  }
}

function harness(responder?: (n: number) => Response | null) {
  const conns: Conn[] = [];
  const timers: { fn: () => void; ms: number; cleared: boolean }[] = [];
  const events: SseEvent[] = [];
  const statuses: StreamStatus[] = [];
  const invalid: string[] = [];
  const fetchImpl = (async (_url: RequestInfo | URL, init?: RequestInit) => {
    const n = conns.length;
    const conn = new Conn(Object.fromEntries(Object.entries((init?.headers ?? {}) as Record<string, string>)), init?.signal ?? null);
    conns.push(conn);
    const special = responder?.(n);
    if (special) return special;
    return new Response(conn.body, { status: 200, headers: { "content-type": "text/event-stream" } });
  }) as typeof fetch;
  const setTimer = ((fn: () => void, ms: number) => {
    const t = { fn, ms, cleared: false };
    timers.push(t);
    return t as unknown as ReturnType<typeof setTimeout>;
  }) as (fn: () => void, ms: number) => ReturnType<typeof setTimeout>;
  const clearTimer = (h: ReturnType<typeof setTimeout>) => {
    (h as unknown as { cleared: boolean }).cleared = true;
  };
  const handle = (token: () => string | null = () => "tok") =>
    openEventStream({
      url: "/api/v1/events",
      headers: (): Record<string, string> => {
        const t = token();
        return t ? { authorization: `Bearer ${t}` } : {};
      },
      fetchImpl,
      setTimer,
      clearTimer,
      random: () => 1,
      onEvents: (b) => events.push(...b),
      onStatus: (s) => statuses.push(s),
      onInvalid: (m) => invalid.push(m),
    });
  const runTimer = async () => {
    const t = timers.find((x) => !x.cleared);
    if (!t) throw new Error("no pending timer");
    t.cleared = true;
    t.fn();
    await flush();
  };
  return { conns, timers, events, statuses, invalid, handle, runTimer };
}

const flush = async () => {
  for (let i = 0; i < 10; i += 1) await new Promise((r) => setTimeout(r, 0));
};

describe("openEventStream", () => {
  it("sends the room token, validates events, drops duplicates and reports invalid ones", async () => {
    const h = harness();
    h.handle();
    await flush();
    expect(h.conns[0]?.headers).toMatchObject({ accept: "text/event-stream", authorization: "Bearer tok" });
    expect(h.conns[0]?.headers["last-event-id"]).toBeUndefined();
    const a = ev("incident", { seq: 1 });
    const b = ev("certified", { seq: 2, graft_id: "g" });
    h.conns[0]?.send(frame(a) + frame(a) + "data: not json\n\n" + 'data: {"seq":3,"type":"bogus"}\n\n' + frame(b));
    await flush();
    expect(h.events.map((e) => e.seq)).toEqual([1, 2]);
    expect(h.invalid).toHaveLength(2);
    expect(h.statuses.at(-1)?.state).toBe("open");
  });

  it("resumes with Last-Event-ID after the server ends the stream", async () => {
    const h = harness();
    const s = h.handle();
    await flush();
    h.conns[0]?.send(frame(ev("incident", { seq: 41 })));
    await flush();
    h.conns[0]?.end();
    await flush();
    expect(h.statuses.at(-1)).toMatchObject({ state: "reconnecting", retryInMs: RECONNECT_AFTER_CLOSE_MS });
    await h.runTimer();
    expect(h.conns[1]?.headers["last-event-id"]).toBe("41");
    // The server replays an overlap; it is not delivered twice.
    h.conns[1]?.send(frame(ev("incident", { seq: 41 })) + frame(ev("incident", { seq: 42 })));
    await flush();
    expect(h.events.map((e) => e.seq)).toEqual([41, 42]);
    expect(s.lastSeq()).toBe(42);
  });

  it("backs off on 503 and stops on 404 or a non-event-stream answer", async () => {
    const h = harness((n) => (n === 0 ? new Response("", { status: 503 }) : n === 1 ? new Response("<html>", { status: 200, headers: { "content-type": "text/html" } }) : null));
    h.handle();
    await flush();
    expect(h.statuses.at(-1)).toMatchObject({ state: "reconnecting", attempt: 1, retryInMs: backoffMs(1, () => 1) });
    await h.runTimer();
    expect(h.statuses.at(-1)).toMatchObject({ state: "stopped" });
    expect(h.timers.filter((t) => !t.cleared)).toHaveLength(0);

    const g = harness(() => new Response("", { status: 404 }));
    g.handle();
    await flush();
    expect(g.statuses.at(-1)).toMatchObject({ state: "stopped" });
    expect(g.timers).toHaveLength(0);
  });

  it("backs off when streams keep ending without events", async () => {
    const h = harness();
    h.handle();
    for (let i = 0; i < 4; i += 1) {
      await flush();
      h.conns[i]?.end();
      await flush();
      await h.runTimer();
    }
    const delays = h.timers.map((t) => t.ms);
    expect(delays[0]).toBe(RECONNECT_AFTER_CLOSE_MS);
    expect(delays[2]).toBeGreaterThan(RECONNECT_AFTER_CLOSE_MS);
  });

  it("close() aborts the request, cancels the timer and delivers nothing afterwards", async () => {
    const h = harness();
    const s = h.handle();
    await flush();
    s.close();
    await flush();
    expect(h.conns[0]?.aborted).toBe(true);
    expect(h.statuses.at(-1)?.state).toBe("stopped");
    expect(h.timers.filter((t) => !t.cleared)).toHaveLength(0);
    try {
      h.conns[0]?.send(frame(ev("incident", { seq: 5 })));
    } catch {
      /* the aborted stream refuses data */
    }
    await flush();
    expect(h.events).toHaveLength(0);
  });

  it("reads the token at every connect (a forgotten token is not sent)", async () => {
    let token: string | null = "tok";
    const h = harness();
    h.handle(() => token);
    await flush();
    token = null;
    h.conns[0]?.end();
    await flush();
    await h.runTimer();
    expect(h.conns[1]?.headers.authorization).toBeUndefined();
  });

  it("caps the backoff", () => {
    expect(backoffMs(20, () => 1)).toBe(MAX_BACKOFF_MS);
    expect(backoffMs(1, () => 0)).toBe(500);
  });
});
