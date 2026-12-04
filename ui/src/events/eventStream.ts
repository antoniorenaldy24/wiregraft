/**
 * Event stream client for `GET /api/v1/events` (wg-api, `crates/wg-controller/src/api.rs`).
 *
 * Why `fetch` and not `EventSource`: room events are only visible with the room token, which wg-api reads
 * from `Authorization: Bearer`, and `EventSource` cannot send headers. wg-api resumes from `Last-Event-ID`
 * (it also accepts `?after=`), keeps each stream open for at most 10 minutes and then closes it, so the client
 * reconnects with the last sequence number it saw. Every event is validated against `schemas/sse-event.json`
 * before it reaches the UI; invalid events are dropped and reported, never rendered.
 */
import { describeIssue, parseSseEvent, type SseEvent } from "../contracts";
import { SseParser, SseProtocolError } from "./sseParser";

export type StreamState = "connecting" | "open" | "reconnecting" | "stopped";

export interface StreamStatus {
  readonly state: StreamState;
  /** Consecutive failed attempts (0 while healthy). */
  readonly attempt: number;
  /** Human-readable reason for `reconnecting` or `stopped`. */
  readonly detail: string | null;
  readonly retryInMs: number | null;
}

type TimerHandle = ReturnType<typeof setTimeout>;

export interface EventStreamOptions {
  readonly url: string;
  /** Extra request headers, read at every (re)connect (the room token can change or be forgotten). */
  readonly headers?: () => Readonly<Record<string, string>>;
  /** Resume after this sequence number (exclusive). */
  readonly afterSeq?: number | null;
  readonly onEvents: (events: readonly SseEvent[]) => void;
  readonly onStatus?: (status: StreamStatus) => void;
  readonly onInvalid?: (message: string) => void;
  readonly fetchImpl?: typeof fetch;
  readonly setTimer?: (fn: () => void, ms: number) => TimerHandle;
  readonly clearTimer?: (h: TimerHandle) => void;
  readonly random?: () => number;
}

export interface EventStreamHandle {
  close(): void;
  lastSeq(): number | null;
}

export const RECONNECT_AFTER_CLOSE_MS = 500;
export const BASE_BACKOFF_MS = 1_000;
export const MAX_BACKOFF_MS = 15_000;
/** Statuses that will not change by retrying. */
const FATAL = new Set([400, 401, 403, 404, 405, 413]);

export function backoffMs(attempt: number, random: () => number): number {
  const exp = Math.min(MAX_BACKOFF_MS, BASE_BACKOFF_MS * 2 ** Math.max(0, attempt - 1));
  return Math.round(exp * (0.5 + random() * 0.5));
}

export function openEventStream(opts: EventStreamOptions): EventStreamHandle {
  const doFetch = opts.fetchImpl ?? globalThis.fetch.bind(globalThis);
  const setTimer = opts.setTimer ?? ((fn: () => void, ms: number) => setTimeout(fn, ms));
  const clearTimer = opts.clearTimer ?? ((h: TimerHandle) => {
    clearTimeout(h);
  });
  const random = opts.random ?? Math.random;

  let lastSeq: number | null = opts.afterSeq ?? null;
  const st = { closed: false };
  // Read through a function after every await: `close()` can run while the request is in flight.
  const isClosed = (): boolean => st.closed;
  let idleCloses = 0;
  let attempt = 0;
  let timer: TimerHandle | null = null;
  let abort: AbortController | null = null;

  const status = (state: StreamState, detail: string | null = null, retryInMs: number | null = null) => {
    if (!st.closed || state === "stopped") opts.onStatus?.({ state, attempt, detail, retryInMs });
  };

  const schedule = (ms: number, detail: string) => {
    if (st.closed) return;
    status("reconnecting", detail, ms);
    timer = setTimer(() => {
      timer = null;
      void connect();
    }, ms);
  };

  const stop = (detail: string) => {
    st.closed = true;
    status("stopped", detail);
  };

  const accept = (raw: string): SseEvent | null => {
    let json: unknown;
    try {
      json = JSON.parse(raw);
    } catch {
      opts.onInvalid?.("event data is not JSON");
      return null;
    }
    const parsed = parseSseEvent(json);
    if (!parsed.ok) {
      opts.onInvalid?.(`event does not match sse-event.json (${describeIssue(parsed.issue)})`);
      return null;
    }
    const e = parsed.value;
    if (lastSeq !== null && e.seq <= lastSeq) return null; // already delivered (resume overlap)
    lastSeq = e.seq;
    return e;
  };

  async function connect(): Promise<void> {
    if (st.closed) return;
    status(attempt === 0 ? "connecting" : "reconnecting");
    const ctl = new AbortController();
    abort = ctl;
    const headers: Record<string, string> = { accept: "text/event-stream", ...(opts.headers?.() ?? {}) };
    if (lastSeq !== null) headers["last-event-id"] = String(lastSeq);
    let received = 0;
    try {
      const res = await doFetch(opts.url, { method: "GET", headers, cache: "no-store", credentials: "omit", signal: ctl.signal });
      if (isClosed()) return;
      if (!res.ok) {
        await res.body?.cancel().catch(() => undefined);
        if (FATAL.has(res.status)) {
          stop(`the event stream answered HTTP ${String(res.status)}`);
          return;
        }
        attempt += 1;
        schedule(backoffMs(attempt, random), `the event stream answered HTTP ${String(res.status)}`);
        return;
      }
      const type = res.headers.get("content-type") ?? "";
      if (!type.toLowerCase().startsWith("text/event-stream") || !res.body) {
        await res.body?.cancel().catch(() => undefined);
        stop("the server did not answer with an event stream");
        return;
      }
      attempt = 0;
      status("open");
      const reader = res.body.getReader();
      const decoder = new TextDecoder("utf-8");
      const parser = new SseParser();
      for (;;) {
        const { done, value } = await reader.read();
        if (isClosed()) {
          await reader.cancel().catch(() => undefined);
          return;
        }
        const text = done ? decoder.decode() : decoder.decode(value, { stream: true });
        const batch: SseEvent[] = [];
        for (const m of parser.push(text)) {
          const e = accept(m.data);
          if (e) batch.push(e);
        }
        if (batch.length > 0) {
          received += batch.length;
          opts.onEvents(batch);
        }
        if (done) break;
      }
      // wg-api ends every stream after 10 minutes: resume where we stopped. Streams that end without any
      // event back off, so a proxy that closes connections at once cannot cause a tight reconnect loop.
      idleCloses = received > 0 ? 0 : idleCloses + 1;
      schedule(idleCloses <= 1 ? RECONNECT_AFTER_CLOSE_MS : backoffMs(idleCloses, random), "the server closed the stream");
    } catch (err) {
      if (isClosed() || ctl.signal.aborted) return;
      if (err instanceof SseProtocolError) {
        opts.onInvalid?.(err.message);
      }
      attempt += 1;
      schedule(backoffMs(attempt, random), err instanceof SseProtocolError ? "protocol error; reconnecting" : "network error");
    } finally {
      if (abort === ctl) abort = null;
    }
  }

  void connect();

  return {
    close() {
      if (st.closed) return;
      st.closed = true;
      if (timer !== null) clearTimer(timer);
      timer = null;
      abort?.abort();
      abort = null;
      opts.onStatus?.({ state: "stopped", attempt, detail: null, retryInMs: null });
    },
    lastSeq: () => lastSeq,
  };
}
