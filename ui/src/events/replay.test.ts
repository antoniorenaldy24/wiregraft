import { describe, expect, it } from "vitest";

import { FakeWgApi } from "../test/fakeWgApi";
import { sampleLogText } from "../test/fixtures";
import { loadLog, loadManifest, MAX_LOG_BYTES, parseEventLog, parseManifest, ReplayError } from "./replay";
import { MAX_STEP_MS, MIN_STEP_MS, ReplayPlayer, stepDelayMs, type PlayerState } from "./replayPlayer";

describe("parseEventLog", () => {
  it("loads the sample log in seq order with no issues", () => {
    const log = parseEventLog(sampleLogText());
    expect(log.issues).toEqual([]);
    expect(log.events.length).toBeGreaterThan(20);
    expect(log.events.map((e) => e.seq)).toEqual([...log.events.map((e) => e.seq)].sort((a, b) => a - b));
  });

  it("reports and skips invalid lines, keeps the first of duplicate seqs, and sorts", () => {
    const a = '{"seq":2,"ts":"2026-12-03T10:15:00Z","room_session":null,"type":"incident","label":"Live"}';
    const b = '{"seq":1,"ts":"2026-12-03T10:15:00Z","room_session":null,"type":"incident","label":"Live"}';
    const dup = '{"seq":2,"ts":"2026-12-03T10:15:09Z","room_session":null,"type":"retired","label":"Live"}';
    const log = parseEventLog([a, "", "{oops", '{"seq":3}', b, dup].join("\r\n"));
    expect(log.events.map((e) => e.seq)).toEqual([1, 2]);
    expect(log.events[1]?.type).toBe("incident");
    expect(log.issues.map((i) => i.line)).toEqual([3, 4, 6]);
  });

  it("refuses oversized logs", () => {
    expect(() => parseEventLog("x".repeat(MAX_LOG_BYTES + 1))).toThrow(ReplayError);
  });
});

describe("manifest", () => {
  it("drops entries with unsafe file names or unknown sources", () => {
    const m = parseManifest({
      version: 1,
      logs: [
        { file: "../secrets.jsonl", title: "x", source: "recorded" },
        { file: "a/b.jsonl", title: "x", source: "recorded" },
        { file: "ok.jsonl", title: "x", source: "made-up" },
        { file: "run-1.jsonl", title: "Run 1", source: "recorded", recorded_at: "2026-12-03T10:00:00Z", commit: "abc" },
      ],
    });
    expect(m.logs).toEqual([{ file: "run-1.jsonl", title: "Run 1", source: "recorded", recordedAt: "2026-12-03T10:00:00Z", commit: "abc" }]);
    expect(() => parseManifest({ version: 2, logs: [] })).toThrow(ReplayError);
  });

  it("loads the published manifest and log from static files (no API)", async () => {
    const fake = new FakeWgApi();
    const m = await loadManifest("/", fake.fetch);
    const entry = m.logs[0];
    expect(entry?.source).toBe("fixture");
    if (!entry) throw new Error("no entry");
    const log = await loadLog("/", entry, fake.fetch);
    expect(log.events.length).toBeGreaterThan(0);
    expect(fake.requests.every((r) => r.path.startsWith("/replay/"))).toBe(true);
  });
});

describe("ReplayPlayer", () => {
  const events = parseEventLog(sampleLogText()).events;

  function make() {
    const timers: { fn: () => void; ms: number; done: boolean }[] = [];
    const states: PlayerState[] = [];
    const p = new ReplayPlayer(
      events,
      (s) => states.push(s),
      (fn, ms) => {
        const t = { fn, ms, done: false };
        timers.push(t);
        return t as unknown as ReturnType<typeof setTimeout>;
      },
      (h) => {
        (h as unknown as { done: boolean }).done = true;
      },
    );
    const fire = () => {
      const t = timers.find((x) => !x.done);
      if (!t) return false;
      t.done = true;
      t.fn();
      return true;
    };
    return { p, timers, states, fire };
  }

  it("seeks, steps and clamps to the log", () => {
    const { p } = make();
    p.seek(5);
    expect(p.current.position).toBe(5);
    p.step(-10);
    expect(p.current.position).toBe(0);
    p.seek(10_000);
    expect(p.current.position).toBe(events.length);
  });

  it("plays to the end and stops; pause cancels the pending step", () => {
    const { p, fire } = make();
    p.play();
    let n = 0;
    while (fire()) n += 1;
    expect(n).toBe(events.length);
    expect(p.current).toMatchObject({ position: events.length, playing: false });
    p.play(); // from the end it restarts at 0
    expect(p.current.position).toBe(0);
    p.pause();
    expect(fire()).toBe(false);
  });

  it("waits the recorded gap scaled by speed, clamped", () => {
    const [a, b] = [events[0], events.find((e) => Date.parse(e.ts) - Date.parse(events[0]?.ts ?? "") >= 8000)];
    expect(stepDelayMs(a, b, 1)).toBe(MAX_STEP_MS);
    expect(stepDelayMs(a, a, 4)).toBe(MIN_STEP_MS);
    expect(stepDelayMs(undefined, a, 1)).toBe(MIN_STEP_MS);
  });
});
