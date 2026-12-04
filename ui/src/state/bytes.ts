/**
 * Byte-level view of a deletion-only transform (the catalog's `int_from_lexical` deletes the two quote bytes
 * around a canonical integer). Pure presentation: the input strings are the catalog demo vector, never a
 * captured request.
 */
export interface DiffByte {
  readonly hex: string;
  /** Printable ASCII as is, anything else as "·". */
  readonly char: string;
  readonly removed: boolean;
}

export interface DeletionDiff {
  readonly before: readonly DiffByte[];
  readonly after: readonly DiffByte[];
  readonly removed: number;
}

function cell(b: number, removed: boolean): DiffByte {
  return { hex: b.toString(16).padStart(2, "0"), char: b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : "·", removed };
}

/** The bytes of `before` that `after` drops, if `after` is `before` with some bytes deleted; else `null`. */
export function deletionDiff(before: string, after: string): DeletionDiff | null {
  const enc = new TextEncoder();
  const a = enc.encode(before);
  const b = enc.encode(after);
  const out: DiffByte[] = [];
  let j = 0;
  for (const x of a) {
    if (j < b.length && x === b[j]) {
      out.push(cell(x, false));
      j += 1;
    } else {
      out.push(cell(x, true));
    }
  }
  if (j !== b.length) return null;
  return { before: out, after: Array.from(b, (x) => cell(x, false)), removed: a.length - b.length };
}
