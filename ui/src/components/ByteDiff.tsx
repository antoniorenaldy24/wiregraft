/**
 * The byte diff of the catalog graft's demo vector (`int_from_lexical` deletes the two quote bytes around a
 * canonical integer). This is the documented example the Probe is pre-filled with, not a captured request.
 * Both views are computed from the two demo strings by `deletionDiff`, so they cannot drift apart.
 */
import { deletionDiff, type DiffByte } from "../state/bytes";
import { DEMO_BODY_AFTER, DEMO_BODY_BEFORE, T } from "../strings";

interface Segment {
  readonly key: string;
  readonly text: string;
  readonly removed: boolean;
}

/** Consecutive bytes with the same removed flag, as text (the demo vector is ASCII). */
function segments(bytes: readonly DiffByte[]): Segment[] {
  const out: Segment[] = [];
  bytes.forEach((b, i) => {
    const prev = out[out.length - 1];
    if (!b.removed && prev?.removed === false) out[out.length - 1] = { ...prev, text: prev.text + b.char };
    else out.push({ key: String(i), text: b.char, removed: b.removed });
  });
  return out;
}

const DIFF = deletionDiff(DEMO_BODY_BEFORE, DEMO_BODY_AFTER);

function BeforeCode() {
  if (!DIFF) return <code className="bytediff-code">{DEMO_BODY_BEFORE}</code>;
  return (
    <code className="bytediff-code">
      {segments(DIFF.before).map((s) =>
        s.removed ? (
          <del key={s.key} title={T.byteDiffRemoved}>
            <span className="sr-only">{T.byteDiffRemoved} </span>
            {s.text}
          </del>
        ) : (
          <span key={s.key}>{s.text}</span>
        ),
      )}
    </code>
  );
}

/** Number of bytes the demo vector loses (2 for `int_from_lexical`). */
export const DEMO_REMOVED_BYTES = DIFF?.removed ?? 0;

export function ByteDiff() {
  return (
    <figure className="bytediff">
      <div className="bytediff-row">
        <span className="bytediff-side bytediff-side--before">{T.byteDiffBefore}</span>
        <BeforeCode />
      </div>
      <div className="bytediff-row">
        <span className="bytediff-side bytediff-side--after">{T.byteDiffAfter}</span>
        <code className="bytediff-code bytediff-code--after">{DEMO_BODY_AFTER}</code>
      </div>
      <figcaption>{T.byteDiffCaption}</figcaption>
    </figure>
  );
}

/** One-line before → after of the demo vector, for the Envoy cartridge's splice box. */
export function InlineDiff() {
  return (
    <span className="inline-diff">
      <BeforeCode />
      <span className="inline-diff-arrow" aria-hidden="true">
        ⟶
      </span>
      <span className="sr-only">{T.byteDiffAfter}: </span>
      <code className="bytediff-code bytediff-code--after">{DEMO_BODY_AFTER}</code>
      <span className="sr-only"> ({T.demoVector})</span>
    </span>
  );
}

function HexRow({ label, bytes }: { readonly label: string; readonly bytes: readonly DiffByte[] }) {
  return (
    <div className="hex-row">
      <p className="hex-side">
        {label} · {T.probeBytes(bytes.length)}
      </p>
      <ol className="hex-cells">
        {bytes.map((b, i) => (
          <li key={String(i)} className={b.removed ? "hex-cell hex-cell--removed" : "hex-cell"}>
            {b.removed ? (
              <del title={T.byteDiffRemoved}>
                <span className="sr-only">{T.byteDiffRemoved} </span>
                <span className="hex-code">{b.hex}</span>
              </del>
            ) : (
              <span className="hex-code">{b.hex}</span>
            )}
            <span className="hex-char" aria-hidden="true">
              {b.char}
            </span>
          </li>
        ))}
      </ol>
    </div>
  );
}

/** Hex view of the demo vector with the removed bytes marked (cartridge "Hex diff" view). */
export function HexDiff() {
  if (!DIFF) return null;
  return (
    <div className="hexdiff">
      <HexRow label={T.byteDiffBefore} bytes={DIFF.before} />
      <HexRow label={T.byteDiffAfter} bytes={DIFF.after} />
      <p className="hint">{T.hexCaption(DIFF.removed)}</p>
    </div>
  );
}
