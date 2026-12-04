/**
 * Incremental `text/event-stream` parser (WHATWG HTML, "Server-sent events" interpretation rules).
 *
 * `wg-api` frames each event as `id: <seq>\nevent: <type>\ndata: <json>\n\n` and keeps the connection open,
 * so chunks can split anywhere, including inside a line or between `\r` and `\n`. A message larger than
 * `maxMessageBytes` is a protocol error: the parser throws and the caller drops the connection.
 */

export interface SseMessage {
  /** `event:` field, `"message"` when absent. */
  readonly event: string;
  readonly data: string;
  /** The last `id:` seen on this stream (the spec's "last event ID buffer"), if any. */
  readonly lastEventId: string | null;
}

export class SseProtocolError extends Error {
  override readonly name = "SseProtocolError";
}

export const DEFAULT_MAX_MESSAGE = 256 * 1024;

export class SseParser {
  private buffer = "";
  private data = "";
  private hasData = false;
  private eventType = "";
  private lastEventId: string | null = null;
  private pendingCR = false;
  private atStart = true;
  /** `retry:` value in ms, if the server sent one. */
  retryMs: number | null = null;

  constructor(private readonly maxMessageBytes: number = DEFAULT_MAX_MESSAGE) {}

  /** Feed decoded text; returns every message completed by this chunk. */
  push(chunk: string): SseMessage[] {
    let text = chunk;
    if (this.atStart && text.length > 0) {
      if (text.startsWith("\uFEFF")) text = text.slice(1);
      this.atStart = false;
    }
    // A CR at the end of the previous chunk already ended a line; a following LF belongs to it.
    if (this.pendingCR && text.startsWith("\n")) text = text.slice(1);
    this.pendingCR = false;

    const out: SseMessage[] = [];
    let start = 0;
    for (let i = 0; i < text.length; i += 1) {
      const c = text.charCodeAt(i);
      if (c !== 0x0a && c !== 0x0d) continue;
      const line = this.buffer + text.slice(start, i);
      this.buffer = "";
      if (c === 0x0d) {
        if (i + 1 < text.length) {
          if (text.charCodeAt(i + 1) === 0x0a) i += 1;
        } else {
          this.pendingCR = true;
        }
      }
      start = i + 1;
      const msg = this.line(line);
      if (msg) out.push(msg);
    }
    this.buffer += text.slice(start);
    if (this.buffer.length + this.data.length > this.maxMessageBytes) {
      throw new SseProtocolError(`event-stream message larger than ${String(this.maxMessageBytes)} bytes`);
    }
    return out;
  }

  private line(line: string): SseMessage | null {
    if (line === "") return this.dispatch();
    if (line.startsWith(":")) return null; // comment
    const colon = line.indexOf(":");
    const field = colon === -1 ? line : line.slice(0, colon);
    let value = colon === -1 ? "" : line.slice(colon + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    switch (field) {
      case "event":
        this.eventType = value;
        break;
      case "data":
        this.data += this.hasData ? `\n${value}` : value;
        this.hasData = true;
        if (this.data.length > this.maxMessageBytes) {
          throw new SseProtocolError(`event-stream message larger than ${String(this.maxMessageBytes)} bytes`);
        }
        break;
      case "id":
        if (!value.includes("\u0000")) this.lastEventId = value;
        break;
      case "retry":
        if (/^[0-9]+$/.test(value)) this.retryMs = Number(value);
        break;
      default:
        break; // unknown fields are ignored
    }
    return null;
  }

  private dispatch(): SseMessage | null {
    const msg = this.hasData ? { event: this.eventType === "" ? "message" : this.eventType, data: this.data, lastEventId: this.lastEventId } : null;
    this.data = "";
    this.hasData = false;
    this.eventType = "";
    return msg;
  }
}
