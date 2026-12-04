/**
 * Readers for the free-form `detail` object of an event. `schemas/sse-event.json` types `detail` only as an
 * object, so every field is read defensively: wrong types read as `null`, strings are length-capped, and
 * nothing is ever interpreted as markup (React renders it as text).
 */
import type { SseEvent } from "../contracts";

export const MAX_TEXT = 2_000;

export type Detail = Readonly<Record<string, unknown>>;

export function detailOf(e: SseEvent): Detail {
  const d: unknown = e.detail;
  return typeof d === "object" && d !== null && !Array.isArray(d) ? (d as Detail) : {};
}

export function text(d: Detail, key: string, max: number = MAX_TEXT): string | null {
  const v = d[key];
  if (typeof v !== "string") return null;
  return v.length > max ? `${v.slice(0, max)}…` : v;
}

export function int(d: Detail, key: string): number | null {
  const v = d[key];
  return typeof v === "number" && Number.isInteger(v) ? v : null;
}

export function bool(d: Detail, key: string): boolean | null {
  const v = d[key];
  return typeof v === "boolean" ? v : null;
}

export function obj(d: Detail, key: string): Detail | null {
  const v = d[key];
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Detail) : null;
}

export function strings(d: Detail, key: string, maxItems = 20): string[] {
  const v = d[key];
  if (!Array.isArray(v)) return [];
  return v.filter((x): x is string => typeof x === "string").slice(0, maxItems).map((s) => (s.length > 200 ? `${s.slice(0, 200)}…` : s));
}

const HEX64 = /^[0-9a-f]{64}$/;

export function sha256(d: Detail, key: string): string | null {
  const v = text(d, key, 64);
  return v !== null && HEX64.test(v) ? v : null;
}

/** Scalar fields of `d` other than `skip`, as display pairs (for details the UI has no dedicated view for). */
export function scalarPairs(d: Detail, skip: readonly string[], maxItems = 12): [string, string][] {
  const out: [string, string][] = [];
  for (const [k, v] of Object.entries(d)) {
    if (skip.includes(k) || out.length >= maxItems) continue;
    if (typeof v === "string") out.push([k, v.length > 200 ? `${v.slice(0, 200)}…` : v]);
    else if (typeof v === "number" || typeof v === "boolean") out.push([k, String(v)]);
    else if (v !== null && typeof v === "object") {
      const s = JSON.stringify(v);
      out.push([k, s.length > 200 ? `${s.slice(0, 200)}…` : s]);
    }
  }
  return out;
}
