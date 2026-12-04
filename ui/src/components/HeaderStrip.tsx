/**
 * Header ribbon (§14.1, V3): title, room and pairing code, the mode chip (with state and tier), the room's
 * idle timer and 30-minute cap, the latest result label, the theme switch and the "Challenge Layer 2" key
 * (the real cheat endpoint). The mini timeline sits in the spine and the two KPIs in the cohort gauges; both
 * belong to this header strip object.
 */
import type { ApiError } from "../api/client";
import type { OperatingRoom } from "../app/useOperatingRoom";
import type { Theme } from "../app/useTheme";
import { deadlines, formatRemaining } from "../room/session";
import { modeChip, type ModeChip } from "../state/selectors";
import { MODE_NAME, T, TIER_NAME } from "../strings";
import { liveRoom } from "./common";
import { ThemeSwitch } from "./ThemeSwitch";

const MODE_ICON: Readonly<Record<ModeChip, string>> = { OFF: "○", "Dry run": "◐", Enforcing: "●", Retired: "✓" };

function RoomLine({ or }: { readonly or: OperatingRoom }) {
  const r = or.room;
  if (or.replaying) {
    return (
      <p className="ribbon-sub">
        {T.replayConsole} · {or.page.replay?.title ?? ""}
      </p>
    );
  }
  if (!r) {
    return (
      <p className="ribbon-sub">
        {T.consoleLabel} · {T.noRoomClaimed}
      </p>
    );
  }
  return (
    <p className="ribbon-sub">
      {T.consoleLabel} · {T.room} {r.info.roomId} · {T.pairingCode}{" "}
      <strong className="pairing" aria-describedby="pairing-help">
        {r.info.pairingCode}
      </strong>
      <span id="pairing-help" className="sr-only">
        {T.pairingHelp}
      </span>
    </p>
  );
}

function SessionClock({ or }: { readonly or: OperatingRoom }) {
  const r = or.room;
  if (or.replaying || !r) return null;
  const d = deadlines(r, or.now);
  const idle = formatRemaining(d.idleRemainingMs);
  const cap = formatRemaining(d.capRemainingMs);
  return (
    <div className="session-clock" role="group" aria-label={T.room}>
      <p className="clock-pill" title={T.sessionClockLong(idle, cap)}>
        <span aria-hidden="true">{T.sessionClock(idle, cap)}</span>
        <span className="sr-only">{T.sessionClockLong(idle, cap)}</span>
      </p>
      <button type="button" className="link-button" onClick={or.actions.leave}>
        {T.leaveRoom}
      </button>
    </div>
  );
}

function ChallengeButton({ or, onChallenge, layer2 }: { readonly or: OperatingRoom; readonly onChallenge: () => void; readonly layer2: ApiError | null }) {
  const live = liveRoom(or);
  const label = layer2 ? (layer2.status >= 400 ? T.challengeRejected(layer2.status) : T.challengeAnswered(layer2.status)) : T.challengeLayer2;
  return (
    <>
      <button type="button" className={layer2 ? "challenge challenge--answered" : "challenge"} onClick={onChallenge} disabled={!live || or.cheat.status === "pending"} aria-describedby="challenge-help">
        <span aria-hidden="true">{layer2 ? "⊘" : "⚡"}</span> {label}
      </button>
      <span id="challenge-help" className="sr-only">
        {live ? T.challengeHelp : T.cheatNeedsRoom}
      </span>
    </>
  );
}

export function HeaderStrip({
  or,
  theme,
  onTheme,
  onChallenge,
  layer2,
}: {
  readonly or: OperatingRoom;
  readonly theme: Theme;
  readonly onTheme: (t: Theme) => void;
  readonly onChallenge: () => void;
  readonly layer2: ApiError | null;
}) {
  const v = or.page.view;
  const chip = modeChip(v);
  return (
    <header className="ribbon" data-primary-object="header-strip">
      <div className="ribbon-main">
        <div className="title-stack">
          <h1>{T.appTitle}</h1>
          <RoomLine or={or} />
        </div>
        {or.replaying ? (
          <p className="replay-banner" data-testid="replay-banner">
            <span aria-hidden="true">↻</span> {T.replayBanner}
          </p>
        ) : null}
        <p className="status-pill" data-testid="mode-chip">
          <span className="sr-only">{T.modeLabel}: </span>
          <span aria-hidden="true">{MODE_ICON[chip]}</span> {or.screen} · {MODE_NAME[chip]}
          {v.tier ? ` · ${TIER_NAME[v.tier]}` : ""}
        </p>
      </div>
      <div className="ribbon-controls">
        <SessionClock or={or} />
        <ThemeSwitch theme={theme} onTheme={onTheme} variant="ribbon" />
        <ChallengeButton or={or} onChallenge={onChallenge} layer2={layer2} />
      </div>
    </header>
  );
}
