/**
 * Replay loading (REQ-U-09). A replay file is JSON Lines of `schemas/sse-event.json` objects, the same
 * objects the live stream carries, so replay goes through the same validation and the same view fold.
 *
 * Replays are served as static files next to the bundle (`replay/index.json` + `replay/<file>.jsonl`), so
 * they work when the VPS and wg-api are down.
 */
import { describeIssue, parseSseEvent, type SseEvent } from "../contracts";

export interface ReplayIssue {
  readonly line: number;
  readonly message: string;
}

export interface ParsedLog {
  readonly events: readonly SseEvent[];
  readonly issues: readonly ReplayIssue[];
}

export const MAX_LOG_BYTES = 8 * 1024 * 1024;
export const MAX_LOG_LINES = 50_000;
export const MAX_LINE_BYTES = 256 * 1024;

export class ReplayError extends Error {
  override readonly name = "ReplayError";
}

/** Parse and validate a JSONL event log. Invalid lines are reported and skipped; events are ordered by `seq`. */
export function parseEventLog(text: string): ParsedLog {
  if (text.length > MAX_LOG_BYTES) throw new ReplayError(`the log is larger than ${String(MAX_LOG_BYTES / 1024 / 1024)} MiB`);
  const lines = text.split(/\r\n|\n|\r/);
  if (lines.length > MAX_LOG_LINES) throw new ReplayError(`the log has more than ${String(MAX_LOG_LINES)} lines`);
  const issues: ReplayIssue[] = [];
  const bySeq = new Map<number, SseEvent>();
  lines.forEach((raw, i) => {
    const line = i + 1;
    const t = raw.trim();
    if (t === "") return;
    if (t.length > MAX_LINE_BYTES) {
      issues.push({ line, message: "line too long" });
      return;
    }
    let json: unknown;
    try {
      json = JSON.parse(t);
    } catch {
      issues.push({ line, message: "not JSON" });
      return;
    }
    const p = parseSseEvent(json);
    if (!p.ok) {
      issues.push({ line, message: describeIssue(p.issue) });
      return;
    }
    if (bySeq.has(p.value.seq)) {
      issues.push({ line, message: `duplicate seq ${String(p.value.seq)} (first one kept)` });
      return;
    }
    bySeq.set(p.value.seq, p.value);
  });
  const events = [...bySeq.values()].sort((a, b) => a.seq - b.seq);
  return { events, issues };
}

export interface ReplayEntry {
  readonly file: string;
  readonly title: string;
  /** `recorded`: an event log of a real run; `fixture`: hand-written sample for UI development. */
  readonly source: "recorded" | "fixture";
  readonly recordedAt: string | null;
  readonly commit: string | null;
}

export interface ReplayManifest {
  readonly logs: readonly ReplayEntry[];
}

const FILE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,120}\.jsonl$/;

function str(v: unknown, max: number): string | null {
  return typeof v === "string" && v.length > 0 && v.length <= max ? v : null;
}

/** Validate `replay/index.json`. Entries with an unsafe file name are dropped. */
export function parseManifest(json: unknown): ReplayManifest {
  if (typeof json !== "object" || json === null || Array.isArray(json)) throw new ReplayError("replay/index.json is not an object");
  const o = json as Record<string, unknown>;
  if (o.version !== 1 || !Array.isArray(o.logs)) throw new ReplayError("replay/index.json must have version 1 and a logs array");
  const logs: ReplayEntry[] = [];
  for (const item of o.logs.slice(0, 50)) {
    if (typeof item !== "object" || item === null) continue;
    const e = item as Record<string, unknown>;
    const file = str(e.file, 128);
    const title = str(e.title, 200);
    if (!file || !FILE.test(file) || !title || (e.source !== "recorded" && e.source !== "fixture")) continue;
    logs.push({ file, title, source: e.source, recordedAt: str(e.recorded_at, 40), commit: str(e.commit, 64) });
  }
  return { logs };
}

async function fetchText(url: string, fetchImpl: typeof fetch): Promise<string> {
  const res = await fetchImpl(url, { cache: "no-store", credentials: "omit" });
  if (!res.ok) throw new ReplayError(`${url}: HTTP ${String(res.status)}`);
  const len = Number(res.headers.get("content-length") ?? "0");
  if (len > MAX_LOG_BYTES) throw new ReplayError(`${url} is too large`);
  return res.text();
}

export async function loadManifest(base: string, fetchImpl: typeof fetch = fetch): Promise<ReplayManifest> {
  const text = await fetchText(`${base}replay/index.json`, fetchImpl);
  let json: unknown;
  try {
    json = JSON.parse(text);
  } catch {
    throw new ReplayError("replay/index.json is not JSON");
  }
  return parseManifest(json);
}

export async function loadLog(base: string, entry: ReplayEntry, fetchImpl: typeof fetch = fetch): Promise<ParsedLog> {
  if (!FILE.test(entry.file)) throw new ReplayError("unsafe replay file name");
  return parseEventLog(await fetchText(`${base}replay/${entry.file}`, fetchImpl));
}

/** Read a local `.jsonl` file chosen by the user. */
export async function readLocalLog(file: Blob): Promise<ParsedLog> {
  if (file.size > MAX_LOG_BYTES) throw new ReplayError(`the log is larger than ${String(MAX_LOG_BYTES / 1024 / 1024)} MiB`);
  return parseEventLog(await file.text());
}
