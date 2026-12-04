/**
 * The Operating Room (§14.1): header strip, stage (60%), context panel (40%) and drawer. At most five
 * primary objects are on screen in any state: those four regions plus the state's one primary action.
 */
import { useEvidence } from "./app/useEvidence";
import { useOperatingRoom, type OperatingRoomDeps } from "./app/useOperatingRoom";
import { ContextPanel } from "./components/ContextPanel";
import { Drawer } from "./components/Drawer";
import { HeaderStrip } from "./components/HeaderStrip";
import { Stage } from "./components/Stage";
import { SCREEN_NAME, T } from "./strings";

export function App({ deps }: { readonly deps?: OperatingRoomDeps }) {
  const or = useOperatingRoom(deps);
  const evidence = useEvidence(or.page.view, or.replaying, or.api, deps?.assetBase ?? import.meta.env.BASE_URL, deps?.fetchImpl);
  const screen = or.screen;
  return (
    <div className={or.replaying ? "app app--replay" : "app"} data-screen={screen}>
      <a className="skip-link" href="#context-panel">
        {T.skipToPanel}
      </a>
      <HeaderStrip or={or} />
      <main className="main">
        <Stage or={or} />
        <ContextPanel or={or} evidence={evidence} screen={screen} />
      </main>
      <Drawer or={or} evidence={evidence} />
      <p className="sr-only" aria-live="polite" data-testid="state-announcer">
        {`${screen} ${SCREEN_NAME[screen]}`}
      </p>
    </div>
  );
}
