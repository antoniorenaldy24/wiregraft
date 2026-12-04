/**
 * Room session limits (§15.1): the idle timer is reset by every event that carries this room's
 * `room_session`; the session ends after 10 minutes idle or 30 minutes in total, whichever comes first.
 */
export const IDLE_MS = 10 * 60 * 1000;
export const CAP_MS = 30 * 60 * 1000;

export interface RoomClock {
  readonly claimedAtMs: number;
  readonly lastActivityMs: number;
}

export type RoomEnd = "idle" | "cap";

export interface RoomDeadlines {
  readonly idleRemainingMs: number;
  readonly capRemainingMs: number;
  readonly ended: RoomEnd | null;
}

export function deadlines(c: RoomClock, nowMs: number): RoomDeadlines {
  const idleRemainingMs = Math.max(0, c.lastActivityMs + IDLE_MS - nowMs);
  const capRemainingMs = Math.max(0, c.claimedAtMs + CAP_MS - nowMs);
  const ended: RoomEnd | null = capRemainingMs === 0 ? "cap" : idleRemainingMs === 0 ? "idle" : null;
  return { idleRemainingMs, capRemainingMs, ended };
}

/** `m:ss`. */
export function formatRemaining(ms: number): string {
  const total = Math.ceil(Math.max(0, ms) / 1000);
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${String(m)}:${String(s).padStart(2, "0")}`;
}
