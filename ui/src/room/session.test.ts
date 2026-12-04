import { describe, expect, it } from "vitest";

import { CAP_MS, deadlines, formatRemaining, IDLE_MS } from "./session";

describe("room deadlines", () => {
  const claimedAtMs = 1_000_000;

  it("ends after 10 minutes without room events", () => {
    expect(deadlines({ claimedAtMs, lastActivityMs: claimedAtMs }, claimedAtMs + IDLE_MS - 1).ended).toBeNull();
    expect(deadlines({ claimedAtMs, lastActivityMs: claimedAtMs }, claimedAtMs + IDLE_MS).ended).toBe("idle");
  });

  it("room events reset the idle timer but never the 30-minute cap", () => {
    const busy = { claimedAtMs, lastActivityMs: claimedAtMs + CAP_MS - 1_000 };
    expect(deadlines(busy, claimedAtMs + CAP_MS - 1).ended).toBeNull();
    expect(deadlines(busy, claimedAtMs + CAP_MS)).toMatchObject({ ended: "cap", capRemainingMs: 0 });
  });

  it("formats remaining time as m:ss", () => {
    expect(formatRemaining(9 * 60_000 + 5_000)).toBe("9:05");
    expect(formatRemaining(-5)).toBe("0:00");
    expect(formatRemaining(1)).toBe("0:01");
  });
});
