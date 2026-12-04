import { describe, expect, it } from "vitest";

import { ROOM_SESSION, sampleEvents } from "../test/fixtures";
import { deletionDiff } from "./bytes";
import { envoyStatus, phaseBands, type EnvoyStatus, type Screen } from "./selectors";
import { applyEvents, initialView } from "./view";

describe("Envoy cartridge highlight (V3 rules 1–4)", () => {
  it("maps every state to one highlight, and a shown Layer 2 rejection to blocked", () => {
    const expected: Record<Screen, EnvoyStatus> = { S0: "idle", S1: "blocked", S2: "blocked", S3: "observe", S4: "passed", S6: "retired", E1: "blocked", E2: "observe", E3: "blocked" };
    for (const [s, status] of Object.entries(expected) as [Screen, EnvoyStatus][]) {
      expect(envoyStatus(s, false), s).toBe(status);
      expect(envoyStatus(s, true), s).toBe("blocked");
    }
  });
});

describe("waveform phase bands", () => {
  it("follow the sample run's milestones in order, back to back, with the last one open", () => {
    const bands = phaseBands(applyEvents(initialView(ROOM_SESSION), sampleEvents()));
    expect(bands.map((b) => b.kind)).toEqual(["incident", "dry_run", "enforce", "retired"]);
    expect(bands.at(-1)?.endMs).toBeNull();
    for (let i = 1; i < bands.length; i += 1) expect(bands[i]!.startMs).toBe(bands[i - 1]!.endMs);
  });

  it("are empty before any event", () => {
    expect(phaseBands(initialView(ROOM_SESSION))).toEqual([]);
  });
});

describe("byte diff of the catalog demo vector", () => {
  it("marks exactly the two quote bytes around the canonical integer", () => {
    const d = deletionDiff('{"limit":"25"}', '{"limit":25}')!;
    expect(d.removed).toBe(2);
    expect(d.before.flatMap((b, i) => (b.removed ? [i] : []))).toEqual([9, 12]);
    expect(d.before.filter((b) => b.removed).map((b) => b.hex)).toEqual(["22", "22"]);
    expect(d.after.map((b) => b.char).join("")).toBe('{"limit":25}');
  });

  it("refuses an output that is not a deletion of the input", () => {
    expect(deletionDiff('{"a":1}', '{"a":2}')).toBeNull();
  });
});
