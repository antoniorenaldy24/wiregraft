/**
 * The V3 hardware spine: brand keycap, the mini timeline as a vertical detent dial (Break → Detect → Plan →
 * Verify → Dry run → Approve → Graft → Retire, with segment timings and §14.7 budgets), the theme switch and
 * the event-stream LED. It is part of the header strip object (§14.1), placed on the left in V3.
 */
import type { OperatingRoom } from "../app/useOperatingRoom";
import type { Theme } from "../app/useTheme";
import { timeline, type TimelineStep } from "../state/selectors";
import { STEP_ABBR, STEP_NAME, T } from "../strings";
import { ThemeSwitch } from "./ThemeSwitch";

function stepText(s: TimelineStep): string {
  if (s.status === "not_seen") return T.stepNotSeen;
  if (s.status === "pending") return T.stepPending;
  if (s.recorded) return T.stepRecorded;
  if (s.status === "current") return T.stepCurrent;
  return s.durationS !== null ? T.seconds(s.durationS) : T.stepDone;
}

function budgetText(s: TimelineStep): string {
  if (s.key === "approve") return T.stepHuman;
  if (!s.budget) return "";
  if (s.key === "retire" && s.budget.kind === "max") return T.budgetRetire(s.budget.s);
  return s.budget.kind === "max" ? T.budgetMax(s.budget.s) : T.budgetTarget(s.budget.s);
}

/** Short time under the detent: whole seconds, "REC" for a Recorded certificate, "…" while running. */
function shortTime(s: TimelineStep): string {
  if (s.status === "done" && s.recorded) return "REC";
  if (s.status === "done" && s.durationS !== null) return `${String(s.durationS)} s`;
  if (s.status === "current") return "…";
  return "";
}

function mark(s: TimelineStep, i: number): string {
  if (s.status === "done") return "✓";
  if (s.status === "not_seen") return "–";
  return String(i + 1).padStart(2, "0");
}

export function MiniTimeline({ steps }: { readonly steps: readonly TimelineStep[] }) {
  return (
    <ol className="dial" aria-label={T.timelineLabel}>
      {steps.map((s, i) => {
        const budget = budgetText(s);
        const time = shortTime(s);
        const full = `${STEP_NAME[s.key]}: ${stepText(s)}${s.overBudget ? `, ${T.overBudget}` : ""}${budget ? `, ${budget}` : ""}`;
        return (
          <li key={s.key} className={`detent detent--${s.status}${s.overBudget ? " detent--over" : ""}`} aria-current={s.status === "current" ? "step" : undefined} title={full}>
            <span className="detent-mark" aria-hidden="true">
              {s.overBudget ? "⚠" : mark(s, i)}
            </span>
            <span className="detent-abbr" aria-hidden="true">
              {STEP_ABBR[s.key]}
            </span>
            {time ? (
              <span className="detent-time" aria-hidden="true">
                {time}
              </span>
            ) : null}
            <span className="sr-only">{full}</span>
          </li>
        );
      })}
    </ol>
  );
}

type LedKey = keyof typeof T.ledLabel;

function StreamLed({ or }: { readonly or: OperatingRoom }) {
  const s = or.stream;
  const key: LedKey = or.replaying ? "replay" : !or.room || !s ? "none" : s.state === "open" ? "live" : s.state;
  const full = or.replaying ? T.ledReplay : !or.room || !s ? T.ledNone : T.streamState[s.state];
  return (
    <p className={`led led--${key}`} title={full} data-testid="stream-led">
      <span className="led-dot" aria-hidden="true" />
      <span className="led-text" aria-hidden="true">
        {T.ledLabel[key]}
      </span>
      <span className="sr-only">{full}</span>
    </p>
  );
}

/** EKG pulse glyph of the brand keycap; it takes the cartridge status color. */
function PulseGlyph() {
  return (
    <svg className="pulse-glyph" viewBox="0 0 26 26" aria-hidden="true" focusable="false">
      <polyline points="2,14 8,14 10.5,8 14,20 16.5,11 18.5,14 24,14" />
    </svg>
  );
}

export function Spine({ or, theme, onTheme }: { readonly or: OperatingRoom; readonly theme: Theme; readonly onTheme: (t: Theme) => void }) {
  return (
    <section className="spine" aria-label={T.spineLabel} data-part-of="header-strip">
      <div className="keycap-brand" aria-hidden="true">
        <PulseGlyph />
      </div>
      <MiniTimeline steps={timeline(or.page.view)} />
      <div className="spine-bottom">
        <ThemeSwitch theme={theme} onTheme={onTheme} variant="spine" />
        <StreamLed or={or} />
      </div>
    </section>
  );
}
