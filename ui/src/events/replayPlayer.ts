/**
 * Replay transport: a position over a loaded event log (number of events applied), with play, pause,
 * step, speed and scrubbing. Playback waits the recorded gap between events, scaled by the speed and
 * clamped so long idle gaps do not stall the replay.
 */
import type { SseEvent } from "../contracts";

export type Speed = 1 | 2 | 4;

export interface PlayerState {
  /** Events applied, 0..length. */
  readonly position: number;
  readonly length: number;
  readonly playing: boolean;
  readonly speed: Speed;
}

type TimerHandle = ReturnType<typeof setTimeout>;

export const MIN_STEP_MS = 120;
export const MAX_STEP_MS = 1_500;

export function stepDelayMs(prev: SseEvent | undefined, next: SseEvent | undefined, speed: Speed): number {
  if (!prev || !next) return MIN_STEP_MS;
  const gap = Date.parse(next.ts) - Date.parse(prev.ts);
  if (!Number.isFinite(gap) || gap <= 0) return MIN_STEP_MS;
  return Math.min(MAX_STEP_MS, Math.max(MIN_STEP_MS, Math.round(gap / speed)));
}

export class ReplayPlayer {
  private state: PlayerState;
  private timer: TimerHandle | null = null;

  constructor(
    private readonly events: readonly SseEvent[],
    private readonly onChange: (s: PlayerState) => void,
    private readonly setTimer: (fn: () => void, ms: number) => TimerHandle = (fn, ms) => setTimeout(fn, ms),
    private readonly clearTimer: (h: TimerHandle) => void = (h) => {
      clearTimeout(h);
    },
  ) {
    this.state = { position: 0, length: events.length, playing: false, speed: 1 };
  }

  get current(): PlayerState {
    return this.state;
  }

  private set(next: Partial<PlayerState>): void {
    this.state = { ...this.state, ...next };
    this.onChange(this.state);
  }

  private cancel(): void {
    if (this.timer !== null) this.clearTimer(this.timer);
    this.timer = null;
  }

  seek(position: number): void {
    const p = Math.max(0, Math.min(this.events.length, Math.round(position)));
    const playing = this.state.playing && p < this.events.length;
    this.cancel();
    this.set({ position: p, playing });
    if (playing) this.scheduleNext();
  }

  step(delta: number): void {
    this.cancel();
    this.set({ playing: false });
    this.seek(this.state.position + delta);
  }

  play(): void {
    if (this.state.playing) return;
    const position = this.state.position >= this.events.length ? 0 : this.state.position;
    this.set({ playing: true, position });
    this.scheduleNext();
  }

  pause(): void {
    this.cancel();
    if (this.state.playing) this.set({ playing: false });
  }

  toggle(): void {
    if (this.state.playing) this.pause();
    else this.play();
  }

  setSpeed(speed: Speed): void {
    this.set({ speed });
    if (this.state.playing) {
      this.cancel();
      this.scheduleNext();
    }
  }

  dispose(): void {
    this.cancel();
  }

  private scheduleNext(): void {
    const p = this.state.position;
    if (p >= this.events.length) {
      this.set({ playing: false });
      return;
    }
    const delay = p === 0 ? MIN_STEP_MS : stepDelayMs(this.events[p - 1], this.events[p], this.state.speed);
    this.timer = this.setTimer(() => {
      this.timer = null;
      if (!this.state.playing) return;
      const next = this.state.position + 1;
      this.set({ position: next, playing: next < this.events.length });
      if (next < this.events.length) this.scheduleNext();
    }, delay);
  }
}
