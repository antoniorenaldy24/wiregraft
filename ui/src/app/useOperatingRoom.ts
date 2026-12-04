/**
 * The page controller: the live room (claim, event stream, idle timer and 30-minute cap, room actions) and
 * the replay player. Live events and replay events reach the view through the same reducer and fold; a
 * replay is shown on top of the live room without stopping it.
 */
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";

import { newDemoSessionId } from "../api/approval";
import { WgApiClient, type ActionAccepted, type ApiError, type ApiResult, type ProbeResult, type RoomInfo } from "../api/client";
import type { Approval } from "../contracts";
import { openEventStream, type EventStreamHandle, type StreamStatus } from "../events/eventStream";
import { loadLog, loadManifest, readLocalLog, ReplayError, type ParsedLog, type ReplayEntry, type ReplayManifest } from "../events/replay";
import { ReplayPlayer, type PlayerState, type Speed } from "../events/replayPlayer";
import { deadlines, type RoomEnd } from "../room/session";
import { screenOf, type Screen } from "../state/selectors";
import { T } from "../strings";
import { IDLE, LOADING, type Loadable } from "./loadable";
import { emptyPage, pageReducer, type PageState, type ReplayMeta } from "./store";

export type ActionState<V> =
  | { readonly status: "idle" }
  | { readonly status: "pending" }
  | { readonly status: "ok"; readonly value: V; readonly httpStatus: number }
  | { readonly status: "error"; readonly error: ApiError };

const IDLE_ACTION = { status: "idle" } as const;
const PENDING = { status: "pending" } as const;

export interface RoomSession {
  readonly info: RoomInfo;
  readonly claimedAtMs: number;
  readonly lastActivityMs: number;
}

export type RoomEndReason = RoomEnd | "left" | "token";

export interface OperatingRoomDeps {
  readonly api?: WgApiClient;
  readonly fetchImpl?: typeof fetch;
  /** Directory that holds `replay/` (the bundle's base URL). */
  readonly assetBase?: string;
  readonly now?: () => number;
}

function toState<V>(r: ApiResult<V>): ActionState<V> {
  return r.ok ? { status: "ok", value: r.value, httpStatus: r.status } : { status: "error", error: r.error };
}

/** Plain-language messages for the room claim failures wg-api can return. */
export function claimMessage(e: ApiError): string {
  if (e.status === 409 && e.code === "ROOM_BUSY") return T.roomBusy;
  if (e.status === 429) return T.roomPerIp;
  if (e.status === 403) return T.noSandbox;
  if (e.status === 0 || e.status === 404 || e.status >= 500) return T.sandboxUnavailable;
  return T.apiError(e.status, e.code, e.detail);
}

