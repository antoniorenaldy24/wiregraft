import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { SseParser, SseProtocolError, type SseMessage } from "./sseParser";

const WG_FRAME = 'id: 7\nevent: observe_tick\ndata: {"seq":7}\n\n';

function parseAll(chunks: readonly string[]): SseMessage[] {
  const p = new SseParser();
  return chunks.flatMap((c) => p.push(c));
}

describe("SseParser", () => {
  it("parses the wg-api frame (id, event, single-line data)", () => {
    expect(parseAll([WG_FRAME])).toEqual([{ event: "observe_tick", data: '{"seq":7}', lastEventId: "7" }]);
  });

  it("joins multi-line data, ignores comments and unknown fields, defaults the event type", () => {
    const msgs = parseAll([": keep-alive\nfoo: bar\ndata: a\ndata:b\n\n"]);
    expect(msgs).toEqual([{ event: "message", data: "a\nb", lastEventId: null }]);
  });

  it("accepts CRLF and CR line endings, including a CR split from its LF", () => {
    expect(parseAll(["data: x\r\n\r\n"])).toHaveLength(1);
    expect(parseAll(["data: x\r\r"])).toHaveLength(1);
    expect(parseAll(["data: x\r", "\n\r", "\n"])).toEqual([{ event: "message", data: "x", lastEventId: null }]);
  });

  it("does not dispatch a message without data and resets the event type", () => {
    expect(parseAll(["event: incident\n\ndata: y\n\n"])).toEqual([{ event: "message", data: "y", lastEventId: null }]);
  });

  it("keeps the last event id across messages and strips a leading BOM", () => {
    const msgs = parseAll(["\uFEFFid: 1\ndata: a\n\ndata: b\n\n"]);
    expect(msgs.map((m) => m.lastEventId)).toEqual(["1", "1"]);
  });

  it("reads retry and ignores ids containing NUL", () => {
    const p = new SseParser();
    p.push("retry: 2500\nid: a\u0000b\ndata: z\n\n");
    expect(p.retryMs).toBe(2500);
  });

  it("refuses messages over the size cap", () => {
    const p = new SseParser(32);
    expect(() => p.push(`data: ${"x".repeat(64)}`)).toThrow(SseProtocolError);
  });

  it("gives the same messages however the stream is chunked", () => {
    const stream = [WG_FRAME, 'id: 8\r\nevent: canary\r\ndata: {"seq":8}\r\n\r\n', ": c\n", 'data: {"seq":9}\rdata: more\r\r'].join("");
    const whole = parseAll([stream]);
    expect(whole).toHaveLength(3);
    fc.assert(
      fc.property(fc.uniqueArray(fc.integer({ min: 1, max: stream.length - 1 }), { maxLength: 12 }), (cuts) => {
        const sorted = [...cuts].sort((a, b) => a - b);
        const chunks: string[] = [];
        let prev = 0;
        for (const c of sorted) {
          chunks.push(stream.slice(prev, c));
          prev = c;
        }
        chunks.push(stream.slice(prev));
        expect(parseAll(chunks)).toEqual(whole);
      }),
      { numRuns: 500, seed: 42 },
    );
  });
});
