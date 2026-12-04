/**
 * A JSON Schema 2020-12 validator for exactly the keyword subset used by `schemas/*.json`.
 *
 * It interprets the canonical schema files at run time (no generated code, no `eval`, CSP-safe). It is
 * fail-closed: a schema that uses any keyword or format outside the supported set is refused when the
 * registry is built, so a schema change can never be silently ignored by the UI.
 *
 * `contentEncoding`, `contentMediaType` and `contentSchema` are annotations only (draft 2020-12). DSSE
 * payloads are decoded and validated separately against `#/$defs/*` (see `src/api/dsse.ts`).
 */

export interface ValidationIssue {
  /** JSON Pointer into the instance. */
  readonly path: string;
  readonly message: string;
}

export type Validation = { readonly ok: true } | { readonly ok: false; readonly issue: ValidationIssue };

export type Validator = (value: unknown) => Validation;

type SchemaObject = Readonly<Record<string, unknown>>;
type Schema = boolean | SchemaObject;

const ASSERTIONS = new Set([
  "type",
  "enum",
  "const",
  "properties",
  "additionalProperties",
  "required",
  "minimum",
  "maximum",
  "minLength",
  "maxLength",
  "pattern",
  "format",
  "items",
  "minItems",
  "maxItems",
  "uniqueItems",
  "contains",
  "allOf",
  "anyOf",
  "oneOf",
  "not",
  "if",
  "then",
  "else",
  "$ref",
  "$defs",
]);

const ANNOTATIONS = new Set([
  "$schema",
  "$id",
  "$comment",
  "title",
  "description",
  "examples",
  "default",
  "contentEncoding",
  "contentMediaType",
  "contentSchema",
]);

const TYPES = new Set(["null", "boolean", "object", "array", "number", "integer", "string"]);
const FORMATS = new Set(["date-time"]);

const OK: Validation = { ok: true };

function isObject(v: unknown): v is Readonly<Record<string, unknown>> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function fail(path: string, message: string): Validation {
  return { ok: false, issue: { path: path === "" ? "/" : path, message } };
}

function escapePointer(token: string): string {
  return token.replace(/~/g, "~0").replace(/\//g, "~1");
}

/** Structural equality of JSON values (key order does not matter). */
export function jsonEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (Array.isArray(a)) {
    return Array.isArray(b) && a.length === b.length && a.every((x, i) => jsonEqual(x, b[i]));
  }
  if (isObject(a) && isObject(b)) {
    const ka = Object.keys(a);
    const kb = Object.keys(b);
    return ka.length === kb.length && ka.every((k) => Object.prototype.hasOwnProperty.call(b, k) && jsonEqual(a[k], b[k]));
  }
  return false;
}

function typeMatches(t: string, v: unknown): boolean {
  switch (t) {
    case "null":
      return v === null;
    case "boolean":
      return typeof v === "boolean";
    case "object":
      return isObject(v);
    case "array":
      return Array.isArray(v);
    case "number":
      return typeof v === "number" && Number.isFinite(v);
    case "integer":
      return typeof v === "number" && Number.isInteger(v);
    case "string":
      return typeof v === "string";
    default:
      return false;
  }
}

const DATE_TIME = /^(\d{4})-(\d{2})-(\d{2})[Tt](\d{2}):(\d{2}):(\d{2})(\.\d+)?([Zz]|[+-](\d{2}):(\d{2}))$/;

/** RFC 3339 `date-time` (the JSON Schema format), with calendar and clock range checks. */
export function isDateTime(s: string): boolean {
  const m = DATE_TIME.exec(s);
  if (!m) return false;
  const [y, mo, d, h, mi, se] = [m[1], m[2], m[3], m[4], m[5], m[6]].map(Number) as [number, number, number, number, number, number];
  const leap = (y % 4 === 0 && y % 100 !== 0) || y % 400 === 0;
  const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
  const maxDay = days[mo - 1];
  if (maxDay === undefined || d < 1 || d > maxDay || h > 23 || mi > 59 || se > 60) return false;
  if (m[9] !== undefined && m[10] !== undefined && (Number(m[9]) > 23 || Number(m[10]) > 59)) return false;
  return true;
}

function codePointLength(s: string): number {
  return Array.from(s).length;
}

interface Located {
  readonly schema: Schema;
  readonly base: string;
}

export class SchemaRegistry {
  private readonly docs = new Map<string, SchemaObject>();
  private readonly patterns = new Map<string, RegExp>();

