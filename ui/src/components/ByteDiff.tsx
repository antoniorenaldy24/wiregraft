/**
 * The byte diff of the catalog graft's demo vector (`int_from_lexical` deletes the two quote bytes around a
 * canonical integer). This is the documented example the Probe is pre-filled with, not a captured request.
 */
import { DEMO_BODY_AFTER, T } from "../strings";

export function ByteDiff() {
  return (
    <figure className="bytediff">
      <div className="bytediff-row">
        <span className="bytediff-side">{T.byteDiffBefore}</span>
        <code className="bytediff-code">
          {'{"limit":'}
          <del title={T.byteDiffRemoved}>
            <span className="sr-only">{T.byteDiffRemoved} </span>
            {'"'}
          </del>
          {"25"}
          <del title={T.byteDiffRemoved}>
            <span className="sr-only">{T.byteDiffRemoved} </span>
            {'"'}
          </del>
          {"}"}
        </code>
      </div>
      <div className="bytediff-row">
        <span className="bytediff-side">{T.byteDiffAfter}</span>
        <code className="bytediff-code">{DEMO_BODY_AFTER}</code>
      </div>
      <figcaption>{T.byteDiffCaption}</figcaption>
    </figure>
  );
}
