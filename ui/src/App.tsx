/**
 * The Operating Room (§14.1) in the V3 bento layout: hardware spine (mini timeline, theme, stream LED) and
 * header ribbon; stage on the left (Envoy cartridge and waveform); cohort gauges and the context panel
 * (action deck) on the right; the drawer below. At most five primary objects are on screen in any state:
 * header strip, stage, context panel, drawer and the state's one primary action. The spine and the gauges
 * carry the header strip's timeline and KPIs (`data-part-of="header-strip"`).
 *
 * Theme (`data-theme`) and cartridge status (`data-status`) are attributes on the root; all colors come from
 * CSS custom properties in `styles.css`, so the page needs no inline styles (CSP `style-src 'self'`).
 */
import { useState } from "react";

import { useEvidence } from "./app/useEvidence";
import { useOperatingRoom, type OperatingRoom, type OperatingRoomDeps } from "./app/useOperatingRoom";
import { useTheme } from "./app/useTheme";
import { liveRoom } from "./components/common";
import { ContextPanel } from "./components/ContextPanel";
import { Drawer, useDrawer } from "./components/Drawer";
import { Gauges } from "./components/Gauges";
import { HeaderStrip } from "./components/HeaderStrip";
import { Spine } from "./components/Spine";
import { Stage } from "./components/Stage";
import { envoyStatus } from "./state/selectors";
import { SCREEN_NAME, T } from "./strings";

function StreamNotice({ or }: { readonly or: OperatingRoom }) {
  const s = or.stream;
  if (or.replaying || !or.room || !s) return null;
  if (s.state === "reconnecting") {
    return (
      <p className="stream-notice stream-notice--warn" role="status">
        <span aria-hidden="true">↻</span> {T.streamReconnecting(s.attempt)}
      </p>
    );
  }
  if (s.state === "stopped") {
    return (
      <p className="stream-notice stream-notice--error" role="status">
        <span aria-hidden="true">✗</span> {T.streamStopped(s.detail)}
      </p>
    );
  }
  return null;
}

export function App({ deps }: { readonly deps?: OperatingRoomDeps }) {
  const or = useOperatingRoom(deps);
  const evidence = useEvidence(or.page.view, or.replaying, or.api, deps?.assetBase ?? import.meta.env.BASE_URL, deps?.fetchImpl);
  const [theme, setTheme] = useTheme();
  const drawer = useDrawer();
  // A Layer 2 challenge (pending or answered) takes over the deck until the user goes back. Each answer is a
  // new state object, so a later challenge shows again.
  const [layer2Seen, setLayer2Seen] = useState<OperatingRoom["cheat"] | null>(null);
  const screen = or.screen;
  const layer2View = or.cheat.status !== "idle" && or.cheat !== layer2Seen && liveRoom(or) ? { answer: or.cheat.status === "ok" ? or.cheat.value : or.cheat.status === "error" ? or.cheat.error : null } : null;
  const layer2 = layer2View?.answer ?? null;
  // The root carries the state's status (mode chip, spine); the cartridge and the deck also show a Layer 2
  // rejection the user just asked for.
  const screenStatus = envoyStatus(screen, false);
  const status = envoyStatus(screen, layer2 !== null);
  const stream = or.replaying ? "replay" : or.room && or.stream ? or.stream.state : "none";
  return (
    <div className={or.replaying ? "app app--replay" : "app"} data-screen={screen} data-theme={theme} data-status={screenStatus} data-stream={stream}>
      <a className="skip-link" href="#context-panel">
        {T.skipToPanel}
      </a>
      <Spine or={or} theme={theme} onTheme={setTheme} />
      <div className="workspace">
        <HeaderStrip or={or} theme={theme} onTheme={setTheme} onChallenge={or.actions.cheat} layer2={layer2} />
        <StreamNotice or={or} />
        <main className="bento">
          <Stage
            or={or}
            evidence={evidence}
            screen={screen}
            status={status}
            layer2={layer2}
            onInspect={() => {
              drawer.show("evidence");
            }}
          />
          <div className="console">
            <Gauges or={or} />
            <ContextPanel
              or={or}
              evidence={evidence}
              screen={screen}
              status={status}
              onDrawer={drawer.show}
              layer2={layer2View}
              onLayer2Back={() => {
                setLayer2Seen(or.cheat);
              }}
              onChallenge={or.actions.cheat}
            />
          </div>
        </main>
        <Drawer or={or} evidence={evidence} control={drawer} />
      </div>
      <p className="sr-only" aria-live="polite" data-testid="state-announcer">
        {`${screen} ${SCREEN_NAME[screen]}`}
      </p>
    </div>
  );
}