  constructor(roots: readonly unknown[]) {
    for (const root of roots) {
      if (!isObject(root) || typeof root.$id !== "string") throw new Error("every root schema needs a string $id");
      const id = root.$id;
      if (!/^https:\/\/[^#]+$/.test(id)) throw new Error(`root $id must be an absolute URI without a fragment: ${id}`);
      if (this.docs.has(id)) throw new Error(`duplicate $id ${id}`);
      this.docs.set(id, root);
    }
    for (const [id, root] of this.docs) this.audit(root, id, "", true);
  }

  /** A validator for `uri` (`<$id>` or `<$id>#/<json-pointer>`). Throws if the target does not exist. */
  validator(uri: string): Validator {
    const target = this.resolve(uri, uri.split("#")[0] ?? uri);
    return (value: unknown) => this.check(target.schema, target.base, value, "");
  }

  // ---------------------------------------------------------------- schema audit (fail-closed)

  private audit(s: unknown, base: string, at: string, root: boolean): void {
    if (typeof s === "boolean") return;
    if (!isObject(s)) throw new Error(`${base}#${at}: a schema must be an object or a boolean`);
    if (!root && "$id" in s) throw new Error(`${base}#${at}: nested $id is not supported`);
    for (const [k, v] of Object.entries(s)) {
      const here = `${at}/${escapePointer(k)}`;
      if (ANNOTATIONS.has(k)) continue;
      if (!ASSERTIONS.has(k)) throw new Error(`${base}#${here}: unsupported keyword "${k}"`);
      switch (k) {
        case "type": {
          const ts = Array.isArray(v) ? (v as unknown[]) : [v];
          if (ts.length === 0 || !ts.every((t) => typeof t === "string" && TYPES.has(t))) throw new Error(`${base}#${here}: bad type`);
          break;
        }
        case "enum":
          if (!Array.isArray(v) || v.length === 0) throw new Error(`${base}#${here}: enum must be a non-empty array`);
          break;
        case "required":
          if (!Array.isArray(v) || !v.every((x) => typeof x === "string")) throw new Error(`${base}#${here}: required must list strings`);
          break;
        case "pattern":
          if (typeof v !== "string") throw new Error(`${base}#${here}: pattern must be a string`);
          this.regex(v);
          break;
        case "format":
          if (typeof v !== "string" || !FORMATS.has(v)) throw new Error(`${base}#${here}: unsupported format ${String(v)}`);
          break;
        case "minimum":
        case "maximum":
          if (typeof v !== "number") throw new Error(`${base}#${here}: ${k} must be a number`);
          break;
        case "minLength":
        case "maxLength":
        case "minItems":
        case "maxItems":
          if (typeof v !== "number" || !Number.isInteger(v) || v < 0) throw new Error(`${base}#${here}: ${k} must be a non-negative integer`);
          break;
        case "uniqueItems":
          if (typeof v !== "boolean") throw new Error(`${base}#${here}: uniqueItems must be a boolean`);
          break;
        case "$ref":
          if (typeof v !== "string") throw new Error(`${base}#${here}: $ref must be a string`);
          this.resolve(v, base);
          break;
        case "properties":
        case "$defs":
          if (!isObject(v)) throw new Error(`${base}#${here}: ${k} must be an object`);
          for (const [name, sub] of Object.entries(v)) this.audit(sub, base, `${here}/${escapePointer(name)}`, false);
          break;
        case "allOf":
        case "anyOf":
        case "oneOf":
          if (!Array.isArray(v) || v.length === 0) throw new Error(`${base}#${here}: ${k} must be a non-empty array`);
          v.forEach((sub, i) => {
            this.audit(sub, base, `${here}/${String(i)}`, false);
          });
          break;
        case "additionalProperties":
        case "items":
        case "contains":
        case "not":
        case "if":
        case "then":
        case "else":
          this.audit(v, base, here, false);
          break;
        default:
          break; // const: any JSON value
      }
    }
  }

  private regex(p: string): RegExp {
    let r = this.patterns.get(p);
    if (!r) {
      r = new RegExp(p, "u");
      this.patterns.set(p, r);
    }
    return r;
  }

  private resolve(ref: string, base: string): Located {
    const abs = new URL(ref, base).toString();
    const [docId = "", fragment = ""] = abs.split("#", 2);
    const doc = this.docs.get(docId);
    if (!doc) throw new Error(`unresolvable $ref ${ref} (from ${base})`);
    let cur: unknown = doc;
    if (fragment !== "") {
      if (!fragment.startsWith("/")) throw new Error(`only JSON Pointer fragments are supported: ${ref}`);
      for (const raw of fragment.slice(1).split("/")) {
        const token = decodeURIComponent(raw).replace(/~1/g, "/").replace(/~0/g, "~");
        if (!isObject(cur) || !Object.prototype.hasOwnProperty.call(cur, token)) throw new Error(`unresolvable $ref ${ref}`);
        cur = cur[token];
      }
    }
    if (typeof cur !== "boolean" && !isObject(cur)) throw new Error(`$ref ${ref} does not point at a schema`);
    return { schema: cur, base: docId };
  }

  // ---------------------------------------------------------------- validation

  private check(schema: Schema, base: string, v: unknown, path: string): Validation {
    if (schema === true) return OK;
    if (schema === false) return fail(path, "no value is allowed here");
    const s = schema;

    if (typeof s.$ref === "string") {
      const t = this.resolve(s.$ref, base);
      const r = this.check(t.schema, t.base, v, path);
      if (!r.ok) return r;
    }
    if (s.type !== undefined) {
      const ts = (Array.isArray(s.type) ? s.type : [s.type]) as string[];
      if (!ts.some((t) => typeMatches(t, v))) return fail(path, `must be ${ts.join(" or ")}`);
    }
    if (Array.isArray(s.enum) && !s.enum.some((x) => jsonEqual(x, v))) return fail(path, "must be one of the allowed values");
    if ("const" in s && !jsonEqual(s.const, v)) return fail(path, `must equal ${JSON.stringify(s.const)}`);

    if (typeof v === "number") {
      if (typeof s.minimum === "number" && v < s.minimum) return fail(path, `must be >= ${String(s.minimum)}`);
      if (typeof s.maximum === "number" && v > s.maximum) return fail(path, `must be <= ${String(s.maximum)}`);
    }
    if (typeof v === "string") {
      if (typeof s.minLength === "number" && codePointLength(v) < s.minLength) return fail(path, `must have at least ${String(s.minLength)} characters`);
      if (typeof s.maxLength === "number" && codePointLength(v) > s.maxLength) return fail(path, `must have at most ${String(s.maxLength)} characters`);
      if (typeof s.pattern === "string" && !this.regex(s.pattern).test(v)) return fail(path, "does not match the required pattern");
      if (s.format === "date-time" && !isDateTime(v)) return fail(path, "must be an RFC 3339 date-time");
    }
    if (Array.isArray(v)) {
      const r = this.checkArray(s, base, v, path);
      if (!r.ok) return r;
    }
    if (isObject(v)) {
      const r = this.checkObject(s, base, v, path);
      if (!r.ok) return r;
    }

    if (Array.isArray(s.allOf)) {
      for (const sub of s.allOf as Schema[]) {
        const r = this.check(sub, base, v, path);
        if (!r.ok) return r;
      }
    }
    if (Array.isArray(s.anyOf) && !(s.anyOf as Schema[]).some((sub) => this.check(sub, base, v, path).ok)) {
      return fail(path, "must match at least one allowed shape");
    }
    if (Array.isArray(s.oneOf)) {
      const n = (s.oneOf as Schema[]).filter((sub) => this.check(sub, base, v, path).ok).length;
      if (n !== 1) return fail(path, n === 0 ? "must match exactly one allowed shape (matches none)" : "must match exactly one allowed shape (matches several)");
    }
    if (s.not !== undefined && this.check(s.not as Schema, base, v, path).ok) return fail(path, "matches a forbidden shape");
    if (s.if !== undefined) {
      const branch = this.check(s.if as Schema, base, v, path).ok ? s.then : s.else;
      if (branch !== undefined) {
        const r = this.check(branch as Schema, base, v, path);
        if (!r.ok) return r;
      }
    }
    return OK;
  }

  private checkArray(s: SchemaObject, base: string, v: readonly unknown[], path: string): Validation {
    if (typeof s.minItems === "number" && v.length < s.minItems) return fail(path, `must have at least ${String(s.minItems)} items`);
    if (typeof s.maxItems === "number" && v.length > s.maxItems) return fail(path, `must have at most ${String(s.maxItems)} items`);
    if (s.uniqueItems === true) {
      for (let i = 0; i < v.length; i += 1) {
        for (let j = i + 1; j < v.length; j += 1) {
          if (jsonEqual(v[i], v[j])) return fail(path, "items must be unique");
        }
      }
    }
    if (s.items !== undefined) {
      for (let i = 0; i < v.length; i += 1) {
        const r = this.check(s.items as Schema, base, v[i], `${path}/${String(i)}`);
        if (!r.ok) return r;
      }
    }
    if (s.contains !== undefined && !v.some((x, i) => this.check(s.contains as Schema, base, x, `${path}/${String(i)}`).ok)) {
      return fail(path, "must contain a matching item");
    }
    return OK;
  }

  private checkObject(s: SchemaObject, base: string, v: Readonly<Record<string, unknown>>, path: string): Validation {
    if (Array.isArray(s.required)) {
      for (const k of s.required as string[]) {
        if (!Object.prototype.hasOwnProperty.call(v, k)) return fail(`${path}/${escapePointer(k)}`, "is required");
      }
    }
    const props = isObject(s.properties) ? s.properties : undefined;
    for (const [k, x] of Object.entries(v)) {
      const at = `${path}/${escapePointer(k)}`;
      if (props && Object.prototype.hasOwnProperty.call(props, k)) {
        const r = this.check(props[k] as Schema, base, x, at);
        if (!r.ok) return r;
      } else if (s.additionalProperties !== undefined) {
        const r = this.check(s.additionalProperties as Schema, base, x, at);
        if (!r.ok) return r.issue.message === "no value is allowed here" ? fail(at, "is not an allowed field") : r;
      }
    }
    return OK;
  }
}
