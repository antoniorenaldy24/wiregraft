/**
 * Page state: where events come from (live room stream or a replay log), the events themselves, and the
 * view folded from them. Live and replay both reach the view only through `applyEvents`.
 */
import type { SseEvent } from "../contracts";
import type { ReplayEntry, ReplayIssue } from "../events/replay";
import { applyEvents, initialView, replayScope, type RoomView } from "../state/view";

export type Source = "none" | "live" | "replay";

export interface ReplayMeta {
  readonly title: string;
  readonly source: ReplayEntry["source"] | "local";
  readonly recordedAt: string | null;
  readonly commit: string | null;
  readonly issues: readonly ReplayIssue[];
}

export interface PageState {
  readonly source: Source;
  readonly scope: string | null;
  readonly events: readonly SseEvent[];
  /** Replay: number of events applied. Live: number of events received. */
  readonly position: number;
  readonly view: RoomView;
  /** Live: events at or below this seq belong to a run the user reset away from. */
  readonly resetAfterSeq: number | null;
  readonly dismissedErrorSeq: number | null;
  readonly replay: ReplayMeta | null;
}

export type PageAction =
  | { readonly type: "live-start"; readonly scope: string }
  | { readonly type: "live-events"; readonly events: readonly SseEvent[] }
  | { readonly type: "reset-view" }
  | { readonly type: "replay-load"; readonly events: readonly SseEvent[]; readonly meta: ReplayMeta }
  | { readonly type: "replay-seek"; readonly position: number }
  | { readonly type: "dismiss-error" }
  | { readonly type: "exit" };

export const MAX_LIVE_EVENTS = 5_000;

export const emptyPage: PageState = {
  source: "none",
  scope: null,
  events: [],
  position: 0,
  view: initialView(null),
  resetAfterSeq: null,
  dismissedErrorSeq: null,
  replay: null,
};

export function pageReducer(s: PageState, a: PageAction): PageState {
  switch (a.type) {
    case "live-start":
      if (s.source === "live" && s.scope === a.scope) return s;
      return { ...emptyPage, source: "live", scope: a.scope, view: initialView(a.scope) };
    case "live-events": {
      if (s.source !== "live" || a.events.length === 0) return s;
      const events = [...s.events, ...a.events];
      return { ...s, events: events.length > MAX_LIVE_EVENTS ? events.slice(events.length - MAX_LIVE_EVENTS) : events, position: s.position + a.events.length, view: applyEvents(s.view, a.events) };
    }
    case "reset-view": {
      if (s.source === "replay") return { ...s, position: 0, view: initialView(s.scope), dismissedErrorSeq: null };
      const resetAfterSeq = s.view.lastSeq ?? s.resetAfterSeq;
      return { ...s, resetAfterSeq, view: { ...initialView(s.scope), lastSeq: resetAfterSeq }, dismissedErrorSeq: null };
    }
    case "replay-load": {
      const scope = replayScope(a.events);
      return { ...emptyPage, source: "replay", scope, events: a.events, position: 0, view: initialView(scope), replay: a.meta };
    }
    case "replay-seek": {
      if (s.source !== "replay") return s;
      const position = Math.max(0, Math.min(s.events.length, a.position));
      if (position === s.position) return s;
      // Moving forward folds only the new events; moving back refolds from the start (same fold either way).
      const view = position > s.position ? applyEvents(s.view, s.events.slice(s.position, position)) : applyEvents(initialView(s.scope), s.events.slice(0, position));
      const dismissedErrorSeq = s.dismissedErrorSeq !== null && view.error?.at.seq === s.dismissedErrorSeq ? s.dismissedErrorSeq : null;
      return { ...s, position, view, dismissedErrorSeq };
    }
    case "dismiss-error":
      return { ...s, dismissedErrorSeq: s.view.error?.at.seq ?? null };
    case "exit":
      return emptyPage;
  }
}