export function useOperatingRoom(deps: OperatingRoomDeps = {}) {
  const fetchImpl = deps.fetchImpl;
  const api = useMemo(() => deps.api ?? new WgApiClient(fetchImpl ? { fetchImpl } : {}), [deps.api, fetchImpl]);
  const assetBase = deps.assetBase ?? import.meta.env.BASE_URL;
  const clock = deps.now ?? Date.now;
  const demoSession = useMemo(() => newDemoSessionId(), []);

  const [live, dispatchLive] = useReducer(pageReducer, emptyPage);
  const [replay, dispatchReplay] = useReducer(pageReducer, emptyPage);

  const [sandbox, setSandbox] = useState<"checking" | "available" | "unavailable">("checking");
  const [room, setRoom] = useState<RoomSession | null>(null);
  const [roomEnded, setRoomEnded] = useState<RoomEndReason | null>(null);
  const [stream, setStream] = useState<StreamStatus | null>(null);
  const [invalidEvents, setInvalidEvents] = useState(0);
  const [now, setNow] = useState(() => clock());

  const [start, setStart] = useState<ActionState<ActionAccepted> | { readonly status: "error"; readonly error: ApiError; readonly message: string }>(IDLE_ACTION);
  const [retire, setRetire] = useState<ActionState<ActionAccepted>>(IDLE_ACTION);
  const [probe, setProbe] = useState<ActionState<ProbeResult>>(IDLE_ACTION);
  const [cheat, setCheat] = useState<ActionState<ApiError>>(IDLE_ACTION);
  const [approval, setApproval] = useState<ActionState<ActionAccepted>>(IDLE_ACTION);

  const [manifest, setManifest] = useState<Loadable<ReplayManifest>>(IDLE);
  const [replayLoad, setReplayLoad] = useState<Loadable<null>>(IDLE);
  const [player, setPlayer] = useState<PlayerState | null>(null);

  const streamRef = useRef<EventStreamHandle | null>(null);
  const playerRef = useRef<ReplayPlayer | null>(null);
  const roomRef = useRef<RoomSession | null>(null);
  roomRef.current = room;
  const mounted = useRef(true);

  // ------------------------------------------------------------------ lifecycle

  useEffect(() => {
    mounted.current = true;
    let cancelled = false;
    void api.health().then((ok) => {
      if (!cancelled) setSandbox(ok ? "available" : "unavailable");
    });
    return () => {
      cancelled = true;
      mounted.current = false;
      streamRef.current?.close();
      streamRef.current = null;
      playerRef.current?.dispose();
      playerRef.current = null;
    };
  }, [api]);

  const endRoom = useCallback(
    (reason: RoomEndReason) => {
      streamRef.current?.close();
      streamRef.current = null;
      api.forgetRoom();
      setRoom(null);
      setRoomEnded(reason);
    },
    [api],
  );

  // Room timers: idle (reset by room events) and the hard cap.
  useEffect(() => {
    if (!room) return;
    const tick = () => {
      const t = clock();
      setNow(t);
      const r = roomRef.current;
      if (!r) return;
      const d = deadlines(r, t);
      if (d.ended) endRoom(d.ended);
    };
    tick();
    const h = setInterval(tick, 1_000);
    return () => {
      clearInterval(h);
    };
  }, [room, clock, endRoom]);

  const openStream = useCallback(
    (info: RoomInfo) => {
      streamRef.current?.close();
      setInvalidEvents(0);
      streamRef.current = openEventStream({
        url: api.url("/api/v1/events"),
        headers: () => api.authHeaders(),
        ...(fetchImpl ? { fetchImpl } : {}),
        onEvents: (events) => {
          if (!mounted.current) return;
          dispatchLive({ type: "live-events", events });
          if (events.some((e) => e.room_session === info.roomSession)) {
            const t = clock();
            setRoom((r) => (r?.info.roomSession === info.roomSession ? { ...r, lastActivityMs: t } : r));
          }
        },
        onStatus: (s) => {
          // A stream the server refused for good (detail set) is dropped, so the next Start reopens it.
          if (s.state === "stopped" && s.detail !== null) streamRef.current = null;
          if (mounted.current) setStream(s);
        },
        onInvalid: () => {
          if (mounted.current) setInvalidEvents((n) => n + 1);
        },
      });
    },
    [api, clock, fetchImpl],
  );

  // ------------------------------------------------------------------ live actions

  const startIncident = useCallback(async () => {
    setStart(PENDING);
    setRetire(IDLE_ACTION);
    setApproval(IDLE_ACTION);
    setProbe(IDLE_ACTION);
    setCheat(IDLE_ACTION);
    let info = api.room;
    if (!info) {
      const claim = await api.claimRoom();
      if (!mounted.current) return;
      if (!claim.ok) {
        setStart({ status: "error", error: claim.error, message: claimMessage(claim.error) });
        return;
      }
      info = claim.value;
      const t = clock();
      setRoom({ info, claimedAtMs: t, lastActivityMs: t });
      setRoomEnded(null);
      dispatchLive({ type: "live-start", scope: info.roomSession });
      openStream(info);
    } else if (!streamRef.current) {
      dispatchLive({ type: "live-start", scope: info.roomSession });
      openStream(info);
    }
    const r = await api.breakRoom();
    if (!mounted.current) return;
    if (!r.ok && r.error.status === 401) {
      endRoom("token");
      setStart({ status: "error", error: r.error, message: T.roomEnded.token });
      return;
    }
    setStart(r.ok ? toState(r) : { status: "error", error: r.error, message: T.apiError(r.error.status, r.error.code, r.error.detail) });
  }, [api, clock, endRoom, openStream]);

  const guard = useCallback(
    <V>(r: ApiResult<V>): ActionState<V> => {
      if (!r.ok && r.error.status === 401) endRoom("token");
      return toState(r);
    },
    [endRoom],
  );

  const doRetire = useCallback(async () => {
    setRetire(PENDING);
    const r = await api.retire();
    if (mounted.current) setRetire(guard(r));
  }, [api, guard]);

  const doProbe = useCallback(async () => {
    setProbe(PENDING);
    const r = await api.probe();
    if (mounted.current) setProbe(guard(r));
  }, [api, guard]);

  const doCheat = useCallback(async () => {
    setCheat(PENDING);
    const r = await api.cheat();
    if (!mounted.current) return;
    if (r.ok) {
      // Layer 2 never accepts the cheat IR; a 2xx here would be a controller fault worth showing as is.
      setCheat({ status: "ok", value: { status: r.status, code: "UNEXPECTED_SUCCESS", check: 0, detail: "" }, httpStatus: r.status });
    } else {
      if (r.error.status === 401) endRoom("token");
      setCheat({ status: "ok", value: r.error, httpStatus: r.error.status });
    }
  }, [api, endRoom]);

  const doApprove = useCallback(
    async (a: Approval) => {
      setApproval(PENDING);
      const r = await api.submitDemoApproval(a, demoSession);
      if (mounted.current) setApproval(guard(r));
    },
    [api, demoSession, guard],
  );

  const resetRoom = useCallback(() => {
    if (replay.source === "replay") {
      playerRef.current?.seek(0);
      return;
    }
    dispatchLive({ type: "reset-view" });
    setStart(IDLE_ACTION);
    setRetire(IDLE_ACTION);
    setApproval(IDLE_ACTION);
    setProbe(IDLE_ACTION);
    setCheat(IDLE_ACTION);
  }, [replay.source]);

  const leave = useCallback(() => {
    endRoom("left");
    dispatchLive({ type: "exit" });
    setStart(IDLE_ACTION);
  }, [endRoom]);

  // ------------------------------------------------------------------ replay

  const fetchManifest = useCallback(async () => {
    setManifest(LOADING);
    try {
      const m = await loadManifest(assetBase, fetchImpl ?? fetch);
      if (mounted.current) setManifest({ state: "ok", value: m });
    } catch (e) {
      if (mounted.current) setManifest({ state: "error", reason: e instanceof ReplayError ? e.message : T.replayNone });
    }
  }, [assetBase, fetchImpl]);

  useEffect(() => {
    void fetchManifest();
  }, [fetchManifest]);

  const startPlayer = useCallback((log: ParsedLog, meta: ReplayMeta) => {
    playerRef.current?.dispose();
    dispatchReplay({ type: "replay-load", events: log.events, meta });
    const p = new ReplayPlayer(log.events, (s) => {
      if (!mounted.current) return;
      setPlayer(s);
      dispatchReplay({ type: "replay-seek", position: s.position });
    });
    playerRef.current = p;
    setPlayer(p.current);
    setReplayLoad({ state: "ok", value: null });
  }, []);

  const openReplay = useCallback(
    async (entry: ReplayEntry) => {
      setReplayLoad(LOADING);
      try {
        const log = await loadLog(assetBase, entry, fetchImpl ?? fetch);
        if (!mounted.current) return;
        startPlayer(log, { title: entry.title, source: entry.source, recordedAt: entry.recordedAt, commit: entry.commit, issues: log.issues });
      } catch (e) {
        if (mounted.current) setReplayLoad({ state: "error", reason: e instanceof Error ? e.message : String(e) });
      }
    },
    [assetBase, fetchImpl, startPlayer],
  );

  const openLocalReplay = useCallback(
    async (file: File) => {
      setReplayLoad(LOADING);
      try {
        const log = await readLocalLog(file);
        if (!mounted.current) return;
        startPlayer(log, { title: file.name.slice(0, 120), source: "local", recordedAt: null, commit: null, issues: log.issues });
      } catch (e) {
        if (mounted.current) setReplayLoad({ state: "error", reason: e instanceof Error ? e.message : String(e) });
      }
    },
    [startPlayer],
  );

  const exitReplay = useCallback(() => {
    playerRef.current?.dispose();
    playerRef.current = null;
    setPlayer(null);
    setReplayLoad(IDLE);
    dispatchReplay({ type: "exit" });
  }, []);

  const replayControls = useMemo(
    () => ({
      play: () => playerRef.current?.play(),
      pause: () => playerRef.current?.pause(),
      toggle: () => playerRef.current?.toggle(),
      step: (d: number) => playerRef.current?.step(d),
      seek: (p: number) => playerRef.current?.seek(p),
      setSpeed: (s: Speed) => playerRef.current?.setSpeed(s),
    }),
    [],
  );

  // ------------------------------------------------------------------ what is shown

  const replaying = replay.source === "replay";
  const page: PageState = replaying ? replay : live;
  const screen: Screen = screenOf(page.view, page.dismissedErrorSeq);
  const dismissError = useCallback(() => {
    if (replaying) dispatchReplay({ type: "dismiss-error" });
    else dispatchLive({ type: "dismiss-error" });
  }, [replaying]);

  return {
    api,
    demoSession,
    page,
    replaying,
    screen,
    sandbox,
    room,
    roomEnded,
    stream,
    invalidEvents,
    now,
    start,
    retire,
    probe,
    cheat,
    approval,
    manifest,
    replayLoad,
    player,
    actions: {
      startIncident: () => void startIncident(),
      retire: () => void doRetire(),
      probe: () => void doProbe(),
      cheat: () => void doCheat(),
      approve: (a: Approval) => void doApprove(a),
      resetRoom,
      leave,
      dismissError,
      reloadManifest: () => void fetchManifest(),
      openReplay: (e: ReplayEntry) => void openReplay(e),
      openLocalReplay: (f: File) => void openLocalReplay(f),
      exitReplay,
      replay: replayControls,
    },
  };
}

export type OperatingRoom = ReturnType<typeof useOperatingRoom>;
